//! Main window root view: header, repository tabs, Repository Manager,
//! active `RepoView`, command log drawer, and the active-repo filesystem
//! watcher with focus-aware refresh coalescing.

mod command_log;
mod repo_manager;

use std::path::PathBuf;
use std::sync::Arc;

use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::input::InputState;
use gpui_kit::component::{ActiveTheme as _, Theme, ThemeMode, h_flex, v_flex};
use gpui_kit::prelude::*;
use gpui_kit::*;

use simplegit_core::cli::CancellationToken;
use simplegit_platform::PlatformServices;
use simplegit_workspace::{RecentSortOrder, RefreshScope, RepoWatcher, WatchEvent};

use crate::app_state::AppState;
use crate::repo_entity::RepoEntity;
use crate::repo_view::RepoView;
use crate::ui_kit;
use crate::widgets;

/// One open repository tab.
pub(super) struct RepoTab {
    pub repo: Entity<RepoEntity>,
    pub view: Entity<RepoView>,
    /// Keeps the shell subscribed to `RepoEntity` revision notifications.
    _repo_sub: Subscription,
}

/// Root view of a SimpleGit window.
pub struct MainShell {
    pub(super) tabs: Vec<RepoTab>,
    pub(super) active_tab: Option<usize>,
    pub(super) manager_open: bool,
    pub(super) manager_search: Entity<InputState>,
    pub(super) manager_path: Entity<InputState>,
    pub(super) clone_url: Entity<InputState>,
    pub(super) manager_sort: RecentSortOrder,
    pub(super) manager_error: Option<String>,
    pub(super) manager_notice: Option<String>,
    pub(super) clone_in_progress: bool,
    pub(super) clone_progress: Option<String>,
    pub(super) clone_token: Option<CancellationToken>,
    pub(super) log_expanded: bool,
    pub(super) log_errors_only: bool,
    pub(super) is_primary: bool,
    watcher: Option<RepoWatcher>,
    watched_key: Option<String>,
    pending_watch_scope: RefreshScope,
    window_focused: bool,
    _activation_sub: Option<Subscription>,
}

impl MainShell {
    fn new(
        window: &mut Window,
        initial_repo: Option<PathBuf>,
        is_primary: bool,
        cx: &mut Context<Self>,
    ) -> Self {
        let manager_search =
            cx.new(|cx| InputState::new(window, cx).placeholder("搜索最近仓库（名称或路径）…"));
        let manager_path = cx.new(|cx| {
            InputState::new(window, cx)
                .placeholder(r"仓库路径 / 新仓库目录 / Clone 目标目录，例如 D:\work\repo")
        });
        let clone_url = cx.new(|cx| {
            InputState::new(window, cx)
                .placeholder("远程仓库 URL，例如 https://github.com/user/repo.git")
        });

        let window_focused = window.is_window_active();
        let mut shell = Self {
            tabs: Vec::new(),
            active_tab: None,
            manager_open: true,
            manager_search,
            manager_path,
            clone_url,
            manager_sort: RecentSortOrder::LastOpenedDesc,
            manager_error: None,
            manager_notice: None,
            clone_in_progress: false,
            clone_progress: None,
            clone_token: None,
            log_expanded: false,
            log_errors_only: false,
            is_primary,
            watcher: None,
            watched_key: None,
            pending_watch_scope: RefreshScope::NONE,
            window_focused,
            _activation_sub: None,
        };

        let activation_sub = cx.observe_window_activation(window, |this, window, cx| {
            let active = window.is_window_active();
            this.window_focused = active;
            if active && !this.pending_watch_scope.is_empty() {
                let scope = std::mem::take(&mut this.pending_watch_scope);
                if let Some(tab) = this.active_tab.and_then(|idx| this.tabs.get(idx)) {
                    tab.repo.update(cx, |repo, cx| repo.refresh(scope, cx));
                }
            }
        });
        shell._activation_sub = Some(activation_sub);

        if is_primary && let Some(mode) = AppState::get(cx).recent.state().theme_mode.as_deref() {
            let theme_mode = if mode == "dark" {
                ThemeMode::Dark
            } else {
                ThemeMode::Light
            };
            Theme::change(theme_mode, None, cx);
        }

        if let Some(path) = initial_repo {
            shell.open_repo_tab(path, window, cx);
        } else {
            let (saved_tabs, last_active) = {
                let state = AppState::get(cx).recent.state();
                (state.open_tabs.clone(), state.last_active_repo.clone())
            };
            for path in saved_tabs.into_iter().filter(|path| path.is_dir()).take(8) {
                shell.open_repo_tab(path, window, cx);
            }
            if !shell.tabs.is_empty() {
                if let Some(index) = last_active.and_then(|target| {
                    shell
                        .tabs
                        .iter()
                        .position(|tab| tab.repo.read(cx).root == target)
                }) {
                    shell.active_tab = Some(index);
                }
                shell.manager_open = false;
                shell.manager_error = None;
                shell.ensure_watcher(cx);
            } else {
                shell.manager_open = true;
            }
        }
        shell
    }

    /// Open (or focus) a repository tab for `path`.
    pub(super) fn open_repo_tab(
        &mut self,
        path: PathBuf,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        match AppState::get_or_open_repo(&path, cx) {
            Ok(repo) => {
                if let Some(index) = self.tabs.iter().position(|tab| tab.repo == repo) {
                    self.active_tab = Some(index);
                    self.manager_open = false;
                    self.manager_error = None;
                    self.ensure_watcher(cx);
                    self.persist(cx);
                    cx.notify();
                    return;
                }
                let view = cx.new(|cx| RepoView::new(repo.clone(), window, cx));
                let sub = cx.observe(&repo, |_this, _repo, cx| {
                    cx.notify();
                });
                self.tabs.push(RepoTab {
                    repo,
                    view,
                    _repo_sub: sub,
                });
                self.active_tab = Some(self.tabs.len() - 1);
                self.manager_open = false;
                self.manager_error = None;
                self.ensure_watcher(cx);
                self.persist(cx);
                cx.notify();
            }
            Err(err) => {
                self.manager_error = Some(format!("无法打开仓库：{err}"));
                self.manager_open = true;
                self.ensure_watcher(cx);
                cx.notify();
            }
        }
    }

    fn activate_tab(&mut self, index: usize, cx: &mut Context<Self>) {
        if index >= self.tabs.len() {
            return;
        }
        self.active_tab = Some(index);
        self.manager_open = false;
        self.ensure_watcher(cx);
        self.persist(cx);
        cx.notify();
    }

    fn close_tab(&mut self, index: usize, cx: &mut Context<Self>) {
        if self.tabs.len() <= 1 || index >= self.tabs.len() {
            return;
        }
        self.tabs.remove(index);
        match self.active_tab {
            Some(active) if active >= self.tabs.len() => {
                self.active_tab = Some(self.tabs.len() - 1);
            }
            Some(active) if index < active => {
                self.active_tab = Some(active - 1);
            }
            _ => {}
        }
        self.ensure_watcher(cx);
        self.persist(cx);
        cx.notify();
    }

    fn show_manager(&mut self, cx: &mut Context<Self>) {
        self.manager_open = true;
        self.ensure_watcher(cx);
        cx.notify();
    }

    /// Persist open tabs, active repo & theme into `state.json`.
    pub(super) fn persist(&mut self, cx: &mut Context<Self>) {
        let tabs: Vec<PathBuf> = self
            .tabs
            .iter()
            .map(|tab| tab.repo.read(cx).root.clone())
            .collect();
        let active = self
            .active_tab
            .and_then(|idx| self.tabs.get(idx))
            .map(|tab| tab.repo.read(cx).root.clone());
        let state = cx.global_mut::<AppState>();
        state.recent.set_open_tabs(tabs);
        state.recent.set_last_active_repo(active);
        let _ = state.recent.save();
    }

    /// Ensure exactly one watcher is active for the focused repository tab
    /// (none while the Repository Manager is shown).
    fn ensure_watcher(&mut self, cx: &mut Context<Self>) {
        let active = if self.manager_open {
            None
        } else {
            self.active_tab
                .and_then(|idx| self.tabs.get(idx))
                .map(|tab| tab.repo.read(cx).root.clone())
        };
        let Some(root) = active else {
            self.watcher = None;
            self.watched_key = None;
            return;
        };
        let key = AppState::platform(cx).repo_path_key(&root);
        if self.watched_key.as_deref() == Some(key.as_str()) {
            return;
        }
        self.watcher = None;
        self.watched_key = Some(key);
        self.pending_watch_scope = RefreshScope::NONE;

        // Background watcher threads send events over an mpsc channel; a
        // foreground polling task drains it and exits automatically once the
        // watcher (and thus the channel sender) is dropped.
        let (tx, rx) = std::sync::mpsc::channel::<WatchEvent>();
        let tx = Arc::new(std::sync::Mutex::new(tx));
        match RepoWatcher::start(&root, move |event: WatchEvent| {
            if let Ok(sender) = tx.lock() {
                let _ = sender.send(event);
            }
        }) {
            Ok(watcher) => self.watcher = Some(watcher),
            Err(err) => {
                eprintln!("simplegit: failed to start repository watcher: {err}");
            }
        }
        cx.spawn(async move |this, cx| {
            loop {
                loop {
                    match rx.try_recv() {
                        Ok(event) => {
                            if this
                                .update(cx, |shell, cx| shell.handle_watch_event(event, cx))
                                .is_err()
                            {
                                return;
                            }
                        }
                        Err(std::sync::mpsc::TryRecvError::Empty) => break,
                        Err(std::sync::mpsc::TryRecvError::Disconnected) => return,
                    }
                }
                cx.background_executor()
                    .timer(std::time::Duration::from_millis(40))
                    .await;
                if this.upgrade().is_none() {
                    return;
                }
            }
        })
        .detach();
    }

    fn handle_watch_event(&mut self, event: WatchEvent, cx: &mut Context<Self>) {
        if !self.window_focused {
            self.pending_watch_scope |= event.scope;
            return;
        }
        if self.manager_open {
            return;
        }
        if let Some(tab) = self.active_tab.and_then(|idx| self.tabs.get(idx)) {
            tab.repo
                .update(cx, |repo, cx| repo.refresh(event.scope, cx));
        }
    }

    fn render_header(&mut self, dark: bool, border: Hsla, cx: &mut Context<Self>) -> AnyElement {
        let primary = cx.theme().primary;
        let primary_fg = cx.theme().primary_foreground;
        let muted = cx.theme().muted;
        let muted_fg = cx.theme().muted_foreground;

        let manager_btn = if self.manager_open {
            Button::new("header-manager").primary().label("仓库管理")
        } else {
            Button::new("header-manager").ghost().label("仓库管理")
        };

        h_flex()
            .w_full()
            .px_4()
            .py_2()
            .gap_2()
            .items_center()
            .border_b_1()
            .border_color(border)
            .child(
                div()
                    .text_xl()
                    .font_weight(FontWeight::BOLD)
                    .child("SimpleGit"),
            )
            .child(widgets::chip("M1 日常主力", primary, primary_fg))
            .child(manager_btn.on_click(cx.listener(|this, _, _window, cx| {
                this.show_manager(cx);
            })))
            .child(div().flex_1())
            .child(
                Button::new("toggle-theme")
                    .ghost()
                    .label(if dark {
                        "切换到浅色主题"
                    } else {
                        "切换到深色主题"
                    })
                    .on_click(cx.listener(|_this, _, _window, cx| {
                        ui_kit::toggle_theme(cx);
                        let mode = if ui_kit::is_dark(cx) {
                            Some("dark".to_string())
                        } else {
                            Some("light".to_string())
                        };
                        {
                            let state = cx.global_mut::<AppState>();
                            state.recent.set_theme_mode(mode);
                            let _ = state.recent.save();
                        }
                        cx.notify();
                    })),
            )
            .child(
                Button::new("new-window")
                    .outline()
                    .label("新窗口")
                    .on_click(|_, _window, cx| {
                        open_secondary_window(cx);
                    }),
            )
            .child(
                Button::new("close-window")
                    .outline()
                    .label("关闭窗口")
                    .on_click(|_, window, _cx| {
                        window.remove_window();
                    }),
            )
            .child(widgets::chip(
                if self.is_primary {
                    "主窗口"
                } else {
                    "副窗口"
                },
                muted,
                muted_fg,
            ))
            .into_any_element()
    }

    fn render_tab_bar(&self, border: Hsla, muted_fg: Hsla, cx: &mut Context<Self>) -> AnyElement {
        let can_close = self.tabs.len() > 1;
        let mut bar = h_flex()
            .w_full()
            .px_4()
            .py_1()
            .gap_1()
            .items_center()
            .border_b_1()
            .border_color(border);

        for index in 0..self.tabs.len() {
            let active = !self.manager_open && self.active_tab == Some(index);
            let title = self.tabs[index].repo.read(cx).display_name();
            let tab_button = if active {
                Button::new(("main-tab", index)).primary().label(title)
            } else {
                Button::new(("main-tab", index)).ghost().label(title)
            };
            bar = bar.child(
                tab_button.on_click(cx.listener(move |this, _, _window, cx| {
                    this.activate_tab(index, cx);
                })),
            );
            if can_close {
                bar = bar.child(
                    Button::new(("main-tab-close", index))
                        .ghost()
                        .compact()
                        .label("×")
                        .on_click(cx.listener(move |this, _, _window, cx| {
                            this.close_tab(index, cx);
                        })),
                );
            }
        }
        bar = bar.child(
            Button::new("main-tab-new")
                .ghost()
                .label("+ 打开仓库")
                .on_click(cx.listener(|this, _, _window, cx| {
                    this.show_manager(cx);
                })),
        );
        if self.tabs.is_empty() {
            bar = bar.child(
                div()
                    .text_xs()
                    .text_color(muted_fg)
                    .child("尚未打开任何仓库 — 在下方 Repository Manager 中选择或输入仓库路径"),
            );
        }
        bar.into_any_element()
    }
}

impl Render for MainShell {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let dark = ui_kit::is_dark(cx);
        let theme = cx.theme();
        let bg = theme.background;
        let fg = theme.foreground;
        let border = theme.border;
        let muted_fg = theme.muted_foreground;

        let content: AnyElement = if self.manager_open || self.tabs.is_empty() {
            self.render_manager(window, cx)
        } else if let Some(tab) = self.active_tab.and_then(|idx| self.tabs.get(idx)) {
            div()
                .w_full()
                .flex_1()
                .min_h_0()
                .child(tab.view.clone())
                .into_any_element()
        } else {
            div().into_any_element()
        };

        v_flex()
            .size_full()
            .bg(bg)
            .text_color(fg)
            .child(self.render_header(dark, border, cx))
            .child(self.render_tab_bar(border, muted_fg, cx))
            .child(content)
            .child(self.render_command_log(cx))
    }
}

/// Launch the SimpleGit desktop application on the current thread.
pub fn run_app(platform: Arc<dyn PlatformServices>, initial_repo: Option<PathBuf>) {
    gpui_kit::application()
        .with_assets(gpui_kit::assets::Assets)
        .run(move |cx| {
            ui_kit::init(cx);
            AppState::init(cx, platform);
            open_main_window(cx, initial_repo);
        });
}

/// Open the primary SimpleGit window.
pub fn open_main_window(cx: &mut App, initial_repo: Option<PathBuf>) {
    let options = window_options(cx, "SimpleGit", 1340.0, 860.0);
    gpui_kit::open_window(options, cx, move |window, cx| {
        cx.new(|cx| MainShell::new(window, initial_repo.clone(), true, cx))
    })
    .detach_and_log_err(cx);
}

/// Open an independent secondary SimpleGit window.
pub fn open_secondary_window(cx: &mut App) {
    let options = window_options(cx, "SimpleGit — 新窗口", 1180.0, 780.0);
    gpui_kit::open_window(options, cx, move |window, cx| {
        cx.new(|cx| MainShell::new(window, None, false, cx))
    })
    .detach_and_log_err(cx);
}

fn window_options(cx: &mut App, title: &'static str, width: f32, height: f32) -> WindowOptions {
    let bounds = Bounds::centered(None, size(px(width), px(height)), cx);
    WindowOptions {
        window_bounds: Some(WindowBounds::Windowed(bounds)),
        titlebar: Some(TitlebarOptions {
            title: Some(title.into()),
            ..Default::default()
        }),
        window_min_size: Some(size(px(900.0), px(600.0))),
        app_id: Some("SimpleGit".to_string()),
        ..Default::default()
    }
}
