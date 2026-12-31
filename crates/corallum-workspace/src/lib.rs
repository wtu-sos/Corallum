//! Workspace and multi-repository domain models for Corallum.
//!
//! This crate is UI-agnostic and holds serializable data structures, path
//! helpers, persistent recent-repository state, refresh scopes, and the
//! dual-channel repository filesystem watcher.

use std::path::{Path, PathBuf};

use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use uuid::Uuid;

pub mod batch;
pub mod config;
pub mod cross_search;
pub mod gitworkspace;
pub mod poller;
pub mod pre_commit;
pub mod recent;
pub mod refresh;
pub mod update;
pub mod watcher;
pub mod watcher_pool;
pub mod workspace_store;

pub use batch::{
    BatchRepoResult, BatchReport, BatchTarget, DEFAULT_BATCH_CONCURRENCY, batch_fetch_all,
    batch_pull_all,
};
pub use config::{
    AppConfig, AppLanguage, ConfigError, ConfigStore, CustomScript,
    DEFAULT_REFRESH_MAX_CONCURRENCY, MAX_REFRESH_MAX_CONCURRENCY, MIN_REFRESH_MAX_CONCURRENCY,
    ScriptContext, StatusUntrackedMode, ThemePreset, ToolSetting, default_executable_config_dir,
    has_custom_config_dir, resolve_app_config_dir, save_custom_config_dir,
};
pub use cross_search::{
    CROSS_SEARCH_CAP_PRESETS, DEFAULT_PER_REPO_MATCH_CAP, DEFAULT_SEARCH_CONCURRENCY, GrepMatch,
    MAX_GREP_LINE_CHARS, RepoCommitMatches, RepoGrepMatches, cross_repo_commit_search,
    cross_repo_commit_search_streaming, cross_repo_grep, cross_repo_grep_streaming,
    grep_backend_name,
};

pub use corallum_core::RepoOperationState;
pub use gitworkspace::{
    GITWORKSPACE_SCHEMA_VERSION, GitWorkspaceError, GitWorkspaceFile, GitWorkspaceGroup,
    GitWorkspaceRepo, ImportReport, MissingWorkspaceRepo, build_gitworkspace, export_gitworkspace,
    import_gitworkspace, import_gitworkspace_model, make_relative_forward_slash,
};
pub use poller::{
    BadgeUpdateEvent, DEFAULT_FULL_REFRESH_INTERVAL, DEFAULT_MAX_CONCURRENCY,
    DEFAULT_POLL_INTERVAL, PollTarget, PollerConfig, PollingScheduler, RepoMetaFingerprint,
    count_stashes_fast, probe_repo_badge,
};
pub use pre_commit::{
    DEFAULT_HOOK_CONCURRENCY, DEFAULT_HOOK_TIMEOUT_SECS, HookResult, HookStatus, PreCommitContext,
    PreCommitHook, PreCommitReport, run_pre_commit_hooks,
};
pub use recent::{
    AppPersistedState, MAX_COMMIT_MESSAGE_HISTORY, RecentRepoEntry, RecentReposStore,
    RecentSortOrder, STATE_SCHEMA_VERSION, StoreError,
};
pub use refresh::RefreshScope;
pub use update::{
    AvailableUpdate, DEFAULT_UPDATE_FEED_URL, ReleaseAsset, ReleaseInfo,
    UPDATE_MANIFEST_SCHEMA_VERSION, UpdateChannel, UpdateCheckOutcome, UpdateManifest,
    build_windows_replace_script, compare_release, compute_file_sha256, current_platform_key,
    download_and_verify_asset, extract_portable_zip, fetch_manifest,
    spawn_windows_self_replace_and_relaunch,
};
pub use watcher::{
    IGNORED_WORKTREE_DIRS, METADATA_DEBOUNCE, RepoWatcher, WORKTREE_DEBOUNCE, WatchChannel,
    WatchEvent, WatcherError,
};
pub use watcher_pool::{MAX_WATCHERS, PoolWatchEvent, WatcherPool};
pub use workspace_store::{WorkspaceStore, WorkspaceStoreError};

/// A named collection of repositories (Fork-style repository manager super
/// set).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Workspace {
    /// Stable unique identifier.
    pub id: Uuid,
    /// Display name, e.g. `游戏项目`.
    pub name: String,
    /// Optional accent color (hex string such as `#4F8EF7`).
    #[serde(default)]
    pub color: Option<String>,
    /// Optional ordered repository groups.
    #[serde(default)]
    pub groups: Vec<RepoGroup>,
    /// Repositories belonging to this workspace, in display order.
    #[serde(default)]
    pub repos: Vec<RepoEntry>,
    /// Path of the repository that was last active in this workspace.
    #[serde(default)]
    pub last_active_repo: Option<PathBuf>,
    /// Origin path when this workspace was imported from a `.gitworkspace`
    /// file.
    #[serde(default)]
    pub source_file: Option<PathBuf>,
    /// Creation timestamp (UTC).
    pub created_at: DateTime<Utc>,
    /// Last modification timestamp (UTC).
    pub updated_at: DateTime<Utc>,
}

impl Workspace {
    /// Create an empty workspace with a fresh id and current timestamps.
    pub fn new(name: impl Into<String>) -> Self {
        let now = Utc::now();
        Self {
            id: Uuid::new_v4(),
            name: name.into(),
            color: None,
            groups: Vec::new(),
            repos: Vec::new(),
            last_active_repo: None,
            source_file: None,
            created_at: now,
            updated_at: now,
        }
    }

    /// Serialize this workspace as pretty-printed JSON.
    pub fn to_json_pretty(&self) -> Result<String, serde_json::Error> {
        serde_json::to_string_pretty(self)
    }

    /// Parse a workspace from JSON.
    pub fn from_json(json: &str) -> Result<Self, serde_json::Error> {
        serde_json::from_str(json)
    }
}

/// A collapsible group of repositories inside a [`Workspace`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RepoGroup {
    /// Stable group identifier referenced by [`RepoEntry::group_id`].
    pub id: String,
    /// Display name.
    pub name: String,
    /// Whether the group is collapsed in the repositories panel.
    #[serde(default)]
    pub collapsed: bool,
}

/// One repository entry inside a [`Workspace`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RepoEntry {
    /// Local repository path.
    pub path: PathBuf,
    /// Optional display alias overriding the folder name.
    #[serde(default)]
    pub alias: Option<String>,
    /// Pinned repositories sort first and get a persistent watcher.
    #[serde(default)]
    pub pinned: bool,
    /// Optional [`RepoGroup::id`] this repository belongs to.
    #[serde(default)]
    pub group_id: Option<String>,
    /// Remote URL hint used when cloning a missing repository from a shared
    /// `.gitworkspace` file.
    #[serde(default)]
    pub remote_url_hint: Option<String>,
    /// Timestamp when the repository was last opened.
    #[serde(default)]
    pub last_opened: Option<DateTime<Utc>>,
}

impl RepoEntry {
    /// Display name: alias when set and non-empty, otherwise the folder name.
    pub fn display_name(&self) -> String {
        if let Some(alias) = &self.alias
            && !alias.trim().is_empty()
        {
            return alias.clone();
        }
        self.path
            .file_name()
            .map(|name| name.to_string_lossy().into_owned())
            .unwrap_or_else(|| self.path.display().to_string())
    }
}

/// Compact repository status summary used for badges in the Workspace UI.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct RepoBadgeSummary {
    /// Current branch name, or `None` when detached.
    #[serde(default)]
    pub branch: Option<String>,
    /// Number of unstaged/untracked modified files.
    #[serde(default)]
    pub dirty_count: usize,
    /// Number of staged files.
    #[serde(default)]
    pub staged_count: usize,
    /// Commits ahead of the upstream branch.
    #[serde(default)]
    pub ahead: usize,
    /// Commits behind the upstream branch.
    #[serde(default)]
    pub behind: usize,
    /// Number of stash entries.
    #[serde(default)]
    pub stash_count: usize,
    /// In-progress operation, if any.
    #[serde(default)]
    pub in_progress: Option<RepoOperationState>,
    /// Whether the working tree has unmerged (conflicting) paths.
    #[serde(default)]
    pub has_conflicts: bool,
    /// When this summary was last refreshed.
    #[serde(default)]
    pub last_checked_at: Option<DateTime<Utc>>,
}

/// Directory that stores named workspace files under `config_dir`.
pub fn workspaces_dir(config_dir: &Path) -> PathBuf {
    config_dir.join("workspaces")
}

/// Path of the JSON file backing workspace `id`.
pub fn workspace_file_path(config_dir: &Path, id: &Uuid) -> PathBuf {
    workspaces_dir(config_dir).join(format!("{id}.json"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn workspace_json_round_trip_preserves_all_fields() {
        let created = Utc::now();
        let opened = Utc::now();
        let checked = Utc::now();
        let id = Uuid::new_v4();
        let workspace = Workspace {
            id,
            name: "游戏项目".to_string(),
            color: Some("#4F8EF7".to_string()),
            groups: vec![RepoGroup {
                id: "core".to_string(),
                name: "核心服务".to_string(),
                collapsed: true,
            }],
            repos: vec![RepoEntry {
                path: PathBuf::from(r"D:\work\client"),
                alias: Some("Game Client".to_string()),
                pinned: true,
                group_id: Some("core".to_string()),
                remote_url_hint: Some("git@example.com:org/client.git".to_string()),
                last_opened: Some(opened),
            }],
            last_active_repo: Some(PathBuf::from(r"D:\work\client")),
            source_file: Some(PathBuf::from(r"D:\work\game.gitworkspace")),
            created_at: created,
            updated_at: created,
        };

        let json = workspace.to_json_pretty().expect("serialize workspace");
        let restored = Workspace::from_json(&json).expect("deserialize workspace");
        assert_eq!(restored, workspace);
        assert_eq!(restored.id, id);
        assert_eq!(restored.created_at, created);

        let mut summary = RepoBadgeSummary {
            branch: Some("main".to_string()),
            dirty_count: 3,
            staged_count: 1,
            ahead: 2,
            behind: 1,
            stash_count: 2,
            in_progress: Some(RepoOperationState::Rebasing),
            has_conflicts: true,
            last_checked_at: Some(checked),
        };
        let summary_json = serde_json::to_string(&summary).expect("serialize badge");
        assert_eq!(
            serde_json::from_str::<RepoBadgeSummary>(&summary_json).expect("deserialize badge"),
            summary
        );

        summary.in_progress = None;
        summary.has_conflicts = false;
        let summary_json = serde_json::to_string(&summary).expect("serialize badge");
        assert_eq!(
            serde_json::from_str::<RepoBadgeSummary>(&summary_json).expect("deserialize badge"),
            summary
        );
    }

    #[test]
    fn workspace_paths_live_under_config_dir() {
        let config_dir = Path::new(r"D:\config\Corallum");
        let id = Uuid::new_v4();
        assert_eq!(workspaces_dir(config_dir), config_dir.join("workspaces"));
        let file = workspace_file_path(config_dir, &id);
        let expected_parent = workspaces_dir(config_dir);
        let expected_name = format!("{id}.json");
        assert_eq!(file.parent(), Some(expected_parent.as_path()));
        assert_eq!(file.file_name(), Some(std::ffi::OsStr::new(&expected_name)));
    }

    #[test]
    fn new_workspace_has_fresh_id_and_name() {
        let a = Workspace::new("demo");
        let b = Workspace::new("demo");
        assert_ne!(a.id, b.id);
        assert_eq!(a.name, "demo");
        assert!(a.repos.is_empty());
        assert!(a.groups.is_empty());
        assert_eq!(a.created_at, a.updated_at);
    }
}
