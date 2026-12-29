//! Git Bisect wizard operations wrapped over [`CliRunner`].

use std::path::Path;

use serde::{Deserialize, Serialize};

use crate::cli::{CliError, CliRequest, CliRunner};

/// Parsed outcome of a `git bisect` step.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct BisectOutcome {
    /// Human-readable message emitted by Git (often contains remaining steps
    /// or the first bad commit).
    pub message: String,
    /// `true` when Git identified the first bad commit.
    pub found_culprit: bool,
    /// First bad commit OID when identified.
    pub culprit_oid: Option<String>,
}

/// Start a bisect session (`git bisect start <bad> <good>`).
pub fn bisect_start(
    runner: &CliRunner,
    repo_path: &Path,
    bad: &str,
    good: &str,
) -> Result<BisectOutcome, CliError> {
    let output = runner.run(CliRequest::write(
        repo_path.to_path_buf(),
        ["bisect", "start", bad, good],
    ))?;
    Ok(parse_bisect_output(&format!(
        "{}\n{}",
        output.stdout, output.stderr
    )))
}

/// Mark current (or specified) commit good (`git bisect good [rev]`).
pub fn bisect_good(
    runner: &CliRunner,
    repo_path: &Path,
    rev: Option<&str>,
) -> Result<BisectOutcome, CliError> {
    let mut args = vec!["bisect".to_string(), "good".to_string()];
    if let Some(r) = rev {
        args.push(r.to_string());
    }
    let output = runner.run(CliRequest::write(repo_path.to_path_buf(), args))?;
    Ok(parse_bisect_output(&format!(
        "{}\n{}",
        output.stdout, output.stderr
    )))
}

/// Mark current (or specified) commit bad (`git bisect bad [rev]`).
pub fn bisect_bad(
    runner: &CliRunner,
    repo_path: &Path,
    rev: Option<&str>,
) -> Result<BisectOutcome, CliError> {
    let mut args = vec!["bisect".to_string(), "bad".to_string()];
    if let Some(r) = rev {
        args.push(r.to_string());
    }
    let output = runner.run(CliRequest::write(repo_path.to_path_buf(), args))?;
    Ok(parse_bisect_output(&format!(
        "{}\n{}",
        output.stdout, output.stderr
    )))
}

/// Skip current (or specified) commit (`git bisect skip [rev]`).
pub fn bisect_skip(
    runner: &CliRunner,
    repo_path: &Path,
    rev: Option<&str>,
) -> Result<BisectOutcome, CliError> {
    let mut args = vec!["bisect".to_string(), "skip".to_string()];
    if let Some(r) = rev {
        args.push(r.to_string());
    }
    let output = runner.run(CliRequest::write(repo_path.to_path_buf(), args))?;
    Ok(parse_bisect_output(&format!(
        "{}\n{}",
        output.stdout, output.stderr
    )))
}

/// End the bisect session and restore original HEAD (`git bisect reset`).
pub fn bisect_reset(runner: &CliRunner, repo_path: &Path) -> Result<(), CliError> {
    runner.run(CliRequest::write(
        repo_path.to_path_buf(),
        ["bisect", "reset"],
    ))?;
    Ok(())
}

/// Check whether a bisect session is currently active in `git_dir`.
pub fn bisect_is_active(git_dir: &Path) -> bool {
    git_dir.join("BISECT_LOG").is_file()
}

fn parse_bisect_output(combined: &str) -> BisectOutcome {
    let trimmed = combined.trim().to_string();
    let culprit_oid = trimmed
        .lines()
        .find(|line| {
            line.contains("is the first bad commit")
                || line.contains("is the first 'bad' commit")
                || line.contains("is the first new commit")
        })
        .and_then(|line| line.split_whitespace().next())
        .map(str::to_string);
    BisectOutcome {
        found_culprit: culprit_oid.is_some(),
        culprit_oid,
        message: trimmed,
    }
}
