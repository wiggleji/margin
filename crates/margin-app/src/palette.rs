//! Command palette (⌘P / Ctrl+P), Sublime-style.
//!
//! Fuzzy search over every command; results are grouped (Branch, Tag,
//! Git Flow, …) with a header + icon per group. Commands that need input run
//! as steps inside the palette: pick from a list, type a value, or confirm.
//! ↑/↓ move, Enter runs, Esc goes back / closes. With an empty search the
//! last few commands run are listed first under "Recent".

use crate::i18n::tr;
use crate::app::Action;
use crate::icons::{self, Icon};
use crate::theme;
use eframe::egui::{self, Align2, Key, Modifiers, RichText, Sense, pos2, vec2};

#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Debug)]
pub enum Group {
    Operation,
    Repository,
    Remote,
    Commit,
    Branch,
    Tag,
    Stash,
    Worktree,
    GitFlow,
    Submodule,
    GitHub,
    Notes,
    Navigate,
}

impl Group {
    pub fn label(self) -> &'static str {
        match self {
            Group::Operation => "In progress",
            Group::Repository => "Repository",
            Group::Remote => "Remote",
            Group::Commit => "Commit",
            Group::Branch => "Branch",
            Group::Tag => "Tag",
            Group::Stash => "Stash",
            Group::Worktree => "Worktree",
            Group::GitFlow => "Git Flow",
            Group::Submodule => "Submodule",
            Group::GitHub => "GitHub",
            Group::Notes => "Notes",
            Group::Navigate => "Go to",
        }
    }
    /// The name shown (translated); `label` is the English one.
    pub fn display(self) -> &'static str {
        match self {
            Group::Operation => crate::i18n::tr("In progress"),
            Group::Repository => crate::i18n::tr("Repository"),
            Group::Remote => crate::i18n::tr("Remote"),
            Group::Commit => crate::i18n::tr("Commit"),
            Group::Branch => crate::i18n::tr("Branch"),
            Group::Tag => crate::i18n::tr("Tag"),
            Group::Stash => crate::i18n::tr("Stash"),
            Group::Worktree => crate::i18n::tr("Worktree"),
            Group::GitFlow => crate::i18n::tr("Git Flow"),
            Group::Submodule => crate::i18n::tr("Submodule"),
            Group::GitHub => crate::i18n::tr("GitHub"),
            Group::Notes => crate::i18n::tr("Notes"),
            Group::Navigate => crate::i18n::tr("Go to"),
        }
    }
    pub fn icon(self) -> Icon {
        match self {
            Group::Operation => Icon::Alert,
            Group::Repository => Icon::Repo,
            Group::Remote => Icon::RepoPush,
            Group::Commit => Icon::GitCommit,
            Group::Branch => Icon::GitBranch,
            Group::Tag => Icon::Tag,
            Group::Stash => Icon::Stack,
            Group::Worktree => Icon::FileDirectory,
            Group::GitFlow => Icon::Workflow,
            Group::Submodule => Icon::FileSubmodule,
            Group::GitHub => Icon::Github,
            Group::Notes => Icon::Note,
            Group::Navigate => Icon::Search,
        }
    }
}

#[derive(Clone)]
pub struct Item {
    pub label: String,
    pub detail: String,
    pub value: String,
}

impl Item {
    pub fn new(label: impl Into<String>, detail: impl Into<String>, value: impl Into<String>) -> Self {
        Item { label: label.into(), detail: detail.into(), value: value.into() }
    }
    pub fn simple(v: impl Into<String>) -> Self {
        let v = v.into();
        Item { label: v.clone(), detail: String::new(), value: v }
    }
}

pub enum Step {
    Pick { prompt: String, items: Vec<Item> },
    /// Text to type; `optional`: Enter with nothing typed goes on too.
    Input { prompt: String, initial: String, optional: bool },
    Confirm(String),
}

pub type Run = Box<dyn Fn(&[String]) -> Vec<Action>>;

pub struct Command {
    pub group: Group,
    pub title: String,
    /// "Group/Title" in English: names the command in the recent list
    /// whatever the language.
    pub key: String,
    /// Right-aligned hint (shortcut or short description).
    pub hint: String,
    /// Extra search words.
    pub keywords: String,
    pub steps: Vec<Step>,
    pub run: Run,
}

/// How many recently run commands the palette remembers and shows first.
pub const RECENT_MAX: usize = 5;
/// Choices shown at most in a pick list.
const PICK_MAX: usize = 300;

impl Command {
    /// Stable identity for the recent list ("Branch/New branch…").
    pub fn key(&self) -> String {
        self.key.clone()
    }
}

pub struct Palette {
    cmds: Vec<Command>,
    /// Indices into `cmds` of recently run commands, newest first.
    recent: Vec<usize>,
    query: String,
    sel: usize,
    active: Option<usize>,
    step: usize,
    values: Vec<String>,
    focus: bool,
}

/// What the palette wants after a frame.
pub enum Outcome {
    Open,
    Close,
    /// Run these actions; the `String` is the command's `key()` (for the recent list).
    Run(Vec<Action>, String),
}

impl Palette {
    pub fn new(cmds: Vec<Command>) -> Self {
        Palette { cmds, recent: vec![], query: String::new(), sel: 0, active: None, step: 0, values: vec![], focus: true }
    }

    /// Commands to list first under "Recent" (keys from `Command::key`, newest first).
    /// Keys whose command doesn't exist right now (e.g. no remote) are skipped.
    pub fn with_recent(mut self, keys: &[String]) -> Self {
        self.recent = keys.iter().filter_map(|k| self.cmds.iter().position(|c| &c.key() == k)).take(RECENT_MAX).collect();
        self
    }

    /// Index of the command with this `key()`, if it exists right now.
    pub fn find(&self, key: &str) -> Option<usize> {
        self.cmds.iter().position(|c| c.key() == key)
    }

    pub fn with_query(mut self, q: String) -> Self {
        self.query = q;
        self
    }

    fn enter_step(&mut self) {
        self.sel = 0;
        self.focus = true;
        self.query = match self.active.and_then(|a| self.cmds[a].steps.get(self.step)) {
            Some(Step::Input { initial, .. }) => initial.clone(),
            _ => String::new(),
        };
    }

    /// Advance with a value from the current step; runs the command when done.
    fn submit(&mut self, value: String) -> Option<Vec<Action>> {
        let a = self.active?;
        self.values.push(value);
        self.step += 1;
        if self.step >= self.cmds[a].steps.len() {
            return Some((self.cmds[a].run)(&self.values));
        }
        self.enter_step();
        None
    }

    /// Start a command: its actions if it needs no input, else `None` (palette shows its first step).
    pub fn start(&mut self, idx: usize) -> Option<Vec<Action>> {
        self.active = Some(idx);
        self.step = 0;
        self.values.clear();
        if self.cmds[idx].steps.is_empty() {
            return Some((self.cmds[idx].run)(&[]));
        }
        self.enter_step();
        None
    }

    fn back(&mut self) -> bool {
        if self.active.is_none() {
            return false;
        }
        if self.step > 0 {
            self.step -= 1;
            self.values.pop();
        } else {
            self.active = None;
        }
        self.enter_step();
        true
    }

    pub fn show(&mut self, ctx: &egui::Context) -> Outcome {
        let (up, down, enter, esc) = ctx.input_mut(|i| {
            (
                i.consume_key(Modifiers::NONE, Key::ArrowUp),
                i.consume_key(Modifiers::NONE, Key::ArrowDown),
                i.consume_key(Modifiers::NONE, Key::Enter),
                i.consume_key(Modifiers::NONE, Key::Escape),
            )
        });
        if esc && !self.back() {
            return Outcome::Close;
        }

        // Owned snapshot of the current step (keeps borrows simple below).
        let view = match self.active.and_then(|a| self.cmds[a].steps.get(self.step)) {
            None => View::List,
            Some(Step::Pick { prompt, .. }) => View::Pick(prompt.clone()),
            Some(Step::Input { prompt, .. }) => View::Input(prompt.clone()),
            Some(Step::Confirm(m)) => View::Confirm(m.clone()),
        };
        let entries = self.entries(&view);
        if !entries.is_empty() {
            if up {
                self.sel = self.sel.saturating_sub(1);
            }
            if down {
                self.sel = (self.sel + 1).min(entries.len() - 1);
            }
            self.sel = self.sel.min(entries.len() - 1);
        }

        let mut clicked: Option<usize> = None;
        let mut go_back = false;
        let screen = ctx.content_rect();
        let width = 680.0_f32.min(screen.width() - 32.0);
        // Use most of the window height so long lists scroll comfortably.
        // (leaves room for the search box, a picker title, and the key hints below)
        let list_h = (screen.height() - 46.0 - 160.0).clamp(200.0, 720.0);
        let area = egui::Area::new(egui::Id::unique("command_palette"))
            .order(egui::Order::Foreground)
            .anchor(Align2::CENTER_TOP, vec2(0.0, 46.0))
            .show(ctx, |ui| {
                egui::Frame::popup(ui.style()).inner_margin(8.0).show(ui, |ui| {
                    ui.set_width(width);
                    // Breadcrumb for multi-step commands: "Branch › Rename branch… — New name"
                    if let Some(a) = self.active {
                        let c = &self.cmds[a];
                        let p = match &view {
                            View::Pick(p) | View::Input(p) => p.as_str(),
                            View::Confirm(_) => tr("Confirm"),
                            View::List => "",
                        };
                        ui.horizontal(|ui| {
                            ui.add(icons::image(ui.ctx(), c.group.icon(), 13.0, theme::ACCENT()));
                            ui.label(RichText::new(format!("{} › {}", c.group.display().to_string(), c.title)).small().color(theme::ACCENT()));
                            ui.label(RichText::new(format!("— {p}")).small().color(theme::TEXT_DIM()));
                        });
                    }
                    if let View::Confirm(msg) = &view {
                        ui.add_space(4.0);
                        ui.label(msg.as_str());
                        ui.add_space(4.0);
                        ui.horizontal(|ui| {
                            if ui.button(tr("Confirm  ↵")).clicked() || enter {
                                clicked = Some(0);
                            }
                            if ui.button(tr("Back  Esc")).clicked() {
                                go_back = true;
                            }
                        });
                        return;
                    }
                    let hint = match &view {
                        View::List => tr("Search commands — branch, tag, git flow, worktree, stash…"),
                        View::Pick(_) => tr("Type to filter, ↵ to choose"),
                        _ => tr("↵ to continue, Esc to go back"),
                    };
                    let te = ui.add(egui::TextEdit::singleline(&mut self.query).hint_text(hint).desired_width(f32::INFINITY).id_salt("palette_query"));
                    if self.focus {
                        te.request_focus();
                        self.focus = false;
                    }
                    if te.changed() {
                        self.sel = 0;
                    }
                    if let View::Input(_) = view {
                        let optional = matches!(self.active.and_then(|a| self.cmds[a].steps.get(self.step)), Some(Step::Input { optional: true, .. }));
                        if enter && (optional || !self.query.trim().is_empty()) {
                            clicked = Some(0);
                        }
                        return;
                    }

                    ui.add_space(4.0);
                    if entries.is_empty() {
                        ui.weak(if matches!(view, View::List) { tr("No matching commands") } else { tr("Nothing to choose") });
                    }
                    egui::ScrollArea::vertical().max_height(list_h).min_scrolled_height(list_h).auto_shrink([false, true]).show(ui, |ui| {
                        // Header key: Some(None) = "Recent", Some(Some(g)) = group g.
                        let mut last_header: Option<Option<Group>> = None;
                        for (row, e) in entries.iter().enumerate() {
                            let (label, detail, header) = match *e {
                                Entry::Cmd(i) => {
                                    let c = &self.cmds[i];
                                    (c.title.clone(), c.hint.clone(), Some(Some(c.group)))
                                }
                                Entry::Recent(i) => {
                                    let c = &self.cmds[i];
                                    let g = c.group.display().to_string();
                                    let detail = if c.hint.is_empty() { g } else { format!("{g} · {}", c.hint) };
                                    (c.title.clone(), detail, Some(None))
                                }
                                Entry::Item(i) => match self.active.and_then(|a| self.cmds[a].steps.get(self.step)) {
                                    Some(Step::Pick { items, .. }) => (items[i].label.clone(), items[i].detail.clone(), None),
                                    _ => continue,
                                },
                            };
                            // Header: icon + name, once per group (or "Recent").
                            if let Some(h) = header
                                && last_header != Some(h)
                            {
                                if last_header.is_some() {
                                    ui.add_space(5.0);
                                }
                                let (icon, name) = match h {
                                    Some(g) => (g.icon(), g.display().to_string()),
                                    None => (Icon::History, crate::i18n::tr("Recent").to_string()),
                                };
                                ui.horizontal(|ui| {
                                    ui.add(icons::image(ui.ctx(), icon, 13.0, theme::TEXT_DIM()));
                                    ui.label(RichText::new(name.to_uppercase()).small().strong().color(theme::TEXT_DIM()));
                                });
                                last_header = Some(h);
                            }
                            let h = ui.text_style_height(&egui::TextStyle::Body) + 6.0;
                            let (rect, resp) = ui.allocate_exact_size(vec2(ui.available_width(), h), Sense::click());
                            let selected = row == self.sel;
                            if selected || resp.hovered() {
                                ui.painter().rect_filled(rect, 3.0, if selected { theme::SELECTED() } else { theme::HOVER() });
                            }
                            if selected && (up || down) {
                                resp.scroll_to_me(None);
                            }
                            let font = egui::TextStyle::Body.resolve(ui.style());
                            let small = egui::TextStyle::Small.resolve(ui.style());
                            let indent = if header.is_some() { 22.0 } else { 8.0 };
                            let p = ui.painter_at(rect);
                            // right side first: a shortcut as key caps, a description as dim text
                            let mut right = rect.right() - 8.0;
                            for part in detail.split(" · ").collect::<Vec<_>>().into_iter().rev().filter(|d| !d.is_empty()) {
                                right = if is_shortcut(part) {
                                    keycaps_right(&p, right, rect.center().y, part, &small)
                                } else {
                                    let g = p.layout_no_wrap(part.to_string(), small.clone(), theme::TEXT_DIM());
                                    let w = g.size().x;
                                    p.galley(pos2(right - w, rect.center().y - g.size().y / 2.0), g, theme::TEXT_DIM());
                                    right - w
                                } - 10.0;
                            }
                            // title: the typed letters highlighted; destructive commands in red
                            let color = if header.is_some() && is_destructive(&label) { theme::ERROR() } else { theme::TEXT() };
                            let hits = fuzzy_hits(&self.query, &label);
                            let mut job = egui::text::LayoutJob::default();
                            for (k, ch) in label.chars().enumerate() {
                                let hit = hits.contains(&k);
                                job.append(
                                    &ch.to_string(),
                                    0.0,
                                    egui::TextFormat {
                                        font_id: font.clone(),
                                        color: if hit { theme::ACCENT() } else { color },
                                        underline: if hit { egui::Stroke::new(1.0, theme::ACCENT()) } else { egui::Stroke::NONE },
                                        ..Default::default()
                                    },
                                );
                            }
                            job.wrap.max_width = (right - rect.left() - indent - 8.0).max(40.0);
                            job.wrap.max_rows = 1;
                            job.wrap.break_anywhere = true;
                            let g = p.layout_job(job);
                            p.galley(pos2(rect.left() + indent, rect.center().y - g.size().y / 2.0), g, color);
                            if resp.clicked() {
                                self.sel = row;
                                clicked = Some(row);
                            }
                        }
                    });
                    if enter && !entries.is_empty() {
                        clicked = Some(self.sel);
                    }
                    // what the keys do here
                    ui.add_space(4.0);
                    ui.separator();
                    let esc = if matches!(view, View::List) { tr("close") } else { tr("back") };
                    let run = if matches!(view, View::List) { tr("run") } else { tr("choose") };
                    ui.horizontal(|ui| {
                        let small = egui::TextStyle::Small.resolve(ui.style());
                        for (k, what) in [("↑↓", tr("move")), ("↵", run), ("Esc", esc)] {
                            let (r, _) = ui.allocate_exact_size(vec2(keycaps_width(ui, k, &small), small.size + 6.0), Sense::hover());
                            keycaps_right(ui.painter(), r.right(), r.center().y, k, &small);
                            ui.label(RichText::new(what).small().color(theme::TEXT_DIM()));
                            ui.add_space(8.0);
                        }
                    });
                });
            });

        if go_back {
            self.back();
            return Outcome::Open;
        }
        // Click outside closes.
        let outside = ctx.input(|i| i.pointer.any_pressed() && i.pointer.interact_pos().is_some_and(|p| !area.response.rect.contains(p)));
        if outside {
            return Outcome::Close;
        }
        let Some(row) = clicked else { return Outcome::Open };
        let res = match (&view, entries.get(row)) {
            (View::List, Some(Entry::Cmd(i) | Entry::Recent(i))) => self.start(*i),
            (View::Pick(_), Some(Entry::Item(i))) => {
                let v = match self.active.and_then(|a| self.cmds[a].steps.get(self.step)) {
                    Some(Step::Pick { items, .. }) => items[*i].value.clone(),
                    _ => return Outcome::Open,
                };
                self.submit(v)
            }
            (View::Input(_), _) => {
                let v = self.query.trim().to_string();
                self.submit(v)
            }
            (View::Confirm(_), _) => self.submit(String::new()),
            _ => None,
        };
        match res {
            Some(actions) => Outcome::Run(actions, self.active.map(|a| self.cmds[a].key()).unwrap_or_default()),
            None => Outcome::Open,
        }
    }

    /// Selectable rows for the current view, best matches first.
    fn entries(&self, view: &View) -> Vec<Entry> {
        let q = self.query.trim();
        match view {
            View::List => {
                let mut scored: Vec<(i32, usize)> = self
                    .cmds
                    .iter()
                    .enumerate()
                    .filter_map(|(i, c)| {
                        if q.is_empty() {
                            return Some((0, i));
                        }
                        let full = format!("{} {} {} {}", c.group.label(), c.group.display().to_string(), c.title, c.keywords);
                        fuzzy(q, &c.title).max(fuzzy(q, c.key.split_once('/').map_or("", |k| k.1))).map(|s| s + 40).max(fuzzy(q, &full)).map(|s| (s, i))
                    })
                    .collect();
                if q.is_empty() {
                    scored.sort_by_key(|&(_, i)| (self.cmds[i].group, i));
                } else {
                    // Groups ordered by their best match; commands by score inside a group.
                    let mut best = std::collections::HashMap::new();
                    for &(s, i) in &scored {
                        let e = best.entry(self.cmds[i].group).or_insert(i32::MIN);
                        *e = (*e).max(s);
                    }
                    scored.sort_by_key(|&(s, i)| (-best[&self.cmds[i].group], self.cmds[i].group, -s, i));
                }
                let recent: &[usize] = if q.is_empty() { &self.recent } else { &[] };
                recent.iter().map(|&i| Entry::Recent(i)).chain(scored.into_iter().map(|(_, i)| Entry::Cmd(i))).collect()
            }
            View::Pick(_) => {
                let Some(Step::Pick { items, .. }) = self.active.and_then(|a| self.cmds[a].steps.get(self.step)) else { return vec![] };
                let mut scored: Vec<(i32, usize)> = items
                    .iter()
                    .enumerate()
                    .filter_map(|(i, it)| if q.is_empty() { Some((0, i)) } else { fuzzy(q, &format!("{} {}", it.label, it.detail)).map(|s| (s, i)) })
                    .collect();
                scored.sort_by_key(|&(s, i)| (-s, i));
                // (a long list, like every file, narrows as you type)
                scored.into_iter().take(PICK_MAX).map(|(_, i)| Entry::Item(i)).collect()
            }
            _ => vec![],
        }
    }
}

enum View {
    List,
    Pick(String),
    Input(String),
    Confirm(String),
}

#[derive(Clone, Copy)]
enum Entry {
    Cmd(usize),
    /// A command shown again under "Recent" (empty search only).
    Recent(usize),
    Item(usize),
}

/// Is this hint a keyboard shortcut ("⌘⇧↩", "Ctrl+R", "⌃Tab")?
fn is_shortcut(h: &str) -> bool {
    let h = h.trim();
    h.starts_with(['⌘', '⌃', '⇧', '⌥']) || ["Ctrl+", "Alt+", "Shift+", "Cmd+"].iter().any(|p| h.starts_with(p))
}

/// Commands that delete or throw work away (shown in red).
fn is_destructive(title: &str) -> bool {
    let t = title.to_lowercase();
    ["delete", "force", "discard", "drop", "prune", "remove", "abort"].iter().any(|w| t.starts_with(w)) || t.contains("hard reset") || t.contains("(hard")
}

/// A shortcut split into keys: "Ctrl+Shift+Tab" → [Ctrl, Shift, Tab]; "⌘⇧↩" → [⌘, ⇧, ↩].
fn keys(s: &str) -> Vec<String> {
    if s.contains('+') && s.len() > 1 {
        return s.split('+').filter(|k| !k.is_empty()).map(str::to_string).collect();
    }
    // macOS symbols: one cap per modifier, then the rest as one key
    let mut out = vec![];
    let mut rest = String::new();
    for c in s.chars() {
        if "⌘⌃⇧⌥".contains(c) && rest.is_empty() {
            out.push(c.to_string());
        } else {
            rest.push(c);
        }
    }
    if !rest.is_empty() {
        out.push(rest);
    }
    out
}

pub fn keycaps_width(ui: &egui::Ui, s: &str, font: &egui::FontId) -> f32 {
    keys(s).iter().map(|k| ui.fonts_mut(|f| f.layout_no_wrap(k.clone(), font.clone(), theme::TEXT()).size().x) + 10.0 + 3.0).sum::<f32>() - 3.0
}

/// Draw a shortcut as key caps whose right edge is `right`; returns the left edge.
pub fn keycaps_right(p: &egui::Painter, right: f32, y: f32, s: &str, font: &egui::FontId) -> f32 {
    let mut x = right;
    for k in keys(s).iter().rev() {
        let g = p.layout_no_wrap(k.clone(), font.clone(), theme::TEXT());
        let r = egui::Rect::from_min_size(pos2(x - g.size().x - 10.0, y - (g.size().y + 4.0) / 2.0), vec2(g.size().x + 10.0, g.size().y + 4.0));
        p.rect_filled(r, 4.0, theme::BG_DARK());
        p.rect_stroke(r, 4.0, egui::Stroke::new(1.0, theme::TEXT_DIM().gamma_multiply(0.45)), egui::StrokeKind::Inside);
        p.galley(pos2(r.left() + 5.0, r.top() + 2.0), g, theme::TEXT());
        x = r.left() - 3.0;
    }
    x + 3.0
}

/// Which characters of `text` the query matched (the same walk as `fuzzy`).
fn fuzzy_hits(query: &str, text: &str) -> Vec<usize> {
    let q: Vec<char> = query.chars().filter(|c| !c.is_whitespace()).flat_map(char::to_lowercase).collect();
    if q.is_empty() || fuzzy(query, text).is_none() {
        return vec![];
    }
    // the query as one piece ("branch" in "Rebase current branch") beats
    // scattered letters (Re-b-ase cu-r-rent…)
    let lower: Vec<char> = text.chars().flat_map(char::to_lowercase).collect();
    if lower.len() == text.chars().count()
        && let Some(start) = (0..lower.len().saturating_sub(q.len() - 1)).find(|&i| lower[i..i + q.len()] == q[..])
    {
        return (start..start + q.len()).collect();
    }
    let mut out = vec![];
    let mut qi = 0;
    for (i, c) in text.chars().enumerate() {
        if qi < q.len() && c.to_lowercase().next() == Some(q[qi]) {
            out.push(i);
            qi += 1;
        }
    }
    out
}

/// Subsequence fuzzy match (case-insensitive, spaces in the query ignored).
/// Rewards consecutive runs and word starts; `None` if not all chars match.
pub fn fuzzy(query: &str, text: &str) -> Option<i32> {
    let q: Vec<char> = query.chars().filter(|c| !c.is_whitespace()).flat_map(char::to_lowercase).collect();
    if q.is_empty() {
        return Some(0);
    }
    let t: Vec<char> = text.chars().collect();
    let mut score = 0;
    let mut qi = 0;
    let mut last: Option<usize> = None;
    for (i, &c) in t.iter().enumerate() {
        if qi < q.len() && c.to_lowercase().next() == Some(q[qi]) {
            let word_start = i == 0 || matches!(t[i - 1], ' ' | ':' | '/' | '-' | '_' | '.' | '›' | '(');
            score += 10;
            if word_start {
                score += 20;
            }
            match last {
                Some(l) if l + 1 == i => score += 15,
                Some(l) => score -= ((i - l - 1) as i32).min(10),
                None => score -= (i as i32).min(10),
            }
            last = Some(i);
            qi += 1;
        }
    }
    (qi == q.len()).then_some(score)
}

#[cfg(test)]
mod tests {
    use super::{fuzzy, fuzzy_hits, is_destructive, is_shortcut, keys};

    #[test]
    fn hints_and_keys() {
        assert!(is_shortcut("⌘⇧↩") && is_shortcut("Ctrl+R") && is_shortcut("⌃Tab"));
        assert!(!is_shortcut("all remotes, prune") && !is_shortcut("new tab"));
        assert_eq!(keys("Ctrl+Shift+Tab"), ["Ctrl", "Shift", "Tab"]);
        assert_eq!(keys("⌘⇧↩"), ["⌘", "⇧", "↩"]);
        assert_eq!(keys("⌃Tab"), ["⌃", "Tab"]);
        assert!(is_destructive("Delete branch…") && is_destructive("Force delete branch…") && !is_destructive("New branch…"));
        assert_eq!(fuzzy_hits("nb", "New branch…"), [0, 4]);
        assert_eq!(fuzzy_hits("branch", "Rebase current branch onto…"), (15..21).collect::<Vec<_>>());
        assert!(fuzzy_hits("zz", "New branch…").is_empty());
    }

    #[test]
    fn fuzzy_ranks_word_starts_and_runs() {
        assert!(fuzzy("nb", "New branch…").is_some());
        assert!(fuzzy("xyz", "New branch…").is_none());
        // "ff" should prefer "Feature: Finish" over "Fetch from remote"
        assert!(fuzzy("ff", "Feature: Finish…") > fuzzy("ff", "Fetch (all remotes, prune)"));
        assert!(fuzzy("tag", "Create tag…") > fuzzy("tag", "Stash with message…"));
        assert_eq!(fuzzy("", "anything"), Some(0));
    }
}
