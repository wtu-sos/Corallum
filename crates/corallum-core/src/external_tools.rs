//! External 2-way Diff and 3-way Merge tool invocation helpers.
//!
//! For conflicted files, Git index stages `:1:` (Base), `:2:` (Ours), and
//! `:3:` (Theirs) are materialized into a disposable temp directory (falling
//! back to empty temp files when a stage is missing, e.g. `AA` both-added or
//! `DU`/`UD` modify-delete conflicts), then the configured external tool is
//! executed with `$MERGED` pointing at the working-tree file.

use std::path::{Path, PathBuf};
use std::time::Instant;

use corallum_platform::{PlatformError, PlatformServices, expand_tool_args};

use crate::cli::{CliError, CliRequest, CliRunner, CommandMode};

/// Result of launching an external 3-way merge tool on a conflicted file.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ExternalMergeResult {
    /// Exit code returned by the merge tool.
    pub exit_code: Option<i32>,
    /// `true` when the working tree file no longer contains conflict markers
    /// (`<<<<<<<` / `>>>>>>>`).
    pub conflict_markers_cleared: bool,
    /// Path to the merged file.
    pub merged_path: PathBuf,
}

/// Errors produced by external Diff/Merge launching.
#[derive(Debug, thiserror::Error)]
pub enum ExternalToolError {
    /// Git command failed.
    #[error(transparent)]
    Cli(#[from] CliError),
    /// Platform launch error.
    #[error(transparent)]
    Platform(#[from] PlatformError),
    /// Temp file I/O failed.
    #[error("temp file I/O error: {0}")]
    Io(#[from] std::io::Error),
}

/// Launch an external 2-way diff tool comparing the index/HEAD version of
/// `rel_path` against its working-tree copy.
pub fn launch_external_diff(
    runner: &CliRunner,
    platform: &dyn PlatformServices,
    repo_path: &Path,
    rel_path: &str,
    program: &Path,
    arg_template: &[String],
) -> Result<(), ExternalToolError> {
    let temp = tempfile::tempdir()?;
    let file_name = Path::new(rel_path)
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_else(|| "file".to_string());
    let local_path = temp.path().join(format!("HEAD-{file_name}"));
    let head_bytes = read_git_object_or_empty(runner, repo_path, &format!("HEAD:{rel_path}"));
    std::fs::write(&local_path, head_bytes)?;

    let remote_path = repo_path.join(rel_path);
    let args = expand_tool_args(
        arg_template,
        None,
        Some(&local_path),
        Some(&remote_path),
        None,
    );
    let started = Instant::now();
    // Wait on detached-or-blocking? Diff viewers like `code --wait` stay open;
    // keep the temp dir alive until exit in the caller's background thread.
    let exit_code = platform.run_external_wait(program, &args, Some(repo_path))?;
    runner.record_external(
        program.display().to_string(),
        repo_path.to_path_buf(),
        args,
        CommandMode::Read,
        started.elapsed().as_millis() as u64,
        exit_code,
        "",
        "",
    );
    Ok(())
}

/// Materialize `:1:` (Base), `:2:` (Ours), and `:3:` (Theirs) into a temporary
/// directory, launch the external merge tool pointing `$MERGED` at the working
/// tree file, wait for exit, clean up temp files, and check whether conflict
/// markers remain.
pub fn launch_external_merge(
    runner: &CliRunner,
    platform: &dyn PlatformServices,
    repo_path: &Path,
    rel_path: &str,
    program: &Path,
    arg_template: &[String],
) -> Result<ExternalMergeResult, ExternalToolError> {
    let temp = tempfile::tempdir()?;
    let file_name = Path::new(rel_path)
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_else(|| "file".to_string());

    let base_path = temp.path().join(format!("BASE-{file_name}"));
    let ours_path = temp.path().join(format!("OURS-{file_name}"));
    let theirs_path = temp.path().join(format!("THEIRS-{file_name}"));
    let merged_path = repo_path.join(rel_path);

    // Missing stages (e.g. `:1:` in AA both-added, or `:2:`/`:3:` in DU/UD)
    // gracefully become empty temp files rather than failing with exit 128.
    std::fs::write(
        &base_path,
        read_git_object_or_empty(runner, repo_path, &format!(":1:{rel_path}")),
    )?;
    std::fs::write(
        &ours_path,
        read_git_object_or_empty(runner, repo_path, &format!(":2:{rel_path}")),
    )?;
    std::fs::write(
        &theirs_path,
        read_git_object_or_empty(runner, repo_path, &format!(":3:{rel_path}")),
    )?;

    let args = expand_tool_args(
        arg_template,
        Some(&base_path),
        Some(&ours_path),
        Some(&theirs_path),
        Some(&merged_path),
    );
    let started = Instant::now();
    let exit_code = platform.run_external_wait(program, &args, Some(repo_path))?;
    runner.record_external(
        program.display().to_string(),
        repo_path.to_path_buf(),
        args,
        CommandMode::Write,
        started.elapsed().as_millis() as u64,
        exit_code,
        "",
        "",
    );
    // `temp` drops here, cleaning up BASE/OURS/THEIRS stage files.

    let conflict_markers_cleared = match std::fs::read_to_string(&merged_path) {
        Ok(content) => !has_conflict_markers(&content),
        Err(_) => false,
    };

    Ok(ExternalMergeResult {
        exit_code,
        conflict_markers_cleared,
        merged_path,
    })
}

/// Returns `true` when `content` contains standard Git conflict markers at the
/// start of a line.
pub fn has_conflict_markers(content: &str) -> bool {
    content
        .lines()
        .any(|line| line.starts_with("<<<<<<<") || line.starts_with(">>>>>>>"))
}

fn read_git_object_or_empty(runner: &CliRunner, repo_path: &Path, spec: &str) -> Vec<u8> {
    runner
        .run(CliRequest::read(repo_path.to_path_buf(), ["show", spec]))
        .map(|out| out.stdout.into_bytes())
        .unwrap_or_default()
}
