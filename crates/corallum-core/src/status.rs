//! Structured working tree status parsed from `git status --porcelain=v2 -z`.
//!
//! The porcelain v2 format is machine-readable, unambiguous for paths with
//! spaces or non-ASCII characters, and reports branch tracking metadata
//! (`ahead` / `behind`) in the same invocation.

use std::path::Path;

use serde::{Deserialize, Serialize};

use crate::cli::{CliError, CliRequest, CliRunner};

/// Branch tracking metadata reported by `porcelain=v2 --branch`.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct BranchStatus {
    /// Current branch name; `None` when `HEAD` is detached.
    pub branch: Option<String>,
    /// Current `HEAD` commit OID; `None` for an unborn branch.
    pub oid: Option<String>,
    /// Upstream tracking branch (e.g. `origin/main`), if configured.
    pub upstream: Option<String>,
    /// Commits ahead of the upstream branch.
    pub ahead: usize,
    /// Commits behind the upstream branch.
    pub behind: usize,
}

impl BranchStatus {
    /// `true` when the repository has no commits yet.
    pub fn is_unborn(&self) -> bool {
        self.oid.is_none()
    }

    /// `true` when `HEAD` is detached.
    pub fn is_detached(&self) -> bool {
        self.branch.is_none() && self.oid.is_some()
    }
}

/// One changed path reported by `git status --porcelain=v2`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct StatusEntry {
    /// Path relative to the repository root (new path for renames/copies).
    pub path: String,
    /// Original path for staged renames/copies (`R`/`C`).
    pub orig_path: Option<String>,
    /// Index (staged) status code: `.` means unmodified, `?` for untracked,
    /// `U` for unmerged.
    pub x: char,
    /// Worktree (unstaged) status code.
    pub y: char,
    /// Whether this entry is an untracked file.
    pub is_untracked: bool,
    /// Whether this entry is an unmerged (conflicted) path.
    pub is_conflicted: bool,
    /// Stage 1 (Base) object ID for unmerged entries, if non-zero.
    #[serde(default)]
    pub stage1_oid: Option<String>,
    /// Stage 2 (Ours) object ID for unmerged entries, if non-zero.
    #[serde(default)]
    pub stage2_oid: Option<String>,
    /// Stage 3 (Theirs) object ID for unmerged entries, if non-zero.
    #[serde(default)]
    pub stage3_oid: Option<String>,
}

impl StatusEntry {
    /// Human-readable two-letter status code (e.g. `M `, ` M`, `R `, `??`).
    pub fn code(&self) -> String {
        if self.is_untracked {
            "??".to_string()
        } else {
            format!("{}{}", self.x, self.y)
        }
    }
}

/// Full working tree status partitioned into staged / unstaged / untracked /
/// conflicted lists.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct WorkingTreeStatus {
    /// Branch and upstream metadata.
    pub branch: BranchStatus,
    /// Entries with staged (index) changes (`X != '.'`).
    pub staged: Vec<StatusEntry>,
    /// Entries with unstaged (worktree) changes (`Y != '.'`).
    pub unstaged: Vec<StatusEntry>,
    /// Untracked files.
    pub untracked: Vec<StatusEntry>,
    /// Unmerged (conflicting) paths.
    pub conflicted: Vec<StatusEntry>,
}

impl WorkingTreeStatus {
    /// Returns `true` when there are no staged, unstaged, untracked, or
    /// conflicted entries.
    pub fn is_clean(&self) -> bool {
        self.staged.is_empty()
            && self.unstaged.is_empty()
            && self.untracked.is_empty()
            && self.conflicted.is_empty()
    }

    /// Total number of changed entries across all partitions.
    pub fn total_changes(&self) -> usize {
        self.staged.len() + self.unstaged.len() + self.untracked.len() + self.conflicted.len()
    }

    /// Parse `git status --porcelain=v2 -z -uall --branch` output.
    pub fn parse(porcelain_v2_z: &str) -> Self {
        let mut status = WorkingTreeStatus::default();
        let tokens: Vec<&str> = porcelain_v2_z.split('\0').collect();
        let mut index = 0usize;
        while index < tokens.len() {
            let token = tokens[index];
            index += 1;
            if token.is_empty() {
                continue;
            }
            if let Some(rest) = token.strip_prefix("# ") {
                parse_header(&mut status.branch, rest);
                continue;
            }
            match token.as_bytes().first() {
                Some(b'1') => {
                    if let Some(entry) = parse_ordinary_entry(token) {
                        push_partitioned(&mut status, entry);
                    }
                }
                Some(b'2') => {
                    // In -z mode the rename/copy record is followed by a
                    // separate NUL-terminated original path token.
                    let orig_path = tokens.get(index).map(|value| (*value).to_string());
                    if tokens.get(index).is_some() {
                        index += 1;
                    }
                    if let Some(mut entry) = parse_rename_entry(token) {
                        entry.orig_path = orig_path.filter(|path| !path.is_empty());
                        push_partitioned(&mut status, entry);
                    }
                }
                Some(b'u') => {
                    if let Some(entry) = parse_unmerged_entry(token) {
                        status.conflicted.push(entry);
                    }
                }
                Some(b'?') => {
                    if let Some(path) = token.strip_prefix("? ") {
                        status.untracked.push(StatusEntry {
                            path: path.to_string(),
                            orig_path: None,
                            x: '?',
                            y: '?',
                            is_untracked: true,
                            is_conflicted: false,
                            stage1_oid: None,
                            stage2_oid: None,
                            stage3_oid: None,
                        });
                    }
                }
                _ => {
                    // `!` (ignored) or unknown records are skipped.
                }
            }
        }
        status
    }
}

fn parse_header(branch: &mut BranchStatus, header: &str) {
    if let Some(value) = header.strip_prefix("branch.oid ") {
        branch.oid = if value == "(initial)" || value.is_empty() {
            None
        } else {
            Some(value.to_string())
        };
    } else if let Some(value) = header.strip_prefix("branch.head ") {
        branch.branch = if value == "(detached)" {
            None
        } else {
            Some(value.to_string())
        };
    } else if let Some(value) = header.strip_prefix("branch.upstream ") {
        branch.upstream = Some(value.to_string());
    } else if let Some(value) = header.strip_prefix("branch.ab ") {
        // Format: `+<ahead> -<behind>`
        for part in value.split_whitespace() {
            if let Some(ahead) = part.strip_prefix('+')
                && let Ok(count) = ahead.parse::<usize>()
            {
                branch.ahead = count;
            } else if let Some(behind) = part.strip_prefix('-')
                && let Ok(count) = behind.parse::<usize>()
            {
                branch.behind = count;
            }
        }
    }
}

fn xy_chars(xy: &str) -> (char, char) {
    let mut chars = xy.chars();
    let x = chars.next().unwrap_or('.');
    let y = chars.next().unwrap_or('.');
    (x, y)
}

/// `1 <XY> <sub> <mH> <mI> <mW> <hH> <hI> <path>`
fn parse_ordinary_entry(token: &str) -> Option<StatusEntry> {
    let mut fields = token.splitn(9, ' ');
    let _kind = fields.next()?;
    let xy = fields.next()?;
    for _ in 0..6 {
        fields.next()?;
    }
    let path = fields.next()?;
    let (x, y) = xy_chars(xy);
    Some(StatusEntry {
        path: path.to_string(),
        orig_path: None,
        x,
        y,
        is_untracked: false,
        is_conflicted: false,
        stage1_oid: None,
        stage2_oid: None,
        stage3_oid: None,
    })
}

/// `2 <XY> <sub> <mH> <mI> <mW> <hH> <hI> <X><score> <path>`
fn parse_rename_entry(token: &str) -> Option<StatusEntry> {
    let mut fields = token.splitn(10, ' ');
    let _kind = fields.next()?;
    let xy = fields.next()?;
    for _ in 0..7 {
        fields.next()?;
    }
    let path = fields.next()?;
    let (x, y) = xy_chars(xy);
    Some(StatusEntry {
        path: path.to_string(),
        orig_path: None,
        x,
        y,
        is_untracked: false,
        is_conflicted: false,
        stage1_oid: None,
        stage2_oid: None,
        stage3_oid: None,
    })
}

fn non_zero_oid(raw: &str) -> Option<String> {
    if raw.is_empty() || raw.bytes().all(|b| b == b'0') {
        None
    } else {
        Some(raw.to_string())
    }
}

/// `u <XY> <sub> <m1> <m2> <m3> <mW> <h1> <h2> <h3> <path>`
fn parse_unmerged_entry(token: &str) -> Option<StatusEntry> {
    let mut fields = token.splitn(11, ' ');
    let _kind = fields.next()?;
    let xy = fields.next()?;
    let _sub = fields.next()?;
    let _m1 = fields.next()?;
    let _m2 = fields.next()?;
    let _m3 = fields.next()?;
    let _mw = fields.next()?;
    let h1 = fields.next()?;
    let h2 = fields.next()?;
    let h3 = fields.next()?;
    let path = fields.next()?;
    let (x, y) = xy_chars(xy);
    Some(StatusEntry {
        path: path.to_string(),
        orig_path: None,
        x,
        y,
        is_untracked: false,
        is_conflicted: true,
        stage1_oid: non_zero_oid(h1),
        stage2_oid: non_zero_oid(h2),
        stage3_oid: non_zero_oid(h3),
    })
}

fn push_partitioned(status: &mut WorkingTreeStatus, entry: StatusEntry) {
    if entry.x != '.' {
        status.staged.push(entry.clone());
    }
    if entry.y != '.' {
        status.unstaged.push(entry);
    }
}

/// Run `git status --porcelain=v2 -z -uall --branch` through [`CliRunner`]
/// (`Read` mode) and parse the result.
pub fn status(runner: &CliRunner, repo_path: &Path) -> Result<WorkingTreeStatus, CliError> {
    status_with_untracked_flag(runner, repo_path, "-uall")
}

/// Run `git status --porcelain=v2 -z <untracked_flag> --branch` through
/// [`CliRunner`]. `untracked_flag` should be one of `"-uall"`, `"-unormal"`,
/// or `"-uno"`.
pub fn status_with_untracked_flag(
    runner: &CliRunner,
    repo_path: &Path,
    untracked_flag: &str,
) -> Result<WorkingTreeStatus, CliError> {
    let flag = match untracked_flag {
        "-unormal" => "-unormal",
        "-uno" => "-uno",
        _ => "-uall",
    };
    let output = runner.run(CliRequest::read(
        repo_path.to_path_buf(),
        ["status", "--porcelain=v2", "-z", flag, "--branch"],
    ))?;
    Ok(WorkingTreeStatus::parse(&output.stdout))
}

/// Faster badge-oriented variant using `-unormal` (collapses untracked
/// directories instead of enumerating every nested file). Use [`status`] when
/// individual untracked file paths are required for staging/discarding.
pub fn status_fast_normal(
    runner: &CliRunner,
    repo_path: &Path,
) -> Result<WorkingTreeStatus, CliError> {
    let output = runner.run(CliRequest::read(
        repo_path.to_path_buf(),
        ["status", "--porcelain=v2", "-z", "-unormal", "--branch"],
    ))?;
    Ok(WorkingTreeStatus::parse(&output.stdout))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_branch_metadata_and_all_entry_kinds() {
        let raw = concat!(
            "# branch.oid 1234567890abcdef1234567890abcdef12345678\0",
            "# branch.head main\0",
            "# branch.upstream origin/main\0",
            "# branch.ab +2 -1\0",
            "1 .M N... 100644 100644 100644 aaaa aaaa modified.txt\0",
            "2 R. N... 100644 100644 100644 bbbb bbbb R100 new name.txt\0",
            "old name.txt\0",
            "? 中文 文件.txt\0",
            "u UU N... 100644 100644 100644 100644 c1 c2 c3 both.txt\0",
        );
        let status = WorkingTreeStatus::parse(raw);

        assert_eq!(status.branch.branch.as_deref(), Some("main"));
        assert_eq!(
            status.branch.oid.as_deref(),
            Some("1234567890abcdef1234567890abcdef12345678")
        );
        assert_eq!(status.branch.upstream.as_deref(), Some("origin/main"));
        assert_eq!(status.branch.ahead, 2);
        assert_eq!(status.branch.behind, 1);

        assert_eq!(status.unstaged.len(), 1);
        assert_eq!(status.unstaged[0].path, "modified.txt");
        assert_eq!((status.unstaged[0].x, status.unstaged[0].y), ('.', 'M'));

        assert_eq!(status.staged.len(), 1);
        assert_eq!(status.staged[0].path, "new name.txt");
        assert_eq!(status.staged[0].orig_path.as_deref(), Some("old name.txt"));
        assert_eq!((status.staged[0].x, status.staged[0].y), ('R', '.'));

        assert_eq!(status.untracked.len(), 1);
        assert_eq!(status.untracked[0].path, "中文 文件.txt");
        assert_eq!(status.untracked[0].code(), "??");

        assert_eq!(status.conflicted.len(), 1);
        assert_eq!(status.conflicted[0].path, "both.txt");
        assert!(status.conflicted[0].is_conflicted);
        assert_eq!(status.conflicted[0].stage1_oid.as_deref(), Some("c1"));
        assert_eq!(status.conflicted[0].stage2_oid.as_deref(), Some("c2"));
        assert_eq!(status.conflicted[0].stage3_oid.as_deref(), Some("c3"));
        assert!(status.staged.is_empty() || status.staged.iter().all(|e| e.path != "both.txt"));
        assert!(!status.is_clean());

        let aa = WorkingTreeStatus::parse(
            "u AA N... 000000 100644 100644 100644 0000000000000000000000000000000000000000 o2 t3 added.txt\0",
        );
        assert_eq!(aa.conflicted[0].stage1_oid, None);
        assert_eq!(aa.conflicted[0].stage2_oid.as_deref(), Some("o2"));
        assert_eq!(aa.conflicted[0].stage3_oid.as_deref(), Some("t3"));
    }

    #[test]
    fn parses_unborn_and_detached_headers() {
        let initial = WorkingTreeStatus::parse("# branch.oid (initial)\0# branch.head main\0");
        assert!(initial.branch.is_unborn());
        assert_eq!(initial.branch.branch.as_deref(), Some("main"));
        assert!(initial.is_clean());

        let detached =
            WorkingTreeStatus::parse("# branch.oid abcdef1234567890\0# branch.head (detached)\0");
        assert!(detached.branch.is_detached());
        assert_eq!(detached.branch.oid.as_deref(), Some("abcdef1234567890"));
        assert_eq!(detached.branch.branch, None);
    }
}
