//! Diff retrieval and unified-diff parsing.
//!
//! The core layer keeps its own UI-agnostic diff model so that later
//! milestones (line/hunk staging and `git apply`) can reuse the exact raw line
//! and line-ending information. The UI layer converts [`FileDiff::raw_patch`]
//! into `gpui-component` diff documents for virtualized rendering.

use std::collections::HashMap;
use std::fs::File;
use std::io::Read;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use crate::cli::{CliError, CliRequest, CliRunner};
use crate::gix_repo::GixRepo;

/// Default maximum rendered patch bytes per file before truncation.
pub const DEFAULT_MAX_DIFF_BYTES: usize = 2 * 1024 * 1024;
/// Default maximum patch lines per file before truncation.
pub const DEFAULT_MAX_DIFF_LINES: usize = 20_000;

/// Git-style change status for a file in a diff.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum FileDiffStatus {
    /// Newly created file.
    Added,
    /// Modified existing file.
    Modified,
    /// Deleted file.
    Deleted,
    /// Renamed file.
    Renamed,
    /// Copied file.
    Copied,
    /// File type changed (e.g. regular file ↔ symlink).
    TypeChanged,
    /// Unmerged / conflicted path.
    Unmerged,
    /// Unknown status.
    Unknown,
}

/// Kind of one line inside a unified diff hunk.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum DiffLineKind {
    /// Unchanged context line.
    Context,
    /// Added line.
    Added,
    /// Removed line.
    Removed,
    /// `\ No newline at end of file` marker line.
    NoNewlineMarker,
}

/// Exact line ending bytes observed on a diff line.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum LineEnding {
    /// Unix `\n`.
    Lf,
    /// Windows `\r\n`.
    CrLf,
    /// No trailing newline.
    None,
}

/// One line in a unified diff hunk.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DiffLine {
    /// Line kind (`Context` / `Added` / `Removed` / `NoNewlineMarker`).
    pub kind: DiffLineKind,
    /// 1-based old file line number (for context and removed lines).
    pub old_lineno: Option<u32>,
    /// 1-based new file line number (for context and added lines).
    pub new_lineno: Option<u32>,
    /// Line content without its trailing line-ending bytes.
    pub content: String,
    /// Exact original line ending for this line.
    pub line_ending: LineEnding,
}

/// A single unified diff hunk.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DiffHunk {
    /// Full hunk header line (e.g. `@@ -1,3 +1,4 @@ fn main()`).
    pub header: String,
    /// Old start line from the header.
    pub old_start: u32,
    /// Old line count declared in the header.
    pub old_lines: u32,
    /// New start line from the header.
    pub new_start: u32,
    /// New line count declared in the header.
    pub new_lines: u32,
    /// Parsed hunk lines.
    pub lines: Vec<DiffLine>,
}

/// Parsed unified diff for a single file.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct FileDiff {
    /// Original path (absent for added files).
    pub old_path: Option<PathBuf>,
    /// New path (absent for deleted files).
    pub new_path: Option<PathBuf>,
    /// Change status.
    pub status: FileDiffStatus,
    /// `true` when Git reported a binary diff.
    pub is_binary: bool,
    /// `true` when the diff was truncated due to configured size/line limits.
    pub is_truncated: bool,
    /// Original file mode when reported.
    pub old_mode: Option<u32>,
    /// New file mode when reported.
    pub new_mode: Option<u32>,
    /// Parsed hunks (empty for binary or pure rename/delete).
    pub hunks: Vec<DiffHunk>,
    /// Raw unified patch text (processed portion if truncated), ready to pass
    /// to a patch renderer.
    pub raw_patch: String,
}

impl FileDiff {
    /// Best display path for this diff.
    pub fn display_path(&self) -> String {
        self.new_path
            .as_ref()
            .or(self.old_path.as_ref())
            .map(|path| path.display().to_string())
            .unwrap_or_default()
    }

    /// Number of added lines across hunks.
    pub fn additions(&self) -> usize {
        self.hunks
            .iter()
            .flat_map(|hunk| hunk.lines.iter())
            .filter(|line| line.kind == DiffLineKind::Added)
            .count()
    }

    /// Number of removed lines across hunks.
    pub fn deletions(&self) -> usize {
        self.hunks
            .iter()
            .flat_map(|hunk| hunk.lines.iter())
            .filter(|line| line.kind == DiffLineKind::Removed)
            .count()
    }
}

/// One changed file entry inside a commit.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CommitFileChange {
    /// New/current path relative to the repository root.
    pub path: String,
    /// Original path for renames/copies.
    pub old_path: Option<String>,
    /// Change status.
    pub status: FileDiffStatus,
    /// Added line count from `--numstat`.
    pub additions: usize,
    /// Deleted line count from `--numstat`.
    pub deletions: usize,
    /// Whether `--numstat` reported a binary file (`-`).
    pub is_binary: bool,
}

/// Size/line limits controlling diff truncation.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct DiffLimits {
    /// Maximum patch bytes per file.
    pub max_bytes: usize,
    /// Maximum patch lines per file.
    pub max_lines: usize,
}

impl Default for DiffLimits {
    fn default() -> Self {
        Self {
            max_bytes: DEFAULT_MAX_DIFF_BYTES,
            max_lines: DEFAULT_MAX_DIFF_LINES,
        }
    }
}

/// Options controlling a diff request.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct DiffOptions {
    /// Disable truncation and load the full diff.
    pub force_full: bool,
    /// Truncation limits.
    pub limits: DiffLimits,
}

impl DiffOptions {
    /// Default options (truncation enabled).
    pub fn new() -> Self {
        Self::default()
    }

    /// Options that bypass truncation.
    pub fn force_full() -> Self {
        Self {
            force_full: true,
            ..Self::default()
        }
    }
}

/// Errors produced by diff operations.
#[derive(Debug, thiserror::Error)]
pub enum DiffError {
    /// A Git CLI command failed.
    #[error(transparent)]
    Cli(#[from] CliError),
    /// A repository/object lookup failed.
    #[error("repository error: {0}")]
    Repository(String),
    /// Reading a working tree file failed.
    #[error("failed to read {}: {source}", .path.display())]
    Io {
        /// The file path that failed to read.
        path: PathBuf,
        /// Underlying I/O error.
        #[source]
        source: std::io::Error,
    },
    /// A path was invalid or escaped the repository root.
    #[error("invalid path: {0}")]
    InvalidPath(String),
}

/// Parse a unified/Git patch into one [`FileDiff`] per file section.
///
/// Exact line endings (`\r\n`, `\n`, or none) are preserved per line, binary
/// markers are detected, and sections exceeding `options.limits` (unless
/// `force_full`) are truncated with `is_truncated = true`.
pub fn parse_unified_patch(patch: &str, options: &DiffOptions) -> Vec<FileDiff> {
    let mut files = Vec::new();
    let mut builder: Option<SectionBuilder> = None;
    let mut in_binary_payload = false;

    for raw_line in patch.split_inclusive('\n') {
        if raw_line.starts_with("diff --git ") {
            if let Some(finished) = builder.take() {
                files.push(finished.finish());
            }
            in_binary_payload = false;
            let mut section = SectionBuilder::new(options);
            section.process_line(raw_line);
            builder = Some(section);
            continue;
        }
        let Some(section) = builder.as_mut() else {
            if raw_line.trim().is_empty() {
                continue;
            }
            // Plain unified diff without `diff --git` header.
            let mut fresh = SectionBuilder::new(options);
            fresh.process_line(raw_line);
            builder = Some(fresh);
            continue;
        };
        if section.truncated {
            continue;
        }
        if in_binary_payload {
            continue;
        }
        if !section.push_raw_if_within_limits(raw_line) {
            continue;
        }
        if raw_line.trim_end_matches(['\r', '\n']) == "GIT binary patch" {
            section.is_binary = true;
            in_binary_payload = true;
            continue;
        }
        section.process_after_raw(raw_line);
    }

    if let Some(finished) = builder.take() {
        files.push(finished.finish());
    }
    files
}

struct HunkBuilder {
    header: String,
    old_start: u32,
    old_lines: u32,
    new_start: u32,
    new_lines: u32,
    old_seen: u32,
    new_seen: u32,
    next_old: u32,
    next_new: u32,
    lines: Vec<DiffLine>,
}

impl HunkBuilder {
    fn complete(&self) -> bool {
        self.old_seen >= self.old_lines && self.new_seen >= self.new_lines
    }

    fn finish(self) -> DiffHunk {
        DiffHunk {
            header: self.header,
            old_start: self.old_start,
            old_lines: self.old_lines,
            new_start: self.new_start,
            new_lines: self.new_lines,
            lines: self.lines,
        }
    }
}

struct SectionBuilder {
    options: DiffOptions,
    raw: String,
    line_count: usize,
    truncated: bool,
    diff_git_old: Option<String>,
    diff_git_new: Option<String>,
    header_old: Option<String>,
    header_new: Option<String>,
    header_old_is_null: bool,
    header_new_is_null: bool,
    rename_from: Option<String>,
    rename_to: Option<String>,
    copy_from: Option<String>,
    copy_to: Option<String>,
    is_new: bool,
    is_deleted: bool,
    is_renamed: bool,
    is_copied: bool,
    is_binary: bool,
    old_mode: Option<u32>,
    new_mode: Option<u32>,
    hunks: Vec<DiffHunk>,
    current_hunk: Option<HunkBuilder>,
}

impl SectionBuilder {
    fn new(options: &DiffOptions) -> Self {
        Self {
            options: *options,
            raw: String::new(),
            line_count: 0,
            truncated: false,
            diff_git_old: None,
            diff_git_new: None,
            header_old: None,
            header_new: None,
            header_old_is_null: false,
            header_new_is_null: false,
            rename_from: None,
            rename_to: None,
            copy_from: None,
            copy_to: None,
            is_new: false,
            is_deleted: false,
            is_renamed: false,
            is_copied: false,
            is_binary: false,
            old_mode: None,
            new_mode: None,
            hunks: Vec::new(),
            current_hunk: None,
        }
    }

    /// Append `raw_line` to the section's raw patch unless doing so would
    /// exceed the configured limits (marks the section truncated instead).
    fn push_raw_if_within_limits(&mut self, raw_line: &str) -> bool {
        if !self.options.force_full {
            let limits = self.options.limits;
            if self.line_count >= limits.max_lines
                || self.raw.len().saturating_add(raw_line.len()) > limits.max_bytes
            {
                self.truncated = true;
                return false;
            }
        }
        self.raw.push_str(raw_line);
        self.line_count += 1;
        true
    }

    /// Process the very first `diff --git` line of a section.
    fn process_line(&mut self, raw_line: &str) {
        if !self.push_raw_if_within_limits(raw_line) {
            return;
        }
        let (line, _ending) = split_line_ending(raw_line);
        let (old, new) = parse_diff_git_header(line);
        self.diff_git_old = old;
        self.diff_git_new = new;
    }

    /// Classify a raw line that has already been appended to `self.raw`.
    fn process_after_raw(&mut self, raw_line: &str) {
        let (line, ending) = split_line_ending(raw_line);

        // Content lines inside an unfinished hunk (or a no-newline marker
        // belonging to the current hunk) take precedence over header prefixes
        // such as `---` / `+++`, which can also start removed/added lines.
        if self.current_hunk.is_some() {
            let is_marker = line.starts_with('\\');
            let first = line.chars().next();
            let is_hunk_line = matches!(first, Some(' ' | '+' | '-'));
            if is_marker || (is_hunk_line && !self.current_hunk.as_ref().unwrap().complete()) {
                self.push_hunk_line(line, first, ending);
                return;
            }
            // Header line or next hunk: finalize the previous hunk first.
            if let Some(hunk) = self.current_hunk.take() {
                self.hunks.push(hunk.finish());
            }
        }

        if let Some(rest) = line.strip_prefix("new file mode ") {
            self.is_new = true;
            self.new_mode = parse_mode(rest);
        } else if let Some(rest) = line.strip_prefix("deleted file mode ") {
            self.is_deleted = true;
            self.old_mode = parse_mode(rest);
        } else if let Some(rest) = line.strip_prefix("old mode ") {
            self.old_mode = parse_mode(rest);
        } else if let Some(rest) = line.strip_prefix("new mode ") {
            self.new_mode = parse_mode(rest);
        } else if let Some(rest) = line.strip_prefix("rename from ") {
            self.is_renamed = true;
            self.rename_from = Some(unquote_git_path(rest));
        } else if let Some(rest) = line.strip_prefix("rename to ") {
            self.is_renamed = true;
            self.rename_to = Some(unquote_git_path(rest));
        } else if let Some(rest) = line.strip_prefix("copy from ") {
            self.is_copied = true;
            self.copy_from = Some(unquote_git_path(rest));
        } else if let Some(rest) = line.strip_prefix("copy to ") {
            self.is_copied = true;
            self.copy_to = Some(unquote_git_path(rest));
        } else if let Some(rest) = line.strip_prefix("--- ") {
            if rest.trim() == "/dev/null" {
                self.header_old_is_null = true;
            } else {
                self.header_old = Some(strip_side_prefix(rest, "a/"));
            }
        } else if let Some(rest) = line.strip_prefix("+++ ") {
            if rest.trim() == "/dev/null" {
                self.header_new_is_null = true;
            } else {
                self.header_new = Some(strip_side_prefix(rest, "b/"));
            }
        } else if (line.starts_with("Binary files ") && line.ends_with(" differ"))
            || line == "GIT binary patch"
        {
            self.is_binary = true;
        } else if line.starts_with("@@ ")
            && let Some((old_start, old_lines, new_start, new_lines)) = parse_hunk_header(line)
        {
            self.current_hunk = Some(HunkBuilder {
                header: line.to_string(),
                old_start,
                old_lines,
                new_start,
                new_lines,
                old_seen: 0,
                new_seen: 0,
                next_old: old_start,
                next_new: new_start,
                lines: Vec::new(),
            });
        }
    }

    fn push_hunk_line(&mut self, line: &str, first: Option<char>, ending: LineEnding) {
        let Some(hunk) = self.current_hunk.as_mut() else {
            return;
        };
        let Some(first) = first else {
            return;
        };
        match first {
            '\\' => {
                hunk.lines.push(DiffLine {
                    kind: DiffLineKind::NoNewlineMarker,
                    old_lineno: None,
                    new_lineno: None,
                    content: line.to_string(),
                    line_ending: ending,
                });
            }
            ' ' => {
                let content = line[1..].to_string();
                hunk.lines.push(DiffLine {
                    kind: DiffLineKind::Context,
                    old_lineno: Some(hunk.next_old),
                    new_lineno: Some(hunk.next_new),
                    content,
                    line_ending: ending,
                });
                hunk.next_old += 1;
                hunk.next_new += 1;
                hunk.old_seen += 1;
                hunk.new_seen += 1;
            }
            '+' => {
                let content = line[1..].to_string();
                hunk.lines.push(DiffLine {
                    kind: DiffLineKind::Added,
                    old_lineno: None,
                    new_lineno: Some(hunk.next_new),
                    content,
                    line_ending: ending,
                });
                hunk.next_new += 1;
                hunk.new_seen += 1;
            }
            '-' => {
                let content = line[1..].to_string();
                hunk.lines.push(DiffLine {
                    kind: DiffLineKind::Removed,
                    old_lineno: Some(hunk.next_old),
                    new_lineno: None,
                    content,
                    line_ending: ending,
                });
                hunk.next_old += 1;
                hunk.old_seen += 1;
            }
            _ => {}
        }
    }

    fn finish(mut self) -> FileDiff {
        if let Some(hunk) = self.current_hunk.take() {
            self.hunks.push(hunk.finish());
        }

        let diff_git_old = self.diff_git_old.take();
        let diff_git_new = self.diff_git_new.take();

        let (status, old_path, new_path) = if self.is_renamed {
            (
                FileDiffStatus::Renamed,
                self.rename_from.or(self.header_old).or(diff_git_old),
                self.rename_to.or(self.header_new).or(diff_git_new),
            )
        } else if self.is_copied {
            (
                FileDiffStatus::Copied,
                self.copy_from.or(self.header_old).or(diff_git_old),
                self.copy_to.or(self.header_new).or(diff_git_new),
            )
        } else if self.is_new || self.header_old_is_null {
            (
                FileDiffStatus::Added,
                None,
                self.header_new.or(diff_git_new),
            )
        } else if self.is_deleted || self.header_new_is_null {
            (
                FileDiffStatus::Deleted,
                self.header_old.or(diff_git_old),
                None,
            )
        } else {
            let old = self.header_old.or(diff_git_old);
            let new = self.header_new.or(diff_git_new);
            let status = match (self.old_mode, self.new_mode) {
                (Some(old_mode), Some(new_mode))
                    if (old_mode & 0o170000) != (new_mode & 0o170000) =>
                {
                    FileDiffStatus::TypeChanged
                }
                _ => FileDiffStatus::Modified,
            };
            (status, old, new)
        };

        let (old_path, new_path) = match status {
            FileDiffStatus::Added => (None, new_path.or(old_path)),
            FileDiffStatus::Deleted => (old_path.or(new_path), None),
            _ => {
                let old = old_path.or_else(|| new_path.clone());
                let new = new_path.or_else(|| old.clone());
                (old, new)
            }
        };

        FileDiff {
            old_path: old_path.map(PathBuf::from),
            new_path: new_path.map(PathBuf::from),
            status,
            is_binary: self.is_binary,
            is_truncated: self.truncated,
            old_mode: self.old_mode,
            new_mode: self.new_mode,
            hunks: if self.is_binary {
                Vec::new()
            } else {
                self.hunks
            },
            raw_patch: self.raw,
        }
    }
}

fn split_line_ending(raw_line: &str) -> (&str, LineEnding) {
    if let Some(stripped) = raw_line.strip_suffix("\r\n") {
        (stripped, LineEnding::CrLf)
    } else if let Some(stripped) = raw_line.strip_suffix('\n') {
        (stripped, LineEnding::Lf)
    } else {
        (raw_line, LineEnding::None)
    }
}

fn parse_mode(raw: &str) -> Option<u32> {
    u32::from_str_radix(raw.trim(), 8).ok()
}

fn parse_diff_git_header(line: &str) -> (Option<String>, Option<String>) {
    let Some(rest) = line.strip_prefix("diff --git ") else {
        return (None, None);
    };
    if let Some(stripped) = rest.strip_prefix("a/")
        && let Some(split) = stripped.rfind(" b/")
    {
        let old = &stripped[..split];
        let new = &stripped[split + 3..];
        return (Some(unquote_git_path(old)), Some(unquote_git_path(new)));
    }
    (None, None)
}

fn unquote_git_path(raw: &str) -> String {
    let raw = raw.trim();
    if raw.len() >= 2 && raw.starts_with('"') && raw.ends_with('"') {
        let inner = &raw[1..raw.len() - 1];
        let mut out = String::with_capacity(inner.len());
        let mut chars = inner.chars();
        while let Some(ch) = chars.next() {
            if ch == '\\' {
                match chars.next() {
                    Some('n') => out.push('\n'),
                    Some('t') => out.push('\t'),
                    Some('r') => out.push('\r'),
                    Some('"') => out.push('"'),
                    Some('\\') => out.push('\\'),
                    Some(other) => out.push(other),
                    None => {}
                }
            } else {
                out.push(ch);
            }
        }
        out
    } else {
        raw.to_string()
    }
}

fn strip_side_prefix(raw: &str, expected: &str) -> String {
    let raw = raw.trim_end_matches('\t');
    let unquoted = unquote_git_path(raw);
    unquoted
        .strip_prefix(expected)
        .map(str::to_string)
        .unwrap_or(unquoted)
}

fn parse_hunk_header(line: &str) -> Option<(u32, u32, u32, u32)> {
    let rest = line.strip_prefix("@@ -")?;
    let (old_part, rest) = rest.split_once(" +")?;
    let new_part = rest.split(" @@").next()?;
    let (old_start, old_lines) = parse_range(old_part)?;
    let (new_start, new_lines) = parse_range(new_part)?;
    Some((old_start, old_lines, new_start, new_lines))
}

fn parse_range(part: &str) -> Option<(u32, u32)> {
    if let Some((start, count)) = part.split_once(',') {
        Some((start.parse().ok()?, count.parse().ok()?))
    } else {
        Some((part.parse().ok()?, 1))
    }
}

/// Retrieve the unstaged diff for `path` (`git diff -- <path>`).
pub fn unstaged_file_diff(
    runner: &CliRunner,
    repo_path: &Path,
    path: &str,
    options: &DiffOptions,
) -> Result<FileDiff, DiffError> {
    let output = runner.run(CliRequest::read(
        repo_path.to_path_buf(),
        ["diff", "--no-ext-diff", "--no-color", "-M", "--", path],
    ))?;
    Ok(single_file_diff(&output.stdout, path, options))
}

/// Retrieve the staged diff for `path` (`git diff --cached -- <path>`).
pub fn staged_file_diff(
    runner: &CliRunner,
    repo_path: &Path,
    path: &str,
    options: &DiffOptions,
) -> Result<FileDiff, DiffError> {
    let output = runner.run(CliRequest::read(
        repo_path.to_path_buf(),
        [
            "diff",
            "--cached",
            "--no-ext-diff",
            "--no-color",
            "-M",
            "--",
            path,
        ],
    ))?;
    Ok(single_file_diff(&output.stdout, path, options))
}

/// Build a synthesized added-file diff for an untracked working tree file.
pub fn untracked_file_diff(
    work_dir: &Path,
    relative_path: &str,
    options: &DiffOptions,
) -> Result<FileDiff, DiffError> {
    let full_path = work_dir.join(relative_path);
    let metadata = std::fs::metadata(&full_path).map_err(|source| DiffError::Io {
        path: full_path.clone(),
        source,
    })?;
    let limits = options.limits;
    let truncated_by_size = !options.force_full && metadata.len() > limits.max_bytes as u64;

    let data = if truncated_by_size {
        let mut file = File::open(&full_path).map_err(|source| DiffError::Io {
            path: full_path.clone(),
            source,
        })?;
        let mut prefix = Vec::with_capacity(limits.max_bytes.min(1024 * 1024));
        file.by_ref()
            .take(limits.max_bytes as u64)
            .read_to_end(&mut prefix)
            .map_err(|source| DiffError::Io {
                path: full_path.clone(),
                source,
            })?;
        prefix
    } else {
        std::fs::read(&full_path).map_err(|source| DiffError::Io {
            path: full_path.clone(),
            source,
        })?
    };

    // Git's heuristic: a NUL byte in the first 8000 bytes marks a binary file.
    let is_binary = data.iter().take(8000).any(|byte| *byte == 0);
    if is_binary {
        return Ok(FileDiff {
            old_path: None,
            new_path: Some(PathBuf::from(relative_path)),
            status: FileDiffStatus::Added,
            is_binary: true,
            is_truncated: false,
            old_mode: None,
            new_mode: Some(0o100_644),
            hunks: Vec::new(),
            raw_patch: String::new(),
        });
    }

    let text = String::from_utf8_lossy(&data);
    let mut lines: Vec<DiffLine> = Vec::new();
    let mut body = String::with_capacity(text.len().min(limits.max_bytes) + 64);
    let mut emitted_lines = 0usize;
    let mut missing_trailing_newline = false;
    let mut cut_early = false;
    for piece in text.split_inclusive('\n') {
        if !options.force_full && emitted_lines >= limits.max_lines {
            cut_early = true;
            break;
        }
        body.push('+');
        body.push_str(piece);
        let (content, ending) = if piece.ends_with('\n') {
            split_line_ending(piece)
        } else {
            // Unterminated final line: close the patch line and emit Git's
            // marker so the missing newline is explicit.
            body.push('\n');
            missing_trailing_newline = true;
            (piece, LineEnding::Lf)
        };
        emitted_lines += 1;
        lines.push(DiffLine {
            kind: DiffLineKind::Added,
            old_lineno: None,
            new_lineno: Some(emitted_lines as u32),
            content: content.to_string(),
            line_ending: ending,
        });
    }
    if missing_trailing_newline {
        let marker = r"\ No newline at end of file";
        body.push_str(marker);
        body.push('\n');
        lines.push(DiffLine {
            kind: DiffLineKind::NoNewlineMarker,
            old_lineno: None,
            new_lineno: None,
            content: marker.to_string(),
            line_ending: LineEnding::Lf,
        });
    }

    let is_truncated = truncated_by_size || cut_early;
    let mut patch = String::with_capacity(body.len() + relative_path.len() * 3 + 96);
    patch.push_str("diff --git a/");
    patch.push_str(relative_path);
    patch.push_str(" b/");
    patch.push_str(relative_path);
    patch.push_str("\nnew file mode 100644\n--- /dev/null\n+++ b/");
    patch.push_str(relative_path);
    patch.push('\n');
    let mut hunks = Vec::new();
    if emitted_lines > 0 {
        let header = format!("@@ -0,0 +1,{emitted_lines} @@");
        patch.push_str(&header);
        patch.push('\n');
        patch.push_str(&body);
        hunks.push(DiffHunk {
            header,
            old_start: 0,
            old_lines: 0,
            new_start: 1,
            new_lines: emitted_lines as u32,
            lines,
        });
    }

    Ok(FileDiff {
        old_path: None,
        new_path: Some(PathBuf::from(relative_path)),
        status: FileDiffStatus::Added,
        is_binary: false,
        is_truncated,
        old_mode: None,
        new_mode: Some(0o100_644),
        hunks,
        raw_patch: patch,
    })
}

/// Fast in-process single-file commit diff powered directly by `gix` + `similar`
/// (zero `git.exe` subprocesses).
///
/// Returns `Ok(None)` when the file cannot be handled purely by direct path
/// lookup (e.g. renames/copies or submodules), allowing callers to fall back to
/// `git diff`.
pub fn commit_file_diff_gix(
    gix_repo: &GixRepo,
    commit_id: &str,
    path: &str,
    options: &DiffOptions,
) -> Result<Option<FileDiff>, crate::gix_repo::RepoError> {
    use crate::gix_repo::RepoError;

    let mut repo = gix_repo.inner().to_thread_local();
    repo.object_cache_size_if_unset(4 * 1024 * 1024);
    let clean_path = path.trim().trim_matches('/').replace('\\', "/");
    let oid = gix::ObjectId::from_hex(commit_id.trim().as_bytes())
        .map_err(|_| RepoError::InvalidOid(commit_id.to_string()))?;
    let commit = repo.find_commit(oid)?;
    let commit_tree = commit.tree()?;
    let parent_tree = match commit.parent_ids().next() {
        Some(parent_id) => repo.find_commit(parent_id)?.tree()?,
        None => repo.empty_tree(),
    };

    let read_entry = |tree: &gix::Tree<'_>| -> Result<Option<(u32, Vec<u8>)>, RepoError> {
        let Some(entry) = tree.lookup_entry_by_path(clean_path.as_str())? else {
            return Ok(None);
        };
        if entry.mode().is_tree() || entry.mode().is_commit() {
            return Ok(None);
        }
        let obj = entry.object()?;
        if obj.kind != gix::object::Kind::Blob {
            return Ok(None);
        }
        Ok(Some((entry.mode().value() as u32, obj.data.to_vec())))
    };

    let old_opt = read_entry(&parent_tree)?;
    let new_opt = read_entry(&commit_tree)?;
    if old_opt.is_none() && new_opt.is_none() {
        return Ok(None);
    }

    let (status, old_bytes, new_bytes, old_mode, new_mode) = match (old_opt, new_opt) {
        (None, Some((nm, nb))) => (FileDiffStatus::Added, Vec::new(), nb, None, Some(nm)),
        (Some((om, ob)), None) => (FileDiffStatus::Deleted, ob, Vec::new(), Some(om), None),
        (Some((om, ob)), Some((nm, nb))) => (FileDiffStatus::Modified, ob, nb, Some(om), Some(nm)),
        (None, None) => return Ok(None),
    };

    // Binary check (first 8 KiB).
    let is_binary = old_bytes.iter().take(8000).any(|b| *b == 0)
        || new_bytes.iter().take(8000).any(|b| *b == 0);
    if is_binary {
        return Ok(Some(FileDiff {
            old_path: (status != FileDiffStatus::Added).then(|| PathBuf::from(&clean_path)),
            new_path: (status != FileDiffStatus::Deleted).then(|| PathBuf::from(&clean_path)),
            old_mode,
            new_mode,
            status,
            is_binary: true,
            is_truncated: false,
            hunks: Vec::new(),
            raw_patch: String::new(),
        }));
    }

    // Large file guard: fall back to truncation when not force_full.
    if !options.force_full
        && (old_bytes.len() > options.limits.max_bytes
            || new_bytes.len() > options.limits.max_bytes)
    {
        return Ok(Some(FileDiff {
            old_path: (status != FileDiffStatus::Added).then(|| PathBuf::from(&clean_path)),
            new_path: (status != FileDiffStatus::Deleted).then(|| PathBuf::from(&clean_path)),
            old_mode,
            new_mode,
            status,
            is_binary: false,
            is_truncated: true,
            hunks: Vec::new(),
            raw_patch: String::new(),
        }));
    }

    let old_text = String::from_utf8_lossy(&old_bytes);
    let new_text = String::from_utf8_lossy(&new_bytes);
    let old_hdr = if status == FileDiffStatus::Added {
        "/dev/null".to_string()
    } else {
        format!("a/{clean_path}")
    };
    let new_hdr = if status == FileDiffStatus::Deleted {
        "/dev/null".to_string()
    } else {
        format!("b/{clean_path}")
    };
    let unified = similar::TextDiff::from_lines(old_text.as_ref(), new_text.as_ref())
        .unified_diff()
        .context_radius(3)
        .header(&old_hdr, &new_hdr)
        .to_string();
    let raw_patch = format!("diff --git a/{clean_path} b/{clean_path}\n{unified}");
    let mut parsed = single_file_diff(&raw_patch, &clean_path, options);
    parsed.status = status;
    parsed.old_mode = old_mode;
    parsed.new_mode = new_mode;
    Ok(Some(parsed))
}

/// Fast in-process commit changed-file listing powered directly by `gix` tree
/// diff (zero `git.exe` subprocesses).
///
/// Leaves `additions` / `deletions` at `0` so callers can render the file list
/// immediately (~5–15ms even on large repos) without spawning `git diff --numstat`.
pub fn commit_changed_files_gix(
    gix_repo: &GixRepo,
    commit_id: &str,
) -> Result<Vec<CommitFileChange>, crate::gix_repo::RepoError> {
    use crate::gix_repo::RepoError;
    use gix::object::tree::diff::{Action, Change};

    let key = commit_id.trim();
    if let Some(cached) = gix_repo.cached_commit_changes(key) {
        return Ok(cached);
    }

    let mut repo = gix_repo.inner().to_thread_local();
    repo.object_cache_size_if_unset(4 * 1024 * 1024);
    let oid = gix::ObjectId::from_hex(key.as_bytes())
        .map_err(|_| RepoError::InvalidOid(commit_id.to_string()))?;
    let commit = repo.find_commit(oid)?;
    let commit_tree = commit.tree()?;
    let parent_tree = match commit.parent_ids().next() {
        Some(parent_id) => repo.find_commit(parent_id)?.tree()?,
        None => repo.empty_tree(),
    };

    let mut changes = Vec::new();
    let mut diff_platform = parent_tree
        .changes()
        .map_err(|err| RepoError::Gix(err.to_string()))?;
    diff_platform.options(|opts| {
        // Explicitly disable blob similarity/rename detection so tree diffs stay
        // pure tree-object comparisons (< 10ms even on 200+ file commits).
        opts.track_rewrites(None);
    });
    diff_platform
        .for_each_to_obtain_tree(&commit_tree, |change| {
            match change {
                Change::Addition {
                    location,
                    entry_mode,
                    ..
                } if !entry_mode.is_tree() => {
                    changes.push(CommitFileChange {
                        status: FileDiffStatus::Added,
                        path: location.to_string(),
                        old_path: None,
                        additions: 0,
                        deletions: 0,
                        is_binary: false,
                    });
                }
                Change::Deletion {
                    location,
                    entry_mode,
                    ..
                } if !entry_mode.is_tree() => {
                    changes.push(CommitFileChange {
                        status: FileDiffStatus::Deleted,
                        path: location.to_string(),
                        old_path: None,
                        additions: 0,
                        deletions: 0,
                        is_binary: false,
                    });
                }
                Change::Modification {
                    location,
                    previous_entry_mode,
                    entry_mode,
                    ..
                } if !entry_mode.is_tree() => {
                    let status = if previous_entry_mode.kind() != entry_mode.kind() {
                        FileDiffStatus::TypeChanged
                    } else {
                        FileDiffStatus::Modified
                    };
                    changes.push(CommitFileChange {
                        status,
                        path: location.to_string(),
                        old_path: None,
                        additions: 0,
                        deletions: 0,
                        is_binary: false,
                    });
                }
                Change::Rewrite {
                    source_location,
                    location,
                    entry_mode,
                    copy,
                    ..
                } if !entry_mode.is_tree() => {
                    changes.push(CommitFileChange {
                        status: if copy {
                            FileDiffStatus::Copied
                        } else {
                            FileDiffStatus::Renamed
                        },
                        path: location.to_string(),
                        old_path: Some(source_location.to_string()),
                        additions: 0,
                        deletions: 0,
                        is_binary: false,
                    });
                }
                _ => {}
            }
            Ok(Action::Continue(()))
        })
        .map_err(|err| RepoError::Gix(err.to_string()))?;
    changes.sort_by(|a, b| a.path.cmp(&b.path));
    gix_repo.store_commit_changes(key.to_string(), changes.clone());
    Ok(changes)
}

/// Retrieve the changed file list (with numstat additions/deletions) for a
/// commit versus its first parent (or the empty tree for a root commit).
pub fn commit_changed_files(
    runner: &CliRunner,
    repo_path: &Path,
    commit_id: &str,
) -> Result<Vec<CommitFileChange>, DiffError> {
    commit_changed_files_with_parent(runner, repo_path, commit_id, None)
}

/// Same as [`commit_changed_files`], accepting a known first parent so callers
/// avoid re-discovering the repository via `gix`.
///
/// * `parent_oid = None`: resolve the first parent via `GixRepo::discover`.
/// * `parent_oid = Some(None)`: treat `commit_id` as a root commit.
/// * `parent_oid = Some(Some(oid))`: diff against `oid`.
pub fn commit_changed_files_with_parent(
    runner: &CliRunner,
    repo_path: &Path,
    commit_id: &str,
    parent_oid: Option<Option<&str>>,
) -> Result<Vec<CommitFileChange>, DiffError> {
    let owned_parent: Option<String>;
    let parent: Option<&str> = match parent_oid {
        Some(known) => known,
        None => {
            owned_parent = first_parent(repo_path, commit_id)?;
            owned_parent.as_deref()
        }
    };
    let output = match parent {
        Some(parent_oid) => runner.run(CliRequest::read(
            repo_path.to_path_buf(),
            [
                "diff",
                "--raw",
                "--numstat",
                "-z",
                "-M",
                parent_oid,
                commit_id,
            ],
        ))?,
        None => runner.run(CliRequest::read(
            repo_path.to_path_buf(),
            [
                "diff-tree",
                "--root",
                "--no-commit-id",
                "-r",
                "--raw",
                "--numstat",
                "-z",
                "-M",
                commit_id,
            ],
        ))?,
    };

    let (raw_entries, stats) = parse_combined_raw_numstat_z(&output.stdout);

    let mut result = Vec::with_capacity(raw_entries.len());
    for (status, old_path, new_path) in raw_entries {
        let key = new_path
            .clone()
            .or_else(|| old_path.clone())
            .unwrap_or_default();
        let stat = stats
            .get(&key)
            .or_else(|| old_path.as_ref().and_then(|old| stats.get(old)));
        let (additions, deletions, is_binary) = stat
            .map(|(add, del, binary)| (*add, *del, *binary))
            .unwrap_or((0, 0, false));
        result.push(CommitFileChange {
            path: key,
            old_path,
            status,
            additions,
            deletions,
            is_binary,
        });
    }
    Ok(result)
}

/// Retrieve the unified diff for one file inside a commit versus its first
/// parent (or the empty tree for a root commit).
///
/// Renames/copies are detected against the first parent; when a path filter
/// hides the rename source the diff is re-run with both `old_path` and `path`
/// so Git can emit a proper rename section.
pub fn commit_file_diff(
    runner: &CliRunner,
    repo_path: &Path,
    commit_id: &str,
    path: &str,
    options: &DiffOptions,
) -> Result<FileDiff, DiffError> {
    commit_file_diff_with_parent(runner, repo_path, commit_id, path, None, options)
}

/// Same as [`commit_file_diff`], accepting a known first parent so callers
/// avoid re-discovering the repository via `gix`.
pub fn commit_file_diff_with_parent(
    runner: &CliRunner,
    repo_path: &Path,
    commit_id: &str,
    path: &str,
    parent_oid: Option<Option<&str>>,
    options: &DiffOptions,
) -> Result<FileDiff, DiffError> {
    commit_file_diff_with_hints(
        runner, repo_path, commit_id, path, parent_oid, None, options,
    )
}

/// Same as [`commit_file_diff_with_parent`], also accepting an already-fetched
/// [`CommitFileChange`] hint `(status, old_path)` so callers never re-run the
/// expensive full-commit `git diff --raw --numstat -M` just to check whether an
/// added/deleted file was a rename or copy.
pub fn commit_file_diff_with_hints(
    runner: &CliRunner,
    repo_path: &Path,
    commit_id: &str,
    path: &str,
    parent_oid: Option<Option<&str>>,
    known_change: Option<(FileDiffStatus, Option<&str>)>,
    options: &DiffOptions,
) -> Result<FileDiff, DiffError> {
    let owned_parent: Option<String>;
    let parent: Option<&str> = match parent_oid {
        Some(known) => known,
        None => {
            owned_parent = first_parent(repo_path, commit_id)?;
            owned_parent.as_deref()
        }
    };
    let run_with_pathspec = |pathspec: &[&str]| -> Result<String, DiffError> {
        let mut args: Vec<String> = match parent {
            Some(parent_oid) => vec![
                "diff".to_string(),
                "--no-ext-diff".to_string(),
                "--no-color".to_string(),
                "-M".to_string(),
                parent_oid.to_string(),
                commit_id.to_string(),
                "--".to_string(),
            ],
            None => vec![
                "diff-tree".to_string(),
                "--root".to_string(),
                "--no-commit-id".to_string(),
                "-r".to_string(),
                "-p".to_string(),
                "--no-color".to_string(),
                "-M".to_string(),
                commit_id.to_string(),
                "--".to_string(),
            ],
        };
        args.extend(pathspec.iter().map(|value| (*value).to_string()));
        let output = runner.run(CliRequest::read(repo_path.to_path_buf(), args))?;
        Ok(output.stdout)
    };

    // Fast path: if caller already knows this file is a Rename/Copy with `old_path`,
    // fetch both pathspecs in a single git invocation (zero extra diff --raw call).
    if let Some((status, Some(old_path))) = known_change
        && matches!(status, FileDiffStatus::Renamed | FileDiffStatus::Copied)
        && old_path != path
        && let Ok(combined_output) = run_with_pathspec(&[old_path, path])
    {
        let files = parse_unified_patch(&combined_output, options);
        if let Some(file) = files
            .into_iter()
            .find(|file| file.new_path.as_deref() == Some(Path::new(path)))
        {
            return Ok(file);
        }
    }

    let output = run_with_pathspec(&[path])?;
    let diff = single_file_diff(&output, path, options);

    // If caller already supplied `known_change` and it is NOT a Rename/Copy,
    // skip the redundant full-commit `git diff --raw --numstat -M` scan completely.
    if known_change.is_some() {
        return Ok(diff);
    }

    if matches!(diff.status, FileDiffStatus::Added | FileDiffStatus::Deleted)
        && let Ok(changes) =
            commit_changed_files_with_parent(runner, repo_path, commit_id, Some(parent))
        && let Some(change) = changes.iter().find(|change| {
            change.path == path
                && matches!(
                    change.status,
                    FileDiffStatus::Renamed | FileDiffStatus::Copied
                )
        })
        && let Some(old_path) = change.old_path.as_deref()
        && old_path != path
        && let Ok(combined_output) = run_with_pathspec(&[old_path, path])
    {
        let files = parse_unified_patch(&combined_output, options);
        if let Some(file) = files
            .into_iter()
            .find(|file| file.new_path.as_deref() == Some(Path::new(path)))
        {
            return Ok(file);
        }
    }
    Ok(diff)
}

fn first_parent(repo_path: &Path, commit_id: &str) -> Result<Option<String>, DiffError> {
    let repo =
        GixRepo::discover(repo_path).map_err(|err| DiffError::Repository(err.to_string()))?;
    let detail = repo
        .get_commit(commit_id)
        .map_err(|err| DiffError::Repository(err.to_string()))?;
    Ok(detail.parent_ids.into_iter().next())
}

fn single_file_diff(patch: &str, path: &str, options: &DiffOptions) -> FileDiff {
    if let Some(diff) = parse_unified_patch(patch, options).into_iter().next() {
        return diff;
    }
    FileDiff {
        old_path: Some(PathBuf::from(path)),
        new_path: Some(PathBuf::from(path)),
        status: FileDiffStatus::Modified,
        is_binary: false,
        is_truncated: false,
        old_mode: None,
        new_mode: None,
        hunks: Vec::new(),
        raw_patch: String::new(),
    }
}

type RawDiffEntry = (FileDiffStatus, Option<String>, Option<String>);
type NumstatMap = HashMap<String, (usize, usize, bool)>;

/// Parse combined `git diff --raw --numstat -z` output, splitting cleanly at
/// the boundary between the raw (`:...`) section and the numstat section.
fn parse_combined_raw_numstat_z(combined: &str) -> (Vec<RawDiffEntry>, NumstatMap) {
    let tokens: Vec<&str> = combined.split('\0').collect();
    let mut raw_out = Vec::new();
    let mut index = 0usize;
    while index < tokens.len() {
        let token = tokens[index];
        if token.is_empty() {
            index += 1;
            continue;
        }
        let Some(meta) = token.strip_prefix(':') else {
            break;
        };
        index += 1;
        let fields: Vec<&str> = meta.split_whitespace().collect();
        if fields.len() < 5 {
            continue;
        }
        let status_code = fields[4];
        let kind = status_code.chars().next().unwrap_or('M');
        match kind {
            'R' | 'C' => {
                let old_path = tokens.get(index).map(|value| (*value).to_string());
                let new_path = tokens.get(index + 1).map(|value| (*value).to_string());
                index += 2;
                raw_out.push((
                    if kind == 'R' {
                        FileDiffStatus::Renamed
                    } else {
                        FileDiffStatus::Copied
                    },
                    old_path,
                    new_path,
                ));
            }
            _ => {
                let path = tokens.get(index).map(|value| (*value).to_string());
                index += 1;
                let status = match kind {
                    'A' => FileDiffStatus::Added,
                    'D' => FileDiffStatus::Deleted,
                    'T' => FileDiffStatus::TypeChanged,
                    'U' => FileDiffStatus::Unmerged,
                    'M' => FileDiffStatus::Modified,
                    _ => FileDiffStatus::Unknown,
                };
                let (old_path, new_path) = match status {
                    FileDiffStatus::Added => (None, path),
                    FileDiffStatus::Deleted => (path, None),
                    _ => (path.clone(), path),
                };
                raw_out.push((status, old_path, new_path));
            }
        }
    }
    let stats = parse_numstat_tokens(&tokens[index..]);
    (raw_out, stats)
}

/// Parse `git diff --numstat -z` tokens keyed by path.
fn parse_numstat_tokens(tokens: &[&str]) -> NumstatMap {
    let mut out = HashMap::new();
    let mut index = 0usize;
    while index < tokens.len() {
        let token = tokens[index];
        index += 1;
        if token.is_empty() {
            continue;
        }
        let mut parts = token.splitn(3, '\t');
        let Some(add_str) = parts.next() else {
            continue;
        };
        let Some(del_str) = parts.next() else {
            continue;
        };
        let path_part = parts.next().unwrap_or("");
        let is_binary = add_str == "-" || del_str == "-";
        let additions = add_str.parse::<usize>().unwrap_or(0);
        let deletions = del_str.parse::<usize>().unwrap_or(0);

        let key = if path_part.is_empty() {
            // Rename/copy: followed by NUL-terminated old path and new path.
            let old_path = tokens.get(index).copied().unwrap_or("");
            let new_path = tokens.get(index + 1).copied().unwrap_or("");
            index += 2;
            let _ = old_path;
            new_path.to_string()
        } else {
            path_part.to_string()
        };
        if !key.is_empty() {
            out.insert(key, (additions, deletions, is_binary));
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    const SAMPLE_PATCH: &str = concat!(
        "diff --git a/src/main.rs b/src/main.rs\n",
        "index 1111111..2222222 100644\n",
        "--- a/src/main.rs\n",
        "+++ b/src/main.rs\n",
        "@@ -1,4 +1,5 @@ fn main() {\n",
        " line one\n",
        "-old line\n",
        "+new line\n",
        "+extra line\n",
        " line three\n",
        " line four\n",
    );

    #[test]
    fn parses_hunks_line_numbers_and_exact_line_endings() {
        let mut patch = String::new();
        patch.push_str("diff --git a/crlf.txt b/crlf.txt\r\n");
        patch.push_str("index 1111111..2222222 100644\r\n");
        patch.push_str("--- a/crlf.txt\r\n");
        patch.push_str("+++ b/crlf.txt\r\n");
        patch.push_str("@@ -1,2 +1,2 @@\r\n");
        patch.push_str(" keep\r\n");
        patch.push_str("-old\r\n");
        patch.push_str("+new\r\n");
        patch.push_str(" final");

        let files = parse_unified_patch(&patch, &DiffOptions::new());
        assert_eq!(files.len(), 1);
        let file = &files[0];
        assert_eq!(file.status, FileDiffStatus::Modified);
        assert_eq!(file.old_path, Some(PathBuf::from("crlf.txt")));
        assert_eq!(file.new_path, Some(PathBuf::from("crlf.txt")));
        assert_eq!(file.hunks.len(), 1);
        let hunk = &file.hunks[0];
        assert_eq!(
            (
                hunk.old_start,
                hunk.old_lines,
                hunk.new_start,
                hunk.new_lines
            ),
            (1, 2, 1, 2)
        );
        // Parsed hunk line kinds and line endings.
        let context = &hunk.lines[0];
        assert_eq!(context.kind, DiffLineKind::Context);
        assert_eq!(context.content, "keep");
        assert_eq!(context.line_ending, LineEnding::CrLf);
        assert_eq!((context.old_lineno, context.new_lineno), (Some(1), Some(1)));
        let removed = &hunk.lines[1];
        assert_eq!(removed.kind, DiffLineKind::Removed);
        assert_eq!(removed.content, "old");
        assert_eq!(removed.line_ending, LineEnding::CrLf);
        assert_eq!((removed.old_lineno, removed.new_lineno), (Some(2), None));
        let added = &hunk.lines[2];
        assert_eq!(added.kind, DiffLineKind::Added);
        assert_eq!((added.old_lineno, added.new_lineno), (None, Some(2)));
        assert_eq!(added.line_ending, LineEnding::CrLf);
        assert_eq!(file.additions(), 1);
        assert_eq!(file.deletions(), 1);
    }

    #[test]
    fn preserves_no_newline_marker_and_lf_endings() {
        let patch = "diff --git a/a.txt b/a.txt\n\
--- a/a.txt\n\
+++ b/a.txt\n\
@@ -1 +1 @@\n\
-old\n\
\\ No newline at end of file\n\
+new\n\
\\ No newline at end of file\n";
        let files = parse_unified_patch(patch, &DiffOptions::new());
        let file = &files[0];
        let lines = &file.hunks[0].lines;
        assert_eq!(lines.len(), 4);
        assert_eq!(lines[0].kind, DiffLineKind::Removed);
        assert_eq!(lines[0].line_ending, LineEnding::Lf);
        assert_eq!(lines[1].kind, DiffLineKind::NoNewlineMarker);
        assert_eq!(lines[2].kind, DiffLineKind::Added);
        assert_eq!(lines[3].kind, DiffLineKind::NoNewlineMarker);
        assert!(lines[1].content.starts_with("\\ No newline"));
    }

    #[test]
    fn added_line_starting_with_plus_is_not_misread_as_file_header() {
        let patch = "diff --git a/weird.txt b/weird.txt\n\
--- /dev/null\n\
+++ b/weird.txt\n\
@@ -0,0 +1,2 @@\n\
+++ looks like header\n\
+-- also content\n";
        let files = parse_unified_patch(patch, &DiffOptions::new());
        let file = &files[0];
        assert_eq!(file.status, FileDiffStatus::Added);
        assert_eq!(file.old_path, None);
        assert_eq!(file.new_path, Some(PathBuf::from("weird.txt")));
        assert_eq!(file.hunks.len(), 1);
        assert_eq!(file.hunks[0].lines.len(), 2);
        assert_eq!(file.hunks[0].lines[0].kind, DiffLineKind::Added);
        assert_eq!(file.hunks[0].lines[0].content, "++ looks like header");
        assert_eq!(file.hunks[0].lines[1].content, "-- also content");
    }

    #[test]
    fn detects_binary_and_pure_rename_sections() {
        let patch = "diff --git a/bin.dat b/bin.dat\n\
new file mode 100644\n\
index 0000000..1111111\n\
Binary files /dev/null and b/bin.dat differ\n\
diff --git a/old.txt b/new.txt\n\
similarity index 100%\n\
rename from old.txt\n\
rename to new.txt\n";
        let files = parse_unified_patch(patch, &DiffOptions::new());
        assert_eq!(files.len(), 2);

        let binary = &files[0];
        assert_eq!(binary.status, FileDiffStatus::Added);
        assert!(binary.is_binary);
        assert!(binary.hunks.is_empty());
        assert_eq!(binary.new_path, Some(PathBuf::from("bin.dat")));
        assert_eq!(binary.new_mode, Some(0o100_644));

        let renamed = &files[1];
        assert_eq!(renamed.status, FileDiffStatus::Renamed);
        assert!(!renamed.is_binary);
        assert_eq!(renamed.old_path, Some(PathBuf::from("old.txt")));
        assert_eq!(renamed.new_path, Some(PathBuf::from("new.txt")));
        assert!(renamed.hunks.is_empty());
    }

    #[test]
    fn truncates_oversized_patch_unless_force_full() {
        let mut patch = String::from(
            "diff --git a/big.txt b/big.txt\n--- a/big.txt\n+++ b/big.txt\n@@ -1,100 +1,100 @@\n",
        );
        for index in 0..100 {
            patch.push_str(&format!(" line {index}\n"));
        }
        let options = DiffOptions {
            force_full: false,
            limits: DiffLimits {
                max_bytes: 1024 * 1024,
                max_lines: 20,
            },
        };
        let files = parse_unified_patch(&patch, &options);
        let file = &files[0];
        assert!(file.is_truncated);
        let line_count: usize = file.hunks.iter().map(|hunk| hunk.lines.len()).sum();
        assert!(
            line_count < 100,
            "expected truncated hunk lines, got {line_count}"
        );
        assert!(line_count > 0);

        let full = parse_unified_patch(&patch, &DiffOptions::force_full());
        assert!(!full[0].is_truncated);
        let full_lines: usize = full[0].hunks.iter().map(|hunk| hunk.lines.len()).sum();
        assert_eq!(full_lines, 100);
    }

    #[test]
    fn parses_working_tree_sample_patch() {
        let files = parse_unified_patch(SAMPLE_PATCH, &DiffOptions::new());
        assert_eq!(files.len(), 1);
        let file = &files[0];
        assert_eq!(file.additions(), 2);
        assert_eq!(file.deletions(), 1);
        assert_eq!(file.hunks[0].lines.len(), 6);
    }
}
