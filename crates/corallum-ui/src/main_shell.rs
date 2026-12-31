//! Main window root view: header (Workspace switcher, Repositories toggle,
//! Command Palette trigger, Settings), repository tabs, collapsible Workspace
//! Repositories panel, Repository Manager, active `RepoView`, Command Palette
//! modal overlay, Command Log drawer, bounded `WatcherPool` (active + pinned
//! ≤ 8), and staggered `PollingScheduler` for inactive repos.

mod command_log;
mod command_palette;
mod cross_search_view;
mod dashboard;
mod plugin_ui_dialog;
mod repo_manager;
mod settings_dialog;
mod workspace_dialogs;
mod workspace_panel;

use std::collections::{HashMap, HashSet};
use std::path::PathBuf;
use std::sync::Arc;

use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::input::InputState;
use gpui_kit::component::{ActiveTheme as _, Theme, ThemeMode, h_flex, v_flex};
use gpui_kit::prelude::*;
use gpui_kit::*;

use corallum_core::cli::CancellationToken;
use corallum_platform::PlatformServices;
use corallum_workspace::{
    BadgeUpdateEvent, MAX_WATCHERS, PollTarget, PollerConfig, PollingScheduler, PoolWatchEvent,
    RecentSortOrder, RefreshScope, RepoBadgeSummary, WatcherPool,
};

use crate::app_state::AppState;
use crate::i18n;
use crate::repo_entity::RepoEntity;
use crate::repo_view::RepoView;
use crate::ui_kit;
use crate::widgets;

fn brand_icon() -> Arc<Image> {
    static ICON: std::sync::OnceLock<Arc<Image>> = std::sync::OnceLock::new();
    ICON.get_or_init(|| {
        let bytes = include_bytes!("../../../assets/icon-64.png");
        Arc::new(Image::from_bytes(ImageFormat::Png, bytes.to_vec()))
    })
    .clone()
}

actions!(
    corallum,
    [
        ToggleCommandPalette,
        DismissOverlay,
        UndoLastAction,
        FocusSearch,
        PaletteNext,
        PalettePrev,
        PaletteConfirm,
        NextTab,
        PrevTab,
        ActivateTab1,
        ActivateTab2,
        ActivateTab3,
        ActivateTab4,
        ActivateTab5,
        ActivateTab6,
        ActivateTab7,
        ActivateTab8,
        ActivateTab9,
    ]
);

/// One open repository tab.
pub(super) struct RepoTab {
    pub repo: Entity<RepoEntity>,
    pub view: Entity<RepoView>,
    _repo_sub: Subscription,
}

/// Root view of a Corallum window.
pub struct MainShell {
    pub(super) tabs: Vec<RepoTab>,
    pub(super) active_tab: Option<usize>,
    pub(super) manager_open: bool,
    pub(super) manager_search: Entity<InputState>,
    pub(super) manager_path: Entity<InputState>,
    pub(super) clone_url: Entity<InputState>,
    pub(super) ws_search_input: Entity<InputState>,
    pub(super) manager_sort: RecentSortOrder,
    pub(super) manager_error: Option<String>,
    pub(super) manager_notice: Option<String>,
    pub(super) clone_in_progress: bool,
    pub(super) clone_progress: Option<String>,
    pub(super) clone_token: Option<CancellationToken>,
    pub(super) log_expanded: bool,
    pub(super) log_errors_only: bool,
    pub(super) last_log_count: usize,
    last_tab_badges: HashMap<String, RepoBadgeSummary>,
    pub(super) is_primary: bool,
    pub(super) palette_open: bool,
    pub(super) palette_input: Entity<InputState>,
    pub(super) palette_selected: usize,
    pub(super) dashboard_open: bool,
    pub(super) cross_search_open: bool,
    pub(super) batch_running: bool,
    pub(super) batch_ff_only: bool,
    pub(super) batch_last_was_pull: bool,
    pub(super) batch_report: Option<corallum_workspace::BatchReport>,
    pub(super) cross_search_input: Entity<InputState>,
    pub(super) cross_search_cap_input: Entity<InputState>,
    pub(super) cross_search_commits_mode: bool,
    pub(super) cross_search_loading: bool,
    pub(super) cross_search_seq: u64,
    pub(super) cross_search_token: Option<CancellationToken>,
    pub(super) cross_grep_results: Vec<corallum_workspace::RepoGrepMatches>,
    pub(super) cross_commit_results: Vec<corallum_workspace::RepoCommitMatches>,
    focus_handle: FocusHandle,
    watcher_pool: Option<WatcherPool>,
    poller: Option<PollingScheduler>,
    pending_watch_scopes: HashMap<String, RefreshScope>,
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
        let _new_span = corallum_core::perf_log::PerfSpan::start(
            "startup",
            if is_primary {
                "MainShell::new(primary)"
            } else {
                "MainShell::new(secondary)"
            },
        );
        let lang = AppState::language(cx);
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
        let ws_search_input = cx.new(|cx| {
            InputState::new(window, cx).placeholder(i18n::t(lang, "ws.search_placeholder"))
        });
        let palette_input = cx.new(|cx| {
            InputState::new(window, cx).placeholder(i18n::t(lang, "palette.placeholder"))
        });
        let cross_search_input = cx.new(|cx| {
            InputState::new(window, cx).placeholder(i18n::tr(
                lang,
                "跨仓库搜索代码或提交信息…",
                "Search code or commits across repositories…",
            ))
        });
        let initial_cap = AppState::get(cx)
            .config
            .config()
            .effective_cross_search_per_repo_cap()
            .to_string();
        let cross_search_cap_input = cx.new(|cx| {
            InputState::new(window, cx)
                .placeholder("200")
                .default_value(initial_cap)
        });
        let focus_handle = cx.focus_handle();

        // Set up WatcherPool & PollingScheduler feeding a single foreground
        // drain loop (GPUI 0.3 `AsyncApp` is `!Send`).
        let (watch_tx, watch_rx) = std::sync::mpsc::channel::<PoolWatchEvent>();
        let (badge_tx, badge_rx) = std::sync::mpsc::channel::<BadgeUpdateEvent>();
        let watcher_pool = Some(WatcherPool::new(MAX_WATCHERS, watch_tx));
        let poller = if is_primary {
            Some(PollingScheduler::start(
                AppState::runner(cx),
                AppState::gix_cache(cx),
                PollerConfig::default(),
                badge_tx,
            ))
        } else {
            None
        };

        let window_focused = window.is_window_active();
        let mut shell = Self {
            tabs: Vec::new(),
            active_tab: None,
            manager_open: true,
            manager_search,
            manager_path,
            clone_url,
            ws_search_input,
            manager_sort: RecentSortOrder::LastOpenedDesc,
            manager_error: None,
            manager_notice: None,
            clone_in_progress: false,
            clone_progress: None,
            clone_token: None,
            log_expanded: false,
            log_errors_only: false,
            last_log_count: 0,
            last_tab_badges: HashMap::new(),
            is_primary,
            palette_open: false,
            palette_input,
            palette_selected: 0,
            dashboard_open: false,
            cross_search_open: false,
            batch_running: false,
            batch_ff_only: true,
            batch_last_was_pull: false,
            batch_report: None,
            cross_search_input,
            cross_search_cap_input,
            cross_search_commits_mode: false,
            cross_search_loading: false,
            cross_search_seq: 0,
            cross_search_token: None,
            cross_grep_results: Vec::new(),
            cross_commit_results: Vec::new(),
            focus_handle,
            watcher_pool,
            poller,
            pending_watch_scopes: HashMap::new(),
            window_focused,
            _activation_sub: None,
        };

        // Start foreground drain loop for watcher + poller events with idle
        // backoff (40ms when active, backing off up to 500ms when idle).
        cx.spawn(async move |this, cx| {
            let mut poll_ms = 40u64;
            loop {
                let mut watch_events = Vec::new();
                while let Ok(ev) = watch_rx.try_recv() {
                    watch_events.push(ev);
                }
                let mut badge_events = Vec::new();
                while let Ok(ev) = badge_rx.try_recv() {
                    badge_events.push(ev);
                }
                let had_events = !watch_events.is_empty() || !badge_events.is_empty();
                if had_events {
                    poll_ms = 40;
                    if this
                        .update(cx, |shell, cx| {
                            let mut should_notify = !watch_events.is_empty();
                            for ev in watch_events {
                                shell.handle_watch_event(ev, cx);
                            }
                            if !badge_events.is_empty() {
                                let state = cx.global_mut::<AppState>();
                                for ev in badge_events {
                                    let changed = state
                                        .badge_cache
                                        .get(&ev.repo_key)
                                        .is_none_or(|prev| !badge_visually_eq(prev, &ev.summary));
                                    state.badge_cache.insert(ev.repo_key, ev.summary);
                                    if changed {
                                        should_notify = true;
                                    }
                                }
                            }
                            if should_notify {
                                cx.notify();
                            }
                        })
                        .is_err()
                    {
                        return;
                    }
                } else {
                    poll_ms = (poll_ms * 2).min(500);
                }
                cx.background_executor()
                    .timer(std::time::Duration::from_millis(poll_ms))
                    .await;
                if this.upgrade().is_none() {
                    return;
                }
            }
        })
        .detach();

        let activation_sub = cx.observe_window_activation(window, |this, window, cx| {
            let active = window.is_window_active();
            this.window_focused = active;
            if active && !this.pending_watch_scopes.is_empty() {
                let pending = std::mem::take(&mut this.pending_watch_scopes);
                for (key, scope) in pending {
                    let entity = cx
                        .global::<AppState>()
                        .registry
                        .get(&key)
                        .and_then(|weak| weak.upgrade());
                    if let Some(repo) = entity {
                        repo.update(cx, |repo, cx| repo.refresh(scope, cx));
                    }
                }
            }
        });
        shell._activation_sub = Some(activation_sub);

        if is_primary {
            let swiss_coral = AppState::get(cx).config.config().theme_preset
                == corallum_workspace::ThemePreset::SwissCoral;
            if let Some(mode) = AppState::get(cx).recent.state().theme_mode.as_deref() {
                let theme_mode = if mode == "dark" {
                    ThemeMode::Dark
                } else {
                    ThemeMode::Light
                };
                Theme::change(theme_mode, None, cx);
                ui_kit::configure_fonts(cx);
            }
            ui_kit::apply_theme_preset(cx, swiss_coral);
        }

        if let Some(path) = initial_repo {
            shell.open_repo_tab(path, window, cx);
        } else if AppState::get(cx).active_workspace_id.is_some() {
            shell.sync_tabs_for_workspace(window, cx);
        } else {
            let (saved_tabs, last_active) = {
                let state = AppState::get(cx).recent.state();
                (state.open_tabs.clone(), state.last_active_repo.clone())
            };
            for path in saved_tabs.into_iter().filter(|path| path.is_dir()).take(8) {
                shell.open_repo_tab_inner(path, false, window, cx);
            }
            if !shell.tabs.is_empty() {
                if let Some(index) = last_active.and_then(|target| {
                    shell
                        .tabs
                        .iter()
                        .position(|tab| tab.repo.read(cx).root == target)
                }) {
                    shell.active_tab = Some(index);
                } else {
                    shell.active_tab = Some(0);
                }
                shell.manager_open = false;
                shell.manager_error = None;
                shell.refresh_active_then_defer_inactive(cx);
            } else {
                shell.manager_open = true;
            }
        }
        shell.reconcile_watchers_and_poller(cx);
        if is_primary {
            shell.check_for_updates(false, cx);
            shell.dispatch_app_started_plugins(window, cx);
        }
        shell
    }

    /// Dispatch `PluginEventKind::AppStarted` to subscribed active plugins
    /// off the UI thread (used by theme/style rotation plugins).
    fn dispatch_app_started_plugins(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let plugin_host = AppState::plugin_host(cx);
        let prepared_list = plugin_host
            .try_lock()
            .map(|h| h.prepare_event_subscribers(corallum_plugin::PluginEventKind::AppStarted))
            .unwrap_or_default();
        if prepared_list.is_empty() {
            return;
        }
        let platform = AppState::platform(cx);
        cx.spawn_in(window, async move |this, cx| {
            let results = cx
                .background_executor()
                .spawn(async move {
                    let ctx = corallum_plugin::PluginContext {
                        event: Some(corallum_plugin::PluginEventKind::AppStarted),
                        ..Default::default()
                    };
                    let mut out = Vec::new();
                    for prepared in prepared_list {
                        let can_notify =
                            super::main_shell::plugin_ui_dialog::can_notify_ui(&prepared);
                        let pid = prepared.plugin_id.clone();
                        match prepared.execute(&*platform, &ctx) {
                            Ok(res) => out.push((can_notify, res)),
                            Err(err) => {
                                if let Ok(mut host) = plugin_host.lock() {
                                    host.mark_faulted(&pid, err.to_string());
                                }
                            }
                        }
                    }
                    out
                })
                .await;
            let _ = this.update_in(cx, |shell, window, cx| {
                for (can_notify, res) in results {
                    if !res.effects.is_empty() {
                        shell.execute_plugin_effects(res.effects, can_notify, window, cx);
                    }
                    if let Some(msg) = res.notify
                        && can_notify
                    {
                        shell.show_plugin_notice(msg, false, cx);
                    }
                }
                cx.notify();
            });
        })
        .detach();
    }

    /// Perform an asynchronous update check against `update_feed_url`.
    pub(super) fn check_for_updates(&mut self, manual: bool, cx: &mut Context<Self>) {
        let (channel, feed_url) = {
            let cfg = AppState::get(cx).config.config();
            (cfg.update_channel, cfg.update_feed_url.clone())
        };
        if channel == corallum_workspace::UpdateChannel::Disabled {
            if manual {
                cx.global_mut::<AppState>().update_status_msg =
                    Some("更新检查已禁用。".to_string());
                cx.notify();
            }
            return;
        }
        let platform = AppState::platform(cx);
        // When `update_feed_url` is empty, `fetch_manifest` falls back to
        // `DEFAULT_UPDATE_FEED_URL` so startup checks run automatically.
        corallum_core::perf_log::app_info(
            "update",
            format!(
                "checking updates (manual={manual}, channel={}, url={})",
                channel.label(),
                if feed_url.trim().is_empty() {
                    corallum_workspace::DEFAULT_UPDATE_FEED_URL
                } else {
                    feed_url.trim()
                }
            ),
        );
        cx.spawn(async move |this, cx| {
            let result = cx
                .background_executor()
                .spawn(async move {
                    let manifest = corallum_workspace::fetch_manifest(&*platform, &feed_url)?;
                    corallum_workspace::compare_release(
                        env!("CARGO_PKG_VERSION"),
                        channel,
                        &manifest,
                        corallum_workspace::current_platform_key(),
                    )
                })
                .await;
            let _ = this.update(cx, |_shell, cx| {
                let state = cx.global_mut::<AppState>();
                match result {
                    Ok(corallum_workspace::UpdateCheckOutcome::UpdateAvailable(upd)) => {
                        corallum_core::perf_log::app_info(
                            "update",
                            format!("update available: v{}", upd.version),
                        );
                        state.update_status_msg = Some(format!("发现新版本 v{}", upd.version));
                        state.available_update = Some(upd);
                        state.update_banner_dismissed = false;
                    }
                    Ok(corallum_workspace::UpdateCheckOutcome::UpToDate) => {
                        corallum_core::perf_log::app_info("update", "already up to date");
                        state.update_status_msg = Some("当前已是最新版本。".to_string());
                    }
                    Ok(corallum_workspace::UpdateCheckOutcome::Disabled) => {
                        state.update_status_msg = Some("更新检查已禁用。".to_string());
                    }
                    Err(err) => {
                        corallum_core::perf_log::app_warn(
                            "update",
                            format!("update check failed (manual={manual}): {err}"),
                        );
                        if manual {
                            state.update_status_msg = Some(format!("检查更新失败：{err}"));
                        }
                    }
                }
                cx.notify();
            });
        })
        .detach();
    }

    /// Download, verify SHA-256, extract, schedule self-replace, and relaunch.
    pub(super) fn start_self_update(
        &mut self,
        upd: corallum_workspace::AvailableUpdate,
        cx: &mut Context<Self>,
    ) {
        if AppState::get(cx).update_in_progress {
            return;
        }
        let Some(url) = upd.download_url.clone().filter(|u| !u.trim().is_empty()) else {
            let state = cx.global_mut::<AppState>();
            state.update_installing_msg = Some("该版本未提供当前平台的自动更新包。".to_string());
            cx.notify();
            return;
        };
        let target_exe = match std::env::current_exe() {
            Ok(p) => p,
            Err(err) => {
                let state = cx.global_mut::<AppState>();
                state.update_installing_msg = Some(format!("无法定位当前程序路径：{err}"));
                cx.notify();
                return;
            }
        };
        let platform = AppState::platform(cx);
        let staging_dir = platform
            .cache_dir()
            .join("update")
            .join(format!("v{}", upd.version));
        let zip_path = staging_dir.join(format!("corallum-{}.zip", upd.version));
        let extract_dir = staging_dir.join("extracted");
        let sha256 = upd.sha256.clone();
        let ver = upd.version.clone();
        let current_pid = std::process::id();

        {
            let state = cx.global_mut::<AppState>();
            state.update_in_progress = true;
            state.update_installing_msg = Some(format!("正在下载并校验 v{ver}…"));
        }
        corallum_core::perf_log::app_info(
            "update",
            format!("starting self-update to v{ver} from {url}"),
        );
        cx.notify();

        cx.spawn(async move |this, cx| {
            let result = cx
                .background_executor()
                .spawn(async move {
                    corallum_workspace::download_and_verify_asset(
                        &*platform,
                        &url,
                        sha256.as_deref(),
                        &zip_path,
                    )?;
                    let new_exe = corallum_workspace::extract_portable_zip(
                        &*platform,
                        &zip_path,
                        &extract_dir,
                    )?;
                    corallum_workspace::spawn_windows_self_replace_and_relaunch(
                        &*platform,
                        current_pid,
                        &target_exe,
                        &new_exe,
                        &staging_dir,
                    )?;
                    Ok::<_, String>(())
                })
                .await;

            let _ = this.update(cx, |_shell, cx| match result {
                Ok(()) => {
                    corallum_core::perf_log::app_info(
                        "update",
                        format!("self-update v{ver} staged; quitting to apply & relaunch"),
                    );
                    cx.quit();
                }
                Err(err) => {
                    corallum_core::perf_log::app_error(
                        "update",
                        format!("self-update v{ver} failed: {err}"),
                    );
                    let state = cx.global_mut::<AppState>();
                    state.update_in_progress = false;
                    state.update_installing_msg = Some(format!("自动更新失败：{err}"));
                    cx.notify();
                }
            });
        })
        .detach();
    }

    /// Immediately refresh the active tab (prioritized ahead of all other
    /// repositories) and defer background refresh of inactive unloaded tabs by
    /// 400ms. Inactive full refreshes are queued behind the active repository
    /// and limited by the global full-refresh concurrency setting.
    fn refresh_active_then_defer_inactive(&mut self, cx: &mut Context<Self>) {
        let active_idx = self.active_tab;
        if let Some(tab) = active_idx.and_then(|idx| self.tabs.get(idx)) {
            let needs = {
                let r = tab.repo.read(cx);
                !r.loaded_once && !r.refreshing
            };
            if needs {
                tab.repo
                    .update(cx, |repo, cx| repo.refresh_priority(RefreshScope::ALL, cx));
            }
        }
        let deferred: Vec<Entity<RepoEntity>> = self
            .tabs
            .iter()
            .enumerate()
            .filter(|(idx, _)| Some(*idx) != active_idx)
            .filter(|(_, tab)| {
                let r = tab.repo.read(cx);
                !r.loaded_once && !r.refreshing
            })
            .map(|(_, tab)| tab.repo.clone())
            .collect();
        if !deferred.is_empty() {
            cx.spawn(async move |_this, cx| {
                cx.background_executor()
                    .timer(std::time::Duration::from_millis(400))
                    .await;
                cx.update(|cx| {
                    for repo in deferred {
                        let still_needs = {
                            let r = repo.read(cx);
                            !r.loaded_once && !r.refreshing
                        };
                        if still_needs {
                            repo.update(cx, |repo, cx| {
                                repo.refresh_background(RefreshScope::ALL, cx)
                            });
                        }
                    }
                });
            })
            .detach();
        }
    }

    /// Open (or focus) a repository tab for `path`.
    pub(super) fn open_repo_tab(
        &mut self,
        path: PathBuf,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.open_repo_tab_inner(path, true, window, cx);
    }

    fn open_repo_tab_inner(
        &mut self,
        path: PathBuf,
        initial_refresh: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let mut span = corallum_core::perf_log::PerfSpan::start(
            "ui",
            format!("open_repo_tab({})", path.display()),
        );
        match AppState::get_or_open_repo_deferred(&path, initial_refresh, cx) {
            Ok(repo) => {
                if let Some(index) = self.tabs.iter().position(|tab| tab.repo == repo) {
                    self.active_tab = Some(index);
                    self.manager_open = false;
                    self.dashboard_open = false;
                    self.cross_search_open = false;
                    self.manager_error = None;
                    self.reconcile_watchers_and_poller(cx);
                    self.persist(cx);
                    span.set_detail("reused=true");
                    cx.notify();
                    return;
                }
                let view = cx.new(|cx| RepoView::new(repo.clone(), window, cx));
                {
                    let r = repo.read(cx);
                    self.last_tab_badges
                        .insert(r.repo_key.clone(), r.badge_summary());
                }
                let sub = cx.observe(&repo, |this, repo, cx| {
                    let (key, badge) = {
                        let r = repo.read(cx);
                        (r.repo_key.clone(), r.badge_summary())
                    };
                    let badge_changed = this
                        .last_tab_badges
                        .get(&key)
                        .is_none_or(|prev| !badge_visually_eq(prev, &badge));
                    if badge_changed {
                        this.last_tab_badges.insert(key, badge);
                    }
                    let log_count = AppState::runner(cx).record_count();
                    let log_changed = log_count != this.last_log_count || this.log_expanded;
                    if log_count != this.last_log_count {
                        this.last_log_count = log_count;
                    }
                    if badge_changed || log_changed {
                        cx.notify();
                    }
                });
                let (repo_path_str, repo_branch) = {
                    let r = repo.read(cx);
                    (
                        r.root.display().to_string(),
                        r.status.branch.branch.clone().unwrap_or_default(),
                    )
                };
                let opened_view = view.clone();
                self.tabs.push(RepoTab {
                    repo,
                    view,
                    _repo_sub: sub,
                });
                self.active_tab = Some(self.tabs.len() - 1);
                self.manager_open = false;
                self.manager_error = None;
                self.reconcile_watchers_and_poller(cx);
                self.persist(cx);
                crate::plugin_bridge::dispatch_event(
                    corallum_plugin::PluginEventKind::RepoOpened,
                    repo_path_str,
                    repo_branch,
                    String::new(),
                    String::new(),
                    Some(opened_view),
                    cx,
                );
                cx.notify();
            }
            Err(err) => {
                corallum_core::perf_log::app_error(
                    "ui",
                    format!("open_repo_tab failed for {}: {err}", path.display()),
                );
                self.manager_error = Some(format!("无法打开仓库：{err}"));
                self.manager_open = true;
                self.reconcile_watchers_and_poller(cx);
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
        self.dashboard_open = false;
        self.cross_search_open = false;
        if let Some(tab) = self.tabs.get(index) {
            let needs_load = {
                let r = tab.repo.read(cx);
                !r.loaded_once && !r.refreshing
            };
            if needs_load {
                tab.repo
                    .update(cx, |repo, cx| repo.refresh_priority(RefreshScope::ALL, cx));
            }
        }
        self.reconcile_watchers_and_poller(cx);
        self.persist(cx);
        cx.notify();
    }

    fn cycle_tab(&mut self, delta: isize, cx: &mut Context<Self>) {
        if self.tabs.is_empty() {
            return;
        }
        let current = self.active_tab.unwrap_or(0) as isize;
        let next = (current + delta).rem_euclid(self.tabs.len() as isize) as usize;
        self.activate_tab(next, cx);
    }

    fn close_tab(&mut self, index: usize, cx: &mut Context<Self>) {
        if index >= self.tabs.len() {
            return;
        }
        self.tabs.remove(index);
        if self.tabs.is_empty() {
            self.active_tab = None;
            self.manager_open = true;
        } else {
            match self.active_tab {
                Some(active) if active >= self.tabs.len() => {
                    self.active_tab = Some(self.tabs.len() - 1);
                }
                Some(active) if index < active => {
                    self.active_tab = Some(active - 1);
                }
                None => {
                    self.active_tab = Some(0);
                }
                _ => {}
            }
        }
        self.reconcile_watchers_and_poller(cx);
        self.persist(cx);
        cx.notify();
    }

    /// Synchronize the repository tab bar with the currently active Workspace.
    ///
    /// * When a named Workspace is active, tabs are scoped strictly to that
    ///   Workspace's existing repository directories (reusing already-open
    ///   `RepoTab`s so scroll/selection/draft state survives). If the Workspace
    ///   has no repositories, all tabs are cleared and the Repository Manager
    ///   is shown.
    /// * When no Workspace is selected (`None` / Recent mode), currently open
    ///   tabs are kept untouched.
    pub(super) fn sync_tabs_for_workspace(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let active_ws_id = AppState::get(cx).active_workspace_id;
        let Some(ws_id) = active_ws_id else {
            self.reconcile_watchers_and_poller(cx);
            self.persist(cx);
            cx.notify();
            return;
        };

        let platform = AppState::platform(cx);
        let target_repos: Vec<(String, PathBuf)> = AppState::get(cx)
            .workspaces
            .get(ws_id)
            .map(|ws| {
                ws.repos
                    .iter()
                    .filter(|entry| entry.path.is_dir())
                    .take(8)
                    .map(|entry| (platform.repo_path_key(&entry.path), entry.path.clone()))
                    .collect()
            })
            .unwrap_or_default();

        let previous_active_key = self
            .active_tab
            .and_then(|idx| self.tabs.get(idx))
            .map(|tab| tab.repo.read(cx).repo_key.clone());

        // Move matching existing tabs aside so we can reuse them in target order.
        let mut existing: HashMap<String, RepoTab> = self
            .tabs
            .drain(..)
            .map(|tab| {
                let key = tab.repo.read(cx).repo_key.clone();
                (key, tab)
            })
            .collect();

        let mut next_tabs: Vec<RepoTab> = Vec::with_capacity(target_repos.len());
        for (key, path) in target_repos {
            if let Some(tab) = existing.remove(&key) {
                next_tabs.push(tab);
                continue;
            }
            if let Ok(repo) = AppState::get_or_open_repo_deferred(&path, false, cx) {
                let view = cx.new(|cx| RepoView::new(repo.clone(), window, cx));
                {
                    let r = repo.read(cx);
                    self.last_tab_badges
                        .insert(r.repo_key.clone(), r.badge_summary());
                }
                let sub = cx.observe(&repo, |this, repo, cx| {
                    let (key, badge) = {
                        let r = repo.read(cx);
                        (r.repo_key.clone(), r.badge_summary())
                    };
                    let badge_changed = this
                        .last_tab_badges
                        .get(&key)
                        .is_none_or(|prev| !badge_visually_eq(prev, &badge));
                    if badge_changed {
                        this.last_tab_badges.insert(key, badge);
                    }
                    let log_count = AppState::runner(cx).record_count();
                    let log_changed = log_count != this.last_log_count || this.log_expanded;
                    if log_count != this.last_log_count {
                        this.last_log_count = log_count;
                    }
                    if badge_changed || log_changed {
                        cx.notify();
                    }
                });
                next_tabs.push(RepoTab {
                    repo,
                    view,
                    _repo_sub: sub,
                });
            }
        }

        self.tabs = next_tabs;
        if self.tabs.is_empty() {
            self.active_tab = None;
            self.manager_open = !self.dashboard_open && !self.cross_search_open;
        } else {
            self.active_tab = previous_active_key
                .and_then(|prev| {
                    self.tabs
                        .iter()
                        .position(|tab| tab.repo.read(cx).repo_key == prev)
                })
                .or(Some(0));
            if !self.dashboard_open && !self.cross_search_open {
                self.manager_open = false;
            }
            self.refresh_active_then_defer_inactive(cx);
        }
        self.reconcile_watchers_and_poller(cx);
        self.persist(cx);
        cx.notify();
    }

    fn show_manager(&mut self, cx: &mut Context<Self>) {
        self.manager_open = true;
        self.reconcile_watchers_and_poller(cx);
        cx.notify();
    }

    /// Persist open tabs, active repo, workspace id, panel state & theme into
    /// `state.json`.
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
        state
            .recent
            .set_active_workspace_id(state.active_workspace_id);
        state
            .recent
            .set_repositories_panel_visible(state.repositories_panel_visible);
        let _ = state.recent.save();
    }

    /// Reconcile `WatcherPool` (active + pinned ≤ 8) and `PollingScheduler`
    /// (inactive unpinned repos).
    pub(super) fn reconcile_watchers_and_poller(&mut self, cx: &mut Context<Self>) {
        let _span = corallum_core::perf_log::PerfSpan::start_threshold(
            "ui",
            "reconcile_watchers_and_poller",
            5.0,
        );
        let platform = AppState::platform(cx);
        let mut active: Vec<(String, PathBuf)> = Vec::new();
        if !self.manager_open
            && let Some(tab) = self.active_tab.and_then(|idx| self.tabs.get(idx))
        {
            let repo = tab.repo.read(cx);
            active.push((repo.repo_key.clone(), repo.root.clone()));
        }

        let (pinned, inactive_poll): (Vec<(String, PathBuf)>, Vec<PollTarget>) = {
            let state = AppState::get(cx);
            let mut pinned = Vec::new();
            let mut all_ws_repos = Vec::new();
            if let Some(ws) = state
                .active_workspace_id
                .and_then(|id| state.workspaces.get(id))
            {
                for entry in &ws.repos {
                    if !entry.path.is_dir() {
                        continue;
                    }
                    let key = platform.repo_path_key(&entry.path);
                    if entry.pinned {
                        pinned.push((key.clone(), entry.path.clone()));
                    }
                    all_ws_repos.push((key, entry.path.clone()));
                }
            }
            let active_key_set: HashSet<String> = active.iter().map(|(k, _)| k.clone()).collect();
            let open_tab_keys: HashSet<String> = self
                .tabs
                .iter()
                .map(|tab| tab.repo.read(cx).repo_key.clone())
                .collect();
            let pinned_key_set: HashSet<String> = pinned
                .iter()
                .take(MAX_WATCHERS.saturating_sub(active.len()))
                .map(|(k, _)| k.clone())
                .collect();
            let poll_targets = all_ws_repos
                .into_iter()
                .filter(|(k, _)| {
                    !active_key_set.contains(k)
                        && !pinned_key_set.contains(k)
                        && !open_tab_keys.contains(k)
                })
                .map(|(repo_key, repo_path)| PollTarget {
                    repo_key,
                    repo_path,
                })
                .collect();
            (pinned, poll_targets)
        };

        if let Some(pool) = &mut self.watcher_pool {
            let errors = pool.reconcile(&active, &pinned);
            for (path, err) in errors {
                eprintln!("corallum: failed to watch {}: {err}", path.display());
            }
        }
        if let Some(poller) = &self.poller {
            poller.set_targets(inactive_poll);
        }
    }

    fn handle_watch_event(&mut self, event: PoolWatchEvent, cx: &mut Context<Self>) {
        if !self.window_focused {
            *self
                .pending_watch_scopes
                .entry(event.repo_key)
                .or_insert(RefreshScope::NONE) |= event.scope;
            return;
        }
        let repo_opt = cx
            .global::<AppState>()
            .registry
            .get(&event.repo_key)
            .and_then(|weak| weak.upgrade());
        if let Some(repo) = repo_opt {
            repo.update(cx, |repo, cx| {
                // Suppress redundant GitMetadata watcher notifications fired right
                // after a UI write operation already triggered a matching refresh.
                if event.channel == corallum_workspace::WatchChannel::GitMetadata
                    && let Some((at, recent_scope)) = repo.last_local_refresh
                    && at.elapsed() < std::time::Duration::from_millis(350)
                    && recent_scope.contains(event.scope)
                {
                    return;
                }
                repo.refresh_from_watcher(event.scope, cx);
            });
        }
    }

    fn render_header(&mut self, dark: bool, border: Hsla, cx: &mut Context<Self>) -> AnyElement {
        let lang = AppState::language(cx);

        let (ws_label, panel_visible) = {
            let state = AppState::get(cx);
            let label = state
                .active_workspace_id
                .and_then(|id| state.workspaces.get(id))
                .map(|ws| ws.name.clone())
                .unwrap_or_else(|| i18n::t(lang, "header.workspace_none").to_string());
            (label, state.repositories_panel_visible)
        };

        let nav_btn = |id: &'static str, label: &'static str, active: bool| {
            let btn = Button::new(id).compact().label(label);
            if active { btn.outline() } else { btn.ghost() }
        };

        let primary = cx.theme().primary;
        let bg = cx.theme().background;
        let fg = cx.theme().foreground;

        v_flex()
            .w_full()
            .child(div().w_full().h(px(2.)).bg(primary))
            .child(
                h_flex()
                    .w_full()
                    .px_3()
                    .py_1p5()
                    .gap_1()
                    .items_center()
                    .border_b_1()
                    .border_color(border)
                    .bg(bg)
                    .child(
                        h_flex()
                            .pr_2p5()
                            .gap_1p5()
                            .items_center()
                            .child(
                                img(brand_icon())
                                    .size(px(20.))
                                    .object_fit(ObjectFit::Contain),
                            )
                            .child(
                                div()
                                    .text_xs()
                                    .font_weight(FontWeight::BLACK)
                                    .text_color(fg)
                                    .child("CORALLUM"),
                            ),
                    )
                    .child(
                        Button::new("header-ws-switcher")
                            .outline()
                            .compact()
                            .label(format!("{ws_label} ▾"))
                            .tooltip(crate::i18n::tr(
                                lang,
                                "切换、新建、导入或删除命名工作区",
                                "Switch, create, import, or delete named workspaces",
                            ))
                            .on_click(cx.listener(|this, _, window, cx| {
                                this.open_workspace_switcher_dialog(window, cx);
                            })),
                    )
                    .child(widgets::toolbar_divider(border))
                    .child(
                        nav_btn(
                            "header-repo-panel",
                            i18n::t(lang, "header.repositories"),
                            panel_visible,
                        )
                        .tooltip(crate::i18n::tr(
                            lang,
                            "显示或隐藏左侧工作区仓库列表面板",
                            "Show or hide the workspace repositories panel",
                        ))
                        .on_click(cx.listener(|_this, _, _window, cx| {
                            let state = cx.global_mut::<AppState>();
                            state.repositories_panel_visible = !state.repositories_panel_visible;
                            AppState::persist(cx);
                            cx.notify();
                        })),
                    )
                    .child(
                        nav_btn(
                            "header-dashboard",
                            i18n::t(lang, "header.dashboard"),
                            self.dashboard_open,
                        )
                        .tooltip(crate::i18n::tr(
                            lang,
                            "查看工作区全部仓库健康状态并执行批量 Fetch / Pull",
                            "Inspect workspace repo health and run batch Fetch / Pull",
                        ))
                        .on_click(cx.listener(|this, _, _window, cx| {
                            this.dashboard_open = true;
                            this.cross_search_open = false;
                            this.manager_open = false;
                            cx.notify();
                        })),
                    )
                    .child(
                        nav_btn(
                            "header-cross-search",
                            i18n::t(lang, "header.cross_search"),
                            self.cross_search_open,
                        )
                        .tooltip(crate::i18n::tr(
                            lang,
                            "在当前工作区所有仓库中并行搜索代码或提交信息",
                            "Search code or commits across all workspace repositories",
                        ))
                        .on_click(cx.listener(|this, _, _window, cx| {
                            this.cross_search_open = true;
                            this.dashboard_open = false;
                            this.manager_open = false;
                            cx.notify();
                        })),
                    )
                    .child(
                        nav_btn(
                            "header-manager",
                            i18n::t(lang, "header.manager"),
                            self.manager_open,
                        )
                        .tooltip(crate::i18n::tr(
                            lang,
                            "打开仓库管理页：打开、初始化、克隆或管理最近仓库",
                            "Open Repository Manager to open, init, clone, or manage repos",
                        ))
                        .on_click(cx.listener(|this, _, _window, cx| {
                            this.dashboard_open = false;
                            this.cross_search_open = false;
                            this.show_manager(cx);
                        })),
                    )
                    .child(div().flex_1())
                    .when_some(
                        AppState::plugin_host(cx)
                            .try_lock()
                            .ok()
                            .map(|h| {
                                let total = h.plugins().len();
                                let active = h
                                    .plugins()
                                    .iter()
                                    .filter(|p| {
                                        matches!(p.status, corallum_plugin::PluginStatus::Active)
                                    })
                                    .count();
                                (total, active)
                            })
                            .filter(|(total, _)| *total > 0),
                        |row, (_total, active_plugins)| {
                            row.child(
                                Button::new("header-plugins")
                                    .ghost()
                                    .compact()
                                    .label(if active_plugins > 0 {
                                        format!(
                                            "{} ({active_plugins})",
                                            i18n::t(lang, "header.plugins")
                                        )
                                    } else {
                                        i18n::t(lang, "header.plugins").to_string()
                                    })
                                    .tooltip(crate::i18n::tr(
                                        lang,
                                        "打开插件管理与运行窗口",
                                        "Open Plugins launcher & manager",
                                    ))
                                    .on_click(cx.listener(|this, _, window, cx| {
                                        this.open_plugins_dialog(window, cx);
                                    })),
                            )
                        },
                    )
                    .child(
                        Button::new("toggle-theme")
                            .ghost()
                            .compact()
                            .label(if dark {
                                i18n::t(lang, "header.theme_light")
                            } else {
                                i18n::t(lang, "header.theme_dark")
                            })
                            .tooltip(if dark {
                                i18n::t(lang, "header.theme_to_light")
                            } else {
                                i18n::t(lang, "header.theme_to_dark")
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
                        Button::new("header-settings")
                            .ghost()
                            .compact()
                            .label(i18n::t(lang, "header.settings"))
                            .tooltip(i18n::t(lang, "header.settings"))
                            .on_click(cx.listener(|this, _, window, cx| {
                                this.open_settings_dialog(window, cx);
                            })),
                    )
                    .child(
                        Button::new("new-window")
                            .ghost()
                            .compact()
                            .label(i18n::t(lang, "header.new_window"))
                            .tooltip(crate::i18n::tr(
                                lang,
                                "打开一个新的独立 Corallum 窗口（共享底层仓库实体）",
                                "Open a new Corallum window sharing repository entities",
                            ))
                            .on_click(|_, _window, cx| {
                                open_secondary_window(cx);
                            }),
                    ),
            )
            .into_any_element()
    }

    fn render_tab_bar(&self, border: Hsla, muted_fg: Hsla, cx: &mut Context<Self>) -> AnyElement {
        let lang = AppState::language(cx);
        let primary = cx.theme().primary;
        let bg = cx.theme().background;
        let fg = cx.theme().foreground;
        let muted = cx.theme().muted;
        let mut bar = h_flex()
            .w_full()
            .flex_shrink_0()
            .px_3()
            .gap_0()
            .items_center()
            .bg(muted.opacity(0.6))
            .border_b_1()
            .border_color(border);

        for index in 0..self.tabs.len() {
            let active = !self.manager_open
                && !self.dashboard_open
                && !self.cross_search_open
                && self.active_tab == Some(index);
            let title = self.tabs[index].repo.read(cx).display_name();
            let group_id = SharedString::from(format!("main-tab-g-{index}"));
            let mut tab_el = h_flex()
                .group(group_id.clone())
                .items_center()
                .gap_0p5()
                .px_1()
                .bg(if active {
                    bg
                } else {
                    Hsla::transparent_black()
                })
                .border_b_2()
                .border_color(if active {
                    primary
                } else {
                    Hsla::transparent_black()
                })
                .child(
                    div()
                        .id(("main-tab", index))
                        .px_2p5()
                        .py_1()
                        .cursor_pointer()
                        .text_xs()
                        .font_weight(if active {
                            FontWeight::SEMIBOLD
                        } else {
                            FontWeight::NORMAL
                        })
                        .text_color(if active { fg } else { muted_fg })
                        .hover(move |s| s.text_color(fg))
                        .child(title)
                        .on_click(cx.listener(move |this, _, _window, cx| {
                            this.dashboard_open = false;
                            this.cross_search_open = false;
                            this.activate_tab(index, cx);
                        })),
                );
            tab_el = tab_el.child(
                div()
                    .when(!active, |el| {
                        el.opacity(0.4).group_hover(group_id, |s| s.opacity(1.0))
                    })
                    .child(
                        Button::new(("main-tab-close", index))
                            .ghost()
                            .compact()
                            .label("×")
                            .tooltip(crate::i18n::tr(
                                lang,
                                "关闭此仓库标签页",
                                "Close this repository tab",
                            ))
                            .on_click(cx.listener(move |this, _, _window, cx| {
                                this.close_tab(index, cx);
                            })),
                    ),
            );
            bar = bar.child(tab_el);
        }
        bar = bar.child(
            Button::new("main-tab-new")
                .ghost()
                .compact()
                .label("+")
                .tooltip(crate::i18n::tr(lang, "打开仓库", "Open repository"))
                .on_click(cx.listener(|this, _, _window, cx| {
                    this.dashboard_open = false;
                    this.cross_search_open = false;
                    this.show_manager(cx);
                })),
        );
        if self.tabs.is_empty() {
            let hint = if AppState::get(cx).active_workspace_id.is_some() {
                crate::i18n::tr(
                    lang,
                    "当前工作区暂无仓库 — 点击 + 或左侧“+库”添加",
                    "No repos in this workspace — click + or +Repo on the left",
                )
            } else {
                crate::i18n::tr(lang, "点击 + 打开仓库", "Click + to open a repository")
            };
            bar = bar.child(div().pl_2().text_xs().text_color(muted_fg).child(hint));
        }
        bar.into_any_element()
    }
}

impl Render for MainShell {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let _render_span =
            corallum_core::perf_log::PerfSpan::start_threshold("render", "MainShell::render", 8.0);
        let dark = ui_kit::is_dark(cx);
        let lang = AppState::language(cx);
        let theme = cx.theme();
        let bg = theme.background;
        let fg = theme.foreground;
        let border = theme.border;
        let muted_fg = theme.muted_foreground;
        let primary = theme.primary;
        let panel_visible = AppState::get(cx).repositories_panel_visible;

        let main_content: AnyElement = if self.dashboard_open {
            div()
                .flex_1()
                .min_w_0()
                .min_h_0()
                .h_full()
                .child(self.render_dashboard(cx))
                .into_any_element()
        } else if self.cross_search_open {
            div()
                .flex_1()
                .min_w_0()
                .min_h_0()
                .h_full()
                .child(self.render_cross_search_view(cx))
                .into_any_element()
        } else if self.manager_open || self.tabs.is_empty() {
            div()
                .flex_1()
                .min_w_0()
                .min_h_0()
                .h_full()
                .overflow_hidden()
                .child(self.render_manager(window, cx))
                .into_any_element()
        } else if let Some(tab) = self.active_tab.and_then(|idx| self.tabs.get(idx)) {
            div()
                .flex_1()
                .min_w_0()
                .min_h_0()
                .h_full()
                .child(tab.view.clone())
                .into_any_element()
        } else {
            div().flex_1().into_any_element()
        };

        let mut body = h_flex()
            .w_full()
            .flex_1()
            .min_h_0()
            .min_w_0()
            .items_stretch()
            .overflow_hidden();
        if panel_visible {
            body = body.child(self.render_workspace_panel(window, cx));
        }
        body = body.child(main_content);

        let palette_overlay = if self.palette_open {
            Some(self.render_command_palette(cx))
        } else {
            None
        };

        let update_banner = {
            let state = AppState::get(cx);
            if !state.update_banner_dismissed {
                state.available_update.clone()
            } else {
                None
            }
        };

        let header = self.render_header(dark, border, cx);
        let tab_bar = self.render_tab_bar(border, muted_fg, cx);
        let cmd_log = self.render_command_log(cx);

        let bg_wallpaper = ui_kit::active_background_image(cx);
        let shell_bg = if bg_wallpaper.is_some() {
            bg.opacity(0.84)
        } else {
            bg
        };
        let mut shell_col = v_flex()
            .size_full()
            .bg(shell_bg)
            .text_color(fg)
            .child(header);
        if let Some(upd) = update_banner {
            let copy_url = upd.download_url.clone().unwrap_or_default();
            let can_auto_update = cfg!(windows) && copy_url.to_ascii_lowercase().ends_with(".zip");
            let updating = AppState::get(cx).update_in_progress;
            let install_msg = AppState::get(cx).update_installing_msg.clone();
            let banner_text = match install_msg {
                Some(msg) => format!("v{}：{msg}", upd.version),
                None => format!(
                    "{} v{}：{}",
                    crate::i18n::tr(lang, "发现新版本", "Update available"),
                    upd.version,
                    upd.notes
                ),
            };
            let upd_for_btn = upd.clone();
            shell_col = shell_col.child(
                h_flex()
                    .w_full()
                    .px_4()
                    .py_1()
                    .gap_2()
                    .items_center()
                    .border_b_1()
                    .border_color(border)
                    .bg(primary.opacity(0.14))
                    .child(div().flex_1().text_xs().child(banner_text))
                    .when(can_auto_update, |row| {
                        row.child(
                            Button::new("update-now")
                                .primary()
                                .compact()
                                .loading(updating)
                                .label(crate::i18n::tr(lang, "立即更新", "Update Now"))
                                .tooltip(crate::i18n::tr(
                                    lang,
                                    "自动下载、校验 SHA-256、替换程序并重启",
                                    "Download, verify SHA-256, replace executable, and relaunch",
                                ))
                                .on_click(cx.listener(move |this, _, _window, cx| {
                                    this.start_self_update(upd_for_btn.clone(), cx);
                                })),
                        )
                    })
                    .when(!copy_url.is_empty(), |row| {
                        row.child(
                            Button::new("update-copy-url")
                                .outline()
                                .compact()
                                .label(crate::i18n::tr(lang, "复制下载链接", "Copy Download URL"))
                                .tooltip(crate::i18n::tr(
                                    lang,
                                    "将新版本的下载地址复制到剪贴板",
                                    "Copy the release download URL to clipboard",
                                ))
                                .on_click(move |_, _window, cx| {
                                    cx.write_to_clipboard(ClipboardItem::new_string(
                                        copy_url.clone(),
                                    ));
                                }),
                        )
                    })
                    .child(
                        Button::new("update-dismiss")
                            .ghost()
                            .compact()
                            .label(crate::i18n::tr(lang, "忽略", "Dismiss"))
                            .tooltip(crate::i18n::tr(
                                lang,
                                "在本次会话中隐藏新版本更新提示横幅",
                                "Hide this update banner for the current session",
                            ))
                            .on_click(cx.listener(|_this, _, _window, cx| {
                                cx.global_mut::<AppState>().update_banner_dismissed = true;
                                cx.notify();
                            })),
                    ),
            );
        }
        shell_col = shell_col.child(tab_bar).child(body).child(cmd_log);

        let root = div()
            .id("corallum-shell-root")
            .key_context("CorallumShell")
            .track_focus(&self.focus_handle);
        attach_shell_actions(root, cx)
            .relative()
            .size_full()
            .bg(bg)
            .when_some(bg_wallpaper, |root, (path, opacity)| {
                root.child(
                    img(path)
                        .absolute()
                        .inset_0()
                        .size_full()
                        .object_fit(ObjectFit::Cover)
                        .opacity(opacity),
                )
            })
            .child(shell_col)
            .when_some(palette_overlay, |root, overlay| root.child(overlay))
    }
}

fn badge_visually_eq(a: &RepoBadgeSummary, b: &RepoBadgeSummary) -> bool {
    a.branch == b.branch
        && a.dirty_count == b.dirty_count
        && a.staged_count == b.staged_count
        && a.ahead == b.ahead
        && a.behind == b.behind
        && a.stash_count == b.stash_count
        && a.in_progress == b.in_progress
        && a.has_conflicts == b.has_conflicts
}

fn attach_shell_actions(root: Stateful<Div>, cx: &mut Context<MainShell>) -> Stateful<Div> {
    root.on_action(cx.listener(|this, _: &ToggleCommandPalette, window, cx| {
        this.toggle_command_palette(window, cx);
    }))
    .on_action(cx.listener(|this, _: &DismissOverlay, _window, cx| {
        this.dismiss_command_palette(cx);
    }))
    .on_action(cx.listener(|this, _: &UndoLastAction, window, cx| {
        if let Some(tab) = this.active_tab.and_then(|idx| this.tabs.get(idx)) {
            let view = tab.view.clone();
            view.update(cx, |v, cx| v.execute_undo(window, cx));
        }
    }))
    .on_action(cx.listener(|this, _: &FocusSearch, window, cx| {
        if let Some(tab) = this.active_tab.and_then(|idx| this.tabs.get(idx)) {
            let view = tab.view.clone();
            view.update(cx, |v, cx| v.focus_active_search(window, cx));
        }
    }))
    .on_action(cx.listener(|this, _: &PaletteNext, _window, cx| {
        if this.palette_open {
            this.palette_move_selection(1, cx);
        }
    }))
    .on_action(cx.listener(|this, _: &PalettePrev, _window, cx| {
        if this.palette_open {
            this.palette_move_selection(-1, cx);
        }
    }))
    .on_action(cx.listener(|this, _: &PaletteConfirm, window, cx| {
        if this.palette_open {
            this.palette_confirm_selection(window, cx);
        }
    }))
    .on_action(cx.listener(|this, _: &NextTab, _window, cx| {
        this.cycle_tab(1, cx);
    }))
    .on_action(cx.listener(|this, _: &PrevTab, _window, cx| {
        this.cycle_tab(-1, cx);
    }))
    .on_action(cx.listener(|this, _: &ActivateTab1, _window, cx| {
        this.activate_tab(0, cx);
    }))
    .on_action(cx.listener(|this, _: &ActivateTab2, _window, cx| {
        this.activate_tab(1, cx);
    }))
    .on_action(cx.listener(|this, _: &ActivateTab3, _window, cx| {
        this.activate_tab(2, cx);
    }))
    .on_action(cx.listener(|this, _: &ActivateTab4, _window, cx| {
        this.activate_tab(3, cx);
    }))
    .on_action(cx.listener(|this, _: &ActivateTab5, _window, cx| {
        this.activate_tab(4, cx);
    }))
    .on_action(cx.listener(|this, _: &ActivateTab6, _window, cx| {
        this.activate_tab(5, cx);
    }))
    .on_action(cx.listener(|this, _: &ActivateTab7, _window, cx| {
        this.activate_tab(6, cx);
    }))
    .on_action(cx.listener(|this, _: &ActivateTab8, _window, cx| {
        this.activate_tab(7, cx);
    }))
    .on_action(cx.listener(|this, _: &ActivateTab9, _window, cx| {
        this.activate_tab(8, cx);
    }))
}

fn register_key_bindings(cx: &mut App) {
    cx.bind_keys([
        KeyBinding::new("ctrl-p", ToggleCommandPalette, Some("CorallumShell")),
        KeyBinding::new("ctrl-shift-p", ToggleCommandPalette, Some("CorallumShell")),
        KeyBinding::new("ctrl-z", UndoLastAction, Some("CorallumShell")),
        KeyBinding::new("ctrl-f", FocusSearch, Some("CorallumShell")),
        KeyBinding::new("escape", DismissOverlay, Some("CorallumShell")),
        KeyBinding::new("down", PaletteNext, Some("CorallumShell")),
        KeyBinding::new("up", PalettePrev, Some("CorallumShell")),
        KeyBinding::new("enter", PaletteConfirm, Some("CorallumShell")),
        KeyBinding::new("ctrl-tab", NextTab, Some("CorallumShell")),
        KeyBinding::new("ctrl-shift-tab", PrevTab, Some("CorallumShell")),
        KeyBinding::new("alt-1", ActivateTab1, Some("CorallumShell")),
        KeyBinding::new("alt-2", ActivateTab2, Some("CorallumShell")),
        KeyBinding::new("alt-3", ActivateTab3, Some("CorallumShell")),
        KeyBinding::new("alt-4", ActivateTab4, Some("CorallumShell")),
        KeyBinding::new("alt-5", ActivateTab5, Some("CorallumShell")),
        KeyBinding::new("alt-6", ActivateTab6, Some("CorallumShell")),
        KeyBinding::new("alt-7", ActivateTab7, Some("CorallumShell")),
        KeyBinding::new("alt-8", ActivateTab8, Some("CorallumShell")),
        KeyBinding::new("alt-9", ActivateTab9, Some("CorallumShell")),
    ]);
}

/// Launch the Corallum desktop application on the current thread.
pub fn run_app(platform: Arc<dyn PlatformServices>, initial_repo: Option<PathBuf>) {
    let app_config_dir = corallum_workspace::resolve_app_config_dir(&*platform);
    let config_store = corallum_workspace::ConfigStore::load_or_create_default(&app_config_dir);
    let log_dir = config_store.config().resolved_log_dir(&*platform);
    let log_mode = config_store.config().log_mode;
    if let Some(path) = corallum_core::perf_log::init_with_mode(&log_dir, log_mode) {
        eprintln!("Corallum perf log: {}", path.display());
    }
    if let Some(rpath) = corallum_core::perf_log::runtime_log_path() {
        eprintln!("Corallum runtime log: {}", rpath.display());
    }
    corallum_core::perf_log::app_info(
        "startup",
        format!(
            "launching Corallum v{} log_dir={} log_mode={log_mode:?} initial_repo={:?}",
            env!("CARGO_PKG_VERSION"),
            log_dir.display(),
            initial_repo
        ),
    );
    gpui_kit::application()
        .with_assets(gpui_kit::assets::AllAssets)
        .run(move |cx| {
            let boot_span =
                corallum_core::perf_log::PerfSpan::start("startup", "app_init_to_window");
            let s1 = corallum_core::perf_log::PerfSpan::start("startup", "ui_kit::init");
            ui_kit::init(cx);
            drop(s1);
            register_key_bindings(cx);
            let s2 = corallum_core::perf_log::PerfSpan::start("startup", "AppState::init");
            AppState::init(cx, platform);
            drop(s2);
            let s3 = corallum_core::perf_log::PerfSpan::start("startup", "open_main_window");
            open_main_window(cx, initial_repo);
            drop(s3);
            drop(boot_span);
        });
}

/// Open the primary Corallum window.
pub fn open_main_window(cx: &mut App, initial_repo: Option<PathBuf>) {
    let options = window_options(cx, "Corallum", 1420.0, 880.0);
    gpui_kit::open_window(options, cx, move |window, cx| {
        cx.new(|cx| MainShell::new(window, initial_repo.clone(), true, cx))
    })
    .detach_and_log_err(cx);
}

/// Open an independent secondary Corallum window.
pub fn open_secondary_window(cx: &mut App) {
    open_secondary_window_for(cx, None);
}

/// Open an independent secondary Corallum window focused on `initial_repo`.
pub fn open_secondary_window_for(cx: &mut App, initial_repo: Option<PathBuf>) {
    let options = window_options(cx, "Corallum — 新窗口", 1180.0, 780.0);
    gpui_kit::open_window(options, cx, move |window, cx| {
        cx.new(|cx| MainShell::new(window, initial_repo.clone(), false, cx))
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
        app_id: Some("Corallum".to_string()),
        ..Default::default()
    }
}
