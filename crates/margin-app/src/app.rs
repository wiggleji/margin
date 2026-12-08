use crate::diff_view::DiffView;
use crate::i18n::tr;
use crate::jobs::{Jobs, Msg, Snapshot};
use crate::notes_panel::NoteEditor;
use crate::theme;
use eframe::egui;
use margin_core::config::{self, Config, State};
use margin_core::diff;
use margin_core::github::{GitHub, PrDetail, PrSummary};
use margin_core::git::{CommitDetail, FileChange, Repo, ResetMode};
use margin_core::undo::{UndoMode, UndoPoint};
use margin_core::graph::{self, GraphRow};
use margin_core::notes::{NoteStore, NoteTarget};
use margin_core::tasks::{self, Task, TaskProvider};
use margin_core::update::{self, Release};
use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

const PAGE: usize = 2000;

#[derive(Clone, PartialEq, Eq)]
pub enum Sel {
    Working,
    Commit(String),
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum HunkOp {
    Stage,
    Unstage,
    Discard,
}

/// Everything the UI can ask for. Views push actions; `MarginApp::handle`
/// executes them after drawing (keeps borrowing simple).
#[derive(Clone)]
pub enum Action {
    Select(Sel),
    Stage(Vec<String>),
    Unstage(Vec<String>),
    Discard(Vec<String>),
    /// Stage / unstage / discard a hunk of the working diff, or only `lines` of it.
    Hunk { file: usize, hunk: usize, op: HunkOp, staged_view: bool, lines: Vec<usize> },
    Commit,
    Checkout(String),
    CheckoutRemote(String),
    CheckoutDetached(String),
    CreateBranch { name: String, start: Option<String>, switch: bool },
    DeleteBranch { name: String, force: bool },
    Merge(String),
    CherryPick(String),
    Revert(String),
    Reset(String, ResetMode),
    Fetch,
    Pull,
    Push { force: bool },
    /// The stash dialog (name it, choose what to stash), with these files picked.
    StashDialog { paths: Vec<String> },
    StashWith(margin_core::git::StashOptions),
    /// Ask for a branch name, then make it from the stash (`stash branch`).
    StashBranchDialog(String),
    StashPop(String),
    StashApply(String),
    StashDrop(String),
    Refresh,
    LoadMore,
    OpenRepo(PathBuf),
    /// Pick a folder with the system dialog and open it (macOS); elsewhere
    /// asks for a path in the palette.
    OpenFolderDialog,
    CloseRepo,
    Confirm { msg: String, action: Box<Action> },
    NewBranchDialog { start: Option<String>, name: String },
    LinkTaskDialog { branch: String },
    LinkTask { branch: String, key: Option<String> },
    FocusBranch(String),
    FocusTask(String),
    ShowNote(crate::notes_panel::NoteTab),
    FetchTask(String),
    FetchMyTasks,
    /// Repository settings for the active repository (tasks, notes sync, history).
    OpenRepoSettings,
    /// Set the active repository's task source (Repository settings, the GitHub suggestion).
    SetRepoTasks(margin_core::config::TaskSource),
    /// "Not now" on the GitHub Issues suggestion: don't ask for this repo again.
    DismissTasksPrompt,
    /// Reload PR status for all local branches (`force` ignores the 60 s throttle).
    FetchPrs { force: bool },
    FetchPrDetail(String),
    /// Reply to a PR review thread (id) on the PR for `branch`.
    ReplyThread { id: String, branch: String, body: String },
    /// Resolve or reopen a PR review thread.
    ResolveThread { id: String, branch: String, resolve: bool },
    /// Start a review thread on a line of the selected commit (PR of `branch`).
    NewThread { branch: String, path: String, line: u64, old_side: bool, body: String },
    RenameBranchDialog(String),
    RenameBranch { old: String, new: String },
    /// Show any note (e.g. a detached one) in the notes panel.
    OpenNote(NoteTarget),
    ReattachDialog(NoteTarget),
    /// Move a note; `to` is `commit:<rev>` or `branch:<name>`.
    MoveNote { from: NoteTarget, to: String },
    DeleteNote(NoteTarget),
    /// Any git operation, run in the background (palette commands).
    RunGit { label: String, f: Arc<dyn Fn(&Repo) -> margin_core::Result<String> + Send + Sync> },
    OpenPath { path: PathBuf, terminal: bool },
    CommitWithMessage(String),
    StartAmend,
    /// Resolve a branch/tag/SHA and jump to it.
    GotoRev(String),
    OpenPalette,
    /// Open the palette with a prefilled search (e.g. "branch").
    OpenPaletteWith(String),
    /// Start a palette command directly by key (`Group/Title`), e.g. from the menu bar.
    RunPaletteCommand(String),
    NavBack,
    NavForward,
    OpenSettings,
    /// Install the `margin` terminal command.
    InstallCli,
    /// Review mode: compare `head` with `base` (None: the default branch), or review pull request `pr`.
    OpenReview { base: Option<String>, head: String, pr: Option<u64> },
    CloseReview,
    /// The conflict editor, on this file (None: the first conflicted one).
    OpenConflicts(Option<String>),
    CloseConflicts,
    /// Plan an interactive rebase of the commits after this one (None: since
    /// the branch split off from the default branch).
    OpenRebase(Option<String>),
    CloseRebase,
    /// Branch cleanup (in place of the history): open it, load it against a
    /// base, ask to confirm the selected branches, delete them.
    OpenCleanup,
    CloseCleanup,
    LoadCleanup(String),
    CleanupConfirm,
    /// Show this branch's preview, or this commit's diff, on the right.
    CleanupFocus(String),
    CleanupCommit(String),
    CleanupDelete { base: String, names: Vec<String>, remote: bool },
    /// All repositories at a glance (in place of the history).
    ToggleOverview,
    CloseOverview,
    /// Fetch one open repository (None: all of them) from the overview, in the background.
    OverviewFetch(Option<PathBuf>),
    /// Pull an open repository from the overview (it needn't be the active tab).
    OverviewPull(PathBuf),
    /// Fold the staged changes into an earlier commit: pick it (None), or do it.
    OpenFixup,
    Fixup(String),
    /// Undo the last git operation (⌘Z), or redo the last undone one (⌘⇧Z).
    UndoGit,
    RedoGit,
    /// Insights: who changed what, where and when (in place of the history).
    OpenInsights,
    CloseInsights,
    /// Read the history again for the Insights range / branches.
    LoadInsights,
    /// One file through time (in place of the history): its history, or its blame.
    OpenFileView { path: String, blame: bool },
    CloseFileView,
    /// The file view: show what this commit (index into its history) changed in the file.
    FileViewSelect(usize),
    /// The file view: blame the file (named `path` there) as of `rev`.
    FileViewBlameAt { rev: String, path: String },
    /// Search the history's changes for this text (`code:` filter).
    SearchCode(String),
    /// Look up people to @mention on GitHub.
    FetchMentions(String),
    /// Review mode: reply to a thread, or resolve / reopen it.
    ReviewThread { id: String, reply: Option<String>, resolve: Option<bool> },
    /// Review mode: submit the review with its pending comments.
    ReviewSubmit { event: margin_core::github::ReviewEvent, body: String },
    /// Review mode, Commits tab: show this commit's diff.
    ReviewOpenCommit(String),
    /// Load the open pull requests (to choose one to review).
    FetchOpenPrs,
    /// View: show or hide a panel or sidebar section (see `view`).
    ToggleView(String),
    /// Look for a new Margin release now (`manual`: say so when up to date).
    CheckUpdate { manual: bool },
    /// Download the available release and get it ready to install.
    DownloadUpdate,
    /// Install the downloaded release now and reopen Margin.
    /// Install the downloaded update and start it (`background`: without
    /// coming to the front, for an idle restart).
    RestartToUpdate { background: bool },
    /// Enable/disable notes sync for the active repo.
    SetNotesSync(bool),
    SetSyncFolder(Option<String>),
    SyncNow,
    SwitchTab(usize),
    NextTab,
    PrevTab,
    /// Close the tab at a visual index.
    CloseTab(usize),
    /// Drag a tab to another position (indices in visual order).
    MoveTab { from: usize, to: usize },
    ToggleAutoFetch,
    /// Move the notes panel between the details and the history column.
    ToggleNotesDock,
    /// Change which branches the history graph shows (saved per repository).
    SetGraphFilter(margin_core::history::HistoryFilter),
    /// Reload the shown diff (e.g. after toggling "Ignore whitespace").
    ReloadDiff,
    /// Give the diff the whole window (hide branches, history, left notes) or undo it.
    ToggleFocusDiff,
    /// Revert an automatic re-attachment (journal id).
    UndoReattach(String),
    /// Confirm an automatic re-attachment (stop offering undo).
    KeepReattach(String),
    ScanDetached,
    OpenUrl(String),
    /// A new GitHub issue, filled in with the version, system and the log's
    /// recent errors (`crash`: what the last run crashed with).
    ReportProblem { crash: Option<String> },
    /// The folder with margin.log.
    ShowLogs,
    Copy(String),
    JumpTo(String),
}

/// Text size bounds and default (points).
const MIN_FONT: f32 = 11.0;
const MAX_FONT: f32 = 20.0;
const DEFAULT_FONT: f32 = 13.0;
/// How long Margin must sit in the background before restarting into a
/// downloaded update (see `idle_restart_tick`).
const IDLE_RESTART_SECS: u64 = 10 * 60;
/// The interface size moves in a narrow range so the layout stays put.
const MIN_UI_FONT: f32 = 12.0;
const MAX_UI_FONT: f32 = 15.0;

/// Sections of the Settings window.
/// Updating Margin itself.
pub enum UpdateState {
    Idle,
    Checking,
    UpToDate,
    /// A newer release (not downloaded).
    Available(Release),
    Downloading(Release),
    /// Downloaded and checked: installs on quit, or now with Restart.
    Ready(Release, PathBuf),
    Failed(String),
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum SettingsTab {
    Appearance,
    Accounts,
    Sync,
    Fetch,
    Tasks,
    Diffs,
    Updates,
    Logs,
}

impl SettingsTab {
    const ALL: [SettingsTab; 8] = [SettingsTab::Appearance, SettingsTab::Accounts, SettingsTab::Sync, SettingsTab::Fetch, SettingsTab::Tasks, SettingsTab::Diffs, SettingsTab::Updates, SettingsTab::Logs];
    fn label(self) -> &'static str {
        match self {
            SettingsTab::Appearance => tr("Appearance"),
            SettingsTab::Accounts => tr("Accounts"),
            SettingsTab::Sync => tr("Notes sync"),
            SettingsTab::Fetch => tr("Fetch & CI"),
            SettingsTab::Tasks => tr("Tasks"),
            SettingsTab::Diffs => tr("Diffs"),
            SettingsTab::Updates => tr("Updates"),
            SettingsTab::Logs => tr("Logs"),
        }
    }
    fn intro(self) -> &'static str {
        match self {
            SettingsTab::Appearance => tr("How Margin looks. Themes apply right away."),
            SettingsTab::Accounts => tr("Connect GitHub and Jira: pull request status, issue titles and My tasks."),
            SettingsTab::Sync => tr("Keep notes in a folder that iCloud Drive, Dropbox or Google Drive already syncs, so they follow you to other computers."),
            SettingsTab::Fetch => tr("Keep remote branches up to date in the background, and hear when CI finishes."),
            SettingsTab::Tasks => tr("Where task keys such as PROJ-123 or #123 come from, for each repository."),
            SettingsTab::Diffs => tr("How diffs open."),
            SettingsTab::Updates => tr("New versions of Margin, straight from GitHub Releases."),
            SettingsTab::Logs => tr("What Margin did, to find out what went wrong. The log stays on this computer."),
        }
    }
}

/// One setting: a title, its control(s), and a short explanation underneath.
fn setting(ui: &mut egui::Ui, title: &str, help: &str, add: impl FnOnce(&mut egui::Ui)) {
    ui.label(egui::RichText::new(title).strong());
    ui.add_space(4.0);
    add(ui);
    if !help.is_empty() {
        ui.add_space(3.0);
        ui.label(egui::RichText::new(help).small().color(theme::TEXT_DIM()));
    }
    ui.add_space(16.0);
}

/// A font dropdown: the built-in font, then the installed families (for
/// code: fixed-pitch ones first). Has a filter field. Returns true on a pick.
fn font_picker(ui: &mut egui::Ui, id: &str, current: &mut Option<margin_core::config::FontChoice>, code: bool) -> bool {
    let builtin = if code { tr("Default (Hack)") } else { tr("Default (Ubuntu)") };
    let shown = current.as_ref().map_or(builtin, |c| c.family.as_str()).to_string();
    let filter_id = ui.scope_id().with((id, "filter"));
    let mut picked = None;
    egui::ComboBox::from_id_salt(id)
        .selected_text(shown)
        .width(260.0)
        .height(340.0)
        .close_behavior(egui::PopupCloseBehavior::CloseOnClickOutside)
        .show_ui(ui, |ui| {
            // (a fixed height: the popup keeps the size of its first frame)
            ui.set_min_height(300.0);
            let Some(list) = crate::fonts::families(ui.ctx()) else {
                ui.horizontal(|ui| {
                    ui.spinner();
                    ui.label(tr("Finding installed fonts…"));
                });
                return;
            };
            let mut filter: String = ui.data(|d| d.get_temp(filter_id)).unwrap_or_default();
            let r = ui.add(egui::TextEdit::singleline(&mut filter).hint_text(tr("Filter")).desired_width(f32::INFINITY));
            if !r.has_focus() && filter.is_empty() {
                r.request_focus();
            }
            ui.data_mut(|d| d.insert_temp(filter_id, filter.clone()));
            ui.separator();
            let q = filter.to_lowercase();
            if q.is_empty() && ui.selectable_label(current.is_none(), builtin).clicked() {
                picked = Some(None);
            }
            let matches = |f: &&crate::fonts::Family| q.is_empty() || f.name.to_lowercase().contains(&q);
            let groups: Vec<(&str, Vec<&crate::fonts::Family>)> = if code {
                vec![(tr("Fixed width"), list.iter().filter(|f| f.mono).filter(matches).collect()), (tr("Other fonts"), list.iter().filter(|f| !f.mono).filter(matches).collect())]
            } else {
                vec![("", list.iter().filter(matches).collect())]
            };
            for (title, fams) in groups {
                if fams.is_empty() {
                    continue;
                }
                if !title.is_empty() {
                    ui.add_space(4.0);
                    ui.label(egui::RichText::new(title).small().color(theme::TEXT_DIM()));
                }
                for f in fams {
                    let on = current.as_ref().is_some_and(|c| c.family == f.name);
                    if ui.selectable_label(on, &f.name).clicked() {
                        picked = Some(Some(f.choice.clone()));
                    }
                }
            }
        });
    match picked {
        Some(p) => {
            ui.data_mut(|d| d.remove::<String>(filter_id));
            egui::Popup::close_all(ui.ctx());
            *current = p;
            true
        }
        None => false,
    }
}

/// A clickable preview card for a theme.
fn theme_card(ui: &mut egui::Ui, p: &theme::Palette, selected: bool) -> egui::Response {
    let size = egui::vec2(122.0, 96.0);
    let (rect, resp) = ui.allocate_exact_size(size, egui::Sense::click());
    let painter = ui.painter();
    let preview = egui::Rect::from_min_size(rect.min, egui::vec2(size.x, 70.0));
    painter.rect_filled(preview, 6.0, p.bg);
    // a sidebar strip, two text lines, a diff line pair and an accent dot
    let side = egui::Rect::from_min_size(preview.min, egui::vec2(30.0, preview.height()));
    painter.rect_filled(side, egui::CornerRadius { nw: 6, sw: 6, ne: 0, se: 0 }, p.bg_dark);
    let line = |y: f32, w: f32, _c: egui::Color32| egui::Rect::from_min_size(preview.min + egui::vec2(38.0, y), egui::vec2(w, 4.0));
    painter.rect_filled(line(10.0, 60.0, p.text), 2.0, p.text);
    painter.rect_filled(line(19.0, 42.0, p.text_dim), 2.0, p.text_dim);
    let diff = |y: f32, _bg: egui::Color32| egui::Rect::from_min_size(preview.min + egui::vec2(34.0, y), egui::vec2(size.x - 40.0, 9.0));
    painter.rect_filled(diff(32.0, p.removed_bg), 1.0, p.removed_bg);
    painter.rect_filled(diff(43.0, p.added_bg), 1.0, p.added_bg);
    painter.rect_filled(line(34.5, 34.0, p.removed), 2.0, p.removed);
    painter.rect_filled(line(45.5, 48.0, p.added), 2.0, p.added);
    for (i, k) in [0u16, 1, 2].into_iter().enumerate() {
        painter.circle_filled(side.left_top() + egui::vec2(15.0, 14.0 + i as f32 * 14.0), 3.5, p.lanes[k as usize]);
    }
    painter.circle_filled(preview.right_bottom() + egui::vec2(-10.0, -9.0), 4.0, p.accent);
    let border = if selected { egui::Stroke::new(2.0, theme::ACCENT()) } else if resp.hovered() { egui::Stroke::new(1.0, theme::TEXT_DIM()) } else { egui::Stroke::new(1.0, theme::HOVER()) };
    painter.rect_stroke(preview, 6.0, border, egui::StrokeKind::Outside);
    let name = if selected { egui::RichText::new(p.name).strong() } else { egui::RichText::new(p.name) };
    let galley = painter.layout_no_wrap(name.text().to_string(), egui::TextStyle::Small.resolve(ui.style()), if selected { theme::TEXT() } else { theme::TEXT_DIM() });
    painter.galley(egui::pos2(rect.left() + 2.0, preview.bottom() + 7.0), galley, theme::TEXT());
    resp
}

pub enum Dialog {
    Confirm { msg: String, action: Action },
    NewBranch { name: String, start: Option<String>, switch: bool },
    LinkTask { branch: String, key: String },
    RenameBranch { old: String, new: String },
    Reattach { from: NoteTarget, to_commit: bool, value: String },
    Stash { opts: margin_core::git::StashOptions, mode: StashMode, picked: Vec<String>, focus: bool },
    StashBranch { stash: String, name: String },
    /// Branch cleanup: exactly what will be deleted, before it is.
    /// (each branch: name, nothing lost, why; the remote branches that go too)
    /// (and the worktree folders removed: path, ignored files lost for good, open as a tab)
    CleanupConfirm { base: String, items: Vec<(String, bool, String)>, remote: Vec<String>, worktrees: Vec<(PathBuf, Vec<String>, bool)>, delete_remote: bool },
    /// Fix up: the commits to fold the staged changes into (None while loading).
    Fixup { targets: Option<Result<Vec<margin_core::rebase::FixupTarget>, String>>, staged: usize },
}

#[derive(Clone, Copy, PartialEq)]
pub enum StashMode {
    All,
    Staged,
    Files,
}

pub struct RepoView {
    pub repo: Repo,
    pub notes: NoteStore,
    pub snap: Option<Box<Snapshot>>,
    pub graph: Vec<GraphRow>,
    pub row_of: HashMap<String, usize>,
    pub sel: Sel,
    pub work_diff: DiffView,
    pub commit_detail: Option<CommitDetail>,
    /// Branches containing the selected commit (commit details).
    pub commit_branches: Vec<String>,
    pub commit_diff: DiffView,
    pub generation: u64,
    pub commit_msg: String,
    /// Focus the commit message box on the next frame (Repository → Commit…).
    pub focus_commit_msg: bool,
    pub amend: bool,
    pub filter: String,
    /// Search autocomplete: highlighted entry, and dropdown closed with Esc.
    pub search_sel: usize,
    pub search_hidden: bool,
    pub filtered: Option<(String, Vec<usize>)>,
    /// `code:` searches: text → the commits changing it (git log -G); asked ones.
    pub code_hits: HashMap<String, Result<std::collections::HashSet<String>, String>>,
    pub code_asked: std::collections::HashSet<String>,
    /// Existing notes → first line (title).
    pub note_index: HashMap<NoteTarget, String>,
    /// Commit id → local branches pointing at it (current branch first).
    pub tips: HashMap<String, Vec<String>>,
    /// Task keys shown on each history row: a key appears only on its latest
    /// (topmost) commit, so a ticket spanning many commits shows once.
    pub row_tasks: HashMap<String, Vec<String>>,
    /// The same for the commits matching the history search.
    pub filtered_tasks: HashMap<String, Vec<String>>,
    pub github: Option<Arc<GitHub>>,
    pub github_error: Option<String>,
    /// Local branch → its latest PR.
    pub prs: HashMap<String, PrSummary>,
    pub pr_detail: HashMap<String, Result<PrDetail, String>>,
    /// Review mode, when it's open (it takes over the history and details).
    pub review: Option<crate::review::Review>,
    /// The conflict editor, when open (in place of the history, like review mode).
    pub conflicts: Option<crate::conflicts::Conflicts>,
    /// An interactive rebase being planned (in place of the history).
    pub rebase: Option<crate::rebase::Plan>,
    /// Insights, when open (in place of the history, like review mode).
    pub insights: Option<crate::insights::Insights>,
    insights_gen: u64,
    /// Branch cleanup, when open (in place of the history).
    pub cleanup: Option<crate::cleanup::Cleanup>,
    cleanup_gen: u64,
    /// Git operations that can be undone (newest last), and undone ones that can be redone.
    pub undo: Vec<margin_core::undo::UndoPoint>,
    pub redo: Vec<margin_core::undo::UndoPoint>,
    /// The file view, when open (in place of the history, like Insights).
    pub file_view: Option<crate::file_view::FileView>,
    file_view_gen: u64,
    /// A git step failed: open the conflict editor if it left conflicts.
    conflict_check: bool,
    review_gen: u64,
    /// Open pull requests of this repository, once loaded.
    pub open_prs: Option<Result<Vec<margin_core::github::PrListItem>, String>>,
    pub pr_requested: std::collections::HashSet<String>,
    pub prs_fetched_at: Option<f64>,
    /// Notes whose commit/branch is gone (see margin_core::detached).
    pub detached: Vec<margin_core::detached::DetachedNote>,
    /// Signature of refs + notes at the last detached scan.
    pub detached_sig: u64,
    /// Note opened explicitly (detached notes), shown in its own tab.
    pub pinned_note: Option<NoteTarget>,
    /// Automatic re-attachments that can still be undone (newest first).
    pub reattached: Vec<margin_core::journal::ReattachEntry>,
    pub notes_stamp: u64,
    /// Set by the watcher thread when the notes dir changes.
    pub notes_watch: Arc<AtomicBool>,
    pub editor: NoteEditor,
    pub focus_branch: Option<String>,
    pub focus_task: Option<String>,
    /// Text in the sidebar's filter box (branches, remotes, tags).
    pub sidebar_filter: String,
    pub scroll_to_row: Option<usize>,
    /// History viewport (scroll offset, height) from the last frame.
    pub list_view: (f32, f32),
    pub loading: bool,
    pub limit: usize,
    /// Selection history for the toolbar's back/forward (like a browser).
    pub history: Vec<Sel>,
    /// Branches hidden from the history graph (per repository, view.json).
    pub graph_filter: margin_core::history::HistoryFilter,
    pub hist_pos: usize,
    /// Set while navigating back/forward so the move isn't recorded again.
    pub navigating: bool,
    pub opened_at: std::time::Instant,
    /// CI notifications: this repository's Actions runs as last seen, the
    /// last look, and whether one is under way.
    pub ci: margin_core::ci::CiWatch,
    pub ci_polled: Option<std::time::Instant>,
    pub ci_polling: bool,
    /// Last successful fetch (manual, pull, or automatic).
    pub last_fetch: Option<std::time::Instant>,
    pub auto_fetching: bool,
    /// Background work finished for this tab while it was hidden: refresh on activation.
    pub stale: bool,
    /// Loaded once (GitHub connection, notes watcher) on first activation.
    pub activated: bool,
    /// GitHub connection attempted (reset when the accounts change).
    pub github_checked: bool,
    /// `origin` looks like a GitHub remote (computed once).
    pub looks_github: bool,
    /// Where this repository's tasks come from (Repository settings), and what
    /// its task keys look like.
    pub task_source: margin_core::config::TaskSource,
    pub task_style: margin_core::tasks::KeyStyle,
    /// Identity of this repo across computers (notes sync).
    pub repo_id: String,
    /// Notes sync state for this repo (set by MarginApp::apply_sync).
    pub sync_state: margin_core::sync::RepoSync,
    /// Shared with the watcher thread, which does the mirroring.
    pub sync: Arc<std::sync::Mutex<SyncShared>>,
}

/// Notes-sync state shared between the UI and a tab's watcher thread.
#[derive(Default)]
pub struct SyncShared {
    /// Cloud-side folder to mirror with, when sync is active.
    pub remote: Option<PathBuf>,
    /// Last pass: when and what happened.
    pub last: Option<(std::time::Instant, Result<margin_core::sync::Report, String>)>,
    /// Run a pass on the next tick even if nothing changed.
    pub force: bool,
}

impl RepoView {
    fn new(repo: Repo, notes: NoteStore) -> RepoView {
        let looks_github = repo.remote_url("origin").is_some_and(|u| u.to_lowercase().contains("github"));
        let repo_id = margin_core::sync::repo_id(&repo);
        let graph_filter = margin_core::history::load(&repo);
        let mut rv = RepoView {
            graph_filter,
            repo,
            notes,
            snap: None,
            graph: vec![],
            row_of: HashMap::new(),
            sel: Sel::Working,
            work_diff: DiffView::default(),
            commit_detail: None,
            commit_branches: vec![],
            commit_diff: DiffView::default(),
            generation: 0,
            commit_msg: String::new(),
            focus_commit_msg: false,
            amend: false,
            filter: String::new(),
            search_sel: 0,
            search_hidden: false,
            filtered: None,
            code_hits: HashMap::new(),
            code_asked: Default::default(),
            note_index: HashMap::new(),
            tips: HashMap::new(),
            row_tasks: HashMap::new(),
            filtered_tasks: HashMap::new(),
            github: None,
            github_error: None,
            prs: HashMap::new(),
            pr_detail: HashMap::new(),
            review: None,
            conflicts: None,
            rebase: None,
            insights: None,
            insights_gen: 0,
            cleanup: None,
            cleanup_gen: 0,
            undo: vec![],
            redo: vec![],
            file_view: None,
            file_view_gen: 0,
            // a repository opened in the middle of a conflicted merge: show the editor
            conflict_check: true,
            review_gen: 0,
            open_prs: None,
            pr_requested: Default::default(),
            prs_fetched_at: None,
            detached: vec![],
            detached_sig: 0,
            pinned_note: None,
            reattached: vec![],
            notes_stamp: 0,
            notes_watch: Arc::new(AtomicBool::new(false)),
            editor: NoteEditor::default(),
            focus_branch: None,
            focus_task: None,
            sidebar_filter: String::new(),
            scroll_to_row: None,
            list_view: (0.0, 0.0),
            loading: true,
            limit: PAGE,
            history: vec![Sel::Working],
            hist_pos: 0,
            navigating: false,
            opened_at: std::time::Instant::now(),
            ci: Default::default(),
            ci_polled: None,
            ci_polling: false,
            last_fetch: None,
            auto_fetching: false,
            stale: true,
            activated: false,
            github_checked: false,
            looks_github: false,
            task_source: Default::default(),
            task_style: Default::default(),
            repo_id: String::new(),
            sync_state: margin_core::sync::RepoSync::Off,
            sync: Default::default(),
        };
        rv.looks_github = looks_github;
        rv.repo_id = repo_id;
        rv
    }

    pub fn current_branch(&self) -> Option<&str> {
        self.snap.as_ref()?.status.branch.as_deref()
    }
    /// The branch whose note/PR the panel shows: an explicitly focused branch,
    /// else the branch whose *tip* is the selected commit, else HEAD's branch.
    /// Because branch notes are keyed by name, they stay on the branch tip
    /// through rebase / amend / new commits.
    pub fn note_branch(&self) -> Option<String> {
        if let Some(b) = &self.focus_branch {
            return Some(b.clone());
        }
        if let Sel::Commit(id) = &self.sel {
            if let Some(b) = self.tips.get(id).and_then(|v| v.first()) {
                return Some(b.clone());
            }
        }
        self.current_branch().map(String::from)
    }
    pub fn note_title(&self, t: &NoteTarget) -> Option<&str> {
        self.note_index.get(t).map(String::as_str)
    }
    /// The task linked to the note's branch.
    pub fn note_task(&self) -> Option<String> {
        let b = self.note_branch()?;
        self.notes.task_for_branch_in(&b, self.task_style)
    }
    pub fn has_note(&self, t: &NoteTarget) -> bool {
        self.note_index.contains_key(t)
    }
    pub fn change(&self, path: &str) -> Option<&FileChange> {
        self.snap.as_ref()?.status.files.iter().find(|f| f.path == path)
    }
}

/// Recently opened directories kept (File → Open Recent, the + menu).
pub const RECENT_REPOS: usize = 10;

/// `/Users/me/src` → `~/src` for display.
/// A tab's status for All repositories, with its number of local branches
/// and of worktrees (the main one included; bare ones left out).
fn overview_status(repo: &Repo) -> Result<(margin_core::git::Status, usize, usize), String> {
    let st = repo.status().map_err(|e| e.0)?;
    let branches = repo.run(&["for-each-ref", "--format=%(refname)", "refs/heads"]).map_or(0, |o| o.lines().count());
    let worktrees = repo.worktrees().map_or(1, |w| w.iter().filter(|w| !w.bare).count().max(1));
    Ok((st, branches, worktrees))
}

/// How an operation is undone, if it can be: commits go back to the staging
/// area, branch moves back with `reset --keep`. Operations that only change
/// files or the remote (staging, discard, stash push / apply / pop, fetch,
/// push) and worktree changes aren't undone this way.
fn undo_mode(label: &str) -> Option<UndoMode> {
    match label {
        "Commit" => Some(UndoMode::Soft),
        "Stage" | "Unstage" | "Hunk" | "Discard" | "Fetch" | "Push" | "Stash" | "Stash apply" | "Stash pop" => None,
        l if l.to_lowercase().contains("worktree") => None,
        _ => Some(UndoMode::Keep),
    }
}

/// Remember an operation for undo (a new one clears what could be redone).
fn push_undo(rv: &mut RepoView, p: UndoPoint) {
    rv.redo.clear();
    rv.undo.push(p);
    if rv.undo.len() > 50 {
        rv.undo.remove(0);
    }
}

/// A shortcut as this OS writes it.
fn keys(mac: &'static str, other: &'static str) -> &'static str {
    if cfg!(target_os = "macos") { mac } else { other }
}

pub fn tilde(p: &std::path::Path) -> String {
    let s = p.display().to_string();
    match margin_core::platform::home_dir().map(|h| h.display().to_string()) {
        Some(h) if !h.is_empty() && s.starts_with(&h) => format!("~{}", &s[h.len()..]),
        _ => s,
    }
}

pub struct MarginApp {
    pub cfg: Config,
    pub state: State,
    pub settings: margin_core::config::Settings,
    /// Typed sync folder path (non-macOS; macOS uses the folder picker).
    #[cfg_attr(target_os = "macos", allow(dead_code))]
    pub sync_folder_input: String,
    pub show_settings: bool,
    /// Repository settings (repo menu → Repository settings…) is open.
    pub show_repo_settings: bool,
    /// Settings → Accounts: tokens being typed (not saved until Save), the
    /// GitHub host, and Test results (None while testing).
    acct_gh_token: String,
    acct_gh_host: String,
    acct_jira_token: String,
    /// Jira fields being edited (from the saved ones; kept until Save).
    acct_jira: Option<margin_core::config::JiraConfig>,
    acct_test: HashMap<&'static str, Option<Result<String, String>>>,
    pub settings_tab: SettingsTab,
    pub jobs: Jobs,
    /// The active tab. Other open repositories live in `others`; the visual
    /// order is others[..active_pos] + rv + others[active_pos..].
    pub rv: Option<RepoView>,
    pub others: Vec<RepoView>,
    pub active_pos: usize,
    pub tasks: Option<Arc<dyn TaskProvider>>,
    pub task_cache: HashMap<String, Result<Task, String>>,
    pub my_tasks: Option<Result<Vec<Task>, String>>,
    pub status_line: Option<(String, bool)>,
    pub busy: Option<String>,
    pub dialog: Option<Dialog>,
    pub open_path: String,
    pub was_focused: bool,
    pub author: String,
    pub pending_copy: Option<String>,
    /// Journal ids the toolbar "Undo" button reverts (last auto re-attach).
    pub status_undo: Vec<String>,
    /// What the last run crashed with (Settings → Logs offers to report it).
    last_crash: Option<String>,
    /// Settings → Logs: the log's recent warnings and errors (read when the
    /// tab opens, and on Refresh).
    log_recent: Option<Vec<String>>,
    /// The status line offers Undo (false) or Redo (true) for the last git operation.
    pub status_git: Option<bool>,
    /// Who's signed in on each GitHub host (for CI notifications: your runs).
    ci_logins: HashMap<String, String>,
    /// All repositories: open, its filter and sort, each tab's status as
    /// read when it opened, and the tabs being read or fetched.
    pub overview: bool,
    overview_state: crate::overview::State,
    ov_status: HashMap<PathBuf, margin_core::git::Status>,
    /// (local branches, worktrees) per tab, read with its status.
    ov_counts: HashMap<PathBuf, (usize, usize)>,
    ov_busy: std::collections::HashSet<PathBuf>,
    pub palette: Option<crate::palette::Palette>,
    /// Focus the commit search box on the next frame (Edit → Find Commits).
    pub focus_search: bool,
    /// The pointer was over a diff last frame (⌘F finds in it).
    diff_hovered: bool,
    /// People to suggest for @mentions in comment boxes.
    mentions: crate::mention::Shared,
    /// Diff focus mode: the details/diff column takes the whole window.
    pub focus_diff: bool,
    menu: crate::menu_bar::MenuBar,
    /// Folders sent by `margin <dir>` from a terminal (see cli.rs).
    cli_rx: Option<std::sync::mpsc::Receiver<PathBuf>>,
    /// Where updating Margin itself stands (see core::update).
    update: UpdateState,
    /// The installer for a downloaded update has been started.
    update_scheduled: bool,
    /// Since when the window has been in the background (for restarting
    /// into a downloaded update while nobody is using Margin).
    unfocused_since: Option<std::time::Instant>,
    /// Window or panel sizes changed and aren't in state.json yet (when).
    layout_changed: Option<std::time::Instant>,
    /// The restored window position was checked against the monitor.
    window_checked: bool,
    /// An idle restart into the update was tried (once: if it fails, the
    /// error shows and Restart to update stays in the toolbar).
    idle_restart_tried: bool,
    ctx: egui::Context,
}

impl MarginApp {
    pub fn new(ctx: &egui::Context, repo: Option<PathBuf>) -> Self {
        let cfg = config::load_effective_config();
        let settings = config::load_settings();
        theme::set(settings.theme.as_deref());
        crate::i18n::set(settings.language.as_deref().and_then(crate::i18n::Lang::from_id).unwrap_or_else(crate::i18n::system));
        theme::apply(
            ctx,
            settings.ui_font_size.unwrap_or(DEFAULT_FONT).clamp(MIN_UI_FONT, MAX_UI_FONT),
            settings.font_size.or(cfg.font_size).unwrap_or(DEFAULT_FONT).clamp(MIN_FONT, MAX_FONT),
        );
        crate::fonts::apply(ctx, settings.ui_font.as_ref(), settings.code_font.as_ref());
        let tasks = tasks::provider_from_config(&cfg).map(Arc::from);
        let mut app = MarginApp {
            author: cfg.note_author.clone().unwrap_or_default(),
            state: config::load_state(),
            cfg: cfg.clone(),
            settings,
            settings_tab: SettingsTab::Appearance,
            sync_folder_input: String::new(),
            show_settings: false,
            show_repo_settings: false,
            acct_gh_token: String::new(),
            acct_gh_host: "github.com".into(),
            acct_jira_token: String::new(),
            acct_jira: None,
            acct_test: HashMap::new(),
            jobs: Jobs::new(ctx),
            rv: None,
            others: vec![],
            active_pos: 0,
            tasks,
            task_cache: HashMap::new(),
            my_tasks: None,
            status_line: None,
            busy: None,
            dialog: None,
            open_path: String::new(),
            was_focused: true,
            pending_copy: None,
            status_undo: vec![],
            last_crash: None,
            log_recent: None,
            status_git: None,
            ci_logins: HashMap::new(),
            overview: false,
            overview_state: Default::default(),
            ov_status: HashMap::new(),
            ov_counts: HashMap::new(),
            ov_busy: Default::default(),
            palette: None,
            focus_search: false,
            diff_hovered: false,
            mentions: Default::default(),
            focus_diff: false,
            menu: crate::menu_bar::MenuBar::new(ctx),
            cli_rx: crate::cli::listen(ctx),
            update: UpdateState::Idle,
            update_scheduled: false,
            unfocused_since: None,
            layout_changed: None,
            window_checked: false,
            idle_restart_tried: false,
            ctx: ctx.clone(),
        };
        crate::widgets::set_panel_sizes(ctx, crate::widgets::PanelSizes(app.state.panels.clone()));
        // the last run crashed: say so, with a way to report it
        margin_core::log::set_detailed(app.settings.log_detailed);
        if let Some(c) = margin_core::log::previous_crash() {
            app.status_line = Some((tr("Margin crashed last time. Settings → Logs can report it.").to_string(), true));
            app.last_crash = Some(c.to_string());
        }
        // Restore open tabs without loading them; only the active one loads.
        let saved = app.state.open_tabs.clone();
        let want = app.state.active_tab;
        for p in &saved {
            if let Ok(r) = Repo::open(p) {
                if app.tab_index_of(&r.workdir).is_none() {
                    if let Ok(n) = NoteStore::for_repo(&r) {
                        app.others.push(RepoView::new(r, n));
                    }
                }
            }
        }
        if !app.others.is_empty() {
            let i = want.min(app.others.len() - 1);
            app.rv = Some(app.others.remove(i));
            app.active_pos = i;
        }
        if let Some(p) = repo.filter(|p| Repo::open(p).is_ok()) {
            app.handle(Action::OpenRepo(p)); // switches if it's already a tab
        } else {
            app.activate();
        }
        app
    }

    fn err(&mut self, e: impl ToString) {
        let e = e.to_string();
        margin_core::log_warn!("shown: {}", margin_core::log::clip(&margin_core::log::redact(&e), 500));
        self.status_undo.clear();
        self.status_git = None;
        self.status_line = Some((e, true));
    }

    fn info(&mut self, s: impl ToString) {
        self.status_undo.clear();
        self.status_git = None;
        self.status_line = Some((s.to_string(), false));
    }

    pub fn refresh(&mut self) {
        let Some(rv) = &mut self.rv else { return };
        rv.loading = true;
        let repo = rv.repo.clone();
        let limit = rv.limit;
        let filter = rv.graph_filter.clone();
        self.jobs.spawn(move || {
            // status (slow in monorepos) runs while refs and the log load;
            // the log needs the refs to know which branches are shown.
            let r = std::thread::scope(|s| {
                let st = s.spawn(|| repo.status());
                let refs = repo.refs();
                let log = refs.as_ref().map_err(|e| e.clone()).and_then(|refs| margin_core::history::log(&repo, &filter, refs, limit, 0));
                let status = st.join().unwrap()?;
                let refs = refs?;
                let commits = log?;
                Ok::<_, margin_core::Error>(Box::new(Snapshot {
                    status,
                    commits,
                    refs,
                    stashes: repo.stashes().unwrap_or_default(),
                    pending_op: repo.pending_operation(),
                    limit,
                    worktrees: {
                        let canon = |p: &std::path::Path| margin_core::platform::canonical(p);
                        let here = canon(&repo.workdir);
                        repo.worktrees()
                            .unwrap_or_default()
                            .into_iter()
                            .filter(|w| !w.bare)
                            .map(|w| crate::jobs::WorktreeInfo { current: canon(&w.path) == here, wt: w })
                            .collect()
                    },
                }))
            });
            Msg::Refreshed { workdir: repo.workdir.clone(), result: r.map_err(|e| e.0) }
        });
    }

    fn load_work_diff(&mut self) {
        // Whole working directory: unstaged + untracked, staged, conflicts.
        let Some(rv) = &mut self.rv else { return };
        let Some(snap) = rv.snap.as_ref() else { return };
        let files = snap.status.files.clone();
        rv.generation += 1;
        rv.work_diff.loading = true;
        let generation = rv.generation;
        let repo = rv.repo.clone();
        let ignore_ws = self.state.diff_ignore_ws;
        self.jobs.spawn(move || {
            let r = (|| {
                let conflicted: Vec<String> = files.iter().filter(|f| f.conflicted).map(|f| f.path.clone()).collect();
                let (mut unstaged, t1) = diff::parse(&repo.worktree_diff(false, ignore_ws, &conflicted)?);
                // Untracked files (first 200; each read like `git diff --no-index`).
                let mut t3 = false;
                for (n, f) in files.iter().filter(|f| f.is_untracked()).enumerate() {
                    if n >= 200 {
                        t3 = true;
                        break;
                    }
                    if let Ok(t) = repo.file_diff_opts(f, false, false) {
                        unstaged.extend(diff::parse(&t).0);
                    }
                }
                unstaged.sort_by(|a, b| a.display_path().cmp(b.display_path()));
                let (staged, t2) = diff::parse(&repo.worktree_diff(true, ignore_ws, &conflicted)?);
                Ok::<_, margin_core::Error>(crate::diff_view::WorkDiff { unstaged, staged, conflicted, truncated: t1 || t2 || t3 })
            })();
            Msg::WorkDiff { workdir: repo.workdir.clone(), generation, result: r.map_err(|e| e.0) }
        });
    }

    fn load_commit(&mut self, id: String) {
        let Some(rv) = &mut self.rv else { return };
        let is_stash = rv.snap.as_ref().is_some_and(|s| s.stashes.iter().any(|st| st.id == id));
        rv.generation += 1;
        // Keep showing the previous commit until this one arrives (no blank
        // flash while moving through the history); the toolbar shows a spinner.
        rv.commit_diff.loading = true;
        let generation = rv.generation;
        let repo = rv.repo.clone();
        let ignore_ws = self.state.diff_ignore_ws;
        self.jobs.spawn(move || {
            let r = (|| {
                let d = repo.commit_detail(&id)?;
                // a stash: its changes against where it was made, untracked files too
                let patch = if is_stash { repo.stash_diff(&id, ignore_ws)? } else { repo.commit_diff_opts(&id, ignore_ws)? };
                let (files, trunc) = diff::parse(&patch);
                let branches = repo.branches_containing(&id).unwrap_or_default();
                Ok::<_, margin_core::Error>((d, files, trunc, branches))
            })();
            Msg::CommitLoaded { workdir: repo.workdir.clone(), generation, result: r.map_err(|e| e.0) }
        });
    }

    /// ⌘F: find in the diff under the pointer, else focus the commit search.
    fn find(&mut self, ctx: &egui::Context) {
        if self.diff_hovered {
            ctx.data_mut(|d| d.insert_temp(egui::Id::unique(crate::diff_view::FIND_REQUEST), true));
            ctx.request_repaint();
        } else {
            self.focus_search = true;
        }
    }

    fn op(&mut self, label: &str, f: impl FnOnce(&Repo) -> margin_core::Result<String> + Send + 'static) {
        self.op_undo(label, undo_mode(label), f)
    }

    /// Run a git operation; with `undo`, remember what it changed in the
    /// local refs so it can be undone that way (see `core::undo`).
    fn op_undo(&mut self, label: &str, undo: Option<UndoMode>, f: impl FnOnce(&Repo) -> margin_core::Result<String> + Send + 'static) {
        let Some(rv) = &self.rv else { return };
        if let Some(b) = &self.busy {
            self.err(tf!("Busy: {b}…", b = crate::i18n::tr_dyn(b)));
            return;
        }
        self.busy = Some(label.to_string());
        let repo = rv.repo.clone();
        let label = label.to_string();
        self.jobs.spawn(move || {
            let before = undo.and_then(|_| repo.ref_state().ok());
            let result = f(&repo).map_err(|e| e.0);
            // (an operation that stopped on conflicts is aborted, not undone)
            let point = match (before, undo) {
                (Some(before), Some(mode)) if result.is_ok() && repo.pending_operation().is_none() => {
                    repo.ref_state().ok().and_then(|after| UndoPoint::new(&label, before, after, mode)).map(Box::new)
                }
                _ => None,
            };
            Msg::OpDone { workdir: repo.workdir.clone(), result, label, refresh: true, undo: point }
        });
    }

    /// Load PR details for the branches containing the selected commit (their
    /// review threads may sit on it).
    fn request_pr_threads(&mut self) {
        let Some(rv) = &self.rv else { return };
        if !matches!(rv.sel, Sel::Commit(_)) {
            return;
        }
        let want: Vec<String> = rv.commit_branches.iter().filter(|b| rv.prs.contains_key(*b) && !rv.pr_requested.contains(*b)).cloned().collect();
        for b in want {
            self.handle(Action::FetchPrDetail(b));
        }
    }

    /// Review threads to show in the selected commit's diff: threads written
    /// on this commit (at their original line), and, on the PR's latest
    /// commit, the open threads at their current line.
    fn update_threads(&mut self) {
        let Some(rv) = &mut self.rv else { return };
        let Sel::Commit(id) = rv.sel.clone() else { return };
        let mut out: Vec<crate::diff_view::InlineThread> = vec![];
        for b in &rv.commit_branches {
            let Some(Ok(d)) = rv.pr_detail.get(b) else { continue };
            let head = d.summary.head_oid.as_deref() == Some(id.as_str());
            for t in &d.threads {
                let line = if t.original_commit == id {
                    t.original_line
                } else if head && !t.outdated {
                    t.line
                } else {
                    None
                };
                let Some(line) = line else { continue };
                let it = crate::diff_view::InlineThread {
                    path: t.path.clone(),
                    line,
                    old_side: t.old_side,
                    resolved: t.resolved,
                    outdated: t.outdated && t.original_commit != id,
                    id: t.id.clone(),
                    branch: b.clone(),
                    pr: d.summary.number,
                    comments: t.comments.iter().map(|c| (c.author.clone(), crate::emoji::render(&c.body).into_owned(), c.created_at.chars().take(10).collect(), c.url.clone())).collect(),
                };
                if !out.contains(&it) {
                    out.push(it);
                }
            }
        }
        rv.commit_diff.set_threads(out);
        // New comments go to the (first) open PR containing this commit.
        let target = rv.commit_branches.iter().find_map(|b| match rv.pr_detail.get(b) {
            Some(Ok(d)) if d.summary.state == "OPEN" && !d.id.is_empty() => Some((b.clone(), d.summary.number)),
            _ => None,
        });
        rv.commit_diff.set_comment_target(target);
    }

    /// Run a review-thread mutation in the background (see `Msg::ThreadOp`).
    fn thread_op(&mut self, id: String, branch: String, what: &'static str, f: impl FnOnce(&margin_core::github::GitHub, &str) -> margin_core::Result<()> + Send + 'static) {
        let Some(rv) = &mut self.rv else { return };
        let Some(gh) = rv.github.clone() else {
            rv.commit_diff.thread_done(&id, false);
            self.err(tr("GitHub isn't connected"));
            return;
        };
        let workdir = rv.repo.workdir.clone();
        self.jobs.spawn(move || {
            let result = f(&gh, &id).map_err(|e| e.0);
            Msg::ThreadOp { workdir, branch, thread: id, what, result }
        });
    }

    fn save_note(&mut self) {
        if let Some(rv) = &mut self.rv {
            rv.editor.save(&rv.notes);
            self.reload_notes_index();
        }
    }

    /// A menu bar command (see `menu_bar`).
    fn menu_cmd(&mut self, cmd: crate::menu_bar::Cmd, ctx: &egui::Context) {
        use crate::menu_bar::Cmd;
        // The menu takes ⌘C/⌘V/⌘Z… before egui sees the key, so hand the
        // focused widget the event it would have got.
        let key = |key: egui::Key, shift: bool| egui::Event::Key {
            key,
            physical_key: None,
            pressed: true,
            repeat: false,
            modifiers: egui::Modifiers { shift, ..egui::Modifiers::COMMAND },
        };
        let inject = |e: egui::Event| ctx.input_mut(|i| i.events.push(e));
        let workdir = self.rv.as_ref().map(|rv| rv.repo.workdir.clone());
        let a = match cmd {
            Cmd::Settings => Action::OpenSettings,
            Cmd::InstallCli => Action::InstallCli,
            Cmd::CheckUpdates => Action::CheckUpdate { manual: true },
            Cmd::ToggleView(id) => Action::ToggleView(id.to_string()),
            Cmd::OpenFolder => Action::OpenFolderDialog,
            Cmd::OpenRecent(p) => Action::OpenRepo(PathBuf::from(p)),
            Cmd::SaveNote => return self.save_note(),
            Cmd::CloseTab => Action::CloseRepo,
            Cmd::Reveal | Cmd::Terminal => match workdir {
                Some(path) => Action::OpenPath { path, terminal: cmd == Cmd::Terminal },
                None => return,
            },
            Cmd::Undo => return inject(key(egui::Key::Z, false)),
            Cmd::Redo => return inject(key(egui::Key::Z, true)),
            Cmd::SelectAll => return inject(key(egui::Key::A, false)),
            Cmd::Cut => return inject(egui::Event::Cut),
            Cmd::Copy => return inject(egui::Event::Copy),
            Cmd::Paste => {
                #[cfg(target_os = "macos")]
                if let Ok(text) = arboard::Clipboard::new().and_then(|mut c| c.get_text()) {
                    inject(egui::Event::Paste(text));
                }
                return;
            }
            Cmd::FindCommits => {
                self.find(ctx);
                return;
            }
            Cmd::Fetch => Action::Fetch,
            Cmd::Pull => Action::Pull,
            Cmd::Push => Action::Push { force: false },
            Cmd::Commit => {
                if let Some(rv) = &mut self.rv {
                    rv.focus_commit_msg = true;
                }
                Action::Select(Sel::Working)
            }
            Cmd::Stash => Action::StashDialog { paths: vec![] },
            Cmd::NewBranch => Action::NewBranchDialog { start: None, name: String::new() },
            Cmd::Palette(key) => Action::RunPaletteCommand(key.to_string()),
            Cmd::Refresh => return self.refresh(),
            Cmd::CommandPalette => {
                if self.palette.take().is_none() {
                    self.handle(Action::OpenPalette);
                }
                return;
            }
            Cmd::Back => Action::NavBack,
            Cmd::Forward => Action::NavForward,
            Cmd::WorkingDirectory => Action::Select(Sel::Working),
            Cmd::FocusDiff => Action::ToggleFocusDiff,
            Cmd::Overview if self.rv.is_some() => Action::ToggleOverview,
            Cmd::Overview => return,
            Cmd::NextTab => Action::NextTab,
            Cmd::PrevTab => Action::PrevTab,
            Cmd::Help => Action::OpenUrl(HELP_URL.into()),
        };
        self.handle(a);
    }

    /// Point every open tab's watcher at its cloud folder (or stop syncing).
    fn apply_sync(&mut self) {
        for t in self.rv.iter_mut().chain(self.others.iter_mut()) {
            let st = margin_core::sync::status_for(&t.repo_id, &self.settings);
            let remote = match &st {
                margin_core::sync::RepoSync::Active { remote } => Some(remote.clone()),
                _ => None,
            };
            let mut g = t.sync.lock().unwrap();
            if g.remote != remote {
                g.force = remote.is_some();
                g.remote = remote;
            }
            drop(g);
            t.sync_state = st;
        }
    }

    pub fn tab_count(&self) -> usize {
        self.others.len() + self.rv.is_some() as usize
    }

    /// Open tabs in visual order: (workdir, name, active).
    pub fn tabs(&self) -> Vec<(PathBuf, String, bool)> {
        let mut v: Vec<(PathBuf, String, bool)> = self.others.iter().map(|t| (t.repo.workdir.clone(), t.repo.name(), false)).collect();
        if let Some(rv) = &self.rv {
            v.insert(self.active_pos.min(v.len()), (rv.repo.workdir.clone(), rv.repo.name(), true));
        }
        v
    }

    /// Set each open repository's task source from Settings (and redo its
    /// task labels when the kind of key changed).
    pub fn apply_task_sources(&mut self) {
        let settings = &self.settings;
        for rv in self.rv.iter_mut().chain(self.others.iter_mut()) {
            use margin_core::config::TaskSource;
            use margin_core::tasks::KeyStyle;
            let src = settings.repo_tasks.get(&rv.repo_id).cloned().unwrap_or_default();
            let style = match src {
                TaskSource::Off => KeyStyle::Off,
                TaskSource::Github => KeyStyle::Github,
                _ => KeyStyle::Tracker,
            };
            let changed = style != rv.task_style;
            rv.task_source = src;
            rv.task_style = style;
            if changed && let Some(snap) = &rv.snap {
                rv.row_tasks = crate::commit_list::task_rows(snap.commits.iter(), &rv.tips, &rv.notes, style);
            }
        }
    }

    /// Whether `rv`'s tasks can be looked up (titles, status, my tasks).
    pub fn tasks_available(&self, rv: &RepoView) -> bool {
        use margin_core::config::TaskSource;
        match rv.task_source {
            TaskSource::Github => rv.github.is_some(),
            TaskSource::Off | TaskSource::Link { .. } => false,
            TaskSource::Jira | TaskSource::Default => self.tasks.is_some(),
        }
    }

    /// How the active repository's task keys link to their tickets.
    pub fn task_links(&self) -> TaskLinks {
        use margin_core::config::TaskSource;
        let Some(rv) = &self.rv else { return TaskLinks::default() };
        let github = || {
            rv.github.as_ref().map(|g| g.issue_url("")).or_else(|| {
                let r = margin_core::github::parse_remote(&rv.repo.remote_url("origin")?)?;
                Some(format!("https://{}/{}/{}/issues/", r.host, r.owner, r.name))
            })
        };
        let jira = || self.tasks.as_ref().map(|p| p.browse_url("{key}"));
        let global = || self.cfg.task_url_template.clone().or_else(|| self.settings.ticket_url.clone());
        match &rv.task_source {
            TaskSource::Off => TaskLinks::default(),
            TaskSource::Github => TaskLinks { github: github(), template: None },
            TaskSource::Link { url } => TaskLinks { github: None, template: Some(url.clone()) },
            TaskSource::Jira => TaskLinks { github: None, template: jira() },
            TaskSource::Default => TaskLinks { github: None, template: jira().or_else(global) },
        }
    }

    /// Recent directories that aren't open as a tab (newest first, ≤ 10).
    pub fn recent_closed(&self, tabs: &[(PathBuf, String, bool)]) -> Vec<String> {
        let open: Vec<String> = tabs.iter().map(|(p, _, _)| p.display().to_string()).collect();
        self.state.recent_repos.iter().filter(|r| !open.contains(r)).take(RECENT_REPOS).cloned().collect()
    }

    fn tab_index_of(&self, workdir: &std::path::Path) -> Option<usize> {
        self.tabs().iter().position(|(p, _, _)| p == workdir)
    }

    fn save_tabs(&mut self) {
        self.state.open_tabs = self.tabs().into_iter().map(|(p, _, _)| p.display().to_string()).collect();
        self.state.active_tab = self.active_pos;
        let _ = config::save_state(&self.state);
    }

    /// Make the active tab live: first-time setup (notes watcher, GitHub),
    /// then refresh if it was never loaded or changed while hidden.
    fn activate(&mut self) {
        self.apply_task_sources();
        // "My tasks" may come from this repository's GitHub issues
        self.my_tasks = None;
        let Some(rv) = &mut self.rv else { return };
        let first = !rv.activated;
        rv.activated = true;
        let stale = std::mem::replace(&mut rv.stale, false);
        if first {
            self.start_notes_watcher();
        }
        self.reload_notes_index();
        self.connect_github(); // no-op if already done
        self.apply_sync();
        if first || stale {
            self.refresh();
        }
        self.save_tabs();
    }

    /// A result for a tab that isn't visible: update that tab only.
    fn background_msg(&mut self, wd: PathBuf, m: Msg) {
        let idx = self.others.iter().position(|t| t.repo.workdir == wd);
        if let Msg::OpDone { label, result, .. } = &m {
            // Busy is app-wide (one git operation at a time).
            self.busy = None;
            let name = wd.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
            match result {
                Ok(_) => self.info(tf!("{name}: {label} done", name = name, label = crate::i18n::tr_dyn(&label))),
                Err(e) => self.err(tf!("{name}: {label} failed: {e}", name = name, label = crate::i18n::tr_dyn(&label), e = e)),
            }
        }
        if let Msg::CiRuns { workdir, login, result } = m {
            return self.on_ci_runs(workdir, login, result);
        }
        let tab = idx.map(|i| &mut self.others[i]);
        match m {
            Msg::OpDone { undo, .. } => {
                if let Some(t) = tab {
                    t.stale = true;
                    if let Some(p) = undo {
                        push_undo(t, *p);
                    }
                }
            }
            Msg::UndoDone { redo, point, result, .. } => {
                self.busy = None;
                if let Some(t) = tab {
                    t.stale = true;
                    let ok = result.is_ok();
                    if ok != redo { t.redo.push(*point) } else { t.undo.push(*point) }
                }
            }
            Msg::GithubReady { result, .. } => {
                if let Some(t) = tab {
                    match result {
                        Ok(gh) => t.github = gh,
                        Err(e) => t.github_error = Some(e),
                    }
                }
            }
            Msg::AutoFetched { .. } => {
                if let Some(t) = tab {
                    t.auto_fetching = false;
                    t.last_fetch = Some(std::time::Instant::now());
                    t.stale = true;
                }
            }
            _ => {
                if let Some(t) = tab {
                    t.loading = false;
                    t.stale = true;
                }
            }
        }
    }

    /// Poll the notes dir off the UI thread (1 Hz, a few stat calls) and wake
    /// the UI only when something changed — zero repaints while idle.
    /// The thread exits when the repo is closed (it holds the last Arc).
    fn start_notes_watcher(&mut self) {
        let Some(rv) = &self.rv else { return };
        let flag = rv.notes_watch.clone();
        let notes = rv.notes.clone();
        let shared = rv.sync.clone();
        let ctx = self.ctx.clone();
        let mut last = rv.notes_stamp;
        let mut last_remote = 0u64;
        let mut synced_last = last.wrapping_add(1); // force a first pass when sync is on
        std::thread::spawn(move || {
            while Arc::strong_count(&flag) > 1 {
                std::thread::sleep(std::time::Duration::from_secs(1));
                // Notes sync: mirror when either side changed (or on request).
                let (remote, force) = {
                    let mut g = shared.lock().unwrap();
                    (g.remote.clone(), std::mem::take(&mut g.force))
                };
                if let Some(remote) = remote {
                    let local_now = notes.stamp();
                    let remote_now = margin_core::sync::dir_stamp(&remote);
                    if force || local_now != synced_last || remote_now != last_remote {
                        let res = margin_core::sync::mirror(notes.root(), &remote).map_err(|e| e.0);
                        let notify = force || res.as_ref().map(|r| !r.is_empty()).unwrap_or(true);
                        shared.lock().unwrap().last = Some((std::time::Instant::now(), res));
                        if notify {
                            ctx.request_repaint();
                        }
                        synced_last = notes.stamp();
                        last_remote = margin_core::sync::dir_stamp(&remote);
                    }
                }
                let s = notes.stamp();
                if s != last {
                    last = s;
                    flag.store(true, Ordering::Relaxed);
                    ctx.request_repaint();
                }
            }
        });
    }

    pub fn reload_notes_index(&mut self) {
        if let Some(rv) = &mut self.rv {
            rv.note_index = rv.notes.list().map(|l| l.into_iter().map(|m| (m.target, m.title)).collect()).unwrap_or_default();
            rv.reattached = margin_core::journal::active(&rv.notes);
            rv.notes_stamp = rv.notes.stamp();
        }
    }

    pub fn handle(&mut self, a: Action) {
        use Action::*;
        match a {
            OpenRepo(p) => match Repo::open(&p) {
                Ok(repo) => {
                    // Already open in a tab? Just switch to it.
                    if let Some(i) = self.tab_index_of(&repo.workdir) {
                        // The active tab itself (e.g. `margin .` on the tab restored
                        // as active at startup): make sure it was set up.
                        if i == self.active_pos {
                            if self.rv.as_ref().is_some_and(|rv| !rv.activated) {
                                self.activate();
                            }
                            return;
                        }
                        return self.handle(SwitchTab(i));
                    }
                    let notes = match NoteStore::for_repo(&repo) {
                        Ok(n) => n,
                        Err(e) => return self.err(e),
                    };
                    if self.author.is_empty() {
                        self.author = repo.run(&["config", "user.name"]).map(|s| s.trim().to_string()).unwrap_or_else(|_| "me".into());
                    }
                    let path = repo.workdir.display().to_string();
                    self.state.recent_repos.retain(|r| r != &path);
                    self.state.recent_repos.insert(0, path);
                    self.state.recent_repos.truncate(RECENT_REPOS);
                    // New tab right after the current one.
                    if let Some(cur) = self.rv.take() {
                        self.others.insert(self.active_pos, cur);
                        self.active_pos += 1;
                    }
                    self.rv = Some(RepoView::new(repo, notes));
                    self.activate();
                }
                Err(e) => self.err(format!("{}: {e}", p.display())),
            },
            SwitchTab(i) => {
                self.overview = false;
                if i == self.active_pos || i >= self.tab_count() {
                    return;
                }
                if let Some(mut cur) = self.rv.take() {
                    cur.editor.save_if_dirty(&cur.notes);
                    self.others.insert(self.active_pos, cur);
                }
                self.rv = Some(self.others.remove(i));
                self.active_pos = i;
                self.status_line = None;
                self.status_undo.clear();
                self.palette = None;
                self.activate();
            }
            NextTab | PrevTab => {
                let n = self.tab_count();
                if n > 1 {
                    let i = if matches!(a, NextTab) { (self.active_pos + 1) % n } else { (self.active_pos + n - 1) % n };
                    self.handle(SwitchTab(i));
                }
            }
            MoveTab { from, to } => {
                let n = self.tab_count();
                if from == to || from >= n || to >= n {
                    return;
                }
                // visual order, with the active tab as a gap (`None`)
                let mut order: Vec<Option<RepoView>> = self.others.drain(..).map(Some).collect();
                if self.rv.is_some() {
                    order.insert(self.active_pos.min(order.len()), None);
                }
                let t = order.remove(from);
                order.insert(to, t);
                if let Some(p) = order.iter().position(Option::is_none) {
                    self.active_pos = p;
                }
                self.others = order.into_iter().flatten().collect();
                self.save_tabs();
            }
            CloseTab(i) => {
                if i == self.active_pos {
                    return self.handle(CloseRepo);
                }
                // others index: tabs before the active one keep their index, later ones shift by one
                let oi = if i < self.active_pos { i } else { i - 1 };
                if oi < self.others.len() {
                    let mut t = self.others.remove(oi);
                    t.editor.save_if_dirty(&t.notes);
                    if i < self.active_pos {
                        self.active_pos -= 1;
                    }
                    self.save_tabs();
                }
            }
            CloseRepo => {
                // Close the active tab and activate its neighbour (if any).
                if let Some(rv) = &mut self.rv {
                    rv.editor.save_if_dirty(&rv.notes);
                }
                self.rv = None;
                if !self.others.is_empty() {
                    let i = self.active_pos.min(self.others.len() - 1);
                    self.rv = Some(self.others.remove(i));
                    self.active_pos = i;
                    self.activate();
                } else {
                    self.active_pos = 0;
                    self.save_tabs();
                }
            }
            Refresh => self.refresh(),
            LoadMore => {
                if let Some(rv) = &mut self.rv {
                    rv.limit += PAGE;
                }
                self.refresh();
            }
            Select(sel) => {
                let Some(rv) = &mut self.rv else { return };
                if rv.sel == sel {
                    return;
                }
                rv.sel = sel.clone();
                if !rv.navigating {
                    // New selection: drop any "forward" entries, then record it.
                    rv.history.truncate(rv.hist_pos + 1);
                    rv.history.push(sel.clone());
                    if rv.history.len() > 200 {
                        rv.history.remove(0);
                    }
                    rv.hist_pos = rv.history.len() - 1;
                }
                rv.focus_task = None;
                rv.focus_branch = None;
                match sel {
                    Sel::Working => {
                        rv.editor.tab = crate::notes_panel::NoteTab::Branch;
                        self.load_work_diff();
                    }
                    Sel::Commit(id) => {
                        // A branch tip without its own commit note opens on the
                        // branch note — that's where the branch's notes "live".
                        let own = rv.has_note(&NoteTarget::Commit(id.clone()));
                        let tip_note = rv.tips.contains_key(&id)
                            && rv.note_branch().is_some_and(|b| rv.has_note(&NoteTarget::Branch(b)));
                        rv.editor.tab = if !own && tip_note {
                            crate::notes_panel::NoteTab::Branch
                        } else {
                            crate::notes_panel::NoteTab::Commit
                        };
                        self.load_commit(id);
                    }
                }
            }
            JumpTo(id) => {
                let Some(rv) = &mut self.rv else { return };
                if let Some(&row) = rv.row_of.get(&id) {
                    rv.scroll_to_row = Some(row + 1);
                    rv.filter.clear();
                }
                self.handle(Select(Sel::Commit(id)));
            }
            Stage(paths) => self.op("Stage", move |r| {
                r.stage(&paths.iter().map(String::as_str).collect::<Vec<_>>()).map(|_| String::new())
            }),
            Unstage(paths) => self.op("Unstage", move |r| {
                r.unstage(&paths.iter().map(String::as_str).collect::<Vec<_>>()).map(|_| String::new())
            }),
            Discard(paths) => {
                let Some(rv) = &self.rv else { return };
                let changes: Vec<FileChange> = paths.iter().filter_map(|p| rv.change(p).cloned()).collect();
                self.op("Discard", move |r| r.discard(&changes.iter().collect::<Vec<_>>()).map(|_| String::new()));
            }
            Hunk { file, hunk, op, staged_view, lines } => {
                let Some(rv) = &self.rv else { return };
                let Some(f) = rv.work_diff.files.get(file) else { return };
                // (unstaging and discarding apply the patch in reverse)
                let patch = if lines.is_empty() { f.hunk_patch(hunk) } else { f.lines_patch(hunk, &lines.into_iter().collect(), op != HunkOp::Stage) };
                let Some(patch) = patch else { return };
                let _ = staged_view;
                let label = match op {
                    HunkOp::Stage => tr("Stage"),
                    HunkOp::Unstage => tr("Unstage"),
                    HunkOp::Discard => tr("Discard"),
                };
                self.op(label, move |r| {
                    match op {
                        HunkOp::Stage => r.apply_patch(&patch, true, false),
                        HunkOp::Unstage => r.apply_patch(&patch, true, true),
                        HunkOp::Discard => r.apply_patch(&patch, false, true),
                    }
                    .map(|_| String::new())
                });
            }
            Commit => {
                let Some(rv) = &self.rv else { return };
                let msg = rv.commit_msg.trim().to_string();
                if msg.is_empty() {
                    return self.err(tr("Commit message is empty"));
                }
                let amend = rv.amend;
                self.op("Commit", move |r| r.commit(&msg, amend));
            }
            Checkout(b) => self.op("Checkout", move |r| r.checkout(&b).map(|_| String::new())),
            CheckoutRemote(b) => self.op("Checkout", move |r| r.checkout_remote(&b).map(|_| String::new())),
            CheckoutDetached(id) => self.op("Checkout", move |r| r.checkout_detached(&id).map(|_| String::new())),
            CreateBranch { name, start, switch } => self.op("Create branch", move |r| {
                r.create_branch(&name, start.as_deref(), switch).map(|_| String::new())
            }),
            DeleteBranch { name, force } => self.op("Delete branch", move |r| r.delete_branch(&name, force).map(|_| String::new())),
            Merge(b) => self.op("Merge", move |r| r.merge(&b)),
            CherryPick(id) => self.op("Cherry-pick", move |r| r.cherry_pick(&id)),
            Revert(id) => self.op("Revert", move |r| r.revert(&id)),
            Reset(id, mode) => {
                // undo puts the branch back the same way: soft and mixed keep
                // the files as they are, hard brings them back from the commit
                let undo = match mode {
                    ResetMode::Soft => UndoMode::Soft,
                    ResetMode::Mixed => UndoMode::Mixed,
                    ResetMode::Hard => UndoMode::Keep,
                };
                self.op_undo("Reset", Some(undo), move |r| r.reset(&id, mode).map(|_| String::new()))
            }
            ToggleOverview => {
                self.overview = !self.overview;
                if self.overview {
                    // read every tab's status again (cheap; background tabs may be stale)
                    let repos: Vec<Repo> = self.rv.iter().chain(self.others.iter()).map(|t| t.repo.clone()).collect();
                    for repo in repos {
                        self.ov_busy.insert(repo.workdir.clone());
                        self.jobs.spawn(move || Msg::OverviewStatus { path: repo.workdir.clone(), result: overview_status(&repo) });
                    }
                }
            }
            CloseOverview => self.overview = false,
            OverviewFetch(which) => {
                let repos: Vec<Repo> = self.rv.iter().chain(self.others.iter()).filter(|t| which.as_ref().is_none_or(|w| *w == t.repo.workdir) && !t.auto_fetching).map(|t| t.repo.clone()).collect();
                for repo in repos {
                    self.ov_busy.insert(repo.workdir.clone());
                    self.jobs.spawn(move || Msg::OverviewFetched { path: repo.workdir.clone(), result: repo.fetch().map_err(|e| e.0) });
                }
            }
            OverviewPull(path) => {
                if self.rv.as_ref().is_some_and(|rv| rv.repo.workdir == path) {
                    return self.handle(Pull);
                }
                let Some(repo) = self.others.iter().find(|t| t.repo.workdir == path).map(|t| t.repo.clone()) else { return };
                if let Some(b) = &self.busy {
                    return self.err(tf!("Busy: {b}…", b = crate::i18n::tr_dyn(b)));
                }
                self.busy = Some(tr("Pull").into());
                self.ov_busy.insert(path.clone());
                self.jobs.spawn(move || Msg::OpDone { workdir: repo.workdir.clone(), result: repo.pull().map_err(|e| e.0), label: "Pull".into(), refresh: true, undo: None });
            }
            OpenFixup => {
                let Some(rv) = &self.rv else { return };
                let staged = rv.snap.as_ref().map_or(0, |s| s.status.files.iter().filter(|f| f.is_staged()).count());
                if staged == 0 {
                    return self.info(tr("Stage the changes to fold in first"));
                }
                let repo = rv.repo.clone();
                self.dialog = Some(Dialog::Fixup { targets: None, staged });
                self.jobs.spawn(move || Msg::FixupTargets { workdir: repo.workdir.clone(), result: margin_core::rebase::fixup_targets(&repo, 30).map_err(|e| e.0) });
            }
            Fixup(id) => {
                // undone like a commit: the branch goes back and the folded
                // changes are staged again
                self.op_undo("Fix up", Some(UndoMode::Soft), move |r| r.fixup(&id).map(|_| tf!("folded the staged changes into {sha}", sha = &id[..8.min(id.len())])));
            }
            UndoGit | RedoGit => {
                let redo = matches!(a, RedoGit);
                let Some(rv) = &mut self.rv else { return };
                if let Some(b) = &self.busy {
                    return self.err(tf!("Busy: {b}…", b = crate::i18n::tr_dyn(b)));
                }
                let Some(point) = (if redo { rv.redo.pop() } else { rv.undo.pop() }) else {
                    return self.info(if redo { tr("Nothing to redo") } else { tr("No git operation to undo") });
                };
                self.busy = Some(if redo { tr("Redo") } else { tr("Undo") }.to_string());
                let repo = rv.repo.clone();
                self.jobs.spawn(move || {
                    // an undone commit's message comes back to the commit box
                    let message = (!redo && point.label == "Commit").then(|| repo.last_commit_message().ok()).flatten();
                    let result = if redo { repo.redo(&point) } else { repo.undo(&point) }.map_err(|e| e.0);
                    let message = message.filter(|_| result.is_ok());
                    Msg::UndoDone { workdir: repo.workdir.clone(), redo, point: Box::new(point), result, message }
                });
            }
            Fetch => {
                if self.rv.as_ref().is_some_and(|rv| rv.auto_fetching) {
                    return self.info(tr("Already fetching in the background…"));
                }
                self.op("Fetch", |r| r.fetch())
            }
            OpenSettings => self.show_settings = true,
            InstallCli => self.jobs.spawn(|| Msg::CliInstalled(crate::cli::install())),
            OpenReview { base, head, pr } => {
                let ws = self.state.diff_ignore_ws;
                let Some(rv) = &mut self.rv else { return };
                rv.review_gen += 1;
                let generation = rv.review_gen;
                let mut r = crate::review::Review::new(base.clone(), head.clone(), pr, &rv.repo.common_dir, generation);
                if let Some(old) = &rv.review
                    && old.pr == pr
                {
                    r.tab = old.tab; // (switching branches keeps the tab)
                }
                rv.review = Some(r);
                let (repo, gh, workdir) = (rv.repo.clone(), rv.github.clone(), rv.repo.workdir.clone());
                self.jobs.spawn(move || {
                    let result = crate::review::load(&repo, gh.as_deref(), base, head, pr, ws).map(Box::new).map_err(|e| e.0);
                    Msg::ReviewLoaded { workdir, generation, result }
                });
            }
            CloseReview => {
                if let Some(rv) = &mut self.rv {
                    rv.review = None;
                }
            }
            OpenConflicts(path) => {
                if let Some(rv) = &mut self.rv {
                    rv.review = None;
                    match &mut rv.conflicts {
                        Some(c) if path.is_some() => c.path = path,
                        Some(_) => {}
                        None => rv.conflicts = Some(crate::conflicts::Conflicts::new(path)),
                    }
                }
            }
            CloseConflicts => {
                if let Some(rv) = &mut self.rv {
                    rv.conflicts = None;
                }
            }
            OpenRebase(base) => {
                let Some(rv) = &mut self.rv else { return };
                if let Some(op) = rv.snap.as_ref().and_then(|s| s.pending_op) {
                    self.err(tf!("A {op} is in progress: finish or abort it first.", op = crate::i18n::tr_dyn(&op)));
                    return;
                }
                let base = match base {
                    Some(b) => Ok(b),
                    None => match rv.repo.default_base() {
                        Some(d) => rv.repo.run(&["merge-base", "HEAD", &d]).map(|s| s.trim().to_string()).map_err(|e| e.0),
                        None => Err(tr("No default branch to start from: right-click a commit in the history → Interactive rebase from here…").into()),
                    },
                };
                match base.and_then(|b| crate::rebase::Plan::new(&rv.repo, &b)) {
                    Ok(p) => {
                        rv.review = None;
                        rv.conflicts = None;
                        rv.rebase = Some(p);
                    }
                    Err(e) => self.err(tf!("Interactive rebase: {e}", e = e)),
                }
            }
            CloseRebase => {
                if let Some(rv) = &mut self.rv {
                    rv.rebase = None;
                }
            }
            OpenInsights => {
                let Some(rv) = &mut self.rv else { return };
                rv.review = None;
                rv.rebase = None;
                rv.file_view = None;
                if rv.insights.is_none() {
                    rv.insights_gen += 1;
                    rv.insights = Some(crate::insights::Insights::new(rv.insights_gen));
                    self.handle(LoadInsights);
                }
            }
            OpenCleanup => {
                let Some(rv) = &mut self.rv else { return };
                rv.review = None;
                rv.rebase = None;
                rv.insights = None;
                rv.file_view = None;
                self.overview = false;
                // compared with develop, else main / master, else the current branch
                let locals: Vec<String> = rv.snap.as_ref().map_or(vec![], |s| s.refs.iter().filter(|r| r.kind == margin_core::git::RefKind::Local).map(|r| r.name.clone()).collect());
                let base = ["develop", "main", "master"].into_iter().find(|b| locals.iter().any(|l| l == b)).map(str::to_string).or_else(|| rv.current_branch().map(str::to_string)).unwrap_or_else(|| "HEAD".into());
                rv.cleanup_gen += 1;
                rv.cleanup = Some(crate::cleanup::Cleanup::new(base.clone(), rv.cleanup_gen));
                self.handle(LoadCleanup(base));
            }
            CloseCleanup => {
                if let Some(rv) = &mut self.rv {
                    rv.cleanup = None;
                }
            }
            LoadCleanup(base) => {
                let Some(rv) = &mut self.rv else { return };
                let Some(cl) = rv.cleanup.as_mut() else { return };
                rv.cleanup_gen += 1;
                cl.generation = rv.cleanup_gen;
                cl.base = base.clone();
                cl.list = None;
                let (repo, generation) = (rv.repo.clone(), cl.generation);
                self.jobs.spawn(move || Msg::CleanupLoaded {
                    workdir: repo.workdir.clone(),
                    generation,
                    result: margin_core::cleanup::candidates(&repo, &base, crate::cleanup::STALE_DAYS, margin_core::time_now()).map_err(|e| e.0),
                    base,
                });
            }
            CleanupConfirm => {
                let Some(rv) = &self.rv else { return };
                let Some(cl) = &rv.cleanup else { return };
                let Some(Ok(list)) = &cl.list else { return };
                let picked: Vec<&margin_core::cleanup::Candidate> = list.iter().filter(|c| cl.selected.contains(&c.name)).collect();
                if picked.is_empty() {
                    return;
                }
                let items = picked
                    .iter()
                    .map(|c| {
                        let mut why = crate::cleanup::why(c, &cl.base);
                        if rv.has_note(&NoteTarget::Branch(c.name.clone())) {
                            why += tr(" Its note is kept (in Detached notes).");
                        }
                        (c.name.clone(), c.safe, why)
                    })
                    .collect();
                let remote: Vec<String> = if cl.remote { picked.iter().filter_map(|c| c.remote_branch.clone()).collect() } else { vec![] };
                let tabs: Vec<PathBuf> = self.tabs().into_iter().map(|t| margin_core::platform::canonical(&t.0)).collect();
                let worktrees = picked
                    .iter()
                    .filter_map(|c| c.worktree.as_ref())
                    .filter(|w| !w.missing)
                    .map(|w| (w.path.clone(), w.precious().into_iter().map(str::to_string).collect(), tabs.contains(&margin_core::platform::canonical(&w.path))))
                    .collect();
                self.dialog = Some(Dialog::CleanupConfirm { base: cl.base.clone(), items, remote, worktrees, delete_remote: cl.remote });
            }
            CleanupFocus(name) => {
                let Some(rv) = &mut self.rv else { return };
                let Some(cl) = rv.cleanup.as_mut() else { return };
                let Some(tip) = cl.list.as_ref().and_then(|l| l.as_ref().ok()).and_then(|l| l.iter().find(|c| c.name == name)).map(|c| c.tip.clone()) else { return };
                cl.focus = Some(name.clone());
                cl.preview = None;
                cl.commit = None;
                cl.diff.clear();
                let (repo, generation, base) = (rv.repo.clone(), cl.generation, cl.base.clone());
                self.jobs.spawn(move || Msg::CleanupPreview { workdir: repo.workdir.clone(), generation, result: margin_core::cleanup::preview(&repo, &base, &tip).map_err(|e| e.0), name });
            }
            CleanupCommit(sha) => {
                let ws = self.state.diff_ignore_ws;
                let Some(rv) = &mut self.rv else { return };
                let Some(cl) = rv.cleanup.as_mut() else { return };
                cl.commit = Some(sha.clone());
                cl.diff.clear();
                cl.diff.loading = true;
                let (repo, generation) = (rv.repo.clone(), cl.generation);
                self.jobs.spawn(move || {
                    let result = repo.commit_diff_opts(&sha, ws).map(|t| margin_core::diff::parse(&t)).map_err(|e| e.0);
                    Msg::CleanupCommitDiff { workdir: repo.workdir.clone(), generation, sha, result }
                });
            }
            CleanupDelete { base, names, remote } => {
                // a worktree about to be removed that's open as a tab: close the tab first
                let doomed: Vec<PathBuf> = self
                    .rv
                    .as_ref()
                    .and_then(|rv| rv.cleanup.as_ref())
                    .and_then(|cl| cl.list.as_ref())
                    .and_then(|l| l.as_ref().ok())
                    .map_or(vec![], |l| l.iter().filter(|c| names.contains(&c.name)).filter_map(|c| c.worktree.as_ref().map(|w| margin_core::platform::canonical(&w.path))).collect());
                while let Some(i) = self.tabs().iter().position(|t| !t.2 && doomed.contains(&margin_core::platform::canonical(&t.0))) {
                    self.handle(Action::CloseTab(i));
                }
                // (undo restores the local branches; the remote ones aren't undone)
                self.op_undo("Delete branches", Some(UndoMode::Keep), move |r| {
                    r.delete_branches(&base, &names, remote, true, crate::cleanup::STALE_DAYS, margin_core::time_now(), None).map(|d| d.summary())
                });
            }
            CloseInsights => {
                if let Some(rv) = &mut self.rv {
                    rv.insights = None;
                }
            }
            LoadInsights => {
                let Some(rv) = &mut self.rv else { return };
                let Some(ins) = rv.insights.as_mut() else { return };
                rv.insights_gen += 1;
                ins.generation = rv.insights_gen;
                ins.data = None;
                let (generation, all, days) = (ins.generation, ins.all_branches, ins.range.days());
                let since = days.map(|d| margin_core::time_now() - d * 86_400);
                let repo = rv.repo.clone();
                self.jobs.spawn(move || Msg::InsightsLoaded { workdir: repo.workdir.clone(), generation, result: margin_core::insights::load(&repo, since, all).map_err(|e| e.0) });
            }
            OpenFileView { path, blame } => {
                let Some(rv) = &mut self.rv else { return };
                rv.review = None;
                rv.rebase = None;
                rv.insights = None;
                rv.file_view_gen += 1;
                let tab = if blame { crate::file_view::Tab::Blame } else { crate::file_view::Tab::History };
                rv.file_view = Some(crate::file_view::FileView::new(path.clone(), tab, rv.file_view_gen));
                let (repo, generation) = (rv.repo.clone(), rv.file_view_gen);
                let r2 = repo.clone();
                let p2 = path.clone();
                self.jobs.spawn(move || Msg::FileHistoryLoaded { workdir: repo.workdir.clone(), generation, result: repo.file_history("HEAD", &path).map_err(|e| e.0) });
                self.jobs.spawn(move || Msg::BlameLoaded { workdir: r2.workdir.clone(), generation, rev: "HEAD".into(), result: r2.blame("HEAD", &p2).map_err(|e| e.0) });
            }
            CloseFileView => {
                if let Some(rv) = &mut self.rv {
                    rv.file_view = None;
                }
            }
            FileViewSelect(i) => {
                let ws = self.state.diff_ignore_ws;
                let Some(rv) = &mut self.rv else { return };
                let Some(f) = &mut rv.file_view else { return };
                let Some(Ok(commits)) = &f.commits else { return };
                let Some(c) = commits.get(i).cloned() else { return };
                f.sel = Some(i);
                f.tab = crate::file_view::Tab::History;
                f.diff.clear();
                f.diff.loading = true;
                let (repo, generation) = (rv.repo.clone(), f.generation);
                self.jobs.spawn(move || {
                    let result = repo.file_change_in(&c.id, &c.path, c.old_path.as_deref(), ws).map(|t| margin_core::diff::parse(&t)).map_err(|e| e.0);
                    Msg::FileCommitDiff { workdir: repo.workdir.clone(), generation, index: i, result }
                });
            }
            FileViewBlameAt { rev, path } => {
                let Some(rv) = &mut self.rv else { return };
                let Some(f) = &mut rv.file_view else { return };
                f.tab = crate::file_view::Tab::Blame;
                f.blame_rev = rev.clone();
                f.blame = None;
                let (repo, generation) = (rv.repo.clone(), f.generation);
                self.jobs.spawn(move || Msg::BlameLoaded { workdir: repo.workdir.clone(), generation, rev: rev.clone(), result: repo.blame(&rev, &path).map_err(|e| e.0) });
            }
            ReviewOpenCommit(sha) => {
                let ws = self.state.diff_ignore_ws;
                let Some(rv) = &mut self.rv else { return };
                let Some(r) = &mut rv.review else { return };
                r.commit_sel = Some(sha.clone());
                r.commit_diff.clear();
                r.commit_diff.loading = true;
                let (repo, workdir, generation) = (rv.repo.clone(), rv.repo.workdir.clone(), r.generation);
                self.jobs.spawn(move || {
                    let result = repo.commit_diff_opts(&sha, ws).map(|t| margin_core::diff::parse(&t)).map_err(|e| e.0);
                    Msg::ReviewCommit { workdir, generation, sha, result }
                });
            }
            ReviewThread { id, reply, resolve } => {
                let Some(rv) = &mut self.rv else { return };
                let Some(gh) = rv.github.clone() else {
                    if let Some(r) = &mut rv.review {
                        r.diff.thread_done(&id, false);
                    }
                    return self.err(tr("GitHub isn't connected"));
                };
                let workdir = rv.repo.workdir.clone();
                self.jobs.spawn(move || {
                    let result = match (reply, resolve) {
                        (Some(body), _) => gh.reply_thread(&id, &body),
                        (None, Some(res)) => gh.set_thread_resolved(&id, res),
                        _ => Ok(()),
                    }
                    .map_err(|e| e.0);
                    Msg::ReviewThreadDone { workdir, id, result }
                });
            }
            ReviewSubmit { event, body } => {
                let Some(rv) = &mut self.rv else { return };
                let Some(gh) = rv.github.clone() else { return self.err(tr("GitHub isn't connected")) };
                let Some(r) = &mut rv.review else { return };
                let Some(pr_id) = r.detail.as_ref().map(|d| d.id.clone()) else { return };
                r.submitting = true;
                let (commit, comments, workdir) = (r.head_oid.clone(), r.pending.clone(), rv.repo.workdir.clone());
                self.jobs.spawn(move || {
                    let result = gh.submit_review(&pr_id, &commit, event, &body, &comments).map_err(|e| e.0);
                    Msg::ReviewSubmitted { workdir, result }
                });
            }
            ToggleView(id) => {
                crate::view::toggle(&mut self.state, &id);
                let _ = config::save_state(&self.state);
            }
            SearchCode(text) => {
                let Some(rv) = &self.rv else { return };
                let repo = rv.repo.clone();
                self.jobs.spawn(move || Msg::CodeSearch { workdir: repo.workdir.clone(), result: repo.commits_changing(&text).map(|v| v.into_iter().collect()).map_err(|e| e.0), text });
            }
            FetchMentions(q) => {
                let Some(rv) = &self.rv else { return };
                let Some(gh) = rv.github.clone() else { return };
                let (workdir, dir) = (rv.repo.workdir.clone(), self.mentions.clone());
                self.jobs.spawn(move || {
                    let r = gh.mentionable_users(&q);
                    if let (Ok(users), Ok(mut d)) = (&r, dir.lock()) {
                        d.remote.insert(q.clone(), users.clone());
                    }
                    Msg::Mentions { workdir, result: r.map(drop).map_err(|e| e.0) }
                });
            }
            FetchOpenPrs => {
                let Some(rv) = &mut self.rv else { return };
                let Some(gh) = rv.github.clone() else { return };
                let workdir = rv.repo.workdir.clone();
                self.jobs.spawn(move || Msg::OpenPrs { workdir, result: gh.open_prs(50).map_err(|e| e.0) });
            }
            CheckUpdate { manual } => {
                if matches!(self.update, UpdateState::Checking | UpdateState::Downloading(_)) {
                    return;
                }
                self.state.update_checked_at = Some(margin_core::time_now());
                let _ = config::save_state(&self.state);
                self.update = UpdateState::Checking;
                self.jobs.spawn(move || Msg::UpdateChecked { manual, result: update::latest().map_err(|e| e.0) });
            }
            DownloadUpdate => {
                let UpdateState::Available(r) = &self.update else { return };
                let r = r.clone();
                match update::can_install() {
                    Ok(app) if r.package.is_some() => {
                        self.update = UpdateState::Downloading(r.clone());
                        self.jobs.spawn(move || Msg::UpdateStaged(update::stage(&r, &app).map(|p| (r, p)).map_err(|e| e.0)));
                    }
                    // can't update in place: the release page has the DMG
                    _ => self.handle(Action::OpenUrl(r.page.clone())),
                }
            }
            RestartToUpdate { background } => {
                let UpdateState::Ready(_, new) = &self.update else { return };
                let how = if background { update::Relaunch::InBackground } else { update::Relaunch::Yes };
                margin_core::log_info!("update: restarting into it ({})", if background { "Margin was idle" } else { "Restart to update" });
                let res = update::can_install().map_err(margin_core::Error).and_then(|app| update::install_after_exit(new, &app, how));
                match res {
                    Ok(()) => {
                        self.update_scheduled = true;
                        self.ctx.send_viewport_cmd(egui::ViewportCommand::Close);
                    }
                    Err(e) => self.err(e),
                }
            }
            OpenRepoSettings => {
                if self.rv.is_some() {
                    self.show_settings = false;
                    self.show_repo_settings = true;
                }
            }
            SetRepoTasks(src) => {
                let Some(id) = self.rv.as_ref().map(|rv| rv.repo_id.clone()) else { return };
                if src == margin_core::config::TaskSource::Default {
                    self.settings.repo_tasks.remove(&id);
                } else {
                    self.settings.repo_tasks.insert(id.clone(), src);
                }
                if !self.settings.tasks_prompted.contains(&id) {
                    self.settings.tasks_prompted.push(id);
                }
                self.task_cache.clear();
                self.my_tasks = None;
                self.apply_task_sources();
                if let Err(e) = config::save_settings(&self.settings) {
                    self.err(e);
                }
            }
            DismissTasksPrompt => {
                let Some(id) = self.rv.as_ref().map(|rv| rv.repo_id.clone()) else { return };
                if !self.settings.tasks_prompted.contains(&id) {
                    self.settings.tasks_prompted.push(id);
                }
                if let Err(e) = config::save_settings(&self.settings) {
                    self.err(e);
                }
            }
            ToggleAutoFetch => {
                self.settings.auto_fetch = !self.settings.auto_fetch;
                if let Err(e) = config::save_settings(&self.settings) {
                    self.err(e);
                }
                let m = self.settings.auto_fetch_minutes;
                self.info(if self.settings.auto_fetch { tf!("Auto-fetch on: every {m} min", m = m) } else { tr("Auto-fetch off").into() });
            }
            Pull => self.op("Pull", |r| r.pull()),
            Push { force } => {
                let Some(rv) = &self.rv else { return };
                let needs_upstream = rv.snap.as_ref().is_some_and(|s| s.status.upstream.is_none());
                self.op("Push", move |r| r.push(needs_upstream, force));
            }
            StashDialog { paths } => {
                let Some(rv) = &self.rv else { return };
                let changed = rv.snap.as_ref().map_or(0, |s| s.status.files.iter().filter(|f| !f.conflicted).count());
                if changed == 0 {
                    self.err(tr("Nothing to stash: no changes in the working directory."));
                    return;
                }
                let mode = if paths.is_empty() { StashMode::All } else { StashMode::Files };
                let opts = margin_core::git::StashOptions { untracked: true, ..Default::default() };
                self.dialog = Some(Dialog::Stash { opts, mode, picked: paths, focus: true });
            }
            StashWith(o) => self.op("Stash", move |r| r.stash_with(&o).map(|_| String::new())),
            StashBranchDialog(stash) => self.dialog = Some(Dialog::StashBranch { stash, name: String::new() }),
            StashPop(n) => self.op("Stash pop", move |r| r.stash_pop(&n).map(|_| String::new())),
            StashApply(n) => self.op("Stash apply", move |r| r.stash_apply(&n).map(|_| String::new())),
            StashDrop(n) => self.op("Stash drop", move |r| r.stash_drop(&n).map(|_| String::new())),
            Confirm { msg, action } => self.dialog = Some(Dialog::Confirm { msg, action: *action }),
            NewBranchDialog { start, name } => self.dialog = Some(Dialog::NewBranch { name, start, switch: true }),
            LinkTaskDialog { branch } => {
                let key = self.rv.as_ref().and_then(|rv| rv.notes.task_for_branch_in(&branch, rv.task_style)).unwrap_or_default();
                self.dialog = Some(Dialog::LinkTask { branch, key });
            }
            LinkTask { branch, key } => {
                let Some(rv) = &self.rv else { return };
                match rv.notes.link_task(&branch, key.as_deref()) {
                    Ok(()) => self.info(tf!("Linked {branch} → {key}", branch = branch, key = key.as_deref().unwrap_or(tr("(inferred)")))),
                    Err(e) => self.err(e),
                }
            }
            FocusBranch(b) => {
                if let Some(rv) = &mut self.rv {
                    rv.focus_branch = Some(b);
                    rv.focus_task = None;
                    rv.editor.tab = crate::notes_panel::NoteTab::Branch;
                }
            }
            // A task opens its ticket (tasks have no notes of their own).
            FocusTask(k) => {
                if let Some(rv) = &mut self.rv {
                    rv.focus_task = Some(k.clone());
                }
                match self.task_links().link(&k) {
                    Some(u) => open_url(&u, self),
                    None => self.err(tf!("Choose where tasks come from (repo menu → Repository settings…) to open {k}", k = k)),
                }
            }
            ShowNote(tab) => {
                if let Some(rv) = &mut self.rv {
                    rv.editor.tab = tab;
                }
            }
            FetchTask(key) => {
                let Some(rv) = &self.rv else { return };
                let cache = task_cache_key(rv, &key);
                if rv.task_source == margin_core::config::TaskSource::Github {
                    // GitHub Issues: through this repository's GitHub connection
                    let Some(gh) = rv.github.clone() else { return };
                    self.jobs.spawn(move || Msg::Task { result: gh.issue(&key).map_err(|e| e.0), key: cache });
                    return;
                }
                let Some(p) = self.tasks.clone() else { return };
                self.jobs.spawn(move || Msg::Task { result: p.get(&key).map_err(|e| e.0), key: cache });
            }
            FetchPrs { force } => {
                let now = self.ctx.input(|i| i.time);
                let Some(rv) = &mut self.rv else { return };
                let Some(gh) = rv.github.clone() else { return };
                let Some(snap) = &rv.snap else { return };
                if !force && rv.prs_fetched_at.is_some_and(|t| now - t < 60.0) {
                    return;
                }
                rv.prs_fetched_at = Some(now);
                // Local branch → name of its head on GitHub (upstream may differ).
                let heads: Vec<(String, String)> = snap
                    .refs
                    .iter()
                    .filter(|r| r.kind == margin_core::git::RefKind::Local)
                    .take(40) // most recently committed first
                    .map(|r| (r.name.clone(), r.upstream_branch.clone().unwrap_or_else(|| r.name.clone())))
                    .collect();
                let workdir = rv.repo.workdir.clone();
                self.jobs.spawn(move || {
                    let names: Vec<String> = heads.iter().map(|(_, h)| h.clone()).collect();
                    let result = gh.pr_summaries(&names).map(|by_head| {
                        heads.iter().filter_map(|(local, head)| by_head.get(head).map(|p| (local.clone(), p.clone()))).collect()
                    });
                    Msg::Prs { workdir, result: result.map_err(|e| e.0) }
                });
            }
            FetchPrDetail(branch) => {
                let Some(rv) = &mut self.rv else { return };
                let Some(gh) = rv.github.clone() else { return };
                let head = rv
                    .snap
                    .as_ref()
                    .and_then(|s| s.refs.iter().find(|r| r.kind == margin_core::git::RefKind::Local && r.name == branch))
                    .and_then(|r| r.upstream_branch.clone())
                    .unwrap_or_else(|| branch.clone());
                rv.pr_requested.insert(branch.clone());
                let workdir = rv.repo.workdir.clone();
                self.jobs.spawn(move || Msg::PrDetail {
                    workdir,
                    result: gh.pr_detail(&head).map_err(|e| e.0),
                    branch,
                });
            }
            ReplyThread { id, branch, body } => self.thread_op(id, branch, "Reply", move |gh, id| gh.reply_thread(id, &body)),
            ResolveThread { id, branch, resolve } => {
                self.thread_op(id, branch, if resolve { tr("Resolve") } else { tr("Unresolve") }, move |gh, id| gh.set_thread_resolved(id, resolve))
            }
            NewThread { branch, path, line, old_side, body } => {
                let Some(rv) = &self.rv else { return };
                let Sel::Commit(commit) = rv.sel.clone() else { return };
                let pr_id = rv.pr_detail.get(&branch).and_then(|d| d.as_ref().ok()).map(|d| d.id.clone()).unwrap_or_default();
                self.thread_op("draft".into(), branch, tr("Comment"), move |gh, _| gh.new_thread(&pr_id, &commit, &path, line, old_side, &body));
            }
            ScanDetached => {
                let Some(rv) = &mut self.rv else { return };
                let Some(snap) = &rv.snap else { return };
                // Only rescan when refs or the set of notes changed.
                let mut h = std::collections::hash_map::DefaultHasher::new();
                for r in &snap.refs {
                    std::hash::Hash::hash(&(&r.name, &r.target), &mut h);
                }
                std::hash::Hash::hash(&rv.note_index.len(), &mut h);
                let sig = std::hash::Hasher::finish(&h);
                if sig == rv.detached_sig {
                    return;
                }
                rv.detached_sig = sig;
                let (repo, notes) = (rv.repo.clone(), rv.notes.clone());
                // Everything in the loaded log is reachable from a ref: skip those.
                let known: std::collections::HashSet<String> = snap.commits.iter().map(|c| c.id.clone()).collect();
                let workdir = repo.workdir.clone();
                let auto = self.cfg.auto_reattach.unwrap_or(true);
                self.jobs.spawn(move || {
                    let renamed = margin_core::detached::follow_renames(&repo, &notes).unwrap_or_default();
                    let mut reattached = vec![];
                    let result = margin_core::detached::find(&repo, &notes, &known).and_then(|mut d| {
                        if auto {
                            reattached = margin_core::detached::auto_reattach(&repo, &notes, &mut d)?;
                        }
                        Ok(d)
                    });
                    Msg::Detached { workdir, renamed, reattached, result: result.map_err(|e| e.0) }
                });
            }
            RenameBranchDialog(old) => self.dialog = Some(Dialog::RenameBranch { new: old.clone(), old }),
            RenameBranch { old, new } => {
                let Some(rv) = &self.rv else { return };
                let notes = rv.notes.clone();
                self.op("Rename branch", move |r| {
                    r.rename_branch(&old, &new)?;
                    // Carry the branch note and task link to the new name.
                    notes.rename_branch(&old, &new)?;
                    Ok(format!("{old} → {new}"))
                });
            }
            OpenNote(t) => {
                if let Some(rv) = &mut self.rv {
                    rv.pinned_note = Some(t);
                    rv.editor.tab = crate::notes_panel::NoteTab::Pinned;
                }
            }
            ReattachDialog(from) => {
                let Some(rv) = &self.rv else { return };
                let (to_commit, value) = match &from {
                    NoteTarget::Commit(_) => {
                        // Suggest the rewritten commit: a patch-id match first,
                        // else the same subject on a current branch.
                        let d = rv.detached.iter().find(|d| d.note == from);
                        let by_patch = d.and_then(|d| d.candidates.first()).map(|c| c[..10.min(c.len())].to_string());
                        let subject = d.and_then(|d| d.subject.clone());
                        let guess = by_patch.or_else(|| {
                            subject.and_then(|s| rv.snap.as_ref()?.commits.iter().find(|c| c.subject == s).map(|c| c.short_id().to_string()))
                        });
                        (true, guess.unwrap_or_default())
                    }
                    _ => (false, rv.current_branch().unwrap_or_default().to_string()),
                };
                self.dialog = Some(Dialog::Reattach { from, to_commit, value });
            }
            MoveNote { from, to } => {
                let Some(rv) = &mut self.rv else { return };
                let target = match to.split_once(':') {
                    Some(("commit", rev)) => rv.repo.resolve(rev.trim()).map(NoteTarget::Commit),
                    Some(("branch", b)) if !b.trim().is_empty() => Ok(NoteTarget::Branch(b.trim().to_string())),
                    _ => Err(margin_core::Error(tf!("bad target '{to}'", to = to))),
                };
                match target.and_then(|t| rv.notes.move_note(&from, &t).map(|_| t)) {
                    Ok(t) => {
                        if rv.pinned_note.as_ref() == Some(&from) {
                            rv.pinned_note = Some(t.clone());
                        }
                        rv.detached_sig = 0; // force rescan
                        self.info(tf!("Moved note {from} → {t}", from = from, t = t));
                        self.reload_notes_index();
                        self.handle(Action::ScanDetached);
                    }
                    Err(e) => self.err(e),
                }
            }
            DeleteNote(t) => {
                let Some(rv) = &mut self.rv else { return };
                match rv.notes.delete(&t) {
                    Ok(()) => {
                        if rv.editor.target.as_ref() == Some(&t) {
                            rv.editor.forget();
                        }
                        if rv.pinned_note.as_ref() == Some(&t) {
                            rv.pinned_note = None;
                            rv.editor.tab = crate::notes_panel::NoteTab::Branch;
                        }
                        rv.detached_sig = 0;
                        self.info(tf!("Deleted note {t}", t = t));
                        self.reload_notes_index();
                        self.handle(Action::ScanDetached);
                    }
                    Err(e) => self.err(e),
                }
            }
            RunGit { label, f } => self.op(&label, move |r| f(r)),
            OpenPath { path, terminal } => open_path(&path, terminal, self),
            CommitWithMessage(msg) => {
                if let Some(rv) = &mut self.rv {
                    rv.commit_msg = msg;
                }
                self.handle(Commit);
            }
            StartAmend => {
                let Some(rv) = &mut self.rv else { return };
                rv.amend = true;
                rv.commit_msg = rv.repo.last_commit_message().unwrap_or_default();
                self.handle(Select(Sel::Working));
                self.info(tr("Amending: edit the message (and stage changes), then Amend commit"));
            }
            GotoRev(rev) => {
                let Some(rv) = &self.rv else { return };
                let is_local = rv.snap.as_ref().is_some_and(|s| s.refs.iter().any(|r| r.kind == margin_core::git::RefKind::Local && r.name == rev));
                match rv.repo.resolve(&rev) {
                    Ok(id) => {
                        self.handle(JumpTo(id));
                        if is_local {
                            self.handle(FocusBranch(rev));
                        }
                    }
                    Err(e) => self.err(e),
                }
            }
            ToggleFocusDiff => self.focus_diff = !self.focus_diff,
            ReloadDiff => {
                match self.rv.as_ref().map(|rv| rv.sel.clone()) {
                    Some(Sel::Commit(id)) => self.load_commit(id),
                    Some(Sel::Working) => self.load_work_diff(),
                    None => {}
                }
            }
            SetGraphFilter(f) => {
                let Some(rv) = &mut self.rv else { return };
                if let Err(e) = margin_core::history::save(&rv.repo, &f) {
                    return self.err(e);
                }
                rv.graph_filter = f;
                self.refresh();
            }
            ToggleNotesDock => {
                self.state.notes_under_history = !self.state.notes_under_history;
                let _ = config::save_state(&self.state);
            }
            OpenFolderDialog => {
                if !crate::platform::can_pick_folder() {
                    self.handle(Action::OpenPaletteWith(tr("open repository").into()));
                } else if let Some(p) = crate::platform::pick_folder(tr("Open a git repository")) {
                    self.handle(Action::OpenRepo(p));
                }
            }
            OpenPalette => self.palette = Some(crate::palette::Palette::new(crate::commands::build(self)).with_recent(&self.state.recent_commands)),
            RunPaletteCommand(key) => {
                let mut p = crate::palette::Palette::new(crate::commands::build(self)).with_recent(&self.state.recent_commands);
                match p.find(&key) {
                    Some(i) => match p.start(i) {
                        None => self.palette = Some(p),
                        Some(actions) => {
                            self.palette = None;
                            for a in actions {
                                self.handle(a);
                            }
                        }
                    },
                    // Not available here: show the matching commands instead.
                    None => self.palette = Some(p.with_query(key.rsplit('/').next().unwrap_or(&key).trim_end_matches('…').to_string())),
                }
            }
            OpenPaletteWith(q) => self.palette = Some(crate::palette::Palette::new(crate::commands::build(self)).with_query(q)),
            NavBack | NavForward => {
                let Some(rv) = &mut self.rv else { return };
                let fwd = matches!(a, NavForward);
                // Skip entries whose commit no longer exists (e.g. rebased away).
                let mut pos = rv.hist_pos;
                let target = loop {
                    pos = if fwd { pos + 1 } else { match pos.checked_sub(1) { Some(p) => p, None => break None } };
                    let Some(s) = rv.history.get(pos) else { break None };
                    match s {
                        Sel::Commit(id) if !rv.row_of.contains_key(id) && rv.repo.resolve(id).is_err() => continue,
                        _ => break Some(s.clone()),
                    }
                };
                if let Some(sel) = target {
                    rv.hist_pos = pos;
                    if let Sel::Commit(id) = &sel {
                        if let Some(&row) = rv.row_of.get(id) {
                            rv.scroll_to_row = Some(row + 1);
                        }
                    }
                    rv.navigating = true;
                    self.handle(Select(sel));
                    if let Some(rv) = &mut self.rv {
                        rv.navigating = false;
                    }
                }
            }
            UndoReattach(id) => {
                let Some(rv) = &mut self.rv else { return };
                match margin_core::journal::undo(&rv.notes, &id) {
                    Ok(out) => {
                        let back = crate::notes_panel::short_target(&NoteTarget::parse(&out.restored).unwrap_or(NoteTarget::Repo));
                        let mut msg = tf!("Undone: the note is back on {back} (see Detached notes); it won't be re-attached there again", back = back);
                        if out.kept_edited_destination {
                            msg += tr(". The re-attached copy was edited afterwards, so it was left in place");
                        }
                        rv.detached_sig = 0; // rescan → the note shows up as detached again
                        rv.editor.on_external_change(&rv.notes);
                        self.info(msg);
                        self.reload_notes_index();
                        self.handle(Action::ScanDetached);
                    }
                    Err(e) => self.err(e),
                }
            }
            KeepReattach(id) => {
                let Some(rv) = &mut self.rv else { return };
                match margin_core::journal::keep(&rv.notes, &id) {
                    Ok(()) => self.reload_notes_index(),
                    Err(e) => self.err(e),
                }
            }
            FetchMyTasks => {
                if let Some(rv) = &self.rv
                    && rv.task_source == margin_core::config::TaskSource::Github
                {
                    let Some(gh) = rv.github.clone() else { return };
                    self.jobs.spawn(move || Msg::MyTasks(gh.my_issues(30).map_err(|e| e.0)));
                    return;
                }
                let Some(p) = self.tasks.clone() else { return };
                self.jobs.spawn(move || Msg::MyTasks(p.my_open(30).map_err(|e| e.0)));
            }
            SetNotesSync(on) => {
                let Some(rv) = &self.rv else { return };
                let id = rv.repo_id.clone();
                if on {
                    if !self.settings.synced_repos.contains(&id) {
                        self.settings.synced_repos.push(id);
                    }
                } else {
                    self.settings.synced_repos.retain(|r| *r != id);
                }
                if let Err(e) = config::save_settings(&self.settings) {
                    self.err(e);
                }
                self.apply_sync();
            }
            SetSyncFolder(f) => {
                self.settings.sync_folder = f;
                if let Err(e) = config::save_settings(&self.settings) {
                    self.err(e);
                }
                self.apply_sync();
            }
            SyncNow => {
                if let Some(rv) = &self.rv {
                    rv.sync.lock().unwrap().force = true;
                }
            }
            OpenUrl(url) => open_url(&url, self),
            ReportProblem { crash } => {
                let url = report_url(crash.as_deref());
                margin_core::log_info!("report a problem: opening a new GitHub issue");
                open_url(&url, self);
            }
            ShowLogs => {
                let dir = margin_core::log::dir();
                let _ = std::fs::create_dir_all(&dir);
                self.handle(Action::OpenPath { path: dir, terminal: false });
            }
            Copy(s) => {
                self.info(tf!("Copied {s}", s = s));
                self.pending_copy = Some(s);
            }
        }
    }

    /// Resolve the GitHub remote + token off the UI thread (`gh auth token`
    /// is a subprocess), then load PR status.
    fn connect_github(&mut self) {
        let Some(rv) = &mut self.rv else { return };
        if rv.github_checked {
            return;
        }
        rv.github_checked = true;
        let repo = rv.repo.clone();
        let cfg = self.cfg.clone();
        let workdir = repo.workdir.clone();
        self.jobs.spawn(move || Msg::GithubReady {
            workdir,
            result: GitHub::for_repo(&repo, &cfg, None).map(|o| o.map(Arc::new)).map_err(|e| e.0),
        });
    }

    fn on_msg(&mut self, m: Msg) {
        // git operations (Commit, Push, Fetch…) in the log, by their English name
        if let Msg::OpDone { workdir, label, result, .. } = &m {
            let repo = workdir.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
            match result {
                Ok(_) => margin_core::log_info!("{repo}: {label} done"),
                Err(e) => margin_core::log_warn!("{repo}: {label} failed: {}", margin_core::log::clip(&margin_core::log::redact(e), 500)),
            }
        }
        // a pull started from All repositories: read that tab's status again
        if let Msg::OpDone { workdir, .. } = &m {
            if self.ov_busy.remove(workdir) {
                if let Some(repo) = self.rv.iter().chain(self.others.iter()).find(|t| &t.repo.workdir == workdir).map(|t| t.repo.clone()) {
                    self.jobs.spawn(move || Msg::OverviewStatus { path: repo.workdir.clone(), result: overview_status(&repo) });
                }
            }
        }
        if let Some(wd) = m.workdir() {
            if self.rv.as_ref().map(|r| &r.repo.workdir) != Some(wd) {
                let wd = wd.clone();
                return self.background_msg(wd, m);
            }
        }
        match m {
            Msg::GithubReady { workdir, result } => {
                let Some(rv) = self.rv.as_mut().filter(|rv| rv.repo.workdir == workdir) else { return };
                match result {
                    Ok(gh) => rv.github = gh,
                    Err(e) => rv.github_error = Some(e),
                }
                self.handle(Action::FetchPrs { force: true });
                self.handle(Action::FetchOpenPrs);
            }
            Msg::Detached { workdir, renamed, reattached, result } => {
                let Some(rv) = self.rv.as_mut().filter(|rv| rv.repo.workdir == workdir) else { return };
                match result {
                    Ok(d) => rv.detached = d,
                    Err(e) => self.status_line = Some((tf!("Detached-notes scan: {e}", e = e), true)),
                }
                if !reattached.is_empty() {
                    let short = |t: &str| t.strip_prefix("commit:").map(|c| c[..7.min(c.len())].to_string()).unwrap_or_else(|| t.to_string());
                    let list: Vec<String> = reattached.iter().map(|r| format!("{} → {}", short(&r.from), short(&r.to))).collect();
                    self.info(tfn!(
                        reattached.len(),
                        "Re-attached {n} commit note to the rewritten commit (same patch-id): {list}",
                        "Re-attached {n} commit notes to the rewritten commit (same patch-id): {list}",
                        list = list.join(", ")
                    ));
                    self.status_undo = reattached.iter().map(|r| r.id.clone()).collect();
                    self.reload_notes_index();
                    if let Some(rv) = &mut self.rv {
                        // Follow a pinned note to its new home.
                        if let Some(p) = rv.pinned_note.clone() {
                            if let Some(r) = reattached.iter().find(|r| r.from == p.to_string()) {
                                rv.pinned_note = NoteTarget::parse(&r.to).ok();
                            }
                        }
                    }
                }
                if !renamed.is_empty() {
                    let list: Vec<String> = renamed.iter().map(|r| format!("{} → {}", r.from, r.to)).collect();
                    self.info(tf!("Branch renamed — moved its note: {list}", list = list.join(", ")));
                    self.reload_notes_index();
                    if let Some(rv) = &mut self.rv {
                        rv.editor.on_external_change(&rv.notes);
                    }
                    // PR status is keyed by local branch name: reload under the new names.
                    self.handle(Action::FetchPrs { force: true });
                }
            }
            Msg::AutoFetched { workdir, result } => {
                let Some(rv) = self.rv.as_mut().filter(|rv| rv.repo.workdir == workdir) else { return };
                rv.auto_fetching = false;
                // Count failures too, so a broken remote retries once per interval, not every frame.
                rv.last_fetch = Some(std::time::Instant::now());
                match result {
                    // Quiet on success: just show the new remote state.
                    Ok(_) => {
                        rv.prs_fetched_at = None;
                        self.refresh();
                    }
                    Err(e) => self.err(tf!("Auto-fetch failed: {e}", e = e)),
                }
            }
            Msg::Prs { workdir, result } => {
                let Some(rv) = self.rv.as_mut().filter(|rv| rv.repo.workdir == workdir) else { return };
                match result {
                    Ok(prs) => {
                        rv.prs = prs;
                        rv.github_error = None;
                        // Details are reloaded lazily for whatever is on screen.
                        rv.pr_detail.clear();
                        rv.pr_requested.clear();
                        self.request_pr_threads();
                    }
                    Err(e) => rv.github_error = Some(e),
                }
            }
            Msg::PrDetail { workdir, branch, result } => {
                let Some(rv) = self.rv.as_mut().filter(|rv| rv.repo.workdir == workdir) else { return };
                rv.pr_detail.insert(branch, result.and_then(|d| d.ok_or_else(|| "No pull request for this branch".to_string())));
                self.update_threads();
            }
            Msg::ThreadOp { branch, thread, what, result, .. } => {
                let Some(rv) = &mut self.rv else { return };
                rv.commit_diff.thread_done(&thread, result.is_ok());
                match result {
                    // Reload the PR so the card shows the new comment / state.
                    Ok(()) => self.handle(Action::FetchPrDetail(branch)),
                    Err(e) => self.err(tf!("{what} failed: {e}", what = what, e = e)),
                }
            }
            Msg::Refreshed { result: r, .. } => {
                let Some(rv) = &mut self.rv else { return };
                rv.loading = false;
                match r {
                    Ok(snap) => {
                        // Forget hidden branches that no longer exist (deleted / pruned).
                        if rv.graph_filter.prune(&snap.refs) {
                            let _ = margin_core::history::save(&rv.repo, &rv.graph_filter);
                        }
                        let (g, _w) = graph::layout(&snap.commits);
                        rv.graph = g;
                        rv.row_of = snap.commits.iter().enumerate().map(|(i, c)| (c.id.clone(), i)).collect();
                        rv.tips.clear();
                        for r in snap.refs.iter().filter(|r| r.kind == margin_core::git::RefKind::Local) {
                            let v = rv.tips.entry(r.target.clone()).or_default();
                            if r.is_head { v.insert(0, r.name.clone()) } else { v.push(r.name.clone()) }
                        }
                        // Each task key on its newest commit only (subject keys, plus the
                        // task linked to a branch whose tip this is).
                        rv.row_tasks = crate::commit_list::task_rows(snap.commits.iter(), &rv.tips, &rv.notes, rv.task_style);
                        rv.filtered = None;
                        // (other commits may change what a code: search finds)
                        let same = rv.snap.as_ref().is_some_and(|o| o.commits.len() == snap.commits.len() && o.commits.iter().zip(&snap.commits).all(|(a, b)| a.id == b.id));
                        if !same {
                            rv.code_hits.clear();
                            rv.code_asked.clear();
                        }
                        rv.snap = Some(snap);
                        // the conflict editor: reload after its git steps, close when
                        // the operation is finished; open it when a step left conflicts
                        let conflicted = rv.snap.as_ref().map_or(0, |s| s.status.files.iter().filter(|f| f.conflicted).count());
                        let op = rv.snap.as_ref().and_then(|s| s.pending_op);
                        if let Some(c) = &mut rv.conflicts {
                            c.on_refresh();
                            if c.done(op, conflicted) {
                                rv.conflicts = None;
                            }
                        }
                        if std::mem::take(&mut rv.conflict_check) && conflicted > 0 && rv.conflicts.is_none() && rv.review.is_none() && rv.rebase.is_none() {
                            rv.conflicts = Some(crate::conflicts::Conflicts::new(None));
                        }
                        if rv.amend && rv.commit_msg.is_empty() {
                            rv.commit_msg = rv.repo.last_commit_message().unwrap_or_default();
                        }
                        if rv.sel == Sel::Working {
                            self.load_work_diff();
                        }
                        self.handle(Action::FetchPrs { force: false });
                        self.handle(Action::ScanDetached);
                    }
                    Err(e) => self.err(e),
                }
            }
            Msg::WorkDiff { generation, result, .. } => {
                let Some(rv) = &mut self.rv else { return };
                if generation != rv.generation {
                    return;
                }
                match result {
                    Ok(w) => rv.work_diff.set_work(w),
                    Err(e) => rv.work_diff.set_error(e),
                }
            }
            Msg::CommitLoaded { generation, result, .. } => {
                let Some(rv) = &mut self.rv else { return };
                if generation != rv.generation {
                    return;
                }
                match result {
                    Ok((d, f, t, b)) => {
                        rv.commit_detail = Some(d);
                        rv.commit_branches = b;
                        rv.commit_diff.set(f, t);
                        // PR review threads on this commit: load what's needed, show what's loaded.
                        self.request_pr_threads();
                        self.update_threads();
                    }
                    Err(e) => rv.commit_diff.set_error(e),
                }
            }
            Msg::FixupTargets { result, .. } => {
                if let Some(Dialog::Fixup { targets, .. }) = &mut self.dialog {
                    *targets = Some(result);
                }
            }
            Msg::CiRuns { workdir, login, result } => self.on_ci_runs(workdir, login, result),
            Msg::OverviewStatus { path, result } => {
                self.ov_busy.remove(&path);
                if let Ok((st, branches, worktrees)) = result {
                    self.ov_status.insert(path.clone(), st);
                    self.ov_counts.insert(path, (branches, worktrees));
                }
            }
            Msg::OverviewFetched { path, result } => {
                if let Some(t) = self.rv.iter_mut().chain(self.others.iter_mut()).find(|t| t.repo.workdir == path) {
                    t.last_fetch = Some(std::time::Instant::now());
                    t.stale = true;
                }
                let name = path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
                match result {
                    Ok(_) => self.info(tf!("Fetched {name}", name = name)),
                    Err(e) => self.err(tf!("{name}: fetch failed: {e}", name = name, e = e)),
                }
                if self.rv.as_ref().is_some_and(|rv| rv.repo.workdir == path) {
                    self.refresh();
                }
                // and its ahead / behind again
                let Some(repo) = self.rv.iter().chain(self.others.iter()).find(|t| t.repo.workdir == path).map(|t| t.repo.clone()) else { return };
                self.jobs.spawn(move || Msg::OverviewStatus { path: repo.workdir.clone(), result: overview_status(&repo) });
            }
            Msg::CiClicked { workdir, branch } => {
                // bring Margin forward on that repository, at the branch
                self.ctx.send_viewport_cmd(egui::ViewportCommand::Visible(true));
                self.ctx.send_viewport_cmd(egui::ViewportCommand::Minimized(false));
                self.ctx.send_viewport_cmd(egui::ViewportCommand::Focus);
                if let Some(i) = self.tab_index_of(&workdir) {
                    self.handle(Action::SwitchTab(i));
                }
                let tip = self.rv.as_ref().filter(|rv| rv.repo.workdir == workdir).and_then(|rv| rv.snap.as_ref()).and_then(|s| s.refs.iter().find(|r| r.kind == margin_core::git::RefKind::Local && r.name == branch).map(|r| r.target.clone()));
                if let Some(id) = tip {
                    self.handle(Action::JumpTo(id));
                }
            }
            Msg::UndoDone { redo, point, result, message, .. } => {
                self.busy = None;
                let Some(rv) = &mut self.rv else { return };
                if let Some(m) = message.filter(|_| rv.commit_msg.trim().is_empty()) {
                    rv.commit_msg = m;
                    rv.amend = false;
                }
                match result {
                    Ok(what) => {
                        // the other stack gets it: undone → can be redone, and back
                        let label = point.label.clone();
                        if redo { rv.undo.push(*point) } else { rv.redo.push(*point) }
                        self.info(format!("{} “{label}”: {what}", if redo { tr("Redone") } else { tr("Undone") }));
                        self.status_git = Some(!redo);
                        // restored (or deleted again) branches: the cleanup list again
                        if label == "Delete branches" {
                            if let Some(base) = self.rv.as_ref().and_then(|rv| rv.cleanup.as_ref()).map(|c| c.base.clone()) {
                                self.handle(Action::LoadCleanup(base));
                            }
                        }
                    }
                    Err(e) => {
                        // (it may work later, e.g. once a conflict is resolved)
                        let label = point.label.clone();
                        if redo { rv.redo.push(*point) } else { rv.undo.push(*point) }
                        self.err(if redo { tf!("Couldn't redo “{label}”: {e}", label = crate::i18n::tr_dyn(&label), e = e) } else { tf!("Couldn't undo “{label}”: {e}", label = crate::i18n::tr_dyn(&label), e = e) });
                    }
                }
                self.refresh();
            }
            Msg::OpDone { label, result, refresh, undo, .. } => {
                self.busy = None;
                let succeeded = result.is_ok();
                match result {
                    Ok(out) => {
                        if label == "Commit" {
                            if let Some(rv) = &mut self.rv {
                                rv.commit_msg.clear();
                                rv.amend = false;
                            }
                        }
                        let first = out.lines().find(|l| !l.trim().is_empty()).unwrap_or("").to_string();
                        self.info(if first.is_empty() { format!("{label}: done") } else { format!("{label}: {first}") });
                        if let (Some(p), Some(rv)) = (undo, &mut self.rv) {
                            push_undo(rv, *p);
                            self.status_git = Some(false);
                        }
                    }
                    Err(e) => {
                        self.err(tf!("{label} failed: {e}", label = crate::i18n::tr_dyn(&label), e = e));
                        if let Some(rv) = &mut self.rv {
                            rv.conflict_check = true;
                        }
                    }
                }
                if refresh {
                    self.refresh();
                }
                // the cleanup list again after deleting (or undoing a delete)
                if label == "Delete branches" {
                    if let Some(base) = self.rv.as_ref().and_then(|rv| rv.cleanup.as_ref()).map(|c| c.base.clone()) {
                        self.handle(Action::LoadCleanup(base));
                    }
                }
                if matches!(label.as_str(), "Push" | "Fetch" | "Pull") {
                    if let Some(rv) = &mut self.rv {
                        rv.prs_fetched_at = None; // reload PR status after the refresh
                        if label != "Push" && succeeded {
                            rv.last_fetch = Some(std::time::Instant::now());
                        }
                    }
                }
            }
            Msg::Task { key, result } => {
                if let Err(e) = &result {
                    self.err(format!("{key}: {e}"));
                }
                self.task_cache.insert(key, result);
            }
            Msg::MyTasks(r) => self.my_tasks = Some(r),
            Msg::AccountTest { which, result } => {
                self.acct_test.insert(which, Some(result));
            }
            Msg::UpdateChecked { manual, result } => {
                if let Ok(r) = &result {
                    self.state.update_latest = r.as_ref().map(|r| r.version.clone());
                    let _ = config::save_state(&self.state);
                }
                self.on_update_checked(manual, result);
            }
            Msg::UpdateStaged(r) => match r {
                Ok((rel, path)) => {
                    margin_core::log_info!("update: Margin {} downloaded and checked", rel.version);
                    self.update = UpdateState::Ready(rel, path);
                }
                Err(e) => {
                    self.err(tf!("Update: {e}", e = e));
                    self.update = UpdateState::Failed(e);
                }
            },
            Msg::ReviewLoaded { workdir, generation, result } => {
                let Some(r) = self.review_for(&workdir, generation) else { return };
                match result {
                    Ok(l) => r.loaded(*l),
                    Err(e) => r.failed(e),
                }
            }
            Msg::ReviewCommit { workdir, generation, sha, result } => {
                let Some(r) = self.review_for(&workdir, generation) else { return };
                if r.commit_sel.as_deref() != Some(sha.as_str()) {
                    return;
                }
                match result {
                    Ok((files, truncated)) => r.commit_diff.set(files, truncated),
                    Err(e) => r.commit_diff.set_error(e),
                }
            }
            Msg::ReviewPr { workdir, generation, result } => {
                let Some(r) = self.review_for(&workdir, generation) else { return };
                if let Ok(Some(d)) = result {
                    r.set_detail(d);
                }
            }
            Msg::ReviewThreadDone { workdir, id, result } => {
                let Some(r) = self.rv.as_mut().filter(|rv| rv.repo.workdir == workdir).and_then(|rv| rv.review.as_mut()) else { return };
                r.diff.thread_done(&id, result.is_ok());
                match result {
                    Ok(()) => self.reload_review_pr(),
                    Err(e) => self.err(tf!("GitHub: {e}", e = e)),
                }
            }
            Msg::ReviewSubmitted { workdir, result } => {
                let Some(r) = self.rv.as_mut().filter(|rv| rv.repo.workdir == workdir).and_then(|rv| rv.review.as_mut()) else { return };
                r.submitting = false;
                match result {
                    Ok(_) => {
                        r.pending.clear();
                        r.submit = None;
                        r.update_threads();
                        self.info(tr("Review submitted"));
                        self.reload_review_pr();
                    }
                    Err(e) => self.err(tf!("Review not submitted: {e}", e = e)),
                }
            }
            Msg::CodeSearch { workdir, text, result } => {
                if let Some(rv) = self.rv.as_mut().filter(|rv| rv.repo.workdir == workdir) {
                    rv.code_hits.insert(text, result);
                    rv.filtered = None;
                }
            }
            Msg::Mentions { result, .. } => {
                // (the answers are in the directory already; a failure only means no GitHub suggestions)
                if let Err(e) = result {
                    eprintln!("mention lookup: {e}");
                }
            }
            Msg::FileHistoryLoaded { workdir, generation, result } => {
                let Some(f) = self.file_view_for(&workdir, generation) else { return };
                let any = result.as_ref().is_ok_and(|c| !c.is_empty());
                f.commits = Some(result);
                // show the newest change right away (unless Blame was asked for)
                if any && f.tab == crate::file_view::Tab::History && f.sel.is_none() {
                    self.handle(Action::FileViewSelect(0));
                }
            }
            Msg::FileCommitDiff { workdir, generation, index, result } => {
                let Some(f) = self.file_view_for(&workdir, generation) else { return };
                if f.sel != Some(index) {
                    return;
                }
                f.diff.loading = false;
                match result {
                    Ok((files, truncated)) => f.diff.set(files, truncated),
                    Err(e) => {
                        f.sel = None;
                        self.err(e)
                    }
                }
            }
            Msg::BlameLoaded { workdir, generation, rev, result } => {
                let Some(f) = self.file_view_for(&workdir, generation) else { return };
                if f.blame_rev != rev {
                    return;
                }
                let path = f.path.clone();
                f.blame = Some(result.map(|b| crate::file_view::ShownBlame::new(b, &path)));
            }
            Msg::CleanupLoaded { workdir, generation, base, result } => {
                let Some(cl) = self.rv.as_mut().filter(|rv| rv.repo.workdir == workdir).and_then(|rv| rv.cleanup.as_mut()).filter(|c| c.generation == generation && c.base == base) else { return };
                cl.set(result);
                // keep the focused branch if it's still there, else the first one
                let names: Vec<String> = cl.list.as_ref().and_then(|l| l.as_ref().ok()).map_or(vec![], |l| l.iter().map(|c| c.name.clone()).collect());
                let focus = cl.focus.clone().filter(|f| names.contains(f)).or_else(|| names.first().cloned());
                cl.focus = None;
                if let Some(f) = focus {
                    self.handle(Action::CleanupFocus(f));
                }
            }
            Msg::CleanupPreview { workdir, generation, name, result } => {
                let Some(cl) = self.rv.as_mut().filter(|rv| rv.repo.workdir == workdir).and_then(|rv| rv.cleanup.as_mut()).filter(|c| c.generation == generation && c.focus.as_deref() == Some(name.as_str())) else { return };
                // the newest commit's diff, to start with
                let first = result.as_ref().ok().and_then(|p| p.commits.first().map(|c| c.0.clone()));
                cl.preview = Some(result);
                if let Some(sha) = first {
                    self.handle(Action::CleanupCommit(sha));
                }
            }
            Msg::CleanupCommitDiff { workdir, generation, sha, result } => {
                let Some(cl) = self.rv.as_mut().filter(|rv| rv.repo.workdir == workdir).and_then(|rv| rv.cleanup.as_mut()).filter(|c| c.generation == generation && c.commit.as_deref() == Some(sha.as_str())) else { return };
                cl.diff.loading = false;
                match result {
                    Ok((files, truncated)) => cl.diff.set(files, truncated),
                    Err(e) => cl.diff.set_error(e),
                }
            }
            Msg::InsightsLoaded { workdir, generation, result } => {
                if let Some(ins) = self.rv.as_mut().filter(|rv| rv.repo.workdir == workdir).and_then(|rv| rv.insights.as_mut()).filter(|i| i.generation == generation) {
                    ins.set_data(result);
                }
            }
            Msg::OpenPrs { workdir, result } => {
                if let Some(rv) = self.rv.as_mut().filter(|rv| rv.repo.workdir == workdir) {
                    rv.open_prs = Some(result);
                }
            }
            Msg::CliInstalled(r) => match r {
                Ok(m) => self.info(m),
                Err(e) => self.err(e),
            },
        }
    }

    /// The open review of the tab at `workdir`, if it's still the one `generation` was for.
    fn file_view_for(&mut self, workdir: &std::path::Path, generation: u64) -> Option<&mut crate::file_view::FileView> {
        self.rv.as_mut().filter(|rv| rv.repo.workdir == workdir).and_then(|rv| rv.file_view.as_mut()).filter(|f| f.generation == generation)
    }

    fn review_for(&mut self, workdir: &std::path::Path, generation: u64) -> Option<&mut crate::review::Review> {
        self.rv.as_mut().filter(|rv| rv.repo.workdir == workdir).and_then(|rv| rv.review.as_mut()).filter(|r| r.generation == generation)
    }

    /// Load the reviewed pull request again (new comments, states).
    fn reload_review_pr(&mut self) {
        let Some(rv) = &self.rv else { return };
        let (Some(r), Some(gh)) = (&rv.review, rv.github.clone()) else { return };
        let Some(n) = r.pr else { return };
        let (workdir, generation) = (rv.repo.workdir.clone(), r.generation);
        self.jobs.spawn(move || Msg::ReviewPr { workdir, generation, result: gh.pr_by_number(n).map_err(|e| e.0) });
    }

    fn on_update_checked(&mut self, manual: bool, result: Result<Option<Release>, String>) {
        match &result {
            Err(e) => margin_core::log_warn!("update check failed: {e}"),
            Ok(Some(r)) => margin_core::log_info!("update check: latest is {} (this is {})", r.version, env!("CARGO_PKG_VERSION")),
            Ok(None) => margin_core::log_info!("update check: no release found"),
        }
        match result {
            Err(e) => {
                if manual {
                    self.err(&e);
                }
                self.update = UpdateState::Failed(e);
            }
            Ok(Some(r)) if update::is_newer(&r.version, env!("CARGO_PKG_VERSION")) => {
                let auto = self.settings.update_auto && r.package.is_some() && update::can_install().is_ok();
                if manual && !auto {
                    self.info(tf!("Margin {version} is available", version = r.version));
                }
                self.update = UpdateState::Available(r);
                if auto {
                    self.handle(Action::DownloadUpdate);
                }
            }
            Ok(_) => {
                if manual {
                    self.info(tf!("Margin {version} is up to date", version = env!("CARGO_PKG_VERSION")));
                }
                self.update = UpdateState::UpToDate;
            }
        }
    }

    fn dialogs(&mut self, ctx: &egui::Context) {
        // the changed files, for the stash dialog: (path, staged, untracked)
        let stash_files: Vec<(String, bool, bool)> = match (&self.dialog, &self.rv) {
            (Some(Dialog::Stash { .. }), Some(rv)) => rv.snap.as_ref().map_or(vec![], |s| s.status.files.iter().filter(|f| !f.conflicted).map(|f| (f.path.clone(), f.is_staged(), f.is_untracked())).collect()),
            _ => vec![],
        };
        let Some(d) = &mut self.dialog else { return };
        let mut run: Option<Action> = None;
        let mut close = false;
        let modal = egui::Modal::new(egui::Id::unique("dialog")).show(ctx, |ui| {
            ui.set_width(380.0);
            match d {
                Dialog::Confirm { msg, action } => {
                    ui.label(msg.as_str());
                    ui.add_space(8.0);
                    // Name the button after what it does; destructive ones in red.
                    let (label, danger) = match action {
                        Action::DeleteNote(_) | Action::DeleteBranch { .. } | Action::StashDrop(_) => (tr("Delete"), true),
                        Action::Discard(_) => (tr("Discard"), true),
                        Action::Hunk { op: HunkOp::Discard, .. } => (tr("Discard"), true),
                        Action::Reset(_, ResetMode::Hard) => (tr("Reset"), true),
                        _ => ("OK", false),
                    };
                    ui.horizontal(|ui| {
                        let text = if danger { egui::RichText::new(label).color(theme::ERROR()) } else { egui::RichText::new(label) };
                        if ui.button(text).clicked() || ui.input(|i| i.key_pressed(egui::Key::Enter)) {
                            run = Some(action.clone());
                            close = true;
                        }
                        if ui.button(tr("Cancel")).clicked() {
                            close = true;
                        }
                    });
                }
                Dialog::NewBranch { name, start, switch } => {
                    ui.heading(tr("New branch"));
                    if let Some(s) = start {
                        ui.weak(format!("from {}", &s[..s.len().min(12)]));
                    }
                    let r = ui.add(egui::TextEdit::singleline(name).hint_text(tr("feature/PROJ-123-short-name")).desired_width(f32::INFINITY));
                    r.request_focus();
                    ui.checkbox(switch, tr("Check out after creating"));
                    ui.horizontal(|ui| {
                        let ok = !name.trim().is_empty();
                        if ui.add_enabled(ok, egui::Button::new(tr("Create"))).clicked() || (ok && ui.input(|i| i.key_pressed(egui::Key::Enter))) {
                            run = Some(Action::CreateBranch { name: name.trim().to_string(), start: start.clone(), switch: *switch });
                            close = true;
                        }
                        if ui.button(tr("Cancel")).clicked() {
                            close = true;
                        }
                    });
                }
                Dialog::RenameBranch { old, new } => {
                    ui.heading(tr("Rename branch"));
                    ui.weak(tf!("{old} — its branch note and task link move with it", old = old));
                    let r = ui.add(egui::TextEdit::singleline(new).desired_width(f32::INFINITY));
                    r.request_focus();
                    ui.horizontal(|ui| {
                        let ok = !new.trim().is_empty() && new.trim() != old.as_str();
                        if ui.add_enabled(ok, egui::Button::new(tr("Rename"))).clicked() || (ok && ui.input(|i| i.key_pressed(egui::Key::Enter))) {
                            run = Some(Action::RenameBranch { old: old.clone(), new: new.trim().to_string() });
                            close = true;
                        }
                        if ui.button(tr("Cancel")).clicked() {
                            close = true;
                        }
                    });
                }
                Dialog::Reattach { from, to_commit, value } => {
                    ui.heading(tr("Re-attach note"));
                    ui.weak(tf!("from {from}", from = from));
                    ui.horizontal(|ui| {
                        ui.radio_value(to_commit, true, tr("Commit note"));
                        ui.radio_value(to_commit, false, tr("Branch note"));
                    });
                    let hint = if *to_commit { tr("commit SHA or rev (e.g. HEAD~2)") } else { tr("branch name") };
                    ui.add(egui::TextEdit::singleline(value).hint_text(hint).desired_width(f32::INFINITY));
                    ui.weak(tr("If the target already has a note, this one is appended to it."));
                    ui.horizontal(|ui| {
                        let ok = !value.trim().is_empty();
                        if ui.add_enabled(ok, egui::Button::new(tr("Move"))).clicked() || (ok && ui.input(|i| i.key_pressed(egui::Key::Enter))) {
                            let kind = if *to_commit { "commit" } else { "branch" };
                            run = Some(Action::MoveNote { from: from.clone(), to: format!("{kind}:{}", value.trim()) });
                            close = true;
                        }
                        if ui.button(tr("Cancel")).clicked() {
                            close = true;
                        }
                    });
                }
                Dialog::Stash { opts, mode, picked, focus } => {
                    ui.heading(tr("Stash changes"));
                    ui.weak(tr("Put changes aside to get back to later (the sidebar's STASHES)."));
                    ui.add_space(4.0);
                    let r = ui.add(egui::TextEdit::singleline(&mut opts.message).hint_text(tr("What's in it (optional, but it helps you find it)")).desired_width(f32::INFINITY));
                    if std::mem::take(focus) {
                        r.request_focus();
                    }
                    ui.add_space(4.0);
                    let staged_n = stash_files.iter().filter(|f| f.1).count();
                    ui.radio_value(mode, StashMode::All, tfn!(stash_files.len(), "All changes ({n} file)", "All changes ({n} files)"));
                    ui.add_enabled_ui(staged_n > 0, |ui| {
                        ui.radio_value(mode, StashMode::Staged, tf!("Only staged changes ({staged_n})", staged_n = staged_n))
                            .on_hover_text(tr("Stage the hunks or files to put aside, then stash just those"))
                            .on_disabled_hover_text(tr("Nothing is staged: stage the hunks or files to put aside first"));
                    });
                    ui.radio_value(mode, StashMode::Files, tr("Only some files"));
                    if *mode == StashMode::Files {
                        egui::Frame::new().fill(theme::BG_DARK()).corner_radius(4.0).inner_margin(egui::Margin::symmetric(6, 4)).show(ui, |ui| {
                            ui.horizontal(|ui| {
                                ui.label(egui::RichText::new(format!("{} of {} picked", picked.len(), stash_files.len())).small().color(theme::TEXT_DIM()));
                                if ui.small_button(tr("All")).clicked() {
                                    *picked = stash_files.iter().map(|f| f.0.clone()).collect();
                                }
                                if ui.small_button(tr("None")).clicked() {
                                    picked.clear();
                                }
                            });
                            egui::ScrollArea::vertical().max_height(180.0).show(ui, |ui| {
                                for (path, _, untracked) in &stash_files {
                                    let mut on = picked.contains(path);
                                    let label = if *untracked { tf!("{path}  (new)", path = path) } else { path.clone() };
                                    if ui.checkbox(&mut on, label).changed() {
                                        if on {
                                            picked.push(path.clone());
                                        } else {
                                            picked.retain(|p| p != path);
                                        }
                                    }
                                }
                            });
                        });
                    }
                    if *mode != StashMode::Staged {
                        ui.checkbox(&mut opts.untracked, tr("Include new (untracked) files"));
                    }
                    if *mode == StashMode::All {
                        ui.checkbox(&mut opts.keep_staged, tr("Keep staged changes in place too")).on_hover_text(tr("Stash everything, but leave what's staged in the working directory (--keep-index)"));
                    }
                    ui.add_space(6.0);
                    ui.horizontal(|ui| {
                        let ok = *mode != StashMode::Files || !picked.is_empty();
                        if ui.add_enabled(ok, egui::Button::new(tr("Stash"))).clicked() || (ok && ui.input(|i| i.key_pressed(egui::Key::Enter))) {
                            let mut o = opts.clone();
                            o.staged_only = *mode == StashMode::Staged;
                            o.paths = if *mode == StashMode::Files { picked.clone() } else { vec![] };
                            if *mode != StashMode::All {
                                o.keep_staged = false;
                            }
                            run = Some(Action::StashWith(o));
                            close = true;
                        }
                        if ui.button(tr("Cancel")).clicked() {
                            close = true;
                        }
                    });
                }
                Dialog::CleanupConfirm { base, items, remote, worktrees, delete_remote } => {
                    // A plain question, the one answer that matters (will
                    // anything be lost?), the totals, then each branch and why.
                    ui.set_width(520.0);
                    let n = items.len();
                    let ok = items.iter().filter(|i| i.1).count();
                    let risky = n - ok;
                    ui.horizontal(|ui| {
                        let (rect, _) = ui.allocate_exact_size(egui::vec2(34.0, 34.0), egui::Sense::hover());
                        ui.painter().circle_filled(rect.center(), 17.0, theme::ERROR().gamma_multiply(0.18));
                        crate::icons::paint(ui.painter(), crate::icons::Icon::GitBranch, egui::Rect::from_center_size(rect.center(), egui::vec2(16.0, 16.0)), theme::ERROR());
                        ui.vertical(|ui| {
                            ui.label(egui::RichText::new(tfn!(n, "Delete {n} branch?", "Delete {n} branches?")).size(18.0).strong());
                            if risky > 0 {
                                ui.horizontal_wrapped(|ui| {
                                    ui.label(egui::RichText::new(tf!("{risky} of them would lose work or files that exist nowhere else.", risky = risky)).color(theme::ERROR()).strong());
                                    if ok > 0 {
                                        ui.label(egui::RichText::new(tfn!(ok, "The rest is already in {base}.", "The rest are already in {base}.", base = base)).color(theme::TEXT_DIM()));
                                    }
                                });
                            } else {
                                ui.label(egui::RichText::new(tf!("Nothing will be lost: every change is already in {base}.", base = base)).color(theme::TEXT_DIM()));
                            }
                        });
                    });
                    ui.add_space(8.0);
                    // the totals
                    ui.columns(3, |cols| {
                        let tile = |ui: &mut egui::Ui, v: usize, label: &str, color: egui::Color32| {
                            egui::Frame::new().stroke(egui::Stroke::new(1.0, theme::HOVER())).corner_radius(6).inner_margin(egui::Margin::symmetric(10, 6)).show(ui, |ui| {
                                ui.set_width(ui.available_width());
                                ui.label(egui::RichText::new(v.to_string()).size(20.0).strong().color(color));
                                ui.add(egui::Label::new(egui::RichText::new(label).small().color(theme::TEXT_DIM())).truncate());
                            });
                        };
                        tile(&mut cols[0], ok, tr("nothing lost"), theme::ADDED());
                        tile(&mut cols[1], risky, tr("would lose something"), if risky > 0 { theme::ERROR() } else { theme::ADDED() });
                        tile(&mut cols[2], remote.len(), tr("on the remote too, for good"), if remote.is_empty() { theme::ADDED() } else { theme::ACCENT() });
                    });
                    ui.add_space(8.0);
                    egui::ScrollArea::vertical().max_height(300.0).auto_shrink([false, true]).show(ui, |ui| {
                        let card = |ui: &mut egui::Ui, title: &str, sub: &str, edge: egui::Color32, rows: Vec<&(String, bool, String)>| {
                            if rows.is_empty() {
                                return;
                            }
                            egui::Frame::new().stroke(egui::Stroke::new(1.0, theme::HOVER())).corner_radius(6).show(ui, |ui| {
                                ui.set_width(ui.available_width());
                                let top = ui.cursor().top();
                                egui::Frame::new().fill(theme::BG_DARK()).inner_margin(egui::Margin::symmetric(10, 5)).show(ui, |ui| {
                                    ui.set_width(ui.available_width());
                                    ui.horizontal(|ui| {
                                        ui.label(egui::RichText::new(format!("{title} · {}", rows.len())).strong());
                                        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| ui.label(egui::RichText::new(sub).small().color(theme::TEXT_DIM())));
                                    });
                                });
                                for (name, safe, why) in rows {
                                    egui::Frame::new().inner_margin(egui::Margin::symmetric(10, 4)).show(ui, |ui| {
                                        ui.horizontal_top(|ui| {
                                            ui.label(egui::RichText::new(if *safe { "✓" } else { "●" }).color(if *safe { theme::ADDED() } else { theme::ERROR() }).strong());
                                            ui.vertical(|ui| {
                                                ui.label(egui::RichText::new(name).monospace());
                                                ui.add(egui::Label::new(egui::RichText::new(why).small().color(theme::TEXT_DIM())).wrap());
                                            });
                                        });
                                    });
                                }
                                // the coloured edge
                                let r = ui.min_rect();
                                ui.painter().rect_filled(egui::Rect::from_min_max(egui::pos2(r.left(), top), egui::pos2(r.left() + 3.0, r.bottom())), 0.0, edge);
                            });
                            ui.add_space(8.0);
                        };
                        if !worktrees.is_empty() {
                            egui::Frame::new().fill(theme::ACCENT().gamma_multiply(0.08)).stroke(egui::Stroke::new(1.0, theme::ACCENT().gamma_multiply(0.6))).corner_radius(6).inner_margin(egui::Margin::symmetric(10, 6)).show(ui, |ui| {
                                ui.set_width(ui.available_width());
                                ui.label(egui::RichText::new(tf!("Worktree folders removed · {n} (Undo brings the branches back, not the folders)", n = worktrees.len())).color(theme::ACCENT()).strong());
                                for (path, precious, open) in worktrees.iter() {
                                    ui.horizontal_wrapped(|ui| {
                                        ui.add(egui::Label::new(egui::RichText::new(tilde(path)).monospace().small()).truncate());
                                        if *open {
                                            crate::cleanup::pill(ui, tr("its tab closes"), theme::lane(1));
                                        }
                                    });
                                    if !precious.is_empty() {
                                        ui.label(egui::RichText::new(tf!("    deleted for good (ignored by git): {files}", files = precious.join(", "))).small().color(theme::ERROR()));
                                    }
                                }
                            });
                            ui.add_space(6.0);
                        }
                        if !remote.is_empty() {
                            egui::Frame::new().fill(theme::ERROR().gamma_multiply(0.08)).stroke(egui::Stroke::new(1.0, theme::ERROR().gamma_multiply(0.6))).corner_radius(6).inner_margin(egui::Margin::symmetric(10, 6)).show(ui, |ui| {
                                ui.set_width(ui.available_width());
                                ui.label(egui::RichText::new(tr("Also deleted on the remote (can't be undone from Margin)")).color(theme::ERROR()).strong());
                                for r in remote.iter() {
                                    ui.label(egui::RichText::new(r).monospace());
                                }
                            });
                            ui.add_space(6.0);
                        }
                        card(ui, &tf!("Already in {base}", base = base), tr("safe to delete"), theme::ADDED(), items.iter().filter(|i| i.1).collect());
                        card(ui, tr("Would lose something"), tr("read each reason"), theme::ERROR(), items.iter().filter(|i| !i.1).collect());
                        let undo = if cfg!(target_os = "macos") { "⌘Z" } else { "Ctrl+Z" };
                        ui.label(egui::RichText::new(tf!("Local branches come back with Undo ({undo}). Notes on them move to Detached notes.", undo = undo)).small().color(theme::TEXT_DIM()));
                    });
                    ui.add_space(8.0);
                    ui.separator();
                    ui.horizontal(|ui| {
                        ui.label(egui::RichText::new(tr("Esc to cancel")).small().color(theme::TEXT_DIM()));
                        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                            let go = egui::Button::new(egui::RichText::new(tfn!(n, "Delete {n} branch", "Delete {n} branches")).color(egui::Color32::WHITE).strong()).fill(theme::ERROR()).min_size(egui::vec2(0.0, 28.0));
                            if ui.add(go).clicked() {
                                run = Some(Action::CleanupDelete { base: base.clone(), names: items.iter().map(|i| i.0.clone()).collect(), remote: *delete_remote });
                                close = true;
                            }
                            if ui.add(egui::Button::new(tr("Review again")).min_size(egui::vec2(0.0, 28.0))).clicked() {
                                close = true;
                            }
                        });
                    });
                }
                Dialog::Fixup { targets, staged } => {
                    ui.heading(tr("Fix up a commit"));
                    let files = if *staged == 1 { tr("the staged file").to_string() } else { tf!("the {staged} staged files", staged = staged) };
                    ui.label(egui::RichText::new(tf!("Fold {files} into an earlier commit of this branch. It keeps its message; the commits after it are replayed on top.", files = files)).small().color(theme::TEXT_DIM()));
                    ui.add_space(6.0);
                    match targets {
                        None => {
                            ui.horizontal(|ui| {
                                ui.spinner();
                                ui.weak(tr("Reading the branch…"));
                            });
                        }
                        Some(Err(e)) => {
                            ui.colored_label(theme::ERROR(), e.as_str());
                        }
                        Some(Ok(list)) if list.is_empty() => {
                            ui.weak(tr("No commits to fold into (the branch starts with a merge)."));
                        }
                        Some(Ok(list)) => {
                            let now = margin_core::time_now();
                            egui::ScrollArea::vertical().max_height(320.0).auto_shrink([false, true]).show(ui, |ui| {
                                for t in list.iter() {
                                    let c = &t.item;
                                    let id = egui::Id::unique(("fixup", c.id.as_str()));
                                    let (resp, _) = crate::review::entry_block(ui, id, false, None, |ui| {
                                        ui.horizontal(|ui| {
                                            ui.add(egui::Label::new(&c.subject).truncate());
                                        });
                                        ui.horizontal(|ui| {
                                            ui.label(egui::RichText::new(format!("{} · {} · {}", &c.id[..8], c.author, crate::commit_list::rel_time(now, c.time))).small().color(theme::TEXT_DIM()));
                                            if t.touches {
                                                ui.label(egui::RichText::new(tr("changed these files")).small().color(theme::ADDED()))
                                                    .on_hover_text(tr("This commit changed a file you staged: likely the one to fix"));
                                            }
                                            if c.pushed {
                                                ui.label(egui::RichText::new("pushed").small().color(theme::ACCENT()));
                                            }
                                        });
                                    });
                                    let resp = if c.pushed { resp.on_hover_text(tr("Already on a remote branch: folding into it rewrites it and the commits after it, so you'll need to force-push")) } else { resp };
                                    if resp.clicked() {
                                        let short = c.id[..8].to_string();
                                        run = Some(if c.pushed {
                                            Action::Confirm {
                                                msg: tf!("{short} “{subject}” is already pushed. Folding into it rewrites it and the commits after it; you'll need to force-push (with lease). Continue?", short = short, subject = c.subject),
                                                action: Box::new(Action::Fixup(c.id.clone())),
                                            }
                                        } else {
                                            Action::Fixup(c.id.clone())
                                        });
                                        close = true;
                                    }
                                }
                            });
                        }
                    }
                    ui.add_space(6.0);
                    if ui.button(tr("Cancel")).clicked() {
                        close = true;
                    }
                }
                Dialog::StashBranch { stash, name } => {
                    ui.heading(tr("New branch from stash"));
                    ui.weak(tf!("{stash}: a branch at the commit it was made on, checked out, with the stash applied (and removed if it applies cleanly)", stash = stash));
                    let r = ui.add(egui::TextEdit::singleline(name).hint_text(tr("feature/PROJ-123-short-name")).desired_width(f32::INFINITY));
                    r.request_focus();
                    ui.horizontal(|ui| {
                        let ok = !name.trim().is_empty();
                        if ui.add_enabled(ok, egui::Button::new(tr("Create"))).clicked() || (ok && ui.input(|i| i.key_pressed(egui::Key::Enter))) {
                            let (b, st) = (name.trim().to_string(), stash.clone());
                            run = Some(Action::RunGit { label: "Branch from stash".into(), f: Arc::new(move |r| r.stash_branch(&b, &st).map(|_| String::new())) });
                            close = true;
                        }
                        if ui.button(tr("Cancel")).clicked() {
                            close = true;
                        }
                    });
                }
                Dialog::LinkTask { branch, key } => {
                    ui.heading(tr("Link task"));
                    ui.weak(tf!("branch {branch}", branch = branch));
                    ui.add(egui::TextEdit::singleline(key).hint_text(tr("PROJ-123 (empty = infer from branch name)")).desired_width(f32::INFINITY));
                    ui.horizontal(|ui| {
                        if ui.button(tr("Save")).clicked() || ui.input(|i| i.key_pressed(egui::Key::Enter)) {
                            let k = key.trim();
                            run = Some(Action::LinkTask { branch: branch.clone(), key: (!k.is_empty()).then(|| k.to_string()) });
                            close = true;
                        }
                        if ui.button(tr("Cancel")).clicked() {
                            close = true;
                        }
                    });
                }
            }
        });
        if modal.should_close() {
            close = true;
        }
        if close {
            self.dialog = None;
        }
        if let Some(a) = run {
            self.handle(a);
        }
    }

    fn welcome(&mut self, ui: &mut egui::Ui) -> Vec<Action> {
        let mut actions = vec![];
        egui::CentralPanel::default().show(ui, |ui| {
            ui.add_space(40.0);
            ui.vertical_centered(|ui| {
                ui.heading(tr("Margin"));
                ui.weak(tr("git + notes + tasks"));
                ui.add_space(20.0);
                ui.horizontal(|ui| {
                    ui.add(egui::TextEdit::singleline(&mut self.open_path).hint_text("/path/to/repo").desired_width(360.0));
                    if ui.button(tr("Open")).clicked() || ui.input(|i| i.key_pressed(egui::Key::Enter)) {
                        actions.push(Action::OpenRepo(PathBuf::from(self.open_path.trim())));
                    }
                    if crate::platform::can_pick_folder() && ui.button(tr("Browse…")).clicked() {
                        actions.push(Action::OpenFolderDialog);
                    }
                });
                ui.add_space(16.0);
                for r in self.state.recent_repos.clone() {
                    if ui.link(&r).clicked() {
                        actions.push(Action::OpenRepo(PathBuf::from(r)));
                    }
                }
            });
        });
        actions
    }

    /// Single top toolbar:
    /// [repo ▾] [branch ▾] [‹][›]      [Commands ⌘P][Search commits]      status … [Pull ↓n][Push ↑n]
    fn toolbar(&mut self, ui: &mut egui::Ui, actions: &mut Vec<Action>) {
        let tabs = self.tabs();
        let recent = self.recent_closed(&tabs);
        let Some(rv) = &mut self.rv else { return };
        let busy = self.busy.clone();
        let working = rv.loading || self.jobs.in_flight > 0;
        egui::Panel::top("toolbar").show(ui, |ui| {
            let h = ui.spacing().interact_size.y + 8.0;
            let (row, _) = ui.allocate_exact_size(egui::vec2(ui.available_width(), h), egui::Sense::hover());
            let bar = |ui: &mut egui::Ui, layout: egui::Layout, rect: egui::Rect| ui.new_child(egui::UiBuilder::new().max_rect(rect).layout(layout));
            let left_to_right = egui::Layout::left_to_right(egui::Align::Center);
            let right_to_left = egui::Layout::right_to_left(egui::Align::Center);

            // ---- left: repository menu, branch switcher, back/forward
            let mut left = bar(ui, left_to_right, row);
            // Directory menu: open tabs (switch / ×), recent, open, reveal, close.
            // (icon, name, ▾: these two buttons open menus)
            let isz = left.text_style_height(&egui::TextStyle::Body) - 1.0;
            let menu_label = |ui: &egui::Ui, icon: crate::icons::Icon, text: &str, color: egui::Color32| {
                egui::Atoms::new((
                    crate::icons::image(ui.ctx(), icon, isz, color),
                    egui::RichText::new(text).color(color),
                    egui::RichText::new("▾").small().color(theme::TEXT_DIM()),
                ))
            };
            let title = menu_label(&left, crate::icons::Icon::Repo, &rv.repo.name(), theme::TEXT());
            let menu = left.menu_button(title, |ui| {
                ui.set_min_width(260.0);
                ui.label(egui::RichText::new(tr("OPEN")).small().strong().color(theme::TEXT_DIM()));
                for (i, (path, name, active)) in tabs.iter().enumerate() {
                    let (mut switch, mut close) = (false, false);
                    egui::Sides::new().show(
                        ui,
                        |ui| {
                            // (inside Sides the row starts 3 points left of the menu's buttons)
                            ui.add_space(3.0);
                            let r = ui.add(egui::Button::new(mark_atoms(name, None)).frame(false));
                            mark_dot(ui, &r, *active);
                            if r.on_hover_text(path.display().to_string()).clicked() {
                                switch = true;
                                ui.close();
                            }
                        },
                        |ui| {
                            close = ui.small_button("×").on_hover_text(tr("Close tab")).clicked();
                        },
                    );
                    if switch {
                        actions.push(Action::SwitchTab(i));
                    }
                    if close {
                        actions.push(Action::CloseTab(i));
                    }
                }
                if !recent.is_empty() {
                    ui.separator();
                    ui.label(egui::RichText::new(tr("RECENT")).small().strong().color(theme::TEXT_DIM()));
                }
                for r in &recent {
                    let name = std::path::Path::new(r).file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
                    if ui.button(mark_atoms(&name, None)).on_hover_text(r).clicked() {
                        actions.push(Action::OpenRepo(PathBuf::from(r)));
                        ui.close();
                    }
                }
                ui.separator();
                if ui.button(mark_atoms(tr("Repository settings…"), None)).on_hover_text(tr("Tasks, notes sync and history for this repository")).clicked() {
                    actions.push(Action::OpenRepoSettings);
                    ui.close();
                }
                ui.separator();
                if ui.button(mark_atoms(tr("Open folder…"), None)).clicked() {
                    actions.push(Action::OpenFolderDialog);
                    ui.close();
                }
                let wd = rv.repo.workdir.clone();
                if ui.button(mark_atoms(crate::platform::REVEAL_LABEL, None)).clicked() {
                    actions.push(Action::OpenPath { path: wd.clone(), terminal: false });
                    ui.close();
                }
                if ui.button(mark_atoms(tr("Open in Terminal"), None)).clicked() {
                    actions.push(Action::OpenPath { path: wd, terminal: true });
                    ui.close();
                }
                ui.separator();
                if ui.button(mark_atoms(tr("Close tab"), None)).clicked() {
                    actions.push(Action::CloseRepo);
                    ui.close();
                }
            });
            menu.response.on_hover_text(tr("Switch directory (Ctrl+Tab, or ⌘P → Change directory)"));
            if let Some(snap) = &rv.snap {
                let branch = snap.status.branch.clone().unwrap_or_else(|| "(detached HEAD)".into());
                // long names shortened in the middle (the full one on hover)
                let short = crate::path_elide::elide_name(&branch, 28);
                let label = menu_label(&left, crate::icons::Icon::GitBranch, &short, theme::ACCENT());
                left.menu_button(label, |ui| {
                    ui.set_min_width(220.0);
                    egui::ScrollArea::vertical().max_height(360.0).show(ui, |ui| {
                        // Same prefix groups as the sidebar; groups are submenus.
                        let tree = crate::branch_tree::build(
                            snap.refs.iter().filter(|r| r.kind == margin_core::git::RefKind::Local).map(|r| (r.name.clone(), r)).collect(),
                        );
                        branch_menu(ui, &tree, actions);
                    });
                    ui.separator();
                    if ui.button(mark_atoms(tr("New branch…"), None)).clicked() {
                        actions.push(Action::NewBranchDialog { start: None, name: String::new() });
                        ui.close();
                    }
                    if ui.button(mark_atoms(tr("More branch commands…"), None)).clicked() {
                        actions.push(Action::OpenPaletteWith("branch".into()));
                        ui.close();
                    }
                })
                .response
                .on_hover_text(tf!("{branch}\nSwitch branch", branch = branch));
                if let Some(op) = snap.pending_op {
                    let r = left.add(egui::Button::new(egui::RichText::new(tf!("{op} in progress", op = crate::i18n::tr_dyn(op))).color(theme::ERROR())).small());
                    let conflicted = snap.status.files.iter().any(|f| f.conflicted);
                    if conflicted {
                        if r.on_hover_text(tr("Resolve the conflicts, then continue or abort")).clicked() {
                            actions.push(Action::OpenConflicts(None));
                        }
                    } else if r.on_hover_text(tr("Continue / skip / abort")).clicked() {
                        actions.push(Action::OpenPaletteWith(op.to_string()));
                    }
                }
            }
            left.add_space(4.0);
            let mod_key = if cfg!(target_os = "macos") { "⌘" } else { "Ctrl+" };
            let can_back = rv.hist_pos > 0;
            let can_fwd = rv.hist_pos + 1 < rv.history.len();
            // square buttons, as tall as the menus beside them
            let sq = egui::vec2(left.spacing().interact_size.y, left.spacing().interact_size.y);
            let nav = |icon| egui::Button::image(crate::icons::image(left.ctx(), icon, isz, theme::TEXT())).image_tint_follows_text_color(true).min_size(sq);
            let (back, fwd) = (nav(crate::icons::Icon::ChevronLeft), nav(crate::icons::Icon::ChevronRight));
            if left.add_enabled(can_back, back).on_hover_text(tf!("Back ({mod_key}[)", mod_key = mod_key)).clicked() {
                actions.push(Action::NavBack);
            }
            if left.add_enabled(can_fwd, fwd).on_hover_text(tf!("Forward ({mod_key}])", mod_key = mod_key)).clicked() {
                actions.push(Action::NavForward);
            }
            // View (macOS has it in the menu bar): panels and sidebar sections
            if !cfg!(target_os = "macos") {
                left.add_space(4.0);
                let (state, focus) = (&self.state, self.focus_diff);
                left.menu_button(tr("View ▾"), |ui| crate::view::menu(ui, state, focus, actions))
                    .response
                    .on_hover_text(tr("Show or hide the sidebar, history, details, notes, and sidebar sections"));
            }
            // Focus on diff hides everything else: always offer the way back
            if self.focus_diff {
                left.add_space(4.0);
                let key = if cfg!(target_os = "macos") { "⇧⌘↩" } else { "Ctrl+Shift+Enter" };
                if crate::widgets::primary_button(&mut left, tr("Exit focus")).on_hover_text(tf!("Bring back the sidebar, history and notes ({key})", key = key)).clicked() {
                    actions.push(Action::ToggleFocusDiff);
                }
            }
            let left_end = left.min_rect().right();

            // ---- right: pull / push with counts
            let mut right = bar(ui, right_to_left, row);
            let (ahead, behind) = rv.snap.as_ref().map(|s| (s.status.ahead, s.status.behind)).unwrap_or((0, 0));
            let fetching = busy.as_deref() == Some("Fetch");
            right.add_enabled_ui(busy.is_none(), |ui| {
                let isz = ui.text_style_height(&egui::TextStyle::Body) - 1.0;
                let push_tip = if ahead > 0 { tfn!(ahead, "Push the current branch: {n} commit not on the remote yet (sets upstream if missing)", "Push the current branch: {n} commits not on the remote yet (sets upstream if missing)") } else { tr("Push the current branch (sets upstream if missing)").into() };
                if count_button(ui, crate::icons::Icon::ArrowUp, tr("Push"), ahead, false, isz).on_hover_text(push_tip).clicked() {
                    actions.push(Action::Push { force: false });
                }
                let pull_tip = if behind > 0 { tfn!(behind, "Pull {n} commit from the remote (fetch + merge/rebase per your git config)", "Pull {n} commits from the remote (fetch + merge/rebase per your git config)") } else { tr("Pull (fetch + merge/rebase per your git config)").into() };
                if count_button(ui, crate::icons::Icon::ArrowDown, tr("Pull"), behind, true, isz).on_hover_text(pull_tip).clicked() {
                    actions.push(Action::Pull);
                }
                // Split button: [Fetch][▾]
                ui.scope(|ui| {
                    ui.spacing_mut().item_spacing.x = 1.0;
                    let auto = self.settings.auto_fetch;
                    let mins = self.settings.auto_fetch_minutes;
                    let last = rv.last_fetch.map(ago).unwrap_or_else(|| tr("never").into());
                    ui.menu_button("▾", |ui| {
                        ui.set_min_width(230.0);
                        if ui.button(tr("Fetch now")).clicked() {
                            actions.push(Action::Fetch);
                            ui.close();
                        }
                        if ui.button(tr("Fetch a remote…")).clicked() {
                            actions.push(Action::OpenPaletteWith(tr("fetch remote").into()));
                            ui.close();
                        }
                        ui.separator();
                        let mut on = auto;
                        if ui.checkbox(&mut on, tf!("Auto-fetch every {mins} min", mins = mins)).clicked() {
                            actions.push(Action::ToggleAutoFetch);
                            ui.close();
                        }
                        if ui.button(tr("Fetch settings…")).clicked() {
                            actions.push(Action::OpenSettings);
                            ui.close();
                        }
                        ui.separator();
                        ui.weak(tf!("Last fetched: {last}", last = last));
                    })
                    .response
                    .on_hover_text(tr("Fetch options"));
                    let tip = if auto {
                        tf!("Fetch all remotes (prune)\nLast fetched: {last} · auto every {mins} min", last = last, mins = mins)
                    } else {
                        tf!("Fetch all remotes (prune)\nLast fetched: {last} · auto-fetch off", last = last)
                    };
                    if fetch_button(ui, auto, fetching, isz).on_hover_text(tip).clicked() {
                        actions.push(Action::Fetch);
                    }
                });
            });
            // a new Margin: ready to install, or available to download
            match &self.update {
                UpdateState::Ready(r, _) => {
                    let tip = tf!("Margin {version} is downloaded. Restart now, or it installs when you quit.", version = r.version);
                    if crate::widgets::primary_button(&mut right, tr("Restart to update")).on_hover_text(tip).clicked() {
                        actions.push(Action::RestartToUpdate { background: false });
                    }
                }
                UpdateState::Available(r) => {
                    if right.button(tf!("Update to {version}", version = r.version)).on_hover_text(tr("Download and install the new version")).clicked() {
                        actions.push(Action::DownloadUpdate);
                    }
                }
                _ => {}
            }
            let right_start = right.min_rect().left();

            // ---- center: command palette + commit search, centred in the window
            // Between the left and right groups, never over them: the
            // palette button and the search box shrink when space is short.
            let gap = 12.0;
            let k = (ui.style().text_styles[&egui::TextStyle::Body].size / 13.0).max(1.0);
            // leave room for a status message / spinner when there is one
            let has_status = self.status_line.is_some() || busy.is_some() || working;
            // (a message gets the room it needs, up to a point; the search box gives way)
            let status_room = match &self.status_line {
                Some((m, _)) => {
                    let font = egui::TextStyle::Body.resolve(ui.style());
                    let w = ui.fonts_mut(|f| f.layout_no_wrap(m.lines().next().unwrap_or("").to_string(), font, theme::TEXT()).size().x);
                    (w + 40.0).clamp(150.0 * k, 440.0 * k)
                }
                None if has_status => 150.0 * k,
                None => 0.0,
            };
            let avail = (right_start - left_end - 2.0 * gap - status_room).max(0.0);
            let key = if cfg!(target_os = "macos") { "⌘P" } else { "Ctrl+P" };
            // (no room at all: no button; Ctrl+P and the menu still open it)
            let (palette_label, palette_w) = if avail >= 300.0 * k {
                (tr("Commands"), 150.0 * k)
            } else if avail >= 66.0 * k {
                ("", 58.0 * k)
            } else {
                ("", -8.0)
            };
            let search_w = (avail - palette_w - 8.0).clamp(0.0, 320.0 * k);
            let center_w = palette_w + 8.0 + search_w;
            let x0 = (row.center().x - center_w / 2.0).min(right_start - gap - status_room - center_w).max(left_end + gap);
            let center_rect = egui::Rect::from_min_size(egui::pos2(x0, row.top()), egui::vec2(center_w, row.height()));
            let mut center = bar(ui, left_to_right, center_rect);
            if palette_w > 0.0 {
                // "Commands" and the shortcut as key caps, like the palette's rows
                let small = egui::TextStyle::Small.resolve(center.style());
                let caps_w = crate::palette::keycaps_width(&center, key, &small);
                let caps_id = egui::IdSalt::new("palette-keys");
                let caps = egui::Atom::custom(caps_id, egui::vec2(caps_w, center.text_style_height(&egui::TextStyle::Body)));
                let atoms = if palette_label.is_empty() { egui::Atoms::new(caps) } else { egui::Atoms::new((palette_label, caps)) };
                let r = egui::Button::new(atoms).min_size(egui::vec2(palette_w, center.spacing().interact_size.y)).atom_ui(&mut center);
                if let Some(cr) = r.rect(caps_id) {
                    crate::palette::keycaps_right(center.painter(), cr.right(), cr.center().y, key, &small);
                }
                if r.response.on_hover_text(tf!("Command palette: every git action ({key})", key = key)).clicked() {
                    actions.push(Action::OpenPalette);
                }
            }
            // the longest hint that fits the box (the filters are in its tooltip)
            let font = egui::TextStyle::Body.resolve(center.style());
            let hint = [tr("Search commits — author:, task:, after:…"), tr("Search commits — author:, task:…"), tr("Search commits"), tr("Search…")]
                .into_iter()
                .find(|h| center.fonts_mut(|f| f.layout_no_wrap(h.to_string(), font.clone(), theme::TEXT()).size().x) + 16.0 <= search_w)
                .unwrap_or("");
            let search = if search_w >= 60.0 {
                Some(crate::search::search_box(&mut center, rv, search_w, hint).on_hover_text(crate::search::help()))
            } else {
                None
            };
            if std::mem::take(&mut self.focus_search) {
                match search {
                    Some(s) => s.request_focus(),
                    // no room for the box: search from the palette instead
                    None => actions.push(Action::OpenPalette),
                }
            }

            // ---- status (between centre and Pull/Push): spinner, message, Undo
            let status_rect = egui::Rect::from_min_max(egui::pos2(center_rect.right() + gap, row.top()), egui::pos2(right_start - 8.0, row.bottom()));
            if status_rect.width() > 24.0 {
                let mut st = bar(ui, right_to_left, status_rect);
                // never drawn outside its gap (over the search box or Fetch)
                st.set_clip_rect(status_rect.intersect(st.clip_rect()));
                // right to left: spinner next to Fetch, then the text, cut to fit
                if busy.is_some() || working {
                    st.spinner();
                }
                if let Some(redo) = self.status_git {
                    let next = if redo { rv.redo.last() } else { rv.undo.last() };
                    if let Some(p) = next {
                        let tip = format!("{} “{}”: {}\n({})", if redo { tr("Redo") } else { tr("Undo") }, p.label, if redo { p.describe_redo() } else { p.describe_undo() }, if redo { keys("⌘⇧Z", "Ctrl+Shift+Z") } else { keys("⌘Z", "Ctrl+Z") });
                        if st.small_button(if redo { tr("Redo") } else { tr("Undo") }).on_hover_text(tip).clicked() {
                            actions.push(if redo { Action::RedoGit } else { Action::UndoGit });
                        }
                    }
                }
                if !self.status_undo.is_empty() && st.small_button(tr("Undo")).clicked() {
                    for id in self.status_undo.drain(..) {
                        actions.push(Action::UndoReattach(id));
                    }
                }
                // the message, else what's running ("Fetching…")
                let text = match (&self.status_line, &busy) {
                    (Some((m, err)), _) => Some((m.clone(), if *err { theme::ERROR() } else { theme::TEXT_DIM() }, true)),
                    (None, Some(b)) => Some((format!("{}…", crate::i18n::tr_dyn(b)), theme::TEXT_DIM(), false)),
                    _ => None,
                };
                if let Some((m, color, dismiss)) = text {
                    let first = m.lines().next().unwrap_or("").to_string();
                    let tip = if dismiss { tf!("{m}\n\n(click to dismiss)", m = m) } else { m.clone() };
                    let resp = st.add(egui::Label::new(egui::RichText::new(first).color(color)).truncate().sense(egui::Sense::click())).on_hover_text(tip);
                    if dismiss && resp.clicked() {
                        self.status_line = None;
                        self.status_undo.clear();
                    }
                }
            }
        });
    }
}

impl eframe::App for MarginApp {
    fn ui(&mut self, ui: &mut egui::Ui, _frame: &mut eframe::Frame) {
        let ctx = ui.ctx().clone();
        // a diff the pointer was over last frame takes ⌘F (find in the diff)
        self.diff_hovered = ctx.data_mut(|d| d.remove_temp::<bool>(egui::Id::unique(crate::diff_view::DIFF_HOVERED))).unwrap_or(false);
        // @mention suggestions: this repository's GitHub, and the reviewed pull request's people
        if let Ok(mut d) = self.mentions.lock() {
            let repo = self.rv.as_ref().map(|rv| rv.repo.workdir.display().to_string()).unwrap_or_default();
            let pr = self.rv.as_ref().and_then(|rv| rv.review.as_ref()).and_then(|r| r.pr).unwrap_or(0);
            let scope = format!("{repo}#{pr}");
            if d.scope != scope {
                if d.scope.rsplit_once('#').map(|x| x.0) != Some(repo.as_str()) {
                    // another repository: GitHub's answers were for the old one
                    *d = crate::mention::Directory::default();
                }
                d.scope = scope;
                d.local.clear();
            }
            d.online = self.rv.as_ref().is_some_and(|rv| rv.github.is_some());
            if d.local.is_empty()
                && let Some(det) = self.rv.as_ref().and_then(|rv| rv.review.as_ref()).and_then(|r| r.detail.as_ref())
            {
                d.local = crate::mention::people(det);
            }
        }
        crate::mention::install(&ctx, &self.mentions);
        for m in self.jobs.poll() {
            self.on_msg(m);
        }
        if let Some(s) = self.pending_copy.take() {
            ctx.copy_text(s);
        }
        // Native menu bar (macOS): keep it current, then run what was chosen.
        let tabs = self.tabs();
        let recent = self.recent_closed(&tabs);
        self.menu.update(&recent, self.rv.is_some(), &self.state.hidden_views, self.focus_diff, self.overview);
        for cmd in self.menu.poll() {
            self.menu_cmd(cmd, &ctx);
        }
        // `margin <dir>` from a terminal: open it here and come to the front.
        let handed: Vec<PathBuf> = self.cli_rx.as_ref().map(|rx| rx.try_iter().collect()).unwrap_or_default();
        for dir in handed {
            self.handle(Action::OpenRepo(dir));
            ctx.send_viewport_cmd(egui::ViewportCommand::Focus);
        }

        // Refresh when the window regains focus (like Sublime Merge) and
        // pick up note edits made by agents (see start_notes_watcher).
        let focused = ctx.input(|i| i.viewport().focused).unwrap_or(true);
        if focused && !self.was_focused {
            self.refresh();
        }
        self.was_focused = focused;
        let notes_changed = self.rv.as_ref().is_some_and(|rv| rv.notes_watch.swap(false, Ordering::Relaxed));
        if notes_changed {
            self.reload_notes_index();
            if let Some(rv) = &mut self.rv {
                rv.editor.on_external_change(&rv.notes);
            }
        }

        // ⌘0 (Ctrl+0): All repositories
        if ctx.input_mut(|i| i.consume_key(egui::Modifiers::COMMAND, egui::Key::Num0)) && self.rv.is_some() {
            self.handle(Action::ToggleOverview);
        }
        // ⌘Z / ⌘⇧Z (Ctrl elsewhere) outside text fields: undo / redo the last
        // git operation (in a text field they undo typing)
        if ctx.memory(|m| m.focused().is_none()) && self.palette.is_none() && self.dialog.is_none() && !self.show_settings {
            let (redo, undo) = ctx.input_mut(|i| {
                (
                    i.consume_key(egui::Modifiers::COMMAND | egui::Modifiers::SHIFT, egui::Key::Z) || (cfg!(not(target_os = "macos")) && i.consume_key(egui::Modifiers::COMMAND, egui::Key::Y)),
                    i.consume_key(egui::Modifiers::COMMAND, egui::Key::Z),
                )
            });
            if redo {
                self.handle(Action::RedoGit);
            } else if undo {
                self.handle(Action::UndoGit);
            }
        }
        // Global shortcuts
        let (refresh, save, palette) = ctx.input_mut(|i| {
            (
                i.consume_key(egui::Modifiers::COMMAND, egui::Key::R),
                i.consume_key(egui::Modifiers::COMMAND, egui::Key::S),
                i.consume_key(egui::Modifiers::COMMAND, egui::Key::P)
                    || i.consume_key(egui::Modifiers::COMMAND | egui::Modifiers::SHIFT, egui::Key::P),
            )
        });
        // ⌘⌥1…4 (Ctrl+Alt elsewhere): show / hide the sidebar, history, details, notes
        for p in &crate::view::PANES {
            let key = [egui::Key::Num1, egui::Key::Num2, egui::Key::Num3, egui::Key::Num4][(p.digit - 1) as usize];
            if ctx.input_mut(|i| i.consume_key(egui::Modifiers::COMMAND | egui::Modifiers::ALT, key)) {
                self.handle(Action::ToggleView(p.id.to_string()));
            }
        }
        let (back, fwd) = ctx.input_mut(|i| {
            (
                i.consume_key(egui::Modifiers::COMMAND, egui::Key::OpenBracket) || i.pointer.button_pressed(egui::PointerButton::Extra1),
                i.consume_key(egui::Modifiers::COMMAND, egui::Key::CloseBracket) || i.pointer.button_pressed(egui::PointerButton::Extra2),
            )
        });
        // ⌘1…⌘8 switch to that tab, ⌘9 to the last (as in browsers)
        let nums = [egui::Key::Num1, egui::Key::Num2, egui::Key::Num3, egui::Key::Num4, egui::Key::Num5, egui::Key::Num6, egui::Key::Num7, egui::Key::Num8, egui::Key::Num9];
        if let Some(k) = ctx.input_mut(|i| nums.iter().position(|&k| i.consume_key(egui::Modifiers::COMMAND, k))) {
            let n = self.tab_count();
            if n > 0 {
                self.handle(Action::SwitchTab(if k == 8 { n - 1 } else { k.min(n - 1) }));
            }
        }
        // ⌘F (Ctrl+F) that no diff took: the commit search
        if ctx.input_mut(|i| i.consume_key(egui::Modifiers::COMMAND, egui::Key::F)) {
            self.find(&ctx);
        }
        // Ctrl+, opens Settings where there's no menu bar to do it (macOS: Margin → Settings…)
        if ctx.input_mut(|i| i.consume_key(egui::Modifiers::COMMAND, egui::Key::Comma)) {
            self.show_settings = true;
        }
        // ⌘⇧↩: diff focus mode on / off
        if ctx.input_mut(|i| i.consume_key(egui::Modifiers::COMMAND | egui::Modifiers::SHIFT, egui::Key::Enter)) {
            self.focus_diff = !self.focus_diff;
        }
        let (next_tab, prev_tab) = ctx.input_mut(|i| {
            let shift = egui::Modifiers::COMMAND | egui::Modifiers::SHIFT;
            (
                i.consume_key(egui::Modifiers::CTRL, egui::Key::Tab) || i.consume_key(shift, egui::Key::CloseBracket),
                i.consume_key(egui::Modifiers::CTRL | egui::Modifiers::SHIFT, egui::Key::Tab) || i.consume_key(shift, egui::Key::OpenBracket),
            )
        });
        if next_tab {
            self.handle(Action::NextTab);
        }
        if prev_tab {
            self.handle(Action::PrevTab);
        }
        if back {
            self.handle(Action::NavBack);
        }
        if fwd {
            self.handle(Action::NavForward);
        }
        if palette {
            if self.palette.is_some() {
                self.palette = None;
            } else {
                self.handle(Action::OpenPalette);
            }
        }
        if refresh {
            self.refresh();
        }
        if save {
            self.save_note();
        }

        let mut actions = Vec::new();
        if self.rv.is_none() {
            actions = self.welcome(ui);
        } else {
            // Tab strip first so it sits above the toolbar.
            let tabs = self.tabs();
            let recent = self.recent_closed(&tabs);
            let attention: Vec<bool> = self.overview_rows().iter().map(|r| r.attention()).collect();
            crate::tab_strip::show(ui, &tabs, &recent, self.overview, &attention, &mut actions);
            self.toolbar(ui, &mut actions);
            let ov_rows = self.overview.then(|| self.overview_rows());
            let tasks_configured = self.rv.as_ref().is_some_and(|rv| self.tasks_available(rv));
            let links = self.task_links();
            // Sidebar: where My tasks come from, and whether to suggest GitHub Issues
            let task_side = match &self.rv {
                Some(rv) => {
                    use margin_core::config::TaskSource;
                    let src = match rv.task_source {
                        TaskSource::Github => tr("GitHub"),
                        TaskSource::Jira => tr("Jira"),
                        TaskSource::Default if self.tasks.is_some() => tr("Jira"),
                        _ => "",
                    };
                    let unset = rv.task_source == TaskSource::Default && self.tasks.is_none() && self.settings.ticket_url.is_none();
                    let suggest = unset && rv.looks_github && !self.settings.tasks_prompted.contains(&rv.repo_id);
                    crate::sidebar::TaskSide { source: src, suggest_github: suggest }
                }
                None => crate::sidebar::TaskSide::default(),
            };
            let tasks_enabled = tasks_configured;
            let rv = self.rv.as_mut().unwrap();
            // Notes sit at the bottom of the details column, or under the sidebar
            // and history together (Notes → "Move notes…"); same panel either way.
            let under_history = self.state.notes_under_history;
            let task_url = |k: &str| links.link(k);
            let notes = |ui: &mut egui::Ui, rv: &mut RepoView, state: &mut State, actions: &mut Vec<Action>| {
                // The dragged height, or fitted to the content when collapsed /
                // empty (see notes_panel). The panel draws its own grip.
                let max_h = (ui.available_height() - 160.0).max(crate::notes_panel::MIN_H);
                let target = match rv.editor.fit_h {
                    Some(fit) => fit + 6.0,
                    None => state.notes_height.unwrap_or(crate::notes_panel::DEFAULT_H).clamp(crate::notes_panel::MIN_H, max_h),
                };
                // Collapse / expand slides; dragging the grip follows the mouse exactly.
                let dragging = ui.input(|i| i.pointer.primary_down());
                let notes_h = ui.ctx().animate_value_with_time(egui::Id::unique("notes_panel_h"), target, if dragging { 0.0 } else { 0.12 });
                egui::Panel::bottom("notes").exact_size(notes_h).show(ui, |ui| {
                    let info = rv.note_task().and_then(|k| self.task_cache.get(&task_cache_key(rv, &k))).cloned();
                    crate::notes_panel::show(ui, rv, info.as_ref(), &task_url, &self.author, state, notes_h, actions);
                });
            };
            let before = crate::diff_view::DiffPrefs {
                split: self.state.diff_split,
                ignore_ws: self.state.diff_ignore_ws,
                expand_commit: !self.state.diff_collapse_commits,
                expand_staged: !self.state.diff_collapse_staged,
                expand_unstaged: self.state.diff_expand_unstaged,
                focused: self.focus_diff,
            };
            let mut diff_prefs = before;
            // View: which panels are shown (the history and details never both hidden)
            let shown = |id: &str| crate::view::shown(&self.state, id);
            let (show_sidebar, show_history, show_details, show_notes) = (shown("sidebar"), shown("history"), shown("details"), shown("notes"));
            let hidden_sections = self.state.hidden_views.clone();
            // Notes sit under the details, unless they're under the history or
            // the details are hidden.
            let notes_left = under_history || !show_details;
            let state = &mut self.state;
            let focus = self.focus_diff;
            let details = |ui: &mut egui::Ui, rv: &mut RepoView, state: &mut State, diff_prefs: &mut crate::diff_view::DiffPrefs, actions: &mut Vec<Action>| {
                if !notes_left && show_notes {
                    notes(ui, rv, state, actions);
                }
                egui::CentralPanel::default().show(ui, |ui| {
                    crate::details::show(ui, rv, diff_prefs, &task_url, &self.task_cache, actions);
                });
            };
            let resolving = rv.conflicts.is_some();
            let rebasing = rv.rebase.is_some();
            let insighting = rv.insights.is_some();
            let filing = rv.file_view.is_some();
            let cleaning = rv.cleanup.is_some();
            let reviewing = rv.review.is_some() || resolving || rebasing || insighting || filing || cleaning;
            // bases to compare a cleanup with: long-lived branches, and the current one
            let open_tabs: Vec<PathBuf> = if cleaning { tabs.iter().map(|t| t.0.clone()).collect() } else { vec![] };
            let bases: Vec<String> = if cleaning {
                let cur = rv.current_branch().map(str::to_string);
                rv.snap.as_ref().map_or(vec![], |s| s.refs.iter().filter(|r| r.kind == margin_core::git::RefKind::Local && (margin_core::cleanup::protected(&r.name) || Some(&r.name) == cur.as_ref())).map(|r| r.name.clone()).collect())
            } else {
                vec![]
            };
            if let Some(rows) = &ov_rows {
                // All repositories: the whole window below the toolbar
                let st = &mut self.overview_state;
                egui::CentralPanel::default().frame(egui::Frame::new().fill(theme::BG()).inner_margin(egui::Margin::symmetric(12, 4))).show(ui, |ui| crate::overview::show(ui, st, rows, &mut actions));
            } else if reviewing {
                // Review mode: the sidebar, then the comparison in place of the
                // history, details and notes.
                let max_sidebar = (ui.available_width() * 0.4).max(160.0);
                if show_sidebar {
                    let panel = egui::Panel::left("sidebar").resizable(true).default_size(crate::widgets::panel_size(ui, "sidebar", 220.0)).min_size(150.0).max_size(crate::widgets::panel_max(ui, "sidebar", max_sidebar)).show(ui, |ui| {
                        ui.set_min_width(ui.available_width());
                        crate::sidebar::show(ui, rv, tasks_enabled, self.my_tasks.as_ref(), &task_side, &hidden_sections, &mut actions);
                    });
                    crate::widgets::remember_panel(ui, "sidebar", panel.response.rect.width());
                }
                egui::CentralPanel::default().frame(egui::Frame::new().fill(theme::BG())).show(ui, |ui| {
                    if rebasing {
                        crate::rebase::show(ui, rv, &mut actions)
                    } else if filing && !resolving {
                        crate::file_view::show(ui, rv, &mut diff_prefs, &mut actions)
                    } else if cleaning && !resolving {
                        crate::cleanup::show(ui, rv, &bases, &open_tabs, &mut diff_prefs, &mut actions)
                    } else if insighting && !resolving {
                        crate::insights::show(ui, rv, &mut actions)
                    } else if resolving {
                        crate::conflicts::show(ui, rv, &mut actions)
                    } else {
                        crate::review::show(ui, rv, &mut diff_prefs, &mut actions)
                    }
                });
            } else if focus {
                // Focus mode: the diff column gets the whole window.
                egui::CentralPanel::default().frame(egui::Frame::new()).show(ui, |ui| details(ui, rv, state, &mut diff_prefs, &mut actions));
            } else if show_details && show_history {
                // The details column can't grow over the branches and history:
                // they keep enough width that their edges stay grabbable.
                let max_details = (ui.available_width() - 320.0).max(360.0);
                let panel = egui::Panel::right("details").resizable(true).default_size(crate::widgets::panel_size(ui, "details", 560.0)).min_size(360.0).max_size(crate::widgets::panel_max(ui, "details", max_details)).show(ui, |ui| {
                    details(ui, rv, state, &mut diff_prefs, &mut actions)
                });
                crate::widgets::remember_panel(ui, "details", panel.response.rect.width());
            }
            if diff_prefs != before {
                state.diff_split = diff_prefs.split;
                state.diff_ignore_ws = diff_prefs.ignore_ws;
                let _ = config::save_state(state);
                if diff_prefs.ignore_ws != before.ignore_ws {
                    actions.push(Action::ReloadDiff);
                }
            }
            // Notes on the left: one wide panel under both the sidebar and the
            // history (added before them, so it spans their full width).
            if !focus && !reviewing {
                if notes_left && show_notes {
                    notes(ui, rv, state, &mut actions);
                }
                if show_sidebar {
                    let max_sidebar = (ui.available_width() * 0.5).max(160.0);
                    let panel = egui::Panel::left("sidebar").resizable(true).default_size(crate::widgets::panel_size(ui, "sidebar", 220.0)).min_size(150.0).max_size(crate::widgets::panel_max(ui, "sidebar", max_sidebar)).show(ui, |ui| {
                        // Fill the panel: otherwise it shrinks to its content when no
                        // row has a right-aligned badge (e.g. a repo without upstreams).
                        ui.set_min_width(ui.available_width());
                        crate::sidebar::show(ui, rv, tasks_enabled, self.my_tasks.as_ref(), &task_side, &hidden_sections, &mut actions);
                    });
                    crate::widgets::remember_panel(ui, "sidebar", panel.response.rect.width());
                }
                if show_history {
                    egui::CentralPanel::default().show(ui, |ui| {
                        crate::commit_list::show(ui, rv, &mut actions);
                    });
                } else {
                    // History hidden: the details take its place.
                    egui::CentralPanel::default().frame(egui::Frame::new()).show(ui, |ui| details(ui, rv, state, &mut diff_prefs, &mut actions));
                }
            }
        }
        self.auto_fetch_tick(&ctx);
        self.ci_tick(&ctx);
        self.update_tick(&ctx);
        self.track_layout(&ctx);
        self.idle_restart_tick(&ctx);
        self.dialogs(&ctx);
        self.settings_window(&ctx, &mut actions);
        self.repo_settings_window(&ctx, &mut actions);
        if let Some(p) = &mut self.palette {
            match p.show(&ctx) {
                crate::palette::Outcome::Open => {}
                crate::palette::Outcome::Close => self.palette = None,
                crate::palette::Outcome::Run(a, key) => {
                    self.palette = None;
                    actions.extend(a);
                    let recent = &mut self.state.recent_commands;
                    recent.retain(|k| k != &key);
                    recent.insert(0, key);
                    recent.truncate(crate::palette::RECENT_MAX);
                    let _ = config::save_state(&self.state);
                }
            }
        }
        for a in actions {
            self.handle(a);
        }
    }

    fn on_exit(&mut self, _gl: Option<&eframe::glow::Context>) {
        margin_core::log_info!("Margin quit{}", if self.update_scheduled { " (installing an update)" } else { "" });
        if let Some(rv) = &mut self.rv {
            rv.editor.save_if_dirty(&rv.notes);
        }
        for t in &mut self.others {
            t.editor.save_if_dirty(&t.notes);
        }
        // a downloaded update installs once Margin has quit
        if let UpdateState::Ready(_, new) = &self.update
            && !self.update_scheduled
            && let Ok(app) = update::can_install()
        {
            let _ = update::install_after_exit(new, &app, update::Relaunch::No);
        }
        self.save_tabs();
    }
}

impl MarginApp {
    /// Keep the window's size and place and the panel sizes for the next
    /// start (written a moment after they settle, and on quit).
    fn track_layout(&mut self, ctx: &egui::Context) {
        let (inner, outer, maximized, fullscreen, minimized, monitor) = ctx.input(|i| {
            let v = i.viewport();
            (v.inner_rect, v.outer_rect, v.maximized.unwrap_or(false), v.fullscreen.unwrap_or(false), v.minimized.unwrap_or(false), v.monitor_size)
        });
        let monitor = monitor.map(|m| [m.x.round(), m.y.round()]);
        // a restored position on a monitor that's gone (or changed): start
        // the window near the top left of the one it's on now
        if !self.window_checked && monitor.is_some() {
            self.window_checked = true;
            if let Some(w) = &self.state.window
                && w.pos.is_some()
                && w.monitor.is_some()
                && w.monitor != monitor
                && !w.maximized
            {
                ctx.send_viewport_cmd(egui::ViewportCommand::OuterPosition(egui::pos2(40.0, 40.0)));
            }
        }
        if !minimized && !fullscreen {
            let mut w = self.state.window.clone().unwrap_or_default();
            w.maximized = maximized;
            if !maximized && let Some(r) = inner {
                w.width = r.width().round();
                w.height = r.height().round();
                w.pos = outer.map(|r| [r.min.x.round(), r.min.y.round()]);
                w.monitor = monitor;
            }
            if w.width > 0.0 && self.state.window.as_ref() != Some(&w) {
                self.state.window = Some(w);
                self.layout_changed = Some(std::time::Instant::now());
            }
        }
        let panels = crate::widgets::panel_sizes(ctx).0;
        if panels != self.state.panels {
            self.state.panels = panels;
            self.layout_changed = Some(std::time::Instant::now());
        }
        if let Some(t) = self.layout_changed {
            let settled = std::time::Duration::from_secs(1);
            if t.elapsed() >= settled && !ctx.input(|i| i.pointer.any_down()) {
                self.layout_changed = None;
                let _ = config::save_state(&self.state);
            } else {
                ctx.request_repaint_after(settled);
            }
        }
    }

    /// With automatic updates: once an update is ready, restart into it
    /// after Margin has been in the background for a while with nothing to
    /// lose (tabs, window and panel sizes come back as they were).
    fn idle_restart_tick(&mut self, ctx: &egui::Context) {
        let focused = ctx.input(|i| i.viewport().focused).unwrap_or(true);
        if focused {
            self.unfocused_since = None;
            return;
        }
        let since = *self.unfocused_since.get_or_insert_with(std::time::Instant::now);
        if !(self.settings.update_auto && self.settings.update_idle_restart) || !matches!(self.update, UpdateState::Ready(..)) || self.update_scheduled || self.idle_restart_tried {
            return;
        }
        let wait = std::time::Duration::from_secs(IDLE_RESTART_SECS);
        let idle = since.elapsed();
        if idle < wait {
            ctx.request_repaint_after(wait - idle);
            return;
        }
        if self.safe_to_restart() {
            self.idle_restart_tried = true;
            self.handle(Action::RestartToUpdate { background: true });
        } else {
            // look again in a minute
            ctx.request_repaint_after(std::time::Duration::from_secs(60));
        }
    }

    /// Nothing a restart would lose: no git operation or background job
    /// running, no dialog or palette open, and no tab holding work that only
    /// lives in memory (a commit message, a comment being written, a pull
    /// request review, conflict choices, a rebase plan, a cleanup selection).
    /// Notes are saved on quit anyway.
    fn safe_to_restart(&self) -> bool {
        if self.busy.is_some() || self.jobs.in_flight > 0 || self.dialog.is_some() || self.palette.is_some() || self.show_settings || self.show_repo_settings {
            return false;
        }
        self.rv.iter().chain(self.others.iter()).all(|t| {
            t.commit_msg.trim().is_empty()
                && t.review.is_none()
                && t.conflicts.is_none()
                && t.rebase.is_none()
                && t.cleanup.is_none()
                && !t.work_diff.has_draft()
                && !t.commit_diff.has_draft()
        })
    }

    /// Check for a new release every few hours (Settings → Updates), waking up
    /// when the next check is due.
    fn update_tick(&mut self, ctx: &egui::Context) {
        if !self.settings.update_check || !matches!(self.update, UpdateState::Idle | UpdateState::UpToDate | UpdateState::Failed(_)) {
            return;
        }
        let now = margin_core::time_now();
        // an update found earlier and not installed yet: look again right away
        let waiting = matches!(self.update, UpdateState::Idle) && self.state.update_latest.as_deref().is_some_and(|v| update::is_newer(v, env!("CARGO_PKG_VERSION")));
        let due = if waiting { now } else { self.state.update_checked_at.map_or(now, |t| t + update::CHECK_EVERY_SECS) };
        if now >= due {
            self.handle(Action::CheckUpdate { manual: false });
        } else {
            ctx.request_repaint_after(std::time::Duration::from_secs((due - now).clamp(60, 3600) as u64));
        }
    }

    /// Start a background fetch when due; otherwise ask egui to wake us at the
    /// due time (no polling thread, no repaints in between).
    /// All repositories: one row per open tab, in tab order.
    fn overview_rows(&self) -> Vec<crate::overview::Row> {
        let mut tabs: Vec<&RepoView> = self.others.iter().collect();
        if let Some(rv) = &self.rv {
            tabs.insert(self.active_pos.min(tabs.len()), rv);
        }
        tabs.into_iter()
            .enumerate()
            .map(|(i, t)| {
                let st = self.ov_status.get(&t.repo.workdir).or(t.snap.as_ref().map(|s| &s.status));
                let branch = st.and_then(|s| s.branch.clone());
                let files = st.map_or(&[][..], |s| &s.files[..]);
                crate::overview::Row {
                    tab: i,
                    workdir: t.repo.workdir.clone(),
                    name: t.repo.name(),
                    path: tilde(&t.repo.workdir),
                    head: st.and_then(|s| s.head_oid.clone()).unwrap_or_default(),
                    upstream: st.is_some_and(|s| s.upstream.is_some()),
                    ahead: st.map_or(0, |s| s.ahead),
                    behind: st.map_or(0, |s| s.behind),
                    conflicts: files.iter().filter(|f| f.conflicted).count(),
                    staged: files.iter().filter(|f| !f.conflicted && f.is_staged()).count(),
                    changed: files.iter().filter(|f| !f.conflicted && (f.is_unstaged() || f.is_untracked())).count(),
                    pr: branch.as_ref().and_then(|b| t.prs.get(b)).cloned(),
                    ci: branch.as_ref().and_then(|b| t.ci.latest_on(b)).cloned(),
                    fetched: t.last_fetch,
                    // read with the status, else from the tab's last refresh
                    branches: self.ov_counts.get(&t.repo.workdir).map(|c| c.0).or_else(|| t.snap.as_ref().map(|s| s.refs.iter().filter(|r| r.kind == margin_core::git::RefKind::Local).count())),
                    worktrees: self.ov_counts.get(&t.repo.workdir).map(|c| c.1).or_else(|| t.snap.as_ref().map(|s| s.worktrees.len())),
                    busy: self.ov_busy.contains(&t.repo.workdir) || t.auto_fetching,
                    branch,
                }
            })
            .collect()
    }

    /// CI notifications: look at each open repository's GitHub Actions runs
    /// once a minute (a conditional request: free when nothing changed).
    fn ci_tick(&mut self, ctx: &egui::Context) {
        use margin_core::config::CiNotify;
        if self.settings.ci_notify == CiNotify::Off {
            return;
        }
        const EVERY: std::time::Duration = std::time::Duration::from_secs(60);
        let now = std::time::Instant::now();
        let mut soonest = EVERY;
        let logins = self.ci_logins.clone();
        let mut jobs = vec![];
        for rv in self.rv.iter_mut().chain(self.others.iter_mut()) {
            let Some(gh) = rv.github.clone() else { continue };
            if rv.ci_polling {
                continue;
            }
            // (the first look a few seconds after opening the repository)
            let due = rv.ci_polled.map_or(rv.opened_at + std::time::Duration::from_secs(5), |t| t + EVERY);
            if now < due {
                soonest = soonest.min(due - now);
                continue;
            }
            rv.ci_polling = true;
            rv.ci_polled = Some(now);
            let login = logins.get(&gh.repo.host).cloned();
            jobs.push((rv.repo.workdir.clone(), gh, rv.ci.etag.clone(), login));
        }
        for (workdir, gh, etag, login) in jobs {
            self.jobs.spawn(move || {
                let login = login.or_else(|| gh.viewer_login().ok());
                Msg::CiRuns { workdir, result: gh.workflow_runs(etag.as_deref()).map_err(|e| e.0), login }
            });
        }
        ctx.request_repaint_after(soonest);
    }

    /// Runs came back: notify about yours that just finished (failures, or
    /// all, per Settings).
    fn on_ci_runs(&mut self, workdir: PathBuf, login: Option<String>, result: Result<Option<(Vec<margin_core::ci::Run>, Option<String>)>, String>) {
        use margin_core::ci::Outcome;
        use margin_core::config::CiNotify;
        let notify = self.settings.ci_notify;
        let Some(rv) = self.rv.iter_mut().chain(self.others.iter_mut()).find(|t| t.repo.workdir == workdir) else { return };
        rv.ci_polling = false;
        if let (Some(l), Some(gh)) = (&login, &rv.github) {
            self.ci_logins.insert(gh.repo.host.clone(), l.clone());
        }
        // (errors are quiet: no Actions, no access, offline; tried again in a minute)
        let Ok(Some((runs, etag))) = result else { return };
        rv.ci.etag = etag;
        let finished = rv.ci.update(&runs, login.as_deref().unwrap_or(""));
        let repo_name = rv.repo.name();
        let mut status = None;
        for f in finished {
            let r = &f.run;
            let (title, failed) = match f.outcome {
                Outcome::Failed => (tf!("✗ CI failed on {branch}", branch = r.branch), true),
                Outcome::Passed => (tf!("✓ CI passed on {branch}", branch = r.branch), false),
            };
            status = Some((format!("{title} · {} ({repo_name})", r.name), failed));
            if notify == CiNotify::Failures && !failed {
                continue;
            }
            let body = format!("{repo_name} · {} · {}", r.name, r.title);
            let post = self.jobs.poster();
            let (wd, branch) = (workdir.clone(), r.branch.clone());
            crate::notify::send(title, body, move || post(Msg::CiClicked { workdir: wd, branch }));
        }
        if let Some((m, failed)) = status.filter(|(_, failed)| *failed || notify == CiNotify::All) {
            if failed { self.err(m) } else { self.info(m) }
        }
    }

    fn auto_fetch_tick(&mut self, ctx: &egui::Context) {
        if !self.settings.auto_fetch {
            return;
        }
        let Some(rv) = &mut self.rv else { return };
        if rv.snap.is_none() || rv.auto_fetching {
            return;
        }
        let interval = std::time::Duration::from_secs(self.settings.auto_fetch_minutes.max(1) as u64 * 60);
        // First run shortly after opening the repo, then every `interval`.
        let due = rv.last_fetch.map(|t| t + interval).unwrap_or(rv.opened_at + std::time::Duration::from_secs(3));
        let now = std::time::Instant::now();
        if now < due {
            ctx.request_repaint_after(due - now);
            return;
        }
        if self.busy.is_some() {
            // A user operation is running: try again shortly.
            ctx.request_repaint_after(std::time::Duration::from_secs(5));
            return;
        }
        rv.auto_fetching = true;
        let repo = rv.repo.clone();
        let workdir = repo.workdir.clone();
        self.jobs.spawn(move || Msg::AutoFetched { workdir, result: repo.fetch().map_err(|e| e.0) });
    }

    fn settings_window(&mut self, ctx: &egui::Context, actions: &mut Vec<Action>) {
        if !self.show_settings {
            // read the log again next time Settings → Logs opens
            self.log_recent = None;
            return;
        }
        let mut changed = false;
        let mut close = false;
        // A fixed size (scaled with the text size, kept inside the window), so
        // switching sections never moves or resizes it.
        let k = (ctx.global_style().text_styles[&egui::TextStyle::Body].size / 13.0).max(1.0);
        let screen = ctx.content_rect().size();
        let (win_w, body_h) = ((720.0 * k).min(screen.x - 60.0).max(480.0), (470.0 * k).min(screen.y - 170.0).max(220.0));
        let side_w = 150.0 * k.min(1.2);
        let modal = egui::Modal::new(egui::Id::unique("settings")).show(ctx, |ui| {
            ui.set_width(win_w);
            ui.horizontal(|ui| {
                ui.heading(tr("Settings"));
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    if ui.button(tr("Close")).clicked() {
                        close = true;
                    }
                    ui.label(egui::RichText::new(tr("Saved automatically")).small().color(theme::TEXT_DIM()))
                        .on_hover_text(config::config_dir().join("settings.json").display().to_string());
                });
            });
            ui.add_space(6.0);
            ui.separator();
            ui.add_space(6.0);
            ui.horizontal_top(|ui| {
                // ---- sections
                ui.vertical(|ui| {
                    ui.set_width(side_w);
                    ui.style_mut().interaction.selectable_labels = false;
                    for t in SettingsTab::ALL {
                        let on = self.settings_tab == t;
                        let text = if on { egui::RichText::new(t.label()).strong() } else { egui::RichText::new(t.label()) };
                        if ui.add(egui::Button::selectable(on, text).min_size(egui::vec2(side_w - 4.0, 26.0))).clicked() {
                            self.settings_tab = t;
                        }
                    }
                });
                ui.separator();
                // ---- the selected section
                let body_w = ui.available_width();
                ui.vertical(|ui| {
                    ui.set_width(body_w);
                    let tab = self.settings_tab;
                    // (title and intro scroll with the section: every section is the same height)
                    egui::ScrollArea::vertical().id_salt(("settings_scroll", tab.label())).max_height(body_h).min_scrolled_height(body_h).auto_shrink([false, false]).show(ui, |ui| {
                        ui.set_width(body_w - 14.0);
                        ui.label(egui::RichText::new(tab.label()).size(ui.style().text_styles[&egui::TextStyle::Heading].size - 1.0).strong());
                        ui.add_space(2.0);
                        ui.label(egui::RichText::new(tab.intro()).color(theme::TEXT_DIM()));
                        ui.add_space(14.0);
                        match tab {
                            SettingsTab::Appearance => changed |= self.settings_appearance(ui),
                            SettingsTab::Accounts => self.settings_accounts(ui),
                            SettingsTab::Sync => self.sync_settings(ui, actions),
                            SettingsTab::Fetch => changed |= self.settings_fetch(ui, actions),
                            SettingsTab::Tasks => changed |= self.settings_tasks(ui),
                            SettingsTab::Diffs => self.settings_diffs(ui),
                            SettingsTab::Updates => changed |= self.settings_updates(ui, actions),
                            SettingsTab::Logs => changed |= self.settings_logs(ui, actions),
                        }
                    });
                });
            });
        });
        if changed {
            self.settings.auto_fetch_minutes = self.settings.auto_fetch_minutes.clamp(1, 1440);
            if let Err(e) = config::save_settings(&self.settings) {
                self.err(e);
            }
        }
        if close || modal.should_close() {
            self.show_settings = false;
        }
    }

    /// Code and notes text size (Settings, else config.json, else the default).
    fn font_size(&self) -> f32 {
        self.settings.font_size.or(self.cfg.font_size).unwrap_or(DEFAULT_FONT).clamp(MIN_FONT, MAX_FONT)
    }

    /// Interface text size.
    fn ui_font_size(&self) -> f32 {
        self.settings.ui_font_size.unwrap_or(DEFAULT_FONT).clamp(MIN_UI_FONT, MAX_UI_FONT)
    }

    /// Appearance: text size and theme picker. Returns whether settings changed.
    fn settings_appearance(&mut self, ui: &mut egui::Ui) -> bool {
        let mut changed = false;
        // ---- text sizes (applied live while dragging; saved on release)
        let (mut code, mut iface) = (self.font_size(), self.ui_font_size());
        let (mut set, mut save) = (false, false);
        let mut size_row = |ui: &mut egui::Ui, v: &mut f32, range: std::ops::RangeInclusive<f32>, presets: &[(&str, f32)]| {
            ui.horizontal(|ui| {
                let r = ui.add(egui::Slider::new(v, range).step_by(0.5).fixed_decimals(1).suffix(" pt"));
                set |= r.changed();
                save |= r.drag_stopped() || (r.changed() && !r.dragged());
                ui.add_space(8.0);
                for &(label, p) in presets {
                    if ui.selectable_label((*v - p).abs() < 0.01, label).clicked() {
                        *v = p;
                        set = true;
                        save = true;
                    }
                }
            });
        };
        // ---- fonts (start listing the installed ones now, for the pickers)
        let _ = crate::fonts::families(ui.ctx());
        // One block per kind of text: its font, then its size.
        let mut fonts_changed = false;
        let label_w = 52.0 * (ui.style().text_styles[&egui::TextStyle::Body].size / 13.0).max(1.0);
        let row = |ui: &mut egui::Ui, label: &str, add: &mut dyn FnMut(&mut egui::Ui)| {
            ui.horizontal(|ui| {
                ui.add_sized([label_w, ui.spacing().interact_size.y], egui::Label::new(egui::RichText::new(label).color(theme::TEXT_DIM())));
                add(ui);
            });
        };
        // ---- language: the system's, or one chosen here (applies right away)
        setting(ui, tr("Language"), tr("Menus, buttons and messages. Git's own messages stay in English."), |ui| {
            use crate::i18n::Lang;
            let chosen = self.settings.language.as_deref().and_then(Lang::from_id);
            let system = crate::i18n::system();
            let label = |l: Option<Lang>| match l {
                None => tf!("System ({lang})", lang = system.native_name()),
                Some(l) => l.native_name().to_string(),
            };
            egui::ComboBox::from_id_salt("language").selected_text(label(chosen)).width(220.0).show_ui(ui, |ui| {
                for opt in std::iter::once(None).chain(Lang::ALL.into_iter().map(Some)) {
                    if ui.selectable_label(chosen == opt, label(opt)).clicked() && chosen != opt {
                        self.settings.language = opt.map(|l| l.id().to_string());
                        crate::i18n::set(opt.unwrap_or(system));
                        changed = true;
                    }
                }
            });
        });
        setting(ui, tr("Interface"), tr("Lists, sidebar, toolbar, buttons and menus. The size stays in a small range so the layout keeps its shape."), |ui| {
            row(ui, tr("Font"), &mut |ui| fonts_changed |= font_picker(ui, "ui-font", &mut self.settings.ui_font, false));
            ui.add_space(4.0);
            row(ui, tr("Size"), &mut |ui| size_row(ui, &mut iface, MIN_UI_FONT..=MAX_UI_FONT, &[(tr("Compact"), 12.0), (tr("Default"), DEFAULT_FONT), (tr("Large"), 14.0)]));
        });
        setting(ui, tr("Code and notes"), tr("Diffs, notes and commit messages: the text you read."), |ui| {
            row(ui, tr("Font"), &mut |ui| fonts_changed |= font_picker(ui, "code-font", &mut self.settings.code_font, true));
            ui.add_space(4.0);
            row(ui, tr("Size"), &mut |ui| size_row(ui, &mut code, MIN_FONT..=MAX_FONT, &[(tr("Small"), 12.0), (tr("Default"), DEFAULT_FONT), (tr("Large"), 15.0), (tr("Larger"), 17.0)]));
            ui.add_space(8.0);
            // preview, in a code-coloured box like the diff
            egui::Frame::new().fill(theme::BG_DARK()).corner_radius(4.0).inner_margin(egui::Margin::symmetric(10, 8)).show(ui, |ui| {
                ui.set_width(ui.available_width());
                ui.label(egui::RichText::new("fn login(user: &str) -> Result<()>").monospace().size(code - 0.5));
                ui.label(egui::RichText::new("Release notes · 다람쥐 헌 쳇바퀴에 타고파 · 🎉").size(code).color(theme::TEXT_DIM()));
            });
        });
        ui.label(
            egui::RichText::new(tr("Any installed font. Characters a font lacks (e.g. Korean in a code font, emoji) still show, from the built-in and system fonts."))
                .small()
                .color(theme::TEXT_DIM()),
        );
        ui.add_space(12.0);
        if fonts_changed {
            crate::fonts::apply(ui.ctx(), self.settings.ui_font.as_ref(), self.settings.code_font.as_ref());
            changed = true;
        }
        if set {
            self.settings.font_size = Some(code);
            self.settings.ui_font_size = Some(iface);
            theme::apply(ui.ctx(), iface, code);
        }
        changed |= save;
        let current = self.settings.theme.clone().unwrap_or_else(|| "margin".into());
        for (title, dark) in [(tr("Dark themes"), true), (tr("Light themes"), false)] {
            setting(ui, title, "", |ui| {
                ui.horizontal_wrapped(|ui| {
                    ui.spacing_mut().item_spacing = egui::vec2(12.0, 12.0);
                    for p in theme::THEMES.iter().filter(|p| p.dark == dark) {
                        if theme_card(ui, p, p.id == current).clicked() && p.id != current {
                            self.settings.theme = Some(p.id.to_string());
                            theme::set(Some(p.id));
                            theme::apply(ui.ctx(), self.ui_font_size(), self.font_size());
                            changed = true;
                        }
                    }
                });
            });
        }
        ui.label(
            egui::RichText::new(tr("Material themes follow the Material Theme palettes (Material, Darker, Palenight, Ocean, Lighter); Solarized uses Ethan Schoonover's palette, One Light Atom's, and Gruvbox Pavel Pertsev's. Gruvbox Light and Sepia are warm, low-glare themes for long reading."))
                .small()
                .color(theme::TEXT_DIM()),
        );
        changed
    }

    fn settings_fetch(&mut self, ui: &mut egui::Ui, actions: &mut Vec<Action>) -> bool {
        let mut changed = false;
        let last = self.rv.as_ref().and_then(|rv| rv.last_fetch).map(ago);
        setting(
            ui,
            tr("Automatic fetch"),
            tr("Fetches all remotes (with prune) for the open repository, using your git credential helper or SSH agent. It never prompts; failures show in the toolbar."),
            |ui| {
                changed |= ui.checkbox(&mut self.settings.auto_fetch, tr("Fetch in the background")).changed();
                ui.add_enabled_ui(self.settings.auto_fetch, |ui| {
                    ui.horizontal(|ui| {
                        ui.add_space(24.0);
                        ui.label(tr("Every"));
                        changed |= ui.add(egui::DragValue::new(&mut self.settings.auto_fetch_minutes).range(1..=1440).speed(0.2).suffix(" min")).changed();
                        for m in [5, 15, 30, 60] {
                            if ui.selectable_label(self.settings.auto_fetch_minutes == m, tf!("{m} min", m = m)).clicked() {
                                self.settings.auto_fetch_minutes = m;
                                changed = true;
                            }
                        }
                    });
                });
            },
        );
        setting(
            ui,
            tr("CI notifications"),
            tr("A system notification when a GitHub Actions run you started finishes, in any open repository (checked once a minute; GitHub doesn't count unchanged answers against your rate limit). Click it to see that branch."),
            |ui| {
                use margin_core::config::CiNotify;
                ui.horizontal(|ui| {
                    for (v, label) in [(CiNotify::Failures, tr("Failures only")), (CiNotify::All, tr("Failures and passes")), (CiNotify::Off, tr("Off"))] {
                        if ui.radio(self.settings.ci_notify == v, label).clicked() && self.settings.ci_notify != v {
                            self.settings.ci_notify = v;
                            changed = true;
                        }
                    }
                });
            },
        );
        setting(ui, tr("Last fetch"), "", |ui| {
            ui.horizontal(|ui| {
                ui.label(last.clone().unwrap_or_else(|| tr("never").into()));
                if self.rv.is_some() && ui.small_button(tr("Fetch now")).clicked() {
                    actions.push(Action::Fetch);
                }
            });
        });
        changed
    }

    fn settings_tasks(&mut self, ui: &mut egui::Ui) -> bool {
        use margin_core::config::TaskSource;
        let mut changed = false;
        // ---- per repository: in Repository settings (repo menu)
        if let Some(rv) = &self.rv {
            let src = match self.settings.repo_tasks.get(&rv.repo_id).cloned().unwrap_or_default() {
                TaskSource::Default => tr("the default below"),
                TaskSource::Off => "off",
                TaskSource::Link { .. } => tr("its own ticket link"),
                TaskSource::Jira => tr("Jira"),
                TaskSource::Github => tr("GitHub Issues"),
            };
            let name = rv.repo.name();
            setting(ui, tr("Each repository"), tr("Each repository can use GitHub Issues, Jira, its own ticket link, or none: repo menu (top left) → Repository settings…"), |ui| {
                ui.horizontal_wrapped(|ui| {
                    ui.label(tf!("{name} uses {src}.", name = name, src = src));
                    if ui.button(tr("Repository settings…")).clicked() {
                        self.show_settings = false;
                        self.show_repo_settings = true;
                    }
                });
            });
        }
        // ---- default for repositories set to Default
        let example = self.settings.ticket_url.as_deref().and_then(|t| tasks::ticket_link(t, "PROJ-123"));
        let help = match &example {
            Some(u) => tf!("PROJ-123 opens {u}", u = u),
            None => "A Jira site such as https://yourcompany.atlassian.net (keys open /browse/KEY), or for other trackers a link with {key}, e.g. https://linear.app/acme/issue/{key}.".into(),
        };
        setting(ui, tr("Default ticket link (all repositories set to Default)"), &help, |ui| {
            let mut t = self.settings.ticket_url.clone().unwrap_or_default();
            if ui.add(egui::TextEdit::singleline(&mut t).hint_text("https://yourcompany.atlassian.net").desired_width(f32::INFINITY)).changed() {
                self.settings.ticket_url = Some(t.trim().to_string()).filter(|t| !t.is_empty());
                changed = true;
            }
        });
        changed
    }

    fn settings_updates(&mut self, ui: &mut egui::Ui, actions: &mut Vec<Action>) -> bool {
        let mut changed = false;
        let here = update::can_install();
        setting(ui, tr("Version"), "", |ui| {
            ui.horizontal_wrapped(|ui| {
                ui.label(format!("Margin {}", env!("CARGO_PKG_VERSION")));
                ui.add_space(8.0);
                match &self.update {
                    UpdateState::Checking => {
                        ui.spinner();
                        ui.weak(tr("Checking…"));
                    }
                    UpdateState::UpToDate => {
                        ui.label(egui::RichText::new(tr("Up to date")).color(theme::ADDED()));
                    }
                    UpdateState::Available(r) => {
                        ui.label(egui::RichText::new(tf!("Margin {version} is available", version = r.version)).strong());
                        let label = if here.is_ok() && r.package.is_some() { tr("Download and install") } else { tr("Download…") };
                        if ui.button(label).clicked() {
                            actions.push(Action::DownloadUpdate);
                        }
                        if ui.link(tr("What's new")).clicked() {
                            actions.push(Action::OpenUrl(r.page.clone()));
                        }
                    }
                    UpdateState::Downloading(r) => {
                        ui.spinner();
                        ui.weak(tf!("Downloading Margin {version}…", version = r.version));
                    }
                    UpdateState::Ready(r, _) => {
                        ui.label(egui::RichText::new(tf!("Margin {version} is ready", version = r.version)).strong());
                        if crate::widgets::primary_button(ui, tr("Restart to update")).clicked() {
                            actions.push(Action::RestartToUpdate { background: false });
                        }
                    }
                    UpdateState::Failed(e) => {
                        ui.label(egui::RichText::new(e).color(theme::ERROR()));
                    }
                    UpdateState::Idle => {}
                }
            });
        });
        let last = self.state.update_checked_at.map(|t| margin_core::format_local(t)).unwrap_or_else(|| tr("never").into());
        setting(ui, tr("Last checked"), "", |ui| {
            ui.horizontal(|ui| {
                ui.label(&last);
                let busy = matches!(self.update, UpdateState::Checking | UpdateState::Downloading(_));
                if ui.add_enabled(!busy, egui::Button::new(tr("Check now")).small()).clicked() {
                    actions.push(Action::CheckUpdate { manual: true });
                }
            });
        });
        setting(
            ui,
            tr("Automatic updates"),
            tr("Margin asks GitHub for the latest release every 4 hours. With automatic install on, a new version downloads in the background (checked against its checksum and signature) and replaces Margin when you quit, or right away with Restart to update."),
            |ui| {
                changed |= ui.checkbox(&mut self.settings.update_check, tr("Check for updates every 4 hours")).changed();
                ui.add_enabled_ui(self.settings.update_check, |ui| {
                    changed |= ui.checkbox(&mut self.settings.update_auto, tr("Download and install updates automatically")).changed();
                    ui.add_enabled_ui(self.settings.update_auto, |ui| {
                        ui.indent("idle_restart", |ui| {
                            changed |= ui
                                .checkbox(&mut self.settings.update_idle_restart, tr("Restart into the update while Margin is idle"))
                                .on_hover_text(tr("After 10 minutes in the background with nothing unsaved and nothing running. Your tabs, window and panel sizes come back as they were."))
                                .changed();
                        });
                    });
                });
            },
        );
        if let Err(why) = here {
            ui.add_space(4.0);
            ui.label(egui::RichText::new(format!("{why}.")).small().color(theme::TEXT_DIM()));
        }
        changed
    }

    fn settings_logs(&mut self, ui: &mut egui::Ui, actions: &mut Vec<Action>) -> bool {
        let mut changed = false;
        setting(
            ui,
            tr("Report a problem"),
            tr("Opens a new issue on Margin's GitHub with your version, system, git version and the recent warnings and errors below filled in. Nothing is sent until you read it and press Submit there, so remove anything you'd rather not share."),
            |ui| {
                if let Some(c) = &self.last_crash {
                    ui.label(egui::RichText::new(tr("Margin crashed last time.")).color(theme::ERROR()));
                    ui.label(egui::RichText::new(margin_core::log::clip(c.trim_start_matches("crashed: "), 300)).monospace().small().color(theme::TEXT_DIM()));
                    ui.add_space(4.0);
                }
                let label = if self.last_crash.is_some() { tr("Report the crash…") } else { tr("Report a problem…") };
                if ui.button(label).clicked() {
                    actions.push(Action::ReportProblem { crash: self.last_crash.clone() });
                }
            },
        );
        let recent = self.log_recent.get_or_insert_with(|| margin_core::log::recent_problems(30));
        let mut refresh = false;
        setting(ui, tr("Recent warnings and errors"), "", |ui| {
            if recent.is_empty() {
                ui.label(egui::RichText::new(tr("None logged.")).color(theme::TEXT_DIM()));
            } else {
                egui::Frame::new().fill(theme::BG_DARK()).corner_radius(4.0).inner_margin(egui::Margin::same(8)).show(ui, |ui| {
                    egui::ScrollArea::vertical().id_salt("log_recent").max_height(160.0).stick_to_bottom(true).show(ui, |ui| {
                        ui.set_width(ui.available_width());
                        for l in recent.iter() {
                            let (when, error, msg) = log_line_parts(l);
                            ui.horizontal_top(|ui| {
                                ui.label(egui::RichText::new(when).monospace().small().color(theme::TEXT_DIM()));
                                let color = if error { theme::ERROR() } else { theme::TEXT() };
                                ui.add(egui::Label::new(egui::RichText::new(msg).small().color(color)).wrap());
                            });
                        }
                    });
                });
            }
            if ui.small_button(tr("Refresh")).clicked() {
                refresh = true;
            }
        });
        if refresh {
            self.log_recent = None;
        }
        let path = margin_core::log::path();
        let shown = match std::env::var_os(if cfg!(windows) { "USERPROFILE" } else { "HOME" }).map(std::path::PathBuf::from) {
            Some(home) if path.starts_with(&home) => format!("~{}{}", std::path::MAIN_SEPARATOR, path.strip_prefix(&home).unwrap_or(&path).display()),
            _ => path.display().to_string(),
        };
        setting(
            ui,
            tr("Log file"),
            tr("Margin and its MCP server write to this one file: starts and quits, operations, errors, slow git commands, failed network requests, updates and crashes. Passwords in URLs are removed. At 5 MB it starts a new file and keeps three old ones."),
            |ui| {
                ui.label(egui::RichText::new(&shown).monospace());
                ui.horizontal(|ui| {
                    if ui.button(tr("Show log file")).clicked() {
                        actions.push(Action::ShowLogs);
                    }
                    if ui.button(tr("Copy path")).clicked() {
                        actions.push(Action::Copy(path.display().to_string()));
                    }
                });
            },
        );
        let env = std::env::var("MARGIN_LOG").ok();
        setting(
            ui,
            tr("Detail"),
            tr("For tracking down a problem: the log grows faster. MCP servers pick this up when they next start."),
            |ui| {
                ui.add_enabled_ui(env.is_none(), |ui| {
                    if ui.checkbox(&mut self.settings.log_detailed, tr("Log every git command and network request")).changed() {
                        margin_core::log::set_detailed(self.settings.log_detailed);
                        changed = true;
                    }
                });
                if let Some(v) = &env {
                    ui.label(egui::RichText::new(tf!("Set by MARGIN_LOG={v}", v = v)).small().color(theme::TEXT_DIM()));
                }
            },
        );
        changed
    }

    fn settings_diffs(&mut self, ui: &mut egui::Ui) {
        let st = &mut self.state;
        let mut commits = !st.diff_collapse_commits;
        let mut staged = !st.diff_collapse_staged;
        let mut view_changed = false;
        setting(ui, tr("Files expanded when a diff opens"), tr("Click a file's header to expand or collapse it; that choice is kept while you work."), |ui| {
            view_changed |= ui.checkbox(&mut commits, tr("In commits")).changed();
            view_changed |= ui.checkbox(&mut staged, tr("Staged changes")).changed();
            view_changed |= ui.checkbox(&mut st.diff_expand_unstaged, tr("Unstaged changes")).changed();
        });
        let mut ws = st.diff_ignore_ws;
        let mut split = st.diff_split;
        setting(ui, tr("Layout"), tr("Also switchable from the icons above every diff."), |ui| {
            ui.horizontal(|ui| {
                view_changed |= ui.radio_value(&mut split, false, tr("Inline")).changed();
                view_changed |= ui.radio_value(&mut split, true, tr("Side by side")).changed();
            });
        });
        setting(ui, tr("Whitespace"), tr("Hide changes that only touch spaces, tabs or indentation (git diff -w). Staging single hunks is off while this is on."), |ui| {
            view_changed |= ui.checkbox(&mut ws, tr("Ignore whitespace changes")).changed();
        });
        if view_changed {
            st.diff_collapse_commits = !commits;
            st.diff_collapse_staged = !staged;
            st.diff_split = split;
            let reload = st.diff_ignore_ws != ws;
            st.diff_ignore_ws = ws;
            let _ = config::save_state(st);
            if reload {
                self.handle(Action::ReloadDiff);
            }
        }
    }

    fn sync_settings(&mut self, ui: &mut egui::Ui, actions: &mut Vec<Action>) {
        ui.label(egui::RichText::new(tr("Sync folder")).strong());
        ui.add_space(4.0);
        // Folder
        ui.horizontal_wrapped(|ui| {
            ui.label(tr("Folder:"));
            match &self.settings.sync_folder {
                Some(f) => {
                    ui.label(egui::RichText::new(f).monospace().small());
                    if ui.small_button(tr("Clear")).clicked() {
                        actions.push(Action::SetSyncFolder(None));
                    }
                }
                None => {
                    ui.weak(tr("not set"));
                }
            }
        });
        ui.horizontal_wrapped(|ui| {
            for (label, path) in margin_core::sync::detect_providers() {
                if ui.small_button(&label).on_hover_text(path.display().to_string()).clicked() {
                    actions.push(Action::SetSyncFolder(Some(path.display().to_string())));
                }
            }
            if crate::platform::can_pick_folder() {
                if ui.small_button(tr("Choose folder…")).clicked()
                    && let Some(p) = crate::platform::pick_folder(tr("Choose the sync folder"))
                {
                    actions.push(Action::SetSyncFolder(Some(p.display().to_string())));
                }
            } else {
                ui.add(egui::TextEdit::singleline(&mut self.sync_folder_input).hint_text("/path/to/synced/folder").desired_width(200.0));
                if ui.small_button(tr("Use")).clicked() && !self.sync_folder_input.trim().is_empty() {
                    actions.push(Action::SetSyncFolder(Some(self.sync_folder_input.trim().to_string())));
                }
            }
        });
        ui.add_space(16.0);
        // This repository
        ui.label(egui::RichText::new(tr("This repository")).strong());
        ui.add_space(4.0);
        self.repo_sync_ui(ui, actions);
    }

    /// After Accounts changed: config.json + Settings again, a new Jira
    /// client, and every tab's GitHub connection redone.
    fn reload_accounts(&mut self) {
        self.cfg = config::with_accounts(config::load_config(), &self.settings);
        self.tasks = tasks::provider_from_config(&self.cfg).map(Arc::from);
        // a Jira that can't be used: say why under its form (not just on stderr)
        if let (Some(j), None) = (&self.cfg.jira, &self.tasks)
            && let Err(e) = margin_core::tasks::Jira::new(j)
        {
            self.acct_test.insert("jira", Some(Err(e.0)));
        }
        self.task_cache.clear();
        self.my_tasks = None;
        for t in self.rv.iter_mut().chain(self.others.iter_mut()) {
            t.github = None;
            t.github_error = None;
            t.prs.clear();
            t.pr_detail.clear();
            t.pr_requested.clear();
            t.github_checked = false;
        }
        self.connect_github();
        if let Err(e) = config::save_settings(&self.settings) {
            self.err(e);
        }
    }

    /// Settings → Accounts: GitHub and Jira connections, entered here
    /// (config.json still works, and loses to what's set here).
    fn settings_accounts(&mut self, ui: &mut egui::Ui) {
        use margin_core::config::{JiraConfig, JiraFlavor};
        let status = |ui: &mut egui::Ui, t: Option<&Option<Result<String, String>>>| match t {
            Some(None) => {
                ui.horizontal(|ui| {
                    ui.spinner();
                    ui.weak(tr("Checking…"));
                });
            }
            Some(Some(Ok(who))) => {
                ui.label(egui::RichText::new(tf!("✓ Connected as {who}", who = who)).color(theme::ADDED()));
            }
            Some(Some(Err(e))) => {
                ui.label(egui::RichText::new(format!("✗ {e}")).color(theme::ERROR()));
            }
            None => {}
        };
        let label_w = 90.0 * (ui.style().text_styles[&egui::TextStyle::Body].size / 13.0).max(1.0);
        let row = |ui: &mut egui::Ui, label: &str, add: &mut dyn FnMut(&mut egui::Ui)| {
            ui.horizontal(|ui| {
                ui.add_sized([label_w, ui.spacing().interact_size.y], egui::Label::new(egui::RichText::new(label).color(theme::TEXT_DIM())));
                add(ui);
            });
        };

        // ---------------------------------------------------------- GitHub
        let host = self.acct_gh_host.trim().to_lowercase();
        let host = if host.is_empty() { "github.com".to_string() } else { host };
        let found = config::github_token_with_source(&host);
        let gh_help = match &found {
            Some((_, src)) => tf!("Token for {host}: {src}. Used for pull request status, review threads and GitHub Issues.", host = host, src = src),
            None => tf!("No token for {host} yet. Create one at {host}/settings/tokens (classic: the repo scope; fine-grained: Pull requests, Issues and Contents, read and write), or sign in with the GitHub CLI (gh auth login).", host = host),
        };
        let mut gh_action: Option<&str> = None;
        setting(ui, tr("GitHub"), &gh_help, |ui| {
            row(ui, tr("Host"), &mut |ui| {
                ui.add(egui::TextEdit::singleline(&mut self.acct_gh_host).hint_text("github.com").desired_width(260.0))
                    .on_hover_text(tr("github.com, or your GitHub Enterprise host"));
            });
            row(ui, tr("Token"), &mut |ui| {
                let hint = if found.is_some() { tr("•••••••• (saved; type to replace)") } else { tr("ghp_… or github_pat_…") };
                ui.add(egui::TextEdit::singleline(&mut self.acct_gh_token).password(true).hint_text(hint).desired_width(260.0));
            });
            ui.horizontal(|ui| {
                ui.add_space(label_w + ui.spacing().item_spacing.x);
                if ui.add_enabled(!self.acct_gh_token.trim().is_empty(), egui::Button::new(tr("Save"))).clicked() {
                    gh_action = Some("save");
                }
                if ui.add_enabled(found.is_some() || !self.acct_gh_token.trim().is_empty(), egui::Button::new(tr("Test"))).clicked() {
                    gh_action = Some("test");
                }
                if found.as_ref().is_some_and(|(_, s)| *s == "saved in Margin") && ui.button(tr("Remove")).clicked() {
                    gh_action = Some("remove");
                }
            });
            row(ui, "", &mut |ui| status(ui, self.acct_test.get("github")));
        });
        match gh_action {
            Some("save") => {
                let token = std::mem::take(&mut self.acct_gh_token);
                match config::store_secret("margin-github", &host, &token) {
                    Ok(()) => {
                        if host != "github.com" && !self.settings.github_hosts.contains(&host) {
                            self.settings.github_hosts.push(host.clone());
                        }
                        self.reload_accounts();
                        self.test_account("github");
                    }
                    Err(e) => self.err(tf!("Couldn't save the GitHub token: {e}", e = e)),
                }
            }
            Some("test") => self.test_account("github"),
            Some("remove") => {
                let _ = config::delete_secret("margin-github", &host);
                self.acct_test.remove("github");
                self.reload_accounts();
            }
            _ => {}
        }

        // ------------------------------------------------------------ Jira
        let from_file = self.settings.jira.is_none() && config::load_config().jira.is_some();
        let saved = self.settings.jira.clone().or_else(|| self.cfg.jira.clone());
        let mut j = self.acct_jira.clone().or_else(|| saved.clone()).unwrap_or_default();
        let has_token = !j.base_url.is_empty() && config::jira_token(&j).is_some();
        let jira_help = if from_file {
            tr("Set in config.json; changing anything here takes over from it.").to_string()
        } else if has_token {
            tr("Ticket titles, status and My tasks for keys such as PROJ-123.").to_string()
        } else {
            tr("Your Jira site, and an API token: Jira Cloud tokens are made at id.atlassian.com → Security → API tokens; Data Center uses a personal access token (profile → Personal Access Tokens).").to_string()
        };
        let mut jira_action: Option<&str> = None;
        setting(ui, tr("Jira"), &jira_help, |ui| {
            row(ui, tr("Site"), &mut |ui| {
                ui.add(egui::TextEdit::singleline(&mut j.base_url).hint_text("https://yourcompany.atlassian.net").desired_width(260.0));
            });
            row(ui, tr("Type"), &mut |ui| {
                ui.radio_value(&mut j.flavor, JiraFlavor::Cloud, tr("Cloud"));
                ui.radio_value(&mut j.flavor, JiraFlavor::DataCenter, tr("Data Center / Server"));
            });
            if j.flavor == JiraFlavor::Cloud {
                row(ui, tr("Email"), &mut |ui| {
                    let mut e = j.email.clone().unwrap_or_default();
                    if ui.add(egui::TextEdit::singleline(&mut e).hint_text(tr("you@company.com")).desired_width(260.0)).changed() {
                        j.email = Some(e.trim().to_string()).filter(|e| !e.is_empty());
                    }
                });
            }
            row(ui, tr("API token"), &mut |ui| {
                let hint = if has_token { tr("•••••••• (saved; type to replace)") } else { "API token" };
                ui.add(egui::TextEdit::singleline(&mut self.acct_jira_token).password(true).hint_text(hint).desired_width(260.0));
            });
            ui.horizontal(|ui| {
                ui.add_space(label_w + ui.spacing().item_spacing.x);
                let ready = j.base_url.starts_with("http") && (j.flavor == JiraFlavor::DataCenter || j.email.is_some());
                if ui.add_enabled(ready && (!self.acct_jira_token.trim().is_empty() || has_token), egui::Button::new(tr("Save"))).clicked() {
                    jira_action = Some("save");
                }
                if ui.add_enabled(ready && has_token, egui::Button::new(tr("Test"))).clicked() {
                    jira_action = Some("test");
                }
                if (self.settings.jira.is_some() || has_token) && ui.button(tr("Remove")).clicked() {
                    jira_action = Some("remove");
                }
            });
            row(ui, "", &mut |ui| status(ui, self.acct_test.get("jira")));
        });
        // keep what's typed until Save (the form is drawn again every frame)
        self.acct_jira = (Some(&j) != saved.as_ref()).then_some(j.clone());
        match jira_action {
            Some("save") => {
                self.acct_jira = None;
                let j = JiraConfig { base_url: j.base_url.trim().trim_end_matches('/').to_string(), ..j };
                let token = std::mem::take(&mut self.acct_jira_token);
                if !token.trim().is_empty()
                    && let Err(e) = config::store_secret("margin-jira", &config::jira_account(&j), &token)
                {
                    self.err(tf!("Couldn't save the Jira token: {e}", e = e));
                    return;
                }
                self.settings.jira = Some(j);
                self.reload_accounts();
                self.test_account("jira");
            }
            Some("test") => self.test_account("jira"),
            Some("remove") => {
                self.acct_jira = None;
                if let Some(old) = self.settings.jira.take().or_else(|| self.cfg.jira.clone()) {
                    let _ = config::delete_secret("margin-jira", &config::jira_account(&old));
                }
                self.acct_test.remove("jira");
                self.reload_accounts();
            }
            _ => {}
        }
        ui.label(
            egui::RichText::new(tf!("Tokens are kept in {store}, not in Margin's settings files.", store = margin_core::platform::secrets::store_name()))
            .small()
            .color(theme::TEXT_DIM()),
        );
    }

    /// Check a connection in the background (shown under its form).
    fn test_account(&mut self, which: &'static str) {
        self.acct_test.insert(which, None);
        match which {
            "github" => {
                let host = self.acct_gh_host.trim().to_lowercase();
                let host = if host.is_empty() { "github.com".to_string() } else { host };
                let typed = self.acct_gh_token.trim().to_string();
                let api = self.cfg.github.api_url.clone();
                self.jobs.spawn(move || {
                    let token = if typed.is_empty() { config::github_token(&host) } else { Some(typed) };
                    let result = match token {
                        Some(t) => GitHub::whoami(&host, &t, api.as_deref()).map_err(|e| e.0),
                        None => Err(tf!("no token for {host}", host = host)),
                    };
                    Msg::AccountTest { which: "github", result }
                });
            }
            _ => {
                let Some(j) = self.cfg.jira.clone() else {
                    self.acct_test.insert(which, Some(Err(tr("Jira isn't set up").into())));
                    return;
                };
                self.jobs.spawn(move || {
                    let result = margin_core::tasks::Jira::new(&j).and_then(|p| p.whoami()).map_err(|e| e.0);
                    Msg::AccountTest { which: "jira", result }
                });
            }
        }
    }

    /// Repository settings: what belongs to this repository rather than the
    /// app (tasks, notes sync, branches in the history). A fixed-size window
    /// like Settings; Esc or Close closes it.
    fn repo_settings_window(&mut self, ctx: &egui::Context, actions: &mut Vec<Action>) {
        if !self.show_repo_settings {
            return;
        }
        let Some(name) = self.rv.as_ref().map(|rv| rv.repo.name()) else {
            self.show_repo_settings = false;
            return;
        };
        let k = (ctx.global_style().text_styles[&egui::TextStyle::Body].size / 13.0).max(1.0);
        let screen = ctx.content_rect().size();
        let (w, h) = ((560.0 * k).min(screen.x - 60.0).max(380.0), (440.0 * k).min(screen.y - 160.0).max(220.0));
        let mut close = false;
        let modal = egui::Modal::new(egui::Id::unique("repo_settings")).show(ctx, |ui| {
            ui.set_width(w);
            ui.horizontal(|ui| {
                ui.add(crate::icons::image(ui.ctx(), crate::icons::Icon::Repo, 18.0, theme::TEXT()));
                ui.heading(&name);
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    if ui.button(tr("Close")).clicked() {
                        close = true;
                    }
                    ui.label(egui::RichText::new(tr("Repository settings · saved automatically")).small().color(theme::TEXT_DIM()));
                });
            });
            ui.separator();
            egui::ScrollArea::vertical().max_height(h).min_scrolled_height(h).auto_shrink([false, false]).show(ui, |ui| {
                ui.set_width(w - 14.0);
                ui.add_space(6.0);
                self.repo_tasks_ui(ui, actions);
                ui.label(egui::RichText::new(tr("Notes sync")).strong());
                ui.add_space(4.0);
                self.repo_sync_ui(ui, actions);
                ui.add_space(16.0);
                self.repo_history_ui(ui, actions);
            });
        });
        if close || modal.should_close() {
            self.show_repo_settings = false;
        }
    }

    /// Where this repository's task keys come from.
    fn repo_tasks_ui(&mut self, ui: &mut egui::Ui, actions: &mut Vec<Action>) {
        use margin_core::config::TaskSource;
        let Some(rv) = &self.rv else { return };
        let has_gh = rv.looks_github;
        let jira = self.tasks.is_some();
        let cur = self.settings.repo_tasks.get(&rv.repo_id).cloned().unwrap_or_default();
        let mut pick = cur.clone();
        let help = match &cur {
            TaskSource::Default => tr("Uses the app-wide default: Jira (Settings → Accounts), else the default ticket link (Settings → Tasks).").to_string(),
            TaskSource::Off => tr("No task keys or ticket links in this repository.").to_string(),
            TaskSource::Link { .. } => "Keys such as PROJ-123 link to this site, or to a link with {key}.".to_string(),
            TaskSource::Jira => if jira { tr("Titles and status from Jira (Settings → Accounts).").into() } else { tr("Jira isn't connected yet (Settings → Accounts): keys won't link.").into() },
            TaskSource::Github => {
                if has_gh {
                    tr("Issues of this repository on GitHub: #123 in commits, and branches like 123-fix or feature/123-x (pull request numbers are skipped). Titles, state and My tasks come from GitHub.").into()
                } else {
                    tr("This repository has no GitHub remote (origin).").into()
                }
            }
        };
        setting(ui, tr("Tasks"), &help, |ui| {
            ui.horizontal_wrapped(|ui| {
                ui.radio_value(&mut pick, TaskSource::Default, tr("Default"));
                ui.add_enabled_ui(has_gh, |ui| ui.radio_value(&mut pick, TaskSource::Github, tr("GitHub Issues")));
                ui.radio_value(&mut pick, TaskSource::Jira, tr("Jira"));
                let is_link = matches!(pick, TaskSource::Link { .. });
                if ui.radio(is_link, tr("Ticket link")).clicked() && !is_link {
                    pick = TaskSource::Link { url: self.settings.ticket_url.clone().unwrap_or_default() };
                }
                ui.radio_value(&mut pick, TaskSource::Off, tr("Off"));
            });
            if let TaskSource::Link { url } = &mut pick {
                ui.add(egui::TextEdit::singleline(url).hint_text("https://linear.app/acme/issue/{key}").desired_width(f32::INFINITY));
            }
        });
        // what this means right now, and the way to fix it if nothing links
        let jira_site = self.cfg.jira.as_ref().map(|j| j.base_url.clone()).unwrap_or_default();
        let (line, ok) = match &cur {
            TaskSource::Default | TaskSource::Jira if jira => (tf!("Keys such as PROJ-123 link to Jira ({jira_site}), with titles and status.", jira_site = jira_site), true),
            TaskSource::Default if self.settings.ticket_url.is_some() => (tr("Keys such as PROJ-123 link to the default ticket link (no titles: connect Jira for those).").to_string(), true),
            TaskSource::Default | TaskSource::Jira => (tr("Jira isn't connected: keys such as PROJ-123 don't link yet.").to_string(), false),
            TaskSource::Github if rv.github.is_some() => (tr("#123 links to GitHub Issues. Keys such as PROJ-123 aren't linked in this repository.").to_string(), true),
            TaskSource::Github => (tr("GitHub isn't connected for this repository: #123 links, but without titles.").to_string(), false),
            TaskSource::Link { .. } => (tr("Keys link to the address above (no titles).").to_string(), true),
            TaskSource::Off => (String::new(), true),
        };
        if !line.is_empty() {
            ui.horizontal_wrapped(|ui| {
                ui.label(egui::RichText::new(if ok { "✓" } else { "!" }).color(if ok { theme::ADDED() } else { theme::ACCENT() }));
                ui.label(egui::RichText::new(line).color(theme::TEXT_DIM()));
                if !ok && ui.link(tr("Settings → Accounts")).clicked() {
                    self.settings_tab = SettingsTab::Accounts;
                    self.show_repo_settings = false;
                    self.show_settings = true;
                }
            });
            ui.add_space(12.0);
        }
        if pick != cur {
            actions.push(Action::SetRepoTasks(pick));
        }
    }

    /// Which branches the history shows by default (the eye filter).
    fn repo_history_ui(&mut self, ui: &mut egui::Ui, actions: &mut Vec<Action>) {
        use margin_core::history::HistoryFilter;
        let Some(rv) = &self.rv else { return };
        let Some(snap) = &rv.snap else { return };
        let f = &rv.graph_filter;
        let (shown, total) = f.counts(&snap.refs);
        let help = tr("Also from the eye next to each branch in the sidebar. Saved for this repository (and its worktrees).");
        setting(ui, tr("Branches in the history"), help, |ui| {
            ui.label(format!("{}{}", tf!("{shown} of {total} branches shown", shown = shown, total = total), if f.hide_tags { tr(" · tags hidden") } else { "" }));
            ui.horizontal_wrapped(|ui| {
                if ui.button(tr("Major branches only")).on_hover_text(tr("The current branch and its upstream, and main / master / develop / …")).clicked() {
                    actions.push(Action::SetGraphFilter(HistoryFilter::reset(false, f.hide_tags)));
                }
                if ui.button(tr("Show all branches")).clicked() {
                    actions.push(Action::SetGraphFilter(HistoryFilter::reset(true, f.hide_tags)));
                }
                let mut nf = f.clone();
                let mut hide = f.hide_tags;
                if ui.checkbox(&mut hide, tr("Hide tags")).changed() {
                    nf.hide_tags = hide;
                    actions.push(Action::SetGraphFilter(nf));
                }
            });
        });
    }

    /// The active repository's notes sync switch and status (Settings → Notes
    /// sync, and Repository settings).
    fn repo_sync_ui(&mut self, ui: &mut egui::Ui, actions: &mut Vec<Action>) {
        use margin_core::sync::RepoSync;
        let Some(rv) = &self.rv else { return };
        let on = self.settings.synced_repos.contains(&rv.repo_id);
        let mut want = on;
        if ui.checkbox(&mut want, tf!("Sync notes for {repo}", repo = rv.repo.name())).changed() {
            actions.push(Action::SetNotesSync(want));
        }
        let (text, color) = sync_status_text(rv);
        if !text.is_empty() {
            ui.horizontal_wrapped(|ui| {
                ui.label(egui::RichText::new(text).small().color(color));
                if matches!(rv.sync_state, RepoSync::Active { .. }) && ui.small_button(tr("Sync now")).clicked() {
                    actions.push(Action::SyncNow);
                }
            });
        }
        let n = self.settings.synced_repos.len();
        if n > 0 {
            ui.label(egui::RichText::new(tfn!(n, "{n} repository with sync on", "{n} repositories with sync on")).small().color(theme::TEXT_DIM()));
        }
    }
}

/// Human status for a tab's notes sync: ("synced 2 min ago", colour).
pub fn sync_status_text(rv: &RepoView) -> (String, egui::Color32) {
    use margin_core::sync::RepoSync;
    match &rv.sync_state {
        RepoSync::Off => (String::new(), theme::TEXT_DIM()),
        RepoSync::NoFolder => (tr("Sync is on, but no sync folder is set (or it's not available)").into(), theme::ACCENT()),
        RepoSync::Active { remote } => match &rv.sync.lock().unwrap().last {
            None => (tf!("Syncing with {folder}", folder = remote.display()), theme::TEXT_DIM()),
            Some((t, Ok(_))) => (tf!("Synced {ago} · {folder}", ago = ago(*t), folder = remote.display()), theme::ADDED()),
            Some((_, Err(e))) => (tf!("Sync failed: {e}", e = e), theme::ERROR()),
        },
    }
}

/// "just now", "4 min ago", "2 h ago"
fn ago(t: std::time::Instant) -> String {
    let s = t.elapsed().as_secs();
    match s {
        0..=59 => tr("just now").into(),
        60..=3599 => tf!("{n} min ago", n = s / 60),
        _ => tf!("{n} h ago", n = s / 3600),
    }
}

fn open_path(path: &std::path::Path, terminal: bool, app: &mut MarginApp) {
    let r = if terminal { crate::platform::open_terminal(path) } else { crate::platform::reveal(path) };
    if let Err(e) = r {
        app.err(format!("open {}: {e}", path.display()));
    }
}

/// Links from task keys to tickets for one repository (see `MarginApp::task_links`).
#[derive(Clone, Default)]
pub struct TaskLinks {
    /// GitHub Issues: `https://github.com/o/r/issues/` (the number is appended).
    github: Option<String>,
    /// A site (`https://acme.atlassian.net` → /browse/KEY) or a `{key}` template.
    template: Option<String>,
}

impl TaskLinks {
    pub fn link(&self, key: &str) -> Option<String> {
        if let Some(g) = &self.github {
            return key.strip_prefix('#').map(|n| format!("{g}{n}"));
        }
        self.template.as_deref().and_then(|t| tasks::ticket_link(t, key))
    }
}

/// Task cache key: GitHub issue numbers are per repository ("#12" differs
/// between repos), tracker keys aren't.
pub fn task_cache_key(rv: &RepoView, key: &str) -> String {
    if rv.task_style == margin_core::tasks::KeyStyle::Github { format!("{}{key}", rv.repo_id) } else { key.to_string() }
}

/// A log line for Settings → Logs: "12-08 10:11" (local time as logged),
/// whether it's an error, and the message without the program and pid.
fn log_line_parts(line: &str) -> (String, bool, String) {
    let mut it = line.splitn(3, ' ');
    let (stamp, rest) = (it.next().unwrap_or(""), it.next().unwrap_or(""));
    let error = rest == "ERROR";
    let tail = it.next().unwrap_or("").trim_start();
    let msg = tail.split_once("] ").map(|x| x.1).unwrap_or(tail);
    let when = match (stamp.get(5..10), stamp.get(11..16)) {
        (Some(d), Some(t)) => format!("{d} {t}"),
        _ => String::new(),
    };
    (when, error, msg.to_string())
}

/// Help → Margin Help, and the bug report form behind Settings → Logs → Report a problem…
const HELP_URL: &str = "https://github.com/wiggleji/margin#readme";
const ISSUES_URL: &str = "https://github.com/wiggleji/margin/issues/new";

/// A new bug report on GitHub, its fields filled in (the bug_report form's
/// ids): Margin's version, the system and git, and the log's recent warnings
/// and errors. The person sees and edits all of it before submitting; nothing
/// is sent by Margin itself.
fn report_url(crash: Option<&str>) -> String {
    let enc = |s: &str| -> String {
        s.bytes()
            .map(|b| match b {
                b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' => (b as char).to_string(),
                _ => format!("%{b:02X}"),
            })
            .collect()
    };
    let os = match std::env::consts::OS {
        // the macOS version helps most with drawing and menu bugs
        "macos" => match std::process::Command::new("sw_vers").arg("-productVersion").output() {
            Ok(o) if o.status.success() => format!("macOS {}", String::from_utf8_lossy(&o.stdout).trim()),
            _ => "macOS".into(),
        },
        "windows" => "Windows".into(),
        "linux" => "Linux".into(),
        other => other.into(),
    };
    let system = format!(
        "{os} {} · git {} · language {}",
        std::env::consts::ARCH,
        margin_core::git::version().unwrap_or_else(|| "?".into()),
        crate::i18n::cur().id()
    );
    let title = crash.map(|c| format!("Crash: {}", margin_core::log::clip(c.trim_start_matches("crashed: "), 90))).unwrap_or_default();
    let what = if crash.is_some() { "Margin closed unexpectedly. What I was doing:\n\n" } else { "" };
    // newest problems first to go when the link would get too long
    let mut lines = margin_core::log::recent_problems(30);
    loop {
        let log = if lines.is_empty() { String::new() } else { format!("```\n{}\n```", lines.join("\n")) };
        let url = format!(
            "{ISSUES_URL}?template=bug_report.yml&title={}&what={}&margin={}&os={}&log={}",
            enc(&title),
            enc(what),
            enc(env!("CARGO_PKG_VERSION")),
            enc(&system),
            enc(&log)
        );
        if url.len() <= 7000 || lines.is_empty() {
            return url;
        }
        lines.remove(0);
    }
}

fn open_url(url: &str, app: &mut MarginApp) {
    if let Some(target) = url.strip_prefix("margin:") {
        // Internal links: margin:commit:<sha>, margin:task:KEY, margin:branch:name
        match NoteTarget::parse(target) {
            Ok(NoteTarget::Commit(c)) => {
                let full = app.rv.as_ref().and_then(|rv| rv.repo.resolve(&c).ok()).unwrap_or(c);
                app.handle(Action::JumpTo(full));
            }
            Ok(NoteTarget::Task(k)) => app.handle(Action::FocusTask(k)),
            Ok(NoteTarget::Branch(b)) => app.handle(Action::FocusBranch(b)),
            Ok(NoteTarget::Repo) => app.handle(Action::OpenNote(NoteTarget::Repo)),
            Err(e) => app.err(e),
        }
        return;
    }
    if !margin_core::markdown::link_allowed(url) || !(url.starts_with("http") || url.starts_with("mailto:")) {
        return app.err(tf!("Refusing to open {url}", url = url));
    }
    if let Err(e) = crate::platform::open_url(url) {
        app.err(tf!("open {url}: {e}", url = url, e = e));
    }
}


fn branch_menu(ui: &mut egui::Ui, nodes: &[crate::branch_tree::Node<&margin_core::git::RefInfo>], actions: &mut Vec<Action>) {
    for n in nodes {
        match n {
            crate::branch_tree::Node::Leaf { label, item: r } => {
                let resp = ui.add_enabled(!r.is_head, egui::Button::new(mark_atoms(label.as_str(), None)));
                mark_dot(ui, &resp, r.is_head);
                if resp.on_hover_text(&r.name).clicked() {
                    actions.push(Action::Checkout(r.name.clone()));
                    ui.close();
                }
            }
            crate::branch_tree::Node::Group { label, children, count, .. } => {
                let has_head = crate::branch_tree::any(children, &|r: &&margin_core::git::RefInfo| r.is_head);
                let resp = ui.menu_button(mark_atoms(label.as_str(), Some(*count)), |ui| branch_menu(ui, children, actions)).response;
                mark_dot(ui, &resp, has_head);
            }
        }
    }
}

/// Width of the mark column in menus (the ● of the current branch or tab):
/// every row reserves it, so names start at one left edge.
const MARK_W: f32 = 10.0;

/// A menu row's content: the mark column, the text, and a dim count.
fn mark_atoms(text: &str, count: Option<usize>) -> egui::Atoms<'static> {
    let mut atoms = egui::Atoms::new((egui::Atom::custom(egui::IdSalt::new("menu-mark"), egui::vec2(MARK_W, 8.0)), text.to_string()));
    if let Some(n) = count {
        atoms.push_right(egui::RichText::new(n.to_string()).weak());
    }
    atoms
}

/// Paint the ● in a menu row's mark column (see `mark_atoms`).
fn mark_dot(ui: &egui::Ui, resp: &egui::Response, on: bool) {
    if on {
        let c = egui::pos2(resp.rect.left() + ui.spacing().button_padding.x + MARK_W / 2.0, resp.rect.center().y);
        ui.painter().circle_filled(c, 3.0, theme::TEXT_DIM());
    }
}

/// A toolbar button with an icon, a word and, when `n` > 0, a count in a
/// pill (orange when `hot`: commits waiting to come in).
fn count_button(ui: &mut egui::Ui, icon: crate::icons::Icon, word: &str, n: u32, hot: bool, isz: f32) -> egui::Response {
    let small = egui::TextStyle::Small.resolve(ui.style());
    let count = n.to_string();
    let tw = ui.fonts_mut(|f| f.layout_no_wrap(count.clone(), small.clone(), theme::TEXT()).size().x);
    let pill_id = egui::IdSalt::new(("toolbar-count", word));
    let mut atoms = egui::Atoms::new((crate::icons::image(ui.ctx(), icon, isz, theme::TEXT()), word));
    if n > 0 {
        atoms.push_right(egui::Atom::custom(pill_id, egui::vec2((tw + 10.0).max(isz + 2.0), isz)));
    }
    let r = egui::Button::new(atoms).image_tint_follows_text_color(true).atom_ui(ui);
    if n > 0
        && let Some(pr) = r.rect(pill_id)
    {
        let pill = egui::Rect::from_center_size(pr.center(), egui::vec2(pr.width(), (isz - 1.0).max(12.0)));
        let (bg, fg) = if hot { (theme::ACCENT(), theme::BG_DARK()) } else { (theme::TEXT_DIM().gamma_multiply(0.3), theme::TEXT()) };
        let p = ui.painter();
        p.rect_filled(pill, pill.height() / 2.0, if ui.is_enabled() { bg } else { bg.gamma_multiply(0.5) });
        p.text(pill.center(), egui::Align2::CENTER_CENTER, count, small, fg);
    }
    r.response
}

/// Fetch: the sync icon (turning while a fetch runs; a dot when auto-fetch
/// is on) and the word, always the same width.
fn fetch_button(ui: &mut egui::Ui, auto: bool, fetching: bool, isz: f32) -> egui::Response {
    let icon_id = egui::IdSalt::new("toolbar-fetch-icon");
    let r = egui::Button::new((egui::Atom::custom(icon_id, egui::vec2(isz, isz)), tr("Fetch"))).atom_ui(ui);
    if let Some(ir) = r.rect(icon_id) {
        let tint = if ui.is_enabled() || fetching { theme::TEXT() } else { theme::TEXT_DIM() };
        let tex = crate::icons::texture(ui.ctx(), crate::icons::Icon::Sync, isz);
        let mut img = egui::Image::from_texture(tex).tint(tint);
        if fetching {
            let t = ui.input(|i| i.time) as f32;
            img = img.rotate(t * std::f32::consts::TAU, egui::vec2(0.5, 0.5));
            ui.ctx().request_repaint();
        }
        img.paint_at(ui, ir);
        if auto {
            let c = ir.right_top() + egui::vec2(-1.0, 2.0);
            ui.painter().circle_filled(c, 3.2, ui.visuals().widgets.inactive.weak_bg_fill);
            ui.painter().circle_filled(c, 2.2, theme::ADDED());
        }
    }
    r.response
}

/// Names of git operations (`op` labels): English inside, shown with
/// `tr_dyn` in the busy line, status messages and Undo; listed for the
/// translation test.
#[cfg(test)]
#[allow(dead_code)]
fn op_label_texts() -> Vec<String> {
    use crate::i18n::tr_dyn;
    vec![
        tr_dyn("merge"),
        tr_dyn("rebase"),
        tr_dyn("cherry-pick"),
        tr_dyn("revert"),
        tr_dyn("Add remote"),
        tr_dyn("Add worktree"),
        tr_dyn("Branch from stash"),
        tr_dyn("Checkout"),
        tr_dyn("Cherry-pick"),
        tr_dyn("Commit"),
        tr_dyn("Create branch"),
        tr_dyn("Create tag"),
        tr_dyn("Delete branch"),
        tr_dyn("Delete branches"),
        tr_dyn("Delete remote branch"),
        tr_dyn("Delete remote tag"),
        tr_dyn("Delete tag"),
        tr_dyn("Discard"),
        tr_dyn("Fetch"),
        tr_dyn("Fix up"),
        tr_dyn("Git flow init"),
        tr_dyn("Merge"),
        tr_dyn("Prune worktrees"),
        tr_dyn("Pull"),
        tr_dyn("Pull --rebase"),
        tr_dyn("Push"),
        tr_dyn("Push branch"),
        tr_dyn("Push tag"),
        tr_dyn("Push tags"),
        tr_dyn("Rebase"),
        tr_dyn("Remove remote"),
        tr_dyn("Remove worktree"),
        tr_dyn("Rename branch"),
        tr_dyn("Rename remote"),
        tr_dyn("Reset"),
        tr_dyn("Resolve"),
        tr_dyn("Revert"),
        tr_dyn("Set remote URL"),
        tr_dyn("Set upstream"),
        tr_dyn("Skip commit"),
        tr_dyn("Start over"),
        tr_dyn("Stage"),
        tr_dyn("Stash"),
        tr_dyn("Stash apply"),
        tr_dyn("Stash drop"),
        tr_dyn("Stash pop"),
        tr_dyn("Submodule sync"),
        tr_dyn("Submodule update"),
        tr_dyn("Unstage"),
        tr_dyn("Hunk"),
    ]
}
