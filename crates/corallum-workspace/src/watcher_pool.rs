//! Bounded pool of dual-channel [`RepoWatcher`] instances covering active
//! and pinned repositories (default cap: [`MAX_WATCHERS`] = 8).

use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::mpsc::Sender;

use crate::refresh::RefreshScope;
use crate::watcher::{RepoWatcher, WatchChannel, WatcherError};

/// Default maximum concurrent repository watchers.
pub const MAX_WATCHERS: usize = 8;

/// A debounced watch event forwarded by [`WatcherPool`] with its repository
/// key and path.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PoolWatchEvent {
    /// Lookup key (normalized repo path key).
    pub repo_key: String,
    /// Repository path associated with the watcher.
    pub repo_path: PathBuf,
    /// Refresh domains requested.
    pub scope: RefreshScope,
    /// Channel that produced the event.
    pub channel: WatchChannel,
}

/// Manages a bounded set of [`RepoWatcher`] instances and forwards all events
/// into one shared `mpsc::Sender<PoolWatchEvent>`.
pub struct WatcherPool {
    max_watchers: usize,
    tx: Sender<PoolWatchEvent>,
    watchers: HashMap<String, (PathBuf, RepoWatcher)>,
}

impl WatcherPool {
    /// Create a new watcher pool with the given capacity (minimum 1).
    pub fn new(max_watchers: usize, tx: Sender<PoolWatchEvent>) -> Self {
        Self {
            max_watchers: max_watchers.max(1),
            tx,
            watchers: HashMap::new(),
        }
    }

    /// Configured watcher limit.
    pub fn max_watchers(&self) -> usize {
        self.max_watchers
    }

    /// Number of currently active watchers.
    pub fn len(&self) -> usize {
        self.watchers.len()
    }

    /// Returns `true` when no watchers are active.
    pub fn is_empty(&self) -> bool {
        self.watchers.is_empty()
    }

    /// Check whether `key` is currently watched.
    pub fn contains(&self, key: &str) -> bool {
        self.watchers.contains_key(key)
    }

    /// Return the currently watched repository keys.
    pub fn watched_keys(&self) -> Vec<String> {
        let mut keys: Vec<String> = self.watchers.keys().cloned().collect();
        keys.sort();
        keys
    }

    /// Incrementally reconcile active watchers so that active repositories
    /// take priority, followed by pinned repositories, strictly capped at
    /// [`max_watchers`](Self::max_watchers).
    ///
    /// Unchanged watchers stay alive without interruption. Returns any
    /// per-repository watcher startup errors without aborting other entries.
    pub fn reconcile(
        &mut self,
        active: &[(String, PathBuf)],
        pinned: &[(String, PathBuf)],
    ) -> Vec<(PathBuf, WatcherError)> {
        let targets = compute_targets(active, pinned, self.max_watchers);
        let desired_keys: HashSet<String> = targets.iter().map(|(k, _)| k.clone()).collect();

        // Drop watchers no longer in the desired target set.
        self.watchers.retain(|key, _| desired_keys.contains(key));

        let mut errors = Vec::new();
        for (key, path) in targets {
            if self.watchers.contains_key(&key) {
                continue;
            }
            let tx = self.tx.clone();
            let event_key = key.clone();
            let event_path = path.clone();
            match RepoWatcher::start(&path, move |event| {
                let _ = tx.send(PoolWatchEvent {
                    repo_key: event_key.clone(),
                    repo_path: event_path.clone(),
                    scope: event.scope,
                    channel: event.channel,
                });
            }) {
                Ok(watcher) => {
                    self.watchers.insert(key, (path, watcher));
                }
                Err(err) => errors.push((path, err)),
            }
        }
        errors
    }

    /// Stop and drop all active watchers.
    pub fn clear(&mut self) {
        self.watchers.clear();
    }

    /// Check if `path` is already watched under any key.
    pub fn is_watching_path(&self, path: &Path) -> bool {
        self.watchers.values().any(|(p, _)| p == path)
    }
}

fn compute_targets(
    active: &[(String, PathBuf)],
    pinned: &[(String, PathBuf)],
    max_watchers: usize,
) -> Vec<(String, PathBuf)> {
    let mut seen = HashSet::new();
    let mut targets = Vec::new();
    for (key, path) in active.iter().chain(pinned.iter()) {
        if targets.len() >= max_watchers {
            break;
        }
        if !path.is_dir() {
            continue;
        }
        if seen.insert(key.clone()) {
            targets.push((key.clone(), path.clone()));
        }
    }
    targets
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::process::Command;
    use std::sync::mpsc;

    fn init_temp_repo() -> tempfile::TempDir {
        let dir = tempfile::tempdir().expect("temp dir");
        let status = Command::new("git")
            .args(["init", "-b", "main"])
            .current_dir(dir.path())
            .env("GIT_TERMINAL_PROMPT", "0")
            .status()
            .expect("git init");
        assert!(status.success());
        dir
    }

    #[test]
    fn watcher_pool_caps_at_max_and_reconciles_incrementally() {
        let repos: Vec<tempfile::TempDir> = (0..11).map(|_| init_temp_repo()).collect();
        let entries: Vec<(String, PathBuf)> = repos
            .iter()
            .enumerate()
            .map(|(i, d)| (format!("repo-{i:02}"), d.path().to_path_buf()))
            .collect();

        let (tx, _rx) = mpsc::channel();
        let mut pool = WatcherPool::new(MAX_WATCHERS, tx);

        // 1 active (repo-10) + 10 pinned (repo-00..09) -> capped at 8 (active + first 7 pinned).
        let active = vec![entries[10].clone()];
        let pinned = entries[0..10].to_vec();
        let errors = pool.reconcile(&active, &pinned);
        assert!(errors.is_empty(), "unexpected errors: {errors:?}");
        assert_eq!(pool.len(), MAX_WATCHERS);
        assert!(pool.contains("repo-10"));
        assert!(pool.contains("repo-00"));
        assert!(pool.contains("repo-06"));
        assert!(!pool.contains("repo-07"));
        assert!(!pool.contains("repo-09"));

        // Switching active to an already-watched repo keeps all 8 watchers intact.
        let before = pool.watched_keys();
        let errors = pool.reconcile(&[entries[3].clone()], &pinned);
        assert!(errors.is_empty());
        assert_eq!(pool.len(), MAX_WATCHERS);
        assert!(pool.contains("repo-03"));
        assert!(pool.contains("repo-07"));
        assert!(!pool.contains("repo-10"));
        assert_ne!(before, pool.watched_keys());

        pool.clear();
        assert!(pool.is_empty());
    }
}
