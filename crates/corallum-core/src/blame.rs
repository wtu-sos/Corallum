//! Cross-rename File History (`git log --follow -M`) and drillable Blame
//! (`git blame --porcelain`).

use std::collections::HashMap;
use std::path::Path;

use serde::{Deserialize, Serialize};

use crate::cli::{CliError, CliRequest, CliRunner};

/// One commit touching a tracked file, recording the path valid at that commit
/// so diffs keep working across renames.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct FileHistoryEntry {
    /// Full 40-char commit OID.
    pub commit_id: String,
    /// Abbreviated commit OID.
    pub short_id: String,
    /// Author name.
    pub author_name: String,
    /// Unix author timestamp (seconds).
    pub author_timestamp: i64,
    /// Commit summary line.
    pub summary: String,
    /// Git status code (`A`, `M`, `D`, `R100`, etc.).
    pub status: String,
    /// Path of the file at this commit (post-rename path for `R`).
    pub path_at_commit: String,
    /// Previous path when this commit renamed/copied the file.
    pub previous_path: Option<String>,
}

/// One annotated line from `git blame --porcelain`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct BlameLine {
    /// 1-based line number in the blamed revision.
    pub final_lineno: usize,
    /// 1-based line number in the originating commit.
    pub orig_lineno: usize,
    /// Full 40-char commit OID that last changed this line.
    pub commit_id: String,
    /// Abbreviated commit OID.
    pub short_id: String,
    /// Author display name.
    pub author: String,
    /// Author Unix timestamp (seconds).
    pub author_time: i64,
    /// Commit summary line.
    pub summary: String,
    /// Filename at the originating commit.
    pub filename: String,
    /// Previous commit OID (for drilling back into older revisions).
    pub previous_commit: Option<String>,
    /// Previous filename (for drilling across renames).
    pub previous_filename: Option<String>,
    /// Line text content (without trailing newline).
    pub content: String,
}

/// Query chronological history of `rel_path`, following renames (`--follow -M`).
pub fn file_history(
    runner: &CliRunner,
    repo_path: &Path,
    rel_path: &str,
    limit: usize,
) -> Result<Vec<FileHistoryEntry>, CliError> {
    let limit = limit.max(1);
    let output = runner.run(CliRequest::read(
        repo_path.to_path_buf(),
        [
            "log".to_string(),
            "--follow".to_string(),
            "-M".to_string(),
            "--name-status".to_string(),
            format!("--max-count={limit}"),
            "--format=\x1e%H\x1f%h\x1f%an\x1f%at\x1f%s".to_string(),
            "--".to_string(),
            rel_path.to_string(),
        ],
    ))?;
    Ok(parse_file_history(&output.stdout))
}

fn parse_file_history(raw: &str) -> Vec<FileHistoryEntry> {
    let mut out = Vec::new();
    for block in raw.split('\x1e') {
        let trimmed = block.trim_matches(['\r', '\n']);
        if trimmed.is_empty() {
            continue;
        }
        let mut lines = trimmed.lines();
        let Some(header) = lines.next() else {
            continue;
        };
        let mut fields = header.splitn(5, '\x1f');
        let Some(commit_id) = fields.next() else {
            continue;
        };
        let Some(short_id) = fields.next() else {
            continue;
        };
        let Some(author_name) = fields.next() else {
            continue;
        };
        let author_timestamp = fields
            .next()
            .and_then(|s| s.parse::<i64>().ok())
            .unwrap_or(0);
        let summary = fields.next().unwrap_or_default().to_string();

        let status_line = lines
            .find(|line| !line.trim().is_empty())
            .unwrap_or_default();
        let mut parts = status_line.split('\t');
        let status = parts.next().unwrap_or("M").trim().to_string();
        let first_path = parts.next().unwrap_or_default().trim();
        let second_path = parts.next().map(|s| s.trim().to_string());

        let (path_at_commit, previous_path) = if let Some(new_path) = second_path {
            (new_path, Some(first_path.to_string()))
        } else {
            (first_path.to_string(), None)
        };
        if path_at_commit.is_empty() {
            continue;
        }
        out.push(FileHistoryEntry {
            commit_id: commit_id.to_string(),
            short_id: short_id.to_string(),
            author_name: author_name.to_string(),
            author_timestamp,
            summary,
            status,
            path_at_commit,
            previous_path,
        });
    }
    out
}

/// Run `git blame --porcelain` on `rel_path` (optionally at `rev`).
pub fn file_blame(
    runner: &CliRunner,
    repo_path: &Path,
    rel_path: &str,
    rev: Option<&str>,
) -> Result<Vec<BlameLine>, CliError> {
    let mut args = vec!["blame".to_string(), "--porcelain".to_string()];
    if let Some(r) = rev
        && !r.trim().is_empty()
    {
        args.push(r.trim().to_string());
    }
    args.push("--".to_string());
    args.push(rel_path.to_string());

    let output = runner.run(CliRequest::read(repo_path.to_path_buf(), args))?;
    Ok(parse_blame_porcelain(&output.stdout))
}

#[derive(Default, Clone)]
struct CommitMeta {
    author: String,
    author_time: i64,
    summary: String,
    filename: String,
    previous_commit: Option<String>,
    previous_filename: Option<String>,
}

fn parse_blame_porcelain(raw: &str) -> Vec<BlameLine> {
    let mut out = Vec::new();
    let mut cache: HashMap<String, CommitMeta> = HashMap::new();
    let mut lines = raw.lines().peekable();

    while let Some(header) = lines.next() {
        if header.is_empty() {
            continue;
        }
        let mut parts = header.split_whitespace();
        let Some(commit_id) = parts.next() else {
            continue;
        };
        if commit_id.len() < 40 || !commit_id.chars().all(|c| c.is_ascii_hexdigit()) {
            continue;
        }
        let orig_lineno = parts
            .next()
            .and_then(|s| s.parse::<usize>().ok())
            .unwrap_or(0);
        let final_lineno = parts
            .next()
            .and_then(|s| s.parse::<usize>().ok())
            .unwrap_or(0);

        let entry = cache.entry(commit_id.to_string()).or_default();
        let mut content = String::new();
        for line in lines.by_ref() {
            if let Some(text) = line.strip_prefix('\t') {
                content = text.to_string();
                break;
            }
            if let Some(v) = line.strip_prefix("author ") {
                entry.author = v.to_string();
            } else if let Some(v) = line.strip_prefix("author-time ") {
                entry.author_time = v.parse::<i64>().unwrap_or(0);
            } else if let Some(v) = line.strip_prefix("summary ") {
                entry.summary = v.to_string();
            } else if let Some(v) = line.strip_prefix("filename ") {
                entry.filename = v.to_string();
            } else if let Some(v) = line.strip_prefix("previous ") {
                let mut prev = v.splitn(2, ' ');
                entry.previous_commit = prev.next().map(str::to_string);
                entry.previous_filename = prev.next().map(str::to_string);
            }
        }

        out.push(BlameLine {
            final_lineno,
            orig_lineno,
            commit_id: commit_id.to_string(),
            short_id: commit_id[..commit_id.len().min(7)].to_string(),
            author: entry.author.clone(),
            author_time: entry.author_time,
            summary: entry.summary.clone(),
            filename: entry.filename.clone(),
            previous_commit: entry.previous_commit.clone(),
            previous_filename: entry.previous_filename.clone(),
            content,
        });
    }
    out
}
