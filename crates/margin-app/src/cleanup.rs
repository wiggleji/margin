//! Branch cleanup, in place of the history: local branches that can go,
//! grouped (merged / gone on remote / old) with the reason on each row,
//! ticked by default only when nothing would be lost. Delete first shows a
//! confirmation listing exactly what goes (see `Dialog::CleanupConfirm`).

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
}

/// How old a branch must be to count as old (no commits for this long).
pub const STALE_DAYS: i64 = 90;

impl Cleanup {
    pub fn new(base: String, generation: u64) -> Cleanup {
        Cleanup { base, generation, list: None, selected: HashSet::new(), filter: String::new(), remote: false }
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
        2..=59 => format!("{d} days ago"),
        60..=729 => format!("{} months ago", d / 30),
        _ => format!("{} years ago", d / 365),
    }
}

/// A reason's colour: fine (green), worth a look (amber), loses work (red).
fn tone(reason: &str) -> Color32 {
    if reason.contains("no remote") {
        theme::ERROR()
    } else if reason.contains("not in") {
        theme::ACCENT()
    } else if reason.starts_with("in ") || reason.starts_with("all ") {
        theme::ADDED()
    } else {
        theme::lane(1)
    }
}

pub fn show(ui: &mut Ui, rv: &mut RepoView, bases: &[String], actions: &mut Vec<Action>) {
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
            if ui.button("‹ History").on_hover_text("Back to the history (Esc)").clicked() || (!typing && ui.input(|i| i.key_pressed(egui::Key::Escape))) {
                actions.push(Action::CloseCleanup);
            }
            ui.add_space(6.0);
            ui.label(RichText::new("Clean up branches").strong());
            ui.label(RichText::new("compared with").color(theme::TEXT_DIM()));
            let mut base = cl.base.clone();
            egui::ComboBox::from_id_salt("cleanup_base").selected_text(RichText::new(&base).monospace()).show_ui(ui, |ui| {
                for b in bases {
                    ui.selectable_value(&mut base, b.clone(), RichText::new(b).monospace());
                }
            });
            if base != cl.base {
                actions.push(Action::LoadCleanup(base));
            }
            ui.add(egui::TextEdit::singleline(&mut cl.filter).hint_text("Filter branches…").desired_width(180.0));
        });
        ui.add_space(4.0);
    });

    let list = match &cl.list {
        None => {
            egui::CentralPanel::default().show(ui, |ui| {
                ui.horizontal(|ui| {
                    ui.spinner();
                    ui.weak("Checking every branch against the base…");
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
                ui.checkbox(&mut cl.remote, "Also delete their branches on the remote").on_hover_text("git push --delete for each selected branch that still has one. This can't be undone from Margin.");
            });
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                let picked: Vec<String> = list.iter().filter(|c| cl.selected.contains(&c.name)).map(|c| c.name.clone()).collect();
                let n = picked.len();
                let label = if n == 0 { "Delete".to_string() } else { format!("Delete {n} branch{}", if n == 1 { "" } else { "es" }) };
                let btn = egui::Button::new(RichText::new(label).color(if n > 0 { Color32::WHITE } else { theme::TEXT_DIM() }).strong()).fill(if n > 0 { theme::ERROR() } else { theme::BG_DARK() });
                if ui.add_enabled(n > 0, btn).on_hover_text("Shows exactly what will be deleted first").clicked() {
                    actions.push(Action::CleanupConfirm);
                }
                if n > 0 {
                    ui.label(RichText::new(format!("{n} selected")).color(theme::TEXT_DIM()));
                }
            });
        });
        ui.add_space(6.0);
    });

    egui::CentralPanel::default().show(ui, |ui| {
        if list.is_empty() {
            ui.add_space(20.0);
            ui.vertical_centered(|ui| {
                ui.label(RichText::new("Nothing to clean up").strong());
                ui.weak(format!("Every local branch is current, protected, in use, or has recent work not in {}.", cl.base));
            });
            return;
        }
        egui::ScrollArea::vertical().auto_shrink([false, false]).show(ui, |ui| {
            for g in [Group::Merged, Group::Gone, Group::Stale] {
                let rows: Vec<&&Candidate> = visible.iter().filter(|c| c.group == g).collect();
                if rows.is_empty() {
                    continue;
                }
                let why = match g {
                    Group::Merged => format!("every commit is already in {}: nothing is lost", cl.base),
                    Group::Gone => "the branch on the remote was deleted, usually after a squash-merged PR".into(),
                    Group::Stale => format!("no commits for {} days; not in {}", STALE_DAYS, cl.base),
                };
                ui.add_space(6.0);
                egui::Frame::new().fill(theme::BG_DARK()).inner_margin(egui::Margin::symmetric(8, 6)).corner_radius(4).show(ui, |ui| {
                    ui.set_width(ui.available_width());
                    ui.horizontal_wrapped(|ui| {
                        let all = rows.iter().all(|c| cl.selected.contains(&c.name));
                        let mut v = all;
                        if ui.checkbox(&mut v, "").on_hover_text(if all { "Untick all in this group" } else { "Tick all in this group" }).changed() {
                            for c in &rows {
                                if v {
                                    cl.selected.insert(c.name.clone());
                                } else {
                                    cl.selected.remove(&c.name);
                                }
                            }
                        }
                        ui.label(RichText::new(format!("{} · {}", g.label(), rows.len())).strong());
                        ui.label(RichText::new(why).small().color(theme::TEXT_DIM()));
                    });
                });
                for c in rows {
                    let mut on = cl.selected.contains(&c.name);
                    ui.horizontal(|ui| {
                        ui.add_space(8.0);
                        if ui.checkbox(&mut on, "").changed() {
                            if on {
                                cl.selected.insert(c.name.clone());
                            } else {
                                cl.selected.remove(&c.name);
                            }
                        }
                        ui.vertical(|ui| {
                            ui.horizontal_wrapped(|ui| {
                                ui.label(RichText::new(&c.name).monospace().color(if on { theme::TEXT() } else { theme::TEXT_DIM() }));
                                for r in c.reasons(&cl.base) {
                                    pill(ui, &r, tone(&r));
                                }
                                if notes.contains(&c.name) {
                                    pill(ui, "has a note", theme::lane(1)).on_hover_text("The note is kept: it moves to Detached notes in the sidebar");
                                }
                            });
                            ui.label(RichText::new(format!("{} · {} · {}", c.subject, c.author, ago(c.time))).small().color(theme::TEXT_DIM()));
                        });
                    });
                    ui.add_space(2.0);
                }
            }
            ui.add_space(8.0);
            ui.label(RichText::new("Never offered: the current branch, main / master / develop / release branches, and branches checked out in another worktree.").small().color(theme::TEXT_DIM()));
        });
    });
}

/// A small outlined label.
pub fn pill(ui: &mut Ui, text: &str, color: Color32) -> egui::Response {
    egui::Frame::new().stroke(egui::Stroke::new(1.0, color)).corner_radius(3).inner_margin(egui::Margin::symmetric(5, 0)).show(ui, |ui| ui.label(RichText::new(text).small().color(color))).response
}
