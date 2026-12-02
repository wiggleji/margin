//! Native menu bar (macOS): Margin, File, Edit, Repository, Navigate, Window, Help.
//!
//! Items map to `Cmd`s that `MarginApp::menu_cmd` turns into the same actions
//! as buttons, shortcuts and the ⌘P palette. A menu item with a shortcut
//! receives that key before the window does, so on macOS the shortcuts below
//! reach the app only through the menu. The Edit items therefore re-inject
//! the matching egui events (copy, paste, undo…) for the focused text field.
//!
//! Other platforms have no menu bar; `MenuBar` is a no-op there.

/// What a menu item asks for.
#[derive(Clone, Debug, PartialEq, Eq)]
#[cfg_attr(not(target_os = "macos"), allow(dead_code))]
pub enum Cmd {
    // Margin
    Settings,
    InstallCli,
    CheckUpdates,
    // File
    OpenFolder,
    OpenRecent(String),
    SaveNote,
    CloseTab,
    Reveal,
    Terminal,
    // Edit
    Undo,
    Redo,
    Cut,
    Copy,
    Paste,
    SelectAll,
    FindCommits,
    // Repository
    Fetch,
    Pull,
    Push,
    Commit,
    Stash,
    NewBranch,
    /// Start a palette command by key (`Group/Title`).
    Palette(&'static str),
    Refresh,
    // Navigate
    CommandPalette,
    Back,
    Forward,
    WorkingDirectory,
    FocusDiff,
    /// All repositories (⌘0), and back.
    Overview,
    // View
    ToggleView(&'static str),
    // Window
    NextTab,
    PrevTab,
    // Help
    Help,
    ReportIssue,
}

#[cfg(target_os = "macos")]
pub use mac::MenuBar;

#[cfg(not(target_os = "macos"))]
pub struct MenuBar;

#[cfg(not(target_os = "macos"))]
impl MenuBar {
    pub fn new(_ctx: &eframe::egui::Context) -> Self {
        MenuBar
    }
    pub fn update(&mut self, _recent: &[String], _has_repo: bool, _hidden: &[String], _focus: bool, _overview: bool) {}
    pub fn poll(&mut self) -> Vec<Cmd> {
        vec![]
    }
}

#[cfg(target_os = "macos")]
mod mac {
    use super::Cmd;
    use crate::i18n::tr;
    use eframe::egui;
    use muda::{AboutMetadata, CheckMenuItem, Menu, MenuEvent, MenuId, MenuItem, PredefinedMenuItem, Submenu, accelerator::Accelerator};
    use std::collections::HashMap;
    use std::sync::mpsc::{Receiver, channel};

    pub struct MenuBar {
        _menu: Menu,
        ids: HashMap<MenuId, Cmd>,
        rx: Receiver<MenuId>,
        recent: Submenu,
        recent_items: Vec<MenuItem>,
        /// Items that need an open repository.
        repo_items: Vec<MenuItem>,
        repo_menus: Vec<Submenu>,
        shown: Option<(Vec<String>, bool)>,
        /// View's check items: (view id, or "focus"), kept in step with the app.
        checks: Vec<(String, CheckMenuItem)>,
        view_shown: Option<(Vec<String>, bool, bool)>,
    }

    struct Builder {
        ids: HashMap<MenuId, Cmd>,
        repo_items: Vec<MenuItem>,
        checks: Vec<(String, CheckMenuItem)>,
    }

    impl Builder {
        /// A menu item; `key` like "cmd+KeyR" (muda accelerator syntax).
        fn item(&mut self, title: &str, key: Option<&str>, cmd: Cmd) -> MenuItem {
            let accel = key.map(|k| k.parse::<Accelerator>().expect("valid accelerator"));
            let it = MenuItem::new(title, true, accel);
            self.ids.insert(it.id().clone(), cmd);
            it
        }
        /// A View item with a check mark for `view` (a view id, or "focus").
        fn check(&mut self, title: &str, key: Option<&str>, view: &str, cmd: Cmd) -> CheckMenuItem {
            let accel = key.map(|k| k.parse::<Accelerator>().expect("valid accelerator"));
            let it = CheckMenuItem::new(title, true, false, accel);
            self.ids.insert(it.id().clone(), cmd);
            self.checks.push((view.to_string(), it.clone()));
            it
        }
        /// Same, disabled while no repository is open.
        fn repo(&mut self, title: &str, key: Option<&str>, cmd: Cmd) -> MenuItem {
            let it = self.item(title, key, cmd);
            self.repo_items.push(it.clone());
            it
        }
    }

    fn sep() -> PredefinedMenuItem {
        PredefinedMenuItem::separator()
    }

    impl MenuBar {
        /// Install the menu bar. Must run on the main thread once the app has
        /// launched (eframe's app-creation callback qualifies).
        pub fn new(ctx: &egui::Context) -> Self {
            let mut b = Builder { ids: HashMap::new(), repo_items: vec![], checks: vec![] };
            let menu = Menu::new();

            // --- Margin (application menu; macOS titles it with the app name)
            let about = AboutMetadata { name: Some("Margin".into()), version: Some(env!("CARGO_PKG_VERSION").into()), ..Default::default() };
            let app = Submenu::with_items(
                "Margin",
                true,
                &[
                    &PredefinedMenuItem::about(Some(tr("About Margin")), Some(about)),
                    &b.item(tr("Check for Updates…"), None, Cmd::CheckUpdates),
                    &sep(),
                    &b.item(tr("Settings…"), Some("cmd+Comma"), Cmd::Settings),
                    &b.item(tr("Install 'margin' Command…"), None, Cmd::InstallCli),
                    &sep(),
                    &PredefinedMenuItem::services(None),
                    &sep(),
                    &PredefinedMenuItem::hide(Some(tr("Hide Margin"))),
                    &PredefinedMenuItem::hide_others(None),
                    &PredefinedMenuItem::show_all(None),
                    &sep(),
                    &PredefinedMenuItem::quit(Some(tr("Quit Margin"))),
                ],
            )
            .expect("app menu");

            // --- File
            let recent = Submenu::new(tr("Open Recent"), true);
            let file = Submenu::with_items(
                tr("File"),
                true,
                &[
                    &b.item(tr("Open Folder…"), Some("cmd+KeyO"), Cmd::OpenFolder),
                    &recent,
                    &sep(),
                    &b.repo(tr("Save Note"), Some("cmd+KeyS"), Cmd::SaveNote),
                    &sep(),
                    &b.repo(tr("Reveal in Finder"), None, Cmd::Reveal),
                    &b.repo(tr("Open in Terminal"), None, Cmd::Terminal),
                    &sep(),
                    &b.repo(tr("Close Tab"), Some("cmd+KeyW"), Cmd::CloseTab),
                ],
            )
            .expect("file menu");

            // --- Edit
            let edit = Submenu::with_items(
                tr("Edit"),
                true,
                &[
                    &b.item(tr("Undo"), Some("cmd+KeyZ"), Cmd::Undo),
                    &b.item(tr("Redo"), Some("shift+cmd+KeyZ"), Cmd::Redo),
                    &sep(),
                    &b.item(tr("Cut"), Some("cmd+KeyX"), Cmd::Cut),
                    &b.item(tr("Copy"), Some("cmd+KeyC"), Cmd::Copy),
                    &b.item(tr("Paste"), Some("cmd+KeyV"), Cmd::Paste),
                    &b.item(tr("Select All"), Some("cmd+KeyA"), Cmd::SelectAll),
                    &sep(),
                    &b.repo(tr("Find Commits…"), Some("cmd+KeyF"), Cmd::FindCommits),
                ],
            )
            .expect("edit menu");

            // --- Repository
            let repository = Submenu::with_items(
                tr("Repository"),
                true,
                &[
                    &b.repo(tr("Fetch"), None, Cmd::Fetch),
                    &b.repo(tr("Pull"), None, Cmd::Pull),
                    &b.repo(tr("Push"), None, Cmd::Push),
                    &sep(),
                    &b.repo(tr("Commit…"), None, Cmd::Commit),
                    &b.repo(tr("Stash Changes"), None, Cmd::Stash),
                    &sep(),
                    &b.repo(tr("New Branch…"), Some("shift+cmd+KeyN"), Cmd::NewBranch),
                    &b.repo(tr("Checkout Branch…"), None, Cmd::Palette("Branch/Checkout branch…")),
                    &b.repo(tr("Merge Branch…"), None, Cmd::Palette("Branch/Merge branch into current…")),
                    &b.repo(tr("Rebase onto…"), None, Cmd::Palette("Branch/Rebase current branch onto…")),
                    &b.repo(tr("Create Tag…"), None, Cmd::Palette("Tag/Create tag…")),
                    &sep(),
                    &b.repo(tr("Add Worktree…"), None, Cmd::Palette("Worktree/Add worktree for branch…")),
                    &b.repo(tr("Git Flow…"), None, Cmd::Palette("git flow")),
                    &sep(),
                    &b.repo(tr("Insights"), None, Cmd::Palette("Repository/Insights")),
                    &b.repo(tr("File History…"), None, Cmd::Palette("Repository/File history…")),
                    &b.repo(tr("Blame File…"), None, Cmd::Palette("Repository/Blame file…")),
                    &sep(),
                    &b.repo(tr("Refresh"), Some("cmd+KeyR"), Cmd::Refresh),
                ],
            )
            .expect("repository menu");

            // --- Navigate
            let navigate = Submenu::with_items(
                tr("Navigate"),
                true,
                &[
                    &b.item(tr("Command Palette…"), Some("cmd+KeyP"), Cmd::CommandPalette),
                    &sep(),
                    &b.repo(tr("Back"), Some("cmd+BracketLeft"), Cmd::Back),
                    &b.repo(tr("Forward"), Some("cmd+BracketRight"), Cmd::Forward),
                    &sep(),
                    &b.repo(tr("Working Directory"), None, Cmd::WorkingDirectory),
                    &b.repo(tr("Go to Branch…"), None, Cmd::Palette("Go to/Go to branch…")),
                    &b.repo(tr("Go to Tag…"), None, Cmd::Palette("Go to/Go to tag…")),
                    &b.repo(tr("Go to Commit…"), None, Cmd::Palette("Go to/Go to commit…")),
                ],
            )
            .expect("navigate menu");

            // --- View: panels and sidebar sections (check marks follow the app)
            let sections = Submenu::new(tr("Sidebar Sections"), true);
            for (id, label) in crate::view::SECTIONS {
                let view: &'static str = Box::leak(crate::view::section_id(id).into_boxed_str());
                let _ = sections.append(&b.check(label, None, view, Cmd::ToggleView(view)));
            }
            // (checked while open: the same ⌘0 goes back to the tab)
            let overview = b.check(tr("All Repositories"), Some("cmd+Digit0"), "overview", Cmd::Overview);
            let mut view_items: Vec<CheckMenuItem> = vec![b.check(tr("Focus on Diff"), Some("shift+cmd+Enter"), "focus", Cmd::FocusDiff)];
            for p in &crate::view::PANES {
                view_items.push(b.check(p.label, Some(&format!("alt+cmd+Digit{}", p.digit)), p.id, Cmd::ToggleView(p.id)));
            }
            let view = Submenu::new(tr("View"), true);
            let _ = view.append(&overview);
            let _ = view.append(&view_items[0]);
            let _ = view.append(&sep());
            for it in &view_items[1..] {
                let _ = view.append(it);
            }
            let _ = view.append(&sep());
            let _ = view.append(&sections);

            // --- Window
            let window = Submenu::with_items(
                tr("Window"),
                true,
                &[
                    &PredefinedMenuItem::minimize(None),
                    &PredefinedMenuItem::maximize(Some(tr("Zoom"))),
                    &PredefinedMenuItem::fullscreen(None),
                    &sep(),
                    &b.item(tr("Show Next Tab"), Some("ctrl+Tab"), Cmd::NextTab),
                    &b.item(tr("Show Previous Tab"), Some("ctrl+shift+Tab"), Cmd::PrevTab),
                    &sep(),
                    &PredefinedMenuItem::bring_all_to_front(None),
                ],
            )
            .expect("window menu");

            // --- Help
            let help = Submenu::with_items(
                tr("Help"),
                true,
                &[&b.item(tr("Margin Help"), None, Cmd::Help), &b.item(tr("Report an Issue…"), None, Cmd::ReportIssue)],
            )
            .expect("help menu");

            menu.append_items(&[&app, &file, &edit, &repository, &navigate, &view, &window, &help]).expect("menu bar");
            menu.init_for_nsapp();
            window.set_as_windows_menu_for_nsapp();
            help.set_as_help_menu_for_nsapp();

            // Menu clicks arrive outside egui's event loop: forward and wake it.
            let (tx, rx) = channel();
            let ctx = ctx.clone();
            MenuEvent::set_event_handler(Some(move |e: MenuEvent| {
                let _ = tx.send(e.id);
                ctx.request_repaint();
            }));

            MenuBar {
                _menu: menu,
                ids: b.ids,
                rx,
                recent,
                recent_items: vec![],
                repo_items: b.repo_items,
                repo_menus: vec![repository],
                shown: None,
                checks: b.checks,
                view_shown: None,
            }
        }

        /// Keep "Open Recent" and the enabled state in sync (cheap when unchanged).
        pub fn update(&mut self, recent: &[String], has_repo: bool, hidden: &[String], focus: bool, overview: bool) {
            // View's check marks (a click flips its own mark: set them from the app's state)
            let view_now = (hidden.to_vec(), focus, overview);
            if self.view_shown.as_ref() != Some(&view_now) {
                for (id, it) in &self.checks {
                    it.set_checked(match id.as_str() {
                        "focus" => focus,
                        "overview" => overview,
                        _ => !hidden.contains(id),
                    });
                }
                self.view_shown = Some(view_now);
            }
            let now = (recent.to_vec(), has_repo);
            if self.shown.as_ref() == Some(&now) {
                return;
            }
            for it in self.recent_items.drain(..) {
                self.ids.remove(it.id());
                let _ = self.recent.remove(&it);
            }
            for p in recent {
                let it = MenuItem::new(crate::app::tilde(std::path::Path::new(p)), true, None);
                self.ids.insert(it.id().clone(), Cmd::OpenRecent(p.clone()));
                let _ = self.recent.append(&it);
                self.recent_items.push(it);
            }
            self.recent.set_enabled(!recent.is_empty());
            for it in &self.repo_items {
                it.set_enabled(has_repo);
            }
            for m in &self.repo_menus {
                m.set_enabled(has_repo);
            }
            self.shown = Some(now);
        }

        /// Menu commands chosen since the last frame.
        pub fn poll(&mut self) -> Vec<Cmd> {
            self.rx.try_iter().filter_map(|id| self.ids.get(&id).cloned()).collect()
        }
    }
}
