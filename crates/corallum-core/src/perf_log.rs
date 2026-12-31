//! Lightweight per-process rolling performance & runtime diagnostic logs.
//!
//! Writes two separate log streams inside `<log_dir>`:
//! * `perf-<YYYYMMDD-HHMMSS>-pid<PID>.log` — timing spans & `[SLOW]`/`[FREEZE]` markers.
//! * `corallum-<YYYYMMDD-HHMMSS>-pid<PID>.log` — daily runtime logs (`INFO`/`WARN`/`ERROR`),
//!   Git/Hook/Plugin lifecycle events, errors, and panic hook traces.
//!
//! Each startup retains the newest [`MAX_LOG_FILES`] files per prefix so
//! multiple process runs are preserved for post-mortem debugging. Zero external
//! dependencies and zero `unsafe` code.

use std::fs::{self, File, OpenOptions};
use std::io::{BufWriter, Write};
use std::path::{Path, PathBuf};
use std::sync::{Mutex, OnceLock};
use std::time::Instant;

use chrono::Local;
use serde::{Deserialize, Serialize};

/// Rotate an active log file when it grows beyond 100 MiB.
pub const MAX_LOG_BYTES: u64 = 100 * 1024 * 1024;
/// Maximum number of log files retained per stream (`perf*` / `corallum*`).
const MAX_LOG_FILES: usize = 10;
/// Flag spans taking at least this many milliseconds as `[SLOW]`.
const SLOW_THRESHOLD_MS: u64 = 50;
/// Flag spans taking at least this many milliseconds as `[FREEZE]`.
const FREEZE_THRESHOLD_MS: u64 = 250;
/// Flush performance log immediately for spans taking at least this many milliseconds.
const FLUSH_THRESHOLD_MS: u64 = 20;

/// File-naming and rotation mode for Corallum performance & runtime logs.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum LogFileMode {
    /// Append to a stable `<prefix>.log` file and rotate to `.1`, `.2`, ... at 100 MiB.
    #[default]
    Append,
    /// Create a per-process `<prefix>-<YYYYMMDD-HHMMSS>-pid<PID>.log` file and
    /// rotate to `-part<N>.log` at 100 MiB.
    PidFile,
}

/// Severity level for daily runtime log entries.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LogLevel {
    Info,
    Warn,
    Error,
}

impl LogLevel {
    fn tag(self) -> &'static str {
        match self {
            Self::Info => "INFO",
            Self::Warn => "WARN",
            Self::Error => "ERROR",
        }
    }
}

struct RollingStream {
    dir: PathBuf,
    prefix: &'static str,
    mode: LogFileMode,
    stamp: String,
    pid: u32,
    part: usize,
    active_path: PathBuf,
    written: u64,
    writer: BufWriter<File>,
}

impl RollingStream {
    fn open(
        dir: &Path,
        prefix: &'static str,
        mode: LogFileMode,
        stamp: &str,
        pid: u32,
    ) -> Option<Self> {
        let path = match mode {
            LogFileMode::Append => dir.join(format!("{prefix}.log")),
            LogFileMode::PidFile => {
                prune_old_logs(dir, prefix, MAX_LOG_FILES.saturating_sub(1));
                make_log_path(dir, prefix, stamp, pid, 0)
            }
        };
        let mut existing_len = fs::metadata(&path).map(|m| m.len()).unwrap_or(0);
        if mode == LogFileMode::Append && existing_len >= MAX_LOG_BYTES {
            rotate_append_backups(dir, prefix, MAX_LOG_FILES.saturating_sub(1));
            existing_len = 0;
        }
        let file = OpenOptions::new()
            .create(true)
            .append(true)
            .open(&path)
            .ok()?;
        let build_mode = if cfg!(debug_assertions) {
            "debug"
        } else {
            "release"
        };
        let mut writer = BufWriter::new(file);
        let header = format!(
            "===== Corallum {prefix} session start {} pid={pid} mode={build_mode} os={}-{} =====\n",
            Local::now().format("%Y-%m-%d %H:%M:%S%.3f"),
            std::env::consts::OS,
            std::env::consts::ARCH,
        );
        let _ = writer.write_all(header.as_bytes());
        let _ = writer.flush();
        Some(Self {
            dir: dir.to_path_buf(),
            prefix,
            mode,
            stamp: stamp.to_string(),
            pid,
            part: 0,
            active_path: path,
            written: existing_len.saturating_add(header.len() as u64),
            writer,
        })
    }

    fn write_line(&mut self, line: &str, flush: bool) {
        if self.written >= MAX_LOG_BYTES {
            self.rotate();
        }
        let bytes = line.as_bytes();
        let _ = self.writer.write_all(bytes);
        let _ = self.writer.write_all(b"\n");
        self.written = self.written.saturating_add(bytes.len() as u64 + 1);
        if flush {
            let _ = self.writer.flush();
        }
    }

    fn rotate(&mut self) {
        let _ = self.writer.flush();
        let next_path = match self.mode {
            LogFileMode::Append => {
                // Drop handle before renaming on Windows.
                let temp = self.dir.join(format!("{}.log", self.prefix));
                if let Ok(dummy) = File::open(if cfg!(windows) { "NUL" } else { "/dev/null" }) {
                    self.writer = BufWriter::new(dummy);
                }
                rotate_append_backups(&self.dir, self.prefix, MAX_LOG_FILES.saturating_sub(1));
                temp
            }
            LogFileMode::PidFile => {
                self.part += 1;
                prune_old_logs(&self.dir, self.prefix, MAX_LOG_FILES.saturating_sub(1));
                make_log_path(&self.dir, self.prefix, &self.stamp, self.pid, self.part)
            }
        };
        if let Ok(file) = OpenOptions::new()
            .create(true)
            .append(true)
            .open(&next_path)
        {
            self.active_path = next_path;
            self.writer = BufWriter::new(file);
            self.written = 0;
            let header = format!(
                "===== Corallum {} rolled part={} {} pid={} =====\n",
                self.prefix,
                self.part,
                Local::now().format("%Y-%m-%d %H:%M:%S%.3f"),
                self.pid
            );
            let _ = self.writer.write_all(header.as_bytes());
            self.written = header.len() as u64;
        }
    }
}

fn rotate_append_backups(dir: &Path, prefix: &str, max_backups: usize) {
    if max_backups == 0 {
        let _ = fs::remove_file(dir.join(format!("{prefix}.log")));
        return;
    }
    let oldest = dir.join(format!("{prefix}.log.{max_backups}"));
    let _ = fs::remove_file(&oldest);
    for idx in (1..max_backups).rev() {
        let from = dir.join(format!("{prefix}.log.{idx}"));
        let to = dir.join(format!("{prefix}.log.{}", idx + 1));
        if from.exists() {
            let _ = fs::rename(&from, &to);
        }
    }
    let active = dir.join(format!("{prefix}.log"));
    if active.exists() {
        let _ = fs::rename(&active, dir.join(format!("{prefix}.log.1")));
    }
}

fn make_log_path(dir: &Path, prefix: &str, stamp: &str, pid: u32, part: usize) -> PathBuf {
    let filename = if part == 0 {
        format!("{prefix}-{stamp}-pid{pid}.log")
    } else {
        format!("{prefix}-{stamp}-pid{pid}-part{part}.log")
    };
    dir.join(filename)
}

fn prune_old_logs(dir: &Path, prefix: &str, keep: usize) {
    let needle = format!("{prefix}-");
    let mut matching: Vec<(std::time::SystemTime, PathBuf)> = fs::read_dir(dir)
        .ok()
        .into_iter()
        .flatten()
        .flatten()
        .filter_map(|entry| {
            let path = entry.path();
            let name = path.file_name()?.to_string_lossy();
            if name.starts_with(&needle) && name.ends_with(".log") {
                let modified = entry
                    .metadata()
                    .and_then(|m| m.modified())
                    .unwrap_or(std::time::SystemTime::UNIX_EPOCH);
                Some((modified, path))
            } else {
                None
            }
        })
        .collect();
    if matching.len() <= keep {
        return;
    }
    matching.sort_by_key(|(mtime, _)| *mtime);
    let remove_count = matching.len().saturating_sub(keep);
    for (_, path) in matching.into_iter().take(remove_count) {
        let _ = fs::remove_file(path);
    }
}

struct LoggerState {
    dir: PathBuf,
    pid: u32,
    perf: Mutex<RollingStream>,
    runtime: Mutex<RollingStream>,
}

static LOGGER: OnceLock<Option<LoggerState>> = OnceLock::new();

/// Initialize both the performance and runtime diagnostic logs inside `log_dir`
/// using [`LogFileMode::Append`], and install a panic hook.
pub fn init(log_dir: &Path) -> Option<PathBuf> {
    init_with_mode(log_dir, LogFileMode::Append)
}

/// Initialize both the performance and runtime diagnostic logs inside `log_dir`
/// using the requested [`LogFileMode`], and install a panic hook that records
/// uncaught panics to the runtime log.
///
/// Safe to call more than once; only the first call opens the files.
/// Returns the active performance log file path if initialization succeeded.
pub fn init_with_mode(log_dir: &Path, mode: LogFileMode) -> Option<PathBuf> {
    LOGGER
        .get_or_init(|| {
            if fs::create_dir_all(log_dir).is_err() {
                return None;
            }
            let pid = std::process::id();
            let stamp = Local::now().format("%Y%m%d-%H%M%S").to_string();
            let perf = RollingStream::open(log_dir, "perf", mode, &stamp, pid)?;
            let runtime = RollingStream::open(log_dir, "corallum", mode, &stamp, pid)?;
            let perf_path = perf.active_path.clone();
            let runtime_path = runtime.active_path.clone();

            install_panic_hook();

            let state = LoggerState {
                dir: log_dir.to_path_buf(),
                pid,
                perf: Mutex::new(perf),
                runtime: Mutex::new(runtime),
            };
            let _ = (perf_path, runtime_path);
            Some(state)
        })
        .as_ref()
        .and_then(|s| s.perf.lock().ok().map(|p| p.active_path.clone()))
}

fn install_panic_hook() {
    let prev = std::panic::take_hook();
    std::panic::set_hook(Box::new(move |info| {
        let thread = std::thread::current();
        let tname = thread.name().unwrap_or("unnamed");
        let loc = info
            .location()
            .map(|l| format!("{}:{}:{}", l.file(), l.line(), l.column()))
            .unwrap_or_else(|| "unknown".to_string());
        let msg = format!("PANIC on thread '{tname}' at {loc}: {info}");
        app_error("panic", &msg);
        prev(info);
    }));
}

/// Directory containing all session log files, if initialized.
pub fn log_dir() -> Option<PathBuf> {
    LOGGER.get().and_then(Option::as_ref).map(|s| s.dir.clone())
}

/// Active performance log file path, if initialized.
pub fn log_path() -> Option<PathBuf> {
    LOGGER
        .get()
        .and_then(Option::as_ref)
        .and_then(|s| s.perf.lock().ok().map(|p| p.active_path.clone()))
}

/// Active daily runtime log file path, if initialized.
pub fn runtime_log_path() -> Option<PathBuf> {
    LOGGER
        .get()
        .and_then(Option::as_ref)
        .and_then(|s| s.runtime.lock().ok().map(|r| r.active_path.clone()))
}

/// Write a single timestamped line (with PID) to the performance log.
pub fn log(category: &str, message: impl AsRef<str>) {
    write_perf(category, message.as_ref(), true);
}

/// Write a pre-timed duration line to the performance log.
pub fn log_duration(category: &str, label: &str, duration_ms: u64, detail: Option<&str>) {
    let tag = severity_tag(duration_ms);
    let line = match detail {
        Some(extra) if !extra.is_empty() => format!("{tag}{label}: {duration_ms}ms | {extra}"),
        _ => format!("{tag}{label}: {duration_ms}ms"),
    };
    write_perf(category, &line, duration_ms >= FLUSH_THRESHOLD_MS);
}

/// Write a structured entry to the daily runtime diagnostic log (`corallum-*.log`).
pub fn app_log(level: LogLevel, category: &str, message: impl AsRef<str>) {
    let Some(Some(state)) = LOGGER.get() else {
        return;
    };
    let ts = Local::now().format("%H:%M:%S%.3f");
    let tid = std::thread::current().id();
    let line = format!(
        "{ts} [pid={}] [{tid:?}] [{}] [{category}] {}",
        state.pid,
        level.tag(),
        message.as_ref()
    );
    let mut guard = state
        .runtime
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    guard.write_line(&line, true);
}

/// Convenience helper for `[INFO]` runtime log entries.
pub fn app_info(category: &str, message: impl AsRef<str>) {
    app_log(LogLevel::Info, category, message);
}

/// Convenience helper for `[WARN]` runtime log entries.
pub fn app_warn(category: &str, message: impl AsRef<str>) {
    app_log(LogLevel::Warn, category, message);
}

/// Convenience helper for `[ERROR]` runtime log entries (flushed immediately).
pub fn app_error(category: &str, message: impl AsRef<str>) {
    app_log(LogLevel::Error, category, message);
}

fn severity_tag(duration_ms: u64) -> &'static str {
    if duration_ms >= FREEZE_THRESHOLD_MS {
        "[FREEZE] "
    } else if duration_ms >= SLOW_THRESHOLD_MS {
        "[SLOW] "
    } else {
        ""
    }
}

fn write_perf(category: &str, message: &str, flush: bool) {
    let Some(Some(state)) = LOGGER.get() else {
        return;
    };
    let ts = Local::now().format("%H:%M:%S%.3f");
    let tid = std::thread::current().id();
    let line = format!("{ts} [pid={}] [{tid:?}] [{category}] {message}", state.pid);
    let mut guard = state
        .perf
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    guard.write_line(&line, flush);
}

/// RAII timing span that emits a duration entry to `perf-*.log` when finished or dropped.
pub struct PerfSpan {
    category: &'static str,
    label: String,
    detail: Option<String>,
    min_ms: f64,
    started: Instant,
    finished: bool,
}

impl PerfSpan {
    /// Start a span that always logs its duration when ended.
    pub fn start(category: &'static str, label: impl Into<String>) -> Self {
        Self::start_threshold(category, label, 0.0)
    }

    /// Start a span that logs only if elapsed time is at least `min_ms`.
    pub fn start_threshold(category: &'static str, label: impl Into<String>, min_ms: f64) -> Self {
        Self {
            category,
            label: label.into(),
            detail: None,
            min_ms,
            started: Instant::now(),
            finished: false,
        }
    }

    /// Attach extra context (e.g. counts, cache hit/miss, filter key).
    pub fn set_detail(&mut self, detail: impl Into<String>) {
        self.detail = Some(detail.into());
    }

    /// Explicitly finish and log the span, returning elapsed milliseconds.
    pub fn finish(mut self) -> f64 {
        let elapsed_ms = self.started.elapsed().as_secs_f64() * 1000.0;
        self.emit(elapsed_ms);
        self.finished = true;
        elapsed_ms
    }

    fn emit(&self, elapsed_ms: f64) {
        if elapsed_ms < self.min_ms {
            return;
        }
        let whole_ms = elapsed_ms as u64;
        let tag = severity_tag(whole_ms);
        let msg = match &self.detail {
            Some(extra) if !extra.is_empty() => {
                format!("{tag}{}: {elapsed_ms:.1}ms | {extra}", self.label)
            }
            _ => format!("{tag}{}: {elapsed_ms:.1}ms", self.label),
        };
        write_perf(
            self.category,
            &msg,
            self.min_ms == 0.0 || whole_ms >= FLUSH_THRESHOLD_MS,
        );
    }
}

impl Drop for PerfSpan {
    fn drop(&mut self) {
        if !self.finished {
            let elapsed_ms = self.started.elapsed().as_secs_f64() * 1000.0;
            self.emit(elapsed_ms);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn severity_tags_match_thresholds() {
        assert_eq!(severity_tag(0), "");
        assert_eq!(severity_tag(49), "");
        assert_eq!(severity_tag(50), "[SLOW] ");
        assert_eq!(severity_tag(249), "[SLOW] ");
        assert_eq!(severity_tag(250), "[FREEZE] ");
    }

    #[test]
    fn perf_span_tracks_elapsed_without_panic() {
        let mut span = PerfSpan::start_threshold("test", "sample", 1000.0);
        span.set_detail("items=3");
        let elapsed = span.finish();
        assert!(elapsed >= 0.0);
    }

    #[test]
    fn make_log_path_includes_timestamp_and_pid() {
        let dir = Path::new("logs");
        assert_eq!(
            make_log_path(dir, "perf", "20261230-153000", 4242, 0),
            dir.join("perf-20261230-153000-pid4242.log")
        );
        assert_eq!(
            make_log_path(dir, "corallum", "20261230-153000", 4242, 2),
            dir.join("corallum-20261230-153000-pid4242-part2.log")
        );
    }

    #[test]
    fn prune_old_logs_keeps_only_newest_matching_prefix() {
        let dir = tempfile::tempdir().expect("temp log dir");
        for i in 0..5 {
            let p = dir
                .path()
                .join(format!("perf-20261230-10000{i}-pid{i}.log"));
            fs::write(&p, format!("log {i}")).expect("write");
            std::thread::sleep(std::time::Duration::from_millis(15));
        }
        let other = dir.path().join("corallum-20261230-100000-pid0.log");
        fs::write(&other, "keep").expect("write other");

        prune_old_logs(dir.path(), "perf", 2);

        let remaining: Vec<String> = fs::read_dir(dir.path())
            .expect("read dir")
            .flatten()
            .map(|e| e.file_name().to_string_lossy().into_owned())
            .collect();
        assert_eq!(
            remaining.iter().filter(|n| n.starts_with("perf-")).count(),
            2
        );
        assert!(
            remaining.contains(&"corallum-20261230-100000-pid0.log".to_string()),
            "different prefix must not be pruned"
        );
    }

    #[test]
    fn rotate_append_backups_shifts_and_caps_files() {
        let dir = tempfile::tempdir().expect("temp append dir");
        fs::write(dir.path().join("perf.log"), "active").unwrap();
        fs::write(dir.path().join("perf.log.1"), "old1").unwrap();
        fs::write(dir.path().join("perf.log.2"), "old2").unwrap();

        rotate_append_backups(dir.path(), "perf", 2);

        assert!(!dir.path().join("perf.log").exists());
        assert_eq!(
            fs::read_to_string(dir.path().join("perf.log.1")).unwrap(),
            "active"
        );
        assert_eq!(
            fs::read_to_string(dir.path().join("perf.log.2")).unwrap(),
            "old1"
        );
        assert!(!dir.path().join("perf.log.3").exists());

        // Zero backups deletes the active file directly.
        fs::write(dir.path().join("zero.log"), "drop").unwrap();
        rotate_append_backups(dir.path(), "zero", 0);
        assert!(!dir.path().join("zero.log").exists());
    }

    #[test]
    fn rolling_stream_opens_writes_and_rotates_in_both_modes() {
        let dir = tempfile::tempdir().expect("temp stream dir");
        let pid = std::process::id();

        let mut append = RollingStream::open(
            dir.path(),
            "perf",
            LogFileMode::Append,
            "20261231-000000",
            pid,
        )
        .expect("open append");
        append.write_line("hello append", true);
        append.written = MAX_LOG_BYTES;
        append.write_line("rolled line", true);
        assert!(dir.path().join("perf.log").is_file());
        assert!(dir.path().join("perf.log.1").is_file());

        let mut pid_stream = RollingStream::open(
            dir.path(),
            "corallum",
            LogFileMode::PidFile,
            "20261231-000000",
            pid,
        )
        .expect("open pidfile");
        pid_stream.write_line("hello pid", true);
        pid_stream.rotate();
        assert_eq!(pid_stream.part, 1);
        assert!(
            pid_stream
                .active_path
                .to_string_lossy()
                .contains("-part1.log")
        );

        assert_eq!(LogLevel::Info.tag(), "INFO");
        assert_eq!(LogLevel::Warn.tag(), "WARN");
        assert_eq!(LogLevel::Error.tag(), "ERROR");
    }

    #[test]
    fn logger_init_and_emit_helpers_write_perf_and_runtime_logs() {
        static TEST_DIR: OnceLock<tempfile::TempDir> = OnceLock::new();
        let dir = TEST_DIR.get_or_init(|| tempfile::tempdir().expect("static log dir"));

        let perf_path = init(dir.path()).expect("init logger");
        assert!(perf_path.is_file());
        let active_dir = log_dir().expect("active log dir");
        assert!(active_dir.is_dir());
        assert_eq!(log_path(), Some(perf_path.clone()));
        let rt_path = runtime_log_path().expect("runtime path");
        assert!(rt_path.is_file());

        log("unit", "explicit perf line");
        log_duration("unit", "fast_op", 5, None);
        log_duration("unit", "slow_op", 60, Some("rows=10"));
        app_info("unit", "info event");
        app_warn("unit", "warn event");
        app_error("unit", "error event");

        {
            let _dropped = PerfSpan::start("unit", "dropped_span");
        }
        let mut with_detail = PerfSpan::start("unit", "detail_span");
        with_detail.set_detail("k=v");
        let elapsed = with_detail.finish();
        assert!(elapsed >= 0.0);

        let perf_text = fs::read_to_string(&perf_path).expect("read perf");
        assert!(perf_text.contains("explicit perf line"));
        assert!(perf_text.contains("slow_op: 60ms | rows=10"));
        assert!(perf_text.contains("dropped_span:"));
        assert!(perf_text.contains("detail_span:"));

        let rt_text = fs::read_to_string(&rt_path).expect("read runtime");
        assert!(rt_text.contains("[INFO] [unit] info event"));
        assert!(rt_text.contains("[WARN] [unit] warn event"));
        assert!(rt_text.contains("[ERROR] [unit] error event"));
    }
}
