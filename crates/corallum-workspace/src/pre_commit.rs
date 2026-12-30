//! Multithreaded fail-fast pre-commit hook runner with first-class Python
//! (`.py`) support, concurrent pipe draining, per-hook timeouts, sibling
//! process-tree termination, declaration-ordered reporting, and Command Log
//! auditing.

use std::collections::VecDeque;
use std::io::{ErrorKind, Read};
use std::path::PathBuf;
use std::process::{Child, Command, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::{Duration, Instant};

use corallum_core::cli::{CancellationToken, CliRunner, CommandMode};
use corallum_platform::{PlatformServices, detect_python_for};
use serde::{Deserialize, Serialize};
use uuid::Uuid;

/// Default maximum parallel pre-commit hook worker threads.
pub const DEFAULT_HOOK_CONCURRENCY: usize = 4;
/// Default per-hook execution timeout in seconds.
pub const DEFAULT_HOOK_TIMEOUT_SECS: u64 = 10;
/// Polling interval while waiting on a running hook subprocess.
const POLL_INTERVAL: Duration = Duration::from_millis(15);

fn default_timeout_secs() -> u64 {
    DEFAULT_HOOK_TIMEOUT_SECS
}

fn default_true() -> bool {
    true
}

fn new_hook_id() -> String {
    Uuid::new_v4().simple().to_string()[..8].to_string()
}

/// Configuration for one pre-commit hook stored in `config.toml`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PreCommitHook {
    /// Stable identifier.
    #[serde(default = "new_hook_id")]
    pub id: String,
    /// Human-readable display name.
    pub name: String,
    /// Executable name/path, or a `.py` script path (auto-dispatched through
    /// `detect_python`).
    pub command: String,
    /// Arguments supporting `{repo}`, `{branch}`, `{message}`, `{files}`.
    #[serde(default)]
    pub args: Vec<String>,
    /// Per-hook timeout in seconds (minimum 1).
    #[serde(default = "default_timeout_secs")]
    pub timeout_secs: u64,
    /// Whether this hook is active.
    #[serde(default = "default_true")]
    pub enabled: bool,
}

/// Repository and commit metadata passed to every pre-commit hook.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct PreCommitContext {
    /// Repository working tree root.
    pub repo_path: PathBuf,
    /// Current branch name (or empty when detached/unborn).
    pub branch: String,
    /// Commit message being committed/amended.
    pub message: String,
    /// Whether this invocation is an Amend commit.
    pub amend: bool,
    /// Whether GPG/SSH signing (`-S`) is enabled.
    pub sign: bool,
    /// Staged relative file paths.
    pub staged_files: Vec<String>,
}

/// Outcome status of a single pre-commit hook.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum HookStatus {
    /// Exited cleanly with status code `0`.
    Passed,
    /// Failed to spawn or exited non-zero.
    Failed {
        exit_code: Option<i32>,
        reason: String,
    },
    /// Exceeded its configured `timeout_secs` and was terminated.
    TimedOut { timeout_secs: u64 },
    /// Stopped before completion because a sibling hook failed/timed out or the
    /// user cancelled.
    Interrupted,
}

impl HookStatus {
    /// Short badge label for the failure notification dialog.
    pub fn label(&self) -> &'static str {
        match self {
            Self::Passed => "通过",
            Self::Failed { .. } => "失败",
            Self::TimedOut { .. } => "超时",
            Self::Interrupted => "已中断",
        }
    }
}

/// Execution result for one hook.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HookResult {
    pub hook_id: String,
    pub name: String,
    pub status: HookStatus,
    pub duration_ms: u64,
    pub stdout: String,
    pub stderr: String,
}

/// Aggregated report returned after a parallel pre-commit hook run.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct PreCommitReport {
    /// Individual results sorted in **declaration order**.
    pub results: Vec<HookResult>,
    /// `true` iff every enabled hook finished with [`HookStatus::Passed`].
    pub all_passed: bool,
    /// `true` when fail-fast / timeout / cancellation stopped the batch early.
    pub early_stopped: bool,
}

/// Execute all enabled `hooks` in parallel (bounded by `max_concurrency`).
///
/// Any failure, timeout, or caller cancellation immediately trips the shared
/// abort flag, terminates running sibling process trees (`taskkill /T /F` on
/// Windows), marks siblings/queued hooks as [`HookStatus::Interrupted`], and
/// sets `early_stopped = true`. Every executed hook is recorded in `runner`'s
/// Command Log.
pub fn run_pre_commit_hooks(
    platform: Arc<dyn PlatformServices>,
    runner: Arc<CliRunner>,
    hooks: &[PreCommitHook],
    ctx: &PreCommitContext,
    max_concurrency: usize,
    cancel_token: Option<CancellationToken>,
) -> PreCommitReport {
    let enabled: Vec<(usize, PreCommitHook)> = hooks
        .iter()
        .filter(|h| h.enabled)
        .cloned()
        .enumerate()
        .collect();
    if enabled.is_empty() {
        return PreCommitReport {
            results: Vec::new(),
            all_passed: true,
            early_stopped: false,
        };
    }

    let worker_count = max_concurrency.max(1).min(enabled.len());
    let queue = Arc::new(Mutex::new(VecDeque::from(enabled.clone())));
    let collected = Arc::new(Mutex::new(Vec::<(usize, HookResult)>::with_capacity(
        enabled.len(),
    )));
    let abort_flag = Arc::new(AtomicBool::new(false));
    let early_stopped = Arc::new(AtomicBool::new(false));

    let mut handles = Vec::with_capacity(worker_count);
    for _ in 0..worker_count {
        let queue = Arc::clone(&queue);
        let collected = Arc::clone(&collected);
        let abort_flag = Arc::clone(&abort_flag);
        let early_stopped = Arc::clone(&early_stopped);
        let platform = Arc::clone(&platform);
        let runner = Arc::clone(&runner);
        let ctx = ctx.clone();
        let cancel_token = cancel_token.clone();

        handles.push(thread::spawn(move || {
            loop {
                let next = queue.lock().unwrap_or_else(|p| p.into_inner()).pop_front();
                let Some((decl_idx, hook)) = next else {
                    break;
                };

                if abort_flag.load(Ordering::SeqCst)
                    || cancel_token
                        .as_ref()
                        .is_some_and(CancellationToken::is_cancelled)
                {
                    early_stopped.store(true, Ordering::SeqCst);
                    collected.lock().unwrap_or_else(|p| p.into_inner()).push((
                        decl_idx,
                        HookResult {
                            hook_id: hook.id,
                            name: hook.name,
                            status: HookStatus::Interrupted,
                            duration_ms: 0,
                            stdout: String::new(),
                            stderr: String::new(),
                        },
                    ));
                    continue;
                }

                let res = execute_one_hook(
                    &*platform,
                    &runner,
                    &hook,
                    &ctx,
                    &abort_flag,
                    cancel_token.as_ref(),
                );
                if res.status != HookStatus::Passed {
                    abort_flag.store(true, Ordering::SeqCst);
                    early_stopped.store(true, Ordering::SeqCst);
                }
                collected
                    .lock()
                    .unwrap_or_else(|p| p.into_inner())
                    .push((decl_idx, res));
            }
        }));
    }

    for handle in handles {
        let _ = handle.join();
    }

    let mut pairs = collected.lock().unwrap_or_else(|p| p.into_inner()).clone();
    pairs.sort_by_key(|(idx, _)| *idx);
    let results: Vec<HookResult> = pairs.into_iter().map(|(_, r)| r).collect();
    let all_passed = results.iter().all(|r| r.status == HookStatus::Passed);
    PreCommitReport {
        results,
        all_passed,
        early_stopped: early_stopped.load(Ordering::SeqCst),
    }
}

fn resolve_command(
    platform: &dyn PlatformServices,
    hook: &PreCommitHook,
    ctx: &PreCommitContext,
) -> Result<(PathBuf, Vec<String>), String> {
    let raw_cmd = hook.command.trim();
    if raw_cmd.is_empty() {
        return Err("hook command is empty".to_string());
    }
    let files_joined = ctx.staged_files.join("\n");
    let expand = |arg: &str| -> String {
        arg.replace("{repo}", &ctx.repo_path.display().to_string())
            .replace("{branch}", &ctx.branch)
            .replace("{message}", &ctx.message)
            .replace("{files}", &files_joined)
    };
    let expanded_args: Vec<String> = hook.args.iter().map(|a| expand(a)).collect();

    if raw_cmd.to_ascii_lowercase().ends_with(".py") {
        let python = detect_python_for(platform).ok_or_else(|| {
            "no working Python interpreter found (tried py -3, python, python3)".to_string()
        })?;
        let script_path = {
            let candidate = PathBuf::from(expand(raw_cmd));
            if candidate.is_relative() {
                ctx.repo_path.join(candidate)
            } else {
                candidate
            }
        };
        let mut full_args = python.prefix_args;
        full_args.push(script_path.display().to_string());
        full_args.extend(expanded_args);
        Ok((python.program, full_args))
    } else {
        let expanded_cmd = expand(raw_cmd);
        let cmd_path = PathBuf::from(&expanded_cmd);
        let resolved = if cmd_path.is_relative() && ctx.repo_path.join(&cmd_path).is_file() {
            ctx.repo_path.join(cmd_path)
        } else {
            cmd_path
        };
        Ok((resolved, expanded_args))
    }
}

fn execute_one_hook(
    platform: &dyn PlatformServices,
    runner: &CliRunner,
    hook: &PreCommitHook,
    ctx: &PreCommitContext,
    abort_flag: &AtomicBool,
    cancel_token: Option<&CancellationToken>,
) -> HookResult {
    let started = Instant::now();
    let timeout_secs = hook.timeout_secs.max(1);
    let timeout = Duration::from_secs(timeout_secs);

    let (program, args) = match resolve_command(platform, hook, ctx) {
        Ok(pair) => pair,
        Err(reason) => {
            let duration_ms = started.elapsed().as_millis() as u64;
            runner.record_external(
                format!("hook:{}", hook.name),
                ctx.repo_path.clone(),
                hook.args.clone(),
                CommandMode::Read,
                duration_ms,
                None,
                "",
                &reason,
            );
            return HookResult {
                hook_id: hook.id.clone(),
                name: hook.name.clone(),
                status: HookStatus::Failed {
                    exit_code: None,
                    reason: reason.clone(),
                },
                duration_ms,
                stdout: String::new(),
                stderr: reason,
            };
        }
    };

    let mut command = Command::new(&program);
    command
        .args(&args)
        .current_dir(&ctx.repo_path)
        .env("CORALLUM_REPO", &ctx.repo_path)
        .env("CORALLUM_BRANCH", &ctx.branch)
        .env("CORALLUM_COMMIT_MESSAGE", &ctx.message)
        .env("CORALLUM_STAGED_FILES", ctx.staged_files.join("\n"))
        .env("CORALLUM_AMEND", if ctx.amend { "1" } else { "0" })
        .env("CORALLUM_SIGN", if ctx.sign { "1" } else { "0" })
        .env("CORALLUM_HOOK_ID", &hook.id)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    platform.configure_background_command(&mut command);

    let mut child = match command.spawn() {
        Ok(child) => child,
        Err(err) => {
            let reason = format!("failed to spawn {}: {err}", program.display());
            let duration_ms = started.elapsed().as_millis() as u64;
            runner.record_external(
                format!("hook:{}", hook.name),
                ctx.repo_path.clone(),
                args,
                CommandMode::Read,
                duration_ms,
                None,
                "",
                &reason,
            );
            return HookResult {
                hook_id: hook.id.clone(),
                name: hook.name.clone(),
                status: HookStatus::Failed {
                    exit_code: None,
                    reason: reason.clone(),
                },
                duration_ms,
                stdout: String::new(),
                stderr: reason,
            };
        }
    };

    let stdout_handle = child.stdout.take().map(spawn_drain);
    let stderr_handle = child.stderr.take().map(spawn_drain);

    let mut interrupted = false;
    let mut timed_out = false;
    let exit_status = loop {
        match child.try_wait() {
            Ok(Some(status)) => break Some(status),
            Ok(None) => {
                if abort_flag.load(Ordering::SeqCst)
                    || cancel_token.is_some_and(CancellationToken::is_cancelled)
                {
                    interrupted = true;
                    terminate_tree(&mut child, platform);
                    break child.wait().ok();
                }
                if started.elapsed() >= timeout {
                    timed_out = true;
                    terminate_tree(&mut child, platform);
                    break child.wait().ok();
                }
                thread::sleep(POLL_INTERVAL);
            }
            Err(_) => {
                terminate_tree(&mut child, platform);
                let _ = child.wait();
                break None;
            }
        }
    };

    let stdout_bytes = stdout_handle
        .and_then(|h| h.join().ok())
        .unwrap_or_default();
    let stderr_bytes = stderr_handle
        .and_then(|h| h.join().ok())
        .unwrap_or_default();
    let stdout = String::from_utf8_lossy(&stdout_bytes).into_owned();
    let stderr = String::from_utf8_lossy(&stderr_bytes).into_owned();
    let duration_ms = started.elapsed().as_millis() as u64;
    let exit_code = exit_status.and_then(|s| s.code());

    let status = if interrupted {
        HookStatus::Interrupted
    } else if timed_out {
        HookStatus::TimedOut { timeout_secs }
    } else if exit_code == Some(0) {
        HookStatus::Passed
    } else {
        let reason = if !stderr.trim().is_empty() {
            stderr.trim().to_string()
        } else if !stdout.trim().is_empty() {
            stdout.trim().to_string()
        } else {
            format!("exit code {:?}", exit_code)
        };
        HookStatus::Failed { exit_code, reason }
    };

    runner.record_external(
        format!("hook:{}", hook.name),
        ctx.repo_path.clone(),
        args,
        CommandMode::Read,
        duration_ms,
        exit_code,
        &stdout,
        &stderr,
    );

    match &status {
        HookStatus::Passed => corallum_core::perf_log::app_info(
            "hook",
            format!("hook '{}' passed in {duration_ms}ms", hook.name),
        ),
        HookStatus::Failed { exit_code, reason } => corallum_core::perf_log::app_error(
            "hook",
            format!(
                "hook '{}' failed (exit={exit_code:?}, {duration_ms}ms): {reason}",
                hook.name
            ),
        ),
        HookStatus::TimedOut { timeout_secs } => corallum_core::perf_log::app_error(
            "hook",
            format!(
                "hook '{}' timed out after {timeout_secs}s ({duration_ms}ms)",
                hook.name
            ),
        ),
        HookStatus::Interrupted => corallum_core::perf_log::app_warn(
            "hook",
            format!("hook '{}' interrupted ({duration_ms}ms)", hook.name),
        ),
    }

    HookResult {
        hook_id: hook.id.clone(),
        name: hook.name.clone(),
        status,
        duration_ms,
        stdout,
        stderr,
    }
}

fn spawn_drain<R: Read + Send + 'static>(mut pipe: R) -> thread::JoinHandle<Vec<u8>> {
    thread::spawn(move || {
        let mut out = Vec::new();
        let mut buf = [0u8; 8192];
        loop {
            match pipe.read(&mut buf) {
                Ok(0) => break,
                Ok(n) => out.extend_from_slice(&buf[..n]),
                Err(err) if err.kind() == ErrorKind::Interrupted => continue,
                Err(_) => break,
            }
        }
        out
    })
}

fn terminate_tree(child: &mut Child, platform: &dyn PlatformServices) {
    #[cfg(windows)]
    {
        let pid = child.id().to_string();
        let mut kill = Command::new("taskkill");
        kill.args(["/PID", &pid, "/T", "/F"])
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null());
        platform.configure_background_command(&mut kill);
        let _ = kill.status();
    }
    #[cfg(not(windows))]
    {
        let _ = platform;
    }
    let _ = child.kill();
}
