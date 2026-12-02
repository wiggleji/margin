//! Virtualised diff view: all files/hunks/lines are flattened into rows and
//! only visible rows are painted, so multi-MB diffs stay smooth.
//!
//! Two layouts, switched from the bar above the diff: inline (unified) and
//! side by side (old left, new right; removed/added runs paired up).
//! Long lines wrap onto extra rows (no sideways scrolling).
//! Layout of the scrolled page: an optional header (commit details), then
//! the toolbar, then the rows. The toolbar sticks to the top once the header
//! has scrolled away (showing the commit title), so nothing ever resizes.
//! The code text can be selected by dragging (not line numbers or signs; in
//! side by side, one side at a time) and copied with ⌘C or the context menu.
//! Within paired changed lines the changed words are highlighted; whitespace
//! changes can be ignored (git -w); ⌥↑/⌥↓ jump between changes.

use crate::i18n::tr;
use crate::app::HunkOp;
use crate::theme;
use eframe::egui::{self, Align2, Color32, FontId, Rect, Sense, Shape, Stroke, Ui, pos2, vec2};
use margin_core::diff::{FileDiff, LineKind};
use std::collections::HashMap;

/// Diff display options (remembered in state.json).
#[derive(Clone, Copy, PartialEq, Eq, Default)]
pub struct DiffPrefs {
    /// Side by side instead of inline.
    pub split: bool,
    /// `git diff -w`: hide whitespace-only changes.
    pub ignore_ws: bool,
    /// Files start expanded in commits / staged / unstaged (Settings → Diffs).
    pub expand_commit: bool,
    pub expand_staged: bool,
    pub expand_unstaged: bool,
    /// Focus mode is on (the diff has the whole window); not saved.
    pub focused: bool,
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum DiffMode {
    /// Working directory: an Unstaged and a Staged section, per-file buttons.
    Working,
    Commit,
}

/// Which list a file belongs to (decides its default expansion and buttons).
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub enum Section {
    Commit,
    Conflicted,
    Unstaged,
    Staged,
}

/// Row and section button names (English keys, shown with `tr_dyn`),
/// spelled out here so the translation test sees them.
#[cfg(test)]
#[allow(dead_code)]
fn row_button_texts() -> [String; 7] {
    use crate::i18n::tr_dyn;
    [tr_dyn("Stage"), tr_dyn("Unstage"), tr_dyn("Discard"), tr_dyn("Resolve…"), tr_dyn("Stage all"), tr_dyn("Discard all"), tr_dyn("Unstage all")]
}

/// Extra width inside the small row buttons (Stage, Discard, Stage all…)
/// beyond egui's button padding, so their words don't touch the edges.
const ROW_BTN_PAD: f32 = 14.0;

/// Id of the card for a new comment (not on GitHub yet).
pub const DRAFT: &str = "draft";

/// Ids of comments waiting in a review that isn't submitted yet (review
/// mode): `pending:<n>`. Their cards say Pending and offer Remove.
pub const PENDING: &str = "pending:";

/// A PR review thread to show inside the diff, on `line` of `path`.
#[derive(Clone, PartialEq, Debug)]
pub struct InlineThread {
    /// GraphQL node id, and the branch whose PR it's on (for reply / resolve).
    pub id: String,
    pub branch: String,
    pub path: String,
    pub line: u64,
    pub old_side: bool,
    pub resolved: bool,
    pub outdated: bool,
    pub pr: u64,
    /// (author, body, date, url), oldest first.
    pub comments: Vec<(String, String, String, String)>,
}

/// Working-directory diff, loaded in the background.
pub struct WorkDiff {
    pub unstaged: Vec<FileDiff>,
    pub staged: Vec<FileDiff>,
    /// Paths with merge conflicts (shown first, no diff).
    pub conflicted: Vec<String>,
    pub truncated: bool,
}

/// Something the user did in the diff that the app carries out.
pub enum DiffEvent {
    Hunk(DiffAction),
    Stage(Vec<String>),
    Unstage(Vec<String>),
    /// Open the conflict editor on this file.
    Resolve(String),
    /// The stash dialog with these files picked.
    Stash(Vec<String>),
    /// Look up people to @mention matching this (a comment box asks).
    Mention(String),
    /// Asks for confirmation first.
    Discard(Vec<String>),
    CopyPath(String),
    /// Open this file's history, or its blame.
    FileHistory { path: String, blame: bool },
    OpenUrl(String),
    /// Reply to a review thread / resolve or reopen it.
    ThreadReply { id: String, branch: String, body: String },
    ThreadResolve { id: String, branch: String, resolve: bool },
    /// Start a new review thread on a line of this commit.
    ThreadNew { branch: String, path: String, line: u64, old_side: bool, body: String },
    /// Take a pending comment (`PENDING…` id) out of the review being written.
    PendingRemove { id: String },
    /// The focus button: give the diff the whole window, or bring the rest back.
    ToggleFocus,
}

#[derive(Clone, Copy)]
enum Row {
    File(usize),
    Hunk(usize, usize),
    /// "UNSTAGED (3)" / "STAGED (1)" header with stage-all buttons.
    Section(Section),
    /// Space for a PR review thread under its line (the card is painted over it).
    Thread,
    /// Blank space before a file that follows an open one, so the code of
    /// one file doesn't run into the next header.
    Gap,
    /// (file, hunk, line, wrapped segment)
    Line(usize, usize, usize, usize),
    /// Side by side: (file, hunk, old line, new line, wrapped segment) — either side may be empty.
    Pair(usize, usize, Option<usize>, Option<usize>, usize),
    Note(usize),
}

pub struct DiffAction {
    pub file: usize,
    pub hunk: usize,
    pub op: HunkOp,
    /// Only these changed lines of the hunk (indices into its lines); empty: the whole hunk.
    pub lines: Vec<usize>,
}

/// Find in the diff: the query, its matches, the current one.
#[derive(Default)]
pub struct Find {
    pub open: bool,
    pub query: String,
    /// (file, hunk, line, byte start, byte end) in the line's text
    hits: Vec<(usize, usize, usize, usize, usize)>,
    pub cur: usize,
    /// More matches than are kept.
    capped: bool,
    /// Give the box keyboard focus next frame.
    focus: bool,
    /// What `hits` were found for: (query, files generation).
    built: (String, u64),
}

/// Set (temp data) by a diff the pointer is over, each frame; the app reads
/// it to send ⌘F there instead of to the commit search.
pub const DIFF_HOVERED: &str = "diff-hovered";
/// Set by the app: the hovered diff opens its find box.
pub const FIND_REQUEST: &str = "diff-find-request";

/// Matches kept at most (enough to step through; the count says "+").
const FIND_MAX: usize = 5000;

impl Find {
    pub fn count(&self) -> (usize, bool) {
        (self.hits.len(), self.capped)
    }
}

#[derive(Default)]
pub struct DiffView {
    pub files: Vec<FileDiff>,
    pub truncated: bool,
    pub loading: bool,
    pub error: Option<String>,
    /// Section of each file (parallel to `files`).
    sections: Vec<Section>,
    /// Files the user expanded/collapsed by hand, by (section, path); kept
    /// across reloads of the working directory. `true` = expanded.
    toggled: HashMap<(Section, String), bool>,
    /// Expansion defaults the rows were built with.
    defaults: (bool, bool, bool),
    rows: Vec<Row>,
    /// Columns per visual row; longer lines wrap.
    cols: usize,
    /// Rows are built for this layout.
    split: bool,
    /// Changed byte ranges per (file, hunk, line), for word highlighting.
    words: HashMap<(usize, usize, usize), Vec<(usize, usize)>>,
    /// Syntax tokens per (file, hunk, line), for files in a known language.
    syntax: HashMap<(usize, usize, usize), Vec<crate::syntax::Span>>,
    /// Scroll position (for next / previous change) and a pending jump.
    offset: f32,
    jump: Option<f32>,
    /// Hunk row briefly highlighted after a jump (row, start time).
    flash: Option<(usize, f64)>,
    /// Text selection in the code, and whether a drag is extending it.
    sel: Option<TextSel>,
    dragging: bool,
    /// A drag that started on a line number selects whole lines from this
    /// line (its first and last wrapped rows).
    line_drag: Option<(usize, usize)>,
    /// Height of the header above the toolbar (measured last frame).
    header_h: f32,
    /// ↑/↓ clicked in the toolbar, applied next frame.
    pending_nav: i32,
    /// PR review threads shown under their lines (commit diffs).
    threads: Vec<InlineThread>,
    /// Rows each thread takes (measured at `thread_w`), which are open, and
    /// where they sit: (thread, first row, rows).
    thread_h: Vec<usize>,
    thread_open: Vec<bool>,
    thread_w: f32,
    thread_at: Vec<(usize, usize, usize)>,
    /// Top of each row in the page (one more entry: the end). File rows are
    /// taller than code rows, so rows aren't all the same height.
    row_top: Vec<f32>,
    /// Thread being replied to (id) and the draft; threads with a request in flight.
    reply: Option<String>,
    reply_text: String,
    reply_focus: bool,
    thread_busy: std::collections::HashSet<String>,
    /// Where new review comments go: (branch, PR number). None: no "+" on lines.
    comment_target: Option<(String, u64)>,
    /// Scroll smoothly to this offset (next / previous change).
    glide_to: Option<f32>,
    /// A file to scroll to on the next frame (see `goto_file`).
    goto: Option<usize>,
    /// The file at the top of the view, as of the last frame.
    top_file: Option<usize>,
    /// Row of the change last jumped to, and the viewport height.
    nav_row: Option<usize>,
    view_h: f32,
    /// Find in the diff (⌘F with the pointer over it, or the toolbar's 🔍).
    pub find: Find,
    /// Bumped whenever the files change (matches are found again).
    files_gen: u64,
    /// Scroll to the current match next frame.
    find_jump: bool,
    /// Text rows of the reply box (it grows with the comment).
    reply_rows: usize,
    /// Pixels the reply box came out taller than computed (see `ThreadState`).
    reply_extra: u16,
}

/// Content scrolled above the diff (commit details), and the short title
/// shown in the toolbar once it has scrolled away.
pub struct Header<'a> {
    pub ui: &'a mut dyn FnMut(&mut Ui),
    pub title: String,
}

/// What the toolbar was used for this frame.
#[derive(Default)]
struct BarOut {
    /// Find: open it, step (±1), close it.
    find_open: bool,
    find_step: i32,
    find_close: bool,
    all: Option<bool>,
    nav: i32,
    ws: Option<bool>,
    split: Option<bool>,
    focus: bool,
}

/// The toolbar above the rows: counts, collapse/expand all, ↑↓, whitespace,
/// layout; `title` (faded in by `title_a`) once the header is out of view.
#[allow(clippy::too_many_arguments)]
fn diff_bar(ui: &mut Ui, n: usize, added: usize, removed: usize, collapsed_all: bool, prefs: &DiffPrefs, title: Option<&str>, title_a: f32, loading: bool, focused: bool, find: &mut Find) -> BarOut {
    let mut out = BarOut::default();
    let find_key = if cfg!(target_os = "macos") { "⌘F" } else { "Ctrl+F" };
    // Stuck under a scrolled-away header: the commit title takes the place of
    // the counts (they're in the header); it fades in.
    let stuck = title.is_some() && title_a > 0.01 && !find.open;
    // A narrow column gets shorter labels instead of pushing past its edge.
    let narrow = ui.available_width() < 420.0 * (ui.style().text_styles[&egui::TextStyle::Body].size / 13.0).max(1.0);
    ui.horizontal_centered(|ui| {
        // Find: the box takes the left of the toolbar while it's open
        if find.open {
            let mut done = false;
                let w = (ui.available_width() * 0.35).clamp(110.0, 240.0);
                let te = ui.add(egui::TextEdit::singleline(&mut find.query).hint_text(tr("Find in diff")).desired_width(w).id_salt("diff-find"));
                if std::mem::take(&mut find.focus) {
                    te.request_focus();
                }
                // ↵ next, ⇧↵ previous (the box keeps focus), Esc closes
                if te.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter)) {
                    out.find_step = if ui.input(|i| i.modifiers.shift) { -1 } else { 1 };
                    te.request_focus();
                }
                if te.has_focus() && ui.input(|i| i.key_pressed(egui::Key::Escape)) || te.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Escape)) {
                    done = true;
                }
                let (n, capped) = find.count();
                let label = match (n, find.query.is_empty()) {
                    (_, true) => String::new(),
                    (0, false) => tr("No matches").to_string(),
                    (n, _) => format!("{} of {n}{}", find.cur + 1, if capped { "+" } else { "" }),
                };
                if !label.is_empty() {
                    ui.label(egui::RichText::new(label).small().color(if n == 0 { theme::ERROR() } else { theme::TEXT_DIM() }));
                }
                use crate::widgets::{Glyph, icon_button};
                if n > 0 {
                    if icon_button(ui, Glyph::ArrowUp, tr("Previous match (⇧↵)")).clicked() {
                        out.find_step = -1;
                    }
                    if icon_button(ui, Glyph::ArrowDown, tr("Next match (↵)")).clicked() {
                        out.find_step = 1;
                    }
                }
                if icon_button(ui, Glyph::Close, tr("Close (Esc)")).clicked() {
                    done = true;
                }
                ui.add_space(6.0);
            if done {
                out.find_close = true;
            }
        }
        if !stuck && !find.open {
            let files = if narrow { format!("{n}") } else { tfn!(n, "{n} file", "{n} files") };
            ui.label(egui::RichText::new(files).small().color(theme::TEXT_DIM())).on_hover_text(tfn!(n, "{n} changed file", "{n} changed files"));
            // only the sides that changed
            if added > 0 {
                ui.label(egui::RichText::new(format!("+{added}")).small().color(theme::ADDED()));
            }
            if removed > 0 {
                ui.label(egui::RichText::new(format!("−{removed}")).small().color(theme::REMOVED()));
            }
        }
        let fold_tip = if collapsed_all { tr("Expand all files") } else { tr("Collapse all files") };
        if n > 1 && !stuck && !find.open && crate::widgets::icon_button(ui, crate::widgets::Glyph::Fold { fold: !collapsed_all }, fold_tip).clicked() {
            out.all = Some(!collapsed_all);
        }
        if loading {
            ui.add(egui::Spinner::new().size(12.0));
        }
        // controls on the right; the title fills the space between (no shifting)
        let right = ui.available_width();
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            use crate::widgets::{Glyph, Seg, icon_button, segmented};
            let key = if cfg!(target_os = "macos") { "⌘⇧↩" } else { "Ctrl+Shift+Enter" };
            let tip = if focused { tf!("Show the branches and history again ({key})", key = key) } else { tf!("Focus on the diff: hide the branches and history ({key})", key = key) };
            if icon_button(ui, Glyph::Focus { on: focused }, &tip).clicked() {
                out.focus = true;
            }
            ui.add_space(2.0);
            // (right-to-left: the segments are laid out left to right inside)
            let layouts = [Seg::glyph(Glyph::Inline).tip(tr("Inline")), Seg::glyph(Glyph::SideBySide).tip(tr("Side by side"))];
            if let Some(i) = segmented(ui, &layouts, Some(prefs.split as usize)) {
                out.split = Some(i == 1);
            }
            ui.add_space(4.0);
            // (while finding, the find box's own ↑↓ take the room)
            if !find.open {
                let ws_tip = if prefs.ignore_ws {
                    tr("Ignore whitespace: on\nChanges that only touch spaces, tabs or indentation are hidden (git diff -w). Click to show them.")
                } else {
                    tr("Ignore whitespace: off\nClick to hide changes that only touch spaces, tabs or indentation (git diff -w).")
                };
                if crate::widgets::toggle_icon(ui, prefs.ignore_ws, Glyph::Whitespace, ws_tip).clicked() {
                    out.ws = Some(!prefs.ignore_ws);
                }
                ui.add_space(4.0);
                let alt = if cfg!(target_os = "macos") { "⌥" } else { "Alt+" };
                if icon_button(ui, Glyph::ArrowDown, &tf!("Next change ({alt}↓)", alt = alt)).clicked() {
                    out.nav = 1;
                }
                if icon_button(ui, Glyph::ArrowUp, &tf!("Previous change ({alt}↑)", alt = alt)).clicked() {
                    out.nav = -1;
                }
            }
            if !find.open && icon_button(ui, Glyph::Search, &tf!("Find in diff ({find_key} with the pointer over the diff)", find_key = find_key)).clicked() {
                out.find_open = true;
            }
            if let (Some(t), true) = (title, stuck) {
                let w = (ui.available_width() - 8.0).max(0.0);
                if w > 40.0 && right > 0.0 {
                    ui.add_space(8.0);
                    // left-aligned in the space left of the controls
                    ui.allocate_ui_with_layout(egui::vec2(w, ui.available_height()), egui::Layout::left_to_right(egui::Align::Center), |ui| {
                        ui.add(egui::Label::new(egui::RichText::new(t).strong().color(theme::TEXT().gamma_multiply(title_a))).truncate());
                    });
                }
            }
        });
    });
    out
}

/// Which text column a selection is in.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Side {
    Inline,
    Old,
    New,
}

/// Selection from `a` to `b` (row, column within that row's wrapped segment).
#[derive(Clone, Copy, PartialEq, Debug)]
struct TextSel {
    side: Side,
    a: (usize, usize),
    b: (usize, usize),
}

impl TextSel {
    fn ordered(&self) -> ((usize, usize), (usize, usize)) {
        if self.a <= self.b { (self.a, self.b) } else { (self.b, self.a) }
    }
}

/// Where rows are on screen (for mapping the pointer to text).
#[derive(Clone, Copy)]
struct Geo {
    x0: f32,
    top0: f32,
    width: f32,
    row_h: f32,
    char_w: f32,
    gutter: f32,
}

/// The selectable text of one row on one side.
struct RowText<'a> {
    /// Identity of the source line (file, hunk, line) — wrapped rows share it.
    line: (usize, usize, usize),
    text: &'a str,
    /// This row's columns of the line (tabs = 4 columns).
    from: usize,
    to: usize,
    /// x of column `from`, and the clickable text area.
    text_x: f32,
    rect: Rect,
}

impl DiffView {
    /// A comment is being written (it would be lost on a restart).
    pub fn has_draft(&self) -> bool {
        self.reply.is_some() && !self.reply_text.trim().is_empty()
    }

    /// A commit's diff (all files in one list).
    pub fn set(&mut self, files: Vec<FileDiff>, truncated: bool) {
        self.toggled.clear();
        self.sections = vec![Section::Commit; files.len()];
        self.set_files(files, truncated);
    }

    /// The working directory: conflicts, unstaged, then staged files.
    /// Hand-made expand/collapse choices survive the reload.
    pub fn set_work(&mut self, w: WorkDiff) {
        let mut files = vec![];
        let mut sections = vec![];
        for p in &w.conflicted {
            files.push(FileDiff { old_path: Some(p.clone()), new_path: Some(p.clone()), header: vec![], hunks: vec![], binary: false, added: 0, removed: 0 });
            sections.push(Section::Conflicted);
        }
        sections.extend(std::iter::repeat_n(Section::Unstaged, w.unstaged.len()));
        sections.extend(std::iter::repeat_n(Section::Staged, w.staged.len()));
        files.extend(w.unstaged);
        files.extend(w.staged);
        self.sections = sections;
        let (offset, jump) = (self.offset, self.jump);
        self.set_files(files, w.truncated);
        // keep the scroll position while staging / unstaging
        self.offset = offset;
        self.jump = jump.or(Some(offset));
    }

    fn set_files(&mut self, files: Vec<FileDiff>, truncated: bool) {
        self.files = files;
        self.files_gen += 1;
        self.truncated = truncated;
        self.loading = false;
        self.error = None;
        self.words = word_highlights(&self.files);
        self.syntax = syntax_spans(&self.files);
        self.threads.clear();
        self.thread_at.clear();
        self.reply = None;
        self.reply_text.clear();
        self.sel = None;
        self.dragging = false;
        self.line_drag = None;
        self.nav_row = None;
        self.offset = 0.0;
        self.jump = Some(0.0);
        self.rebuild();
    }

    pub fn clear(&mut self) {
        self.files.clear();
        self.sections.clear();
        self.rows.clear();
        self.error = None;
        self.loading = false;
    }

    pub fn set_error(&mut self, e: String) {
        self.clear();
        self.error = Some(e);
    }

    /// Find `self.find.query` in every line of every file (case-insensitive
    /// unless the query has a capital letter). Keeps the current match
    /// where it can; jumps to the first one for a new query.
    fn find_matches(&mut self) {
        let q = self.find.query.clone();
        let key = (q.clone(), self.files_gen);
        if self.find.built == key {
            return;
        }
        let new_query = self.find.built.0 != q;
        self.find.built = key;
        self.find.hits.clear();
        self.find.capped = false;
        if q.is_empty() {
            return;
        }
        let case = q.chars().any(char::is_uppercase);
        let needle = if case { q.clone() } else { q.to_lowercase() };
        'all: for (fi, f) in self.files.iter().enumerate() {
            for (hi, h) in f.hunks.iter().enumerate() {
                for (li, l) in h.lines.iter().enumerate() {
                    if l.kind == LineKind::NoNewline {
                        continue;
                    }
                    // lowercase char by char keeps byte offsets for ASCII; other
                    // scripts are matched as they are
                    let hay: std::borrow::Cow<str> = if case || !l.text.is_ascii() { std::borrow::Cow::Borrowed(&l.text) } else { std::borrow::Cow::Owned(l.text.to_ascii_lowercase()) };
                    let n = if case || !l.text.is_ascii() { q.as_str() } else { needle.as_str() };
                    let mut from = 0;
                    while let Some(at) = hay[from..].find(n) {
                        let s = from + at;
                        self.find.hits.push((fi, hi, li, s, s + n.len()));
                        if self.find.hits.len() >= FIND_MAX {
                            self.find.capped = true;
                            break 'all;
                        }
                        from = s + n.len().max(1);
                    }
                }
            }
        }
        if new_query || self.find.cur >= self.find.hits.len() {
            self.find.cur = 0;
        }
        if new_query && !self.find.hits.is_empty() {
            self.find_jump = true;
        }
    }

    /// Step to the next (+1) or previous (−1) match.
    fn find_step(&mut self, d: i32) {
        let n = self.find.hits.len();
        if n == 0 {
            return;
        }
        self.find.cur = (self.find.cur as i64 + d as i64).rem_euclid(n as i64) as usize;
        self.find_jump = true;
    }

    /// The row showing match `k` (its file opened if it was folded).
    fn find_row(&mut self, k: usize) -> Option<usize> {
        let (fi, hi, li, s, _) = *self.find.hits.get(k)?;
        if !self.is_open(fi) {
            self.set_open(fi, true);
            self.rebuild();
        }
        // the wrapped segment the match starts in
        let text = &self.files[fi].hunks[hi].lines[li].text;
        let col: usize = text[..s.min(text.len())].chars().map(|c| if c == '\t' { 4 } else { 1 }).sum();
        let seg = wrap_ranges(text, self.cols).iter().position(|&(a, b)| col >= a && col < b.max(a + 1)).unwrap_or(0);
        self.rows.iter().position(|r| match *r {
            Row::Line(f, h, l, sg) => (f, h, l, sg) == (fi, hi, li, seg),
            Row::Pair(f, h, o, n, sg) => (f, h, sg) == (fi, hi, seg) && (o == Some(li) || n == Some(li)),
            _ => false,
        })
    }

    /// The selectable text of `row` on `side`, positioned by `geo`.
    /// The file a row belongs to (rows between files: the one above).
    fn file_at(&self, row: usize) -> Option<usize> {
        self.rows[..=row.min(self.rows.len().saturating_sub(1))].iter().rev().find_map(|r| match *r {
            Row::File(fi) | Row::Hunk(fi, _) | Row::Line(fi, ..) | Row::Pair(fi, ..) | Row::Note(fi) => Some(fi),
            _ => None,
        })
    }

    /// Top of row `i` within the rows (the end for `i == rows.len()`).
    fn ry(&self, i: usize) -> f32 {
        self.row_top.get(i).or(self.row_top.last()).copied().unwrap_or(0.0)
    }

    /// Height of row `i`.
    fn rh(&self, i: usize) -> f32 {
        self.ry(i + 1) - self.ry(i)
    }

    /// The row at height `y` within the rows (clamped to the first / last).
    fn row_at(&self, y: f32) -> usize {
        self.row_top.partition_point(|&t| t <= y).saturating_sub(1).min(self.rows.len().saturating_sub(1))
    }

    /// The changed lines of hunk (fi, hi) the code selection touches (in
    /// side by side, both halves of a selected row): what "Stage lines" takes.
    fn selected_lines(&self, fi: usize, hi: usize) -> Vec<usize> {
        let Some(s) = self.sel.filter(|s| s.a != s.b) else { return vec![] };
        let (a, b) = s.ordered();
        let lines = &self.files[fi].hunks[hi].lines;
        let mut out = std::collections::BTreeSet::new();
        for r in a.0..=b.0.min(self.rows.len().saturating_sub(1)) {
            match self.rows[r] {
                Row::Line(f, h, l, _) if (f, h) == (fi, hi) => {
                    out.insert(l);
                }
                Row::Pair(f, h, o, n, _) if (f, h) == (fi, hi) => {
                    out.extend(o);
                    out.extend(n);
                }
                _ => {}
            }
        }
        out.into_iter().filter(|&l| matches!(lines[l].kind, LineKind::Added | LineKind::Removed)).collect()
    }

    fn row_text(&self, row: usize, side: Side, geo: &Geo) -> Option<RowText<'_>> {
        let top = geo.top0 + self.ry(row);
        let (fi, hi, li, seg, left, right) = match (*self.rows.get(row)?, side) {
            (Row::Line(fi, hi, li, seg), Side::Inline) => (fi, hi, li, seg, geo.x0 + geo.gutter, geo.x0 + geo.width),
            (Row::Pair(fi, hi, Some(li), _, seg), Side::Old) => (fi, hi, li, seg, geo.x0 + geo.char_w * 6.0 + 8.0, geo.x0 + geo.width / 2.0),
            (Row::Pair(fi, hi, _, Some(li), seg), Side::New) => (fi, hi, li, seg, geo.x0 + geo.width / 2.0 + geo.char_w * 6.0 + 8.0, geo.x0 + geo.width),
            _ => return None,
        };
        let text = self.files[fi].hunks[hi].lines[li].text.as_str();
        let (from, to) = *wrap_ranges(text, self.cols.max(10)).get(seg)?;
        let rect = Rect::from_min_max(pos2(left - geo.char_w * 0.5, top), pos2(right, top + self.rh(row)));
        Some(RowText { line: (fi, hi, li), text, from, to, text_x: left, rect })
    }

    /// The selected code as plain text: original characters (tabs kept),
    /// wrapped rows of one line joined, lines separated by newlines.
    fn selected_text(&self, geo: Option<Geo>) -> String {
        let (Some(s), Some(geo)) = (self.sel, geo) else { return String::new() };
        let (a, b) = s.ordered();
        let mut out = String::new();
        let mut prev = None;
        for row in a.0..=b.0 {
            let Some(t) = self.row_text(row, s.side, &geo) else { continue };
            let c0 = t.from + if row == a.0 { a.1 } else { 0 };
            let c1 = if row == b.0 { t.from + b.1 } else { t.to };
            if prev.is_some() && prev != Some(t.line) {
                out.push('\n');
            }
            out.push_str(&slice_cols(t.text, c0, c1));
            prev = Some(t.line);
        }
        out
    }

    /// PR review threads for this diff (commit view). Rebuilds when they change.
    pub fn set_threads(&mut self, mut t: Vec<InlineThread>) {
        // a new comment being written stays
        if let Some(d) = self.threads.iter().find(|x| x.id == DRAFT) {
            t.push(d.clone());
        }
        if t == self.threads {
            return;
        }
        // open by default, unless resolved or outdated (those fold to one line);
        // a thread already shown keeps its state unless it was just resolved / reopened
        let open = |n: &InlineThread| {
            let old = self.threads.iter().position(|o| o.id == n.id && !n.id.is_empty() && o.resolved == n.resolved);
            old.map_or(!(n.resolved || n.outdated), |i| self.thread_open[i])
        };
        self.thread_open = t.iter().map(open).collect();
        if self.reply.as_ref().is_some_and(|id| !t.iter().any(|n| &n.id == id)) {
            self.reply = None;
        }
        self.threads = t;
        self.thread_w = 0.0; // re-measure
        self.thread_h.clear();
        self.rebuild();
    }

    /// A reply / resolve / new comment for thread `id` finished (the PR
    /// reloads after a success, bringing a new thread in).
    pub fn thread_done(&mut self, id: &str, ok: bool) {
        self.thread_busy.remove(id);
        if ok && self.reply.as_deref() == Some(id) {
            self.reply = None;
            self.reply_text.clear();
        }
        if ok && id == DRAFT {
            self.drop_draft();
        }
        self.thread_w = 0.0; // re-measure
    }

    /// Lines can get new review comments, posted to this branch's PR.
    pub fn set_comment_target(&mut self, target: Option<(String, u64)>) {
        if target.is_none() {
            self.drop_draft();
        }
        self.comment_target = target;
    }

    /// Open a new-comment card under a line.
    fn open_draft(&mut self, path: String, line: u64, old_side: bool) {
        let Some((branch, pr)) = self.comment_target.clone() else { return };
        self.drop_draft();
        self.threads.push(InlineThread { id: DRAFT.into(), branch, path, line, old_side, resolved: false, outdated: false, pr, comments: vec![] });
        self.thread_open.push(true);
        self.reply = Some(DRAFT.into());
        self.reply_text.clear();
        self.reply_focus = true;
        self.thread_h.clear(); // re-measure
        self.rebuild();
    }

    fn drop_draft(&mut self) {
        if let Some(i) = self.threads.iter().position(|t| t.id == DRAFT) {
            self.threads.remove(i);
            self.thread_open.remove(i);
            self.thread_h.clear();
            if self.reply.as_deref() == Some(DRAFT) {
                self.reply = None;
                self.reply_text.clear();
            }
            self.rebuild();
        }
    }

    /// Expand or collapse file `fi` (review mode folds files marked Viewed).
    pub fn set_file_open(&mut self, fi: usize, open: bool) {
        // (recorded even when it matches the current default, which may not be
        // set yet before the first frame)
        if fi < self.files.len() {
            self.set_open(fi, open);
            self.rebuild();
        }
    }

    /// Scroll to file `fi` (opening it if it's collapsed).
    pub fn goto_file(&mut self, fi: usize) {
        if fi < self.files.len() {
            if !self.is_open(fi) {
                self.set_open(fi, true);
                self.rebuild();
            }
            self.goto = Some(fi);
        }
    }

    /// The file at the top of the view (for highlighting it in a file list).
    pub fn top_file(&self) -> Option<usize> {
        self.top_file
    }

    pub fn section(&self, fi: usize) -> Option<Section> {
        self.sections.get(fi).copied()
    }

    fn is_open(&self, fi: usize) -> bool {
        let sec = self.sections.get(fi).copied().unwrap_or(Section::Commit);
        let key = (sec, self.files[fi].display_path().to_string());
        self.toggled.get(&key).copied().unwrap_or(match sec {
            // very large commits start collapsed regardless
            Section::Commit => self.defaults.0 && self.files.len() <= 200,
            Section::Staged => self.defaults.1,
            Section::Unstaged => self.defaults.2,
            Section::Conflicted => true,
        })
    }

    fn set_open(&mut self, fi: usize, open: bool) {
        let sec = self.sections.get(fi).copied().unwrap_or(Section::Commit);
        self.toggled.insert((sec, self.files[fi].display_path().to_string()), open);
    }

    fn rebuild(&mut self) {
        self.rows.clear();
        let cols = self.cols.max(10);
        // Visual rows a line takes (tabs count as 4 columns).
        let segs = |t: &str| wrap_ranges(t, cols).len();
        let open: Vec<bool> = (0..self.files.len()).map(|fi| self.is_open(fi)).collect();
        let mut last = None;
        for (fi, f) in self.files.iter().enumerate() {
            let sec = self.sections.get(fi).copied().unwrap_or(Section::Commit);
            if matches!(sec, Section::Unstaged | Section::Staged) && last != Some(sec) {
                self.rows.push(Row::Section(sec));
            }
            // Space only after an open file's code; collapsed files stack
            // tightly (a thin divider between them, drawn with the row).
            if last == Some(sec) && fi > 0 && open[fi - 1] {
                self.rows.push(Row::Gap);
            }
            last = Some(sec);
            self.rows.push(Row::File(fi));
            if !open[fi] {
                continue;
            }
            if f.binary || f.hunks.is_empty() {
                self.rows.push(Row::Note(fi));
            }
            for (hi, h) in f.hunks.iter().enumerate() {
                self.rows.push(Row::Hunk(fi, hi));
                if !self.split {
                    for (li, l) in h.lines.iter().enumerate() {
                        self.rows.extend((0..segs(&l.text)).map(|sg| Row::Line(fi, hi, li, sg)));
                    }
                    continue;
                }
                let pair = |rows: &mut Vec<Row>, old: Option<usize>, new: Option<usize>| {
                    let n = [old, new].iter().flatten().map(|&x| segs(&h.lines[x].text)).max().unwrap_or(1);
                    rows.extend((0..n).map(|sg| Row::Pair(fi, hi, old, new, sg)));
                };
                // Side by side: context on both sides; a run of removed lines
                // followed by added lines is paired up row by row.
                let lines = &h.lines;
                let mut i = 0;
                while i < lines.len() {
                    match lines[i].kind {
                        LineKind::Removed | LineKind::Added => {
                            let mut j = i;
                            while j < lines.len() && lines[j].kind == LineKind::Removed {
                                j += 1;
                            }
                            let mut k = j;
                            while k < lines.len() && lines[k].kind == LineKind::Added {
                                k += 1;
                            }
                            for n in 0..(j - i).max(k - j) {
                                let old = (i + n < j).then_some(i + n);
                                let new = (j + n < k).then_some(j + n);
                                pair(&mut self.rows, old, new);
                            }
                            i = k.max(i + 1);
                        }
                        LineKind::Context | LineKind::NoNewline => {
                            pair(&mut self.rows, Some(i), Some(i));
                            i += 1;
                        }
                    }
                }
            }
        }
        self.place_threads();
    }

    /// Insert each review thread's rows right after the (last wrapped row of
    /// the) line it's on.
    fn place_threads(&mut self) {
        self.thread_at.clear();
        if self.threads.is_empty() {
            return;
        }
        let rows = std::mem::take(&mut self.rows);
        let mut placed = vec![false; self.threads.len()];
        // (file, old line no, new line no) of the source line a row shows
        let line_of = |r: &Row| -> Option<(usize, Option<u32>, Option<u32>)> {
            let ln = |fi: usize, hi: usize, li: usize| &self.files[fi].hunks[hi].lines[li];
            match *r {
                Row::Line(fi, hi, li, _) => {
                    let l = ln(fi, hi, li);
                    Some((fi, l.old_no.filter(|_| l.kind != LineKind::Added), l.new_no.filter(|_| l.kind != LineKind::Removed)))
                }
                Row::Pair(fi, hi, o, n, _) => Some((fi, o.and_then(|o| ln(fi, hi, o).old_no), n.and_then(|n| ln(fi, hi, n).new_no))),
                _ => None,
            }
        };
        let same_line = |a: &Row, b: &Row| match (a, b) {
            (Row::Line(f, h, l, _), Row::Line(f2, h2, l2, _)) => (f, h, l) == (f2, h2, l2),
            (Row::Pair(f, h, o, n, _), Row::Pair(f2, h2, o2, n2, _)) => (f, h, o, n) == (f2, h2, o2, n2),
            _ => false,
        };
        let mut out = Vec::with_capacity(rows.len() + 16);
        for (i, r) in rows.iter().enumerate() {
            out.push(*r);
            if rows.get(i + 1).is_some_and(|n| same_line(r, n)) {
                continue; // not the last wrapped row of this line yet
            }
            let Some((fi, old, new)) = line_of(r) else { continue };
            let path = self.files[fi].display_path();
            for (ti, t) in self.threads.iter().enumerate() {
                if placed[ti] || t.path != path {
                    continue;
                }
                let at = if t.old_side { old } else { new };
                if at.map(u64::from) == Some(t.line) {
                    placed[ti] = true;
                    let n = self.thread_h.get(ti).copied().unwrap_or(1).max(1);
                    self.thread_at.push((ti, out.len(), n));
                    out.extend((0..n).map(|_| Row::Thread));
                }
            }
        }
        self.rows = out;
    }

    /// `prefs` are changed from the bar above the diff (layout, whitespace);
    /// the caller reloads the diff when `ignore_ws` changes.
    pub fn show(&mut self, ui: &mut Ui, mode: DiffMode, id: &str, prefs: &mut DiffPrefs, header: Option<Header<'_>>) -> Vec<DiffEvent> {
        let mut events = vec![];
        let mut header = header;
        // Nothing to scroll: header (if any), then the message.
        if self.files.is_empty() || self.error.is_some() {
            if let Some(h) = header.as_mut() {
                (h.ui)(ui);
            }
        }
        if self.loading && self.files.is_empty() {
            ui.horizontal(|ui| {
                ui.add(egui::Spinner::new().size(12.0));
                ui.weak(tr("Loading diff…"));
            });
            return events;
        }
        if let Some(e) = &self.error {
            ui.colored_label(theme::ERROR(), e);
            return events;
        }
        if self.files.is_empty() {
            ui.horizontal(|ui| {
                let none = if mode == DiffMode::Working { tr("No changes in the working directory.") } else { tr("No changes.") };
                ui.weak(if prefs.ignore_ws { tr("No changes (ignoring whitespace).") } else { none });
                if prefs.ignore_ws && ui.small_button(tr("Show whitespace changes")).clicked() {
                    prefs.ignore_ws = false;
                }
            });
            return events;
        }
        // ⌘F with the pointer over this diff: find in it (elsewhere ⌘F is the
        // commit search). The app asks through `FIND_REQUEST` (macOS menu).
        let over = ui.rect_contains_pointer(ui.max_rect());
        if over {
            ui.ctx().data_mut(|d| d.insert_temp(egui::Id::unique(DIFF_HOVERED), true));
            let asked = ui.input_mut(|i| i.consume_key(egui::Modifiers::COMMAND, egui::Key::F)) || ui.ctx().data_mut(|d| d.remove_temp::<bool>(egui::Id::unique(FIND_REQUEST))).unwrap_or(false);
            if asked {
                self.find.open = true;
                self.find.focus = true;
            }
        }
        if self.find.open {
            self.find_matches();
        }
        let defaults = (prefs.expand_commit, prefs.expand_staged, prefs.expand_unstaged);
        if defaults != self.defaults {
            self.defaults = defaults;
            self.rebuild();
        }
        if self.truncated {
            ui.colored_label(theme::ACCENT(), tr("Diff truncated (too large). Use the terminal for the full patch."));
        }

        let mut nav: i32 = std::mem::take(&mut self.pending_nav);
        let split = &mut prefs.split;
        // ⌥↓ / ⌥↑ when no text field has focus
        if ui.memory(|m| m.focused().is_none()) {
            ui.input_mut(|i| {
                if i.consume_key(egui::Modifiers::ALT, egui::Key::ArrowDown) {
                    nav = 1;
                }
                if i.consume_key(egui::Modifiers::ALT, egui::Key::ArrowUp) {
                    nav = -1;
                }
            });
        }
        if self.split != *split {
            self.split = *split;
            self.rebuild();
            self.sel = None;
        }

        let font = FontId::monospace(ui.style().text_styles[&egui::TextStyle::Monospace].size);
        let char_w = ui.fonts_mut(|f| f.glyph_width(&font, 'm'));
        // roomy lines (about 1.4× the text) so code reads easily at any size
        let row_h = (font.size * 1.4 + 2.0).round();
        // Page layout (content coordinates): header, toolbar slot, rows.
        let bar_h = ui.spacing().interact_size.y + 8.0;
        let head_h = if header.is_some() { self.header_h } else { 0.0 };
        let rows_y = head_h + bar_h;
        let gutter = char_w * 12.0 + 8.0;
        let mut toggle = None;

        // Wrap width in columns (minus room for the scrollbar); rows depend on it.
        let avail = ui.available_width() - 18.0;
        let text_w = if self.split { avail / 2.0 - (char_w * 6.0 + 8.0) } else { avail - gutter };
        // (one column spare: glyph widths aren't exactly `char_w` in every font)
        let cols = ((text_w / char_w).floor() as usize).saturating_sub(1).max(10);
        if cols != self.cols {
            self.cols = cols;
            self.rebuild();
            self.sel = None;
        }
        // Review thread cards: measure their height at this width (rows reserved under the line).
        let card_left = if self.split { 8.0 } else { gutter };
        let card_w = (avail - card_left - 6.0).max(220.0);
        if !self.threads.is_empty() && ((card_w - self.thread_w).abs() > 0.5 || self.thread_h.len() != self.threads.len()) {
            self.thread_w = card_w;
            self.thread_h = self
                .threads
                .iter()
                .enumerate()
                .map(|(i, t)| ((layout_thread(ui, t, card_w, self.thread_open[i], self.thread_state(t)).h + 6.0) / row_h).ceil() as usize)
                .collect();
            self.rebuild();
        }
        let mut thread_toggle: Option<usize> = None;
        let mut thread_act: Option<(usize, CardAct)> = None;
        let mut new_comment: Option<(String, u64, bool)> = None;
        let mut reply_text = std::mem::take(&mut self.reply_text);
        // rows the reply box needs now, and how much taller it came out than
        // computed (measured while drawing it)
        let mut reply_rows: Option<usize> = None;
        let mut reply_extra: Option<u16> = None;
        let reply_focus = std::mem::take(&mut self.reply_focus);

        // Row positions: file rows a bit taller (room around the name), the
        // rest at the code line height.
        let file_h = (row_h * file_row_scale()).round();
        self.row_top.clear();
        let mut y = 0.0;
        for r in &self.rows {
            self.row_top.push(y);
            y += if matches!(r, Row::File(_)) { file_h } else { row_h };
        }
        self.row_top.push(y);

        // A file chosen elsewhere (review mode's file list): glide to its header.
        if let Some(fi) = self.goto.take()
            && let Some(i) = self.rows.iter().position(|r| matches!(r, Row::File(f) if *f == fi))
        {
            self.glide_to = Some((rows_y + self.ry(i) - bar_h).max(0.0));
        }

        // The current match: into view, a third of the way down.
        if std::mem::take(&mut self.find_jump)
            && let Some(i) = self.find_row(self.find.cur)
        {
            self.row_top.clear();
            let mut y = 0.0;
            for r in &self.rows {
                self.row_top.push(y);
                y += if matches!(r, Row::File(_)) { file_h } else { row_h };
            }
            self.row_top.push(y);
            self.glide_to = Some((rows_y + self.ry(i) - bar_h - (self.view_h - bar_h) / 3.0).max(0.0));
            ui.ctx().request_repaint();
        }
        // Next / previous change = the next hunk header below / above the top of the view.
        // (a hunk lands just under the sticky toolbar)
        if nav != 0 {
            let ys = self.rows.iter().enumerate().filter(|(_, r)| matches!(r, Row::Hunk(..))).map(|(i, _)| (i, rows_y + self.ry(i) - bar_h));
            // The change we're on: the last one jumped to, while it's still in
            // view (the page may not scroll far enough to bring it to the top).
            let on = self.nav_row.filter(|&r| {
                let y = rows_y + self.ry(r);
                y >= self.offset - 1.0 && y <= self.offset + self.view_h
            });
            let target = match (nav > 0, on) {
                (true, Some(r)) => ys.clone().find(|&(i, _)| i > r),
                (false, Some(r)) => ys.filter(|&(i, _)| i < r).next_back(),
                (true, None) => ys.clone().find(|&(_, y)| y > self.offset + 1.0),
                (false, None) => ys.filter(|&(_, y)| y < self.offset - 1.0).next_back(),
            };
            if let Some((i, y)) = target {
                self.nav_row = Some(i);
                self.glide_to = Some(y.max(0.0));
                self.flash = Some((i, ui.input(|i| i.time)));
            }
        }
        // (mouse drags select text; egui only drag-scrolls on touch screens)
        let mut area = egui::ScrollArea::vertical().id_salt(id).auto_shrink([false, false]);
        if let Some(y) = self.jump.take() {
            area = area.vertical_scroll_offset(y);
        }
        let ws_on = prefs.ignore_ws && mode == DiffMode::Working;
        let open: Vec<bool> = (0..self.files.len()).map(|fi| self.is_open(fi)).collect();
        let counts = |s: Section| self.sections.iter().filter(|&&x| x == s).count();
        let (n_unstaged, n_staged) = (counts(Section::Unstaged), counts(Section::Staged));
        let words = &self.words;
        let syntax = &self.syntax;
        // find matches by line: (start, end, is the current one)
        let mut marks: HashMap<(usize, usize, usize), Vec<(usize, usize, bool)>> = HashMap::new();
        if self.find.open {
            for (k, &(fi, hi, li, s, e)) in self.find.hits.iter().enumerate() {
                marks.entry((fi, hi, li)).or_default().push((s, e, k == self.find.cur));
            }
        }
        let now = ui.input(|i| i.time);
        let flash = self.flash.filter(|&(_, t)| now - t < 0.8).map(|(r, t)| {
            ui.ctx().request_repaint();
            (r, 1.0 - ((now - t) / 0.8) as f32)
        });
        let mut first: Option<Geo> = None;
        let mut new_sel: Option<Option<TextSel>> = None;
        let mut drag_start = false;
        let mut new_line_drag: Option<(usize, usize)> = None;
        let mut auto_scroll = 0.0;
        let mut copy_now = false;
        let base_id = ui.scope_id().with(id).with("text");
        // toolbar inputs (filled in while drawing the sticky toolbar)
        let n_files = self.files.len();
        let (added, removed) = self.files.iter().fold((0, 0), |(a, r), f| (a + f.added, r + f.removed));
        let collapsed_all = (0..n_files).all(|fi| !open[fi]);
        let stuck_id = ui.scope_id().with(id).with("stuck");
        let mut bar_out = BarOut::default();
        let mut measured_head = None;
        let loading = self.loading;
        let n_rows = self.rows.len();
        let prefs_now = *prefs;
        let mut glide = self.glide_to.take();
        let mut sticky_jump: Option<f32> = None;
        // (the toolbar edits the query while the rows borrow the view)
        let mut find = std::mem::take(&mut self.find);
        let out = area.show_viewport(ui, |page, vp| {
                let top = page.max_rect().top();
                let x0 = page.max_rect().left();
                let page_w = page.available_width();
                page.set_min_height(rows_y + self.ry(n_rows) + 4.0);
                if let Some(y) = glide.take() {
                    page.scroll_with_delta_animation(vec2(0.0, vp.min.y - y), egui::style::ScrollAnimation::duration(0.18));
                }
                // ---- header (scrolls away with the page)
                if let Some(h) = header.as_mut() {
                    if vp.min.y < head_h + 1.0 || head_h == 0.0 {
                        let r = page.scope_builder(egui::UiBuilder::new().max_rect(Rect::from_min_size(pos2(x0, top), vec2(page_w, f32::INFINITY))), |ui| (h.ui)(ui)).response.rect;
                        measured_head = Some(r.height());
                    }
                }
                // ---- rows in view
                let first_row = if vp.min.y - rows_y <= 0.0 { 0 } else { self.row_at(vp.min.y - rows_y) }.min(n_rows);
                let last_row = (self.row_at((vp.max.y - rows_y).max(0.0)) + 2).min(n_rows);
                let range = first_row..last_row;
                let visible = range.clone();
                let rows_rect = Rect::from_min_size(pos2(x0, top + rows_y + self.ry(first_row)), vec2(page_w, self.ry(last_row) - self.ry(first_row) + 1.0));
                let mut rows_ui = page.new_child(egui::UiBuilder::new().max_rect(rows_rect).layout(egui::Layout::top_down(egui::Align::Min)));
                let ui = &mut rows_ui;
                ui.spacing_mut().item_spacing.y = 0.0;
                let width = ui.available_width();
                for i in range {
                    let row = self.rows[i];
                    let sense = if matches!(row, Row::File(_)) { Sense::click() } else { Sense::hover() };
                    let small = FontId::proportional(font.size - 1.0);
                    // A small button drawn at `x` in this row; returns (clicked, its width).
                    // `key` (English) names the button; it's shown translated
                    let button = |ui: &mut Ui, x: f32, rect: Rect, key: &str| {
                        let text = crate::i18n::tr_dyn(key);
                        let text = text.as_str();
                        let pad = ui.spacing().button_padding.x * 2.0 + ROW_BTN_PAD;
                        let bw = ui.fonts_mut(|f| f.layout_no_wrap(text.to_string(), small.clone(), Color32::WHITE).size().x) + pad;
                        let r = Rect::from_min_size(pos2(x, rect.center().y - (row_h - 4.0) / 2.0), vec2(bw, row_h - 4.0));
                        let clicked = row_button(ui, r, base_id.with(("row-btn", i, key)), text, &small, key.starts_with("Discard")).clicked();
                        (clicked, bw)
                    };
                    let (rect, resp) = ui.allocate_exact_size(vec2(width, self.rh(i)), sense);
                    if first.is_none() {
                        first = Some(Geo { x0: rect.left(), top0: rect.top() - self.ry(i), width: rect.width(), row_h, char_w, gutter });
                    }
                    let p = ui.painter_at(rect);
                    match row {
                        Row::Section(sec) => {
                            let (title, n) = if sec == Section::Staged { (tr("STAGED"), n_staged) } else { (tr("UNSTAGED"), n_unstaged) };
                            let g = p.layout_no_wrap(format!("{title} ({n})"), small.clone(), theme::TEXT_DIM());
                            let gw = g.size().x;
                            p.galley(pos2(rect.left() + 6.0, rect.center().y - g.size().y / 2.0), g, theme::TEXT_DIM());
                            let paths = |s: Section| -> Vec<String> {
                                self.files.iter().zip(&self.sections).filter(|(_, x)| **x == s).map(|(f, _)| f.display_path().to_string()).collect()
                            };
                            let mut x = rect.left() + 18.0 + gw;
                            if sec == Section::Unstaged {
                                let (c, w) = button(ui, x, rect, "Stage all");
                                if c {
                                    events.push(DiffEvent::Stage(paths(Section::Unstaged)));
                                }
                                x += w + 6.0;
                                if button(ui, x, rect, "Discard all").0 {
                                    events.push(DiffEvent::Discard(paths(Section::Unstaged)));
                                }
                            } else if button(ui, x, rect, "Unstage all").0 {
                                events.push(DiffEvent::Unstage(paths(Section::Staged)));
                            }
                        }
                        Row::File(fi) => {
                            let f = &self.files[fi];
                            let sec = self.sections.get(fi).copied().unwrap_or(Section::Commit);
                            // the header opens and closes the file: it lights up under
                            // the pointer like the branch and commit rows
                            let hot = resp.hovered();
                            p.rect_filled(rect, 0.0, if hot { theme::HOVER() } else { theme::BG_DARK() });
                            if hot {
                                ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
                            }
                            // thin divider from the file row above (collapsed files stack)
                            if matches!(self.rows.get(i.wrapping_sub(1)), Some(Row::File(_))) {
                                p.line_segment([rect.left_top(), rect.right_top()], Stroke::new(1.0, ui.visuals().panel_fill));
                            }
                            let open = open[fi];
                            // open: ▾ in the text colour; closed: ▸ dimmed
                            tri(&p, pos2(rect.left() + 10.0, rect.center().y), open, if open || hot { theme::TEXT() } else { theme::TEXT_DIM() });
                            // An icon for what happened to the file (named on hover),
                            // except the usual case, modified, which needs none.
                            use crate::icons::Icon;
                            let status = match (&f.old_path, &f.new_path) {
                                _ if sec == Section::Conflicted => Some((Icon::Alert, tr("Conflict"), theme::ERROR())),
                                (None, Some(_)) => Some((Icon::DiffAdded, tr("Added"), theme::ADDED())),
                                (Some(_), None) => Some((Icon::DiffRemoved, tr("Deleted"), theme::REMOVED())),
                                (Some(o), Some(n)) if o != n => Some((Icon::DiffRenamed, tr("Renamed"), theme::lane(0))),
                                _ => None,
                            };
                            let mut x = rect.left() + 22.0;
                            if let Some((icon, word, color)) = status {
                                let sz = (row_h - 6.0).clamp(10.0, 16.0);
                                let ir = Rect::from_min_size(pos2(x, rect.center().y - sz / 2.0), vec2(sz, sz));
                                crate::icons::paint(&p, icon, ir, color);
                                ui.interact(ir.expand(2.0), base_id.with(("file-status", i)), Sense::hover()).on_hover_text(word);
                                x = ir.right() + 8.0;
                            }
                            // Room for the path: up to the line counts and the buttons
                            // on the right; longer paths are shortened in the middle
                            // (`src/…/login.rs`, `too…long.png`), full on hover.
                            let row_buttons: &[&str] = match sec {
                                Section::Staged => &["Unstage"],
                                Section::Conflicted => &["Resolve…"],
                                Section::Unstaged => &["Discard", "Stage"],
                                _ => &[],
                            };
                            let btn_pad = ui.spacing().button_padding.x * 2.0 + ROW_BTN_PAD;
                            let buttons_w: f32 = row_buttons.iter().map(|l| ui.fonts_mut(|f| f.layout_no_wrap(crate::i18n::tr_dyn(l), small.clone(), Color32::WHITE).size().x) + btn_pad + 6.0).sum();
                            let count_cells: usize = [(f.added, 1), (f.removed, 1)].iter().filter(|(n, _)| *n > 0).map(|(n, _)| n.to_string().len() + 2).sum();
                            let avail = rect.right() - 6.0 - buttons_w - count_cells as f32 * char_w - 18.0 - x;
                            let max_cells = (avail / char_w).floor().max(6.0) as usize;
                            let full = match (&f.old_path, &f.new_path) {
                                (Some(o), Some(n)) if o != n => format!("{o} → {n}"),
                                _ => f.display_path().to_string(),
                            };
                            let elided = crate::path_elide::width(&full) + 2 > max_cells;
                            let fit = |p: &str, m: usize| crate::path_elide::elide_path(p, m);
                            // path: the folder dim, the file name bright (renames: old → new)
                            let mut job = egui::text::LayoutJob::default();
                            let path_part = |job: &mut egui::text::LayoutJob, path: &str, strike: bool| {
                                let (dir, name) = path.rsplit_once('/').map_or(("", path), |(d, n)| (d, n));
                                let fmt = |c: Color32| egui::TextFormat {
                                    font_id: font.clone(),
                                    color: c,
                                    strikethrough: if strike { Stroke::new(1.0, c) } else { Stroke::NONE },
                                    ..Default::default()
                                };
                                if !dir.is_empty() {
                                    job.append(&format!("{dir}/"), 0.0, fmt(theme::TEXT_DIM()));
                                }
                                job.append(name, 0.0, fmt(if strike { theme::TEXT_DIM() } else { theme::TEXT() }));
                            };
                            match (&f.old_path, &f.new_path) {
                                (Some(o), Some(n)) if o != n => {
                                    let half = max_cells.saturating_sub(5) / 2;
                                    path_part(&mut job, &fit(o, half), false);
                                    job.append("  →  ", 0.0, egui::TextFormat { font_id: font.clone(), color: theme::TEXT_DIM(), ..Default::default() });
                                    path_part(&mut job, &fit(n, half), false);
                                }
                                (Some(o), None) => path_part(&mut job, &fit(o, max_cells), true),
                                _ => path_part(&mut job, &fit(f.display_path(), max_cells), false),
                            }
                            let g = p.layout_job(job);
                            let w = g.size().x;
                            p.galley(pos2(x, rect.center().y - g.size().y / 2.0), g, theme::TEXT());
                            // line counts, only the sides that changed
                            let mut x = x + w + 14.0;
                            for (n, sign, color) in [(f.added, "+", theme::ADDED()), (f.removed, "−", theme::REMOVED())] {
                                if n > 0 {
                                    let g = p.layout_no_wrap(format!("{sign}{n}"), font.clone(), color);
                                    let gw = g.size().x;
                                    p.galley(pos2(x, rect.center().y - g.size().y / 2.0), g, color);
                                    x += gw + char_w;
                                }
                            }
                            // Working directory: per-file buttons on the right, and a menu.
                            let path = f.display_path().to_string();
                            if matches!(sec, Section::Unstaged | Section::Staged | Section::Conflicted) {
                                let labels = row_buttons;
                                let mut bx = rect.right() - 6.0;
                                for &l in labels.iter().rev() {
                                    let pad = ui.spacing().button_padding.x * 2.0 + ROW_BTN_PAD;
                                    let bw = ui.fonts_mut(|f| f.layout_no_wrap(crate::i18n::tr_dyn(l), small.clone(), Color32::WHITE).size().x) + pad;
                                    bx -= bw;
                                    if button(ui, bx, rect, l).0 {
                                        events.push(match l {
                                            "Unstage" => DiffEvent::Unstage(vec![path.clone()]),
                                            "Discard" => DiffEvent::Discard(vec![path.clone()]),
                                            "Resolve…" => DiffEvent::Resolve(path.clone()),
                                            _ => DiffEvent::Stage(vec![path.clone()]),
                                        });
                                    }
                                    bx -= 6.0;
                                }
                            }
                            let resp = if elided { resp.on_hover_text(&full) } else { resp };
                            if resp.double_clicked() && matches!(sec, Section::Unstaged | Section::Staged) {
                                events.push(if sec == Section::Staged { DiffEvent::Unstage(vec![path.clone()]) } else { DiffEvent::Stage(vec![path.clone()]) });
                            } else if resp.clicked() && sec == Section::Conflicted {
                                events.push(DiffEvent::Resolve(path.clone()));
                            } else if resp.clicked() {
                                toggle = Some(fi);
                            }
                            resp.context_menu(|ui| {
                                match sec {
                                    Section::Conflicted => {
                                        if ui.button(tr("Resolve…")).clicked() {
                                            events.push(DiffEvent::Resolve(path.clone()));
                                            ui.close();
                                        }
                                        if ui.button(tr("Mark resolved as it is")).clicked() {
                                            events.push(DiffEvent::Stage(vec![path.clone()]));
                                            ui.close();
                                        }
                                    }
                                    Section::Unstaged => {
                                        if ui.button(tr("Stage")).clicked() {
                                            events.push(DiffEvent::Stage(vec![path.clone()]));
                                            ui.close();
                                        }
                                        if ui.button(tr("Stash this file…")).clicked() {
                                            events.push(DiffEvent::Stash(vec![path.clone()]));
                                            ui.close();
                                        }
                                        if sec == Section::Unstaged && ui.button(tr("Discard changes…")).clicked() {
                                            events.push(DiffEvent::Discard(vec![path.clone()]));
                                            ui.close();
                                        }
                                    }
                                    Section::Staged => {
                                        if ui.button(tr("Unstage")).clicked() {
                                            events.push(DiffEvent::Unstage(vec![path.clone()]));
                                            ui.close();
                                        }
                                        if ui.button(tr("Stash this file…")).clicked() {
                                            events.push(DiffEvent::Stash(vec![path.clone()]));
                                            ui.close();
                                        }
                                    }
                                    Section::Commit => {}
                                }
                                if ui.button(tr("Copy path")).clicked() {
                                    events.push(DiffEvent::CopyPath(path.clone()));
                                    ui.close();
                                }
                                ui.separator();
                                if ui.button(tr("File history")).on_hover_text(tr("Every commit that changed this file")).clicked() {
                                    events.push(DiffEvent::FileHistory { path: path.clone(), blame: false });
                                    ui.close();
                                }
                                if ui.button(tr("Blame")).on_hover_text(tr("Who last changed each line")).clicked() {
                                    events.push(DiffEvent::FileHistory { path: path.clone(), blame: true });
                                    ui.close();
                                }
                            });
                        }
                        Row::Thread => {} // the card is painted over these rows below
                        Row::Gap => {}
                        Row::Note(fi) => {
                            let f = &self.files[fi];
                            let msg = if self.sections.get(fi) == Some(&Section::Conflicted) {
                                tr("Merge conflict: click to resolve it")
                            } else if f.binary {
                                tr("Binary file")
                            } else {
                                tr("No content changes (mode / rename only)")
                            };
                            p.text(pos2(rect.left() + gutter, rect.center().y), Align2::LEFT_CENTER, msg, font.clone(), theme::TEXT_DIM());
                        }
                        Row::Hunk(fi, hi) => {
                            p.rect_filled(rect, 0.0, theme::HUNK_BG());
                            if let Some((_, a)) = flash.filter(|&(r, _)| r == i) {
                                p.rect_filled(rect, 0.0, theme::ACCENT().gamma_multiply(0.35 * a));
                            }
                            let h = &self.files[fi].hunks[hi];
                            let mut x = rect.left() + 6.0;
                            // With changed lines of this hunk selected, the buttons
                            // take just those ("Stage 2 lines"), as in Sublime Merge.
                            let picked = self.selected_lines(fi, hi);
                            let n = picked.len();
                            // Hunks of a `-w` diff don't match the file: no staging from them.
                            let ops: Vec<(HunkOp, String, &str)> = match self.sections.get(fi) {
                                _ if ws_on => vec![],
                                Some(Section::Unstaged) if n > 0 => vec![
                                    (HunkOp::Stage, tfn!(n, "Stage {n} selected line", "Stage {n} selected lines"), tr("Stage the selected changed lines only")),
                                    (HunkOp::Discard, tfn!(n, "Discard {n} selected line", "Discard {n} selected lines"), tr("Undo the selected changed lines in the file")),
                                ],
                                Some(Section::Staged) if n > 0 => vec![(HunkOp::Unstage, tfn!(n, "Unstage {n} selected line", "Unstage {n} selected lines"), tr("Unstage the selected changed lines only"))],
                                Some(Section::Unstaged) => vec![
                                    (HunkOp::Stage, tr("Stage hunk").into(), tr("Stage this hunk (select lines to stage just those)")),
                                    (HunkOp::Discard, tr("Discard").into(), tr("Undo this hunk in the file (select lines to discard just those)")),
                                ],
                                Some(Section::Staged) => vec![(HunkOp::Unstage, tr("Unstage hunk").into(), tr("Unstage this hunk (select lines to unstage just those)"))],
                                _ => vec![],
                            };
                            for (op, text, tip) in &ops {
                                let pad = ui.spacing().button_padding.x * 2.0 + ROW_BTN_PAD;
                                let bw = ui.fonts_mut(|f| f.layout_no_wrap(text.to_string(), small.clone(), Color32::WHITE).size().x) + pad;
                                let r = Rect::from_min_size(pos2(x, rect.top() + 2.0), vec2(bw, row_h - 4.0));
                                let btn = row_button(ui, r, base_id.with(("hunk-btn", i, *op as u8)), text, &small, *op == HunkOp::Discard).on_hover_text(*tip);
                                if btn.clicked() {
                                    events.push(DiffEvent::Hunk(DiffAction { file: fi, hunk: hi, op: *op, lines: picked.clone() }));
                                }
                                x += bw + 6.0;
                            }
                            // "Lines 78–81  fn login()" instead of "@@ -78,3 +78,4 @@ fn login()"
                            let (range, ctx) = hunk_label(&h.header);
                            let g = p.layout_no_wrap(range, small.clone(), theme::TEXT_DIM());
                            let gw = g.size().x;
                            p.galley(pos2(x + 4.0, rect.center().y - g.size().y / 2.0), g, theme::TEXT_DIM());
                            if !ctx.is_empty() {
                                p.text(pos2(x + 4.0 + gw + 12.0, rect.center().y), Align2::LEFT_CENTER, ctx, font.clone(), theme::TEXT_DIM().gamma_multiply(0.8));
                            }
                        }
                        Row::Line(fi, hi, li, seg) => {
                            let l = &self.files[fi].hunks[hi].lines[li];
                            let (bg, fg) = match l.kind {
                                LineKind::Added => (Some(theme::ADDED_BG()), theme::TEXT()),
                                LineKind::Removed => (Some(theme::REMOVED_BG()), theme::TEXT()),
                                LineKind::Context => (None, theme::TEXT()),
                                LineKind::NoNewline => (None, theme::TEXT_DIM()),
                            };
                            // colour only the code, not the line numbers
                            if let Some(bg) = bg {
                                p.rect_filled(Rect::from_min_max(pos2(rect.left() + gutter - 4.0, rect.top()), rect.max), 0.0, bg);
                            }
                            if seg == 0 {
                                let num = |n: Option<u32>| n.map(|n| format!("{n:>5}")).unwrap_or_else(|| "     ".into());
                                p.text(
                                    pos2(rect.left() + 4.0, rect.center().y),
                                    Align2::LEFT_CENTER,
                                    format!("{} {}", num(l.old_no), num(l.new_no)),
                                    font.clone(),
                                    theme::TEXT_DIM(),
                                );
                            }
                            let seg_text = Seg { text: &l.text, seg, cols: self.cols };
                            if let Some(m) = marks.get(&(fi, hi, li)) {
                                seg_text.mark(&p, rect, rect.left() + gutter, m, char_w);
                            }
                            seg_text.paint(&p, rect, rect.left() + gutter, words.get(&(fi, hi, li)), syntax.get(&(fi, hi, li)), l.kind, &font, fg, char_w);
                        }
                        Row::Pair(fi, hi, old, new, seg) => {
                            let lines = &self.files[fi].hunks[hi].lines;
                            let half = rect.width() / 2.0;
                            let sides = [
                                (Rect::from_min_size(rect.min, vec2(half, row_h)), old, true),
                                (Rect::from_min_size(rect.min + vec2(half, 0.0), vec2(half, row_h)), new, false),
                            ];
                            for (r, li, is_old) in sides {
                                let sp = ui.painter_at(r);
                                let Some(li) = li else {
                                    // nothing on this side: dim filler
                                    sp.rect_filled(r, 0.0, theme::BG_DARK());
                                    continue;
                                };
                                let l = &lines[li];
                                let st = Seg { text: &l.text, seg, cols: self.cols };
                                if seg >= st.count() {
                                    // the other side wrapped further: keep the line's background
                                    if let Some(bg) = match l.kind { LineKind::Added => Some(theme::ADDED_BG()), LineKind::Removed => Some(theme::REMOVED_BG()), _ => None } {
                                        sp.rect_filled(Rect::from_min_max(pos2(r.left() + char_w * 6.0 + 4.0, r.top()), r.max), 0.0, bg);
                                    }
                                    continue;
                                }
                                let (bg, fg) = match l.kind {
                                    LineKind::Added => (Some(theme::ADDED_BG()), theme::TEXT()),
                                    LineKind::Removed => (Some(theme::REMOVED_BG()), theme::TEXT()),
                                    LineKind::Context => (None, theme::TEXT()),
                                    LineKind::NoNewline => (None, theme::TEXT_DIM()),
                                };
                                if let Some(bg) = bg {
                                    sp.rect_filled(Rect::from_min_max(pos2(r.left() + char_w * 6.0 + 4.0, r.top()), r.max), 0.0, bg);
                                }
                                if seg == 0 {
                                    let n = if is_old { l.old_no } else { l.new_no };
                                    let num = n.map(|n| format!("{n:>5}")).unwrap_or_else(|| "     ".into());
                                    sp.text(pos2(r.left() + 4.0, r.center().y), Align2::LEFT_CENTER, num, font.clone(), theme::TEXT_DIM());
                                }
                                if let Some(m) = marks.get(&(fi, hi, li)) {
                                    st.mark(&sp, r, r.left() + char_w * 6.0 + 8.0, m, char_w);
                                }
                                st.paint(&sp, r, r.left() + char_w * 6.0 + 8.0, words.get(&(fi, hi, li)), syntax.get(&(fi, hi, li)), l.kind, &font, fg, char_w);
                            }
                            p.line_segment([pos2(rect.left() + half, rect.top()), pos2(rect.left() + half, rect.bottom())], Stroke::new(1.0, theme::BG_DARK()));
                        }
                    }
                }

                // ---- text selection: drag over code text (not numbers / signs / headers)
                if let Some(geo) = first {
                let sides: &[Side] = if self.split { &[Side::Old, Side::New] } else { &[Side::Inline] };
                let pointer = ui.input(|i| i.pointer.interact_pos());
                let pos_of = |p: egui::Pos2, side: Side| -> (usize, usize) {
                    let row = self.row_at(p.y - geo.top0);
                    let col = self.row_text(row, side, &geo).map_or(0, |t| (((p.x - t.text_x) / geo.char_w).round().max(0.0) as usize).min(t.to - t.from));
                    (row, col)
                };
                for i in visible.clone() {
                    for &side in sides {
                        let Some(t) = self.row_text(i, side, &geo) else { continue };
                        let resp = ui.interact(t.rect, base_id.with((i, side as u8)), Sense::click_and_drag());
                        if resp.hovered() {
                            ui.ctx().set_cursor_icon(egui::CursorIcon::Text);
                        }
                        if resp.drag_started() {
                            // start where the button went down, not where the drag was recognised
                            if let Some(p) = ui.input(|i| i.pointer.press_origin()).or(resp.interact_pointer_pos()) {
                                let at = pos_of(p, side);
                                new_sel = Some(Some(TextSel { side, a: at, b: at }));
                                drag_start = true;
                            }
                        } else if resp.double_clicked() {
                            // the whole source line (all its wrapped rows)
                            let rows: Vec<usize> = (0..self.rows.len()).filter(|&r| self.row_text(r, side, &geo).is_some_and(|x| x.line == t.line)).collect();
                            if let (Some(&f), Some(&l)) = (rows.first(), rows.last()) {
                                let end = self.row_text(l, side, &geo).map_or(0, |x| x.to - x.from);
                                new_sel = Some(Some(TextSel { side, a: (f, 0), b: (l, end) }));
                            }
                        } else if resp.clicked() {
                            new_sel = Some(None);
                        }
                        let has_sel = self.sel.is_some_and(|s| s.side == side && s.a != s.b);
                        resp.context_menu(|ui| {
                            if ui.add_enabled(has_sel, egui::Button::new(tr("Copy"))).clicked() {
                                copy_now = true;
                                ui.close();
                            }
                            if ui.button(tr("Copy line")).clicked() {
                                let line = &self.files[t.line.0].hunks[t.line.1].lines[t.line.2].text;
                                ui.ctx().copy_text(line.clone());
                                ui.close();
                            }
                        });
                    }
                }
                // line numbers: a click selects the whole line (shift-click
                // extends the selection to it), a drag selects whole lines;
                // with changed lines selected, a hunk's buttons take just those
                let line_rows = |i: usize, side: Side| -> (usize, usize, usize) {
                    let line = self.row_text(i, side, &geo).map(|t| t.line);
                    let same = |r: usize| line.is_some() && self.row_text(r, side, &geo).map(|t| t.line) == line;
                    let (mut f, mut l) = (i, i);
                    while f > 0 && same(f - 1) {
                        f -= 1;
                    }
                    while same(l + 1) {
                        l += 1;
                    }
                    (f, l, self.row_text(l, side, &geo).map_or(0, |t| t.to - t.from))
                };
                for i in visible.clone() {
                    for &side in sides {
                        let Some(t) = self.row_text(i, side, &geo) else { continue };
                        let left = if side == Side::New { geo.x0 + geo.width / 2.0 } else { geo.x0 };
                        let r = Rect::from_min_max(pos2(left, t.rect.top()), pos2(t.rect.left(), t.rect.bottom()));
                        if r.width() < 4.0 {
                            continue;
                        }
                        let resp = ui.interact(r, base_id.with(("line-no", i, side as u8)), Sense::click_and_drag());
                        if resp.hovered() {
                            ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
                        }
                        if resp.clicked() || resp.drag_started() {
                            let (f, l, end) = line_rows(i, side);
                            let shift = ui.input(|i| i.modifiers.shift);
                            let sel = match self.sel.filter(|s| shift && s.side == side) {
                                Some(s) => {
                                    let (a, b) = s.ordered();
                                    if f < a.0 { TextSel { side, a: b, b: (f, 0) } } else { TextSel { side, a, b: (l, end) } }
                                }
                                None => TextSel { side, a: (f, 0), b: (l, end) },
                            };
                            new_sel = Some(Some(sel));
                            if resp.drag_started() {
                                drag_start = true;
                                new_line_drag = Some((f, l));
                            }
                        }
                    }
                }
                // extend while the button is held (also above / below the view)
                if self.dragging && self.line_drag.is_some() {
                    if let (Some(p), Some(s), Some((f0, l0))) = (pointer, self.sel, self.line_drag) {
                        let (f, l, end) = line_rows(self.row_at(p.y - geo.top0), s.side);
                        let (_, _, a_end) = line_rows(l0, s.side);
                        new_sel = Some(Some(if f >= f0 { TextSel { side: s.side, a: (f0, 0), b: (l, end) } } else { TextSel { side: s.side, a: (l0, a_end), b: (f, 0) } }));
                        let clip = ui.clip_rect();
                        if p.y > clip.bottom() - 4.0 {
                            auto_scroll = row_h;
                        } else if p.y < clip.top() + 4.0 {
                            auto_scroll = -row_h;
                        }
                    }
                } else if self.dragging {
                    if let (Some(p), Some(s)) = (pointer, self.sel) {
                        new_sel = Some(Some(TextSel { b: pos_of(p, s.side), ..s }));
                        let clip = ui.clip_rect();
                        if p.y > clip.bottom() - 4.0 {
                            auto_scroll = row_h;
                        } else if p.y < clip.top() + 4.0 {
                            auto_scroll = -row_h;
                        }
                    }
                }
                // highlight
                if let Some(s) = new_sel.unwrap_or(self.sel) {
                    let (a, b) = s.ordered();
                    // changed lines a hunk button would take: an accent bar on
                    // their numbers and a tint across the row (both halves of a
                    // side-by-side row), so it's clear what "Stage 2 selected
                    // lines" means
                    let stageable = |fi: usize| !ws_on && matches!(self.sections.get(fi), Some(Section::Unstaged | Section::Staged));
                    let changed = |fi: usize, hi: usize, li: usize| matches!(self.files[fi].hunks[hi].lines[li].kind, LineKind::Added | LineKind::Removed);
                    for i in visible.clone().filter(|&i| s.a != s.b && i >= a.0 && i <= b.0) {
                        let (top, h) = (geo.top0 + self.ry(i), self.rh(i));
                        let mark = |x0: f32, code_x: f32, x1: f32| {
                            let p = ui.painter();
                            p.rect_filled(Rect::from_min_max(pos2(code_x, top), pos2(x1, top + h)), 0.0, theme::ACCENT().gamma_multiply(0.16));
                            p.rect_filled(Rect::from_min_size(pos2(x0, top), vec2(3.0, h)), 0.0, theme::ACCENT());
                        };
                        match self.rows[i] {
                            Row::Line(fi, hi, li, _) if stageable(fi) && changed(fi, hi, li) => mark(geo.x0, geo.x0 + geo.gutter - 4.0, geo.x0 + geo.width),
                            Row::Pair(fi, hi, o, n, _) if stageable(fi) => {
                                let half = geo.width / 2.0;
                                if o.is_some_and(|li| changed(fi, hi, li)) {
                                    mark(geo.x0, geo.x0 + geo.char_w * 6.0 + 4.0, geo.x0 + half);
                                }
                                if n.is_some_and(|li| changed(fi, hi, li)) {
                                    mark(geo.x0 + half, geo.x0 + half + geo.char_w * 6.0 + 4.0, geo.x0 + geo.width);
                                }
                            }
                            _ => {}
                        }
                    }
                    for i in visible.clone() {
                        if i < a.0 || i > b.0 {
                            continue;
                        }
                        let Some(t) = self.row_text(i, s.side, &geo) else { continue };
                        let c0 = if i == a.0 { a.1 } else { 0 };
                        let c1 = if i == b.0 { b.1 } else { t.to - t.from };
                        if c1 > c0 {
                            let r = Rect::from_min_max(pos2(t.text_x + c0 as f32 * char_w, t.rect.top()), pos2(t.text_x + c1 as f32 * char_w, t.rect.bottom()));
                            ui.painter().rect_filled(r, 0.0, theme::ACCENT().gamma_multiply(0.28));
                        }
                    }
                }
                }
                // ---- "+" on the hovered line's number: start a new review comment
                if let (Some(geo), true, Some(hp)) = (first.as_ref(), self.comment_target.is_some() && !self.dragging, page.input(|i| i.pointer.hover_pos())) {
                    let rel = hp.y - geo.top0;
                    let inside = rel >= 0.0 && rel < self.ry(self.rows.len()) && hp.x >= geo.x0 && hp.x <= geo.x0 + geo.width && page.clip_rect().contains(hp);
                    let ri = self.row_at(rel.max(0.0));
                    let ln = |fi: usize, hi: usize, li: usize| &self.files[fi].hunks[hi].lines[li];
                    // (file, line number, old side, x where the code starts)
                    let target = if !inside {
                        None
                    } else {
                        match self.rows[ri] {
                            Row::Line(fi, hi, li, _) => {
                                let l = ln(fi, hi, li);
                                let old = l.kind == LineKind::Removed;
                                let n = if old { l.old_no } else { l.new_no };
                                n.filter(|_| l.kind != LineKind::NoNewline).map(|n| (fi, n, old, geo.x0 + geo.gutter - 4.0))
                            }
                            Row::Pair(fi, hi, o, nw, _) => {
                                let right = hp.x > geo.x0 + geo.width / 2.0;
                                let side_x = if right { geo.x0 + geo.width / 2.0 } else { geo.x0 };
                                (if right { nw } else { o }).and_then(|li| {
                                    let l = ln(fi, hi, li);
                                    let n = if right { l.new_no } else { l.old_no };
                                    n.filter(|_| l.kind != LineKind::NoNewline).map(|n| (fi, n, !right, side_x + geo.char_w * 6.0 + 4.0))
                                })
                            }
                            _ => None,
                        }
                    };
                    if let Some((fi, n, old, code_x)) = target {
                        let sz = (geo.row_h - 2.0).min(18.0);
                        let y = geo.top0 + self.ry(ri) + (self.rh(ri) - sz) / 2.0;
                        let r = Rect::from_min_size(pos2(code_x - sz - 3.0, y), vec2(sz, sz));
                        let resp = page.interact(r, base_id.with("new-comment"), Sense::click());
                        let fill = if resp.hovered() { theme::ACCENT() } else { theme::ACCENT().gamma_multiply(0.85) };
                        page.painter().rect_filled(r, 4.0, fill);
                        let fg = if theme::cur().dark { theme::BG_DARK() } else { Color32::WHITE };
                        let (c, k) = (r.center(), sz * 0.28);
                        page.painter().line_segment([pos2(c.x - k, c.y), pos2(c.x + k, c.y)], Stroke::new(1.6, fg));
                        page.painter().line_segment([pos2(c.x, c.y - k), pos2(c.x, c.y + k)], Stroke::new(1.6, fg));
                        if resp.hovered() {
                            page.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
                        }
                        if resp.on_hover_text(tr("Comment on this line")).clicked() {
                            new_comment = Some((self.files[fi].display_path().to_string(), u64::from(n), old));
                        }
                    }
                }
                // ---- review thread cards, over the rows reserved for them
                for &(ti, first_r, n) in &self.thread_at {
                    if first_r + n < first_row || first_r > last_row {
                        continue;
                    }
                    let t = &self.threads[ti];
                    let open_t = self.thread_open[ti];
                    let state = self.thread_state(t);
                    let card = layout_thread(page, t, card_w, open_t, state);
                    let y0 = top + rows_y + self.ry(first_r) + 3.0;
                    let rect = Rect::from_min_size(pos2(x0 + card_left, y0), vec2(card_w, n as f32 * row_h - 6.0));
                    let p = page.painter();
                    let muted = t.resolved || t.outdated;
                    p.rect_filled(rect, 6.0, theme::BG_DARK());
                    p.rect_stroke(rect, 6.0, Stroke::new(1.0, theme::HOVER()), egui::StrokeKind::Inside);
                    let bar = Rect::from_min_size(rect.min, vec2(3.0, rect.height()));
                    p.rect_filled(bar, egui::CornerRadius { nw: 6, sw: 6, ne: 0, se: 0 }, if muted { theme::TEXT_DIM() } else { theme::ACCENT() });
                    // GitHub mark + PR number, top right
                    let isz = 14.0;
                    let pr_g = p.layout_no_wrap(format!("#{}", t.pr), egui::TextStyle::Small.resolve(page.style()), theme::TEXT_DIM());
                    let pr_x = rect.right() - 10.0 - pr_g.size().x;
                    crate::icons::paint(p, crate::icons::Icon::Github, Rect::from_min_size(pos2(pr_x - isz - 4.0, rect.top() + 9.0), vec2(isz, isz)), theme::TEXT_DIM());
                    p.galley(pos2(pr_x, rect.top() + 9.0), pr_g, theme::TEXT_DIM());
                    let clip = p.with_clip_rect(rect.shrink2(vec2(0.0, 1.0)).intersect(page.clip_rect()));
                    for (x, y, g, color) in &card.items {
                        clip.galley(pos2(rect.left() + x, rect.top() + y), g.clone(), *color);
                    }
                    // click the header line to fold / unfold
                    let head = Rect::from_min_size(rect.min, vec2(rect.width() - 80.0, card.header_h));
                    let hr = page.interact(head, base_id.with(("thread-head", ti)), Sense::click());
                    if t.id == DRAFT {
                        // (a new comment has no thread to fold yet)
                    } else if hr.hovered() {
                        page.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
                    }
                    if t.id != DRAFT && hr.on_hover_text(if open_t { tr("Fold this thread") } else { tr("Show this thread") }).clicked() {
                        thread_toggle = Some(ti);
                    }
                    // footer links: Reply · Resolve · Open on GitHub
                    for (k, (lx, ly, lw, lh)) in &card.acts {
                        let lr = Rect::from_min_size(pos2(rect.left() + lx, rect.top() + ly), vec2(*lw, *lh)).expand2(vec2(3.0, 2.0));
                        let resp = page.interact(lr, base_id.with(("thread-act", ti, *k as u8)), Sense::click());
                        if resp.hovered() {
                            page.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
                            page.painter().rect_filled(lr, 3.0, theme::HOVER().gamma_multiply(0.6));
                            // (repaint the label over the hover fill)
                            if let Some((_, _, g, c)) = card.items.iter().find(|(x, y, ..)| x == lx && y == ly) {
                                page.painter().galley(pos2(rect.left() + lx, rect.top() + ly), g.clone(), *c);
                            }
                        }
                        let tip = match k {
                            CardAct::Link => t.comments.first().map_or(String::new(), |c| c.3.clone()),
                            CardAct::Reply => tr("Reply to this thread").into(),
                            CardAct::Resolve if t.resolved => tr("Reopen this conversation").into(),
                            CardAct::Resolve => tr("Mark this conversation as resolved").into(),
                            CardAct::Remove => tr("Take this comment out of your review").into(),
                            _ => String::new(),
                        };
                        if resp.on_hover_text(tip).clicked() {
                            thread_act = Some((ti, *k));
                        }
                    }
                    // reply box: a text field and Comment / Cancel
                    if let Some((ex, ey, ew, eh)) = card.editor {
                        let er = Rect::from_min_size(pos2(rect.left() + ex, rect.top() + ey), vec2(ew, eh));
                        let busy = state.busy;
                        let te_id = base_id.with(("thread-reply", ti));
                        // ":ta…" → emoji dropdown (takes ↑↓ ↵ Esc while open)
                        let emoji_open = crate::emoji::keys(page, te_id, &reply_text);
                        let te = egui::TextEdit::multiline(&mut reply_text)
                            .id(te_id)
                            .hint_text(if t.id == DRAFT { tr("Leave a comment…  (⌘↩ sends, @ to mention, : for emoji)") } else { tr("Reply…  (⌘↩ sends, @ to mention, : for emoji)") })
                            .font(egui::TextStyle::Body)
                            .desired_width(ew)
                            // the height the card made room for (it grows with the text)
                            .desired_rows(self.reply_rows.clamp(3, MAX_REPLY_ROWS))
                            .margin(vec2(8.0, 6.0))
                            .background_color(page.visuals().panel_fill)
                            .interactive(!busy);
                        // (@mentions: a completion popup over the box)
                        let mut te_ui = page.new_child(egui::UiBuilder::new().max_rect(er));
                        let (out, lookup) = crate::mention::show(&mut te_ui, te_id, te);
                        if let Some(q) = lookup {
                            events.push(DiffEvent::Mention(q));
                        }
                        let r = out.response.response;
                        let need = page.fonts_mut(|f| f.layout(reply_text.clone(), egui::TextStyle::Body.resolve(page.style()), Color32::WHITE, ew - 16.0)).rows.len().clamp(3, MAX_REPLY_ROWS);
                        if need != self.reply_rows {
                            reply_rows = Some(need);
                            reply_extra = Some(0);
                        }
                        crate::emoji::dropdown(page, te_id, er, &mut reply_text, emoji_open);
                        if reply_focus {
                            r.request_focus();
                        }
                        let send = r.has_focus() && page.input(|i| i.key_pressed(egui::Key::Enter) && i.modifiers.command);
                        // (Esc takes the focus away before we look, so check both)
                        let cancel = (r.has_focus() || r.lost_focus()) && page.input(|i| i.key_pressed(egui::Key::Escape));
                        // buttons under the box (where it really ends), on the right like GitHub's:
                        // Cancel, then Comment at the edge
                        let below = er.bottom().max(r.rect.bottom()) + 8.0;
                        let br = Rect::from_min_size(pos2(er.left(), below), vec2(ew, reply_buttons_h(page)));
                        // came out taller than the card made room for (a font, a theme):
                        // make the card that much taller, so the buttons stay inside it
                        let over = (r.rect.height() - er.height()).ceil();
                        if over > 0.5 {
                            reply_extra = Some(self.reply_extra.saturating_add(over as u16));
                        }
                        let mut bui = page.new_child(egui::UiBuilder::new().max_rect(br).layout(egui::Layout::right_to_left(egui::Align::Center)));
                        let can = !busy && !reply_text.trim().is_empty();
                        let comment = bui.add_enabled_ui(can, |ui| crate::widgets::primary_button(ui, if busy { tr("Sending…") } else { tr("Comment") })).inner.clicked();
                        bui.add_space(4.0);
                        let cancel_b = bui.add_enabled(!busy, egui::Button::new(tr("Cancel"))).clicked();
                        if (comment || send) && can {
                            thread_act = Some((ti, CardAct::Send));
                        } else if cancel || cancel_b {
                            thread_act = Some((ti, CardAct::Cancel));
                        }
                    }
                }
                // ---- sticky file header: the file the top of the view is in,
                // pinned under the toolbar once its own header has scrolled away
                {
                    let under_bar = head_h.max(vp.min.y) + bar_h;
                    if under_bar >= rows_y && !self.rows.is_empty() && under_bar - rows_y < self.ry(self.rows.len()) {
                        let r = self.row_at(under_bar - rows_y);
                        if let Some((fi, hr)) = self.file_at(r).and_then(|fi| self.rows.iter().position(|x| matches!(x, Row::File(f) if *f == fi)).map(|hr| (fi, hr)))
                            && hr < r
                            && open[fi]
                        {
                            let f = &self.files[fi];
                            let rect = Rect::from_min_size(pos2(x0, top + under_bar), vec2(page_w, file_h));
                            let p = page.painter();
                            p.rect_filled(rect, 0.0, theme::BG_DARK());
                            p.line_segment([rect.left_bottom(), rect.right_bottom()], Stroke::new(1.0, theme::HOVER()));
                            tri(p, pos2(rect.left() + 10.0, rect.center().y), true, theme::TEXT_DIM());
                            let path = match (&f.old_path, &f.new_path) {
                                (Some(o), Some(n)) if o != n => format!("{o} → {n}"),
                                _ => f.display_path().to_string(),
                            };
                            let max_cells = ((page_w - 120.0) / char_w).max(8.0) as usize;
                            let g = p.layout_no_wrap(crate::path_elide::elide_path(&path, max_cells), font.clone(), theme::TEXT());
                            let gw = g.size().x;
                            p.galley(pos2(rect.left() + 22.0, rect.center().y - g.size().y / 2.0), g, theme::TEXT());
                            let mut cx = rect.left() + 22.0 + gw + 14.0;
                            for (n, sign, color) in [(f.added, "+", theme::ADDED()), (f.removed, "−", theme::REMOVED())] {
                                if n > 0 {
                                    let g = p.layout_no_wrap(format!("{sign}{n}"), font.clone(), color);
                                    let w = g.size().x;
                                    p.galley(pos2(cx, rect.center().y - g.size().y / 2.0), g, color);
                                    cx += w + char_w;
                                }
                            }
                            let resp = page.interact(rect, base_id.with("sticky-file"), Sense::click());
                            if resp.hovered() {
                                page.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
                            }
                            if resp.on_hover_text(tf!("{path}\nClick to go to the top of this file", path = path)).clicked() {
                                sticky_jump = Some(rows_y + self.ry(hr) - bar_h);
                            }
                        }
                    }
                }
                // ---- toolbar: in its slot under the header, then stuck to the top
                let stuck = header.is_some() && vp.min.y > head_h + 0.5;
                let title_a = page.ctx().animate_bool_with_time(stuck_id, stuck, 0.15);
                let bar_y = head_h.max(vp.min.y);
                let bar_rect = Rect::from_min_size(pos2(x0, top + bar_y), vec2(page_w, bar_h));
                page.painter().rect_filled(bar_rect, 0.0, page.visuals().panel_fill);
                if title_a > 0.0 {
                    // soft edge under the stuck toolbar
                    page.painter().line_segment([bar_rect.left_bottom(), bar_rect.right_bottom()], Stroke::new(1.0, theme::BG_DARK().gamma_multiply(title_a)));
                }
                let mut bar_ui = page.new_child(egui::UiBuilder::new().max_rect(bar_rect.shrink2(vec2(0.0, 2.0))).layout(egui::Layout::left_to_right(egui::Align::Center)));
                let title = header.as_ref().map(|h| h.title.as_str());
                bar_out = diff_bar(&mut bar_ui, n_files, added, removed, collapsed_all, &prefs_now, title, title_a, loading, prefs_now.focused, &mut find);
            });
        self.find = find;
        if bar_out.find_open {
            self.find.open = true;
            self.find.focus = true;
        }
        if bar_out.find_close {
            self.find.open = false;
            self.find.hits.clear();
            self.find.built = Default::default();
        }
        if bar_out.find_step != 0 {
            self.find_step(bar_out.find_step);
        }
        if self.find.open && self.find.query != self.find.built.0 {
            ui.ctx().request_repaint();
        }
        if let Some(y) = sticky_jump {
            self.glide_to = Some(y.max(0.0));
            ui.ctx().request_repaint();
        }
        if let Some(h) = measured_head {
            if (h - self.header_h).abs() > 0.5 {
                self.header_h = h;
                ui.ctx().request_repaint();
            }
        }
        self.reply_text = reply_text;
        if let Some(n) = reply_rows {
            self.reply_rows = n;
        }
        if let Some(x) = reply_extra {
            self.reply_extra = x;
        }
        if reply_rows.is_some() || reply_extra.is_some_and(|x| x > 0) {
            self.thread_w = 0.0; // re-measure the cards with the taller (or shorter) box
            ui.ctx().request_repaint();
        }
        if let Some((path, line, old)) = new_comment {
            self.open_draft(path, line, old);
            ui.ctx().request_repaint();
        }
        if let Some((ti, act)) = thread_act {
            let t = &self.threads[ti];
            match act {
                CardAct::Link => {
                    if let Some(c) = t.comments.first() {
                        events.push(DiffEvent::OpenUrl(c.3.clone()));
                    }
                }
                CardAct::Reply => {
                    if self.reply.as_ref() != Some(&t.id) {
                        self.reply = Some(t.id.clone());
                        self.reply_text.clear();
                    }
                    self.reply_focus = true;
                }
                CardAct::Cancel if t.id == DRAFT => self.drop_draft(),
                CardAct::Cancel => {
                    self.reply = None;
                    self.reply_text.clear();
                }
                CardAct::Send => {
                    self.thread_busy.insert(t.id.clone());
                    let body = self.reply_text.trim().to_string();
                    events.push(if t.id == DRAFT {
                        DiffEvent::ThreadNew { branch: t.branch.clone(), path: t.path.clone(), line: t.line, old_side: t.old_side, body }
                    } else {
                        DiffEvent::ThreadReply { id: t.id.clone(), branch: t.branch.clone(), body }
                    });
                }
                CardAct::Resolve => {
                    self.thread_busy.insert(t.id.clone());
                    events.push(DiffEvent::ThreadResolve { id: t.id.clone(), branch: t.branch.clone(), resolve: !t.resolved });
                }
                CardAct::Remove => events.push(DiffEvent::PendingRemove { id: t.id.clone() }),
            }
            self.thread_w = 0.0; // re-measure
            ui.ctx().request_repaint();
        }
        if let Some(ti) = thread_toggle {
            self.thread_open[ti] = !self.thread_open[ti];
            self.thread_w = 0.0; // re-measure next frame
            ui.ctx().request_repaint();
        }
        // apply toolbar actions
        if let Some(collapse) = bar_out.all {
            for fi in 0..self.files.len() {
                self.set_open(fi, !collapse);
            }
            self.rebuild();
        }
        if let Some(w) = bar_out.ws {
            prefs.ignore_ws = w;
        }
        if let Some(sp) = bar_out.split {
            prefs.split = sp;
        }
        if bar_out.focus {
            events.push(DiffEvent::ToggleFocus);
        }
        if bar_out.nav != 0 {
            // handled next frame (same code path as ⌥↑/⌥↓)
            self.pending_nav = bar_out.nav;
            ui.ctx().request_repaint();
        }

        self.offset = out.state.clamped_offset().y;
        self.view_h = out.inner_rect.height();
        self.top_file = if self.rows.is_empty() { None } else { self.file_at(self.row_at((self.offset - rows_y + bar_h + 1.0).max(0.0))) };
        if let Some(s) = new_sel {
            self.sel = s;
        }
        if drag_start {
            self.dragging = true;
            self.line_drag = new_line_drag;
        }
        if self.dragging && !ui.input(|i| i.pointer.primary_down()) {
            self.dragging = false;
            self.line_drag = None;
        }
        if self.dragging && auto_scroll != 0.0 {
            self.jump = Some((self.offset + auto_scroll).max(0.0));
            ui.ctx().request_repaint();
        }
        // ⌘C (or Copy from the menu) copies the selected code
        let copy_key = ui.input(|i| i.events.iter().any(|e| matches!(e, egui::Event::Copy)));
        if (copy_now || (copy_key && ui.memory(|m| m.focused().is_none()))) && self.sel.is_some() {
            let t = self.selected_text(first);
            if !t.is_empty() {
                ui.ctx().copy_text(t);
            }
        }
        if let Some(fi) = toggle {
            let o = self.is_open(fi);
            self.set_open(fi, !o);
            self.rebuild();
        }
        events
    }
}

/// What a click on a thread card does.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum CardAct {
    Reply,
    Resolve,
    Remove,
    Link,
    Send,
    Cancel,
}

/// A thread's interaction state, which changes its card: the reply box is
/// open, and/or a request is in flight.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
struct ThreadState {
    replying: bool,
    busy: bool,
    /// Text rows the reply box is tall.
    rows: usize,
    /// Pixels the box came out taller than computed (measured; 0 normally).
    extra: u16,
}

/// Height of the Comment / Cancel row under a reply box.
fn reply_buttons_h(ui: &Ui) -> f32 {
    ui.spacing().interact_size.y.max(20.0) + 4.0
}

/// The reply box grows with its text up to this many rows.
const MAX_REPLY_ROWS: usize = 14;

/// File rows are this much taller than code rows (room around the name;
/// 1.3× was chosen from samples of 1.0, 1.3 and 1.6).
/// MARGIN_FILE_ROW_SCALE overrides it (for trying sizes).
fn file_row_scale() -> f32 {
    static S: std::sync::OnceLock<f32> = std::sync::OnceLock::new();
    *S.get_or_init(|| std::env::var("MARGIN_FILE_ROW_SCALE").ok().and_then(|v| v.parse().ok()).filter(|v: &f32| (0.8..=3.0).contains(v)).unwrap_or(1.3))
}

/// A small button in a diff row, drawn to fit inside the row exactly (an
/// egui button would be taller than a row with a large font and spill into
/// the next one). Discarding throws work away, so those buttons look
/// different from Stage / Unstage: red text on a faint red tint.
fn row_button(ui: &mut Ui, r: Rect, id: egui::Id, text: &str, font: &FontId, danger: bool) -> egui::Response {
    let resp = ui.interact(r, id, Sense::click());
    let hot = resp.hovered() || resp.has_focus();
    // Neutral buttons: the page colour with a thin outline, so they stand
    // out from the (darker) row in light and dark themes alike.
    let (fg, bg, edge) = match (danger, hot) {
        (true, false) => (theme::ERROR(), theme::ERROR().gamma_multiply(0.12), Color32::TRANSPARENT),
        (true, true) => (theme::ERROR(), theme::ERROR().gamma_multiply(0.24), Color32::TRANSPARENT),
        (false, false) => (theme::TEXT(), ui.visuals().panel_fill, theme::TEXT_DIM().gamma_multiply(0.35)),
        (false, true) => (theme::TEXT(), theme::HOVER(), theme::TEXT_DIM().gamma_multiply(0.6)),
    };
    let p = ui.painter();
    p.rect_filled(r, 4.0, bg);
    p.rect_stroke(r, 4.0, Stroke::new(1.0, edge), egui::StrokeKind::Inside);
    if resp.has_focus() {
        p.rect_stroke(r, 4.0, Stroke::new(1.0, theme::ACCENT()), egui::StrokeKind::Inside);
    }
    p.text(r.center(), Align2::CENTER_CENTER, text, font.clone(), fg);
    if resp.hovered() {
        ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
    }
    resp
}

/// "@@ -78,3 +78,4 @@ fn login()" → ("Lines 78–81", "fn login()"): the new
/// side's lines (the old side's for a pure deletion) and the context git found.
fn hunk_label(header: &str) -> (String, String) {
    let parse = |s: &str| -> Option<(u64, u64)> {
        let s = &s[1..];
        let (a, n) = s.split_once(',').unwrap_or((s, "1"));
        Some((a.parse().ok()?, n.parse().ok()?))
    };
    let mut parts = header.splitn(4, ' ');
    let (Some("@@"), Some(old), Some(new)) = (parts.next(), parts.next(), parts.next()) else {
        return (header.to_string(), String::new());
    };
    let ctx = parts.next().unwrap_or("").trim_start_matches("@@").trim().to_string();
    let (start, n) = match (parse(old), parse(new)) {
        (_, Some((s, n))) if n > 0 => (s, n),
        (Some((s, n)), _) => (s, n),
        _ => return (header.to_string(), String::new()),
    };
    let range = if n <= 1 { tf!("Line {start}", start = start) } else { tf!("Lines {start}–{end}", start = start, end = start + n - 1) };
    (range, ctx)
}

/// A laid-out review thread card: galleys at (x, y) inside the card, its
/// height, the height of the clickable header line, the footer links' rects,
/// and the reply box's rect (when replying).
struct ThreadCard {
    items: Vec<(f32, f32, std::sync::Arc<egui::Galley>, Color32)>,
    h: f32,
    header_h: f32,
    acts: Vec<(CardAct, (f32, f32, f32, f32))>,
    editor: Option<(f32, f32, f32, f32)>,
}

impl DiffView {
    fn thread_state(&self, t: &InlineThread) -> ThreadState {
        ThreadState { replying: self.reply.as_ref() == Some(&t.id), busy: self.thread_busy.contains(&t.id), rows: self.reply_rows.clamp(3, MAX_REPLY_ROWS), extra: self.reply_extra }
    }
}

fn layout_thread(ui: &Ui, t: &InlineThread, w: f32, open: bool, state: ThreadState) -> ThreadCard {
    let pad = 12.0;
    let body_font = egui::TextStyle::Body.resolve(ui.style());
    let small = egui::TextStyle::Small.resolve(ui.style());
    let p = ui.painter();
    let mut items = vec![];
    let mut y = 9.0;
    let n = t.comments.len();
    let pending = t.id.starts_with(PENDING);
    let status = match (t.resolved, t.outdated) {
        _ if pending => tr("Pending"),
        (true, _) => tr("Resolved"),
        (false, true) => tr("Outdated"),
        _ => tr("Review"),
    };
    // header: "Review · 3 comments" (folded: also the first comment's start)
    let mut head = tfn!(n, "{status} · {n} comment", "{status} · {n} comments", status = status);
    let draft = t.id == DRAFT;
    if draft {
        let side = if t.old_side { " (before)" } else { "" };
        head = tf!("New comment · {file}:{line}{side}", file = t.path.rsplit('/').next().unwrap_or(&t.path), line = t.line, side = side);
    } else if !open {
        if let Some((a, b, _, _)) = t.comments.first() {
            let first: String = b.lines().next().unwrap_or("").chars().take(80).collect();
            head = format!("▸ {head} · {a}: {first}");
        }
    } else {
        head = format!("▾ {head}");
    }
    // one line, cut short before the GitHub mark + PR number on the right
    let mut job = egui::text::LayoutJob::simple(head, small.clone(), theme::TEXT_DIM(), (w - pad - 90.0).max(60.0));
    job.wrap.max_rows = 1;
    job.wrap.break_anywhere = true;
    let hg = p.layout_job(job);
    let header_h = y + hg.size().y + 6.0;
    items.push((pad, y, hg.clone(), theme::TEXT_DIM()));
    y += hg.size().y + 8.0;
    if !open {
        return ThreadCard { items, h: header_h - 2.0, header_h, acts: vec![], editor: None };
    }
    for (i, (author, body, date, _)) in t.comments.iter().enumerate() {
        if i > 0 {
            y += 6.0;
        }
        let mut job = egui::text::LayoutJob::default();
        job.append(author, 0.0, egui::TextFormat { font_id: body_font.clone(), color: theme::TEXT(), ..Default::default() });
        job.append(&format!("   {date}"), 0.0, egui::TextFormat { font_id: small.clone(), color: theme::TEXT_DIM(), ..Default::default() });
        let ag = p.layout_job(job);
        items.push((pad, y, ag.clone(), theme::TEXT()));
        y += ag.size().y + 2.0;
        let bg = p.layout(body.trim().to_string(), body_font.clone(), theme::TEXT(), (w - pad * 2.0).max(80.0));
        items.push((pad, y, bg.clone(), theme::TEXT()));
        y += bg.size().y;
    }
    if !draft {
        y += 8.0;
    }
    // footer: Reply · Resolve / Unresolve · Open on GitHub ↗
    let ThreadState { replying, busy, rows, extra } = state;
    let mut acts = vec![];
    let mut x = pad;
    let mut fh: f32 = 0.0;
    let mut link_item = |label: &str, k: Option<CardAct>, color: Color32, items: &mut Vec<_>, x: &mut f32| {
        let g = p.layout_no_wrap(label.to_string(), small.clone(), color);
        if let Some(k) = k {
            acts.push((k, (*x, y, g.size().x, g.size().y)));
        }
        items.push((*x, y, g.clone(), color));
        fh = fh.max(g.size().y);
        *x += g.size().x + 18.0;
    };
    let can_write = !t.id.is_empty() && !draft && !pending;
    if pending {
        link_item(tr("Remove"), Some(CardAct::Remove), theme::ACCENT(), &mut items, &mut x);
    } else if busy {
        link_item(tr("Working…"), None, theme::TEXT_DIM(), &mut items, &mut x);
    } else if can_write {
        if !replying {
            link_item(tr("Reply"), Some(CardAct::Reply), theme::ACCENT(), &mut items, &mut x);
        }
        link_item(if t.resolved { tr("Unresolve") } else { tr("Resolve") }, Some(CardAct::Resolve), theme::ACCENT(), &mut items, &mut x);
    }
    if !t.comments.is_empty() && !pending {
        link_item(tr("Open on GitHub ↗"), Some(CardAct::Link), theme::ACCENT(), &mut items, &mut x);
    }
    if fh > 0.0 {
        y += fh + 10.0;
    }
    // reply box (stays while sending, so the text isn't lost on failure)
    let mut editor = None;
    if replying {
        // the box: its text rows as egui lays them out (row + the theme's extra
        // line spacing) and its margins; then the buttons, as tall as the
        // theme makes them (they grow with the interface font size)
        let line = ui.fonts_mut(|f| f.row_height(&body_font)) + ui.spacing().extra_text_line_spacing;
        let eh = line * rows as f32 + 12.0 + extra as f32;
        editor = Some((pad, y, w - pad * 2.0, eh));
        y += eh + 8.0 + reply_buttons_h(ui) + 10.0;
    }
    ThreadCard { items, h: y, header_h, acts, editor }
}

/// Word changes for each removed/added line pair (runs paired in order, as
/// in the side-by-side layout).
fn word_highlights(files: &[FileDiff]) -> HashMap<(usize, usize, usize), Vec<(usize, usize)>> {
    let mut out = HashMap::new();
    for (fi, f) in files.iter().enumerate() {
        for (hi, h) in f.hunks.iter().enumerate() {
            let lines = &h.lines;
            let mut i = 0;
            while i < lines.len() {
                if lines[i].kind != LineKind::Removed {
                    i += 1;
                    continue;
                }
                let mut j = i;
                while j < lines.len() && lines[j].kind == LineKind::Removed {
                    j += 1;
                }
                let mut k = j;
                while k < lines.len() && lines[k].kind == LineKind::Added {
                    k += 1;
                }
                for n in 0..(j - i).min(k - j) {
                    if let Some((a, b)) = margin_core::diff::word_changes(&lines[i + n].text, &lines[j + n].text) {
                        out.insert((fi, hi, i + n), a);
                        out.insert((fi, hi, j + n), b);
                    }
                }
                i = k.max(i + 1);
            }
        }
    }
    out
}

/// Syntax tokens for each line of files in a language we know. Block
/// comments and multi-line strings carry on separately through the old
/// side (context + removed lines) and the new side (context + added).
fn syntax_spans(files: &[FileDiff]) -> HashMap<(usize, usize, usize), Vec<crate::syntax::Span>> {
    use crate::syntax::{self, State};
    let mut out = HashMap::new();
    for (fi, f) in files.iter().enumerate() {
        let Some(lang) = f.new_path.as_deref().or(f.old_path.as_deref()).and_then(syntax::for_path) else { continue };
        for (hi, h) in f.hunks.iter().enumerate() {
            let (mut old, mut new) = (State::Normal, State::Normal);
            for (li, l) in h.lines.iter().enumerate() {
                let spans = match l.kind {
                    LineKind::Context => {
                        syntax::line(lang, &l.text, &mut old);
                        syntax::line(lang, &l.text, &mut new)
                    }
                    LineKind::Removed => syntax::line(lang, &l.text, &mut old),
                    LineKind::Added => syntax::line(lang, &l.text, &mut new),
                    LineKind::NoNewline => continue,
                };
                if !spans.is_empty() {
                    out.insert((fi, hi, li), spans);
                }
            }
        }
    }
    out
}

/// One wrapped row (`seg`) of a diff line; see `wrap_ranges`.
struct Seg<'a> {
    text: &'a str,
    seg: usize,
    cols: usize,
}

/// The characters of `text` whose columns fall in `[c0, c1)` (a tab spans 4).
fn slice_cols(text: &str, c0: usize, c1: usize) -> String {
    let mut col = 0;
    let mut out = String::new();
    for ch in text.chars() {
        let w = if ch == '\t' { 4 } else { 1 };
        if col >= c0 && col < c1 {
            out.push(ch);
        }
        col += w;
    }
    out
}

/// Wrapped rows of a line as column ranges (tabs expanded to 4 columns):
/// break after the last space that fits, or mid-word only when a single
/// word is longer than the row.
fn wrap_ranges(text: &str, cols: usize) -> Vec<(usize, usize)> {
    let chars: Vec<char> = text.replace('\t', "    ").chars().collect();
    let n = chars.len();
    let mut out = vec![];
    let mut s = 0;
    while s < n {
        let mut e = (s + cols).min(n);
        if e < n && chars[e] != ' ' {
            // last space inside the row; keep rows from getting very short
            if let Some(b) = (s + cols / 3 + 1..=e).rev().find(|&b| chars[b - 1] == ' ') {
                e = b;
            }
        }
        out.push((s, e));
        s = e;
    }
    if out.is_empty() {
        out.push((0, 0));
    }
    out
}

impl Seg<'_> {
    /// Find matches in this segment: a soft box, the current one stronger.
    fn mark(&self, p: &egui::Painter, rect: Rect, x: f32, ranges: &[(usize, usize, bool)], char_w: f32) {
        let (from, to) = wrap_ranges(self.text, self.cols).get(self.seg).copied().unwrap_or((0, 0));
        let col = |b: usize| self.text[..b.min(self.text.len())].chars().map(|c| if c == '\t' { 4 } else { 1 }).sum::<usize>();
        for &(s, e, cur) in ranges {
            let (a, b) = (col(s).max(from), col(e).min(to));
            if a < b {
                let r = Rect::from_min_max(pos2(x + (a - from) as f32 * char_w - 1.0, rect.top() + 1.0), pos2(x + (b - from) as f32 * char_w + 1.0, rect.bottom() - 1.0));
                if cur {
                    p.rect_filled(r, 2.0, theme::ACCENT().gamma_multiply(0.55));
                    p.rect_stroke(r, 2.0, Stroke::new(1.0, theme::ACCENT()), egui::StrokeKind::Outside);
                } else {
                    p.rect_filled(r, 2.0, theme::ACCENT().gamma_multiply(0.28));
                }
            }
        }
    }

    fn count(&self) -> usize {
        wrap_ranges(self.text, self.cols).len()
    }

    /// Sign (first segment only) at `x`, text after it, changed words
    /// highlighted, coloured by `syntax` tokens when there are any.
    #[allow(clippy::too_many_arguments)]
    fn paint(&self, p: &egui::Painter, rect: Rect, x: f32, words: Option<&Vec<(usize, usize)>>, syntax: Option<&Vec<crate::syntax::Span>>, kind: LineKind, font: &FontId, fg: Color32, char_w: f32) {
        // (no +/− signs: the red / green background says it)
        let text_x = x;
        let (from, to) = wrap_ranges(self.text, self.cols).get(self.seg).copied().unwrap_or((0, 0));
        if let Some(spans) = words {
            let color = if kind == LineKind::Added { theme::ADDED_WORD_BG() } else { theme::REMOVED_WORD_BG() };
            // Column of a byte offset (tabs are drawn as 4 spaces).
            let col = |b: usize| self.text[..b].chars().map(|c| if c == '\t' { 4 } else { 1 }).sum::<usize>();
            for &(s, e) in spans {
                let (a, b) = (col(s).max(from), col(e).min(to));
                if a < b {
                    let r = Rect::from_min_max(
                        pos2(text_x + (a - from) as f32 * char_w, rect.top() + 1.0),
                        pos2(text_x + (b - from) as f32 * char_w, rect.bottom() - 1.0),
                    );
                    p.rect_filled(r, 2.0, color);
                }
            }
        }
        // (a Windows line ending's \r isn't drawn; the line keeps it for staging)
        let Some(spans) = syntax else {
            let chunk: String = self.text.replace('\t', "    ").chars().skip(from).take(to - from).filter(|&c| c != '\r').collect();
            p.text(pos2(text_x, rect.center().y), Align2::LEFT_CENTER, chunk, font.clone(), fg);
            return;
        };
        // this row's columns, in runs of one colour
        let colors = crate::syntax::colors(spans, self.text.len(), fg);
        let mut job = egui::text::LayoutJob::default();
        let (mut run, mut run_c, mut col) = (String::new(), fg, 0usize);
        for (b, ch) in self.text.char_indices() {
            let w = if ch == '\t' { 4 } else { 1 };
            if col >= from && col < to && ch != '\r' {
                let c = colors[b];
                if c != run_c && !run.is_empty() {
                    job.append(&run, 0.0, egui::TextFormat { font_id: font.clone(), color: run_c, ..Default::default() });
                    run.clear();
                }
                run_c = c;
                if ch == '\t' {
                    run.push_str("    ");
                } else {
                    run.push(ch);
                }
            }
            col += w;
            if col >= to {
                break;
            }
        }
        if !run.is_empty() {
            job.append(&run, 0.0, egui::TextFormat { font_id: font.clone(), color: run_c, ..Default::default() });
        }
        let g = p.layout_job(job);
        p.galley(pos2(text_x, rect.center().y - g.size().y / 2.0), g, fg);
    }
}

fn tri(p: &egui::Painter, c: egui::Pos2, open: bool, color: Color32) {
    let s = 4.0;
    let pts = if open {
        vec![pos2(c.x - s, c.y - s / 2.0), pos2(c.x + s, c.y - s / 2.0), pos2(c.x, c.y + s / 2.0 + 1.0)]
    } else {
        vec![pos2(c.x - s / 2.0, c.y - s), pos2(c.x + s / 2.0 + 1.0, c.y), pos2(c.x - s / 2.0, c.y + s)]
    };
    p.add(Shape::convex_polygon(pts, color, Stroke::NONE));
}

#[cfg(test)]
mod tests {
    use super::wrap_ranges;

    #[test]
    fn wraps_between_words() {
        let t = "the login request timed out";
        let r = wrap_ranges(t, 12);
        let rows: Vec<String> = r.iter().map(|&(a, b)| t.chars().skip(a).take(b - a).collect()).collect();
        assert_eq!(rows, ["the login ", "request ", "timed out"]);
        // a word longer than the row is split
        assert_eq!(wrap_ranges("abcdefghij", 4), [(0, 4), (4, 8), (8, 10)]);
        assert_eq!(wrap_ranges("", 10), [(0, 0)]);
        // tabs count as 4 columns
        assert_eq!(wrap_ranges("\tab", 10), [(0, 6)]);
    }

    #[test]
    fn slices_by_column_keeping_tabs() {
        use super::slice_cols;
        assert_eq!(slice_cols("let x = 1;", 4, 9), "x = 1");
        assert_eq!(slice_cols("\tfoo()", 0, 7), "\tfoo");
        assert_eq!(slice_cols("\tfoo()", 4, 99), "foo()");
        assert_eq!(slice_cols("한글 텍스트", 3, 6), "텍스트");
    }
}

#[cfg(test)]
mod hunk_label_tests {
    use super::hunk_label;

    #[test]
    fn labels() {
        assert_eq!(hunk_label("@@ -78,3 +78,4 @@ line 76 value = 228;"), ("Lines 78–81".into(), "line 76 value = 228;".into()));
        assert_eq!(hunk_label("@@ -1 +1 @@"), ("Line 1".into(), String::new()));
        // all lines removed: the old side's range
        assert_eq!(hunk_label("@@ -5,3 +4,0 @@ fn x()"), ("Lines 5–7".into(), "fn x()".into()));
        assert_eq!(hunk_label("garbage"), ("garbage".into(), String::new()));
    }
}
