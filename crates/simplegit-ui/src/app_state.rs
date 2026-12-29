//! Global application state shared by all windows.
//!
//! Stores the platform services, the shared [`CliRunner`], the persisted
//! recent-repository state, and the per-process [`RepoEntity`] registry.

use std::collections::HashMap;
use std::path::Path;
use std::sync::Arc;

use chrono::Utc;
use gpui_kit::{App, AppContext as _, Entity, Global, WeakEntity};
use simplegit_core::cli::CliRunner;
use simplegit_core::gix_repo::GixRepo;
use simplegit_platform::PlatformServices;
use simplegit_workspace::{RecentReposStore, RefreshScope};

use crate::repo_entity::RepoEntity;

/// Process-wide application state stored as a GPUI global.
pub struct AppState {
    /// Active platform implementation.
    pub platform: Arc<dyn PlatformServices>,
    /// Shared Git CLI runner (command log + write serialization).
    pub runner: Arc<CliRunner>,
    /// Persisted recent repositories & session state.
    pub recent: RecentReposStore,
    /// Weak registry of open [`RepoEntity`]s keyed by normalized path key.
    pub registry: HashMap<String, WeakEntity<RepoEntity>>,
}

impl Global for AppState {}

impl AppState {
    /// Initialize the global state. Must be called once after `ui_kit::init`
    /// and before opening any window.
    pub fn init(cx: &mut App, platform: Arc<dyn PlatformServices>) {
        let runner = Arc::new(CliRunner::new(Arc::clone(&platform)));
        let recent = RecentReposStore::load(&platform.config_dir());
        cx.set_global(Self {
            platform,
            runner,
            recent,
            registry: HashMap::new(),
        });
    }

    /// Borrow the global application state.
    pub fn get(cx: &App) -> &Self {
        cx.global::<Self>()
    }

    /// Clone the shared platform services handle.
    pub fn platform(cx: &App) -> Arc<dyn PlatformServices> {
        Arc::clone(&cx.global::<Self>().platform)
    }

    /// Clone the shared CLI runner handle.
    pub fn runner(cx: &App) -> Arc<CliRunner> {
        Arc::clone(&cx.global::<Self>().runner)
    }

    /// Resolve (or create) the shared [`RepoEntity`] for `path`, scheduling an
    /// initial full refresh and recording the repository in Recent.
    ///
    /// Returns an error message when `path` is not inside a Git repository.
    pub fn get_or_open_repo(path: &Path, cx: &mut App) -> Result<Entity<RepoEntity>, String> {
        let platform = Self::platform(cx);
        let normalized = platform.normalize_repo_path(path);
        let gix = GixRepo::discover(&normalized).map_err(|err| err.to_string())?;
        let root = gix
            .work_dir()
            .map(Path::to_path_buf)
            .unwrap_or_else(|| normalized.clone());
        let key = platform.repo_path_key(&root);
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

        let gix = Arc::new(gix);
        let entity = cx.new(|cx| RepoEntity::new(root.clone(), gix, cx));
        {
            let state = cx.global_mut::<AppState>();
            state.registry.insert(key, entity.downgrade());
            state.recent.record_opened(&root, Utc::now());
            let _ = state.recent.save();
        }
        entity.update(cx, |repo, cx| repo.refresh(RefreshScope::ALL, cx));
        Ok(entity)
    }

    /// Persist `state.json` on a best-effort basis.
    pub fn persist(cx: &mut App) {
        let _ = cx.global::<AppState>().recent.save();
    }
}
