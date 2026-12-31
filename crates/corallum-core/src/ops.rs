//! High-level Git operations built on top of [`CliRunner`].
//!
//! Every write operation is serialized per repository by `CliRunner` and
//! produces an audit record in the command log.

use std::collections::HashMap;
use std::path::{Component, Path, PathBuf};

use serde::{Deserialize, Serialize};

use crate::cli::{CancellationToken, CliError, CliRequest, CliRunner, GitProgress};

/// Errors produced by repository operations.
#[derive(Debug, thiserror::Error)]
pub enum OpsError {
    /// Underlying Git CLI command failed.
    #[error(transparent)]
    Cli(#[from] CliError),
    /// A path or ref name was rejected by validation.
    #[error("invalid path or name: {0}")]
    InvalidPath(String),
    /// Local file-system operation failed.
    #[error("file operation failed for {}: {source}", .path.display())]
    Io {
        /// The affected path.
        path: PathBuf,
        /// Underlying I/O error.
        #[source]
        source: std::io::Error,
    },
}

fn io_error(path: &Path) -> impl FnOnce(std::io::Error) -> OpsError + '_ {
    move |source| OpsError::Io {
        path: path.to_path_buf(),
        source,
    }
}

fn validate_ref_name(name: &str) -> Result<(), OpsError> {
    if name.is_empty() || name.starts_with('-') || name.contains('\0') {
        return Err(OpsError::InvalidPath(name.to_string()));
    }
    Ok(())
}

// ---------------------------------------------------------------------------
// Working tree & commits
// ---------------------------------------------------------------------------

/// A file-level discard target.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DiscardTarget {
    /// Path relative to the repository root.
    pub path: String,
    /// `true` when the path is untracked (the file is deleted from disk).
    pub untracked: bool,
}

/// Stage one or more files (`git add -- <paths>`).
pub fn stage_files(runner: &CliRunner, repo_path: &Path, paths: &[String]) -> Result<(), CliError> {
    if paths.is_empty() {
        return Ok(());
    }
    let mut args = vec!["add".to_string(), "--".to_string()];
    args.extend(paths.iter().cloned());
    runner.run(CliRequest::write(repo_path.to_path_buf(), args))?;
    Ok(())
}

/// Stage every change in the working tree (`git add -A`).
pub fn stage_all(runner: &CliRunner, repo_path: &Path) -> Result<(), CliError> {
    runner.run(CliRequest::write(repo_path.to_path_buf(), ["add", "-A"]))?;
    Ok(())
}

/// Unstage one or more files. Uses `git reset HEAD -- <paths>` normally and
/// falls back to `git rm --cached` when `HEAD` is unborn.
pub fn unstage_files(
    runner: &CliRunner,
    repo_path: &Path,
    paths: &[String],
    head_is_unborn: bool,
) -> Result<(), CliError> {
    if paths.is_empty() {
        return Ok(());
    }
    let mut args: Vec<String> = if head_is_unborn {
        vec![
            "rm".to_string(),
            "-r".to_string(),
            "--cached".to_string(),
            "--ignore-unmatch".to_string(),
            "--".to_string(),
        ]
    } else {
        vec!["reset".to_string(), "HEAD".to_string(), "--".to_string()]
    };
    args.extend(paths.iter().cloned());
    runner.run(CliRequest::write(repo_path.to_path_buf(), args))?;
    Ok(())
}

/// Unstage everything that is staged.
pub fn unstage_all(
    runner: &CliRunner,
    repo_path: &Path,
    head_is_unborn: bool,
) -> Result<(), CliError> {
    if head_is_unborn {
        runner.run(CliRequest::write(
            repo_path.to_path_buf(),
            ["rm", "-r", "--cached", "--ignore-unmatch", "--", "."],
        ))?;
    } else {
        runner.run(CliRequest::write(
            repo_path.to_path_buf(),
            ["reset", "HEAD", "--", "."],
        ))?;
    }
    Ok(())
}

/// Discard working tree changes for tracked files and/or delete untracked
/// files. Untracked paths escaping the repository workdir are rejected.
pub fn discard_files(
    runner: &CliRunner,
    repo_path: &Path,
    work_dir: &Path,
    targets: &[DiscardTarget],
) -> Result<(), OpsError> {
    let tracked: Vec<String> = targets
        .iter()
        .filter(|target| !target.untracked)
        .map(|target| target.path.clone())
        .collect();
    if !tracked.is_empty() {
        let mut args = vec!["checkout".to_string(), "--".to_string()];
        args.extend(tracked);
        runner.run(CliRequest::write(repo_path.to_path_buf(), args))?;
    }

    for target in targets.iter().filter(|target| target.untracked) {
        let full_path = resolve_within_workdir(work_dir, &target.path)?;
        if !full_path.exists() {
            continue;
        }
        let metadata = std::fs::symlink_metadata(&full_path).map_err(io_error(&full_path))?;
        if metadata.is_dir() {
            std::fs::remove_dir_all(&full_path).map_err(io_error(&full_path))?;
        } else {
            std::fs::remove_file(&full_path).map_err(io_error(&full_path))?;
        }
    }
    Ok(())
}

/// Resolve `relative` under `work_dir`, rejecting escaping or absolute paths.
/// If the target exists, symlinks are resolved and must remain inside
/// `work_dir`.
fn resolve_within_workdir(work_dir: &Path, relative: &str) -> Result<PathBuf, OpsError> {
    if relative.is_empty()
        || relative.contains('\0')
        || relative.starts_with('/')
        || relative.starts_with('\\')
    {
        return Err(OpsError::InvalidPath(relative.to_string()));
    }
    // Reject Windows drive-prefixed paths (e.g. `C:\...` / `C:/...`) on every
    // platform; `Path::components` only recognizes them as absolute on Windows.
    let bytes = relative.as_bytes();
    if bytes.len() >= 2 && bytes[0].is_ascii_alphabetic() && bytes[1] == b':' {
        return Err(OpsError::InvalidPath(relative.to_string()));
    }
    let rel_path = Path::new(relative);
    let mut out = work_dir.to_path_buf();
    for component in rel_path.components() {
        match component {
            Component::Normal(part) => out.push(part),
            Component::CurDir => {}
            _ => return Err(OpsError::InvalidPath(relative.to_string())),
        }
    }

    if out.exists() {
        let canonical_workdir =
            std::fs::canonicalize(work_dir).unwrap_or_else(|_| work_dir.to_path_buf());
        let canonical_target = std::fs::canonicalize(&out).unwrap_or_else(|_| out.clone());
        if !canonical_target.starts_with(&canonical_workdir) {
            return Err(OpsError::InvalidPath(relative.to_string()));
        }
    }
    Ok(out)
}

/// Create a commit whose message is piped via stdin (`git commit -F -`).
/// Returns the new `HEAD` commit OID.
pub fn commit(runner: &CliRunner, repo_path: &Path, message: &str) -> Result<String, OpsError> {
    commit_with_options(runner, repo_path, message, false, false)
}

/// Amend `HEAD` using a message piped via stdin. Returns the new `HEAD` OID.
pub fn commit_amend(
    runner: &CliRunner,
    repo_path: &Path,
    message: &str,
) -> Result<String, OpsError> {
    commit_with_options(runner, repo_path, message, true, false)
}

/// Create or amend a commit with optional GPG/SSH signing (`-S`).
pub fn commit_with_options(
    runner: &CliRunner,
    repo_path: &Path,
    message: &str,
    amend: bool,
    sign: bool,
) -> Result<String, OpsError> {
    let mut args = vec!["commit".to_string()];
    if amend {
        args.push("--amend".to_string());
    }
    if sign {
        args.push("-S".to_string());
    }
    args.push("-F".to_string());
    args.push("-".to_string());
    runner.run(CliRequest::write(repo_path.to_path_buf(), args).with_stdin_text(message))?;
    head_oid(runner, repo_path)
}

/// Create a `fixup!` commit targeting `target_oid` (`git commit --fixup=<oid>`).
/// Returns the new `HEAD` commit OID.
pub fn commit_fixup(
    runner: &CliRunner,
    repo_path: &Path,
    target_oid: &str,
    sign: bool,
) -> Result<String, OpsError> {
    validate_ref_name(target_oid)?;
    let mut args = vec!["commit".to_string(), format!("--fixup={target_oid}")];
    if sign {
        args.push("-S".to_string());
    }
    runner.run(CliRequest::write(repo_path.to_path_buf(), args))?;
    head_oid(runner, repo_path)
}

/// Signature verification status reported by Git (`%G?`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SignatureStatus {
    /// Valid signature (`G`).
    Good,
    /// Invalid signature (`B`).
    Bad,
    /// Good signature with unknown validity / untrusted (`U`).
    Untrusted,
    /// Expired signature or key (`X` / `Y`).
    Expired,
    /// Cannot verify / missing key (`E` / `R`).
    Unknown,
    /// Unsigned commit (`N`).
    None,
}

impl SignatureStatus {
    /// Short badge label for commit details.
    pub fn label(self) -> &'static str {
        match self {
            Self::Good => "已签名 ✓",
            Self::Untrusted => "签名未受信任",
            Self::Bad => "签名无效 ✕",
            Self::Expired => "签名已过期",
            Self::Unknown => "无法验证签名",
            Self::None => "未签名",
        }
    }
}

/// Parsed signature metadata for a commit.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CommitSignature {
    pub status: SignatureStatus,
    pub signer: String,
    pub key: String,
}

/// Inspect GPG/SSH signature status of `commit_oid`.
pub fn commit_signature(
    runner: &CliRunner,
    repo_path: &Path,
    commit_oid: &str,
) -> Result<CommitSignature, CliError> {
    let output = runner.run(CliRequest::read(
        repo_path.to_path_buf(),
        ["show", "-s", "--format=%G?\x1f%GS\x1f%GK", commit_oid],
    ))?;
    Ok(parse_commit_signature(&output.stdout))
}

/// Parse `git show -s --format=%G?%x1f%GS%x1f%GK` output.
pub fn parse_commit_signature(raw: &str) -> CommitSignature {
    let line = raw
        .lines()
        .next()
        .unwrap_or_default()
        .trim_end_matches('\r');
    let mut parts = line.splitn(3, '\x1f');
    let code = parts.next().unwrap_or("N").trim();
    let signer = parts.next().unwrap_or_default().trim().to_string();
    let key = parts.next().unwrap_or_default().trim().to_string();
    let status = match code {
        "G" => SignatureStatus::Good,
        "B" => SignatureStatus::Bad,
        "U" => SignatureStatus::Untrusted,
        "X" | "Y" => SignatureStatus::Expired,
        "E" | "R" => SignatureStatus::Unknown,
        _ => SignatureStatus::None,
    };
    CommitSignature {
        status,
        signer,
        key,
    }
}

fn head_oid(runner: &CliRunner, repo_path: &Path) -> Result<String, OpsError> {
    let output = runner.run(CliRequest::read(
        repo_path.to_path_buf(),
        ["rev-parse", "HEAD"],
    ))?;
    Ok(output.stdout.trim().to_string())
}

// ---------------------------------------------------------------------------
// Repository lifecycle
// ---------------------------------------------------------------------------

/// Initialize a new Git repository at `target_dir` (created if missing).
pub fn init_repo(runner: &CliRunner, target_dir: &Path) -> Result<(), OpsError> {
    std::fs::create_dir_all(target_dir).map_err(io_error(target_dir))?;
    runner
        .run(CliRequest::write(target_dir.to_path_buf(), ["init"]).with_working_dir(target_dir))?;
    Ok(())
}

/// Clone `url` into `target_dir`, streaming `--progress` updates to
/// `on_progress` and observing `token` for cancellation.
pub fn clone_repo<F>(
    runner: &CliRunner,
    url: &str,
    target_dir: &Path,
    token: Option<&CancellationToken>,
    on_progress: F,
) -> Result<(), OpsError>
where
    F: Fn(GitProgress) + Send + Sync + 'static,
{
    let absolute_target = if target_dir.is_absolute() {
        target_dir.to_path_buf()
    } else {
        std::env::current_dir()
            .map(|cwd| cwd.join(target_dir))
            .unwrap_or_else(|_| target_dir.to_path_buf())
    };
    let parent = absolute_target
        .parent()
        .ok_or_else(|| OpsError::InvalidPath(target_dir.display().to_string()))?
        .to_path_buf();
    std::fs::create_dir_all(&parent).map_err(io_error(&parent))?;
    let target_str = absolute_target
        .to_str()
        .ok_or_else(|| OpsError::InvalidPath(target_dir.display().to_string()))?
        .to_string();
    let request = CliRequest::write(
        absolute_target,
        ["clone", "--progress", "--", url, target_str.as_str()],
    )
    .with_working_dir(parent);
    runner.run_with_progress(request, token, on_progress)?;
    Ok(())
}

// ---------------------------------------------------------------------------
// Branches & tags
// ---------------------------------------------------------------------------

/// Create a branch at `start_point` (or `HEAD` when `None`).
pub fn create_branch(
    runner: &CliRunner,
    repo_path: &Path,
    name: &str,
    start_point: Option<&str>,
) -> Result<(), OpsError> {
    validate_ref_name(name)?;
    let mut args = vec!["branch".to_string(), "--".to_string(), name.to_string()];
    if let Some(start) = start_point {
        args.push(start.to_string());
    }
    runner.run(CliRequest::write(repo_path.to_path_buf(), args))?;
    Ok(())
}

/// Switch to an existing local branch (`git checkout <name>`).
pub fn checkout_branch(runner: &CliRunner, repo_path: &Path, name: &str) -> Result<(), OpsError> {
    validate_ref_name(name)?;
    runner.run(CliRequest::write(
        repo_path.to_path_buf(),
        ["checkout", name],
    ))?;
    Ok(())
}

/// Rename a local branch (`git branch -m <old> <new>`).
pub fn rename_branch(
    runner: &CliRunner,
    repo_path: &Path,
    old_name: &str,
    new_name: &str,
) -> Result<(), OpsError> {
    validate_ref_name(old_name)?;
    validate_ref_name(new_name)?;
    runner.run(CliRequest::write(
        repo_path.to_path_buf(),
        ["branch", "-m", old_name, new_name],
    ))?;
    Ok(())
}

/// Delete a local branch; `force` maps to `-D` instead of `-d`.
pub fn delete_branch(
    runner: &CliRunner,
    repo_path: &Path,
    name: &str,
    force: bool,
) -> Result<(), OpsError> {
    validate_ref_name(name)?;
    let flag = if force { "-D" } else { "-d" };
    runner.run(CliRequest::write(
        repo_path.to_path_buf(),
        ["branch", flag, "--", name],
    ))?;
    Ok(())
}

/// Create a lightweight tag, or an annotated tag when `message` is `Some`.
pub fn create_tag(
    runner: &CliRunner,
    repo_path: &Path,
    name: &str,
    target: Option<&str>,
    message: Option<&str>,
) -> Result<(), OpsError> {
    validate_ref_name(name)?;
    let mut args = vec!["tag".to_string()];
    if let Some(message) = message {
        args.extend(["-a".to_string(), "-m".to_string(), message.to_string()]);
    }
    args.extend(["--".to_string(), name.to_string()]);
    if let Some(target) = target {
        args.push(target.to_string());
    }
    runner.run(CliRequest::write(repo_path.to_path_buf(), args))?;
    Ok(())
}

/// Delete a tag (`git tag -d <name>`).
pub fn delete_tag(runner: &CliRunner, repo_path: &Path, name: &str) -> Result<(), OpsError> {
    validate_ref_name(name)?;
    runner.run(CliRequest::write(
        repo_path.to_path_buf(),
        ["tag", "-d", "--", name],
    ))?;
    Ok(())
}

/// Tracking status (ahead / behind / gone) for a local branch relative to its
/// configured upstream branch.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct BranchTracking {
    /// Upstream tracking branch short name (e.g. `origin/main`).
    pub upstream: Option<String>,
    /// Commits present locally but not on upstream.
    pub ahead: usize,
    /// Commits present on upstream but not locally.
    pub behind: usize,
    /// `true` when the configured upstream ref no longer exists (`[gone]`).
    pub gone: bool,
}

/// Parse Git's `%(upstream:track)` token (`[ahead 3, behind 2]`, `[ahead 1]`,
/// `[behind 5]`, `[gone]`, or empty string).
pub fn parse_upstream_track(raw: &str) -> (usize, usize, bool) {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return (0, 0, false);
    }
    let inner = trimmed
        .strip_prefix('[')
        .and_then(|s| s.strip_suffix(']'))
        .unwrap_or(trimmed);
    let mut ahead = 0usize;
    let mut behind = 0usize;
    let mut gone = false;
    for part in inner.split(',') {
        let token = part.trim();
        if let Some(n) = token.strip_prefix("ahead ") {
            ahead = n.trim().parse().unwrap_or(0);
        } else if let Some(n) = token.strip_prefix("behind ") {
            behind = n.trim().parse().unwrap_or(0);
        } else if token == "gone" {
            gone = true;
        }
    }
    (ahead, behind, gone)
}

/// Fast in-process upstream tracking calculation using `gix` config & refs.
///
/// For up-to-date branches (`local_oid == upstream_oid`), returns `(0, 0, false)`
/// immediately without spawning `git.exe`. Returns `None` if any branch has
/// diverged from its upstream so the caller can fall back to the authoritative
/// `git for-each-ref` batch only when needed.
pub fn list_branch_tracking_fast(
    gix_repo: &crate::gix_repo::GixRepo,
) -> Option<HashMap<String, BranchTracking>> {
    let repo = gix_repo.inner().to_thread_local();
    let cfg = repo.config_snapshot();
    let mut out = HashMap::new();
    let refs = repo.references().ok()?;
    let local_iter = refs.local_branches().ok()?;
    for item in local_iter {
        let mut r = item.ok()?;
        let short = r.name().shorten().to_string();
        let remote_key = format!("branch.{short}.remote");
        let Some(remote) = cfg.string(&remote_key) else {
            continue;
        };
        let merge_key = format!("branch.{short}.merge");
        let Some(merge) = cfg.string(&merge_key) else {
            continue;
        };
        let remote_s = remote.to_string();
        let merge_s = merge.to_string();
        let merge_short = merge_s
            .strip_prefix("refs/heads/")
            .unwrap_or(merge_s.as_str());
        let upstream_full = format!("refs/remotes/{remote_s}/{merge_short}");
        let upstream_short = format!("{remote_s}/{merge_short}");
        let Ok(local_id) = r.peel_to_id() else {
            return None;
        };
        match repo.try_find_reference(upstream_full.as_str()).ok()? {
            None => {
                out.insert(
                    short,
                    BranchTracking {
                        upstream: Some(upstream_short),
                        ahead: 0,
                        behind: 0,
                        gone: true,
                    },
                );
            }
            Some(mut up_ref) => {
                let Ok(up_id) = up_ref.peel_to_id() else {
                    return None;
                };
                if local_id.detach() == up_id.detach() {
                    out.insert(
                        short,
                        BranchTracking {
                            upstream: Some(upstream_short),
                            ahead: 0,
                            behind: 0,
                            gone: false,
                        },
                    );
                } else if let Some((ahead, behind)) = gix_repo
                    .cached_tracking_ab(&local_id.detach().to_string(), &up_id.detach().to_string())
                {
                    out.insert(
                        short,
                        BranchTracking {
                            upstream: Some(upstream_short),
                            ahead,
                            behind,
                            gone: false,
                        },
                    );
                } else {
                    // Uncached diverged branch: fall back once to authoritative `git for-each-ref`.
                    return None;
                }
            }
        }
    }
    Some(out)
}

/// Fetch upstream tracking counts (`ahead` / `behind` / `gone`) for all local
/// branches in a single batched `git for-each-ref` call.
pub fn list_branch_tracking(
    runner: &CliRunner,
    repo_path: &Path,
) -> Result<HashMap<String, BranchTracking>, OpsError> {
    let output = runner.run(CliRequest::read(
        repo_path.to_path_buf(),
        [
            "for-each-ref",
            "--format=%(refname:short)\x1f%(upstream:short)\x1f%(upstream:track)",
            "refs/heads",
        ],
    ))?;
    let mut map = HashMap::new();
    for line in output.stdout.lines() {
        let line = line.trim_end_matches('\r');
        if line.is_empty() {
            continue;
        }
        let mut parts = line.splitn(3, '\x1f');
        let Some(name) = parts.next() else {
            continue;
        };
        let upstream_raw = parts.next().unwrap_or("").trim();
        let track_raw = parts.next().unwrap_or("");
        if upstream_raw.is_empty() {
            continue;
        }
        let (ahead, behind, gone) = parse_upstream_track(track_raw);
        map.insert(
            name.to_string(),
            BranchTracking {
                upstream: Some(upstream_raw.to_string()),
                ahead,
                behind,
                gone,
            },
        );
    }
    Ok(map)
}

// ---------------------------------------------------------------------------
// Stashes
// ---------------------------------------------------------------------------

/// One entry from `git stash list`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct StashEntry {
    /// Zero-based stash index as used in `stash@{index}`.
    pub index: usize,
    /// Full 40-character commit OID for this stash entry, if available.
    #[serde(default)]
    pub oid: Option<String>,
    /// Stash subject line (e.g. `WIP on main: 1234567 message`).
    pub message: String,
}

/// List stash entries ordered newest-first (`stash@{0}` first).
pub fn list_stashes(runner: &CliRunner, repo_path: &Path) -> Result<Vec<StashEntry>, OpsError> {
    let output = runner.run(CliRequest::read(
        repo_path.to_path_buf(),
        ["stash", "list", "--format=%gd\x1f%H\x1f%gs"],
    ))?;
    let mut entries = Vec::new();
    for line in output.stdout.lines() {
        let line = line.trim_end_matches('\r');
        if line.is_empty() {
            continue;
        }
        let mut parts = line.splitn(3, '\x1f');
        let (Some(selector), Some(oid), Some(message)) = (parts.next(), parts.next(), parts.next())
        else {
            continue;
        };
        let index = selector
            .trim()
            .strip_prefix("stash@{")
            .and_then(|rest| rest.strip_suffix('}'))
            .and_then(|digits| digits.parse::<usize>().ok())
            .unwrap_or(entries.len());
        let oid = {
            let trimmed = oid.trim();
            (!trimmed.is_empty()).then(|| trimmed.to_string())
        };
        entries.push(StashEntry {
            index,
            oid,
            message: message.to_string(),
        });
    }
    Ok(entries)
}

/// Read stash entries directly from `<common_dir>/logs/refs/stash` without
/// spawning `git stash list`.
///
/// Entries are ordered newest-first (`index = 0` is the newest stash).
/// Returns an empty list when the stash reflog does not exist.
pub fn list_stashes_fast(common_dir: &Path) -> Result<Vec<StashEntry>, OpsError> {
    let stash_log = common_dir.join("logs").join("refs").join("stash");
    let content = match std::fs::read_to_string(&stash_log) {
        Ok(text) => text,
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => return Ok(Vec::new()),
        Err(err) => {
            return Err(OpsError::Io {
                path: stash_log,
                source: err,
            });
        }
    };
    let mut entries = Vec::new();
    for line in content.lines().rev() {
        let line = line.trim_end_matches('\r');
        if line.is_empty() {
            continue;
        }
        let Some((meta, message)) = line.split_once('\t') else {
            continue;
        };
        // Reflog format: `<old_oid> <new_oid> <identity> <timestamp> <tz>\t<message>`
        let oid = meta
            .split_whitespace()
            .nth(1)
            .filter(|s| s.len() >= 40 && s.bytes().all(|b| b.is_ascii_hexdigit()))
            .map(str::to_string);
        entries.push(StashEntry {
            index: entries.len(),
            oid,
            message: message.to_string(),
        });
    }
    Ok(entries)
}

/// Create a stash entry (optionally including untracked files).
pub fn stash_push(
    runner: &CliRunner,
    repo_path: &Path,
    message: Option<&str>,
    include_untracked: bool,
) -> Result<(), OpsError> {
    let mut args = vec!["stash".to_string(), "push".to_string()];
    if include_untracked {
        args.push("--include-untracked".to_string());
    }
    if let Some(message) = message {
        args.extend(["-m".to_string(), message.to_string()]);
    }
    runner.run(CliRequest::write(repo_path.to_path_buf(), args))?;
    Ok(())
}

fn stash_selector(index: usize) -> String {
    format!("stash@{{{index}}}")
}

/// Apply `stash@{index}` while keeping the stash entry.
pub fn stash_apply(runner: &CliRunner, repo_path: &Path, index: usize) -> Result<(), OpsError> {
    runner.run(CliRequest::write(
        repo_path.to_path_buf(),
        ["stash", "apply", &stash_selector(index)],
    ))?;
    Ok(())
}

/// Apply and remove `stash@{index}`.
pub fn stash_pop(runner: &CliRunner, repo_path: &Path, index: usize) -> Result<(), OpsError> {
    runner.run(CliRequest::write(
        repo_path.to_path_buf(),
        ["stash", "pop", &stash_selector(index)],
    ))?;
    Ok(())
}

/// Drop `stash@{index}` without applying it.
pub fn stash_drop(runner: &CliRunner, repo_path: &Path, index: usize) -> Result<(), OpsError> {
    runner.run(CliRequest::write(
        repo_path.to_path_buf(),
        ["stash", "drop", &stash_selector(index)],
    ))?;
    Ok(())
}

// ---------------------------------------------------------------------------
// Remotes & synchronization
// ---------------------------------------------------------------------------

/// A configured Git remote with its fetch and push URLs.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RemoteInfo {
    /// Remote name (e.g. `origin`).
    pub name: String,
    /// Fetch URL as reported by `git remote -v`.
    pub fetch_url: String,
    /// Push URL as reported by `git remote -v`.
    pub push_url: String,
}

/// List configured remotes in the order reported by `git remote -v`.
pub fn list_remotes(runner: &CliRunner, repo_path: &Path) -> Result<Vec<RemoteInfo>, OpsError> {
    let output = runner.run(CliRequest::read(repo_path.to_path_buf(), ["remote", "-v"]))?;
    let mut remotes: Vec<RemoteInfo> = Vec::new();
    for line in output.stdout.lines() {
        let line = line.trim_end_matches('\r');
        let Some((name, rest)) = line.split_once('\t') else {
            continue;
        };
        let Some((url, kind)) = rest.rsplit_once(" (") else {
            continue;
        };
        let kind = kind.trim_end_matches(')');
        let url = url.to_string();
        let existing = remotes.iter_mut().find(|remote| remote.name == name);
        match existing {
            Some(remote) => {
                if kind == "fetch" {
                    remote.fetch_url = url;
                } else if kind == "push" {
                    remote.push_url = url;
                }
            }
            None => remotes.push(RemoteInfo {
                name: name.to_string(),
                fetch_url: if kind == "fetch" {
                    url.clone()
                } else {
                    String::new()
                },
                push_url: if kind == "push" { url } else { String::new() },
            }),
        }
    }
    Ok(remotes)
}

/// Fetch from a remote (`git fetch --progress [remote]`).
pub fn fetch<F>(
    runner: &CliRunner,
    repo_path: &Path,
    remote: Option<&str>,
    token: Option<&CancellationToken>,
    on_progress: F,
) -> Result<(), OpsError>
where
    F: Fn(GitProgress) + Send + Sync + 'static,
{
    let mut args = vec!["fetch".to_string(), "--progress".to_string()];
    if let Some(remote) = remote {
        args.push(remote.to_string());
    }
    runner.run_with_progress(
        CliRequest::write(repo_path.to_path_buf(), args),
        token,
        on_progress,
    )?;
    Ok(())
}

/// Build the CLI argument list for `git pull`.
pub fn build_pull_args(remote: Option<&str>, autostash: bool, ff_only: bool) -> Vec<String> {
    let mut args = vec!["pull".to_string()];
    if ff_only {
        args.push("--ff-only".to_string());
    }
    if autostash {
        args.push("--autostash".to_string());
    }
    args.push("--progress".to_string());
    if let Some(remote) = remote {
        args.push(remote.to_string());
    }
    args
}

/// Pull from a remote (`git pull --progress [remote]`).
pub fn pull<F>(
    runner: &CliRunner,
    repo_path: &Path,
    remote: Option<&str>,
    token: Option<&CancellationToken>,
    on_progress: F,
) -> Result<(), OpsError>
where
    F: Fn(GitProgress) + Send + Sync + 'static,
{
    pull_with_options(runner, repo_path, remote, false, token, on_progress)
}

/// Pull from a remote with explicit options (`--autostash` when enabled).
pub fn pull_with_options<F>(
    runner: &CliRunner,
    repo_path: &Path,
    remote: Option<&str>,
    autostash: bool,
    token: Option<&CancellationToken>,
    on_progress: F,
) -> Result<(), OpsError>
where
    F: Fn(GitProgress) + Send + Sync + 'static,
{
    let args = build_pull_args(remote, autostash, false);
    runner.run_with_progress(
        CliRequest::write(repo_path.to_path_buf(), args),
        token,
        on_progress,
    )?;
    Ok(())
}

/// Push to a remote (`git push --progress [-u] [remote] [branch]`).
#[allow(clippy::too_many_arguments)]
pub fn push<F>(
    runner: &CliRunner,
    repo_path: &Path,
    remote: Option<&str>,
    branch: Option<&str>,
    set_upstream: bool,
    token: Option<&CancellationToken>,
    on_progress: F,
) -> Result<(), OpsError>
where
    F: Fn(GitProgress) + Send + Sync + 'static,
{
    let mut args = vec!["push".to_string(), "--progress".to_string()];
    if set_upstream {
        args.push("-u".to_string());
    }
    if let Some(remote) = remote {
        args.push(remote.to_string());
    }
    if let Some(branch) = branch {
        args.push(branch.to_string());
    }
    runner.run_with_progress(
        CliRequest::write(repo_path.to_path_buf(), args),
        token,
        on_progress,
    )?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::build_pull_args;

    #[test]
    fn build_pull_args_respects_autostash_and_ff_only() {
        assert_eq!(
            build_pull_args(None, true, false),
            vec!["pull", "--autostash", "--progress"]
        );
        assert_eq!(
            build_pull_args(Some("origin"), false, false),
            vec!["pull", "--progress", "origin"]
        );
        assert_eq!(
            build_pull_args(None, true, true),
            vec!["pull", "--ff-only", "--autostash", "--progress"]
        );
        assert_eq!(
            build_pull_args(Some("upstream"), true, true),
            vec!["pull", "--ff-only", "--autostash", "--progress", "upstream"]
        );
    }
}
