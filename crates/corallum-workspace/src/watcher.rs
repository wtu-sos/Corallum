//! Dual-channel filesystem watcher for the focused repository.
//!
//! * **Git metadata channel** — watches the resolved `gitdir` (and the common
//!   dir of linked worktrees) with a short debounce (~100ms), ignoring
//!   `*.lock`, `objects/` and `logs/`.
//! * **Working tree channel** — watches the worktree recursively with a longer
//!   debounce (~500ms) and pre-filters noisy build/artifact directories before
//!   debouncing.

use std::path::{Component, Path, PathBuf};
use std::sync::Arc;
use std::sync::mpsc::{self, Receiver, RecvTimeoutError, Sender};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};

use corallum_core::GixRepo;
use notify::{Event, RecommendedWatcher, RecursiveMode, Watcher};

use crate::refresh::RefreshScope;

/// Debounce window for Git metadata events.
pub const METADATA_DEBOUNCE: Duration = Duration::from_millis(100);
/// Debounce window for working tree events.
pub const WORKTREE_DEBOUNCE: Duration = Duration::from_millis(500);

/// Top-level worktree directories ignored by the working tree channel.
pub const IGNORED_WORKTREE_DIRS: &[&str] = &[
    ".git",
    "target",
    "node_modules",
    "Binaries",
    "Intermediate",
    "Saved",
    "DerivedDataCache",
    "dist",
    "build",
    ".idea",
    ".vs",
];

/// Which channel produced a watcher event.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum WatchChannel {
    /// Git metadata (`.git` / worktree gitdir) changes.
    GitMetadata,
    /// Working tree file changes.
    WorkTree,
}

/// A debounced notification emitted by [`RepoWatcher`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct WatchEvent {
    /// Domains that should be refreshed.
    pub scope: RefreshScope,
    /// Channel that produced the event.
    pub channel: WatchChannel,
}

/// Errors produced when starting a [`RepoWatcher`].
#[derive(Debug, thiserror::Error)]
pub enum WatcherError {
    /// The repository could not be discovered.
    #[error("failed to open repository for watching: {0}")]
    Repository(String),
    /// The OS filesystem watcher failed.
    #[error("filesystem watcher error: {0}")]
    Notify(#[from] notify::Error),
}

enum WatchMessage {
    Event {
        channel: WatchChannel,
        scope: RefreshScope,
    },
    Stop,
}

type WatchCallback = Arc<dyn Fn(WatchEvent) + Send + Sync + 'static>;

/// Active dual-channel watcher for one repository. Dropping it stops watching
/// and joins the debounce thread.
pub struct RepoWatcher {
    meta_watcher: Option<RecommendedWatcher>,
    work_watcher: Option<RecommendedWatcher>,
    tx: Sender<WatchMessage>,
    thread: Option<JoinHandle<()>>,
}

impl RepoWatcher {
    /// Start watching the repository containing `repo_path`.
    ///
    /// Works for standard repositories and linked Git worktrees (the real
    /// `gitdir` and common dir are resolved via `GixRepo::discover`).
    pub fn start<F>(repo_path: &Path, on_event: F) -> Result<Self, WatcherError>
    where
        F: Fn(WatchEvent) + Send + Sync + 'static,
    {
        let gix = GixRepo::discover(repo_path)
            .map_err(|err| WatcherError::Repository(err.to_string()))?;
        let git_dir = gix.git_dir().to_path_buf();
        let common_dir = gix.common_dir().to_path_buf();
        let work_dir = gix.work_dir().map(Path::to_path_buf);
        let (tx, rx) = mpsc::channel::<WatchMessage>();

        // Channel 1: Git metadata.
        let meta_tx = tx.clone();
        let meta_git = git_dir.clone();
        let meta_common = common_dir.clone();
        let mut meta_watcher =
            notify::recommended_watcher(move |result: notify::Result<Event>| {
                let message = match result {
                    Ok(event) => {
                        let scope = metadata_event_scope(&event, &meta_git, &meta_common);
                        if !scope.is_empty() {
                            Some(WatchMessage::Event {
                                channel: WatchChannel::GitMetadata,
                                scope,
                            })
                        } else {
                            None
                        }
                    }
                    // Watcher errors (e.g. buffer overflow) fall back to a full refresh.
                    Err(_) => Some(WatchMessage::Event {
                        channel: WatchChannel::GitMetadata,
                        scope: RefreshScope::ALL,
                    }),
                };
                if let Some(message) = message {
                    let _ = meta_tx.send(message);
                }
            })?;
        meta_watcher.watch(&git_dir, RecursiveMode::NonRecursive)?;
        if common_dir != git_dir {
            let _ = meta_watcher.watch(&common_dir, RecursiveMode::NonRecursive);
        }
        let mut refs_dirs = vec![git_dir.join("refs")];
        let common_refs = common_dir.join("refs");
        if !refs_dirs.contains(&common_refs) {
            refs_dirs.push(common_refs);
        }
        for refs_dir in refs_dirs {
            if refs_dir.is_dir() {
                // Some backends refuse overlapping watches; best-effort.
                let _ = meta_watcher.watch(&refs_dir, RecursiveMode::Recursive);
            }
        }

        // Channel 2: Working tree (if this is not a bare repository).
        let work_watcher = if let Some(work_dir) = work_dir {
            let work_tx = tx.clone();
            let work_root = work_dir.clone();
            let mut watcher = notify::recommended_watcher(move |result: notify::Result<Event>| {
                let message = match result {
                    Ok(event) => {
                        if event
                            .paths
                            .iter()
                            .any(|path| worktree_event_relevant(path, &work_root))
                        {
                            Some(WatchMessage::Event {
                                channel: WatchChannel::WorkTree,
                                scope: RefreshScope::STATUS,
                            })
                        } else {
                            None
                        }
                    }
                    Err(_) => Some(WatchMessage::Event {
                        channel: WatchChannel::WorkTree,
                        scope: RefreshScope::STATUS,
                    }),
                };
                if let Some(message) = message {
                    let _ = work_tx.send(message);
                }
            })?;
            watcher.watch(&work_dir, RecursiveMode::Recursive)?;
            Some(watcher)
        } else {
            None
        };

        let callback: WatchCallback = Arc::new(on_event);
        let thread = thread::spawn(move || debounce_loop(rx, callback));
        Ok(Self {
            meta_watcher: Some(meta_watcher),
            work_watcher,
            tx,
            thread: Some(thread),
        })
    }
}

impl Drop for RepoWatcher {
    fn drop(&mut self) {
        self.meta_watcher.take();
        self.work_watcher.take();
        let _ = self.tx.send(WatchMessage::Stop);
        if let Some(handle) = self.thread.take() {
            let _ = handle.join();
        }
    }
}

fn debounce_for(channel: WatchChannel) -> Duration {
    match channel {
        WatchChannel::GitMetadata => METADATA_DEBOUNCE,
        WatchChannel::WorkTree => WORKTREE_DEBOUNCE,
    }
}

fn debounce_loop(rx: Receiver<WatchMessage>, on_event: WatchCallback) {
    let mut meta_pending: Option<(RefreshScope, Instant)> = None;
    let mut work_pending: Option<(RefreshScope, Instant)> = None;

    loop {
        let next_deadline = [meta_pending, work_pending]
            .into_iter()
            .flatten()
            .map(|(_, deadline)| deadline)
            .min();

        let message = match next_deadline {
            Some(deadline) => {
                let timeout = deadline.saturating_duration_since(Instant::now());
                match rx.recv_timeout(timeout) {
                    Ok(message) => Some(message),
                    Err(RecvTimeoutError::Timeout) => None,
                    Err(RecvTimeoutError::Disconnected) => break,
                }
            }
            None => match rx.recv() {
                Ok(message) => Some(message),
                Err(_) => break,
            },
        };

        match message {
            Some(WatchMessage::Event { channel, scope }) => {
                let deadline = Instant::now() + debounce_for(channel);
                let slot = match channel {
                    WatchChannel::GitMetadata => &mut meta_pending,
                    WatchChannel::WorkTree => &mut work_pending,
                };
                let combined = slot.map(|(existing, _)| existing).unwrap_or_default() | scope;
                *slot = Some((combined, deadline));
            }
            Some(WatchMessage::Stop) => break,
            None => {}
        }

        let now = Instant::now();
        if let Some((scope, deadline)) = meta_pending
            && deadline <= now
        {
            meta_pending = None;
            on_event(WatchEvent {
                scope,
                channel: WatchChannel::GitMetadata,
            });
        }
        if let Some((scope, deadline)) = work_pending
            && deadline <= now
        {
            work_pending = None;
            on_event(WatchEvent {
                scope,
                channel: WatchChannel::WorkTree,
            });
        }
    }
}

/// Classify a metadata-channel event into the narrowest [`RefreshScope`]
/// needed (returns [`RefreshScope::NONE`] for irrelevant noise).
fn metadata_event_scope(event: &Event, git_dir: &Path, common_dir: &Path) -> RefreshScope {
    let mut scope = RefreshScope::NONE;
    for path in &event.paths {
        let Some(name) = path.file_name().and_then(|name| name.to_str()) else {
            continue;
        };
        // Lock files are transient noise created by Git itself.
        if name.ends_with(".lock") {
            continue;
        }
        for root in [git_dir, common_dir] {
            let Ok(relative) = path.strip_prefix(root) else {
                continue;
            };
            // On linked worktrees, `common_dir` may contain `..` relative to
            // `git_dir` (e.g. `.git/worktrees/wt/../..`). A strip against
            // `git_dir` would yield leading `..` components; skip and let
            // `common_dir` match cleanly.
            if matches!(relative.components().next(), Some(Component::ParentDir)) {
                continue;
            }
            scope |= scope_for_git_relative(relative);
            break;
        }
    }
    scope
}

fn scope_for_git_relative(relative: &Path) -> RefreshScope {
    let mut components = relative.components();
    let Some(Component::Normal(first)) = components.next() else {
        return RefreshScope::NONE;
    };
    let first_str = first.to_string_lossy();
    match first_str.as_ref() {
        "objects" => RefreshScope::NONE,
        "logs" => {
            // Keep general reflog noise ignored, except stash reflog updates.
            let rest: Vec<_> = components
                .map(|c| c.as_os_str().to_string_lossy())
                .collect();
            if rest.len() == 2 && rest[0] == "refs" && rest[1] == "stash" {
                RefreshScope::STASH
            } else {
                RefreshScope::NONE
            }
        }
        "index" => RefreshScope::STATUS,
        "HEAD" | "packed-refs" => RefreshScope::STATUS | RefreshScope::REFS | RefreshScope::GRAPH,
        "refs" => match components.next() {
            Some(Component::Normal(sub)) if sub == "stash" => RefreshScope::STASH,
            Some(Component::Normal(sub)) if sub == "tags" => {
                RefreshScope::REFS | RefreshScope::GRAPH
            }
            _ => RefreshScope::STATUS | RefreshScope::REFS | RefreshScope::GRAPH,
        },
        "MERGE_HEAD"
        | "REBASE_HEAD"
        | "rebase-merge"
        | "rebase-apply"
        | "CHERRY_PICK_HEAD"
        | "REVERT_HEAD"
        | "BISECT_LOG"
        | "BISECT_START"
        | "BISECT_NAMES"
        | "BISECT_EXPECTED_REV" => RefreshScope::STATUS | RefreshScope::OPERATION_STATE,
        "COMMIT_EDITMSG" | "ORIG_HEAD" | "FETCH_HEAD" | "config" | "description" | "hooks"
        | "info" | "rr-cache" => RefreshScope::NONE,
        _ => RefreshScope::STATUS,
    }
}

/// Returns `true` when a metadata-channel event targets relevant Git state.
#[cfg(test)]
fn metadata_event_relevant(event: &Event, git_dir: &Path, common_dir: &Path) -> bool {
    !metadata_event_scope(event, git_dir, common_dir).is_empty()
}

/// Returns `true` when a worktree-channel event touches a non-ignored path.
fn worktree_event_relevant(path: &Path, work_root: &Path) -> bool {
    let Some(relative) = strip_root_prefix(path, work_root) else {
        return false;
    };
    let components: Vec<Component<'_>> = relative.components().collect();
    let Some(Component::Normal(first)) = components.first() else {
        return false;
    };
    let first_str = first.to_string_lossy();
    if IGNORED_WORKTREE_DIRS
        .iter()
        .any(|ignored| ignored.eq_ignore_ascii_case(&first_str))
    {
        return false;
    }
    if components
        .iter()
        .any(|component| component.as_os_str() == ".git")
    {
        return false;
    }
    true
}

/// Strip `root` from `path`, with an ASCII case-insensitive fallback for
/// Windows paths reported with different casing.
fn strip_root_prefix(path: &Path, root: &Path) -> Option<PathBuf> {
    if let Ok(relative) = path.strip_prefix(root) {
        return Some(relative.to_path_buf());
    }
    let path_str = path.to_string_lossy();
    let root_str = root.to_string_lossy();
    if !path_str.is_ascii() || !root_str.is_ascii() {
        return None;
    }
    let root_trimmed = root_str.trim_end_matches(['\\', '/']);
    let path_lower = path_str.to_ascii_lowercase();
    let root_lower = root_trimmed.to_ascii_lowercase();
    if !path_lower.starts_with(&root_lower) {
        return None;
    }
    let rest = &path_str[root_trimmed.len()..];
    let rest = rest.trim_start_matches(['\\', '/']);
    if rest.is_empty() {
        return None;
    }
    Some(PathBuf::from(rest))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::process::Command;

    struct TempGitRepo {
        dir: tempfile::TempDir,
    }

    impl TempGitRepo {
        fn new() -> Self {
            let dir = tempfile::tempdir().expect("temp dir");
            let repo = Self { dir };
            repo.git(repo_path(&repo), &["init", "-b", "main"]);
            repo.git(repo_path(&repo), &["config", "user.name", "Watcher Test"]);
            repo.git(
                repo_path(&repo),
                &["config", "user.email", "watch@example.com"],
            );
            repo.git(repo_path(&repo), &["config", "commit.gpgsign", "false"]);
            std::fs::write(repo.path().join("initial.txt"), "hello\n").unwrap();
            repo.git(repo_path(&repo), &["add", "-A"]);
            repo.git(repo_path(&repo), &["commit", "-m", "initial commit"]);
            repo
        }

        fn path(&self) -> &Path {
            self.dir.path()
        }

        fn git(&self, dir: &Path, args: &[&str]) {
            let output = Command::new("git")
                .args(args)
                .current_dir(dir)
                .env("GIT_TERMINAL_PROMPT", "0")
                .output()
                .expect("spawn git");
            assert!(
                output.status.success(),
                "git {args:?} failed: {}",
                String::from_utf8_lossy(&output.stderr)
            );
        }
    }

    fn repo_path(repo: &TempGitRepo) -> &Path {
        repo.path()
    }

    fn drain(rx: &Receiver<WatchEvent>) {
        while rx.try_recv().is_ok() {}
    }

    #[test]
    fn filters_metadata_and_worktree_paths() {
        #[cfg(windows)]
        let base = Path::new(r"D:\work\repo");
        #[cfg(not(windows))]
        let base = Path::new("/work/repo");
        #[cfg(windows)]
        let other_root = Path::new(r"D:\other\repo");
        #[cfg(not(windows))]
        let other_root = Path::new("/other/repo");

        let git_dir = base.join(".git");
        let common = git_dir.as_path();

        let event_for = |path: PathBuf| Event {
            kind: notify::EventKind::Any,
            paths: vec![path],
            attrs: Default::default(),
        };

        assert!(metadata_event_relevant(
            &event_for(git_dir.join("HEAD")),
            &git_dir,
            common
        ));
        assert!(metadata_event_relevant(
            &event_for(git_dir.join("refs").join("heads").join("main")),
            &git_dir,
            common
        ));
        assert!(!metadata_event_relevant(
            &event_for(git_dir.join("index.lock")),
            &git_dir,
            common
        ));
        assert!(!metadata_event_relevant(
            &event_for(git_dir.join("objects").join("ab").join("cdef")),
            &git_dir,
            common
        ));
        assert!(!metadata_event_relevant(
            &event_for(git_dir.join("logs").join("HEAD")),
            &git_dir,
            common
        ));
        assert_eq!(
            metadata_event_scope(&event_for(git_dir.join("index")), &git_dir, common),
            RefreshScope::STATUS
        );
        assert_eq!(
            metadata_event_scope(
                &event_for(git_dir.join("refs").join("tags").join("v1.0")),
                &git_dir,
                common
            ),
            RefreshScope::REFS | RefreshScope::GRAPH
        );
        assert_eq!(
            metadata_event_scope(
                &event_for(git_dir.join("refs").join("stash")),
                &git_dir,
                common
            ),
            RefreshScope::STASH
        );
        assert_eq!(
            metadata_event_scope(&event_for(git_dir.join("MERGE_HEAD")), &git_dir, common),
            RefreshScope::STATUS | RefreshScope::OPERATION_STATE
        );
        assert_eq!(
            metadata_event_scope(&event_for(git_dir.join("COMMIT_EDITMSG")), &git_dir, common),
            RefreshScope::NONE
        );
        assert_eq!(
            metadata_event_scope(&event_for(git_dir.join("config")), &git_dir, common),
            RefreshScope::NONE
        );
        // Linked worktree where common_dir has `../..` relative to git_dir.
        let wt_git = git_dir.join("worktrees").join("wt");
        let wt_common = wt_git.join("..").join("..");
        assert_eq!(
            metadata_event_scope(
                &event_for(wt_common.join("refs").join("heads").join("wt-branch")),
                &wt_git,
                &wt_common
            ),
            RefreshScope::STATUS | RefreshScope::REFS | RefreshScope::GRAPH
        );
        assert_eq!(
            metadata_event_scope(
                &event_for(wt_common.join("objects").join("ab").join("cdef")),
                &wt_git,
                &wt_common
            ),
            RefreshScope::NONE
        );

        assert!(worktree_event_relevant(
            &base.join("src").join("main.rs"),
            base
        ));
        assert!(worktree_event_relevant(
            &base.join("src").join("target").join("keep.txt"),
            base
        ));
        assert!(!worktree_event_relevant(
            &base.join("target").join("debug").join("app.exe"),
            base
        ));
        assert!(!worktree_event_relevant(
            &base.join("node_modules").join("pkg").join("index.js"),
            base
        ));
        assert!(!worktree_event_relevant(
            &base.join("Binaries").join("game.exe"),
            base
        ));
        assert!(!worktree_event_relevant(&git_dir.join("index"), base));
        assert!(!worktree_event_relevant(
            &base.join("sub").join(".git").join("config"),
            base
        ));
        assert!(!worktree_event_relevant(&other_root.join("file.txt"), base));
    }

    #[test]
    fn metadata_channel_reacts_to_external_commit_promptly() {
        let repo = TempGitRepo::new();
        let (tx, rx) = mpsc::channel();
        let _watcher = RepoWatcher::start(repo.path(), move |event| {
            let _ = tx.send(event);
        })
        .expect("start watcher");
        thread::sleep(Duration::from_millis(300));
        drain(&rx);

        let started = Instant::now();
        repo.git(
            repo.path(),
            &["commit", "--allow-empty", "-m", "external commit"],
        );

        let event = rx
            .recv_timeout(Duration::from_secs(3))
            .expect("metadata event after external commit");
        let elapsed = started.elapsed();
        assert_eq!(event.channel, WatchChannel::GitMetadata);
        assert!(event.scope.contains(RefreshScope::REFS));
        assert!(event.scope.contains(RefreshScope::GRAPH));
        assert!(
            elapsed < Duration::from_secs(2),
            "metadata event should arrive promptly, took {elapsed:?}"
        );
    }

    #[test]
    fn worktree_channel_ignores_build_dirs_and_reports_real_changes() {
        let repo = TempGitRepo::new();
        std::fs::create_dir_all(repo.path().join("target")).unwrap();
        std::fs::create_dir_all(repo.path().join("node_modules/pkg")).unwrap();
        std::fs::create_dir_all(repo.path().join("Binaries")).unwrap();

        let (tx, rx) = mpsc::channel();
        let _watcher = RepoWatcher::start(repo.path(), move |event| {
            let _ = tx.send(event);
        })
        .expect("start watcher");
        thread::sleep(Duration::from_millis(300));
        drain(&rx);

        for index in 0..5 {
            std::fs::write(
                repo.path().join("target/artifact.txt"),
                format!("artifact {index}"),
            )
            .unwrap();
            std::fs::write(
                repo.path().join("node_modules/pkg/index.js"),
                format!("module {index}"),
            )
            .unwrap();
            std::fs::write(
                repo.path().join("Binaries/game.bin"),
                format!("binary {index}"),
            )
            .unwrap();
            thread::sleep(Duration::from_millis(30));
        }

        match rx.recv_timeout(Duration::from_millis(900)) {
            Err(RecvTimeoutError::Timeout) => {}
            Ok(event) => panic!("ignored build directories produced an event: {event:?}"),
            Err(other) => panic!("unexpected channel state: {other:?}"),
        }

        std::fs::write(repo.path().join("real-change.txt"), "hello\n").unwrap();
        let event = rx
            .recv_timeout(Duration::from_secs(3))
            .expect("worktree event for real change");
        assert_eq!(event.channel, WatchChannel::WorkTree);
        assert!(event.scope.contains(RefreshScope::STATUS));
    }

    #[test]
    fn linked_worktree_metadata_is_watched_via_resolved_gitdir() {
        let repo = TempGitRepo::new();
        let wt_parent = tempfile::tempdir().expect("worktree parent");
        let wt_path = wt_parent.path().join("linked-wt");
        let wt_str = wt_path.to_str().expect("UTF-8 worktree path");
        repo.git(repo.path(), &["worktree", "add", "-b", "wt-branch", wt_str]);

        let (tx, rx) = mpsc::channel();
        let _watcher = RepoWatcher::start(&wt_path, move |event| {
            let _ = tx.send(event);
        })
        .expect("start watcher on linked worktree");
        thread::sleep(Duration::from_millis(300));
        drain(&rx);

        std::fs::write(wt_path.join("wt-file.txt"), "worktree\n").unwrap();
        repo.git(&wt_path, &["add", "-A"]);
        repo.git(&wt_path, &["commit", "-m", "worktree commit"]);

        let deadline = Instant::now() + Duration::from_secs(3);
        let mut saw_metadata_refs = false;
        while Instant::now() < deadline {
            match rx.recv_timeout(Duration::from_millis(250)) {
                Ok(event)
                    if event.channel == WatchChannel::GitMetadata
                        && event.scope.contains(RefreshScope::REFS) =>
                {
                    saw_metadata_refs = true;
                    break;
                }
                Ok(_) => {}
                Err(_) => {}
            }
        }
        assert!(
            saw_metadata_refs,
            "expected a GitMetadata event with REFS scope after committing in the linked worktree"
        );
    }
}
