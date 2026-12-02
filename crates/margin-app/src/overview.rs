//! All repositories at a glance: every open tab in one table, in place of
//! the history: branch and ahead / behind, uncommitted changes, the branch's
//! pull request and latest CI run, and when it was last fetched. Rows that
//! need attention (CI failed, a conflict, behind with local changes) are
//! marked and sorted first. Click a row to go to that tab.

use crate::i18n::tr;
use crate::app::Action;
use crate::theme;
use eframe::egui::{self, Align2, Color32, FontId, Rect, Sense, Stroke, Ui, pos2, vec2};
use margin_core::ci::Run;
use margin_core::github::{CiState, PrSummary};
use std::path::PathBuf;

/// One open repository, as the overview shows it.
pub struct Row {
    /// Its position in the tab strip.
    pub tab: usize,
    pub workdir: PathBuf,
    pub name: String,
    pub path: String,
    /// The branch (None: detached at `head`).
    pub branch: Option<String>,
    pub head: String,
    pub upstream: bool,
    pub ahead: u32,
    pub behind: u32,
    pub staged: usize,
    pub changed: usize,
    pub conflicts: usize,
    pub pr: Option<PrSummary>,
    /// The latest Actions run on the branch.
    pub ci: Option<Run>,
    pub fetched: Option<std::time::Instant>,
    /// Local branches, and worktrees (the main one included).
    pub branches: Option<usize>,
    pub worktrees: Option<usize>,
    /// Its status is being read, or it's being fetched.
    pub busy: bool,
}

impl Row {
    /// CI failed, a merge conflict, or behind its upstream with local changes.
    pub fn attention(&self) -> bool {
        self.ci_failed() || self.conflicts > 0 || (self.behind > 0 && self.staged + self.changed > 0)
    }
    fn ci_failed(&self) -> bool {
        self.ci.as_ref().is_some_and(|r| r.status == "completed" && matches!(r.conclusion.as_deref(), Some("failure" | "timed_out" | "startup_failure")))
    }
    fn dirty(&self) -> usize {
        self.staged + self.changed + self.conflicts
    }
}

#[derive(Clone, Copy, PartialEq, Default)]
pub enum Filter {
    #[default]
    All,
    Attention,
    Changes,
    Behind,
    OpenPr,
}

#[derive(Clone, Copy, PartialEq, Default)]
pub enum Sort {
    /// Needs attention first, then the most changes.
    #[default]
    Attention,
    Name,
    Changes,
    Fetched,
    Branches,
    Worktrees,
}

#[derive(Default)]
pub struct State {
    pub filter: Filter,
    pub sort: Sort,
}

impl Filter {
    fn keeps(self, r: &Row) -> bool {
        match self {
            Filter::All => true,
            Filter::Attention => r.attention(),
            Filter::Changes => r.dirty() > 0,
            Filter::Behind => r.behind > 0,
            Filter::OpenPr => r.pr.as_ref().is_some_and(|p| p.state == "OPEN"),
        }
    }
}

fn ago(t: std::time::Instant) -> String {
    let s = t.elapsed().as_secs();
    match s {
        0..60 => tr("just now").into(),
        60..3600 => tf!("{n}m ago", n = s / 60),
        3600..86400 => tf!("{n}h ago", n = s / 3600),
        _ => tf!("{n}d ago", n = s / 86400),
    }
}

pub fn show(ui: &mut Ui, st: &mut State, rows: &[Row], actions: &mut Vec<Action>) {
    let typing = ui.memory(|m| m.focused().is_some());
    if !typing && ui.input(|i| i.key_pressed(egui::Key::Escape)) {
        actions.push(Action::CloseOverview);
    }
    // ---- header: title, filters with counts, Fetch all
    ui.add_space(8.0);
    ui.horizontal_wrapped(|ui| {
        ui.label(egui::RichText::new(tr("All repositories")).strong().size(16.0));
        ui.add_space(10.0);
        use crate::widgets::{Seg, segmented};
        let count = |f: Filter| rows.iter().filter(|r| f.keeps(r)).count();
        let filters = [(Filter::All, tr("All")), (Filter::Attention, tr("Needs attention")), (Filter::Changes, tr("Changes")), (Filter::Behind, tr("Behind")), (Filter::OpenPr, tr("Open PR"))];
        let segs: Vec<Seg> = filters.iter().map(|(f, l)| Seg::new(None, format!("{l} {}", count(*f)))).collect();
        if let Some(i) = segmented(ui, &segs, filters.iter().position(|(f, _)| *f == st.filter)) {
            st.filter = filters[i].0;
        }
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            if ui.button(tr("Fetch all")).on_hover_text(tr("Fetch every open repository (with prune), in the background")).clicked() {
                actions.push(Action::OverviewFetch(None));
            }
        });
    });
    ui.add_space(6.0);

    let mut shown: Vec<&Row> = rows.iter().filter(|r| st.filter.keeps(r)).collect();
    match st.sort {
        Sort::Attention => shown.sort_by_key(|r| (!r.attention(), std::cmp::Reverse(r.dirty()), r.tab)),
        Sort::Name => shown.sort_by_key(|r| r.name.to_lowercase()),
        Sort::Changes => shown.sort_by_key(|r| (std::cmp::Reverse(r.dirty()), r.tab)),
        Sort::Fetched => shown.sort_by_key(|r| (r.fetched.map_or(u64::MAX, |t| t.elapsed().as_secs()), r.tab)),
        Sort::Branches => shown.sort_by_key(|r| (std::cmp::Reverse(r.branches.unwrap_or(0)), r.tab)),
        Sort::Worktrees => shown.sort_by_key(|r| (std::cmp::Reverse(r.worktrees.unwrap_or(0)), r.tab)),
    }

    let font = FontId::proportional(ui.style().text_styles[&egui::TextStyle::Body].size);
    let small = FontId::proportional(font.size - 1.5);
    let mono = FontId::monospace(small.size);
    let w = ui.available_width();
    let narrow = w < 640.0;
    let row_h = (font.size * 2.0 + 16.0).round();
    // column starts (fractions of the width, less room for the row buttons
    // on the right) and headers
    const BUTTONS: f32 = 150.0;
    let span = (w - 20.0 - BUTTONS).max(200.0);
    let cols: [(f32, &str, Option<Sort>); 8] = [
        (0.0, tr("Repository"), Some(Sort::Name)),
        (0.17, tr("Branch"), None),
        (0.37, tr("Branches"), Some(Sort::Branches)),
        (0.45, tr("Worktrees"), Some(Sort::Worktrees)),
        (0.54, tr("Working tree"), Some(Sort::Changes)),
        (0.68, tr("Pull request"), None),
        (0.82, "CI", None),
        (0.94, tr("Fetched"), Some(Sort::Fetched)),
    ];

    if !narrow {
        let (hr, _) = ui.allocate_exact_size(vec2(w, 22.0), Sense::hover());
        for (i, (fx, label, sort)) in cols.iter().enumerate() {
            let x = hr.left() + 10.0 + fx * span;
            let on = *sort == Some(st.sort);
            let text = if on { format!("{label} ↓") } else { label.to_string() };
            let r = Rect::from_min_size(pos2(x, hr.top()), vec2(100.0, 22.0));
            let color = if on { theme::ACCENT() } else { theme::TEXT_DIM() };
            ui.painter().text(pos2(x, hr.center().y), Align2::LEFT_CENTER, text, small.clone(), color);
            if let Some(s) = sort {
                let resp = ui.interact(r, egui::Id::unique(("ov-sort", i)), Sense::click()).on_hover_text(tr("Sort by this (again: needs attention first)"));
                if resp.clicked() {
                    st.sort = if st.sort == *s { Sort::Attention } else { *s };
                }
            }
        }
        ui.painter().hline(hr.x_range(), hr.bottom(), Stroke::new(1.0, theme::BG_DARK()));
    }

    egui::ScrollArea::vertical().auto_shrink([false, false]).show(ui, |ui| {
        ui.spacing_mut().item_spacing.y = 0.0;
        if shown.is_empty() {
            ui.add_space(16.0);
            ui.weak(if rows.is_empty() { tr("No repositories open.") } else { tr("Nothing here: every repository in this list is clean and up to date.") });
        }
        let h = if narrow { row_h + 6.0 } else { row_h };
        for (k, r) in shown.iter().enumerate() {
            let (rect, resp) = ui.allocate_exact_size(vec2(w, h), Sense::click());
            let p = ui.painter_at(rect);
            let hovered = resp.hovered();
            if hovered {
                p.rect_filled(rect, 0.0, theme::HOVER());
            } else if k % 2 == 1 {
                p.rect_filled(rect, 0.0, theme::BG_ROW_ALT());
            }
            if r.attention() {
                p.rect_filled(Rect::from_min_size(rect.min, vec2(3.0, h)), 0.0, theme::ERROR());
            }
            let x0 = rect.left() + 10.0;
            let col = |i: usize| x0 + cols[i].0 * span;
            let colw = |i: usize| if i + 1 < cols.len() { (cols[i + 1].0 - cols[i].0) * span - 10.0 } else { span - cols[i].0 * span + 8.0 };
            let (y1, y2) = (rect.top() + h * 0.32, rect.top() + h * 0.70);
            let line = |pos: egui::Pos2, max: f32, parts: Vec<(String, FontId, Color32)>| {
                let mut job = egui::text::LayoutJob::default();
                for (t, f, c) in parts {
                    job.append(&t, 0.0, egui::TextFormat::simple(f, c));
                }
                job.wrap.max_width = max.max(10.0);
                job.wrap.max_rows = 1;
                job.wrap.break_anywhere = true;
                let g = p.layout_job(job);
                p.galley(pos2(pos.x, pos.y - g.size().y / 2.0), g, theme::TEXT());
            };
            let (dim, text) = (theme::TEXT_DIM(), theme::TEXT());
            // pieces of each cell
            let branch: Vec<(String, FontId, Color32)> = {
                let mut v = vec![(r.branch.clone().unwrap_or_else(|| tf!("detached at {sha}", sha = &r.head[..8.min(r.head.len())])), mono.clone(), text)];
                if !r.upstream && r.branch.is_some() {
                    v.push((tr("  no upstream").into(), small.clone(), dim));
                }
                if r.ahead > 0 {
                    v.push((format!("  ↑{}", r.ahead), small.clone(), theme::lane(1)));
                }
                if r.behind > 0 {
                    v.push((format!("  ↓{}", r.behind), small.clone(), theme::ACCENT()));
                }
                v
            };
            let tree: Vec<(String, FontId, Color32)> = {
                let mut v = vec![];
                if r.conflicts > 0 {
                    v.push((tfn!(r.conflicts, "{n} conflict", "{n} conflicts"), small.clone(), theme::ERROR()));
                }
                if r.staged > 0 {
                    v.push((tf!("{n} staged", n = r.staged), small.clone(), text));
                }
                if r.changed > 0 {
                    v.push((tf!("{n} changed", n = r.changed), small.clone(), text));
                }
                if v.is_empty() {
                    v.push(((if r.busy { "…" } else { tr("clean") }).into(), small.clone(), dim));
                }
                let mut out = vec![];
                for (i, x) in v.into_iter().enumerate() {
                    if i > 0 {
                        out.push((" · ".into(), small.clone(), dim));
                    }
                    out.push(x);
                }
                out
            };
            let pr: Vec<(String, FontId, Color32)> = match &r.pr {
                Some(pr) => {
                    let (label, tone) = pr.readiness();
                    let ci = match pr.ci {
                        CiState::Success => (" ●", theme::ADDED()),
                        CiState::Failure => (" ●", theme::ERROR()),
                        CiState::Pending => (" ●", theme::ACCENT()),
                        CiState::None => ("", dim),
                    };
                    vec![(format!("#{}", pr.number), small.clone(), crate::pr_view::tone_color(tone)), (ci.0.into(), small.clone(), ci.1), (format!("  {label}"), small.clone(), dim)]
                }
                None => vec![("—".into(), small.clone(), dim)],
            };
            let ci: Vec<(String, FontId, Color32)> = match &r.ci {
                Some(run) => {
                    let (mark, c) = match (run.status.as_str(), run.conclusion.as_deref()) {
                        ("completed", Some("success")) => ("✓", theme::ADDED()),
                        ("completed", Some("failure" | "timed_out" | "startup_failure")) => ("✗", theme::ERROR()),
                        ("completed", _) => ("–", dim),
                        _ => ("●", theme::ACCENT()),
                    };
                    let what = if run.status == "completed" { run.conclusion.clone().unwrap_or_default().replace('_', " ") } else { run.status.replace('_', " ") };
                    vec![(format!("{mark} {}", run.name), small.clone(), c), (format!("  {what}"), small.clone(), dim)]
                }
                None => vec![("—".into(), small.clone(), dim)],
            };
            let fetched = vec![(r.fetched.map_or("—".into(), ago), small.clone(), dim)];
            let count = |n: Option<usize>, quiet: usize| match n {
                Some(n) => vec![(n.to_string(), small.clone(), if n > quiet { text } else { dim })],
                None => vec![("—".into(), small.clone(), dim)],
            };
            // (a single worktree, the main one, is the usual case: dimmed)
            let (branches, worktrees) = (count(r.branches, 0), count(r.worktrees, 1));

            if narrow {
                line(pos2(x0, rect.top() + h * 0.28), w * 0.4, vec![(r.name.clone(), font.clone(), text)]);
                line(pos2(x0 + w * 0.42, rect.top() + h * 0.28), w * 0.55, branch);
                let mut second = tree;
                let plural = |n: usize, one: &str, many: &str| format!("{n} {}", if n == 1 { one } else { many });
                second.push((format!("   {}", plural(r.branches.unwrap_or(0), "branch", "branches")), small.clone(), dim));
                if r.worktrees.unwrap_or(1) > 1 {
                    second.push((format!(" · {}", plural(r.worktrees.unwrap_or(1), "worktree", "worktrees")), small.clone(), dim));
                }
                for part in [pr, ci] {
                    second.push(("   ".into(), small.clone(), dim));
                    second.extend(part);
                }
                line(pos2(x0, rect.top() + h * 0.70), w - 24.0, second);
            } else {
                line(pos2(col(0), y1), colw(0), vec![(r.name.clone(), font.clone(), text)]);
                line(pos2(col(0), y2), colw(0), vec![(r.path.clone(), small.clone(), dim)]);
                let mid = rect.center().y;
                line(pos2(col(1), mid), colw(1), branch);
                line(pos2(col(2), mid), colw(2), branches);
                line(pos2(col(3), mid), colw(3), worktrees);
                line(pos2(col(4), mid), colw(4), tree);
                line(pos2(col(5), mid), colw(5), pr);
                line(pos2(col(6), mid), colw(6), ci);
                line(pos2(col(7), mid), colw(7), fetched);
            }
            // row buttons on hover: Fetch, and Pull when behind
            let mut on_button = false;
            if hovered || ui.rect_contains_pointer(rect) {
                let mut bx = rect.right() - 8.0;
                let mut buttons = vec![(tr("Fetch").to_string(), Action::OverviewFetch(Some(r.workdir.clone())))];
                if r.behind > 0 && r.branch.is_some() {
                    buttons.insert(0, (tf!("Pull ↓{n}", n = r.behind), Action::OverviewPull(r.workdir.clone())));
                }
                for (label, a) in buttons.into_iter().rev() {
                    let tw = ui.fonts_mut(|f| f.layout_no_wrap(label.clone(), small.clone(), Color32::WHITE).size().x) + 16.0;
                    let br = Rect::from_min_size(pos2(bx - tw, rect.center().y - 11.0), vec2(tw, 22.0));
                    bx -= tw + 6.0;
                    let b = ui.interact(br, egui::Id::unique(("ov-btn", r.tab, label.as_str())), Sense::click());
                    on_button |= b.hovered();
                    p.rect_filled(br, 4.0, theme::BG());
                    p.rect_stroke(br, 4.0, Stroke::new(1.0, if b.hovered() { theme::ACCENT() } else { theme::TEXT_DIM().gamma_multiply(0.5) }), egui::StrokeKind::Inside);
                    p.text(br.center(), Align2::CENTER_CENTER, label, small.clone(), text);
                    if b.clicked() {
                        actions.push(a);
                    }
                }
            }
            if r.busy {
                p.text(pos2(rect.right() - 8.0, rect.top() + 8.0), Align2::RIGHT_TOP, "…", small.clone(), dim);
            }
            let resp = if r.attention() {
                let why = [
                    r.ci_failed().then_some("CI failed"),
                    (r.conflicts > 0).then_some(tr("merge conflict")),
                    (r.behind > 0 && r.staged + r.changed > 0).then_some(tr("behind its upstream with local changes")),
                ];
                resp.on_hover_text(tf!("Needs attention: {why}\nClick to open", why = why.into_iter().flatten().collect::<Vec<_>>().join(", ")))
            } else {
                resp.on_hover_text(tr("Click to open"))
            };
            if resp.clicked() && !on_button {
                actions.push(Action::SwitchTab(r.tab));
            }
            ui.painter().hline(rect.x_range(), rect.bottom(), Stroke::new(1.0, theme::BG_DARK()));
        }
        ui.add_space(8.0);
        let n = rows.iter().filter(|r| r.attention()).count();
        ui.label(egui::RichText::new(format!("{} · {}", tfn!(rows.len(), "{n} open repository", "{n} open repositories"), tfn!(n, "{n} needs attention · Esc or a row to go back", "{n} need attention · Esc or a row to go back"))).small().color(theme::TEXT_DIM()));
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    fn row() -> Row {
        Row { tab: 0, workdir: PathBuf::new(), name: "app".into(), path: String::new(), branch: Some("main".into()), head: String::new(), upstream: true, ahead: 0, behind: 0, staged: 0, changed: 0, conflicts: 0, pr: None, ci: None, fetched: None, branches: Some(1), worktrees: Some(1), busy: false }
    }
    fn run(status: &str, conclusion: Option<&str>) -> Run {
        Run { id: 1, attempt: 1, name: "CI".into(), branch: "main".into(), title: String::new(), status: status.into(), conclusion: conclusion.map(str::to_string), url: String::new(), actor: String::new(), triggered_by: String::new() }
    }

    #[test]
    fn what_needs_attention() {
        assert!(!row().attention());
        // behind alone is fine; behind with local changes isn't
        assert!(!Row { behind: 2, ..row() }.attention());
        assert!(Row { behind: 2, changed: 1, ..row() }.attention());
        assert!(Row { conflicts: 1, ..row() }.attention());
        assert!(Row { ci: Some(run("completed", Some("failure"))), ..row() }.attention());
        assert!(!Row { ci: Some(run("in_progress", None)), ..row() }.attention());
        assert!(!Row { ci: Some(run("completed", Some("cancelled"))), ..row() }.attention());
        // filters
        assert!(Filter::Changes.keeps(&Row { staged: 1, ..row() }) && !Filter::Changes.keeps(&row()));
        assert!(Filter::Behind.keeps(&Row { behind: 1, ..row() }));
    }
}
