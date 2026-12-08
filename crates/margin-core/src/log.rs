//! Margin's log: one file, `margin.log`, written by the app and the MCP
//! server alike (each line says which, with its process id), in the folder
//! each system keeps logs in:
//!
//! * macOS: `~/Library/Logs/Margin/` (Console.app lists it too)
//! * Windows: `%LOCALAPPDATA%\Margin\logs\`
//! * Linux: `$XDG_STATE_HOME/margin/` (normally `~/.local/state/margin/`)
//!
//! `MARGIN_LOG_DIR` puts it elsewhere; `MARGIN_LOG` sets the level (`debug`
//! adds every git command and web request, `warn`, `error`, or `off`).
//!
//! A line: `2026-12-08T10:15:02.123+09:00 INFO  app[4242] Fetch: done (1.2 s)`.
//! Each line is one write in append mode, so several processes can share the
//! file. At 5 MB it moves to `margin.log.1` (`.2`, `.3` keep older ones).
//!
//! What's never written: tokens and passwords (URLs lose their user:password
//! part and web requests their query), file contents, note text.

use std::fs::{File, OpenOptions};
use std::io::Write;
use std::path::PathBuf;
use std::sync::atomic::{AtomicU8, AtomicUsize, Ordering};
use std::sync::{Mutex, OnceLock};

#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Debug)]
pub enum Level {
    Debug = 1,
    Info = 2,
    Warn = 3,
    Error = 4,
}

impl Level {
    fn name(self) -> &'static str {
        match self {
            Level::Debug => "DEBUG",
            Level::Info => "INFO ",
            Level::Warn => "WARN ",
            Level::Error => "ERROR",
        }
    }
}

/// Rotate when the file passes this size.
const MAX_BYTES: u64 = 5 * 1024 * 1024;
/// Older files kept: margin.log.1 … margin.log.3.
const KEEP: u32 = 3;
/// Check the size every this many lines.
const CHECK_EVERY: usize = 200;
/// A git command slower than this is logged at INFO even when not debugging.
pub const SLOW_MS: u128 = 2000;

struct Logger {
    component: &'static str,
    path: PathBuf,
    file: Mutex<Option<File>>,
    lines: AtomicUsize,
}

static LOGGER: OnceLock<Logger> = OnceLock::new();
/// The crash the previous run of this program logged, if it ended with one.
static PREVIOUS_CRASH: OnceLock<Option<String>> = OnceLock::new();
/// 0 = off (also before `init`), else the lowest level written.
static MIN: AtomicU8 = AtomicU8::new(0);

/// The folder the log is in (see the module docs).
pub fn dir() -> PathBuf {
    if let Some(d) = std::env::var_os("MARGIN_LOG_DIR").filter(|d| !d.is_empty()) {
        return PathBuf::from(d);
    }
    let home = crate::platform::home_dir().unwrap_or_else(std::env::temp_dir);
    if cfg!(target_os = "macos") {
        home.join("Library/Logs/Margin")
    } else if cfg!(windows) {
        std::env::var_os("LOCALAPPDATA").map(PathBuf::from).unwrap_or_else(|| home.join("AppData/Local")).join("Margin").join("logs")
    } else {
        std::env::var_os("XDG_STATE_HOME").filter(|d| !d.is_empty()).map(PathBuf::from).unwrap_or_else(|| home.join(".local/state")).join("margin")
    }
}

/// The log file.
pub fn path() -> PathBuf {
    dir().join("margin.log")
}

/// Start logging for this process (`component`: "app" or "mcp"): open the
/// file, write a first line about the program and system, and log panics.
/// Logging never fails the program: without a writable folder it's off.
pub fn init(component: &'static str) {
    let min = match std::env::var("MARGIN_LOG").unwrap_or_default().to_ascii_lowercase().as_str() {
        "debug" | "trace" | "all" => Some(Level::Debug),
        "warn" | "warning" => Some(Level::Warn),
        "error" => Some(Level::Error),
        "off" | "0" | "none" => None,
        _ => Some(Level::Info),
    };
    let Some(min) = min else { return };
    let path = path();
    if let Some(d) = path.parent() {
        let _ = std::fs::create_dir_all(d);
    }
    rotate_if_big(&path);
    let _ = PREVIOUS_CRASH.set(std::fs::read_to_string(&path).ok().and_then(|t| crash_in_last_run(&t, component)));
    let file = open(&path);
    if file.is_none() {
        return;
    }
    if LOGGER.set(Logger { component, path, file: Mutex::new(file), lines: AtomicUsize::new(0) }).is_err() {
        return;
    }
    MIN.store(min as u8, Ordering::Relaxed);
    write(
        Level::Info,
        &format!(
            "Margin {} ({component}) started · {} {} · git {}",
            env!("CARGO_PKG_VERSION"),
            std::env::consts::OS,
            std::env::consts::ARCH,
            crate::git::version().unwrap_or_else(|| "not found".into())
        ),
    );
    let previous = std::panic::take_hook();
    std::panic::set_hook(Box::new(move |info| {
        let at = info.location().map(|l| format!(" at {}:{}", l.file(), l.line())).unwrap_or_default();
        let msg = info.payload().downcast_ref::<&str>().map(|s| s.to_string()).or_else(|| info.payload().downcast_ref::<String>().cloned()).unwrap_or_default();
        write(Level::Error, &format!("crashed: {msg}{at}"));
        previous(info);
    }));
}

/// "crashed: …" when the previous run of this program (`init`'s component)
/// ended in a crash, read from the log before this run's first line.
pub fn previous_crash() -> Option<&'static str> {
    PREVIOUS_CRASH.get().and_then(|c| c.as_deref())
}

/// In the log `text`: the crash line of `component`'s last run, if it has one.
fn crash_in_last_run(text: &str, component: &str) -> Option<String> {
    let tag = format!(" {component}[");
    let mut crash = None;
    for line in text.lines().filter(|l| l.contains(&tag)) {
        if line.contains(") started · ") {
            crash = None;
        } else if line.contains(" ERROR ") && line.contains("] crashed: ") {
            crash = line.split_once("] ").map(|x| x.1.to_string());
        }
    }
    crash
}

/// The last `max` warnings and errors in the log (newest last), for a bug
/// report: each line with passwords in URLs removed, clipped.
pub fn recent_problems(max: usize) -> Vec<String> {
    let text = std::fs::read_to_string(path()).unwrap_or_default();
    let mut out: Vec<String> = text
        .lines()
        .filter(|l| l.contains(" WARN  ") || l.contains(" ERROR "))
        .map(|l| clip(&redact(l), 240))
        .collect();
    let skip = out.len().saturating_sub(max);
    out.drain(..skip);
    out
}

/// Settings → Logs → Detailed: DEBUG lines (every git command and network
/// request) on or off. `MARGIN_LOG` wins when it's set; off when logging is.
pub fn set_detailed(on: bool) {
    if std::env::var_os("MARGIN_LOG").is_some() || LOGGER.get().is_none() {
        return;
    }
    MIN.store(if on { Level::Debug } else { Level::Info } as u8, Ordering::Relaxed);
}

/// Whether a line at `level` would be written (to skip building it).
pub fn enabled(level: Level) -> bool {
    let min = MIN.load(Ordering::Relaxed);
    min != 0 && level as u8 >= min
}

/// Write one line (newlines in `msg` become indented continuation lines).
pub fn write(level: Level, msg: &str) {
    if !enabled(level) {
        return;
    }
    let Some(l) = LOGGER.get() else { return };
    let msg = msg.trim_end().replace('\n', "\n    ");
    let line = format!("{} {} {}[{}] {msg}\n", timestamp(), level.name(), l.component, std::process::id());
    let Ok(mut f) = l.file.lock() else { return };
    if l.lines.fetch_add(1, Ordering::Relaxed) % CHECK_EVERY == CHECK_EVERY - 1 && std::fs::metadata(&l.path).is_ok_and(|m| m.len() > MAX_BYTES) {
        // (another process may have rotated already: reopen in any case)
        *f = None;
        rotate_if_big(&l.path);
        *f = open(&l.path);
    }
    if let Some(file) = f.as_mut() {
        let _ = file.write_all(line.as_bytes());
    }
}

fn open(path: &std::path::Path) -> Option<File> {
    OpenOptions::new().create(true).append(true).open(path).ok()
}

/// margin.log → .1 → .2 → .3 (the oldest dropped), when it's too big.
fn rotate_if_big(path: &std::path::Path) {
    if !std::fs::metadata(path).is_ok_and(|m| m.len() > MAX_BYTES) {
        return;
    }
    let numbered = |n: u32| PathBuf::from(format!("{}.{n}", path.display()));
    let _ = std::fs::remove_file(numbered(KEEP));
    for n in (1..KEEP).rev() {
        let _ = std::fs::rename(numbered(n), numbered(n + 1));
    }
    let _ = std::fs::rename(path, numbered(1));
}

/// `2026-12-08T10:15:02.123+09:00` (local time, with its offset).
fn timestamp() -> String {
    let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap_or_default();
    let secs = now.as_secs() as i64;
    let off = crate::time::local_offset(secs);
    let local = secs + off;
    let date = crate::time::format_utc(local);
    let (d, hm) = date.split_once(' ').unwrap_or((&date, ""));
    let sign = if off < 0 { '-' } else { '+' };
    format!("{d}T{hm}:{:02}.{:03}{sign}{:02}:{:02}", local.rem_euclid(60), now.subsec_millis(), off.abs() / 3600, off.abs() % 3600 / 60)
}

/// `text` with any `user:password@` in URLs replaced by `***@`.
pub fn redact(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut rest = text;
    while let Some(i) = rest.find("://") {
        let (head, tail) = rest.split_at(i + 3);
        out.push_str(head);
        let end = tail.find(|c: char| c.is_whitespace() || c == '/' || c == '"' || c == '\'').unwrap_or(tail.len());
        match tail[..end].rfind('@') {
            Some(at) => {
                out.push_str("***@");
                rest = &tail[at + 1..];
            }
            None => rest = tail,
        }
    }
    out.push_str(rest);
    out
}

/// Shorten `text` to about `max` characters (git arguments, messages).
pub fn clip(text: &str, max: usize) -> String {
    if text.chars().count() <= max {
        return text.to_string();
    }
    let cut: String = text.chars().take(max).collect();
    format!("{cut}…")
}

/// `log_info!("…", args)`: a line at INFO (likewise `log_debug!`, `log_warn!`,
/// `log_error!`). The text is only built when that level is written.
#[macro_export]
macro_rules! log_at {
    ($level:expr, $($t:tt)*) => {
        if $crate::log::enabled($level) {
            $crate::log::write($level, &format!($($t)*));
        }
    };
}
#[macro_export]
macro_rules! log_debug { ($($t:tt)*) => { $crate::log_at!($crate::log::Level::Debug, $($t)*) }; }
#[macro_export]
macro_rules! log_info { ($($t:tt)*) => { $crate::log_at!($crate::log::Level::Info, $($t)*) }; }
#[macro_export]
macro_rules! log_warn { ($($t:tt)*) => { $crate::log_at!($crate::log::Level::Warn, $($t)*) }; }
#[macro_export]
macro_rules! log_error { ($($t:tt)*) => { $crate::log_at!($crate::log::Level::Error, $($t)*) }; }

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn redacts_credentials_in_urls() {
        assert_eq!(redact("https://user:ghp_secret@github.com/a/b.git"), "https://***@github.com/a/b.git");
        assert_eq!(redact("fetch https://github.com/a/b and git@github.com:a/b"), "fetch https://github.com/a/b and git@github.com:a/b");
        assert_eq!(redact("x https://tok@host/p y https://u:p@h/q"), "x https://***@host/p y https://***@h/q");
    }

    #[test]
    fn clips_long_text() {
        assert_eq!(clip("short", 10), "short");
        assert_eq!(clip("한글이 아주 긴 문장입니다", 5), "한글이 아…");
    }

    #[test]
    fn rotates_when_big() {
        let d = std::env::temp_dir().join(format!("margin-log-test-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        let p = d.join("margin.log");
        std::fs::write(&p, vec![b'x'; (MAX_BYTES + 1) as usize]).unwrap();
        std::fs::write(d.join("margin.log.1"), b"old").unwrap();
        rotate_if_big(&p);
        assert!(!p.exists());
        assert_eq!(std::fs::metadata(d.join("margin.log.1")).unwrap().len(), MAX_BYTES + 1);
        assert_eq!(std::fs::read(d.join("margin.log.2")).unwrap(), b"old");
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn finds_a_crash_in_the_last_run_only() {
        let log = "\
2026-12-08T10:00:00.000+09:00 INFO  app[1] Margin 0.17.0 (app) started · linux x86_64 · git 2.47
2026-12-08T10:01:00.000+09:00 ERROR app[1] crashed: index out of bounds at src/app.rs:10
2026-12-08T10:02:00.000+09:00 INFO  mcp[2] Margin 0.17.0 (mcp) started · linux x86_64 · git 2.47
";
        assert_eq!(crash_in_last_run(log, "app").as_deref(), Some("crashed: index out of bounds at src/app.rs:10"));
        assert_eq!(crash_in_last_run(log, "mcp"), None);
        let later = format!("{log}2026-12-08T10:03:00.000+09:00 INFO  app[3] Margin 0.17.0 (app) started · linux x86_64 · git 2.47\n");
        assert_eq!(crash_in_last_run(&later, "app"), None);
    }

    #[test]
    fn timestamp_is_iso_8601() {
        let t = timestamp();
        assert_eq!(t.len(), "2026-12-08T10:15:02.123+09:00".len(), "{t}");
        assert_eq!(&t[10..11], "T");
    }
}
