//! Commit list with graph lanes (virtualised; painter-drawn for speed).

use crate::i18n::tr;
use crate::app::{Action, RepoView, Sel};
use crate::icons::{self, Icon};
use crate::theme;
use eframe::egui::{self, Align2, Color32, FontId, Rect, Sense, Stroke, Ui, pos2, vec2};
use margin_core::git::{Commit, ResetMode};
use margin_core::notes::NoteTarget;

/// A graph lane's width: full when there's room, narrower when the history
/// column is narrow (the graph takes at most ~35% of it).
const LANE_MAX: f32 = 12.0;
const LANE_MIN: f32 = 5.0;
const MAX_LANES: usize = 14;

pub fn show(ui: &mut Ui, rv: &mut RepoView, actions: &mut Vec<Action>) {
    let Some(snap) = rv.snap.as_ref() else {
        ui.centered_and_justified(|ui| ui.spinner());
        return;
    };
    // Which branches are in the graph: "3 of 12 branches · Show all".
    {
        use margin_core::history::HistoryFilter;
        let f = &rv.graph_filter;
        let (shown, total) = f.counts(&snap.refs);
        let line = match &f.only {
            Some(b) => Some((tf!("Showing only {b}", b = b), tr("Show major branches"), HistoryFilter::reset(false, f.hide_tags))),
            None if shown < total => Some((
                tf!("{shown} of {total} branches shown", shown = shown, total = total),
                tr("Show all"),
                HistoryFilter::reset(true, f.hide_tags),
            )),
            None if f.show_all || !f.branches.is_empty() || !f.remotes.is_empty() => {
                Some((tr("All branches shown").to_string(), tr("Major branches only"), HistoryFilter::reset(false, f.hide_tags)))
            }
            // (always a line here, so the list never jumps when it would come or go)
            None => Some((tf!("All {total} branches shown", total = total), "", HistoryFilter::reset(false, f.hide_tags))),
        };
        if let Some((text, button, to)) = line {
            // (wraps in a narrow column so the button stays reachable)
            ui.horizontal_wrapped(|ui| {
                ui.label(egui::RichText::new(text).small().color(theme::TEXT_DIM()))
                    .on_hover_text(tr("Use the eye next to each branch in the sidebar to show or hide it."));
                if !button.is_empty() && ui.small_button(button).clicked() {
                    actions.push(Action::SetGraphFilter(to));
                }
            });
        }
    }

    // Filter cache
    // Search: words and filters like author:/commit:/title: (see `search`).
    let filter = rv.filter.trim().to_string();
    let query = crate::search::Query::parse(&filter);
    let filter = if query.is_empty() { String::new() } else { filter };
    // code: terms are answered by git in the background; until then nothing shows
    let missing: Vec<String> = query.code.iter().filter(|t| !rv.code_hits.contains_key(*t)).cloned().collect();
    for t in &missing {
        if rv.code_asked.insert(t.clone()) {
            actions.push(Action::SearchCode(t.clone()));
        }
    }
    let code_sets: Vec<Option<&Result<std::collections::HashSet<String>, String>>> = query.code.iter().map(|t| rv.code_hits.get(t)).collect();
    let code_wait = code_sets.iter().any(Option::is_none);
    let code_err = code_sets.iter().flatten().find_map(|r| r.as_ref().err()).cloned();
    if !filter.is_empty() && !code_wait && rv.filtered.as_ref().is_none_or(|(f, _)| *f != filter) {
        let sets: Vec<&std::collections::HashSet<String>> = code_sets.iter().flatten().filter_map(|r| r.as_ref().ok()).collect();
        let idx: Vec<usize> = snap
            .commits
            .iter()
            .enumerate()
            .filter(|(_, c)| {
                // note titles: the commit's own note, and branch notes on its tips
                let mut notes: Vec<&str> = rv.note_title(&NoteTarget::Commit(c.id.clone())).into_iter().collect();
                for b in rv.tips.get(&c.id).into_iter().flatten() {
                    notes.extend(rv.note_title(&NoteTarget::Branch(b.clone())));
                }
                query.matches(c, &notes) && sets.iter().all(|s| s.contains(&c.id))
            })
            .map(|(i, _)| i)
            .collect();
        // While searching, a task label sits on the newest *matching* commit.
        rv.filtered_tasks = task_rows(idx.iter().map(|&i| &snap.commits[i]), &rv.tips, &rv.notes, rv.task_style);
        rv.filtered = Some((filter.clone(), idx));
    }
    // code: a line saying it's searching, failed, or found commits further back
    if !query.code.is_empty() {
        ui.horizontal(|ui| {
            if code_wait {
                ui.add(egui::Spinner::new().size(11.0));
                ui.label(egui::RichText::new(tr("Searching code changes…")).small().color(theme::TEXT_DIM()));
            } else if let Some(e) = &code_err {
                ui.label(egui::RichText::new(tf!("Code search failed: {e}", e = e)).small().color(theme::ERROR()));
            } else {
                // matches older than the loaded history aren't in the list yet
                let loaded: std::collections::HashSet<&str> = snap.commits.iter().map(|c| c.id.as_str()).collect();
                let sets: Vec<&std::collections::HashSet<String>> = code_sets.iter().flatten().filter_map(|r| r.as_ref().ok()).collect();
                let older = sets.first().map_or(0, |first| first.iter().filter(|id| !loaded.contains(id.as_str()) && sets.iter().all(|s| s.contains(*id))).count());
                if older > 0 {
                    let more = snap.commits.len() >= snap.limit;
                    let why = if more { tr("older than the loaded history, or on hidden branches") } else { tr("on hidden branches") };
                    ui.label(egui::RichText::new(tfn!(older, "{n} more commit changing it, not shown ({why})", "{n} more commits changing it, not shown ({why})", why = why)).small().color(theme::TEXT_DIM()));
                    if more && ui.small_button(tr("Load more")).clicked() {
                        actions.push(Action::LoadMore);
                    }
                }
            }
        });
    }
    static NONE: Vec<usize> = Vec::new();
    let visible: Option<&Vec<usize>> = if filter.is_empty() {
        None
    } else if code_wait {
        Some(&NONE)
    } else {
        rv.filtered.as_ref().map(|(_, v)| v)
    };
    let n_commits = visible.map_or(snap.commits.len(), Vec::len);
    let has_more = snap.commits.len() >= snap.limit && visible.is_none();
    let total = 1 + n_commits + has_more as usize;

    let head = snap.status.head_oid.clone();
    let staged = snap.status.files.iter().any(|f| f.is_staged());
    // Branches hidden with the eye (and tags, when hidden) get no badge on
    // commits either; the row's tooltip still lists every ref.
    let hidden_refs: std::collections::HashSet<&str> = {
        use margin_core::git::RefKind;
        let up = margin_core::history::head_upstream(&snap.refs);
        let f = &rv.graph_filter;
        snap.refs
            .iter()
            .filter(|r| match r.kind {
                RefKind::Tag => f.hide_tags,
                _ => !f.shows(r, up.as_deref()),
            })
            .map(|r| r.name.as_str())
            .collect()
    };
    // (local branches may contain "/" too: tell them apart by git's own list)
    let remotes: std::collections::HashSet<&str> =
        snap.refs.iter().filter(|r| r.kind == margin_core::git::RefKind::Remote).map(|r| r.name.as_str()).collect();
    let font = FontId::proportional(ui.style().text_styles[&egui::TextStyle::Body].size);
    let small = FontId::proportional(font.size - 1.5);
    // Two text lines per commit (subject / author); sized from the text size.
    let row_h = (font.size * 2.0 + 13.0).round();
    let (line1, line2) = (6.0 + font.size / 2.0, 5.0 + small.size / 2.0);
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs() as i64)
        .unwrap_or(0);

    // Keyboard navigation (↑/↓) when no text field has focus.
    let no_focus = ui.memory(|m| m.focused().is_none());
    if no_focus {
        let (up, down) = ui.input(|i| (i.key_pressed(egui::Key::ArrowUp), i.key_pressed(egui::Key::ArrowDown)));
        if up || down {
            let cur: isize = match &rv.sel {
                Sel::Working => 0,
                Sel::Commit(id) => rv
                    .row_of
                    .get(id)
                    .and_then(|&r| match visible {
                        Some(v) => v.iter().position(|&x| x == r),
                        None => Some(r),
                    })
                    .map_or(0, |p| p as isize + 1),
            };
            let next = (cur + if down { 1 } else { -1 }).clamp(0, n_commits as isize);
            if next != cur {
                rv.scroll_to_row = Some(next as usize);
                actions.push(if next == 0 {
                    Action::Select(Sel::Working)
                } else {
                    let ci = visible.map_or(next as usize - 1, |v| v[next as usize - 1]);
                    Action::Select(Sel::Commit(snap.commits[ci].id.clone()))
                });
            }
        }
    }

    let mut scroll = egui::ScrollArea::vertical().id_salt("commits").auto_shrink([false, false]);
    if let Some(r) = rv.scroll_to_row.take() {
        // Bring the row into view without moving the list when it's already
        // visible: arrow keys only scroll at the top / bottom edge; a jump to a
        // row far away puts it a third of the way down.
        let (off, h) = rv.list_view;
        // Keep the edge row fully visible (the reported viewport runs a little
        // under the panel below it).
        let h = h - row_h * 0.6;
        let y = r as f32 * row_h;
        let target = if h <= 0.0 {
            Some((y - 200.0).max(0.0))
        } else if y >= off && y + row_h <= off + h {
            None
        } else if y < off && y >= off - row_h {
            Some(y)
        } else if y + row_h > off + h && y + row_h <= off + h + row_h {
            Some(y + row_h - h)
        } else {
            Some((y - h / 3.0).max(0.0))
        };
        if let Some(t) = target {
            scroll = scroll.vertical_scroll_offset(t);
        }
    }

    let out = scroll.show_rows(ui, row_h, total, |ui, range| {
        ui.spacing_mut().item_spacing.y = 0.0;
        let width = ui.available_width();
        // Lanes narrow so the graph keeps to ~35% of the column (as many
        // lanes as the rows on screen use), and widen again when there's room.
        let lanes = if visible.is_none() { range.clone().filter(|&r| r >= 1 && r <= n_commits).map(|r| row_lanes(rv, r - 1)).max().unwrap_or(1) } else { 1 };
        let lane_w = ((width * 0.35 - 20.0) / lanes as f32).clamp(LANE_MIN, LANE_MAX);
        for row in range {
            let (rect, resp) = ui.allocate_exact_size(vec2(width, row_h), Sense::click());
            let p = ui.painter_at(rect);

            if row == 0 {
                let selected = rv.sel == Sel::Working;
                bg(&p, rect, selected, resp.hovered(), false);
                let st = &snap.status;
                let staged = st.files.iter().filter(|f| f.is_staged()).count();
                let unstaged = st.files.iter().filter(|f| f.is_unstaged()).count();
                let detail = if st.files.is_empty() { "clean".to_string() } else { tf!("{unstaged} unstaged, {staged} staged", unstaged = unstaged, staged = staged) };
                p.circle_stroke(pos2(rect.left() + 10.0, rect.center().y), 4.0, Stroke::new(1.5, theme::TEXT_DIM()));
                p.text(pos2(rect.left() + 24.0, rect.top() + line1), Align2::LEFT_CENTER, tr("Working directory"), font.clone(), theme::TEXT());
                p.text(pos2(rect.left() + 24.0, rect.bottom() - line2), Align2::LEFT_CENTER, detail, small.clone(), theme::TEXT_DIM());
                if resp.clicked() {
                    actions.push(Action::Select(Sel::Working));
                }
                continue;
            }
            if row == 1 + n_commits {
                // Reaching the end loads the next page by itself (once per load).
                p.text(rect.center(), Align2::CENTER_CENTER, if rv.loading { tr("Loading more commits…") } else { tr("Load more commits…") }, font.clone(), theme::TEXT_DIM());
                // (refresh sets `loading` right away, so this asks once)
                if !rv.loading {
                    actions.push(Action::LoadMore);
                }
                let _ = resp;
                continue;
            }

            let ci = visible.map_or(row - 1, |v| v[row - 1]);
            let c = &snap.commits[ci];
            let selected = matches!(&rv.sel, Sel::Commit(id) if *id == c.id);
            bg(&p, rect, selected, resp.hovered(), row % 2 == 0);

            // --- graph
            let graph_w = if visible.is_none() {
                draw_graph(&p, rect, rv, ci, head.as_deref() == Some(c.id.as_str()), lane_w)
            } else {
                p.circle_filled(pos2(rect.left() + 10.0, rect.center().y), 3.5, theme::lane(1));
                20.0
            };

            // Two lines:
            //   subject ……………………………………………… [branch] [tag]
            //   author [note] [branch note] ………… [PR #12] [PROJ-1]  2h ago
            let (y1, y2) = (rect.top() + line1, rect.bottom() - line2);
            let left = rect.left() + graph_w + 4.0;
            let right = rect.right() - 8.0;
            let isz = small.size + 1.0;
            let tips = rv.tips.get(&c.id);
            let is_tip = |name: &str| tips.is_some_and(|t| t.iter().any(|x| x == name));
            let mut hover_extra = String::new();

            // ---- line 1, right: ref labels, right-aligned in at most ~40% of
            // the text width, so the title stays readable. Local branches
            // first, then remote ones, then tags; as the column narrows, tags
            // go first, then remote branches ("+N" counts what's left out,
            // and the tooltip lists every ref). Hidden branches get none.
            let text_w = (right - left).max(0.0);
            let mut refs: Vec<(String, Color32, u8)> = c.refs.iter().map(|r| ref_chip(r, &remotes)).filter(|(name, _, _)| !hidden_refs.contains(name.as_str())).collect();
            refs.sort_by_key(|r| r.2);
            let max_rank = if text_w < 150.0 { 0 } else if text_w < 200.0 { 1 } else { 2 };
            let budget = text_w * 0.4;
            let mut shown: Vec<(std::sync::Arc<egui::Galley>, Color32)> = vec![];
            let mut used = 0.0;
            for (k, (label, color, rank)) in refs.iter().enumerate() {
                if *rank > max_rank {
                    break;
                }
                // keep room for a "+N" label when more follow
                let reserve = if k + 1 < refs.len() { 26.0 } else { 0.0 };
                // (the first, most important label may take up to half the
                // width, so a local branch outlasts a bare "+N")
                let limit = if shown.is_empty() { budget.max((text_w * 0.5).min(110.0)) } else { budget };
                let room = limit - used - reserve - 14.0;
                let full = p.layout_no_wrap(label.clone(), small.clone(), Color32::BLACK);
                let g = if full.size().x <= room {
                    full
                } else if shown.is_empty() && room >= 36.0 {
                    // the first label shortens ("feat/SER-61…") rather than going
                    let mut job = egui::text::LayoutJob::simple(label.clone(), small.clone(), Color32::BLACK, room);
                    job.wrap.max_rows = 1;
                    job.wrap.break_anywhere = true;
                    p.layout_job(job)
                } else {
                    break;
                };
                used += g.size().x + 14.0;
                shown.push((g, *color));
            }
            let hidden = refs.len() - shown.len();
            if hidden > 0 || refs.len() < c.refs.len() {
                hover_extra += &tf!("\n\nRefs: {refs}", refs = c.refs.iter().map(|r| ref_chip(r, &remotes).0).collect::<Vec<_>>().join(", "));
            }
            let more = (hidden > 0 && text_w >= 60.0).then(|| p.layout_no_wrap(format!("+{hidden}"), small.clone(), theme::TEXT_DIM()));
            let total = used + more.as_ref().map_or(0.0, |g| g.size().x + 4.0);
            let mut x = right - total + 4.0;
            let refs_left = if total == 0.0 { right } else { x - 4.0 };
            let rp = ui.painter_at(Rect::from_min_max(pos2(left, rect.top()), pos2(right, rect.center().y)));
            for (g, color) in shown {
                let chip = Rect::from_min_size(pos2(x, y1 - g.size().y / 2.0 - 1.0), g.size() + vec2(10.0, 2.0));
                rp.rect_filled(chip, 3.0, color);
                let w = chip.width();
                rp.galley(chip.min + vec2(5.0, 1.0), g, Color32::BLACK);
                x += w + 4.0;
            }
            if let Some(g) = more {
                rp.galley(pos2(x, y1 - g.size().y / 2.0), g, theme::TEXT_DIM());
            }

            // ---- line 1, left: subject (clipped before the labels)
            // (one line, ending in "…" when it doesn't fit)
            let mut job = egui::text::LayoutJob::simple(c.subject.clone(), font.clone(), theme::TEXT(), (refs_left - 8.0 - left - 2.0).max(20.0));
            job.wrap.max_rows = 1;
            job.wrap.break_anywhere = true;
            let sg = p.layout_job(job);
            p.galley(pos2(left + 2.0, y1 - sg.size().y / 2.0), sg, theme::TEXT());

            // ---- line 2, right (right to left): time, task keys, PR status.
            // Each keeps the author readable; as the column narrows the PR
            // label goes first, then the task, then the time (all still in
            // the tooltip).
            const AUTHOR_MIN: f32 = 60.0;
            let rp2 = ui.painter_at(Rect::from_min_max(pos2(left, rect.center().y), pos2(right, rect.bottom())));
            let mut rx = right;
            let tg = p.layout_no_wrap(rel_time(now, c.time), small.clone(), theme::TEXT_DIM());
            if rx - tg.size().x - left >= AUTHOR_MIN.min(text_w * 0.5) {
                rx -= tg.size().x;
                rp2.galley(pos2(rx, y2 - tg.size().y / 2.0), tg, theme::TEXT_DIM());
                rx -= 8.0;
            }
            // Task: one label, on the newest commit of that ticket only (see
            // `row_tasks`); "+N" when this commit starts more than one.
            let row_tasks = if visible.is_some() { &rv.filtered_tasks } else { &rv.row_tasks };
            if let Some(keys) = row_tasks.get(&c.id) {
                hover_extra += &tf!("\n\nTasks: {keys}", keys = keys.join(", "));
                let plus = (keys.len() > 1).then(|| p.layout_no_wrap(format!("+{}", keys.len() - 1), small.clone(), theme::TEXT_DIM()));
                let need = chip_width(&p, &keys[0], None, false, &small, isz) + plus.as_ref().map_or(0.0, |g| g.size().x + 4.0) + 4.0;
                if text_w >= 180.0 && rx - need - left >= AUTHOR_MIN {
                    if let Some(g) = plus {
                        rx -= g.size().x;
                        rp2.galley(pos2(rx, y2 - g.size().y / 2.0), g, theme::TEXT_DIM());
                        rx -= 4.0;
                    }
                    rx = outline_chip_right(&rp2, rx, y2, &keys[0], None, theme::lane(0), &small, isz) - 4.0;
                }
            }
            for b in tips.into_iter().flatten().rev() {
                if let Some(pr) = rv.prs.get(b) {
                    hover_extra += &format!("\n\n{}", crate::pr_view::hover_summary(pr));
                    let label = format!("#{}", pr.number);
                    let need = chip_width(&p, &label, Some(Icon::Github), true, &small, isz) + 4.0;
                    if text_w >= 240.0 && rx - need - left >= AUTHOR_MIN {
                        let tone = crate::pr_view::tone_color(pr.readiness().1);
                        // [GitHub mark] #12 ● (CI) — coloured by merge readiness
                        rx = outline_chip_dot(&rp2, rx, y2, &label, Some(Icon::Github), Some(ci_color(pr.ci)), tone, &small, isz) - 4.0;
                    }
                }
            }

            // ---- line 2, left: author, then note markers
            let lp = ui.painter_at(Rect::from_min_max(pos2(left, rect.center().y), pos2(rx - 6.0, rect.bottom())));
            let ag = lp.layout_no_wrap(c.author.clone(), small.clone(), theme::TEXT_DIM());
            let mut lx = left + 2.0 + ag.size().x + 6.0;
            lp.galley(pos2(left + 2.0, y2 - ag.size().y / 2.0), ag, theme::TEXT_DIM());
            if rv.has_note(&NoteTarget::Commit(c.id.clone())) {
                // Commit note (bound to this SHA)
                icons::paint(&lp, Icon::Note, Rect::from_center_size(pos2(lx + isz / 2.0, y2), vec2(isz, isz)), theme::ACCENT());
                lx += isz + 6.0;
                if let Some(t) = rv.note_title(&NoteTarget::Commit(c.id.clone())) {
                    hover_extra += &tf!("\n\nCommit note: {t}", t = t);
                }
            }
            // Branch notes ride on the branch's tip (they follow rebase/amend).
            for r in &c.refs {
                let (label, _, _) = ref_chip(r, &remotes);
                if !is_tip(&label) {
                    continue;
                }
                if let Some(title) = rv.note_title(&NoteTarget::Branch(label.clone())) {
                    let short: String = title.chars().take(32).collect();
                    let short = if short.len() < title.len() { format!("{short}…") } else { short };
                    let g = lp.layout_no_wrap(short, small.clone(), theme::ACCENT());
                    let chip = Rect::from_min_size(pos2(lx, y2 - g.size().y / 2.0 - 1.0), g.size() + vec2(isz + 11.0, 2.0));
                    lp.rect_stroke(chip, 3.0, Stroke::new(1.0, theme::ACCENT()), egui::StrokeKind::Inside);
                    icons::paint(&lp, Icon::Note, Rect::from_center_size(pos2(chip.left() + 3.0 + isz / 2.0, chip.center().y), vec2(isz, isz)), theme::ACCENT());
                    lp.galley(chip.min + vec2(isz + 6.0, 1.0), g, theme::ACCENT());
                    lx = chip.right() + 4.0;
                    hover_extra += &tf!("\n\nBranch note ({label}): {title}", label = label, title = title);
                }
            }

            if resp.clicked() {
                actions.push(Action::Select(Sel::Commit(c.id.clone())));
            }
            resp.on_hover_text_at_pointer(format!("{}\n{} <{}>{hover_extra}", c.short_id(), c.author, c.email))
                .context_menu(|ui| commit_menu(ui, c, staged, actions));
        }
    });
    rv.list_view = (out.state.clamped_offset().y, out.inner_rect.height());
}

/// Outlined label (optional icon + text) whose right edge is `right`; returns its left edge.
#[allow(clippy::too_many_arguments)]
fn outline_chip_right(p: &egui::Painter, right: f32, y: f32, text: &str, icon: Option<Icon>, color: Color32, font: &FontId, isz: f32) -> f32 {
    outline_chip_dot(p, right, y, text, icon, None, color, font, isz)
}

/// The width `outline_chip_dot` would draw.
fn chip_width(p: &egui::Painter, text: &str, icon: Option<Icon>, dot: bool, font: &FontId, isz: f32) -> f32 {
    let g = p.layout_no_wrap(text.to_string(), font.clone(), Color32::WHITE);
    g.size().x + if icon.is_some() { isz + 3.0 } else { 0.0 } + if dot { 9.0 } else { 0.0 } + 8.0
}

/// Same, with an optional status dot after the text (a fixed few pixels, not
/// spaces, so it stays tight in a wide or monospace font).
#[allow(clippy::too_many_arguments)]
fn outline_chip_dot(p: &egui::Painter, right: f32, y: f32, text: &str, icon: Option<Icon>, dot: Option<Color32>, color: Color32, font: &FontId, isz: f32) -> f32 {
    let g = p.layout_no_wrap(text.to_string(), font.clone(), color);
    let icon_w = if icon.is_some() { isz + 3.0 } else { 0.0 };
    let dot_w = if dot.is_some() { 9.0 } else { 0.0 };
    let size = g.size() + vec2(icon_w + dot_w + 8.0, 2.0);
    let chip = Rect::from_min_size(pos2(right - size.x, y - size.y / 2.0), size);
    p.rect_stroke(chip, 3.0, Stroke::new(1.0, color), egui::StrokeKind::Inside);
    if let Some(i) = icon {
        icons::paint(p, i, Rect::from_center_size(pos2(chip.left() + 3.0 + isz / 2.0, chip.center().y), vec2(isz, isz)), color);
    }
    let text_x = chip.left() + 4.0 + icon_w;
    p.galley(pos2(text_x, chip.top() + 1.0), g.clone(), color);
    if let Some(d) = dot {
        p.circle_filled(pos2(text_x + g.size().x + 5.0, chip.center().y), 2.5, d);
    }
    chip.left()
}

/// Task keys per commit, each key only on the first (newest) commit that has
/// it: keys in the subject, plus the task linked to a branch whose tip it is.
pub fn task_rows<'a>(
    commits: impl Iterator<Item = &'a Commit>,
    tips: &std::collections::HashMap<String, Vec<String>>,
    notes: &margin_core::notes::NoteStore,
    style: margin_core::tasks::KeyStyle,
) -> std::collections::HashMap<String, Vec<String>> {
    let mut out = std::collections::HashMap::new();
    let mut seen = std::collections::HashSet::new();
    for c in commits {
        let mut keys = margin_core::tasks::keys_in(&c.subject, style);
        for b in tips.get(&c.id).into_iter().flatten() {
            keys.extend(notes.task_for_branch_in(b, style));
        }
        let fresh: Vec<String> = keys.into_iter().filter(|k| seen.insert(k.clone())).collect();
        if !fresh.is_empty() {
            out.insert(c.id.clone(), fresh);
        }
    }
    out
}

fn ci_color(ci: margin_core::github::CiState) -> Color32 {
    use margin_core::github::CiState::*;
    match ci {
        Success => theme::ADDED(),
        Failure => theme::ERROR(),
        Pending => theme::ACCENT(),
        None => theme::TEXT_DIM(),
    }
}

fn bg(p: &egui::Painter, rect: Rect, selected: bool, hovered: bool, alt: bool) {
    let color = if selected {
        theme::SELECTED()
    } else if hovered {
        theme::HOVER()
    } else if alt {
        theme::BG_ROW_ALT()
    } else {
        return;
    };
    p.rect_filled(rect, 0.0, color);
}

/// How many lanes row `i` spans (its widest edge or dot, plus one).
fn row_lanes(rv: &RepoView, i: usize) -> usize {
    let Some(row) = rv.graph.get(i) else { return 1 };
    let mut widest = row.col;
    for e in &row.edges_up {
        widest = widest.max(e.to);
    }
    if let Some(next) = rv.graph.get(i + 1) {
        for e in &next.edges_up {
            widest = widest.max(e.from).max(e.to);
        }
    }
    (widest as usize).min(MAX_LANES) + 1
}

/// Draw row `i`'s part of the graph with lanes `lane_w` apart; returns its width.
fn draw_graph(p: &egui::Painter, rect: Rect, rv: &RepoView, i: usize, is_head: bool, lane_w: f32) -> f32 {
    let pad = lane_w.clamp(7.0, 10.0);
    let lanes_x = |c: u16| rect.left() + pad + (c as usize).min(MAX_LANES) as f32 * lane_w;
    let stroke = if lane_w < 8.0 { 1.3 } else { 1.6 };
    let Some(row) = rv.graph.get(i) else { return 20.0 };
    let (top, mid, bot) = (rect.top(), rect.center().y, rect.bottom());
    // top half: edges from previous row into this one
    for e in &row.edges_up {
        let xm = (lanes_x(e.from) + lanes_x(e.to)) / 2.0;
        p.line_segment([pos2(xm, top), pos2(lanes_x(e.to), mid)], Stroke::new(stroke, theme::lane(e.color)));
    }
    // bottom half: edges from this row into the next one
    if let Some(next) = rv.graph.get(i + 1) {
        for e in &next.edges_up {
            let xm = (lanes_x(e.from) + lanes_x(e.to)) / 2.0;
            p.line_segment([pos2(lanes_x(e.from), mid), pos2(xm, bot)], Stroke::new(stroke, theme::lane(e.color)));
        }
    }
    let c = pos2(lanes_x(row.col), mid);
    let r = (lane_w / 3.0).clamp(2.8, 4.0);
    p.circle_filled(c, r, theme::lane(row.color));
    if is_head {
        p.circle_stroke(c, r + 2.5, Stroke::new(1.5, theme::TEXT()));
    }
    pad + (row_lanes(rv, i) - 1) as f32 * lane_w + (lane_w / 2.0 + 6.0).max(8.5)
}

/// A ref decoration's label, colour and rank (0 local branch / HEAD,
/// 1 remote branch, 2 tag: the order labels are kept in as space runs out).
fn ref_chip(r: &str, remotes: &std::collections::HashSet<&str>) -> (String, Color32, u8) {
    if let Some(b) = r.strip_prefix("HEAD -> ") {
        (b.to_string(), theme::ACCENT(), 0)
    } else if r == "HEAD" {
        ("HEAD".into(), theme::ACCENT(), 0)
    } else if let Some(t) = r.strip_prefix("tag: ") {
        (t.to_string(), Color32::from_rgb(0xc8, 0xa0, 0xe8), 2)
    } else if remotes.contains(r) || r.ends_with("/HEAD") {
        (r.to_string(), Color32::from_rgb(0x9c, 0xb8, 0xd8), 1)
    } else {
        (r.to_string(), Color32::from_rgb(0x9a, 0xd0, 0x8c), 0)
    }
}

pub fn rel_time(now: i64, t: i64) -> String {
    let d = now - t;
    match d {
        _ if d < 60 => tr("just now").into(),
        _ if d < 3600 => tf!("{n}m ago", n = d / 60),
        _ if d < 86_400 => tf!("{n}h ago", n = d / 3600),
        _ if d < 7 * 86_400 => tf!("{n}d ago", n = d / 86_400),
        _ => margin_core::format_local(t)[..10].to_string(),
    }
}

fn commit_menu(ui: &mut Ui, c: &Commit, staged: bool, actions: &mut Vec<Action>) {
    let id = c.id.clone();
    let short = c.short_id().to_string();
    let mut item = |ui: &mut Ui, label: &str, a: Action| {
        if ui.button(label).clicked() {
            actions.push(a);
            ui.close();
        }
    };
    item(ui, tr("Copy SHA"), Action::Copy(id.clone()));
    item(ui, tr("Add / edit note"), Action::Select(Sel::Commit(id.clone())));
    ui.separator();
    item(ui, tr("New branch here…"), Action::NewBranchDialog { start: Some(id.clone()), name: String::new() });
    item(
        ui,
        tr("Checkout (detached)"),
        Action::Confirm { msg: tf!("Check out {short} in detached HEAD state?", short = short), action: Box::new(Action::CheckoutDetached(id.clone())) },
    );
    item(ui, tr("Cherry-pick"), Action::Confirm { msg: tf!("Cherry-pick {short} onto the current branch?", short = short), action: Box::new(Action::CherryPick(id.clone())) });
    item(ui, tr("Revert"), Action::Confirm { msg: tf!("Create a commit reverting {short}?", short = short), action: Box::new(Action::Revert(id.clone())) });
    // fold the staged changes into this commit (the branch is replayed after it)
    if staged && c.parents.len() <= 1 {
        let short = c.short_id().to_string();
        if ui.button(tr("Fix up with the staged changes")).on_hover_text(tr("Fold the staged changes into this commit; it keeps its message and the commits after it are replayed")).clicked() {
            actions.push(Action::Confirm { msg: tf!("Fold the staged changes into {short} “{subject}”? The commits after it are rewritten (if it's pushed, you'll need to force-push).", short = short, subject = c.subject), action: Box::new(Action::Fixup(c.id.clone())) });
            ui.close();
        }
    }
    if let Some(parent) = c.parents.first() {
        if ui.button(tr("Interactive rebase from here…")).on_hover_text(tr("Reorder, reword, squash or drop this commit and the ones after it on the current branch")).clicked() {
            actions.push(Action::OpenRebase(Some(parent.clone())));
            ui.close();
        }
    }
    ui.menu_button(tr("Reset current branch to here"), |ui| {
        for (label, mode) in [(tr("Soft (keep index)"), ResetMode::Soft), (tr("Mixed (keep worktree)"), ResetMode::Mixed), (tr("Hard (discard all)"), ResetMode::Hard)] {
            if ui.button(label).clicked() {
                actions.push(Action::Confirm {
                    msg: tf!("{label}: reset current branch to {short}?", label = label, short = short),
                    action: Box::new(Action::Reset(id.clone(), mode)),
                });
                ui.close();
            }
        }
    });
}
