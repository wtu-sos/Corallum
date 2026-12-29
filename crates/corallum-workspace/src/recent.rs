//! Persistent application state: recent repositories, pinned entries, recent
//! commit messages, last open tabs and theme mode.
//!
//! Stored atomically in `<config_dir>/state.json`. Missing or corrupted files
//! fall back to an empty state without failing startup.

use std::collections::HashMap;
use std::path::{Path, PathBuf};

use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use uuid::Uuid;

/// Current schema version written to `state.json`.
pub const STATE_SCHEMA_VERSION: u32 = 1;
/// Maximum number of recent commit messages remembered per repository.
pub const MAX_COMMIT_MESSAGE_HISTORY: usize = 20;

fn default_schema_version() -> u32 {
    STATE_SCHEMA_VERSION
}

fn default_true() -> bool {
    true
}

/// One repository in the Recent Repositories list.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RecentRepoEntry {
    /// Normalized repository path.
    pub path: PathBuf,
    /// Optional display alias overriding the folder name.
    #[serde(default)]
    pub alias: Option<String>,
    /// Pinned repositories sort first.
    #[serde(default)]
    pub pinned: bool,
    /// When the repository was last opened.
    #[serde(default)]
    pub last_opened: Option<DateTime<Utc>>,
}

impl RecentRepoEntry {
    /// Display name: alias if set, otherwise the final path component.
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

/// Full JSON document persisted to `<config_dir>/state.json`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AppPersistedState {
    /// Schema version for forward-compatible migrations.
    #[serde(default = "default_schema_version")]
    pub schema_version: u32,
    /// Recently opened repositories.
    #[serde(default)]
    pub recent_repos: Vec<RecentRepoEntry>,
    /// Recent commit messages keyed by repository key (normalized path).
    #[serde(default)]
    pub commit_message_history: HashMap<String, Vec<String>>,
    /// Repository tabs open in the last session.
    #[serde(default)]
    pub open_tabs: Vec<PathBuf>,
    /// Last selected theme mode (`light` / `dark`).
    #[serde(default)]
    pub theme_mode: Option<String>,
    /// Last active repository.
    #[serde(default)]
    pub last_active_repo: Option<PathBuf>,
    /// Active named workspace ID, if any.
    #[serde(default)]
    pub active_workspace_id: Option<Uuid>,
    /// Whether the left Workspace Repositories panel is expanded.
    #[serde(default = "default_true")]
    pub repositories_panel_visible: bool,
}

impl Default for AppPersistedState {
    fn default() -> Self {
        Self {
            schema_version: STATE_SCHEMA_VERSION,
            recent_repos: Vec::new(),
            commit_message_history: HashMap::new(),
            open_tabs: Vec::new(),
            theme_mode: None,
            last_active_repo: None,
            active_workspace_id: None,
            repositories_panel_visible: true,
        }
    }
}

/// How [`RecentReposStore`] orders entries returned by [`RecentReposStore::search`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum RecentSortOrder {
    /// Most recently opened first.
    #[default]
    LastOpenedDesc,
    /// Alphabetical by display name.
    NameAsc,
}

/// Errors produced when saving the persisted state.
#[derive(Debug, thiserror::Error)]
pub enum StoreError {
    /// File-system error while writing `state.json`.
    #[error("failed to write state file: {0}")]
    Io(#[from] std::io::Error),
    /// JSON serialization error.
    #[error("failed to serialize state: {0}")]
    Serialize(#[from] serde_json::Error),
}

/// In-memory view of `state.json` with recent repository management helpers.
#[derive(Debug, Clone)]
pub struct RecentReposStore {
    state_file: PathBuf,
    state: AppPersistedState,
}

impl RecentReposStore {
    /// Load the store from `<config_dir>/state.json`. Missing or corrupted
    /// files yield an empty state.
    pub fn load(config_dir: &Path) -> Self {
        Self::load_from_file(config_dir.join("state.json"))
    }

    /// Load the store from an explicit `state.json` path.
    pub fn load_from_file(state_file: PathBuf) -> Self {
        let state = std::fs::read_to_string(&state_file)
            .ok()
            .and_then(|text| serde_json::from_str::<AppPersistedState>(&text).ok())
            .unwrap_or_default();
        Self { state_file, state }
    }

    /// Create an in-memory empty store that persists to `state_file`.
    pub fn empty_at(state_file: PathBuf) -> Self {
        Self {
            state_file,
            state: AppPersistedState::default(),
        }
    }

    /// Path of the backing `state.json`.
    pub fn state_file(&self) -> &Path {
        &self.state_file
    }

    /// Borrow the full persisted state.
    pub fn state(&self) -> &AppPersistedState {
        &self.state
    }

    /// Mutably borrow the full persisted state.
    pub fn state_mut(&mut self) -> &mut AppPersistedState {
        &mut self.state
    }

    /// Record that `path` was opened at `now`, updating `last_opened` and
    /// inserting a new entry when missing.
    pub fn record_opened(&mut self, path: &Path, now: DateTime<Utc>) {
        if let Some(entry) = self
            .state
            .recent_repos
            .iter_mut()
            .find(|entry| entry.path == path)
        {
            entry.last_opened = Some(now);
        } else {
            self.state.recent_repos.push(RecentRepoEntry {
                path: path.to_path_buf(),
                alias: None,
                pinned: false,
                last_opened: Some(now),
            });
        }
        self.state.last_active_repo = Some(path.to_path_buf());
    }

    /// Set or clear the pinned flag of a recent repository.
    pub fn set_pinned(&mut self, path: &Path, pinned: bool) -> bool {
        if let Some(entry) = self
            .state
            .recent_repos
            .iter_mut()
            .find(|entry| entry.path == path)
        {
            entry.pinned = pinned;
            true
        } else {
            false
        }
    }

    /// Toggle the pinned flag and return the new state, or `None` if unknown.
    pub fn toggle_pin(&mut self, path: &Path) -> Option<bool> {
        let entry = self
            .state
            .recent_repos
            .iter_mut()
            .find(|entry| entry.path == path)?;
        entry.pinned = !entry.pinned;
        Some(entry.pinned)
    }

    /// Set (or clear, with `None`) the alias of a recent repository.
    pub fn set_alias(&mut self, path: &Path, alias: Option<String>) -> bool {
        if let Some(entry) = self
            .state
            .recent_repos
            .iter_mut()
            .find(|entry| entry.path == path)
        {
            entry.alias = alias.filter(|value| !value.trim().is_empty());
            true
        } else {
            false
        }
    }

    /// Remove a recent repository entry.
    pub fn remove(&mut self, path: &Path) -> bool {
        let before = self.state.recent_repos.len();
        self.state.recent_repos.retain(|entry| entry.path != path);
        self.state.recent_repos.len() != before
    }

    /// Remove entries whose directories no longer exist; returns removed paths.
    pub fn prune_missing(&mut self) -> Vec<PathBuf> {
        let mut removed = Vec::new();
        self.state.recent_repos.retain(|entry| {
            if entry.path.is_dir() {
                true
            } else {
                removed.push(entry.path.clone());
                false
            }
        });
        removed
    }

    /// Filter and sort recent repositories for display.
    ///
    /// Pinned entries always come first. `query` performs a case-insensitive
    /// substring match against alias, display name, and full path.
    pub fn search(&self, query: &str, order: RecentSortOrder) -> Vec<RecentRepoEntry> {
        let needle = query.trim().to_lowercase();
        let mut entries: Vec<&RecentRepoEntry> = self
            .state
            .recent_repos
            .iter()
            .filter(|entry| {
                if needle.is_empty() {
                    return true;
                }
                entry.display_name().to_lowercase().contains(&needle)
                    || entry
                        .path
                        .to_string_lossy()
                        .to_lowercase()
                        .contains(&needle)
            })
            .collect();

        entries.sort_by(|a, b| {
            b.pinned.cmp(&a.pinned).then_with(|| match order {
                RecentSortOrder::LastOpenedDesc => b.last_opened.cmp(&a.last_opened),
                RecentSortOrder::NameAsc => a
                    .display_name()
                    .to_lowercase()
                    .cmp(&b.display_name().to_lowercase()),
            })
        });
        entries.into_iter().cloned().collect()
    }

    /// Remember a commit message for `repo_key`, most-recent-first, deduped and
    /// capped at [`MAX_COMMIT_MESSAGE_HISTORY`].
    pub fn record_commit_message(&mut self, repo_key: &str, message: &str) {
        let trimmed = message.trim();
        if trimmed.is_empty() {
            return;
        }
        let list = self
            .state
            .commit_message_history
            .entry(repo_key.to_string())
            .or_default();
        list.retain(|existing| existing != trimmed);
        list.insert(0, trimmed.to_string());
        list.truncate(MAX_COMMIT_MESSAGE_HISTORY);
    }

    /// Recent commit messages for `repo_key` (most recent first).
    pub fn commit_messages(&self, repo_key: &str) -> Vec<String> {
        self.state
            .commit_message_history
            .get(repo_key)
            .cloned()
            .unwrap_or_default()
    }

    /// Persist last open tabs.
    pub fn set_open_tabs(&mut self, tabs: Vec<PathBuf>) {
        self.state.open_tabs = tabs;
    }

    /// Persist the selected theme mode (`light` / `dark`).
    pub fn set_theme_mode(&mut self, mode: Option<String>) {
        self.state.theme_mode = mode;
    }

    /// Persist the last active repository path.
    pub fn set_last_active_repo(&mut self, path: Option<PathBuf>) {
        self.state.last_active_repo = path;
    }

    /// Persist the active named workspace ID.
    pub fn set_active_workspace_id(&mut self, id: Option<Uuid>) {
        self.state.active_workspace_id = id;
    }

    /// Persist whether the left Repositories panel is visible.
    pub fn set_repositories_panel_visible(&mut self, visible: bool) {
        self.state.repositories_panel_visible = visible;
    }

    /// Atomically write `state.json` (temp file + rename in the same folder).
    pub fn save(&self) -> Result<(), StoreError> {
        if let Some(parent) = self.state_file.parent()
            && !parent.as_os_str().is_empty()
        {
            std::fs::create_dir_all(parent)?;
        }
        let json = serde_json::to_string_pretty(&self.state)?;
        let temp_name = self
            .state_file
            .file_name()
            .map(|name| name.to_string_lossy().into_owned())
            .unwrap_or_else(|| "state.json".to_string());
        let temp_path = self
            .state_file
            .with_file_name(format!("{temp_name}.tmp-{}", std::process::id()));
        std::fs::write(&temp_path, json)?;
        std::fs::rename(&temp_path, &self.state_file)?;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use chrono::TimeZone;

    fn ts(seconds: i64) -> DateTime<Utc> {
        Utc.timestamp_opt(seconds, 0).single().expect("valid ts")
    }

    #[test]
    fn recent_repos_persist_across_reloads() {
        let dir = tempfile::tempdir().expect("temp config dir");
        let mut store = RecentReposStore::load(dir.path());
        let repo_a = dir.path().join("alpha");
        let repo_b = dir.path().join("beta");
        std::fs::create_dir_all(&repo_a).unwrap();
        std::fs::create_dir_all(&repo_b).unwrap();

        store.record_opened(&repo_a, ts(100));
        store.record_opened(&repo_b, ts(200));
        assert!(store.set_pinned(&repo_a, true));
        assert!(store.set_alias(&repo_b, Some("二号仓库".to_string())));
        store.record_commit_message("d:\\alpha", "feat: 第一次提交");
        store.record_commit_message("d:\\alpha", "fix: 修复问题");
        store.record_commit_message("d:\\alpha", "feat: 第一次提交");
        store.set_open_tabs(vec![repo_a.clone(), repo_b.clone()]);
        store.set_theme_mode(Some("dark".to_string()));
        store.save().expect("save state");

        let reloaded = RecentReposStore::load(dir.path());
        assert_eq!(reloaded.state().schema_version, STATE_SCHEMA_VERSION);
        assert_eq!(reloaded.state().recent_repos.len(), 2);
        assert_eq!(reloaded.state().recent_repos[0].path, repo_a);
        assert!(reloaded.state().recent_repos[0].pinned);
        assert_eq!(
            reloaded.state().recent_repos[1].alias.as_deref(),
            Some("二号仓库")
        );
        assert_eq!(reloaded.state().open_tabs, vec![repo_a.clone(), repo_b]);
        assert_eq!(reloaded.state().theme_mode.as_deref(), Some("dark"));
        assert_eq!(
            reloaded.state().last_active_repo,
            Some(store.state().last_active_repo.clone().unwrap())
        );
        // Deduplicated, most recent first.
        assert_eq!(
            reloaded.commit_messages("d:\\alpha"),
            vec!["feat: 第一次提交".to_string(), "fix: 修复问题".to_string()]
        );
    }

    #[test]
    fn corrupted_or_missing_state_falls_back_to_empty_store() {
        let dir = tempfile::tempdir().expect("temp dir");
        let missing = RecentReposStore::load(dir.path());
        assert!(missing.state().recent_repos.is_empty());
        assert!(missing.state().open_tabs.is_empty());

        std::fs::write(dir.path().join("state.json"), "{ not valid json !!").unwrap();
        let corrupted = RecentReposStore::load(dir.path());
        assert!(corrupted.state().recent_repos.is_empty());
        assert_eq!(corrupted.state().schema_version, STATE_SCHEMA_VERSION);
    }

    #[test]
    fn search_sorts_pinned_first_then_by_order_and_filters_case_insensitively() {
        let dir = tempfile::tempdir().expect("temp dir");
        let mut store = RecentReposStore::empty_at(dir.path().join("state.json"));
        let a = dir.path().join("Alpha-App");
        let b = dir.path().join("beta");
        let c = dir.path().join("gamma");
        store.record_opened(&a, ts(100));
        store.record_opened(&b, ts(300));
        store.record_opened(&c, ts(200));
        store.set_pinned(&a, true);
        store.set_alias(&c, Some("游戏项目".to_string()));

        let recent = store.search("", RecentSortOrder::LastOpenedDesc);
        let names: Vec<String> = recent.iter().map(RecentRepoEntry::display_name).collect();
        assert_eq!(names, vec!["Alpha-App", "beta", "游戏项目"]);

        let by_name = store.search("", RecentSortOrder::NameAsc);
        let names: Vec<String> = by_name.iter().map(RecentRepoEntry::display_name).collect();
        assert_eq!(names[0], "Alpha-App", "pinned stays first");
        assert!(names.contains(&"beta".to_string()));
        assert!(names.contains(&"游戏项目".to_string()));

        let filtered = store.search("ALPHA", RecentSortOrder::LastOpenedDesc);
        assert_eq!(filtered.len(), 1);
        assert_eq!(filtered[0].path, a);

        let chinese = store.search("游戏", RecentSortOrder::LastOpenedDesc);
        assert_eq!(chinese.len(), 1);
        assert_eq!(chinese[0].path, c);
    }

    #[test]
    fn prune_missing_removes_deleted_directories_only() {
        let dir = tempfile::tempdir().expect("temp dir");
        let mut store = RecentReposStore::empty_at(dir.path().join("state.json"));
        let keep = dir.path().join("keep");
        let gone = dir.path().join("gone");
        std::fs::create_dir_all(&keep).unwrap();
        std::fs::create_dir_all(&gone).unwrap();
        store.record_opened(&keep, ts(1));
        store.record_opened(&gone, ts(2));
        std::fs::remove_dir_all(&gone).unwrap();

        let removed = store.prune_missing();
        assert_eq!(removed, vec![gone]);
        assert_eq!(store.state().recent_repos.len(), 1);
        assert_eq!(store.state().recent_repos[0].path, keep);
    }

    #[test]
    fn commit_message_history_is_capped_at_twenty() {
        let dir = tempfile::tempdir().expect("temp dir");
        let mut store = RecentReposStore::empty_at(dir.path().join("state.json"));
        for index in 0..25 {
            store.record_commit_message("repo", &format!("message {index}"));
        }
        let messages = store.commit_messages("repo");
        assert_eq!(messages.len(), MAX_COMMIT_MESSAGE_HISTORY);
        assert_eq!(messages[0], "message 24");
        assert_eq!(messages[19], "message 5");
    }

    #[test]
    fn toggle_pin_and_remove_update_store() {
        let dir = tempfile::tempdir().expect("temp dir");
        let mut store = RecentReposStore::empty_at(dir.path().join("state.json"));
        let path = dir.path().join("repo");
        store.record_opened(&path, ts(1));
        assert_eq!(store.toggle_pin(&path), Some(true));
        assert_eq!(store.toggle_pin(&path), Some(false));
        assert_eq!(store.toggle_pin(Path::new("nope")), None);
        assert!(store.remove(&path));
        assert!(!store.remove(&path));
    }
}
