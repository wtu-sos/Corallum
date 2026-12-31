//! Detection of in-progress multi-step Git operations in a repository's
//! `git_dir` (e.g. merge, rebase, cherry-pick, revert, bisect).

use std::path::Path;

use serde::{Deserialize, Serialize};

/// An in-progress multi-step Git operation detected in a repository.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum RepoOperationState {
    /// Merge with conflicts or awaiting commit (`MERGE_HEAD`).
    Merging,
    /// Interactive or non-interactive rebase in progress (`rebase-merge` or
    /// `rebase-apply`).
    Rebasing,
    /// Cherry-pick in progress (`CHERRY_PICK_HEAD`).
    CherryPicking,
    /// Revert in progress (`REVERT_HEAD`).
    Reverting,
    /// Bisect session in progress (`BISECT_LOG`).
    Bisecting,
}

impl RepoOperationState {
    /// Short uppercase label suitable for compact status badges.
    pub fn badge_label(self) -> &'static str {
        match self {
            RepoOperationState::Merging => "MERGING",
            RepoOperationState::Rebasing => "REBASING",
            RepoOperationState::CherryPicking => "CHERRY-PICK",
            RepoOperationState::Reverting => "REVERT",
            RepoOperationState::Bisecting => "BISECT",
        }
    }
}

/// Detailed information about an in-progress repository operation.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RepoOperationInfo {
    /// Operation kind.
    pub state: RepoOperationState,
    /// Current step number when available (1-based, e.g. rebase `msgnum`/`next`).
    #[serde(default)]
    pub step: Option<usize>,
    /// Total step count when available (e.g. rebase `end`/`last`).
    #[serde(default)]
    pub total_steps: Option<usize>,
    /// Branch or head name reported by rebase state files, if any.
    #[serde(default)]
    pub head_name: Option<String>,
    /// Short or full commit OID where the operation paused, if recorded.
    #[serde(default)]
    pub stopped_sha: Option<String>,
}

/// Inspect `git_dir` for an in-progress Git operation.
///
/// Works for both standard repositories (`.git/`) and linked worktrees (where
/// `git_dir` is the per-worktree admin directory returned by
/// [`crate::GixRepo::git_dir`]).
pub fn detect_operation_state(git_dir: &Path) -> Option<RepoOperationInfo> {
    let rebase_merge = git_dir.join("rebase-merge");
    if rebase_merge.is_dir() {
        return Some(RepoOperationInfo {
            state: RepoOperationState::Rebasing,
            step: read_usize_file(&rebase_merge.join("msgnum")),
            total_steps: read_usize_file(&rebase_merge.join("end")),
            head_name: read_trimmed_file(&rebase_merge.join("head-name")).map(|name| {
                name.strip_prefix("refs/heads/")
                    .unwrap_or(&name)
                    .to_string()
            }),
            stopped_sha: read_trimmed_file(&rebase_merge.join("stopped-sha"))
                .or_else(|| read_trimmed_file(&git_dir.join("REBASE_HEAD"))),
        });
    }

    let rebase_apply = git_dir.join("rebase-apply");
    if rebase_apply.is_dir() {
        return Some(RepoOperationInfo {
            state: RepoOperationState::Rebasing,
            step: read_usize_file(&rebase_apply.join("next")),
            total_steps: read_usize_file(&rebase_apply.join("last")),
            head_name: read_trimmed_file(&rebase_apply.join("head-name")).map(|name| {
                name.strip_prefix("refs/heads/")
                    .unwrap_or(&name)
                    .to_string()
            }),
            stopped_sha: read_trimmed_file(&rebase_apply.join("original-commit"))
                .or_else(|| read_trimmed_file(&git_dir.join("REBASE_HEAD"))),
        });
    }

    // Note: Do not treat a standalone `REBASE_HEAD` file as an active rebase.
    // Git defines an in-progress rebase strictly by `rebase-merge/` or
    // `rebase-apply/`, and can leave a stale `REBASE_HEAD` file behind after a
    // rebase finishes, aborts, or fails.

    if git_dir.join("MERGE_HEAD").is_file() {
        return Some(RepoOperationInfo {
            state: RepoOperationState::Merging,
            step: None,
            total_steps: None,
            head_name: None,
            stopped_sha: read_trimmed_file(&git_dir.join("MERGE_HEAD"))
                .and_then(|s| s.lines().next().map(str::to_string)),
        });
    }

    if git_dir.join("CHERRY_PICK_HEAD").is_file() {
        return Some(RepoOperationInfo {
            state: RepoOperationState::CherryPicking,
            step: None,
            total_steps: None,
            head_name: None,
            stopped_sha: read_trimmed_file(&git_dir.join("CHERRY_PICK_HEAD")),
        });
    }

    if git_dir.join("REVERT_HEAD").is_file() {
        return Some(RepoOperationInfo {
            state: RepoOperationState::Reverting,
            step: None,
            total_steps: None,
            head_name: None,
            stopped_sha: read_trimmed_file(&git_dir.join("REVERT_HEAD")),
        });
    }

    if git_dir.join("BISECT_LOG").is_file() {
        return Some(RepoOperationInfo {
            state: RepoOperationState::Bisecting,
            step: None,
            total_steps: None,
            head_name: None,
            stopped_sha: None,
        });
    }

    None
}

fn read_trimmed_file(path: &Path) -> Option<String> {
    let raw = std::fs::read_to_string(path).ok()?;
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        None
    } else {
        Some(trimmed.to_string())
    }
}

fn read_usize_file(path: &Path) -> Option<usize> {
    read_trimmed_file(path)?.parse::<usize>().ok()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn detects_all_operation_states_and_rebase_steps() {
        let dir = tempfile::tempdir().expect("temp git_dir");
        let git_dir = dir.path();

        assert_eq!(detect_operation_state(git_dir), None);

        std::fs::write(git_dir.join("BISECT_LOG"), "git bisect start\n").unwrap();
        let bisect = detect_operation_state(git_dir).expect("bisect");
        assert_eq!(bisect.state, RepoOperationState::Bisecting);

        std::fs::write(git_dir.join("REVERT_HEAD"), "aaaa1111\n").unwrap();
        let revert = detect_operation_state(git_dir).expect("revert");
        assert_eq!(revert.state, RepoOperationState::Reverting);
        assert_eq!(revert.stopped_sha.as_deref(), Some("aaaa1111"));

        std::fs::write(git_dir.join("CHERRY_PICK_HEAD"), "bbbb2222\n").unwrap();
        let cp = detect_operation_state(git_dir).expect("cherry-pick");
        assert_eq!(cp.state, RepoOperationState::CherryPicking);
        assert_eq!(cp.stopped_sha.as_deref(), Some("bbbb2222"));

        std::fs::write(git_dir.join("MERGE_HEAD"), "cccc3333\ndddd4444\n").unwrap();
        let merge = detect_operation_state(git_dir).expect("merge");
        assert_eq!(merge.state, RepoOperationState::Merging);
        assert_eq!(merge.stopped_sha.as_deref(), Some("cccc3333"));

        // A standalone stale REBASE_HEAD must not override or fabricate a rebase.
        std::fs::write(git_dir.join("REBASE_HEAD"), "eeee5555\n").unwrap();
        assert_eq!(
            detect_operation_state(git_dir)
                .expect("merge remains active")
                .state,
            RepoOperationState::Merging
        );

        let apply = git_dir.join("rebase-apply");
        std::fs::create_dir_all(&apply).unwrap();
        std::fs::write(apply.join("next"), "2\n").unwrap();
        std::fs::write(apply.join("last"), "5\n").unwrap();
        std::fs::write(apply.join("head-name"), "refs/heads/feature/x\n").unwrap();
        let rebase_apply = detect_operation_state(git_dir).expect("rebase-apply");
        assert_eq!(rebase_apply.state, RepoOperationState::Rebasing);
        assert_eq!(rebase_apply.step, Some(2));
        assert_eq!(rebase_apply.total_steps, Some(5));
        assert_eq!(rebase_apply.head_name.as_deref(), Some("feature/x"));
        assert_eq!(rebase_apply.stopped_sha.as_deref(), Some("eeee5555"));

        let merge_dir = git_dir.join("rebase-merge");
        std::fs::create_dir_all(&merge_dir).unwrap();
        std::fs::write(merge_dir.join("msgnum"), "3\n").unwrap();
        std::fs::write(merge_dir.join("end"), "7\n").unwrap();
        std::fs::write(merge_dir.join("head-name"), "refs/heads/main\n").unwrap();
        std::fs::write(merge_dir.join("stopped-sha"), "ffff6666\n").unwrap();
        let rebase_merge = detect_operation_state(git_dir).expect("rebase-merge");
        assert_eq!(rebase_merge.state, RepoOperationState::Rebasing);
        assert_eq!(rebase_merge.step, Some(3));
        assert_eq!(rebase_merge.total_steps, Some(7));
        assert_eq!(rebase_merge.head_name.as_deref(), Some("main"));
        assert_eq!(rebase_merge.stopped_sha.as_deref(), Some("ffff6666"));
    }

    #[test]
    fn stale_rebase_head_alone_is_not_rebasing() {
        let dir = tempfile::tempdir().expect("temp git_dir");
        let git_dir = dir.path();

        std::fs::write(
            git_dir.join("REBASE_HEAD"),
            "0123456789abcdef0123456789abcdef01234567\n",
        )
        .unwrap();

        assert_eq!(detect_operation_state(git_dir), None);
    }
}
