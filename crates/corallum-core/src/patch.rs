//! Pure-Rust Hunk-level and Line-level unified patch synthesis and execution.
//!
//! Operates on [`FileDiff`] / [`DiffHunk`] models produced by [`crate::diff`]
//! and preserves exact LF / CRLF line endings and `\ No newline at end of file`
//! markers so `git apply --unidiff-zero --whitespace=nowarn -` succeeds cleanly
//! on Windows and Unix alike.

use std::collections::BTreeSet;
use std::path::Path;

use crate::cli::{CliError, CliRequest, CliRunner};
use crate::diff::{DiffHunk, DiffLineKind, FileDiff, FileDiffStatus, LineEnding};

/// Patch application direction.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PatchMode {
    /// Stage changes from the working tree into the index
    /// (`git apply --cached --unidiff-zero --whitespace=nowarn -`).
    Stage,
    /// Unstage changes from the index
    /// (`git apply --cached --reverse --unidiff-zero --whitespace=nowarn -`).
    Unstage,
    /// Discard changes from the working tree
    /// (`git apply --reverse --unidiff-zero --whitespace=nowarn -`).
    Discard,
}

/// Errors produced by partial patch synthesis or application.
#[derive(Debug, thiserror::Error)]
pub enum PatchError {
    /// Underlying Git CLI command failed.
    #[error(transparent)]
    Cli(#[from] CliError),
    /// Partial staging is not supported for this diff (binary, symlink,
    /// mode-only change, truncated diff, etc.).
    #[error("partial patch operation unsupported: {0}")]
    Unsupported(String),
    /// Selected hunk index or line set is invalid or empty.
    #[error("invalid patch selection: {0}")]
    InvalidSelection(String),
}

/// Ensure `diff` is eligible for hunk/line-level partial operations.
pub fn validate_partial_diff(diff: &FileDiff) -> Result<(), PatchError> {
    if diff.is_binary {
        return Err(PatchError::Unsupported(
            "binary files only support file-level staging".to_string(),
        ));
    }
    if diff.is_truncated {
        return Err(PatchError::Unsupported(
            "truncated diff cannot be partially applied; load full diff first".to_string(),
        ));
    }
    if diff.old_mode == Some(0o120000) || diff.new_mode == Some(0o120000) {
        return Err(PatchError::Unsupported(
            "symbolic links only support file-level staging".to_string(),
        ));
    }
    if diff.status == FileDiffStatus::TypeChanged {
        return Err(PatchError::Unsupported(
            "type changes only support file-level staging".to_string(),
        ));
    }
    if diff.old_mode.is_some()
        && diff.new_mode.is_some()
        && diff.old_mode != diff.new_mode
        && diff.hunks.is_empty()
    {
        return Err(PatchError::Unsupported(
            "mode-only changes only support file-level staging".to_string(),
        ));
    }
    if diff.hunks.is_empty() {
        return Err(PatchError::Unsupported(
            "diff contains no text hunks to apply".to_string(),
        ));
    }
    Ok(())
}

/// Synthesize a minimal valid unified patch for the entire `hunk_index` of
/// `diff`.
pub fn build_hunk_patch(
    diff: &FileDiff,
    hunk_index: usize,
    mode: PatchMode,
) -> Result<Vec<u8>, PatchError> {
    validate_partial_diff(diff)?;
    let hunk = diff.hunks.get(hunk_index).ok_or_else(|| {
        PatchError::InvalidSelection(format!("hunk index {hunk_index} out of range"))
    })?;
    let all_changed: BTreeSet<usize> = hunk
        .lines
        .iter()
        .enumerate()
        .filter(|(_, line)| matches!(line.kind, DiffLineKind::Added | DiffLineKind::Removed))
        .map(|(idx, _)| idx)
        .collect();
    if all_changed.is_empty() {
        return Err(PatchError::InvalidSelection(
            "hunk contains no added or removed lines".to_string(),
        ));
    }
    build_selected_lines_patch(diff, hunk_index, &all_changed, mode)
}

/// Synthesize a minimal valid unified patch for `selected_line_indices` (0-based
/// indices into `diff.hunks[hunk_index].lines`).
///
/// * For [`PatchMode::Stage`] (forward apply): selected `+`/`-` are kept,
///   unselected `+` are dropped, unselected `-` become context `' '`.
/// * For [`PatchMode::Unstage`] / [`PatchMode::Discard`] (reverse apply):
///   selected `+`/`-` are kept, unselected `+` become context `' '`, unselected
///   `-` are dropped.
pub fn build_selected_lines_patch(
    diff: &FileDiff,
    hunk_index: usize,
    selected_line_indices: &BTreeSet<usize>,
    mode: PatchMode,
) -> Result<Vec<u8>, PatchError> {
    validate_partial_diff(diff)?;
    let hunk = diff.hunks.get(hunk_index).ok_or_else(|| {
        PatchError::InvalidSelection(format!("hunk index {hunk_index} out of range"))
    })?;
    let is_reverse = matches!(mode, PatchMode::Unstage | PatchMode::Discard);

    let mut body = Vec::<u8>::new();
    let mut old_count = 0u32;
    let mut new_count = 0u32;
    let mut selected_any = false;
    let mut last_line_emitted = false;

    for (idx, line) in hunk.lines.iter().enumerate() {
        let selected = selected_line_indices.contains(&idx);
        match line.kind {
            DiffLineKind::Context => {
                emit_line(&mut body, ' ', &line.content, line.line_ending);
                old_count += 1;
                new_count += 1;
                last_line_emitted = true;
            }
            DiffLineKind::Added => {
                if selected {
                    emit_line(&mut body, '+', &line.content, line.line_ending);
                    new_count += 1;
                    selected_any = true;
                    last_line_emitted = true;
                } else if is_reverse {
                    emit_line(&mut body, ' ', &line.content, line.line_ending);
                    old_count += 1;
                    new_count += 1;
                    last_line_emitted = true;
                } else {
                    last_line_emitted = false;
                }
            }
            DiffLineKind::Removed => {
                if selected {
                    emit_line(&mut body, '-', &line.content, line.line_ending);
                    old_count += 1;
                    selected_any = true;
                    last_line_emitted = true;
                } else if !is_reverse {
                    emit_line(&mut body, ' ', &line.content, line.line_ending);
                    old_count += 1;
                    new_count += 1;
                    last_line_emitted = true;
                } else {
                    last_line_emitted = false;
                }
            }
            DiffLineKind::NoNewlineMarker => {
                if last_line_emitted {
                    body.extend_from_slice(b"\\ No newline at end of file\n");
                }
            }
        }
    }

    if !selected_any {
        return Err(PatchError::InvalidSelection(
            "no added or removed lines were selected".to_string(),
        ));
    }

    let (header_old_path, header_new_path) = patch_header_paths(diff, hunk, mode);
    let old_start = adjust_start(hunk.old_start, old_count);
    let new_start = adjust_start(hunk.new_start, new_count);

    let mut patch = Vec::<u8>::with_capacity(body.len() + 256);
    patch.extend_from_slice(format!("--- {header_old_path}\n").as_bytes());
    patch.extend_from_slice(format!("+++ {header_new_path}\n").as_bytes());
    patch.extend_from_slice(
        format!("@@ -{old_start},{old_count} +{new_start},{new_count} @@\n").as_bytes(),
    );
    patch.extend_from_slice(&body);
    Ok(patch)
}

fn adjust_start(original: u32, count: u32) -> u32 {
    if count == 0 {
        original
    } else if original == 0 {
        1
    } else {
        original
    }
}

fn patch_header_paths(diff: &FileDiff, _hunk: &DiffHunk, _mode: PatchMode) -> (String, String) {
    let old_rel = diff
        .old_path
        .as_deref()
        .or(diff.new_path.as_deref())
        .map(to_git_path)
        .unwrap_or_default();
    let new_rel = diff
        .new_path
        .as_deref()
        .or(diff.old_path.as_deref())
        .map(to_git_path)
        .unwrap_or_default();

    let old_header = if diff.status == FileDiffStatus::Added || diff.old_path.is_none() {
        // When `git add -N` is used for untracked files, the file exists as an
        // empty blob in the index; `git apply` accepts either `/dev/null` or
        // `a/<path>`. Using `a/<path>` for non-Added keeps renames exact.
        "/dev/null".to_string()
    } else {
        format!("a/{old_rel}")
    };
    let new_header = if diff.status == FileDiffStatus::Deleted || diff.new_path.is_none() {
        "/dev/null".to_string()
    } else {
        format!("b/{new_rel}")
    };

    (old_header, new_header)
}

fn to_git_path(path: &Path) -> String {
    path.to_string_lossy().replace('\\', "/")
}

fn emit_line(out: &mut Vec<u8>, prefix: char, content: &str, ending: LineEnding) {
    out.push(prefix as u8);
    out.extend_from_slice(content.as_bytes());
    match ending {
        LineEnding::CrLf => out.extend_from_slice(b"\r\n"),
        LineEnding::Lf | LineEnding::None => out.push(b'\n'),
    }
}

/// Apply a synthesized unified patch via `git apply`.
pub fn apply_patch_bytes(
    runner: &CliRunner,
    repo_path: &Path,
    patch: &[u8],
    mode: PatchMode,
) -> Result<(), PatchError> {
    let mut args = vec!["apply".to_string()];
    match mode {
        PatchMode::Stage => {
            args.push("--cached".to_string());
        }
        PatchMode::Unstage => {
            args.push("--cached".to_string());
            args.push("--reverse".to_string());
        }
        PatchMode::Discard => {
            args.push("--reverse".to_string());
        }
    }
    args.push("--unidiff-zero".to_string());
    args.push("--whitespace=nowarn".to_string());
    args.push("-".to_string());

    runner.run(CliRequest::write(repo_path.to_path_buf(), args).with_stdin(patch.to_vec()))?;
    Ok(())
}

/// Stage one hunk of `diff`. If `is_untracked` is `true`, runs
/// `git add -N -- <path>` first so partial staging works on untracked files.
pub fn stage_hunk(
    runner: &CliRunner,
    repo_path: &Path,
    diff: &FileDiff,
    hunk_index: usize,
    is_untracked: bool,
) -> Result<(), PatchError> {
    validate_partial_diff(diff)?;
    let path = target_path(diff)?;
    if is_untracked {
        intent_to_add(runner, repo_path, &path)?;
    }
    let patch = build_hunk_patch(diff, hunk_index, PatchMode::Stage)?;
    let patch = if is_untracked {
        rewrite_added_header_for_intent_to_add(&patch, &path)
    } else {
        patch
    };
    apply_patch_bytes(runner, repo_path, &patch, PatchMode::Stage)
}

/// Stage a selected subset of lines from one hunk of `diff`.
pub fn stage_lines(
    runner: &CliRunner,
    repo_path: &Path,
    diff: &FileDiff,
    hunk_index: usize,
    selected_line_indices: &BTreeSet<usize>,
    is_untracked: bool,
) -> Result<(), PatchError> {
    validate_partial_diff(diff)?;
    let path = target_path(diff)?;
    if is_untracked {
        intent_to_add(runner, repo_path, &path)?;
    }
    let patch =
        build_selected_lines_patch(diff, hunk_index, selected_line_indices, PatchMode::Stage)?;
    let patch = if is_untracked {
        rewrite_added_header_for_intent_to_add(&patch, &path)
    } else {
        patch
    };
    apply_patch_bytes(runner, repo_path, &patch, PatchMode::Stage)
}

/// Unstage one hunk of a staged `diff`. When all staged lines of an
/// intent-to-add file are removed, restores the file to untracked using
/// `git reset -- <path>` (or `git rm --cached -- <path>` when `head_is_unborn`).
pub fn unstage_hunk(
    runner: &CliRunner,
    repo_path: &Path,
    diff: &FileDiff,
    hunk_index: usize,
    head_is_unborn: bool,
) -> Result<(), PatchError> {
    let path = target_path(diff)?;
    let mut patch = build_hunk_patch(diff, hunk_index, PatchMode::Unstage)?;
    if diff.status == FileDiffStatus::Added {
        patch = rewrite_added_header_for_intent_to_add(&patch, &path);
    }
    apply_patch_bytes(runner, repo_path, &patch, PatchMode::Unstage)?;
    cleanup_empty_intent_to_add(runner, repo_path, &path, head_is_unborn)?;
    Ok(())
}

/// Unstage a selected subset of lines from one hunk of a staged `diff`.
pub fn unstage_lines(
    runner: &CliRunner,
    repo_path: &Path,
    diff: &FileDiff,
    hunk_index: usize,
    selected_line_indices: &BTreeSet<usize>,
    head_is_unborn: bool,
) -> Result<(), PatchError> {
    let path = target_path(diff)?;
    let mut patch =
        build_selected_lines_patch(diff, hunk_index, selected_line_indices, PatchMode::Unstage)?;
    if diff.status == FileDiffStatus::Added {
        patch = rewrite_added_header_for_intent_to_add(&patch, &path);
    }
    apply_patch_bytes(runner, repo_path, &patch, PatchMode::Unstage)?;
    cleanup_empty_intent_to_add(runner, repo_path, &path, head_is_unborn)?;
    Ok(())
}

/// Discard one hunk of an unstaged `diff` from the working tree.
pub fn discard_hunk(
    runner: &CliRunner,
    repo_path: &Path,
    diff: &FileDiff,
    hunk_index: usize,
) -> Result<(), PatchError> {
    let path = target_path(diff)?;
    let mut patch = build_hunk_patch(diff, hunk_index, PatchMode::Discard)?;
    if diff.status == FileDiffStatus::Added {
        patch = rewrite_added_header_for_intent_to_add(&patch, &path);
    }
    apply_patch_bytes(runner, repo_path, &patch, PatchMode::Discard)
}

/// Discard a selected subset of lines from one hunk of an unstaged `diff`.
pub fn discard_lines(
    runner: &CliRunner,
    repo_path: &Path,
    diff: &FileDiff,
    hunk_index: usize,
    selected_line_indices: &BTreeSet<usize>,
) -> Result<(), PatchError> {
    let path = target_path(diff)?;
    let mut patch =
        build_selected_lines_patch(diff, hunk_index, selected_line_indices, PatchMode::Discard)?;
    if diff.status == FileDiffStatus::Added {
        patch = rewrite_added_header_for_intent_to_add(&patch, &path);
    }
    apply_patch_bytes(runner, repo_path, &patch, PatchMode::Discard)
}

fn target_path(diff: &FileDiff) -> Result<String, PatchError> {
    let path = diff
        .new_path
        .as_ref()
        .or(diff.old_path.as_ref())
        .ok_or_else(|| PatchError::Unsupported("diff has no file path".to_string()))?;
    Ok(to_git_path(path))
}

fn intent_to_add(runner: &CliRunner, repo_path: &Path, path: &str) -> Result<(), PatchError> {
    runner.run(CliRequest::write(
        repo_path.to_path_buf(),
        ["add", "-N", "--", path],
    ))?;
    Ok(())
}

/// For `git add -N` files, the index entry exists as an empty blob, so using
/// `a/<path>` instead of `/dev/null` prevents `git apply` from rejecting
/// "file already exists in index" when staging/unstaging partial hunks.
fn rewrite_added_header_for_intent_to_add(patch: &[u8], path: &str) -> Vec<u8> {
    let prefix = b"--- /dev/null\n";
    if patch.starts_with(prefix) {
        let mut out = Vec::with_capacity(patch.len() + path.len());
        out.extend_from_slice(format!("--- a/{path}\n").as_bytes());
        out.extend_from_slice(&patch[prefix.len()..]);
        out
    } else {
        patch.to_vec()
    }
}

/// If a path is tracked as an empty blob (or has zero staged diff against HEAD)
/// after partial unstaging of a newly added file, restore it to untracked.
fn cleanup_empty_intent_to_add(
    runner: &CliRunner,
    repo_path: &Path,
    path: &str,
    head_is_unborn: bool,
) -> Result<(), PatchError> {
    // Only clean up when the path does not exist in HEAD and its staged blob is empty.
    let exists_in_head = !head_is_unborn
        && runner
            .run(CliRequest::read(
                repo_path.to_path_buf(),
                ["cat-file", "-e", &format!("HEAD:{path}")],
            ))
            .is_ok();
    if exists_in_head {
        return Ok(());
    }
    let staged_blob = runner.run(CliRequest::read(
        repo_path.to_path_buf(),
        ["show", &format!(":{path}")],
    ));
    let is_empty_staged = match staged_blob {
        Ok(out) => out.stdout.is_empty(),
        Err(_) => false,
    };
    if is_empty_staged {
        if head_is_unborn {
            runner.run(CliRequest::write(
                repo_path.to_path_buf(),
                ["rm", "-f", "--cached", "--ignore-unmatch", "--", path],
            ))?;
        } else {
            runner.run(CliRequest::write(
                repo_path.to_path_buf(),
                ["reset", "--", path],
            ))?;
        }
    }
    Ok(())
}
