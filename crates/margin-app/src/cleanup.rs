//! Branch cleanup, in place of the history: local branches that can go,
//! grouped (merged / gone on remote / old) with the reason on each row,
//! ticked by default only when nothing would be lost. Delete first shows a
//! confirmation listing exactly what goes (see `Dialog::CleanupConfirm`).

use crate::i18n::tr;
use crate::app::{Action, RepoView};
use crate::theme;
use eframe::egui::{self, Color32, RichText, Ui};
use margin_core::cleanup::{Candidate, Group};
use margin_core::notes::NoteTarget;
use std::collections::HashSet;

pub struct Cleanup {
    pub base: String,
    pub generation: u64,
    pub list: Option<Result<Vec<Candidate>, String>>,
    pub selected: HashSet<String>,
    pub filter: String,
    /// Also delete their branches on the remote.
    pub remote: bool,
    /// The branch shown on the right: its preview, and the commit whose diff is shown.
    pub focus: Option<String>,
    pub preview: Option<Result<margin_core::cleanup::Preview, String>>,
    pub commit: Option<String>,
    pub diff: crate::diff_view::DiffView,
}

/// How old a branch must be to count as old (no commits for this long).
pub const STALE_DAYS: i64 = 90;

impl Cleanup {
    pub fn new(base: String, generation: u64) -> Cleanup {
        Cleanup { base, generation, list: None, selected: HashSet::new(), filter: String::new(), remote: false, focus: None, preview: None, commit: None, diff: Default::default() }
    }

    /// New candidates: the safe ones ticked, the rest not.
    pub fn set(&mut self, list: Result<Vec<Candidate>, String>) {
        if let Ok(l) = &list {
            self.selected = l.iter().filter(|c| c.safe).map(|c| c.name.clone()).collect();
        }
        self.list = Some(list);
    }
}

fn ago(t: i64) -> String {
    let d = (margin_core::time_now() - t).max(0) / 86_400;
    match d {
        0 => "today".into(),
        1 => "yesterday".into(),
        2..=59 => tf!("{d} days ago", d = d),
        60..=729 => tf!("{n} months ago", n = d / 30),
        _ => tf!("{n} years ago", n = d / 365),
    }
}

/// A few names, then "and N more".
fn shorten(items: &[&str]) -> String {
    let shown: Vec<&str> = items.iter().take(3).copied().collect();
    let more = items.len().saturating_sub(3);
    if more > 0 { tf!("{names} and {more} more", names = shown.join(", "), more = more) } else { shown.join(", ") }
}

/// The candidate's reasons as pills, translated, each with the colour of its
/// English wording (the core's `reasons`, which the MCP report uses too).
fn reasons(c: &Candidate, base: &str) -> Vec<(String, Color32)> {
    let mut r = vec![];
    match c.group {
        Group::Worktree => {}
        Group::Merged => r.push(tf!("in {base}", base = base)),
        Group::Gone => {
            r.push(tr("origin branch deleted").to_string());
            if c.unmerged == 0 {
                r.push(tfn!(c.commits, "all {n} change in {base}", "all {n} changes in {base}", base = base));
            } else {
                r.push(tf!("{unmerged} of {n} changes not in {base}", unmerged = c.unmerged, n = c.commits, base = base));
            }
        }
        Group::Stale => {
            if c.unmerged > 0 {
                r.push(tfn!(c.unmerged, "{n} change not in {base}", "{n} changes not in {base}", base = base));
            }
        }
    }
    if c.unpushed > 0 {
        r.push(tfn!(c.unpushed, "{n} commit on no remote", "{n} commits on no remote"));
    }
    if let Some(w) = &c.worktree {
        if w.missing {
            r.push(tr("worktree folder already gone").to_string());
        } else if let Some(why) = &w.locked {
            r.push(if why.is_empty() { tr("worktree locked").to_string() } else { tf!("worktree locked: {why}", why = why) });
        } else if w.dirty > 0 {
            r.push(tfn!(w.dirty, "{n} uncommitted change in its worktree", "{n} uncommitted changes in its worktree"));
        }
        let precious = w.precious();
        if !precious.is_empty() {
            r.push(tf!("ignored files deleted for good: {files}", files = shorten(&precious)));
        } else if !w.ignored.is_empty() && !w.missing {
            r.push(tf!("rebuildable: {files}", files = shorten(&w.ignored.iter().map(String::as_str).collect::<Vec<_>>())));
        }
    }
    // colours follow the English wording, in the same order
    let tones: Vec<Color32> = c.reasons(base).iter().map(|e| tone(e)).collect();
    r.into_iter().enumerate().map(|(i, t)| (t, tones.get(i).copied().unwrap_or_else(|| theme::lane(1)))).collect()
}

/// Why the branch can go (or what would be lost), translated: the core's `why`.
pub fn why(c: &Candidate, base: &str) -> String {
    let lost = c.unpushed > 0;
    let mut s = match c.group {
        Group::Merged => tf!("Every commit is in {base}.", base = base),
        Group::Gone if c.unmerged == 0 => tf!("Its branch on the remote was deleted; its changes are in {base} (squash- or rebase-merged).", base = base),
        Group::Gone if lost => tf!("Its branch on the remote was deleted, but {unmerged} of its {n} changes never reached {base}, and they're on no remote.", unmerged = c.unmerged, n = c.commits, base = base),
        Group::Gone => tf!("Its branch on the remote was deleted, but {unmerged} of its {n} changes never reached {base}.", unmerged = c.unmerged, n = c.commits, base = base),
        Group::Stale if c.unmerged == 0 => tf!("No commits for a long time; its changes are in {base}.", base = base),
        Group::Stale if lost => tfn!(c.unmerged, "No commits for a long time. {n} change is not in {base}, and it's on no remote.", "No commits for a long time. {n} changes are not in {base}, and they're on no remote.", base = base),
        Group::Stale => tfn!(c.unmerged, "No commits for a long time. {n} change is not in {base}.", "No commits for a long time. {n} changes are not in {base}.", base = base),
        Group::Worktree => String::new(),
    };
    if let Some(w) = &c.worktree {
        let path = w.path.file_name().map_or_else(|| w.path.display().to_string(), |n| n.to_string_lossy().into_owned());
        let precious = w.precious();
        s.push(' ');
        s += &if w.missing {
            tf!("Its worktree folder ({path}) is already gone; only git's record of it is removed.", path = path)
        } else if let Some(r) = w.locked.as_ref().filter(|r| !r.is_empty()) {
            tf!("Its worktree {path} is locked ({why}): unlock it first.", path = path, why = r)
        } else if w.locked.is_some() {
            tf!("Its worktree {path} is locked: unlock it first.", path = path)
        } else if w.dirty > 0 {
            tf!("Its worktree {path} has uncommitted changes: commit, stash or discard them first.", path = path)
        } else if !precious.is_empty() {
            tf!("Its worktree {path} is removed too, with files git ignores that can't be recovered: {files}.", path = path, files = shorten(&precious))
        } else {
            tf!("Its worktree {path} is removed too.", path = path)
        };
    }
    s.trim().to_string()
}

/// A section's name: the core's group label, translated.
fn group_name(g: Group) -> &'static str {
    match g {
        Group::Merged => tr("Merged"),
        Group::Gone => tr("Gone on remote"),
        Group::Stale => tr("Old, not merged"),
        Group::Worktree => tr("In a worktree"),
    }
}

/// A reason's colour: fine (green), worth a look (amber), loses work (red).
fn tone(reason: &str) -> Color32 {
    if reason.contains("no remote") || reason.contains("uncommitted") || reason.contains("locked") || reason.contains("for good") {
        theme::ERROR()
    } else if reason.contains("not in") {
        theme::ACCENT()
    } else if reason.starts_with("in ") || reason.starts_with("all ") {
        theme::ADDED()
    } else if reason.starts_with("rebuildable") {
        theme::TEXT_DIM()
    } else {
        theme::lane(1)
    }
}

/// `open_tabs`: folders open as tabs in Margin (a worktree removed with its
/// branch closes its tab first).
pub fn show(ui: &mut Ui, rv: &mut RepoView, bases: &[String], open_tabs: &[std::path::PathBuf], prefs: &mut crate::diff_view::DiffPrefs, actions: &mut Vec<Action>) {
    let has_note = |rv: &RepoView, b: &str| rv.has_note(&NoteTarget::Branch(b.to_string()));
    let notes: HashSet<String> = match rv.cleanup.as_ref().and_then(|c| c.list.as_ref()) {
        Some(Ok(l)) => l.iter().filter(|c| has_note(rv, &c.name)).map(|c| c.name.clone()).collect(),
        _ => HashSet::new(),
    };
    let Some(cl) = rv.cleanup.as_mut() else { return };
    let typing = ui.memory(|m| m.focused().is_some());

    // ---- header: base, filter, back
    egui::Panel::top("cleanup_head").show(ui, |ui| {
        ui.add_space(4.0);
        ui.horizontal_wrapped(|ui| {
            if ui.button(tr("‹ History")).on_hover_text(tr("Back to the history (Esc)")).clicked() || (!typing && ui.input(|i| i.key_pressed(egui::Key::Escape))) {
                actions.push(Action::CloseCleanup);
            }
            ui.add_space(6.0);
            ui.label(RichText::new(tr("Clean up branches")).strong());
            ui.label(RichText::new(tr("compared with")).color(theme::TEXT_DIM()));
            let mut base = cl.base.clone();
            egui::ComboBox::from_id_salt("cleanup_base").selected_text(RichText::new(&base).monospace()).show_ui(ui, |ui| {
                for b in bases {
                    ui.selectable_value(&mut base, b.clone(), RichText::new(b).monospace());
                }
            });
            if base != cl.base {
                actions.push(Action::LoadCleanup(base));
            }
            ui.add(egui::TextEdit::singleline(&mut cl.filter).hint_text(tr("Filter branches…")).desired_width(180.0));
        });
        ui.add_space(4.0);
    });

    let list = match &cl.list {
        None => {
            egui::CentralPanel::default().show(ui, |ui| {
                ui.horizontal(|ui| {
                    ui.spinner();
                    ui.weak(tr("Checking every branch against the base…"));
                });
            });
            return;
        }
        Some(Err(e)) => {
            let e = e.clone();
            egui::CentralPanel::default().show(ui, |ui| {
                ui.colored_label(theme::ERROR(), e);
            });
            return;
        }
        Some(Ok(l)) => l.clone(),
    };
    let q = cl.filter.to_lowercase();
    let visible: Vec<&Candidate> = list.iter().filter(|c| q.is_empty() || c.name.to_lowercase().contains(&q)).collect();

    // ---- footer: remote option, count, Delete
    egui::Panel::bottom("cleanup_foot").show(ui, |ui| {
        ui.add_space(6.0);
        ui.horizontal_wrapped(|ui| {
            let any_remote = list.iter().any(|c| cl.selected.contains(&c.name) && c.remote_branch.is_some());
            ui.add_enabled_ui(any_remote || cl.remote, |ui| {
                ui.checkbox(&mut cl.remote, tr("Also delete their branches on the remote")).on_hover_text(tr("git push --delete for each selected branch that still has one. This can't be undone from Margin."));
            });
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                let picked: Vec<String> = list.iter().filter(|c| cl.selected.contains(&c.name)).map(|c| c.name.clone()).collect();
                let n = picked.len();
                let label = if n == 0 { tr("Delete").to_string() } else { tfn!(n, "Delete {n} branch", "Delete {n} branches") };
                let btn = egui::Button::new(RichText::new(label).color(if n > 0 { Color32::WHITE } else { theme::TEXT_DIM() }).strong()).fill(if n > 0 { theme::ERROR() } else { theme::BG_DARK() });
                if ui.add_enabled(n > 0, btn).on_hover_text(tr("Shows exactly what will be deleted first")).clicked() {
                    actions.push(Action::CleanupConfirm);
                }
                if n > 0 {
                    ui.label(RichText::new(tf!("{n} selected", n = n)).color(theme::TEXT_DIM()));
                }
            });
        });
        ui.add_space(6.0);
    });

    // ---- right: what's on the focused branch
    if !list.is_empty() {
        let max = (ui.available_width() * 0.62).max(320.0);
        let panel = egui::Panel::right("cleanup_preview").resizable(true).default_size(crate::widgets::panel_size(ui, "cleanup_preview", ui.available_width() * 0.48)).min_size(300.0).max_size(crate::widgets::panel_max(ui, "cleanup_preview", max)).show(ui, |ui| {
            preview_pane(ui, cl, &list, prefs, actions);
        });
        crate::widgets::remember_panel(ui, "cleanup_preview", panel.response.rect.width());
    }

    egui::CentralPanel::default().show(ui, |ui| {
        if list.is_empty() {
            ui.add_space(20.0);
            ui.vertical_centered(|ui| {
                ui.label(RichText::new(tr("Nothing to clean up")).strong());
                ui.weak(tf!("Every local branch is current, protected, in use, or has recent work not in {base}.", base = cl.base));
            });
            return;
        }
        egui::ScrollArea::vertical().auto_shrink([false, false]).show(ui, |ui| {
            for g in [Group::Merged, Group::Gone, Group::Stale, Group::Worktree] {
                let rows: Vec<&&Candidate> = visible.iter().filter(|c| c.section() == g).collect();
                if rows.is_empty() {
                    continue;
                }
                let why = match g {
                    Group::Merged => tf!("every commit is already in {base}: nothing is lost", base = cl.base),
                    Group::Gone => tr("the branch on the remote was deleted, usually after a squash-merged PR").into(),
                    Group::Stale => tf!("no commits for {days} days; not in {base}", days = STALE_DAYS, base = cl.base),
                    Group::Worktree => tr("checked out in another worktree: its folder is removed with it, only when it has no uncommitted changes").into(),
                };
                ui.add_space(6.0);
                egui::Frame::new().fill(theme::BG_DARK()).inner_margin(egui::Margin::symmetric(8, 6)).corner_radius(4).show(ui, |ui| {
                    ui.set_width(ui.available_width());
                    ui.horizontal_wrapped(|ui| {
                        // (rows whose worktree git won't remove can't be ticked)
                        let any = rows.iter().any(|c| c.selectable());
                        let all = any && rows.iter().filter(|c| c.selectable()).all(|c| cl.selected.contains(&c.name));
                        let mut v = all;
                        if ui.add_enabled(any, egui::Checkbox::without_text(&mut v)).on_hover_text(if all { tr("Untick all in this group") } else { tr("Tick all in this group") }).changed() {
                            for c in rows.iter().filter(|c| c.selectable()) {
                                if v {
                                    cl.selected.insert(c.name.clone());
                                } else {
                                    cl.selected.remove(&c.name);
                                }
                            }
                        }
                        ui.label(RichText::new(format!("{} · {}", group_name(g), rows.len())).strong());
                        ui.label(RichText::new(why).small().color(theme::TEXT_DIM()));
                    });
                });
                for c in rows {
                    let mut on = cl.selected.contains(&c.name);
                    let focused = cl.focus.as_deref() == Some(c.name.as_str());
                    let top = ui.cursor().top();
                    // (the row's background: focused, and below it the click target)
                    let bg_idx = ui.painter().add(egui::Shape::Noop);
                    ui.horizontal(|ui| {
                        ui.add_space(8.0);
                        let tip = if c.selectable() { "" } else { tr("Its worktree has uncommitted changes or is locked: git won't remove it") };
                        let resp = ui.add_enabled(c.selectable(), egui::Checkbox::without_text(&mut on));
                        let resp = if tip.is_empty() { resp } else { resp.on_disabled_hover_text(tip) };
                        if resp.changed() {
                            if on {
                                cl.selected.insert(c.name.clone());
                            } else {
                                cl.selected.remove(&c.name);
                            }
                        }
                        ui.vertical(|ui| {
                            ui.horizontal_wrapped(|ui| {
                                ui.label(RichText::new(&c.name).monospace().color(if on { theme::TEXT() } else { theme::TEXT_DIM() }));
                                for (r, color) in reasons(c, &cl.base) {
                                    pill(ui, &r, color);
                                }
                                if notes.contains(&c.name) {
                                    pill(ui, tr("has a note"), theme::lane(1)).on_hover_text(tr("The note is kept: it moves to Detached notes in the sidebar"));
                                }
                            });
                            ui.label(RichText::new(format!("{} · {} · {}", c.subject, c.author, ago(c.time))).small().color(theme::TEXT_DIM()));
                            if let Some(w) = &c.worktree {
                                let open = open_tabs.iter().any(|t| margin_core::platform::canonical(t) == margin_core::platform::canonical(&w.path));
                                ui.horizontal(|ui| {
                                    if open {
                                        pill(ui, tr("open in Margin: its tab closes"), theme::lane(1));
                                    }
                                    ui.add(egui::Label::new(RichText::new(tf!("worktree {path}", path = crate::app::tilde(&w.path))).small().color(theme::TEXT_DIM())).truncate());
                                });
                            }
                        });
                    });
                    // click the row (not the checkbox): show it on the right
                    let rect = egui::Rect::from_min_max(egui::pos2(ui.min_rect().left(), top), egui::pos2(ui.max_rect().right(), ui.cursor().top()));
                    let resp = ui.interact(rect.with_min_x(rect.left() + 32.0), egui::Id::unique(("cleanup-row", c.name.as_str())), egui::Sense::click());
                    if focused || resp.hovered() {
                        ui.painter().set(bg_idx, egui::Shape::rect_filled(rect, 4.0, if focused { theme::SELECTED() } else { theme::HOVER() }));
                    }
                    if resp.clicked() && !focused {
                        actions.push(Action::CleanupFocus(c.name.clone()));
                    }
                    ui.add_space(2.0);
                }
            }
            ui.add_space(8.0);
            ui.label(RichText::new(tr("Never offered: the current branch, main / master / develop / release branches, and branches checked out in another worktree.")).small().color(theme::TEXT_DIM()));
        });
    });
}

/// The focused branch: a verdict, its commits (✓ = that change is in the
/// base, ● = only here), the files it changes, and a commit's diff.
fn preview_pane(ui: &mut Ui, cl: &mut Cleanup, list: &[Candidate], prefs: &mut crate::diff_view::DiffPrefs, actions: &mut Vec<Action>) {
    let Some(c) = cl.focus.as_ref().and_then(|f| list.iter().find(|c| &c.name == f)) else {
        ui.add_space(12.0);
        ui.weak(tr("Click a branch to see what's on it."));
        return;
    };
    ui.add_space(8.0);
    ui.label(RichText::new(&c.name).monospace().strong());
    ui.label(RichText::new(format!("{} · {}", c.author, ago(c.time))).small().color(theme::TEXT_DIM()));
    ui.add_space(4.0);
    let (mark, head, color) = if c.safe { ("✓", tr("Nothing would be lost"), theme::ADDED()) } else { ("●", tr("Deleting would drop work"), theme::ERROR()) };
    ui.horizontal_wrapped(|ui| {
        ui.label(RichText::new(format!("{mark} {head}:")).color(color).strong());
        ui.label(why(c, &cl.base));
    });
    ui.separator();
    let p = match &cl.preview {
        None => {
            ui.horizontal(|ui| {
                ui.spinner();
                ui.weak(tr("Reading the branch…"));
            });
            return;
        }
        Some(Err(e)) => {
            ui.colored_label(theme::ERROR(), e);
            return;
        }
        Some(Ok(p)) => p.clone(),
    };
    // commits and files on top (a fixed share), the diff below
    let top_h = (ui.available_height() * 0.42).max(120.0);
    egui::ScrollArea::vertical().id_salt("cleanup_pv_top").max_height(top_h).auto_shrink([false, true]).show(ui, |ui| {
        let title = if p.merged { tf!("Commits it brought into {base} · {n}", base = cl.base, n = p.commits.len()) } else { tf!("Commits not in {base} · {n}", base = cl.base, n = p.commits.len()) };
        ui.label(RichText::new(title).small().color(theme::TEXT_DIM()));
        for (id, subject, in_base, a, r) in &p.commits {
            let on = cl.commit.as_deref() == Some(id.as_str());
            let resp = ui
                .horizontal(|ui| {
                    let (m, col, tip) = if *in_base { ("✓", theme::ADDED(), tr("this change is in the base (e.g. squash-merged)")) } else { ("●", theme::ERROR(), tr("only on this branch")) };
                    ui.label(RichText::new(m).color(col)).on_hover_text(tip);
                    ui.label(RichText::new(&id[..8.min(id.len())]).monospace().color(theme::TEXT_DIM()));
                    ui.add(egui::Label::new(RichText::new(subject).color(if on { theme::ACCENT() } else { theme::TEXT() })).truncate());
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        ui.label(RichText::new(format!("−{r}")).small().color(theme::REMOVED()));
                        ui.label(RichText::new(format!("+{a}")).small().color(theme::ADDED()));
                    });
                })
                .response
                .interact(egui::Sense::click());
            if resp.clicked() && !on {
                actions.push(Action::CleanupCommit(id.clone()));
            }
        }
        if !p.files.is_empty() {
            ui.add_space(6.0);
            ui.label(RichText::new(tf!("Files changed · {n}", n = p.files.len())).small().color(theme::TEXT_DIM()));
            for (path, a, r) in &p.files {
                ui.horizontal(|ui| {
                    ui.add(egui::Label::new(RichText::new(path).monospace().small()).truncate());
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        ui.label(RichText::new(format!("−{r}")).small().color(theme::REMOVED()));
                        ui.label(RichText::new(format!("+{a}")).small().color(theme::ADDED()));
                    });
                });
            }
        }
    });
    ui.separator();
    if cl.commit.is_some() {
        for e in cl.diff.show(ui, crate::diff_view::DiffMode::Commit, "cleanup_diff", prefs, None) {
            if let crate::diff_view::DiffEvent::OpenUrl(u) = e {
                actions.push(Action::OpenUrl(u));
            }
        }
    } else {
        ui.weak(tr("Click a commit to see its changes."));
    }
}

/// A small outlined label.
pub fn pill(ui: &mut Ui, text: &str, color: Color32) -> egui::Response {
    // (one line: the whole label moves to the next row instead of wrapping inside)
    egui::Frame::new().stroke(egui::Stroke::new(1.0, color)).corner_radius(3).inner_margin(egui::Margin::symmetric(5, 0)).show(ui, |ui| ui.add(egui::Label::new(RichText::new(text).small().color(color)).extend())).response
}
