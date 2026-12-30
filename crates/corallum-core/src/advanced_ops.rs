//! Advanced Git history/branch operations, Reflog browsing, in-progress
//! operation recovery (`continue` / `skip` / `abort`), and conflict resolution
//! helpers (`checkout --ours/--theirs`, `mark_resolved`).

use std::path::Path;

use serde::{Deserialize, Serialize};

use crate::cli::{CliError, CliRequest, CliRunner};
use crate::operation_state::{RepoOperationState, detect_operation_state};
use crate::ops::OpsError;

/// Options controlling `git merge`.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct MergeOptions {
    /// Create a merge commit even when fast-forward is possible (`--no-ff`).
    pub no_ff: bool,
    /// Squash merged commits into the working tree / index without committing
    /// (`--squash`).
    pub squash: bool,
}

/// Reset mode passed to `git reset`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ResetMode {
    /// Move `HEAD` only (`--soft`).
    Soft,
    /// Move `HEAD` and reset the index (`--mixed`).
    Mixed,
    /// Move `HEAD`, reset index, and discard working tree changes (`--hard`).
    Hard,
}

/// One parsed entry from `git reflog`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ReflogEntry {
    /// Reflog selector such as `HEAD@{0}`.
    pub selector: String,
    /// Full 40-char commit OID.
    pub oid: String,
    /// Short commit OID (7 chars).
    pub short_oid: String,
    /// Reflog action/summary message (e.g. `commit: initial`, `reset: moving to HEAD~1`).
    pub message: String,
    /// Author/committer Unix timestamp in seconds.
    pub timestamp: i64,
}

/// Outcome of an operation that can pause on merge conflicts.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OperationOutcome {
    /// `true` when the command exited cleanly with no paused operation.
    pub completed: bool,
    /// Present when the command exited due to conflicts or paused state.
    pub paused_state: Option<RepoOperationState>,
    /// Captured stdout/stderr summary for UI reporting.
    pub message: String,
}

fn validate_ref(target: &str) -> Result<(), OpsError> {
    if target.is_empty() || target.starts_with('-') || target.contains('\0') {
        return Err(OpsError::InvalidPath(target.to_string()));
    }
    Ok(())
}

/// Run `git merge [--no-ff] [--squash] <target>`.
///
/// Conflicts do not discard repository state: returns `Ok(OperationOutcome {
/// completed: false, paused_state: Some(Merging), .. })` when Git leaves
/// `MERGE_HEAD` active.
pub fn merge(
    runner: &CliRunner,
    repo_path: &Path,
    git_dir: &Path,
    target: &str,
    options: MergeOptions,
) -> Result<OperationOutcome, OpsError> {
    validate_ref(target)?;
    let mut args = vec!["merge".to_string()];
    if options.no_ff {
        args.push("--no-ff".to_string());
    }
    if options.squash {
        args.push("--squash".to_string());
    }
    args.push(target.to_string());
    run_pausable_op(runner, repo_path, git_dir, args)
}

/// Run non-interactive `git rebase <onto>`.
pub fn rebase(
    runner: &CliRunner,
    repo_path: &Path,
    git_dir: &Path,
    onto: &str,
) -> Result<OperationOutcome, OpsError> {
    validate_ref(onto)?;
    run_pausable_op(
        runner,
        repo_path,
        git_dir,
        vec!["rebase".to_string(), onto.to_string()],
    )
}

/// Run `git cherry-pick <commit_oid>`.
pub fn cherry_pick(
    runner: &CliRunner,
    repo_path: &Path,
    git_dir: &Path,
    commit_oid: &str,
) -> Result<OperationOutcome, OpsError> {
    validate_ref(commit_oid)?;
    run_pausable_op(
        runner,
        repo_path,
        git_dir,
        vec!["cherry-pick".to_string(), commit_oid.to_string()],
    )
}

/// Run `git revert [--no-edit] [-m <mainline>] <commit_oid>`.
pub fn revert(
    runner: &CliRunner,
    repo_path: &Path,
    git_dir: &Path,
    commit_oid: &str,
    mainline: Option<u32>,
) -> Result<OperationOutcome, OpsError> {
    validate_ref(commit_oid)?;
    let mut args = vec!["revert".to_string(), "--no-edit".to_string()];
    if let Some(m) = mainline {
        args.push("-m".to_string());
        args.push(m.to_string());
    }
    args.push(commit_oid.to_string());
    run_pausable_op(runner, repo_path, git_dir, args)
}

/// Run a non-interactive `git rebase -i --autosquash --autostash` targeting
/// the parent of `target_oid` (or `--root` when `target_oid` is a root commit).
pub fn rebase_autosquash(
    runner: &CliRunner,
    repo_path: &Path,
    git_dir: &Path,
    target_oid: &str,
) -> Result<OperationOutcome, OpsError> {
    validate_ref(target_oid)?;
    let has_parent = runner
        .run(CliRequest::read(
            repo_path.to_path_buf(),
            [
                "rev-parse",
                "--verify",
                "--quiet",
                &format!("{target_oid}^"),
            ],
        ))
        .is_ok();
    let mut args = vec![
        "-c".to_string(),
        "sequence.editor=true".to_string(),
        "rebase".to_string(),
        "-i".to_string(),
        "--autosquash".to_string(),
        "--autostash".to_string(),
    ];
    if has_parent {
        args.push(format!("{target_oid}^"));
    } else {
        args.push("--root".to_string());
    }
    let req =
        CliRequest::write(repo_path.to_path_buf(), args).with_env("GIT_SEQUENCE_EDITOR", "true");
    run_pausable_op_request(runner, git_dir, req)
}

/// Run `git reset --soft|--mixed|--hard <target>`.
pub fn reset(
    runner: &CliRunner,
    repo_path: &Path,
    target: &str,
    mode: ResetMode,
) -> Result<(), OpsError> {
    validate_ref(target)?;
    let flag = match mode {
        ResetMode::Soft => "--soft",
        ResetMode::Mixed => "--mixed",
        ResetMode::Hard => "--hard",
    };
    runner.run(CliRequest::write(
        repo_path.to_path_buf(),
        ["reset", flag, target],
    ))?;
    Ok(())
}

/// Read up to `limit` entries from `HEAD`'s reflog.
pub fn list_reflog(
    runner: &CliRunner,
    repo_path: &Path,
    limit: usize,
) -> Result<Vec<ReflogEntry>, CliError> {
    let limit = limit.max(1);
    let output = runner.run(CliRequest::read(
        repo_path.to_path_buf(),
        [
            "reflog".to_string(),
            format!("-n{limit}"),
            "--format=%gd\x1f%H\x1f%h\x1f%gs\x1f%ct".to_string(),
        ],
    ))?;
    Ok(parse_reflog(&output.stdout))
}

fn parse_reflog(raw: &str) -> Vec<ReflogEntry> {
    raw.lines()
        .filter_map(|line| {
            let trimmed = line.trim_end_matches('\r');
            if trimmed.is_empty() {
                return None;
            }
            let mut parts = trimmed.splitn(5, '\x1f');
            let selector = parts.next()?.to_string();
            let oid = parts.next()?.to_string();
            let short_oid = parts.next()?.to_string();
            let message = parts.next()?.to_string();
            let timestamp = parts
                .next()
                .and_then(|t| t.parse::<i64>().ok())
                .unwrap_or(0);
            Some(ReflogEntry {
                selector,
                oid,
                short_oid,
                message,
                timestamp,
            })
        })
        .collect()
}

/// Continue the currently paused merge / rebase / cherry-pick / revert.
pub fn continue_operation(
    runner: &CliRunner,
    repo_path: &Path,
    git_dir: &Path,
) -> Result<OperationOutcome, OpsError> {
    let state = detect_operation_state(git_dir)
        .map(|info| info.state)
        .ok_or_else(|| OpsError::InvalidPath("no in-progress operation to continue".to_string()))?;
    let args = match state {
        RepoOperationState::Merging => vec!["commit".to_string(), "--no-edit".to_string()],
        RepoOperationState::Rebasing => vec!["rebase".to_string(), "--continue".to_string()],
        RepoOperationState::CherryPicking => {
            vec!["cherry-pick".to_string(), "--continue".to_string()]
        }
        RepoOperationState::Reverting => vec!["revert".to_string(), "--continue".to_string()],
        RepoOperationState::Bisecting => {
            return Err(OpsError::InvalidPath(
                "bisect sessions do not support --continue".to_string(),
            ));
        }
    };
    run_pausable_op(runner, repo_path, git_dir, args)
}

/// Skip the current commit in a paused rebase / cherry-pick / revert.
pub fn skip_operation(
    runner: &CliRunner,
    repo_path: &Path,
    git_dir: &Path,
) -> Result<OperationOutcome, OpsError> {
    let state = detect_operation_state(git_dir)
        .map(|info| info.state)
        .ok_or_else(|| OpsError::InvalidPath("no in-progress operation to skip".to_string()))?;
    let args = match state {
        RepoOperationState::Rebasing => vec!["rebase".to_string(), "--skip".to_string()],
        RepoOperationState::CherryPicking => {
            vec!["cherry-pick".to_string(), "--skip".to_string()]
        }
        RepoOperationState::Reverting => vec!["revert".to_string(), "--skip".to_string()],
        other => {
            return Err(OpsError::InvalidPath(format!(
                "{} does not support --skip",
                other.badge_label()
            )));
        }
    };
    run_pausable_op(runner, repo_path, git_dir, args)
}

/// Abort the currently paused merge / rebase / cherry-pick / revert / bisect.
pub fn abort_operation(
    runner: &CliRunner,
    repo_path: &Path,
    git_dir: &Path,
) -> Result<(), OpsError> {
    let state = detect_operation_state(git_dir)
        .map(|info| info.state)
        .ok_or_else(|| OpsError::InvalidPath("no in-progress operation to abort".to_string()))?;
    let args = match state {
        RepoOperationState::Merging => vec!["merge", "--abort"],
        RepoOperationState::Rebasing => vec!["rebase", "--abort"],
        RepoOperationState::CherryPicking => vec!["cherry-pick", "--abort"],
        RepoOperationState::Reverting => vec!["revert", "--abort"],
        RepoOperationState::Bisecting => vec!["bisect", "reset"],
    };
    runner.run(CliRequest::write(repo_path.to_path_buf(), args))?;
    Ok(())
}

/// Resolve a conflicted path by taking our version (`git checkout --ours -- <path>`).
pub fn checkout_ours(runner: &CliRunner, repo_path: &Path, path: &str) -> Result<(), CliError> {
    runner.run(CliRequest::write(
        repo_path.to_path_buf(),
        ["checkout", "--ours", "--", path],
    ))?;
    Ok(())
}

/// Resolve a conflicted path by taking their version (`git checkout --theirs -- <path>`).
pub fn checkout_theirs(runner: &CliRunner, repo_path: &Path, path: &str) -> Result<(), CliError> {
    runner.run(CliRequest::write(
        repo_path.to_path_buf(),
        ["checkout", "--theirs", "--", path],
    ))?;
    Ok(())
}

/// Mark a conflicted path resolved (`git add -- <path>`).
pub fn mark_resolved(runner: &CliRunner, repo_path: &Path, path: &str) -> Result<(), CliError> {
    runner.run(CliRequest::write(
        repo_path.to_path_buf(),
        ["add", "--", path],
    ))?;
    Ok(())
}

/// Resolve a Modify/Delete (`UD` / `DU`) conflict by accepting deletion
/// (`git rm -- <path>`).
pub fn accept_delete(runner: &CliRunner, repo_path: &Path, path: &str) -> Result<(), CliError> {
    runner.run(CliRequest::write(
        repo_path.to_path_buf(),
        ["rm", "-f", "--", path],
    ))?;
    Ok(())
}

fn run_pausable_op(
    runner: &CliRunner,
    repo_path: &Path,
    git_dir: &Path,
    args: Vec<String>,
) -> Result<OperationOutcome, OpsError> {
    run_pausable_op_request(
        runner,
        git_dir,
        CliRequest::write(repo_path.to_path_buf(), args),
    )
}

fn run_pausable_op_request(
    runner: &CliRunner,
    git_dir: &Path,
    request: CliRequest,
) -> Result<OperationOutcome, OpsError> {
    match runner.run(request) {
        Ok(output) => Ok(OperationOutcome {
            completed: true,
            paused_state: detect_operation_state(git_dir).map(|info| info.state),
            message: if output.stdout.trim().is_empty() {
                output.stderr.trim().to_string()
            } else {
                output.stdout.trim().to_string()
            },
        }),
        Err(CliError::CommandFailed {
            stdout,
            stderr,
            exit_code,
            args,
        }) => {
            if let Some(info) = detect_operation_state(git_dir) {
                let message = format!("{}\n{}", stdout.trim(), stderr.trim())
                    .trim()
                    .to_string();
                Ok(OperationOutcome {
                    completed: false,
                    paused_state: Some(info.state),
                    message,
                })
            } else {
                Err(OpsError::Cli(CliError::CommandFailed {
                    args,
                    exit_code,
                    stdout,
                    stderr,
                }))
            }
        }
        Err(other) => Err(OpsError::Cli(other)),
    }
}
