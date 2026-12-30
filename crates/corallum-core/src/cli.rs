//! Unified `git.exe` execution engine.
//!
//! Every Git command in Corallum goes through [`CliRunner`] so that:
//!
//! * stdout/stderr are UTF-8 and non-interactive with no console window flash;
//! * read-only commands never take optional locks (`--no-optional-locks`);
//! * write commands on the same repository are executed strictly in FIFO order;
//! * every invocation produces a [`CommandRecord`] for the command log panel.

use std::collections::{HashMap, VecDeque};
use std::io::{ErrorKind, Read, Write};
use std::path::PathBuf;
use std::process::{Child, Command, Stdio};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Condvar, Mutex};
use std::thread;
use std::time::{Duration, Instant};

use chrono::{DateTime, Utc};
use corallum_platform::PlatformServices;
use serde::{Deserialize, Serialize};

/// How often a running command polls `try_wait` to observe cancellation.
const CANCEL_POLL_INTERVAL: Duration = Duration::from_millis(10);

/// Maximum number of characters kept in `stdout_summary` / `stderr_summary`.
const SUMMARY_MAX_CHARS: usize = 2000;

/// Default capacity of the in-memory command audit ring buffer.
pub const DEFAULT_LOG_CAPACITY: usize = 500;

/// Whether a command only reads repository state or mutates it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum CommandMode {
    /// Read-only command: may run concurrently and receives
    /// `--no-optional-locks`.
    Read,
    /// Mutating command: serialized per repository path.
    Write,
}

/// A request to run the `git` executable for a repository (or repository
/// target path).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CliRequest {
    /// Logical repository path. Used as the per-repository write-lock key and
    /// as the process working directory unless `working_dir` is set.
    pub repo_path: PathBuf,
    /// Arguments passed to `git` after the injected global options.
    pub args: Vec<String>,
    /// Execution mode controlling concurrency and lock avoidance.
    pub mode: CommandMode,
    /// Optional bytes piped to the child process stdin (stdin is closed after
    /// writing). Used e.g. for `git commit -F -`.
    pub stdin_data: Option<Vec<u8>>,
    /// Optional explicit process working directory. Required when `repo_path`
    /// does not exist yet (e.g. `git clone <url> <repo_path>`) or is not a git
    /// repository yet (e.g. `git init`).
    pub working_dir: Option<PathBuf>,
    /// Extra environment variables injected into the child process (used e.g.
    /// for `GIT_SEQUENCE_EDITOR` and `GIT_EDITOR` during interactive rebase).
    pub env_vars: Vec<(String, String)>,
}

impl CliRequest {
    /// Build a read-only request. `--no-optional-locks` is injected
    /// automatically by [`CliRunner`].
    pub fn read(
        repo_path: impl Into<PathBuf>,
        args: impl IntoIterator<Item = impl Into<String>>,
    ) -> Self {
        Self {
            repo_path: repo_path.into(),
            args: args.into_iter().map(Into::into).collect(),
            mode: CommandMode::Read,
            stdin_data: None,
            working_dir: None,
            env_vars: Vec::new(),
        }
    }

    /// Build a mutating request. Write requests on the same repository are
    /// serialized in FIFO order by [`CliRunner`].
    pub fn write(
        repo_path: impl Into<PathBuf>,
        args: impl IntoIterator<Item = impl Into<String>>,
    ) -> Self {
        Self {
            repo_path: repo_path.into(),
            args: args.into_iter().map(Into::into).collect(),
            mode: CommandMode::Write,
            stdin_data: None,
            working_dir: None,
            env_vars: Vec::new(),
        }
    }

    /// Attach raw bytes to be piped to the child process stdin.
    pub fn with_stdin(mut self, data: impl Into<Vec<u8>>) -> Self {
        self.stdin_data = Some(data.into());
        self
    }

    /// Attach UTF-8 text to be piped to the child process stdin.
    pub fn with_stdin_text(mut self, text: impl AsRef<str>) -> Self {
        self.stdin_data = Some(text.as_ref().as_bytes().to_vec());
        self
    }

    /// Explicitly set the process working directory (for commands whose
    /// repository target does not exist yet, such as `git clone`).
    pub fn with_working_dir(mut self, dir: impl Into<PathBuf>) -> Self {
        self.working_dir = Some(dir.into());
        self
    }

    /// Attach an extra environment variable passed to the child `git` process.
    pub fn with_env(mut self, key: impl Into<String>, value: impl Into<String>) -> Self {
        self.env_vars.push((key.into(), value.into()));
        self
    }
}

/// A parsed Git `--progress` update observed on stderr.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct GitProgress {
    /// Human-readable phase (e.g. `Receiving objects`, `Resolving deltas`).
    pub phase: String,
    /// Completion percentage (0–100) when present on the line.
    pub percent: Option<u8>,
    /// Original trimmed progress line.
    pub raw: String,
}

fn default_program() -> String {
    "git".to_string()
}

/// Structured audit record emitted for every executed command.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CommandRecord {
    /// Monotonically increasing identifier.
    pub id: u64,
    /// Executable name or path (defaults to `"git"`).
    #[serde(default = "default_program")]
    pub program: String,
    /// Repository working directory the command ran in.
    pub repo_path: PathBuf,
    /// Full effective argument list (including injected global options).
    pub args: Vec<String>,
    /// Whether this was a read or write command.
    pub mode: CommandMode,
    /// UTC timestamp when execution started.
    pub started_at: DateTime<Utc>,
    /// Wall-clock duration in milliseconds.
    pub duration_ms: u64,
    /// Process exit code (`None` if the process was killed or failed to spawn).
    pub exit_code: Option<i32>,
    /// Truncated stdout preview.
    pub stdout_summary: String,
    /// Truncated stderr preview.
    pub stderr_summary: String,
    /// Whether execution was cancelled by the caller.
    pub cancelled: bool,
}

/// Successful result of a Git command (exit code 0).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CliOutput {
    /// Identifier of the corresponding [`CommandRecord`].
    pub record_id: u64,
    /// Process exit code (always `0`).
    pub exit_code: i32,
    /// Captured UTF-8 (lossy) stdout.
    pub stdout: String,
    /// Captured UTF-8 (lossy) stderr.
    pub stderr: String,
}

/// Errors produced by [`CliRunner`].
#[derive(Debug, thiserror::Error)]
pub enum CliError {
    /// The `git` executable could not be spawned.
    #[error("failed to spawn git: {0}")]
    Spawn(#[source] std::io::Error),
    /// An I/O error occurred while waiting on or reading the process.
    #[error("git process I/O error: {0}")]
    Io(#[source] std::io::Error),
    /// The command ran to completion with a non-zero exit code.
    #[error("git {args:?} failed with exit code {exit_code}: {stderr}")]
    CommandFailed {
        /// Full argument list passed to `git`.
        args: Vec<String>,
        /// Non-zero exit code.
        exit_code: i32,
        /// Captured stdout.
        stdout: String,
        /// Captured stderr.
        stderr: String,
    },
    /// The command was cancelled via [`CancellationToken`] and terminated.
    #[error("git command was cancelled: {args:?}")]
    Cancelled {
        /// Full argument list passed to `git`.
        args: Vec<String>,
    },
}

/// Cooperative cancellation handle for in-flight commands.
///
/// Cloning a token shares the same underlying flag.
#[derive(Debug, Clone, Default)]
pub struct CancellationToken {
    flag: Arc<AtomicBool>,
}

impl CancellationToken {
    /// Create a fresh, not-yet-cancelled token.
    pub fn new() -> Self {
        Self::default()
    }

    /// Request cancellation. Any command currently polling this token is
    /// terminated (including its child process tree on Windows).
    pub fn cancel(&self) {
        self.flag.store(true, Ordering::SeqCst);
    }

    /// Returns `true` once [`cancel`](Self::cancel) has been called.
    pub fn is_cancelled(&self) -> bool {
        self.flag.load(Ordering::SeqCst)
    }
}

type CommandSink = Arc<dyn Fn(&CommandRecord) + Send + Sync + 'static>;

/// Strict FIFO ticket gate used to serialize write commands per repository.
struct TicketGate {
    state: Mutex<TicketState>,
    ready: Condvar,
}

struct TicketState {
    next_ticket: u64,
    serving: u64,
}

impl TicketGate {
    fn new() -> Self {
        Self {
            state: Mutex::new(TicketState {
                next_ticket: 0,
                serving: 0,
            }),
            ready: Condvar::new(),
        }
    }

    fn acquire(self: &Arc<Self>) -> GateGuard {
        let mut state = self
            .state
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        let ticket = state.next_ticket;
        state.next_ticket += 1;
        while state.serving != ticket {
            state = self
                .ready
                .wait(state)
                .unwrap_or_else(|poisoned| poisoned.into_inner());
        }
        GateGuard {
            gate: Arc::clone(self),
        }
    }

    fn release(&self) {
        let mut state = self
            .state
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        state.serving += 1;
        self.ready.notify_all();
    }
}

struct GateGuard {
    gate: Arc<TicketGate>,
}

impl Drop for GateGuard {
    fn drop(&mut self) {
        self.gate.release();
    }
}

/// Executes `git` commands for Corallum.
pub struct CliRunner {
    platform: Arc<dyn PlatformServices>,
    git_program: String,
    next_id: AtomicU64,
    log_capacity: usize,
    records: Mutex<VecDeque<CommandRecord>>,
    subscribers: Mutex<Vec<CommandSink>>,
    write_gates: Mutex<HashMap<String, Arc<TicketGate>>>,
}

impl CliRunner {
    /// Create a runner that invokes `git` from `PATH`.
    pub fn new(platform: Arc<dyn PlatformServices>) -> Self {
        Self::with_git_program(platform, "git")
    }

    /// Create a runner that invokes a specific `git` executable name or path.
    pub fn with_git_program(
        platform: Arc<dyn PlatformServices>,
        git_program: impl Into<String>,
    ) -> Self {
        Self {
            platform,
            git_program: git_program.into(),
            next_id: AtomicU64::new(0),
            log_capacity: DEFAULT_LOG_CAPACITY,
            records: Mutex::new(VecDeque::new()),
            subscribers: Mutex::new(Vec::new()),
            write_gates: Mutex::new(HashMap::new()),
        }
    }

    /// Override how many [`CommandRecord`]s are kept in the in-memory ring
    /// buffer (`0` disables buffering; subscribers still receive records).
    pub fn with_log_capacity(mut self, capacity: usize) -> Self {
        self.log_capacity = capacity;
        self
    }

    /// Return the number of buffered command records without cloning.
    pub fn record_count(&self) -> usize {
        self.records
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .len()
    }

    /// Return `(total_buffered_count, recent_matching_records)` where
    /// `recent_matching_records` contains up to `limit` newest entries (newest
    /// first) matching the `errors_only` filter.
    pub fn recent_records(&self, limit: usize, errors_only: bool) -> (usize, Vec<CommandRecord>) {
        let guard = self
            .records
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        let total = guard.len();
        if limit == 0 {
            return (total, Vec::new());
        }
        let recent = guard
            .iter()
            .rev()
            .filter(|record| !errors_only || record.exit_code != Some(0) || record.cancelled)
            .take(limit)
            .cloned()
            .collect();
        (total, recent)
    }

    /// Return a snapshot of the buffered command records, oldest first.
    pub fn records(&self) -> Vec<CommandRecord> {
        let guard = self
            .records
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        guard.iter().cloned().collect()
    }

    /// Clear the buffered command records.
    pub fn clear_records(&self) {
        let mut guard = self
            .records
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        guard.clear();
    }

    /// Record an external (non-`git`) command invocation such as a custom
    /// script or external diff/merge tool launch in the command log.
    #[allow(clippy::too_many_arguments)]
    pub fn record_external(
        &self,
        program: impl Into<String>,
        repo_path: PathBuf,
        args: Vec<String>,
        mode: CommandMode,
        duration_ms: u64,
        exit_code: Option<i32>,
        stdout: &str,
        stderr: &str,
    ) -> u64 {
        let id = self.next_id.fetch_add(1, Ordering::Relaxed) + 1;
        let record = CommandRecord {
            id,
            program: program.into(),
            repo_path,
            args,
            mode,
            started_at: Utc::now(),
            duration_ms,
            exit_code,
            stdout_summary: summarize(stdout),
            stderr_summary: summarize(stderr),
            cancelled: false,
        };
        self.push_record(record);
        id
    }

    /// Borrow the platform services used to configure background commands.
    pub fn platform(&self) -> &dyn PlatformServices {
        self.platform.as_ref()
    }

    /// Execute an external (non-`git`) command without shell interpolation,
    /// recording its result in the command log.
    pub fn run_external(
        &self,
        program: &str,
        repo_path: &std::path::Path,
        working_dir: &std::path::Path,
        args: &[String],
    ) -> Result<CliOutput, CliError> {
        let started = Instant::now();
        let started_at = Utc::now();
        let id = self.next_id.fetch_add(1, Ordering::Relaxed) + 1;

        let mut command = Command::new(program);
        command
            .args(args)
            .current_dir(working_dir)
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());
        self.platform.configure_background_command(&mut command);

        let output = match command.output() {
            Ok(output) => output,
            Err(err) => {
                let message = format!("failed to spawn {program}: {err}");
                self.push_record(CommandRecord {
                    id,
                    program: program.to_string(),
                    repo_path: repo_path.to_path_buf(),
                    args: args.to_vec(),
                    mode: CommandMode::Write,
                    started_at,
                    duration_ms: started.elapsed().as_millis() as u64,
                    exit_code: None,
                    stdout_summary: String::new(),
                    stderr_summary: summarize(&message),
                    cancelled: false,
                });
                return Err(CliError::Spawn(err));
            }
        };

        let stdout = String::from_utf8_lossy(&output.stdout).into_owned();
        let stderr = String::from_utf8_lossy(&output.stderr).into_owned();
        let exit_code = output.status.code();
        self.push_record(CommandRecord {
            id,
            program: program.to_string(),
            repo_path: repo_path.to_path_buf(),
            args: args.to_vec(),
            mode: CommandMode::Write,
            started_at,
            duration_ms: started.elapsed().as_millis() as u64,
            exit_code,
            stdout_summary: summarize(&stdout),
            stderr_summary: summarize(&stderr),
            cancelled: false,
        });

        match exit_code {
            Some(0) => Ok(CliOutput {
                record_id: id,
                exit_code: 0,
                stdout,
                stderr,
            }),
            Some(code) => Err(CliError::CommandFailed {
                args: std::iter::once(program.to_string())
                    .chain(args.iter().cloned())
                    .collect(),
                exit_code: code,
                stdout,
                stderr,
            }),
            None => Err(CliError::Io(std::io::Error::other(format!(
                "external process {program} terminated unexpectedly: {stderr}"
            )))),
        }
    }

    /// Register a subscriber notified after every executed command.
    pub fn subscribe(&self, sink: impl Fn(&CommandRecord) + Send + Sync + 'static) {
        let mut guard = self
            .subscribers
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        guard.push(Arc::new(sink));
    }

    /// Run a command to completion (no cancellation handle).
    pub fn run(&self, request: CliRequest) -> Result<CliOutput, CliError> {
        self.run_cancellable(request, None)
    }

    /// Run a command to completion, optionally observing `token` for
    /// cancellation.
    pub fn run_cancellable(
        &self,
        request: CliRequest,
        token: Option<&CancellationToken>,
    ) -> Result<CliOutput, CliError> {
        self.run_internal(request, token, None)
    }

    /// Run a command while streaming parsed Git `--progress` updates from
    /// stderr to `on_progress` as they arrive.
    pub fn run_with_progress<F>(
        &self,
        request: CliRequest,
        token: Option<&CancellationToken>,
        on_progress: F,
    ) -> Result<CliOutput, CliError>
    where
        F: Fn(GitProgress) + Send + Sync + 'static,
    {
        self.run_internal(request, token, Some(Arc::new(on_progress)))
    }

    fn run_internal(
        &self,
        request: CliRequest,
        token: Option<&CancellationToken>,
        progress: Option<Arc<dyn Fn(GitProgress) + Send + Sync + 'static>>,
    ) -> Result<CliOutput, CliError> {
        let _gate_guard = match request.mode {
            CommandMode::Write => Some(self.acquire_write_gate(&request.repo_path)),
            CommandMode::Read => None,
        };
        self.execute(request, token, progress)
    }

    fn acquire_write_gate(&self, repo_path: &std::path::Path) -> GateGuard {
        let key = self.platform.repo_path_key(repo_path);
        let gate = {
            let mut gates = self
                .write_gates
                .lock()
                .unwrap_or_else(|poisoned| poisoned.into_inner());
            Arc::clone(
                gates
                    .entry(key)
                    .or_insert_with(|| Arc::new(TicketGate::new())),
            )
        };
        gate.acquire()
    }

    /// Build the effective argument list injected before the user's arguments.
    fn build_args(&self, request: &CliRequest) -> Vec<String> {
        let mut args = Vec::with_capacity(request.args.len() + 7);
        args.extend([
            "-c".to_string(),
            "core.quotepath=false".to_string(),
            "-c".to_string(),
            "i18n.logOutputEncoding=utf-8".to_string(),
            "-c".to_string(),
            "color.ui=never".to_string(),
        ]);
        if request.mode == CommandMode::Read {
            args.push("--no-optional-locks".to_string());
        }
        args.extend(request.args.iter().cloned());
        args
    }

    fn execute(
        &self,
        mut request: CliRequest,
        token: Option<&CancellationToken>,
        progress: Option<Arc<dyn Fn(GitProgress) + Send + Sync + 'static>>,
    ) -> Result<CliOutput, CliError> {
        let args = self.build_args(&request);
        let started_at = Utc::now();
        let started = Instant::now();
        let id = self.next_id.fetch_add(1, Ordering::Relaxed) + 1;

        let cwd = request
            .working_dir
            .as_deref()
            .unwrap_or(request.repo_path.as_path());
        let stdin = if request.stdin_data.is_some() {
            Stdio::piped()
        } else {
            Stdio::null()
        };
        let mut command = Command::new(&self.git_program);
        command
            .args(&args)
            .current_dir(cwd)
            .env("GIT_TERMINAL_PROMPT", "0")
            .stdin(stdin)
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());
        for (key, value) in &request.env_vars {
            command.env(key, value);
        }
        self.platform.configure_background_command(&mut command);

        let mut child = match command.spawn() {
            Ok(child) => child,
            Err(err) => {
                let message = format!("failed to spawn: {err}");
                let record = CommandRecord {
                    id,
                    program: "git".to_string(),
                    repo_path: request.repo_path.clone(),
                    args: args.clone(),
                    mode: request.mode,
                    started_at,
                    duration_ms: started.elapsed().as_millis() as u64,
                    exit_code: None,
                    stdout_summary: String::new(),
                    stderr_summary: summarize(&message),
                    cancelled: false,
                };
                self.push_record(record);
                return Err(CliError::Spawn(err));
            }
        };

        // Feed optional stdin payload on a helper thread so a large payload
        // can never deadlock against pipe buffers.
        let stdin_handle = match (request.stdin_data.take(), child.stdin.take()) {
            (Some(data), Some(mut pipe)) => Some(thread::spawn(move || {
                let _ = pipe.write_all(&data);
                let _ = pipe.flush();
                // Dropping `pipe` closes stdin so git sees EOF.
            })),
            _ => None,
        };

        // Drain both pipes concurrently so a chatty command can never block on
        // a full pipe buffer.
        let stdout_handle = child.stdout.take().map(spawn_pipe_reader);
        let stderr_handle = child
            .stderr
            .take()
            .map(|pipe| spawn_streaming_reader(pipe, progress));

        let mut cancelled = false;
        let exit_status = if let Some(tok) = token {
            loop {
                match child.try_wait() {
                    Ok(Some(status)) => break Some(status),
                    Ok(None) => {
                        if tok.is_cancelled() {
                            cancelled = true;
                            terminate_child_tree(&mut child, &*self.platform);
                            break child.wait().ok();
                        }
                        thread::sleep(CANCEL_POLL_INTERVAL);
                    }
                    Err(_) => {
                        terminate_child_tree(&mut child, &*self.platform);
                        let _ = child.wait();
                        break None;
                    }
                }
            }
        } else {
            // No cancellation token: block directly without polling sleep overhead.
            child.wait().ok()
        };

        // When cancelled, do not block indefinitely joining pipe reader threads:
        // grandchildren (e.g. MSYS2 `sh`/`sleep`, ssh, hooks) on Windows/POSIX may
        // keep inherited pipe handles open after `git` exits, stalling cancellation
        // until the grandchild finishes on its own.
        let (stdout_bytes, stderr_bytes) = if cancelled {
            drop(stdout_handle);
            drop(stderr_handle);
            drop(stdin_handle);
            (Vec::new(), Vec::new())
        } else {
            let stdout_bytes = stdout_handle
                .and_then(|handle| handle.join().ok())
                .unwrap_or_default();
            let stderr_bytes = stderr_handle
                .and_then(|handle| handle.join().ok())
                .unwrap_or_default();
            if let Some(handle) = stdin_handle {
                let _ = handle.join();
            }
            (stdout_bytes, stderr_bytes)
        };
        let stdout = bytes_to_lossy_string(stdout_bytes);
        let stderr = bytes_to_lossy_string(stderr_bytes);
        let exit_code = exit_status.and_then(|status| status.code());
        let duration_ms = started.elapsed().as_millis() as u64;

        let repo_label = request
            .repo_path
            .file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_else(|| request.repo_path.display().to_string());
        let args_preview = {
            let joined = args.join(" ");
            if joined.chars().count() > 140 {
                let truncated: String = joined.chars().take(140).collect();
                format!("{truncated}...")
            } else {
                joined
            }
        };
        crate::perf_log::log_duration(
            "git",
            &format!("git {args_preview}"),
            duration_ms,
            Some(&format!(
                "repo={repo_label} exit={} cancelled={cancelled} stdout_bytes={} stderr_bytes={}",
                exit_code
                    .map(|c| c.to_string())
                    .unwrap_or_else(|| "none".to_string()),
                stdout.len(),
                stderr.len()
            )),
        );

        let record = CommandRecord {
            id,
            program: "git".to_string(),
            repo_path: request.repo_path.clone(),
            args: args.clone(),
            mode: request.mode,
            started_at,
            duration_ms,
            exit_code,
            stdout_summary: summarize(&stdout),
            stderr_summary: summarize(&stderr),
            cancelled,
        };
        self.push_record(record);

        if cancelled {
            crate::perf_log::app_warn(
                "git",
                format!(
                    "cancelled git {args_preview} | repo={repo_label} duration={duration_ms}ms"
                ),
            );
            return Err(CliError::Cancelled { args });
        }
        if exit_code != Some(0) {
            let err_summary = summarize(&stderr);
            crate::perf_log::app_error(
                "git",
                format!(
                    "failed git {args_preview} | repo={repo_label} exit={exit_code:?} duration={duration_ms}ms stderr={err_summary}"
                ),
            );
        } else if request.mode == CommandMode::Write {
            crate::perf_log::app_info(
                "git",
                format!("ok git {args_preview} | repo={repo_label} duration={duration_ms}ms"),
            );
        }

        match exit_code {
            Some(0) => Ok(CliOutput {
                record_id: id,
                exit_code: 0,
                stdout,
                stderr,
            }),
            Some(code) => Err(CliError::CommandFailed {
                args,
                exit_code: code,
                stdout,
                stderr,
            }),
            None => Err(CliError::Io(std::io::Error::other(format!(
                "git process terminated unexpectedly: {stderr}"
            )))),
        }
    }

    fn push_record(&self, record: CommandRecord) {
        if self.log_capacity > 0 {
            let mut guard = self
                .records
                .lock()
                .unwrap_or_else(|poisoned| poisoned.into_inner());
            while guard.len() >= self.log_capacity {
                guard.pop_front();
            }
            guard.push_back(record.clone());
        }
        let sinks: Vec<CommandSink> = {
            let guard = self
                .subscribers
                .lock()
                .unwrap_or_else(|poisoned| poisoned.into_inner());
            guard.clone()
        };
        for sink in sinks {
            sink(&record);
        }
    }
}

fn spawn_pipe_reader<R: Read + Send + 'static>(pipe: R) -> thread::JoinHandle<Vec<u8>> {
    spawn_streaming_reader(pipe, None)
}

/// Drain `pipe` to EOF, optionally emitting parsed progress updates as
/// `\r`/`\n`-delimited lines arrive.
fn spawn_streaming_reader<R: Read + Send + 'static>(
    mut pipe: R,
    progress: Option<Arc<dyn Fn(GitProgress) + Send + Sync + 'static>>,
) -> thread::JoinHandle<Vec<u8>> {
    thread::spawn(move || {
        let mut out = Vec::new();
        let mut pending: Vec<u8> = Vec::new();
        let mut chunk = [0u8; 8192];
        loop {
            match pipe.read(&mut chunk) {
                Ok(0) => break,
                Ok(n) => {
                    out.extend_from_slice(&chunk[..n]);
                    if let Some(callback) = &progress {
                        pending.extend_from_slice(&chunk[..n]);
                        let mut line_start = 0usize;
                        for (index, byte) in pending.iter().enumerate() {
                            if *byte == b'\r' || *byte == b'\n' {
                                if index > line_start {
                                    let line = String::from_utf8_lossy(&pending[line_start..index]);
                                    if let Some(update) = parse_progress_line(&line) {
                                        callback(update);
                                    }
                                }
                                line_start = index + 1;
                            }
                        }
                        pending.drain(..line_start);
                        // Guard against stderr garbage without line breaks.
                        if pending.len() > 64 * 1024 {
                            let line = String::from_utf8_lossy(&pending);
                            if let Some(update) = parse_progress_line(&line) {
                                callback(update);
                            }
                            pending.clear();
                        }
                    }
                }
                Err(err) if err.kind() == ErrorKind::Interrupted => continue,
                Err(_) => break,
            }
        }
        if let Some(callback) = &progress
            && !pending.is_empty()
        {
            let line = String::from_utf8_lossy(&pending);
            if let Some(update) = parse_progress_line(&line) {
                callback(update);
            }
        }
        out
    })
}

/// Parse one Git `--progress` line such as
/// `Receiving objects:  42% (120/285), 1.23 MiB | 500.00 KiB/s`.
fn parse_progress_line(line: &str) -> Option<GitProgress> {
    let trimmed = line.trim();
    if trimmed.is_empty() {
        return None;
    }
    let percent_index = trimmed.find('%')?;
    let before_percent = &trimmed[..percent_index];
    let digits_start = before_percent
        .rfind(|ch: char| !ch.is_ascii_digit())
        .map_or(0, |index| index + 1);
    let digits = &before_percent[digits_start..];
    if digits.is_empty() {
        return None;
    }
    let percent: u16 = digits.parse().ok()?;
    let phase = before_percent[..digits_start]
        .trim_end_matches(|ch: char| ch.is_whitespace() || ch == ':' || ch == ',')
        .trim();
    Some(GitProgress {
        phase: phase.to_string(),
        percent: Some(percent.min(100) as u8),
        raw: trimmed.to_string(),
    })
}

fn terminate_child_tree(child: &mut Child, platform: &dyn PlatformServices) {
    #[cfg(windows)]
    {
        // Kill grandchildren (ssh, hooks, shell aliases) first so inherited pipe
        // handles are released and reader threads can finish promptly.
        let pid = child.id().to_string();
        let mut taskkill = Command::new("taskkill");
        taskkill
            .args(["/PID", &pid, "/T", "/F"])
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null());
        platform.configure_background_command(&mut taskkill);
        let _ = taskkill.status();
    }
    #[cfg(not(windows))]
    {
        let _ = platform;
    }
    let _ = child.kill();
}

fn bytes_to_lossy_string(bytes: Vec<u8>) -> String {
    match String::from_utf8(bytes) {
        Ok(text) => text,
        Err(err) => String::from_utf8_lossy(err.as_bytes()).into_owned(),
    }
}

fn summarize(text: &str) -> String {
    let trimmed = text.trim_end();
    if trimmed.chars().count() <= SUMMARY_MAX_CHARS {
        trimmed.to_string()
    } else {
        let mut out: String = trimmed.chars().take(SUMMARY_MAX_CHARS).collect();
        out.push('…');
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_receiving_objects_progress_line() {
        let update =
            parse_progress_line("Receiving objects:  42% (120/285), 1.23 MiB | 500.00 KiB/s")
                .expect("progress line");
        assert_eq!(update.phase, "Receiving objects");
        assert_eq!(update.percent, Some(42));
    }

    #[test]
    fn parses_resolving_deltas_and_remote_phases() {
        let deltas = parse_progress_line("Resolving deltas: 100% (12/12), done.").unwrap();
        assert_eq!(deltas.phase, "Resolving deltas");
        assert_eq!(deltas.percent, Some(100));

        let remote = parse_progress_line("remote: Compressing objects:  55% (6/11)").unwrap();
        assert_eq!(remote.phase, "remote: Compressing objects");
        assert_eq!(remote.percent, Some(55));
    }

    #[test]
    fn ignores_non_progress_lines() {
        assert!(parse_progress_line("Cloning into 'demo'...").is_none());
        assert!(parse_progress_line("").is_none());
        assert!(parse_progress_line("error: something failed").is_none());
    }

    #[test]
    fn bytes_to_lossy_string_handles_valid_and_invalid_utf8() {
        assert_eq!(bytes_to_lossy_string(b"hello utf8".to_vec()), "hello utf8");
        assert_eq!(bytes_to_lossy_string(vec![b'a', 0xff, b'b']), "a\u{FFFD}b");
    }

    #[test]
    fn recent_records_filters_and_limits_newest_first() {
        let runner = CliRunner::new(corallum_platform::default_platform());
        for i in 1..=5 {
            runner.record_external(
                "git",
                PathBuf::from("."),
                vec![format!("op-{i}")],
                CommandMode::Read,
                i,
                if i % 2 == 0 { Some(1) } else { Some(0) },
                "",
                "",
            );
        }
        assert_eq!(runner.record_count(), 5);
        let (total, latest) = runner.recent_records(2, false);
        assert_eq!(total, 5);
        assert_eq!(
            latest
                .iter()
                .map(|r| r.args[0].as_str())
                .collect::<Vec<_>>(),
            vec!["op-5", "op-4"]
        );
        let (total, errs) = runner.recent_records(10, true);
        assert_eq!(total, 5);
        assert_eq!(
            errs.iter().map(|r| r.args[0].as_str()).collect::<Vec<_>>(),
            vec!["op-4", "op-2"]
        );
        let (total, empty) = runner.recent_records(0, false);
        assert_eq!(total, 5);
        assert!(empty.is_empty());
    }
}
