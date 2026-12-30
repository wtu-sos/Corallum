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

/// Rotate an active log file when it grows beyond 5 MiB during a session.
const MAX_LOG_BYTES: u64 = 5 * 1024 * 1024;
/// Maximum number of session log files retained per stream (`perf-*` / `corallum-*`).
const MAX_LOG_FILES: usize = 10;
/// Flag spans taking at least this many milliseconds as `[SLOW]`.
const SLOW_THRESHOLD_MS: u64 = 50;
/// Flag spans taking at least this many milliseconds as `[FREEZE]`.
const FREEZE_THRESHOLD_MS: u64 = 250;
/// Flush performance log immediately for spans taking at least this many milliseconds.
const FLUSH_THRESHOLD_MS: u64 = 20;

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
    stamp: String,
    pid: u32,
    part: usize,
    active_path: PathBuf,
    written: u64,
    writer: BufWriter<File>,
}

impl RollingStream {
    fn open(dir: &Path, prefix: &'static str, stamp: &str, pid: u32) -> Option<Self> {
        prune_old_logs(dir, prefix, MAX_LOG_FILES.saturating_sub(1));
        let path = make_log_path(dir, prefix, stamp, pid, 0);
        let file = OpenOptions::new()
            .create(true)
            .append(true)
            .open(&path)
            .ok()?;
        let mode = if cfg!(debug_assertions) {
            "debug"
        } else {
            "release"
        };
        let mut writer = BufWriter::new(file);
        let header = format!(
            "===== Corallum {prefix} session start {} pid={pid} mode={mode} os={}-{} =====\n",
            Local::now().format("%Y-%m-%d %H:%M:%S%.3f"),
            std::env::consts::OS,
            std::env::consts::ARCH,
        );
        let _ = writer.write_all(header.as_bytes());
        let _ = writer.flush();
        Some(Self {
            dir: dir.to_path_buf(),
            prefix,
            stamp: stamp.to_string(),
            pid,
            part: 0,
            active_path: path,
            written: header.len() as u64,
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
        self.part += 1;
        prune_old_logs(&self.dir, self.prefix, MAX_LOG_FILES.saturating_sub(1));
        let next_path = make_log_path(&self.dir, self.prefix, &self.stamp, self.pid, self.part);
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

/// Initialize both the rolling performance log (`perf-*.log`) and daily runtime
/// diagnostic log (`corallum-*.log`) inside `log_dir`, and install a panic hook
/// that records uncaught panics to the runtime log.
///
/// Safe to call more than once; only the first call opens the files.
/// Returns the active performance log file path if initialization succeeded.
pub fn init(log_dir: &Path) -> Option<PathBuf> {
    LOGGER
        .get_or_init(|| {
            if fs::create_dir_all(log_dir).is_err() {
                return None;
            }
            let pid = std::process::id();
            let stamp = Local::now().format("%Y%m%d-%H%M%S").to_string();
            let perf = RollingStream::open(log_dir, "perf", &stamp, pid)?;
            let runtime = RollingStream::open(log_dir, "corallum", &stamp, pid)?;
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
}
