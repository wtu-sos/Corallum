//! Filtered commit history search backed by `git log` via [`CliRunner`]
//! (`Read` mode).

use std::path::Path;

use serde::{Deserialize, Serialize};

use crate::cli::{CancellationToken, CliError, CliRequest, CliRunner};
use crate::gix_repo::{CommitSummary, WalkScope};

/// Filter parameters for [`search_commits`].
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct CommitSearchFilter {
    /// Substring/regex matched against commit message (`--grep`).
    #[serde(default)]
    pub grep: String,
    /// Substring/regex matched against author (`--author`).
    #[serde(default)]
    pub author: String,
    /// Optional repository-relative path or directory filter.
    #[serde(default)]
    pub path: String,
    /// Optional lower date bound (`--since`).
    #[serde(default)]
    pub since: String,
    /// Optional upper date bound (`--until`).
    #[serde(default)]
    pub until: String,
    /// Whether to search `HEAD` only or all refs (`--all`).
    #[serde(default)]
    pub scope: WalkScope,
}

impl CommitSearchFilter {
    /// Returns `true` when any text/path/date filter criterion is set.
    pub fn has_criteria(&self) -> bool {
        !self.grep.trim().is_empty()
            || !self.author.trim().is_empty()
            || !self.path.trim().is_empty()
            || !self.since.trim().is_empty()
            || !self.until.trim().is_empty()
    }
}

/// One page of filtered commit search results.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SearchPage {
    /// Matching commits.
    pub commits: Vec<CommitSummary>,
    /// `true` when more matching commits exist beyond `skip + commits.len()`.
    pub has_more: bool,
}

/// Execute a filtered `git log` query (with optional cancellation).
pub fn search_commits(
    runner: &CliRunner,
    repo_path: &Path,
    filter: &CommitSearchFilter,
    skip: usize,
    limit: usize,
    token: Option<&CancellationToken>,
) -> Result<SearchPage, CliError> {
    let limit = limit.max(1);
    let mut args = vec![
        "log".to_string(),
        "--topo-order".to_string(),
        "-i".to_string(),
        format!("--skip={skip}"),
        // Fetch one extra record to know whether another page exists.
        format!("--max-count={}", limit + 1),
        "--format=%H\x1f%h\x1f%P\x1f%an\x1f%ae\x1f%at\x1f%s\x1e".to_string(),
    ];
    if filter.scope == WalkScope::AllRefs {
        args.push("--all".to_string());
    }
    let grep = filter.grep.trim();
    if !grep.is_empty() {
        args.push(format!("--grep={grep}"));
    }
    let author = filter.author.trim();
    if !author.is_empty() {
        args.push(format!("--author={author}"));
    }
    let since = filter.since.trim();
    if !since.is_empty() {
        args.push(format!("--since={since}"));
    }
    let until = filter.until.trim();
    if !until.is_empty() {
        args.push(format!("--until={until}"));
    }
    let path = filter.path.trim();
    if !path.is_empty() {
        args.push("--".to_string());
        args.push(path.to_string());
    }

    let output = runner.run_cancellable(CliRequest::read(repo_path.to_path_buf(), args), token)?;
    let mut commits = parse_log_records(&output.stdout);
    let has_more = commits.len() > limit;
    if has_more {
        commits.truncate(limit);
    }
    Ok(SearchPage { commits, has_more })
}

fn parse_log_records(raw: &str) -> Vec<CommitSummary> {
    raw.split('\x1e')
        .filter_map(|record| {
            let trimmed = record.trim_matches(['\r', '\n']);
            if trimmed.is_empty() {
                return None;
            }
            let mut fields = trimmed.splitn(7, '\x1f');
            let id = fields.next()?.to_string();
            let short_id = fields.next()?.to_string();
            let parents_raw = fields.next()?;
            let parent_ids: Vec<String> =
                parents_raw.split_whitespace().map(str::to_string).collect();
            let author_name = fields.next()?.to_string();
            let author_email = fields.next()?.to_string();
            let author_timestamp = fields.next()?.parse::<i64>().unwrap_or(0);
            let summary = fields.next().unwrap_or_default().to_string();
            Some(CommitSummary {
                id,
                short_id,
                parent_ids,
                author_name,
                author_email,
                author_timestamp,
                summary,
            })
        })
        .collect()
}
