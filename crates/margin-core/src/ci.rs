//! CI notifications: which GitHub Actions runs just finished.
//!
//! Margin asks for a repository's latest workflow runs every minute (a
//! conditional request: free when nothing changed) and feeds them to a
//! [`CiWatch`], which remembers what it has seen and reports the runs of
//! yours that finished since the last look. The first look only takes note,
//! so opening a repository doesn't replay old results.

use serde_json::Value;
use std::collections::HashMap;

/// One workflow run (one attempt of it).
#[derive(Debug, Clone, PartialEq)]
pub struct Run {
    pub id: u64,
    pub attempt: u32,
    /// The workflow's name ("CI").
    pub name: String,
    pub branch: String,
    /// The commit or PR title it ran for.
    pub title: String,
    /// "queued", "in_progress", "completed", …
    pub status: String,
    /// When completed: "success", "failure", "cancelled", "timed_out", …
    pub conclusion: Option<String>,
    pub url: String,
    /// Who started it, and who started this attempt (a re-run).
    pub actor: String,
    pub triggered_by: String,
}

/// How a finished run ended, as far as notifications go.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Outcome {
    Passed,
    Failed,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Finished {
    pub run: Run,
    pub outcome: Outcome,
}

/// The runs of `GET /repos/{owner}/{repo}/actions/runs`.
pub fn parse_runs(v: &Value) -> Vec<Run> {
    let s = |x: &Value| x.as_str().unwrap_or("").to_string();
    v["workflow_runs"]
        .as_array()
        .map(|a| {
            a.iter()
                .filter_map(|r| {
                    Some(Run {
                        id: r["id"].as_u64()?,
                        attempt: r["run_attempt"].as_u64().unwrap_or(1) as u32,
                        name: s(&r["name"]),
                        branch: s(&r["head_branch"]),
                        title: s(&r["display_title"]),
                        status: s(&r["status"]),
                        conclusion: r["conclusion"].as_str().map(str::to_string),
                        url: s(&r["html_url"]),
                        actor: s(&r["actor"]["login"]),
                        triggered_by: s(&r["triggering_actor"]["login"]),
                    })
                })
                .collect()
        })
        .unwrap_or_default()
}

/// What one repository's runs looked like at the last look.
#[derive(Debug, Default)]
pub struct CiWatch {
    /// (run id, attempt) → completed.
    seen: HashMap<(u64, u32), bool>,
    primed: bool,
    /// The last answer's ETag, for the next conditional request.
    pub etag: Option<String>,
    /// The runs as last seen, newest first.
    pub runs: Vec<Run>,
}

impl CiWatch {
    /// Take in the latest runs; returns those of `me` (who started the run
    /// or this attempt of it) that finished since the last look, passed or
    /// failed. Cancelled and skipped runs aren't reported.
    pub fn update(&mut self, runs: &[Run], me: &str) -> Vec<Finished> {
        let mut out = vec![];
        for r in runs {
            let key = (r.id, r.attempt);
            let done = r.status == "completed";
            let was_done = self.seen.get(&key).copied().unwrap_or(false);
            let mine = !me.is_empty() && (r.actor.eq_ignore_ascii_case(me) || r.triggered_by.eq_ignore_ascii_case(me));
            if self.primed && done && !was_done && mine {
                let outcome = match r.conclusion.as_deref() {
                    Some("success") => Some(Outcome::Passed),
                    Some("failure" | "timed_out" | "startup_failure") => Some(Outcome::Failed),
                    _ => None,
                };
                if let Some(outcome) = outcome {
                    out.push(Finished { run: r.clone(), outcome });
                }
            }
        }
        // remember only what's on the page now (it's the newest runs)
        self.seen = runs.iter().map(|r| ((r.id, r.attempt), r.status == "completed")).collect();
        self.primed = true;
        self.runs = runs.to_vec();
        out
    }

    /// The newest run on `branch`, as last seen.
    pub fn latest_on(&self, branch: &str) -> Option<&Run> {
        self.runs.iter().find(|r| r.branch == branch)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn run(id: u64, attempt: u32, status: &str, conclusion: Option<&str>, actor: &str) -> Value {
        json!({ "id": id, "run_attempt": attempt, "name": "CI", "head_branch": "feat/login", "display_title": "Add login",
                "status": status, "conclusion": conclusion, "html_url": format!("https://github.com/o/r/actions/runs/{id}"),
                "actor": { "login": actor }, "triggering_actor": { "login": actor } })
    }
    fn page(runs: Vec<Value>) -> Vec<Run> {
        parse_runs(&json!({ "workflow_runs": runs }))
    }

    #[test]
    fn reports_my_runs_that_finish_after_the_first_look() {
        let mut w = CiWatch::default();
        // first look: an old failure and a running build; nothing reported
        assert!(w.update(&page(vec![run(1, 1, "completed", Some("failure"), "mina"), run(2, 1, "in_progress", None, "mina")]), "mina").is_empty());
        // nothing changed
        assert!(w.update(&page(vec![run(1, 1, "completed", Some("failure"), "mina"), run(2, 1, "in_progress", None, "mina")]), "mina").is_empty());
        // the build fails; someone else's run passes; a cancelled one of mine
        let f = w.update(
            &page(vec![run(4, 1, "completed", Some("cancelled"), "mina"), run(3, 1, "completed", Some("success"), "jo"), run(2, 1, "completed", Some("failure"), "mina"), run(1, 1, "completed", Some("failure"), "mina")]),
            "Mina",
        );
        assert_eq!(f.len(), 1);
        assert_eq!((f[0].run.id, f[0].outcome, f[0].run.branch.as_str()), (2, Outcome::Failed, "feat/login"));
        // reported once only
        assert!(w.update(&page(vec![run(2, 1, "completed", Some("failure"), "mina")]), "mina").is_empty());
        // a re-run (attempt 2) that passes is reported again; a quick run that
        // started and finished between two looks too
        let f = w.update(&page(vec![run(5, 1, "completed", Some("success"), "mina"), run(2, 2, "completed", Some("success"), "mina")]), "mina");
        assert_eq!(f.iter().map(|x| (x.run.id, x.run.attempt, x.outcome)).collect::<Vec<_>>(), [(5, 1, Outcome::Passed), (2, 2, Outcome::Passed)]);
    }
}
