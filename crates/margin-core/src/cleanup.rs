//! Branch cleanup: local branches that can be let go, grouped by how sure we
//! are, each with its reason, and deleting them.
//!
//! * **Merged**: every commit is in the base branch (`merge-base --is-ancestor`).
//! * **Gone**: the upstream branch was deleted on the remote (`[gone]`),
//!   usually after a squash- or rebase-merged PR; `git cherry` says how many
//!   of its changes (by patch-id) are still not in the base.
//! * **Stale**: no commit for `stale_days`, not merged.
//!
//! Branches checked out in another worktree are offered in their own group
//! ("In a worktree"): deleting one removes that worktree first, and only
//! when git would lose nothing it tracks (no uncommitted or untracked files,
//! not locked). Git deletes a worktree's *ignored* files with it (`.env`,
//! `node_modules/`), so those are listed, and a worktree with ignored files
//! other than rebuildable folders isn't ticked by default.
//!
//! Never offered: the current branch, the base, main / master / develop /
//! trunk / release branches, and the main worktree's branch.
//! A plan id (a hash of the base and every candidate's tip) lets a caller
//! (an agent) delete exactly what it showed the user: if anything changed
//! since, the delete is refused.

use crate::git::{Repo, check_rev};
use crate::{Result, bail};
use std::collections::HashSet;

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum Group {
    Merged,
    Gone,
    Stale,
    /// (only as a section: checked out in another worktree)
    Worktree,
}

impl Group {
    pub fn label(self) -> &'static str {
        match self {
            Group::Merged => "Merged",
            Group::Gone => "Gone on remote",
            Group::Stale => "Old, not merged",
            Group::Worktree => "In a worktree",
        }
    }
    pub fn key(self) -> &'static str {
        match self {
            Group::Merged => "merged",
            Group::Gone => "gone",
            Group::Stale => "stale",
            Group::Worktree => "worktree",
        }
    }
}

/// A branch that could be deleted, and why.
#[derive(Debug, Clone)]
pub struct Candidate {
    pub name: String,
    pub group: Group,
    pub tip: String,
    /// The last commit: when (unix), who, what.
    pub time: i64,
    pub author: String,
    pub subject: String,
    /// The upstream on the remote, when it still exists (`origin/x`).
    pub remote_branch: Option<String>,
    /// Commits on the branch, and those whose change isn't in the base.
    pub commits: usize,
    pub unmerged: usize,
    /// Commits not on any remote branch (lost for good if deleted, but for the reflog).
    pub unpushed: usize,
    /// Ticked by default: nothing would be lost.
    pub safe: bool,
    /// The other worktree it's checked out in (removed with it).
    pub worktree: Option<Worktree>,
}

/// A worktree a candidate branch is checked out in.
#[derive(Debug, Clone, PartialEq)]
pub struct Worktree {
    pub path: std::path::PathBuf,
    /// The folder is gone already: only git's record is left.
    pub missing: bool,
    /// `git worktree lock` (with its reason, maybe empty).
    pub locked: Option<String>,
    /// Uncommitted or untracked files (git won't remove it then).
    pub dirty: usize,
    /// Files git ignores (`.env`, `node_modules/`): deleted with the folder.
    pub ignored: Vec<String>,
}

/// Folders a build or a package manager makes again.
const REBUILDABLE: [&str; 16] = ["node_modules", "target", "build", "dist", "out", ".venv", "venv", "__pycache__", ".gradle", ".next", ".nuxt", ".cache", "coverage", ".pytest_cache", ".mypy_cache", ".tox"];

impl Worktree {
    /// Git would remove it (or it's gone already).
    pub fn removable(&self) -> bool {
        self.missing || (self.locked.is_none() && self.dirty == 0)
    }
    /// Its ignored files that aren't in a rebuildable folder (lost for good).
    pub fn precious(&self) -> Vec<&str> {
        self.ignored.iter().map(String::as_str).filter(|p| !p.trim_end_matches('/').split('/').any(|seg| REBUILDABLE.contains(&seg))).collect()
    }
    fn state(&self) -> String {
        format!("{}:{}:{:?}:{}:{}", self.path.display(), self.missing, self.locked, self.dirty, self.ignored.join(","))
    }
}

impl Candidate {
    /// The section it's listed in: its group, or "In a worktree".
    pub fn section(&self) -> Group {
        if self.worktree.is_some() { Group::Worktree } else { self.group }
    }

    /// It can be ticked: not in a worktree git won't remove.
    pub fn selectable(&self) -> bool {
        self.worktree.as_ref().is_none_or(Worktree::removable)
    }

    /// The reasons, in a few words each ("in develop", "2 commits not pushed").
    pub fn reasons(&self, base: &str) -> Vec<String> {
        let mut r = vec![];
        match self.group {
            Group::Worktree => {}
            Group::Merged => r.push(format!("in {base}")),
            Group::Gone => {
                r.push("origin branch deleted".into());
                if self.unmerged == 0 {
                    r.push(format!("all {} change{} in {base}", self.commits, if self.commits == 1 { "" } else { "s" }));
                } else {
                    r.push(format!("{} of {} changes not in {base}", self.unmerged, self.commits));
                }
            }
            Group::Stale => {
                if self.unmerged > 0 {
                    r.push(format!("{} change{} not in {base}", self.unmerged, if self.unmerged == 1 { "" } else { "s" }));
                }
            }
        }
        if self.unpushed > 0 {
            r.push(format!("{} commit{} on no remote", self.unpushed, if self.unpushed == 1 { "" } else { "s" }));
        }
        if let Some(w) = &self.worktree {
            if w.missing {
                r.push("worktree folder already gone".into());
            } else if let Some(why) = &w.locked {
                r.push(if why.is_empty() { "worktree locked".to_string() } else { format!("worktree locked: {why}") });
            } else if w.dirty > 0 {
                r.push(format!("{} uncommitted change{} in its worktree", w.dirty, if w.dirty == 1 { "" } else { "s" }));
            }
            let precious = w.precious();
            if !precious.is_empty() {
                r.push(format!("ignored files deleted for good: {}", shorten(&precious)));
            } else if !w.ignored.is_empty() && !w.missing {
                r.push(format!("rebuildable: {}", shorten(&w.ignored.iter().map(String::as_str).collect::<Vec<_>>())));
            }
        }
        r
    }
}

impl Candidate {
    /// Why it can go (or what would be lost), in a sentence; with its worktree.
    pub fn why(&self, base: &str) -> String {
        let mut s = self.why_branch(base);
        if let Some(w) = &self.worktree {
            // (the folder's name: the full path is shown next to it)
            let path = w.path.file_name().map_or_else(|| w.path.display().to_string(), |n| n.to_string_lossy().into_owned());
            let precious = w.precious();
            s += &if w.missing {
                format!(" Its worktree folder ({path}) is already gone; only git's record of it is removed.")
            } else if let Some(r) = &w.locked {
                format!(" Its worktree {path} is locked{}: unlock it first.", if r.is_empty() { String::new() } else { format!(" ({r})") })
            } else if w.dirty > 0 {
                format!(" Its worktree {path} has uncommitted changes: commit, stash or discard them first.")
            } else if !precious.is_empty() {
                format!(" Its worktree {path} is removed too, with files git ignores that can't be recovered: {}.", shorten(&precious))
            } else {
                format!(" Its worktree {path} is removed too.")
            };
        }
        s
    }

    fn why_branch(&self, base: &str) -> String {
        let lost = if self.unpushed > 0 { format!(", and {} on no remote", if self.unpushed == 1 { "it's" } else { "they're" }) } else { String::new() };
        match self.group {
            Group::Merged => format!("Every commit is in {base}."),
            Group::Gone if self.unmerged == 0 => format!("Its branch on the remote was deleted; its changes are in {base} (squash- or rebase-merged)."),
            Group::Gone => format!("Its branch on the remote was deleted, but {} of its {} changes never reached {base}{lost}.", self.unmerged, self.commits),
            Group::Stale if self.unmerged == 0 => format!("No commits for a long time; its changes are in {base}."),
            Group::Stale => format!("No commits for a long time. {} change{} not in {base}{lost}.", self.unmerged, if self.unmerged == 1 { " is" } else { "s are" }),
            Group::Worktree => String::new(),
        }
    }
}

/// What's on a branch that isn't in the base: its commits (marked when the
/// same change is in the base, e.g. squash-merged) and the files it changes.
#[derive(Debug, Clone, Default)]
pub struct Preview {
    /// Newest first: (id, subject, change already in base, added, removed).
    pub commits: Vec<(String, String, bool, u32, u32)>,
    /// Files changed since it left the base: (path, added, removed).
    pub files: Vec<(String, u32, u32)>,
    /// Every commit is in the base already (a merged branch): `commits`
    /// then lists the commits it brought in when it was merged.
    pub merged: bool,
}

/// The preview of branch `tip` against `base`.
pub fn preview(repo: &Repo, base: &str, tip: &str) -> Result<Preview> {
    check_rev(base)?;
    check_rev(tip)?;
    let merged = repo.run(&["merge-base", "--is-ancestor", tip, base]).is_ok();
    // commits only on the branch (for a merged one: its latest few, all in the base)
    // (merged: the commits it brought in, between the merge into the base
    // and its tip; nothing to show when it was fast-forwarded)
    let range = if merged {
        let chain = repo.run(&["rev-list", "--first-parent", "--ancestry-path", &format!("{tip}..{base}")]).unwrap_or_default();
        let merge = chain.lines().last().map(str::to_string);
        let parents = merge.as_deref().and_then(|m| repo.run(&["rev-list", "--parents", "-n", "1", m]).ok()).unwrap_or_default();
        match parents.split_whitespace().collect::<Vec<_>>()[..] {
            [_, first, _, ..] => format!("{first}..{tip}"),
            _ => format!("{tip}..{tip}"),
        }
    } else {
        format!("{base}..{tip}")
    };
    let log_args: Vec<&str> = vec!["log", "--max-count=200", "--numstat", "--format=%x1e%H%x1f%s", &range];
    let log = repo.run(&log_args)?;
    let cherry = if merged { String::new() } else { repo.run(&["cherry", base, tip]).unwrap_or_default() };
    let in_base: HashSet<&str> = cherry.lines().filter_map(|l| l.strip_prefix("- ")).collect();
    let mut commits = vec![];
    for rec in log.split('\x1e').filter(|r| !r.trim().is_empty()) {
        let mut lines = rec.lines();
        let Some((id, subject)) = lines.next().and_then(|h| h.split_once('\x1f')) else { continue };
        let (mut a, mut r) = (0, 0);
        for l in lines {
            let mut f = l.split('\t');
            a += f.next().and_then(|x| x.parse::<u32>().ok()).unwrap_or(0);
            r += f.next().and_then(|x| x.parse::<u32>().ok()).unwrap_or(0);
        }
        commits.push((id.to_string(), subject.to_string(), merged || in_base.contains(id), a, r));
    }
    let three = format!("{base}...{tip}");
    let files = if merged {
        vec![]
    } else {
        repo.run(&["diff", "--numstat", "-M", &three])?
            .lines()
            .filter_map(|l| {
                let mut f = l.splitn(3, '\t');
                let a = f.next()?.parse().unwrap_or(0);
                let r = f.next()?.parse().unwrap_or(0);
                Some((f.next()?.to_string(), a, r))
            })
            .collect()
    };
    Ok(Preview { commits, files, merged })
}

/// "a, b, c and 3 more".
fn shorten(items: &[&str]) -> String {
    let shown: Vec<&str> = items.iter().take(3).copied().collect();
    let more = items.len().saturating_sub(3);
    if more > 0 { format!("{} and {more} more", shown.join(", ")) } else { shown.join(", ") }
}

/// The worktrees other than this one and the main one, by the branch checked out.
fn other_worktrees(repo: &Repo) -> (std::collections::HashMap<String, Worktree>, HashSet<String>) {
    let here = crate::platform::canonical(&repo.workdir);
    let out = repo.run(&["worktree", "list", "--porcelain"]).unwrap_or_default();
    let (mut map, mut never) = (std::collections::HashMap::new(), HashSet::new());
    for (i, block) in out.split("\n\n").enumerate() {
        let mut path = None;
        let (mut branch, mut locked, mut prunable) = (None, None, false);
        for l in block.lines() {
            if let Some(p) = l.strip_prefix("worktree ") {
                path = Some(std::path::PathBuf::from(p));
            } else if let Some(b) = l.strip_prefix("branch refs/heads/") {
                branch = Some(b.to_string());
            } else if l == "locked" {
                locked = Some(String::new());
            } else if let Some(r) = l.strip_prefix("locked ") {
                locked = Some(r.to_string());
            } else if l.starts_with("prunable") {
                prunable = true;
            }
        }
        let (Some(path), Some(branch)) = (path, branch) else { continue };
        // the main worktree (listed first) and this one are never removed
        if i == 0 || crate::platform::canonical(&path) == here {
            never.insert(branch);
            continue;
        }
        let missing = prunable || !path.exists();
        let (dirty, ignored) = if missing {
            (0, vec![])
        } else {
            let st = Repo::open(&path).and_then(|r| r.run(&["status", "--porcelain", "--ignored"])).unwrap_or_default();
            let dirty = st.lines().filter(|l| !l.starts_with("!! ")).count();
            // (ignored folders come as one entry: "node_modules/")
            let ignored = st.lines().filter_map(|l| l.strip_prefix("!! ")).map(|p| p.trim_matches('"').to_string()).collect();
            (dirty, ignored)
        };
        map.insert(branch, Worktree { path, missing, locked, dirty, ignored });
    }
    (map, never)
}

/// Branch names that are never offered (long-lived ones).
pub fn protected(name: &str) -> bool {
    matches!(name, "main" | "master" | "develop" | "development" | "dev" | "trunk" | "staging" | "production")
        || name.starts_with("release/")
        || name.starts_with("releases/")
}

const DAY: i64 = 86_400;

/// The cleanup candidates against `base` (a branch name), newest first in
/// each group.
pub fn candidates(repo: &Repo, base: &str, stale_days: i64, now: i64) -> Result<Vec<Candidate>> {
    check_rev(base)?;
    repo.run(&["rev-parse", "--verify", "--quiet", &format!("{base}^{{commit}}")]).map_err(|_| crate::Error(format!("no branch {base}")))?;
    let current = repo.run(&["symbolic-ref", "-q", "--short", "HEAD"]).map(|s| s.trim().to_string()).unwrap_or_default();
    // branches checked out in other worktrees (offered with them), and in
    // the main / this one (never)
    let (worktrees, never) = other_worktrees(repo);
    let out = repo.run(&["for-each-ref", "--format=%(refname:short)%00%(objectname)%00%(upstream:short)%00%(upstream:track)%00%(committerdate:unix)%00%(authorname)%00%(subject)", "refs/heads"])?;
    let mut list = vec![];
    for line in out.lines() {
        let f: Vec<&str> = line.split('\0').collect();
        if f.len() < 7 {
            continue;
        }
        let (name, tip, upstream, track) = (f[0], f[1], f[2], f[3]);
        if name == base || name == current || protected(name) || never.contains(name) || name.starts_with('-') {
            continue;
        }
        let time: i64 = f[4].parse().unwrap_or(0);
        let gone = track.contains("gone");
        let merged = repo.run(&["merge-base", "--is-ancestor", tip, base]).is_ok();
        let group = if merged {
            Group::Merged
        } else if gone {
            Group::Gone
        } else if now - time >= stale_days * DAY {
            Group::Stale
        } else {
            continue;
        };
        // `git cherry base tip`: "+" = change not in base, "-" = in base (patch-id)
        let (commits, unmerged) = if merged {
            (0, 0)
        } else {
            let ch = repo.run(&["cherry", base, tip]).unwrap_or_default();
            (ch.lines().count(), ch.lines().filter(|l| l.starts_with('+')).count())
        };
        // (commits only here: on no remote branch and not in the base)
        // (and only when some of its changes aren't in the base: a squash-
        // merged branch's own commits are on no remote, but nothing is lost)
        let unpushed = if unmerged == 0 { 0 } else { repo.run(&["rev-list", "--count", tip, "--not", "--remotes", base]).ok().and_then(|s| s.trim().parse().ok()).unwrap_or(0) };
        let worktree = worktrees.get(name).cloned();
        // (and its worktree removable, with nothing ignored but rebuildable folders)
        let safe = match group {
            Group::Merged => true,
            Group::Gone => unmerged == 0,
            Group::Stale | Group::Worktree => false,
        } && worktree.as_ref().is_none_or(|w| w.removable() && w.precious().is_empty());
        list.push(Candidate {
            name: name.to_string(),
            group,
            tip: tip.to_string(),
            time,
            author: f[5].to_string(),
            subject: f[6].to_string(),
            remote_branch: (!upstream.is_empty() && !gone).then(|| upstream.to_string()),
            commits,
            unmerged,
            unpushed,
            safe,
            worktree,
        });
    }
    list.sort_by(|a, b| a.section().cmp(&b.section()).then(b.time.cmp(&a.time)));
    Ok(list)
}

/// A short id for exactly this list (base and each candidate's tip): what a
/// caller showed the user, so a delete can check nothing changed since.
pub fn plan_id(base: &str, list: &[Candidate]) -> String {
    // FNV-1a: stable across runs and builds (unlike the std hasher)
    let mut h: u64 = 0xcbf29ce484222325;
    let mut eat = |s: &str| {
        for b in s.bytes().chain([0]) {
            h ^= b as u64;
            h = h.wrapping_mul(0x100000001b3);
        }
    };
    eat(base);
    // (with each worktree's state: a change there invalidates the plan too)
    let mut items: Vec<String> = list.iter().map(|c| format!("{}={}{}", c.name, c.tip, c.worktree.as_ref().map(Worktree::state).unwrap_or_default())).collect();
    items.sort();
    for i in &items {
        eat(i);
    }
    format!("{h:016x}")[..12].to_string()
}

/// The list as Markdown for an agent to show the user before deleting:
/// one table per group, with each branch's reasons, plus the plan id.
pub fn report_markdown(base: &str, list: &[Candidate], has_note: &dyn Fn(&str) -> bool, plan: &str, now: i64) -> String {
    let ago = |t: i64| {
        let d = (now - t).max(0) / DAY;
        match d {
            0 => "today".to_string(),
            1..=59 => format!("{d}d ago"),
            60..=729 => format!("{}mo ago", d / 30),
            _ => format!("{}y ago", d / 365),
        }
    };
    if list.is_empty() {
        return format!("**Nothing to clean up** against `{base}`: every local branch is current, protected or in use.");
    }
    let safe = list.iter().filter(|c| c.safe).count();
    let mut s = format!("## Branch cleanup against `{base}`\n\n{} branch{} could go; **{safe} without losing anything** (✅). Nothing is deleted until you confirm.\n", list.len(), if list.len() == 1 { "" } else { "es" });
    for g in [Group::Merged, Group::Gone, Group::Stale, Group::Worktree] {
        let rows: Vec<&Candidate> = list.iter().filter(|c| c.section() == g).collect();
        if rows.is_empty() {
            continue;
        }
        let why = match g {
            Group::Merged => "every commit is already in the base",
            Group::Gone => "the branch on the remote was deleted (often a squash-merged PR)",
            Group::Stale => "no commits for a long time, not merged",
            Group::Worktree => "checked out in another worktree, which is removed with it (only if clean)",
        };
        s += &format!("\n### {} · {} — {why}\n\n| | Branch | Last commit | Why |\n|---|---|---|---|\n", g.label(), rows.len());
        for c in rows {
            let mark = if !c.selectable() { "⛔" } else if c.safe { "✅" } else if c.unpushed > 0 || c.worktree.as_ref().is_some_and(|w| !w.precious().is_empty()) { "🔴" } else { "⚠️" };
            let mut why = c.reasons(base);
            if has_note(&c.name) {
                why.push("has a note (kept as detached)".into());
            }
            let subj: String = c.subject.chars().take(48).collect::<String>().replace('|', "\\|");
            s += &format!("| {mark} | `{}` | {} · {} · {} | {} |\n", c.name, subj, c.author.replace('|', ""), ago(c.time), why.join(", "));
        }
    }
    s += &format!("\n✅ nothing lost · ⚠️ has changes not in `{base}` · 🔴 commits on no remote, or ignored files deleted for good · ⛔ its worktree can't be removed (uncommitted changes or locked)\n\nPlan `{plan}`: to delete, pass these branch names and this plan id after the user confirms (and remove_worktrees for branches in a worktree).");
    s
}

/// What deleting did.
#[derive(Debug, Default)]
pub struct Deleted {
    pub local: Vec<String>,
    pub remote: Vec<String>,
    /// Worktree folders removed, and the ignored files that went with them.
    pub worktrees: Vec<String>,
    pub ignored_deleted: Vec<String>,
    /// (branch, why) that couldn't be deleted.
    pub failed: Vec<(String, String)>,
}

impl Deleted {
    pub fn summary(&self) -> String {
        let mut s = format!("deleted {} branch{}", self.local.len(), if self.local.len() == 1 { "" } else { "es" });
        if !self.remote.is_empty() {
            s += &format!(" and {} on the remote", self.remote.len());
        }
        if !self.worktrees.is_empty() {
            s += &format!(", removed {} worktree{}", self.worktrees.len(), if self.worktrees.len() == 1 { "" } else { "s" });
        }
        if !self.failed.is_empty() {
            s += &format!("; {} failed: {}", self.failed.len(), self.failed.iter().map(|(b, e)| format!("{b} ({e})")).collect::<Vec<_>>().join(", "));
        }
        s
    }
}

impl Repo {
    /// Delete these cleanup candidates (against `base`), and with `remote`
    /// their branches on the remote. Only branches that are candidates now
    /// are deleted; with `plan`, nothing is unless the candidates are still
    /// exactly what that plan id was made from.
    /// Branches in another worktree go only with `remove_worktrees`: the
    /// worktree is removed first (`git worktree remove`, which refuses
    /// uncommitted or untracked files), and the branch only if that worked.
    #[allow(clippy::too_many_arguments)]
    pub fn delete_branches(&self, base: &str, names: &[String], remote: bool, remove_worktrees: bool, stale_days: i64, now: i64, plan: Option<&str>) -> Result<Deleted> {
        let list = candidates(self, base, stale_days, now)?;
        if let Some(p) = plan
            && plan_id(base, &list) != p
        {
            bail!("the branches changed since that list was made (plan {p}): list them again and show the user before deleting");
        }
        let mut done = Deleted::default();
        for name in names {
            let Some(c) = list.iter().find(|c| &c.name == name) else {
                done.failed.push((name.clone(), "not a cleanup candidate (current, protected, in the main worktree, recent or unknown)".into()));
                continue;
            };
            if let Some(w) = &c.worktree {
                let path = w.path.to_string_lossy().into_owned();
                if !remove_worktrees {
                    done.failed.push((name.clone(), format!("checked out in the worktree {path} (pass remove_worktrees to remove it too)")));
                    continue;
                }
                if !w.removable() {
                    done.failed.push((name.clone(), format!("its worktree {path} has uncommitted changes or is locked")));
                    continue;
                }
                let removed = if w.missing { self.run(&["worktree", "prune"]) } else { self.run(&["worktree", "remove", "--", &path]) };
                if let Err(e) = removed {
                    done.failed.push((name.clone(), format!("couldn't remove its worktree {path}: {}", e.0)));
                    continue;
                }
                done.worktrees.push(path.clone());
                done.ignored_deleted.extend(w.ignored.iter().map(|f| format!("{path}/{f}")));
            }
            // Only the ref, and only if it's still where it was checked: its
            // config (upstream) stays, so an undo brings it back as it was.
            // (`git branch -D` would drop the upstream too.)
            if let Err(e) = self.run(&["update-ref", "-m", "margin: branch cleanup", "-d", &format!("refs/heads/{name}"), &c.tip]) {
                done.failed.push((name.clone(), e.0));
                continue;
            }
            done.local.push(name.clone());
            if remote && let Some((r, b)) = c.remote_branch.as_deref().and_then(|u| u.split_once('/')) {
                match self.run(&["push", "--quiet", r, "--delete", b]) {
                    Ok(_) => done.remote.push(format!("{r}/{b}")),
                    Err(e) => done.failed.push((format!("{r}/{b}"), e.0)),
                }
            }
        }
        Ok(done)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn finds_merged_gone_and_old_branches_and_deletes_only_those() {
        let base_dir = std::env::temp_dir().join(format!("margin-cleanup-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&base_dir);
        std::fs::create_dir_all(&base_dir).unwrap();
        let d = base_dir.join("work");
        let git = |dir: &std::path::Path, args: &[&str], env: &[(&str, &str)]| {
            let o = std::process::Command::new("git").arg("-C").arg(dir).args(["-c", "init.defaultBranch=main", "-c", "commit.gpgsign=false", "-c", "protocol.version=0"]).args(args).envs(env.iter().copied()).output().unwrap();
            assert!(o.status.success(), "git {args:?}: {}", String::from_utf8_lossy(&o.stderr));
            String::from_utf8_lossy(&o.stdout).trim().to_string()
        };
        std::fs::create_dir_all(&d).unwrap();
        let g = |args: &[&str]| git(&d, args, &[]);
        let commit = |file: &str, msg: &str, date: Option<&str>| {
            std::fs::write(d.join(file), msg).unwrap();
            g(&["add", file]);
            let env: Vec<(&str, &str)> = date.map(|t| vec![("GIT_COMMITTER_DATE", t), ("GIT_AUTHOR_DATE", t)]).unwrap_or_default();
            git(&d, &["commit", "-qm", msg], &env);
        };
        g(&["init", "-q"]);
        g(&["config", "user.name", "Mina"]);
        g(&["config", "user.email", "m@e.com"]);
        g(&["config", "core.autocrlf", "false"]);
        commit("a", "init", None);
        g(&["switch", "-qc", "develop"]);
        // merged: in develop
        g(&["switch", "-qc", "feat/merged"]);
        commit("m", "merged work", None);
        g(&["switch", "-q", "develop"]);
        g(&["merge", "-q", "--no-ff", "-m", "merge", "feat/merged"]);
        // squash-merged, then its remote branch deleted
        let origin = base_dir.join("origin.git");
        git(&base_dir, &["init", "-q", "--bare", "origin.git"], &[]);
        g(&["remote", "add", "origin", origin.to_str().unwrap()]);
        g(&["switch", "-qc", "feat/squashed"]);
        commit("s", "squash me", None);
        g(&["push", "-q", "-u", "origin", "feat/squashed"]);
        g(&["switch", "-q", "develop"]);
        g(&["merge", "-q", "--squash", "feat/squashed"]);
        g(&["commit", "-qm", "squashed"]);
        g(&["push", "-q", "origin", "--delete", "feat/squashed"]);
        g(&["fetch", "-q", "--prune"]);
        // old, never pushed
        g(&["switch", "-qc", "spike/old", "main"]);
        commit("o", "old spike", Some("2020-01-01T00:00:00Z"));
        // recent, not merged: not offered; release branch and current: never
        g(&["switch", "-qc", "feat/recent", "develop"]);
        commit("r", "recent", None);
        g(&["branch", "release/1.0", "main"]);
        g(&["switch", "-q", "develop"]);

        let r = Repo::open(&d).unwrap();
        let now = crate::time_now();
        let list = candidates(&r, "develop", 90, now).unwrap();
        let got: Vec<(&str, Group, bool)> = list.iter().map(|c| (c.name.as_str(), c.group, c.safe)).collect();
        assert_eq!(got, [("feat/merged", Group::Merged, true), ("feat/squashed", Group::Gone, true), ("spike/old", Group::Stale, false)]);
        let old = list.iter().find(|c| c.name == "spike/old").unwrap();
        assert_eq!((old.unpushed, old.unmerged), (1, 1));
        assert_eq!(list[1].reasons("develop"), ["origin branch deleted", "all 1 change in develop"]);
        assert_eq!(old.reasons("develop"), ["1 change not in develop", "1 commit on no remote"]);
        assert_eq!(old.why("develop"), "No commits for a long time. 1 change is not in develop, and it's on no remote.");
        // the preview: the squashed branch's commit is marked as in develop; the old one's isn't
        let sq = preview(&r, "develop", &list[1].tip).unwrap();
        assert_eq!(sq.commits.iter().map(|c| (c.1.as_str(), c.2)).collect::<Vec<_>>(), [("squash me", true)]);
        let op = preview(&r, "develop", &old.tip).unwrap();
        assert_eq!((op.commits[0].2, op.files.iter().map(|f| f.0.as_str()).collect::<Vec<_>>()), (false, vec!["o"]));
        let mp = preview(&r, "develop", &list[0].tip).unwrap();
        assert!(mp.merged);
        assert_eq!(mp.commits.iter().map(|c| c.1.as_str()).collect::<Vec<_>>(), ["merged work"]);

        // a stale plan is refused; the right one deletes; non-candidates aren't touched
        let plan = plan_id("develop", &list);
        assert!(r.delete_branches("develop", &["feat/merged".into()], false, false, 90, now, Some("000000000000")).is_err());
        let done = r.delete_branches("develop", &["feat/merged".into(), "feat/squashed".into(), "feat/recent".into(), "main".into()], false, false, 90, now, Some(&plan)).unwrap();
        assert_eq!(done.local, ["feat/merged", "feat/squashed"]);
        assert_eq!(done.failed.iter().map(|f| f.0.as_str()).collect::<Vec<_>>(), ["feat/recent", "main"]);
        assert!(g(&["branch", "--list", "feat/merged"]).is_empty());
        assert!(!g(&["branch", "--list", "feat/recent"]).is_empty());
        // its upstream setting stays, so restoring the ref (undo) restores the branch as it was
        assert_eq!(g(&["config", "branch.feat/squashed.merge"]), "refs/heads/feat/squashed");
    }

    #[test]
    fn branches_in_other_worktrees_go_with_their_worktree_only_when_safe() {
        let root = std::env::temp_dir().join(format!("margin-cleanup-wt-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(&root).unwrap();
        let d = root.join("main");
        std::fs::create_dir_all(&d).unwrap();
        let g = |args: &[&str]| {
            let o = std::process::Command::new("git").arg("-C").arg(&d).args(["-c", "init.defaultBranch=main", "-c", "commit.gpgsign=false"]).args(args).output().unwrap();
            assert!(o.status.success(), "git {args:?}: {}", String::from_utf8_lossy(&o.stderr));
            String::from_utf8_lossy(&o.stdout).trim().to_string()
        };
        g(&["init", "-q"]);
        g(&["config", "user.name", "Mina"]);
        g(&["config", "user.email", "m@e.com"]);
        g(&["config", "core.autocrlf", "false"]);
        std::fs::write(d.join(".gitignore"), ".env\nnode_modules/\n").unwrap();
        std::fs::write(d.join("a"), "a").unwrap();
        g(&["add", "."]);
        g(&["commit", "-qm", "init"]);
        g(&["switch", "-qc", "develop"]);
        // merged branches, each in its own worktree, in different states
        for n in ["clean", "env", "modules", "dirty", "locked", "gone-folder"] {
            g(&["branch", &format!("feat/{n}")]);
            g(&["worktree", "add", "-q", root.join(format!("wt-{n}")).to_str().unwrap(), &format!("feat/{n}")]);
        }
        std::fs::write(root.join("wt-env/.env"), "SECRET=1").unwrap();
        std::fs::create_dir_all(root.join("wt-modules/node_modules/x")).unwrap();
        std::fs::write(root.join("wt-modules/node_modules/x/i.js"), "x").unwrap();
        std::fs::write(root.join("wt-dirty/new.txt"), "work").unwrap();
        g(&["worktree", "lock", root.join("wt-locked").to_str().unwrap(), "--reason", "on a USB disk"]);
        std::fs::remove_dir_all(root.join("wt-gone-folder")).unwrap();

        let r = Repo::open(&d).unwrap();
        let now = crate::time_now();
        let list = candidates(&r, "develop", 90, now).unwrap();
        let get = |n: &str| list.iter().find(|c| c.name == format!("feat/{n}")).unwrap();
        assert!(list.iter().all(|c| c.section() == Group::Worktree && c.group == Group::Merged));
        // ticked by default: clean, only rebuildable ignored files, folder gone
        assert!(get("clean").safe && get("modules").safe && get("gone-folder").safe);
        // a .env would be lost for good: offered, not ticked
        assert!(!get("env").safe && get("env").selectable());
        assert_eq!(get("env").worktree.as_ref().unwrap().precious(), [".env"]);
        assert!(get("env").reasons("develop").iter().any(|r| r == "ignored files deleted for good: .env"));
        // git won't remove these: can't even be ticked
        assert!(!get("dirty").selectable() && !get("locked").selectable());
        assert!(get("locked").reasons("develop").iter().any(|r| r == "worktree locked: on a USB disk"));

        // not without remove_worktrees; then the clean ones go, the dirty one is refused
        let names: Vec<String> = ["clean", "env", "modules", "dirty", "gone-folder"].iter().map(|n| format!("feat/{n}")).collect();
        let none = r.delete_branches("develop", &names, false, false, 90, now, None).unwrap();
        assert!(none.local.is_empty() && none.failed.len() == 5);
        let done = r.delete_branches("develop", &names, false, true, 90, now, None).unwrap();
        let mut local = done.local.clone();
        local.sort();
        assert_eq!(local, ["feat/clean", "feat/env", "feat/gone-folder", "feat/modules"]);
        assert_eq!(done.failed.iter().map(|f| f.0.as_str()).collect::<Vec<_>>(), ["feat/dirty"]);
        assert!(!root.join("wt-clean").exists() && !root.join("wt-env").exists());
        assert!(root.join("wt-dirty/new.txt").exists());
        assert!(done.ignored_deleted.iter().any(|f| f.ends_with("/.env")));
        assert!(g(&["worktree", "list"]).lines().all(|l| !l.contains("wt-gone-folder")));
    }
}
