//! Lightweight structured timing log for diagnosing startup, Git, and UI hitches.
//!
//! Writes line-buffered entries to `<log_dir>/perf.log` (rotating to `perf.log.1`
//! when the file exceeds [`MAX_LOG_BYTES`] on startup). Zero external
//! dependencies and zero `unsafe` code.

use std::fs::{self, File, OpenOptions};
use std::io::{BufWriter, Write};
use std::path::{Path, PathBuf};
use std::sync::{Mutex, OnceLock};
use std::time::Instant;

use chrono::Local;

/// Rotate `perf.log` when it grows beyond 5 MiB at process start.
const MAX_LOG_BYTES: u64 = 5 * 1024 * 1024;
/// Flag spans taking at least this many milliseconds as `[SLOW]`.
const SLOW_THRESHOLD_MS: u64 = 50;
/// Flag spans taking at least this many milliseconds as `[FREEZE]`.
const FREEZE_THRESHOLD_MS: u64 = 250;
/// Flush immediately for spans taking at least this many milliseconds.
const FLUSH_THRESHOLD_MS: u64 = 20;

struct PerfLogger {
    path: PathBuf,
    writer: Mutex<BufWriter<File>>,
}

static LOGGER: OnceLock<Option<PerfLogger>> = OnceLock::new();

/// Initialize the global performance log file inside `log_dir`.
///
/// Safe to call more than once; only the first call opens the file.
/// Returns the resolved log file path if initialization succeeded.
pub fn init(log_dir: &Path) -> Option<PathBuf> {
    LOGGER
        .get_or_init(|| {
            if fs::create_dir_all(log_dir).is_err() {
                return None;
            }
            let path = log_dir.join("perf.log");
            if let Ok(meta) = fs::metadata(&path)
                && meta.len() >= MAX_LOG_BYTES
            {
                let backup = log_dir.join("perf.log.1");
                let _ = fs::rename(&path, backup);
            }
            let file = OpenOptions::new()
                .create(true)
                .append(true)
                .open(&path)
                .ok()?;
            let mut writer = BufWriter::new(file);
            let mode = if cfg!(debug_assertions) {
                "debug"
            } else {
                "release"
            };
            let _ = writeln!(
                writer,
                "\n===== Corallum session start {} pid={} mode={} =====",
                Local::now().format("%Y-%m-%d %H:%M:%S%.3f"),
                std::process::id(),
                mode
            );
            let _ = writer.flush();
            Some(PerfLogger {
                path,
                writer: Mutex::new(writer),
            })
        })
        .as_ref()
        .map(|logger| logger.path.clone())
}

/// Active performance log file path, if initialized.
pub fn log_path() -> Option<PathBuf> {
    LOGGER
        .get()
        .and_then(Option::as_ref)
        .map(|logger| logger.path.clone())
}

/// Write a single timestamped line to the performance log.
pub fn log(category: &str, message: impl AsRef<str>) {
    write_entry(category, message.as_ref(), true);
}

/// Write a pre-timed duration line (for operations already measured elsewhere).
pub fn log_duration(category: &str, label: &str, duration_ms: u64, detail: Option<&str>) {
    let tag = severity_tag(duration_ms);
    let line = match detail {
        Some(extra) if !extra.is_empty() => format!("{tag}{label}: {duration_ms}ms | {extra}"),
        _ => format!("{tag}{label}: {duration_ms}ms"),
    };
    write_entry(category, &line, duration_ms >= FLUSH_THRESHOLD_MS);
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

fn write_entry(category: &str, message: &str, flush: bool) {
    let Some(Some(logger)) = LOGGER.get() else {
        return;
    };
    let ts = Local::now().format("%H:%M:%S%.3f");
    let tid = std::thread::current().id();
    let mut guard = logger
        .writer
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    let _ = writeln!(guard, "{ts} [{tid:?}] [{category}] {message}");
    if flush {
        let _ = guard.flush();
    }
}

/// RAII timing span that emits a duration entry when finished or dropped.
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
        write_entry(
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
}
