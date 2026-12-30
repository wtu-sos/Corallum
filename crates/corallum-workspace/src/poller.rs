//! Lightweight background status probing and staggered polling scheduler for
//! inactive, unpinned Workspace repositories.

use std::collections::{HashMap, VecDeque};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::Sender;
use std::sync::{Arc, Condvar, Mutex};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant, SystemTime};

use chrono::Utc;
use corallum_core::{CliRunner, GixHandleCache, detect_operation_state, status};

use crate::RepoBadgeSummary;

/// Default maximum simultaneous background probe tasks.
pub const DEFAULT_MAX_CONCURRENCY: usize = 2;
/// Default interval between poll sweeps.
pub const DEFAULT_POLL_INTERVAL: Duration = Duration::from_secs(15);
/// Default fallback interval forcing a full `git status` even when metadata
/// mtimes appear unchanged (catches pure unstaged/untracked working-tree edits).
pub const DEFAULT_FULL_REFRESH_INTERVAL: Duration = Duration::from_secs(120);

/// Metadata fingerprint of key Git admin files used to skip redundant `git
/// status` spawns when nothing changed.
#[derive(Debug, Clone, PartialEq, Eq)]
struct FileStamp {
    exists: bool,
    len: u64,
    modified: Option<SystemTime>,
}

impl FileStamp {
    fn of(path: &Path) -> Self {
        match std::fs::metadata(path) {
            Ok(meta) => Self {
                exists: true,
                len: meta.len(),
                modified: meta.modified().ok(),
            },
            Err(_) => Self {
                exists: false,
                len: 0,
                modified: None,
            },
        }
    }
}

/// Snapshot of `.git` metadata timestamps for cheap change detection.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RepoMetaFingerprint {
    stamps: Vec<FileStamp>,
}

impl RepoMetaFingerprint {
    /// Compute the metadata fingerprint for `git_dir` / `common_dir`.
    pub fn compute(git_dir: &Path, common_dir: &Path) -> Self {
        let paths = [
            git_dir.join("HEAD"),
            git_dir.join("index"),
            common_dir.join("packed-refs"),
            common_dir.join("logs").join("refs").join("stash"),
            common_dir.join("refs").join("stash"),
            git_dir.join("MERGE_HEAD"),
            git_dir.join("REBASE_HEAD"),
            git_dir.join("rebase-merge"),
            git_dir.join("rebase-apply"),
            git_dir.join("CHERRY_PICK_HEAD"),
            git_dir.join("REVERT_HEAD"),
            git_dir.join("BISECT_LOG"),
        ];
        Self {
            stamps: paths.iter().map(|p| FileStamp::of(p)).collect(),
        }
    }
}

/// Count stash entries without spawning `git stash list`.
///
/// Falls back to `1` when `refs/stash` exists without a reflog file (e.g.
/// when `core.logAllRefUpdates = false`).
pub fn count_stashes_fast(common_dir: &Path) -> usize {
    let stash_log = common_dir.join("logs").join("refs").join("stash");
    if let Ok(text) = std::fs::read_to_string(&stash_log) {
        let count = text.lines().filter(|line| !line.trim().is_empty()).count();
        if count > 0 {
            return count;
        }
    }
    if common_dir.join("refs").join("stash").is_file() {
        1
    } else {
        0
    }
}

/// Compute a fresh [`RepoBadgeSummary`] for `repo_path` using a single read-only
/// `git status` invocation (`--no-optional-locks`) plus lightweight filesystem
/// checks for operation state and stash count.
pub fn probe_repo_badge(
    runner: &CliRunner,
    gix_cache: &GixHandleCache,
    repo_key: &str,
    repo_path: &Path,
) -> Result<(RepoBadgeSummary, RepoMetaFingerprint), String> {
    let (summary, fingerprint, _, _) =
        probe_repo_badge_with_dirs(runner, gix_cache, repo_key, repo_path)?;
    Ok((summary, fingerprint))
}

fn probe_repo_badge_with_dirs(
    runner: &CliRunner,
    gix_cache: &GixHandleCache,
    repo_key: &str,
    repo_path: &Path,
) -> Result<(RepoBadgeSummary, RepoMetaFingerprint, PathBuf, PathBuf), String> {
    let gix = gix_cache
        .get_or_open(repo_key, repo_path)
        .map_err(|err| err.to_string())?;
    let git_dir = gix.git_dir().to_path_buf();
    let common_dir = gix.common_dir().to_path_buf();
    let fingerprint = RepoMetaFingerprint::compute(&git_dir, &common_dir);

    let wt = status::status_fast_normal(runner, repo_path).map_err(|err| err.to_string())?;
    let op = detect_operation_state(&git_dir);
    let stash_count = count_stashes_fast(&common_dir);

    let summary = RepoBadgeSummary {
        branch: wt.branch.branch.or_else(|| {
            wt.branch
                .oid
                .as_deref()
                .map(|oid| oid[..oid.len().min(7)].to_string())
        }),
        dirty_count: wt.unstaged.len() + wt.untracked.len(),
        staged_count: wt.staged.len(),
        ahead: wt.branch.ahead,
        behind: wt.branch.behind,
        stash_count,
        in_progress: op.map(|info| info.state),
        has_conflicts: !wt.conflicted.is_empty(),
        last_checked_at: Some(Utc::now()),
    };
    Ok((summary, fingerprint, git_dir, common_dir))
}

/// Target repository entry tracked by [`PollingScheduler`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PollTarget {
    /// Lookup key.
    pub repo_key: String,
    /// Repository directory path.
    pub repo_path: PathBuf,
}

/// Badge update emitted by [`PollingScheduler`].
#[derive(Debug, Clone)]
pub struct BadgeUpdateEvent {
    /// Lookup key.
    pub repo_key: String,
    /// Updated badge summary.
    pub summary: RepoBadgeSummary,
}

/// Configuration knobs for [`PollingScheduler`].
#[derive(Debug, Clone)]
pub struct PollerConfig {
    /// Maximum concurrent background probes.
    pub max_concurrency: usize,
    /// Interval between sweep passes.
    pub poll_interval: Duration,
    /// Maximum age before forcing a full `git status` even if mtimes match.
    pub full_refresh_interval: Duration,
}

impl Default for PollerConfig {
    fn default() -> Self {
        Self {
            max_concurrency: DEFAULT_MAX_CONCURRENCY,
            poll_interval: DEFAULT_POLL_INTERVAL,
            full_refresh_interval: DEFAULT_FULL_REFRESH_INTERVAL,
        }
    }
}

struct CachedProbe {
    git_dir: PathBuf,
    common_dir: PathBuf,
    fingerprint: RepoMetaFingerprint,
    last_full_probe: Instant,
}

struct SharedState {
    targets: Vec<PollTarget>,
    cache: HashMap<String, CachedProbe>,
    stop: bool,
    wake: bool,
}

/// Staggered background poller for inactive, unpinned repositories.
pub struct PollingScheduler {
    shared: Arc<(Mutex<SharedState>, Condvar)>,
    stopped: Arc<AtomicBool>,
    handle: Option<JoinHandle<()>>,
}

impl PollingScheduler {
    /// Start the polling scheduler. Updates are sent over `tx`.
    pub fn start(
        runner: Arc<CliRunner>,
        gix_cache: Arc<GixHandleCache>,
        config: PollerConfig,
        tx: Sender<BadgeUpdateEvent>,
    ) -> Self {
        let max_concurrency = config.max_concurrency.max(1);
        let shared = Arc::new((
            Mutex::new(SharedState {
                targets: Vec::new(),
                cache: HashMap::new(),
                stop: false,
                wake: false,
            }),
            Condvar::new(),
        ));
        let stopped = Arc::new(AtomicBool::new(false));
        let thread_shared = Arc::clone(&shared);
        let thread_stopped = Arc::clone(&stopped);
        let handle = thread::spawn(move || {
            coordinator_loop(
                thread_shared,
                thread_stopped,
                runner,
                gix_cache,
                max_concurrency,
                config.poll_interval,
                config.full_refresh_interval,
                tx,
            );
        });
        Self {
            shared,
            stopped,
            handle: Some(handle),
        }
    }

    /// Replace the list of inactive repositories to poll and wake the scheduler.
    pub fn set_targets(&self, targets: Vec<PollTarget>) {
        let (lock, cv) = &*self.shared;
        let mut state = lock.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
        let active_keys: Vec<String> = targets.iter().map(|t| t.repo_key.clone()).collect();
        state.cache.retain(|k, _| active_keys.contains(k));
        state.targets = targets;
        state.wake = true;
        cv.notify_all();
    }

    /// Request an immediate sweep pass.
    pub fn trigger_now(&self) {
        let (lock, cv) = &*self.shared;
        let mut state = lock.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
        state.wake = true;
        cv.notify_all();
    }

    /// Stop the scheduler cleanly and wait for the coordinator thread to exit.
    pub fn stop(&mut self) {
        self.stopped.store(true, Ordering::SeqCst);
        let (lock, cv) = &*self.shared;
        {
            let mut state = lock.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
            state.stop = true;
            cv.notify_all();
        }
        if let Some(handle) = self.handle.take() {
            let _ = handle.join();
        }
    }
}

impl Drop for PollingScheduler {
    fn drop(&mut self) {
        self.stop();
    }
}

#[allow(clippy::too_many_arguments)]
fn coordinator_loop(
    shared: Arc<(Mutex<SharedState>, Condvar)>,
    stopped: Arc<AtomicBool>,
    runner: Arc<CliRunner>,
    gix_cache: Arc<GixHandleCache>,
    max_concurrency: usize,
    poll_interval: Duration,
    full_refresh_interval: Duration,
    tx: Sender<BadgeUpdateEvent>,
) {
    let (lock, cv) = &*shared;
    loop {
        let targets: Vec<PollTarget> = {
            let mut state = lock.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
            if state.stop {
                break;
            }
            if !state.wake {
                let (next_state, _) = cv
                    .wait_timeout(state, poll_interval)
                    .unwrap_or_else(|poisoned| poisoned.into_inner());
                state = next_state;
                if state.stop {
                    break;
                }
            }
            state.wake = false;
            state.targets.clone()
        };

        if targets.is_empty() {
            continue;
        }

        // Filter targets via metadata mtime pre-check before spawning workers.
        let now = Instant::now();
        let mut to_probe: VecDeque<PollTarget> = VecDeque::new();
        for target in targets {
            if stopped.load(Ordering::SeqCst) {
                return;
            }
            if !target.repo_path.is_dir() {
                continue;
            }
            // Snapshot cached metadata dirs & fingerprint under the lock, then
            // do filesystem stat checks outside the lock without touching
            // `gix_cache` (so polled repos cannot evict active repo handles).
            let cached_snapshot = {
                let state = lock.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
                state
                    .cache
                    .get(&target.repo_key)
                    .filter(|cached| {
                        now.saturating_duration_since(cached.last_full_probe)
                            < full_refresh_interval
                    })
                    .map(|cached| {
                        (
                            cached.git_dir.clone(),
                            cached.common_dir.clone(),
                            cached.fingerprint.clone(),
                        )
                    })
            };
            let skip = cached_snapshot.is_some_and(|(git_dir, common_dir, prev_fp)| {
                RepoMetaFingerprint::compute(&git_dir, &common_dir) == prev_fp
            });
            if !skip {
                to_probe.push_back(target);
            }
        }

        if to_probe.is_empty() {
            continue;
        }

        let queue = Arc::new(Mutex::new(to_probe));
        let worker_count = max_concurrency.min(queue.lock().unwrap().len());
        let mut workers = Vec::with_capacity(worker_count);
        for _ in 0..worker_count {
            let queue = Arc::clone(&queue);
            let runner = Arc::clone(&runner);
            let gix_cache = Arc::clone(&gix_cache);
            let shared = Arc::clone(&shared);
            let stopped = Arc::clone(&stopped);
            let tx = tx.clone();
            workers.push(thread::spawn(move || {
                loop {
                    if stopped.load(Ordering::SeqCst) {
                        break;
                    }
                    let next = queue
                        .lock()
                        .unwrap_or_else(|poisoned| poisoned.into_inner())
                        .pop_front();
                    let Some(target) = next else {
                        break;
                    };
                    if let Ok((summary, fingerprint, git_dir, common_dir)) =
                        probe_repo_badge_with_dirs(
                            &runner,
                            &gix_cache,
                            &target.repo_key,
                            &target.repo_path,
                        )
                    {
                        {
                            let (lock, _) = &*shared;
                            let mut state =
                                lock.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
                            state.cache.insert(
                                target.repo_key.clone(),
                                CachedProbe {
                                    git_dir,
                                    common_dir,
                                    fingerprint,
                                    last_full_probe: Instant::now(),
                                },
                            );
                        }
                        let _ = tx.send(BadgeUpdateEvent {
                            repo_key: target.repo_key,
                            summary,
                        });
                    }
                }
            }));
        }
        for worker in workers {
            let _ = worker.join();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::process::Command;
    use std::sync::mpsc;

    fn init_repo() -> tempfile::TempDir {
        let dir = tempfile::tempdir().expect("temp dir");
        let run = |args: &[&str]| {
            let ok = Command::new("git")
                .args(args)
                .current_dir(dir.path())
                .env("GIT_TERMINAL_PROMPT", "0")
                .status()
                .expect("git")
                .success();
            assert!(ok, "git {args:?} failed");
        };
        run(&["init", "-b", "main"]);
        run(&["config", "user.name", "Poll Test"]);
        run(&["config", "user.email", "poll@example.com"]);
        run(&["config", "commit.gpgsign", "false"]);
        std::fs::write(dir.path().join("a.txt"), "hello\n").unwrap();
        run(&["add", "-A"]);
        run(&["commit", "-m", "init"]);
        dir
    }

    #[test]
    fn poller_skips_unchanged_metadata_and_detects_external_changes() {
        let repo_a = init_repo();
        let repo_b = init_repo();
        let platform = corallum_platform::default_platform();
        let runner = Arc::new(CliRunner::new(platform));
        let gix_cache = Arc::new(GixHandleCache::new(12));
        let (tx, rx) = mpsc::channel();

        let mut scheduler = PollingScheduler::start(
            Arc::clone(&runner),
            Arc::clone(&gix_cache),
            PollerConfig {
                max_concurrency: 2,
                poll_interval: Duration::from_secs(60),
                full_refresh_interval: Duration::from_secs(120),
            },
            tx,
        );
        scheduler.set_targets(vec![
            PollTarget {
                repo_key: "a".to_string(),
                repo_path: repo_a.path().to_path_buf(),
            },
            PollTarget {
                repo_key: "b".to_string(),
                repo_path: repo_b.path().to_path_buf(),
            },
        ]);

        // Initial sweep probes both repositories.
        let mut initial = HashMap::new();
        for _ in 0..2 {
            let ev = rx
                .recv_timeout(Duration::from_secs(5))
                .expect("initial badge");
            initial.insert(ev.repo_key, ev.summary);
        }
        assert_eq!(initial["a"].branch.as_deref(), Some("main"));
        assert_eq!(initial["a"].dirty_count, 0);
        let records_after_first = runner.records().len();
        assert_eq!(records_after_first, 2);

        // Next sweep without any metadata changes must skip spawning git status.
        scheduler.trigger_now();
        thread::sleep(Duration::from_millis(250));
        assert!(rx.try_recv().is_err(), "unchanged repos should be skipped");
        assert_eq!(runner.records().len(), records_after_first);

        // Stage a file in repo_a -> updates `.git/index` mtime/size -> triggers probe.
        std::fs::write(repo_a.path().join("b.txt"), "new\n").unwrap();
        let ok = Command::new("git")
            .args(["add", "b.txt"])
            .current_dir(repo_a.path())
            .status()
            .expect("git add")
            .success();
        assert!(ok);
        scheduler.trigger_now();

        let ev = rx
            .recv_timeout(Duration::from_secs(5))
            .expect("updated badge for repo a");
        assert_eq!(ev.repo_key, "a");
        assert_eq!(ev.summary.staged_count, 1);

        scheduler.stop();
    }

    #[test]
    fn count_stashes_fast_handles_missing_and_present_stash_ref() {
        let dir = tempfile::tempdir().expect("common dir");
        assert_eq!(count_stashes_fast(dir.path()), 0);
        std::fs::create_dir_all(dir.path().join("refs")).unwrap();
        std::fs::write(dir.path().join("refs/stash"), "deadbeef\n").unwrap();
        assert_eq!(count_stashes_fast(dir.path()), 1);
        std::fs::create_dir_all(dir.path().join("logs/refs")).unwrap();
        std::fs::write(
            dir.path().join("logs/refs/stash"),
            "000 111 a\n111 222 b\n222 333 c\n",
        )
        .unwrap();
        assert_eq!(count_stashes_fast(dir.path()), 3);
    }
}
