//! Global application state shared by all windows.
//!
//! Stores platform services, the shared [`CliRunner`], bounded
//! [`GixHandleCache`], persisted recent-repository / workspace / config stores,
//! per-repo [`RepoBadgeSummary`] cache, and the per-process [`RepoEntity`]
//! registry.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

use chrono::Utc;
use corallum_core::cli::CliRunner;
use corallum_core::gix_repo::{DEFAULT_GIX_CACHE_CAPACITY, GixHandleCache};
use corallum_platform::{ExternalToolPreset, PlatformServices};
use corallum_plugin::PluginHost;
use corallum_workspace::{
    AppLanguage, AvailableUpdate, ConfigStore, RecentReposStore, RefreshScope, RepoBadgeSummary,
    WorkspaceStore,
};
use gpui_kit::{App, AppContext as _, Entity, Global, WeakEntity};
use uuid::Uuid;

use crate::refresh_scheduler::RefreshScheduler;
use crate::repo_entity::RepoEntity;

/// Process-wide application state stored as a GPUI global.
pub struct AppState {
    /// Active platform implementation.
    pub platform: Arc<dyn PlatformServices>,
    /// Shared Git CLI runner (command log + write serialization).
    pub runner: Arc<CliRunner>,
    /// Bounded LRU cache of hot `gix` handles (default capacity 12).
    pub gix_cache: Arc<GixHandleCache>,
    /// Persisted recent repositories & session state (`state.json`).
    pub recent: RecentReposStore,
    /// Persistent named workspaces (`workspaces/<uuid>.json`).
    pub workspaces: WorkspaceStore,
    /// Persistent user configuration (`config.toml`).
    pub config: ConfigStore,
    /// Auto-detected external Diff/Merge/Editor tools on this machine.
    pub detected_tools: Vec<ExternalToolPreset>,
    /// Cached live status badges keyed by normalized repository path key.
    pub badge_cache: HashMap<String, RepoBadgeSummary>,
    /// Weak registry of open [`RepoEntity`]s keyed by normalized path key.
    pub registry: HashMap<String, WeakEntity<RepoEntity>>,
    /// Active workspace id (mirrors `recent.state().active_workspace_id`).
    pub active_workspace_id: Option<Uuid>,
    /// Whether the left Workspace Repositories panel is visible.
    pub repositories_panel_visible: bool,
    /// Shared dual-runtime plugin host (`process` + `wasmi`).
    pub plugin_host: Arc<Mutex<PluginHost>>,
    /// Latest available release detected by `UpdateChecker`, if any.
    pub available_update: Option<AvailableUpdate>,
    /// Whether the user dismissed the current session's update banner.
    pub update_banner_dismissed: bool,
    /// Status message from the last manual update check.
    pub update_status_msg: Option<String>,
    /// Whether an in-place self-update download/extract is currently running.
    pub update_in_progress: bool,
    /// Live progress or error message shown inside the update banner.
    pub update_installing_msg: Option<String>,
    /// Global concurrency gate for full (`RefreshScope::ALL`) repository
    /// refreshes, prioritizing the active repository.
    pub refresh_scheduler: RefreshScheduler,
}

impl Global for AppState {}

impl AppState {
    /// Initialize the global state. Must be called once after `ui_kit::init`
    /// and before opening any window.
    pub fn init(cx: &mut App, platform: Arc<dyn PlatformServices>) {
        let config_dir = platform.config_dir();
        let app_config_dir = corallum_workspace::resolve_app_config_dir(&*platform);
        let runner = Arc::new(CliRunner::new(Arc::clone(&platform)));
        let gix_cache = Arc::new(GixHandleCache::new(DEFAULT_GIX_CACHE_CAPACITY));
        let recent = RecentReposStore::load(&config_dir);
        let workspaces = WorkspaceStore::load(&config_dir);
        let config = ConfigStore::load_or_create_default(&app_config_dir);
        let refresh_max_concurrency = config.config().effective_refresh_max_concurrency();
        let detected_tools = platform.detect_external_tools();

        let active_workspace_id = recent
            .state()
            .active_workspace_id
            .filter(|id| workspaces.get(*id).is_some())
            .or_else(|| workspaces.list().first().map(|ws| ws.id));
        let repositories_panel_visible = recent.state().repositories_panel_visible;
        let plugins_dir = config_dir.join("plugins");
        let disabled_plugins = config.config().disabled_plugins.clone();
        let plugin_host = Arc::new(Mutex::new(PluginHost::discover(
            plugins_dir,
            &disabled_plugins,
        )));

        cx.set_global(Self {
            platform,
            runner,
            gix_cache,
            recent,
            workspaces,
            config,
            detected_tools,
            badge_cache: HashMap::new(),
            registry: HashMap::new(),
            active_workspace_id,
            repositories_panel_visible,
            plugin_host,
            available_update: None,
            update_banner_dismissed: false,
            update_status_msg: None,
            update_in_progress: false,
            update_installing_msg: None,
            refresh_scheduler: RefreshScheduler::new(refresh_max_concurrency),
        });
    }

    /// Borrow the global application state.
    pub fn get(cx: &App) -> &Self {
        cx.global::<Self>()
    }

    /// Active UI language.
    pub fn language(cx: &App) -> AppLanguage {
        cx.global::<Self>().config.config().language
    }

    /// Clone the shared platform services handle.
    pub fn platform(cx: &App) -> Arc<dyn PlatformServices> {
        Arc::clone(&cx.global::<Self>().platform)
    }

    /// Clone the shared CLI runner handle.
    pub fn runner(cx: &App) -> Arc<CliRunner> {
        Arc::clone(&cx.global::<Self>().runner)
    }

    /// Clone the shared bounded `gix` handle cache.
    pub fn gix_cache(cx: &App) -> Arc<GixHandleCache> {
        Arc::clone(&cx.global::<Self>().gix_cache)
    }

    /// Clone the shared plugin host handle.
    pub fn plugin_host(cx: &App) -> Arc<Mutex<PluginHost>> {
        Arc::clone(&cx.global::<Self>().plugin_host)
    }

    /// Resolve the configured external diff tool `(program, arg_template)`.
    pub fn resolve_diff_tool(cx: &App) -> Option<(PathBuf, Vec<String>)> {
        let state = cx.global::<Self>();
        let setting = &state.config.config().external_diff_tool;
        if setting.preset_id == "none" {
            return None;
        }
        if !setting.program.trim().is_empty() {
            let args = if setting.args.is_empty() {
                vec!["$LOCAL".into(), "$REMOTE".into()]
            } else {
                setting.args.clone()
            };
            return Some((PathBuf::from(setting.program.trim()), args));
        }
        let preset = if !setting.preset_id.is_empty() {
            state
                .detected_tools
                .iter()
                .find(|t| t.supports_diff && t.id == setting.preset_id)
        } else {
            state.detected_tools.iter().find(|t| t.supports_diff)
        }?;
        let args = if setting.args.is_empty() {
            preset.diff_args.clone()
        } else {
            setting.args.clone()
        };
        Some((preset.program.clone(), args))
    }

    /// Resolve the configured external 3-way merge tool `(program, arg_template)`.
    ///
    /// Returns `None` when built-in merge is selected (`preset_id` is `"none"` or
    /// empty with no custom `program`).
    pub fn resolve_merge_tool(cx: &App) -> Option<(PathBuf, Vec<String>)> {
        let state = cx.global::<Self>();
        let setting = &state.config.config().external_merge_tool;
        if setting.preset_id == "none"
            || (setting.preset_id.trim().is_empty() && setting.program.trim().is_empty())
        {
            return None;
        }
        if !setting.program.trim().is_empty() {
            let args = if setting.args.is_empty() {
                vec![
                    "$LOCAL".into(),
                    "$REMOTE".into(),
                    "$BASE".into(),
                    "$MERGED".into(),
                ]
            } else {
                setting.args.clone()
            };
            return Some((PathBuf::from(setting.program.trim()), args));
        }
        let preset = state
            .detected_tools
            .iter()
            .find(|t| t.supports_merge && t.id == setting.preset_id)?;
        let args = if setting.args.is_empty() {
            preset.merge_args.clone()
        } else {
            setting.args.clone()
        };
        Some((preset.program.clone(), args))
    }

    /// Resolve (or create) the shared [`RepoEntity`] for `path`, scheduling an
    /// initial full refresh and recording the repository in Recent.
    ///
    /// Returns an error message when `path` is not inside a Git repository.
    pub fn get_or_open_repo(path: &Path, cx: &mut App) -> Result<Entity<RepoEntity>, String> {
        Self::get_or_open_repo_deferred(path, true, cx)
    }

    /// Resolve (or create) the shared [`RepoEntity`] for `path`, optionally
    /// deferring the initial `RefreshScope::ALL` refresh so multi-tab startup
    /// can prioritize the active tab.
    pub fn get_or_open_repo_deferred(
        path: &Path,
        initial_refresh: bool,
        cx: &mut App,
    ) -> Result<Entity<RepoEntity>, String> {
        let platform = Self::platform(cx);
        let gix_cache = Self::gix_cache(cx);
        let normalized = platform.normalize_repo_path(path);
        let temp_key = platform.repo_path_key(&normalized);
        let gix = gix_cache
            .get_or_open(&temp_key, &normalized)
            .map_err(|err| err.to_string())?;
        let root = gix
            .work_dir()
            .map(Path::to_path_buf)
            .unwrap_or_else(|| normalized.clone());
        let key = platform.repo_path_key(&root);
        let git_dir = gix.git_dir().to_path_buf();
        let common_dir = gix.common_dir().to_path_buf();

        if let Some(existing) = cx
            .global::<AppState>()
            .registry
            .get(&key)
            .and_then(|weak| weak.upgrade())
        {
            cx.global_mut::<AppState>()
                .recent
                .record_opened(&root, Utc::now());
            return Ok(existing);
        }

        // Ensure the canonical root key is also primed in the LRU cache.
        if key != temp_key {
            let _ = gix_cache.get_or_open(&key, &root);
        }

        let entity =
            cx.new(|cx| RepoEntity::new(root.clone(), key.clone(), git_dir, common_dir, cx));
        {
            let state = cx.global_mut::<AppState>();
            state.registry.insert(key, entity.downgrade());
            state.recent.record_opened(&root, Utc::now());
            let _ = state.recent.save();
        }
        if initial_refresh {
            // User-opened repositories are prioritized like the active tab.
            entity.update(cx, |repo, cx| repo.refresh_priority(RefreshScope::ALL, cx));
        }
        Ok(entity)
    }

    /// Persist `state.json` on a best-effort basis.
    pub fn persist(cx: &mut App) {
        let state = cx.global_mut::<AppState>();
        state
            .recent
            .set_active_workspace_id(state.active_workspace_id);
        state
            .recent
            .set_repositories_panel_visible(state.repositories_panel_visible);
        let _ = state.recent.save();
    }
}
