//! Interface languages. The English text is the key: `tr("Commit")` returns
//! the current language's text for it, or the English when a catalog lacks
//! it. Texts with values use named placeholders: `tf!("Commit {n} files", n = 3)`.
//!
//! Catalogs are JSON objects (English → translation) in `locales/`, built into
//! the binary. A test checks every `tr`/`tf!` text is in every catalog.

use std::collections::HashMap;
use std::sync::OnceLock;
use std::sync::atomic::{AtomicU8, Ordering};

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Lang {
    En,
    Ko,
    Ja,
    Zh,
}

impl Lang {
    pub const ALL: [Lang; 4] = [Lang::En, Lang::Ko, Lang::Ja, Lang::Zh];

    /// The id kept in settings.json.
    pub fn id(self) -> &'static str {
        match self {
            Lang::En => "en",
            Lang::Ko => "ko",
            Lang::Ja => "ja",
            Lang::Zh => "zh-Hans",
        }
    }

    pub fn from_id(id: &str) -> Option<Lang> {
        Lang::ALL.into_iter().find(|l| l.id() == id)
    }

    /// The language's own name (shown the same in every language).
    pub fn native_name(self) -> &'static str {
        match self {
            Lang::En => "English",
            Lang::Ko => "한국어",
            Lang::Ja => "日本語",
            Lang::Zh => "简体中文",
        }
    }

    fn catalog_src(self) -> &'static str {
        match self {
            Lang::En => "{}",
            Lang::Ko => include_str!("../locales/ko.json"),
            Lang::Ja => include_str!("../locales/ja.json"),
            Lang::Zh => include_str!("../locales/zh-Hans.json"),
        }
    }
}

/// The language a system locale ("ko-KR", "ja_JP.UTF-8", "zh-Hans-CN")
/// asks for, if Margin has it. Traditional Chinese stays English.
pub fn from_locale(locale: &str) -> Lang {
    let l = locale.to_ascii_lowercase().replace('_', "-");
    let l = l.split('.').next().unwrap_or("");
    if l.starts_with("ko") {
        Lang::Ko
    } else if l.starts_with("ja") {
        Lang::Ja
    } else if l.starts_with("zh") {
        let traditional = l.contains("hant") || l.ends_with("-tw") || l.ends_with("-hk") || l.ends_with("-mo");
        if traditional { Lang::En } else { Lang::Zh }
    } else {
        Lang::En
    }
}

/// The system's language (System in Settings → Appearance).
pub fn system() -> Lang {
    sys_locale::get_locale().map(|l| from_locale(&l)).unwrap_or(Lang::En)
}

static CUR: AtomicU8 = AtomicU8::new(0);

pub fn set(lang: Lang) {
    CUR.store(Lang::ALL.iter().position(|l| *l == lang).unwrap_or(0) as u8, Ordering::Relaxed);
}

pub fn cur() -> Lang {
    Lang::ALL[CUR.load(Ordering::Relaxed) as usize % Lang::ALL.len()]
}

fn catalog(lang: Lang) -> &'static HashMap<&'static str, &'static str> {
    static CATALOGS: [OnceLock<HashMap<&'static str, &'static str>>; 4] = [OnceLock::new(), OnceLock::new(), OnceLock::new(), OnceLock::new()];
    let i = Lang::ALL.iter().position(|l| *l == lang).unwrap_or(0);
    CATALOGS[i].get_or_init(|| {
        let map: HashMap<String, String> = serde_json::from_str(lang.catalog_src()).unwrap_or_default();
        // built once per language for the life of the process
        map.into_iter().filter(|(_, v)| !v.is_empty()).map(|(k, v)| (&*Box::leak(k.into_boxed_str()), &*Box::leak(v.into_boxed_str()))).collect()
    })
}

/// `en` in the current language.
pub fn tr(en: &'static str) -> &'static str {
    match cur() {
        Lang::En => en,
        lang => catalog(lang).get(en).copied().unwrap_or(en),
    }
}

/// `en` in the current language, for texts that reach a helper as `&str`
/// (palette commands, prompts). The test finds them by the helpers' names.
pub fn tr_dyn(en: &str) -> String {
    match cur() {
        Lang::En => en.to_string(),
        lang => catalog(lang).get(en).map_or_else(|| en.to_string(), |t| t.to_string()),
    }
}

/// Lower-case a word that goes inside a sentence ("Use current version"):
/// English only, other languages have no case or keep it.
pub fn lower(s: &str) -> String {
    if cur() == Lang::En { s.to_lowercase() } else { s.to_string() }
}

/// Put values into a text's `{name}` placeholders.
pub fn fill(text: &str, args: &[(&str, &dyn std::fmt::Display)]) -> String {
    let mut out = text.to_string();
    for (k, v) in args {
        out = out.replace(&format!("{{{k}}}"), &v.to_string());
    }
    out
}

/// A translated text with named values: `tf!("Commit {n} files", n = count)`.
#[macro_export]
macro_rules! tf {
    ($s:literal $(, $k:ident = $v:expr)* $(,)?) => {
        $crate::i18n::fill($crate::i18n::tr($s), &[$((stringify!($k), &$v as &dyn std::fmt::Display)),*])
    };
}

/// A translated text with a count, in English singular or plural:
/// `tfn!(n, "{n} file", "{n} files")` (`{n}` is the count; more values after).
#[macro_export]
macro_rules! tfn {
    ($n:expr, $one:literal, $many:literal $(, $k:ident = $v:expr)* $(,)?) => {{
        let n = $n;
        $crate::i18n::fill($crate::i18n::plural(n as u64, $one, $many), &[("n", &n as &dyn std::fmt::Display) $(, (stringify!($k), &$v as &dyn std::fmt::Display))*])
    }};
}

/// English plural: `one` for 1, `many` otherwise (other languages translate
/// each form; most have one).
pub fn plural(n: impl Into<u64>, one: &'static str, many: &'static str) -> &'static str {
    if n.into() == 1 { tr(one) } else { tr(many) }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn locales_map_to_languages() {
        assert_eq!(from_locale("ko-KR"), Lang::Ko);
        assert_eq!(from_locale("ja_JP.UTF-8"), Lang::Ja);
        assert_eq!(from_locale("zh-Hans-CN"), Lang::Zh);
        assert_eq!(from_locale("zh-CN"), Lang::Zh);
        assert_eq!(from_locale("zh-TW"), Lang::En);
        assert_eq!(from_locale("zh-Hant-HK"), Lang::En);
        assert_eq!(from_locale("en-US"), Lang::En);
        assert_eq!(from_locale("de-DE"), Lang::En);
    }

    #[test]
    fn fill_replaces_named_values() {
        assert_eq!(fill("Commit {n} files to {b}", &[("n", &3), ("b", &"main")]), "Commit 3 files to main");
    }

    /// Every text the code translates, from the sources: the first string
    /// literal inside `tr(`, `tf!(` and `plural(…, "one", "many")`.
    fn texts_in_sources() -> std::collections::BTreeSet<String> {
        let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src");
        let mut out = std::collections::BTreeSet::new();
        for e in std::fs::read_dir(dir).unwrap() {
            let p = e.unwrap().path();
            // (not this file: its examples and this scanner aren't texts)
            if p.extension().and_then(|x| x.to_str()) != Some("rs") || p.file_name().is_some_and(|n| n == "i18n.rs") {
                continue;
            }
            let src = std::fs::read_to_string(&p).unwrap();
            for start in ["tr(\"", "tf!(\"", "tr_dyn(\"", "pick(\"", "input(\"", "input_optional(\"", "confirm(\""] {
                let mut rest = src.as_str();
                while let Some(i) = rest.find(start) {
                    // a whole word: not `attr(` or `self.tr(`'s cousins
                    let before = rest[..i].chars().last();
                    rest = &rest[i + start.len() - 1..];
                    if before.is_some_and(|c| c.is_alphanumeric() || c == '_') {
                        rest = &rest[1..];
                        continue;
                    }
                    if let Some((lit, after)) = literal(rest) {
                        out.insert(lit);
                        rest = after;
                    } else {
                        rest = &rest[1..];
                    }
                }
            }
            // palette commands: c(Group::X, "title", "hint", …), on one line or several
            let mut rest = src.as_str();
            while let Some(i) = rest.find("c(") {
                let before = rest[..i].chars().last();
                rest = &rest[i + 2..];
                if before.is_some_and(|c| c.is_alphanumeric() || c == '_') {
                    continue;
                }
                let r = rest.trim_start();
                if !r.starts_with("Group::") {
                    continue;
                }
                let Some(comma) = r.find(',') else { break };
                let mut seg = r[comma + 1..].trim_start();
                for _ in 0..2 {
                    match literal(seg) {
                        Some((lit, after)) => {
                            out.insert(lit);
                            seg = after.trim_start_matches(',').trim_start();
                        }
                        None => break,
                    }
                }
            }
            // tfn!(n, "one", "many", …)
            let mut rest = src.as_str();
            while let Some(i) = rest.find("tfn!(") {
                rest = &rest[i + 5..];
                // the two texts follow the count (on the same line or the next)
                let Some(q) = rest.find('"') else { break };
                let mut seg = &rest[q..];
                for _ in 0..2 {
                    match literal(seg) {
                        Some((lit, after)) => {
                            out.insert(lit);
                            seg = after.trim_start_matches(',').trim_start();
                        }
                        None => break,
                    }
                }
            }
            // plural(n, "one", "many")
            let mut rest = src.as_str();
            while let Some(i) = rest.find("plural(") {
                rest = &rest[i + 7..];
                let end = rest.find(')').unwrap_or(rest.len());
                let mut seg = &rest[..end.min(rest.len())];
                while let Some(q) = seg.find('"') {
                    match literal(&seg[q..]) {
                        Some((lit, after)) => {
                            out.insert(lit);
                            seg = after;
                        }
                        None => break,
                    }
                }
            }
        }
        // only text with words is translated (not "⌘P", "↵", "·")
        out.retain(|t| t.chars().filter(|c| c.is_alphabetic()).count() >= 2);
        out
    }

    /// A Rust string literal at the start of `s` ("…", with \n \" \\ escapes).
    fn literal(s: &str) -> Option<(String, &str)> {
        let mut chars = s.char_indices();
        if chars.next()?.1 != '"' {
            return None;
        }
        let mut out = String::new();
        while let Some((i, c)) = chars.next() {
            match c {
                '"' => return Some((out, &s[i + 1..])),
                '\\' => match chars.next()?.1 {
                    'n' => out.push('\n'),
                    't' => out.push('\t'),
                    '"' => out.push('"'),
                    '\\' => out.push('\\'),
                    '\n' => {
                        // line continuation: skip the next line's indent
                        while let Some((_, c)) = chars.clone().next() {
                            if c.is_whitespace() {
                                chars.next();
                            } else {
                                break;
                            }
                        }
                    }
                    other => {
                        out.push('\\');
                        out.push(other);
                    }
                },
                c => out.push(c),
            }
        }
        None
    }

    #[test]
    fn every_text_is_translated() {
        let texts = texts_in_sources();
        assert!(texts.len() > 10, "found only {} texts", texts.len());
        for lang in [Lang::Ko, Lang::Ja, Lang::Zh] {
            let map: HashMap<String, String> = serde_json::from_str(lang.catalog_src()).expect("catalog is valid JSON");
            let missing: Vec<&String> = texts.iter().filter(|t| map.get(*t).is_none_or(|v| v.is_empty())).collect();
            assert!(missing.is_empty(), "{} is missing {} texts, e.g. {:?}", lang.id(), missing.len(), &missing[..missing.len().min(10)]);
            // placeholders survive translation
            for (en, tx) in &map {
                for ph in en.split('{').skip(1).filter_map(|p| p.split_once('}').map(|x| x.0)) {
                    assert!(tx.contains(&format!("{{{ph}}}")), "{}: {:?} lost {{{ph}}} in {:?}", lang.id(), en, tx);
                }
            }
        }
    }

    #[test]
    fn catalogs_have_no_stale_texts() {
        let texts = texts_in_sources();
        for lang in [Lang::Ko, Lang::Ja, Lang::Zh] {
            let map: HashMap<String, String> = serde_json::from_str(lang.catalog_src()).unwrap();
            let stale: Vec<&String> = map.keys().filter(|k| !texts.contains(*k)).collect();
            assert!(stale.is_empty(), "{} has {} texts the code no longer uses, e.g. {:?}", lang.id(), stale.len(), &stale[..stale.len().min(10)]);
        }
    }
}
