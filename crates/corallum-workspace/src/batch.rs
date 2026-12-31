//! Bounded-concurrency batch Fetch All / Pull All operations across a
//! Workspace with cooperative cancellation and per-repository outcome reports.

use std::collections::VecDeque;
use std::path::PathBuf;
use std::sync::mpsc::Sender;
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::Instant;

use corallum_core::cli::{CancellationToken, CliRunner};
use corallum_core::ops;

/// Default maximum simultaneous batch remote operations.
pub const DEFAULT_BATCH_CONCURRENCY: usize = 4;

/// Target repository for a batch operation.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BatchTarget {
    /// Local repository root path.
    pub repo_path: PathBuf,
    /// Human-readable display name.
    pub display_name: String,
}

/// Result of running a batch operation against one repository.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BatchRepoResult {
    /// Repository root path.
    pub repo_path: PathBuf,
    /// Human-readable display name.
    pub display_name: String,
    /// Whether the operation succeeded.
    pub ok: bool,
    /// Elapsed wall-clock milliseconds.
    pub duration_ms: u64,
    /// Error text when `ok == false`.
    pub error: Option<String>,
}

/// Aggregated report returned after a batch Fetch / Pull finishes.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct BatchReport {
    /// Individual results in completion order.
    pub results: Vec<BatchRepoResult>,
}

impl BatchReport {
    /// Number of repositories that succeeded.
    pub fn succeeded_count(&self) -> usize {
        self.results.iter().filter(|r| r.ok).count()
    }

    /// Number of repositories that failed.
    pub fn failed_count(&self) -> usize {
        self.results.iter().filter(|r| !r.ok).count()
    }

    /// Failed targets ready to be passed straight back for one-click retry.
    pub fn failed_targets(&self) -> Vec<BatchTarget> {
        self.results
            .iter()
            .filter(|r| !r.ok)
            .map(|r| BatchTarget {
                repo_path: r.repo_path.clone(),
                display_name: r.display_name.clone(),
            })
            .collect()
    }
}

/// Execute `git fetch` across `targets` with bounded concurrency.
pub fn batch_fetch_all(
    runner: Arc<CliRunner>,
    targets: &[BatchTarget],
    max_concurrency: usize,
    token: Option<CancellationToken>,
    progress_tx: Option<Sender<BatchRepoResult>>,
) -> BatchReport {
    run_batch(
        targets,
        max_concurrency,
        token,
        progress_tx,
        move |target, tok| {
            ops::fetch(&runner, &target.repo_path, None, tok.as_ref(), |_| {})
                .map_err(|err| err.to_string())
        },
    )
}

/// Execute `git pull` across `targets` with bounded concurrency.
pub fn batch_pull_all(
    runner: Arc<CliRunner>,
    targets: &[BatchTarget],
    ff_only: bool,
    autostash: bool,
    max_concurrency: usize,
    token: Option<CancellationToken>,
    progress_tx: Option<Sender<BatchRepoResult>>,
) -> BatchReport {
    run_batch(
        targets,
        max_concurrency,
        token,
        progress_tx,
        move |target, tok| {
            if ff_only {
                let args = ops::build_pull_args(None, autostash, true);
                let req = corallum_core::cli::CliRequest::write(target.repo_path.clone(), args);
                runner
                    .run_cancellable(req, tok.as_ref())
                    .map(|_| ())
                    .map_err(|err| err.to_string())
            } else {
                ops::pull_with_options(
                    &runner,
                    &target.repo_path,
                    None,
                    autostash,
                    tok.as_ref(),
                    |_| {},
                )
                .map_err(|err| err.to_string())
            }
        },
    )
}

fn run_batch<F>(
    targets: &[BatchTarget],
    max_concurrency: usize,
    token: Option<CancellationToken>,
    progress_tx: Option<Sender<BatchRepoResult>>,
    op: F,
) -> BatchReport
where
    F: Fn(&BatchTarget, Option<CancellationToken>) -> Result<(), String> + Send + Sync + 'static,
{
    let valid: VecDeque<BatchTarget> = targets
        .iter()
        .filter(|t| t.repo_path.is_dir())
        .cloned()
        .collect();
    if valid.is_empty() {
        return BatchReport::default();
    }

    let worker_count = max_concurrency.max(1).min(valid.len());
    let queue = Arc::new(Mutex::new(valid));
    let results = Arc::new(Mutex::new(Vec::with_capacity(targets.len())));
    let op = Arc::new(op);

    let mut handles = Vec::with_capacity(worker_count);
    for _ in 0..worker_count {
        let queue = Arc::clone(&queue);
        let results = Arc::clone(&results);
        let op = Arc::clone(&op);
        let token = token.clone();
        let tx = progress_tx.clone();
        handles.push(thread::spawn(move || {
            loop {
                if token.as_ref().is_some_and(CancellationToken::is_cancelled) {
                    break;
                }
                let next = queue
                    .lock()
                    .unwrap_or_else(|poisoned| poisoned.into_inner())
                    .pop_front();
                let Some(target) = next else {
                    break;
                };
                let started = Instant::now();
                let outcome = op(&target, token.clone());
                let entry = BatchRepoResult {
                    repo_path: target.repo_path,
                    display_name: target.display_name,
                    ok: outcome.is_ok(),
                    duration_ms: started.elapsed().as_millis() as u64,
                    error: outcome.err(),
                };
                if let Some(sender) = &tx {
                    let _ = sender.send(entry.clone());
                }
                results
                    .lock()
                    .unwrap_or_else(|poisoned| poisoned.into_inner())
                    .push(entry);
            }
        }));
    }
    for handle in handles {
        let _ = handle.join();
    }
    let collected = Arc::try_unwrap(results)
        .ok()
        .and_then(|mutex| mutex.into_inner().ok())
        .unwrap_or_default();
    BatchReport { results: collected }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::process::Command;

    fn make_repo_with_remote(bare: &std::path::Path) -> tempfile::TempDir {
        let dir = tempfile::tempdir().expect("temp repo");
        let run = |args: &[&str]| {
            let ok = Command::new("git")
                .args(args)
                .current_dir(dir.path())
                .status()
                .expect("git")
                .success();
            assert!(ok, "git {args:?} failed");
        };
        run(&["init", "-b", "main"]);
        run(&["config", "user.name", "Batch"]);
        run(&["config", "user.email", "batch@example.com"]);
        run(&["config", "commit.gpgsign", "false"]);
        std::fs::write(dir.path().join("a.txt"), "hi\n").unwrap();
        run(&["add", "-A"]);
        run(&["commit", "-m", "init"]);
        let url = bare.to_string_lossy().replace('\\', "/");
        run(&["remote", "add", "origin", &url]);
        run(&["push", "-u", "origin", "main"]);
        dir
    }

    #[test]
    fn batch_fetch_all_isolates_failures_and_reports_retry_targets() {
        let bare1 = tempfile::tempdir().expect("bare1");
        let bare2 = tempfile::tempdir().expect("bare2");
        for bare in [&bare1, &bare2] {
            assert!(
                Command::new("git")
                    .args(["init", "--bare", "-b", "main"])
                    .current_dir(bare.path())
                    .status()
                    .unwrap()
                    .success()
            );
        }
        let r1 = make_repo_with_remote(bare1.path());
        let r2 = make_repo_with_remote(bare2.path());

        let bad = tempfile::tempdir().expect("bad repo");
        assert!(
            Command::new("git")
                .args(["init", "-b", "main"])
                .current_dir(bad.path())
                .status()
                .unwrap()
                .success()
        );
        assert!(
            Command::new("git")
                .args([
                    "remote",
                    "add",
                    "origin",
                    "file:///nonexistent-corallum-remote.git"
                ])
                .current_dir(bad.path())
                .status()
                .unwrap()
                .success()
        );

        let runner = Arc::new(CliRunner::new(corallum_platform::default_platform()));
        let report = batch_fetch_all(
            runner,
            &[
                BatchTarget {
                    repo_path: r1.path().to_path_buf(),
                    display_name: "r1".to_string(),
                },
                BatchTarget {
                    repo_path: r2.path().to_path_buf(),
                    display_name: "r2".to_string(),
                },
                BatchTarget {
                    repo_path: bad.path().to_path_buf(),
                    display_name: "bad".to_string(),
                },
            ],
            2,
            None,
            None,
        );
        assert_eq!(report.succeeded_count(), 2);
        assert_eq!(report.failed_count(), 1);
        let retries = report.failed_targets();
        assert_eq!(retries.len(), 1);
        assert_eq!(retries[0].display_name, "bad");
    }
}
