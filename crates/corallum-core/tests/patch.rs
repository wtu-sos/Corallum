mod common;

use std::collections::BTreeSet;

use common::TestRepo;
use corallum_core::cli::CliRunner;
use corallum_core::diff::{
    DiffLineKind, DiffOptions, staged_file_diff, unstaged_file_diff, untracked_file_diff,
};
use corallum_core::patch::{
    PatchError, discard_hunk, stage_hunk, stage_lines, unstage_hunk, unstage_lines,
};
use corallum_core::status;

fn runner() -> CliRunner {
    CliRunner::new(corallum_platform::default_platform())
}

#[test]
fn stages_and_unstages_single_hunk_leaving_other_hunk_unstaged() {
    let repo = TestRepo::init();
    let mut lines: Vec<String> = (1..=30).map(|i| format!("line {i}")).collect();
    repo.write_file("multi.txt", &(lines.join("\n") + "\n"));
    repo.commit_all("initial");

    lines[1] = "line 2 edited".to_string();
    lines[27] = "line 28 edited".to_string();
    repo.write_file("multi.txt", &(lines.join("\n") + "\n"));

    let r = runner();
    let unstaged =
        unstaged_file_diff(&r, repo.path(), "multi.txt", &DiffOptions::new()).expect("unstaged");
    assert_eq!(unstaged.hunks.len(), 2);

    stage_hunk(&r, repo.path(), &unstaged, 0, false).expect("stage hunk 0");

    let staged =
        staged_file_diff(&r, repo.path(), "multi.txt", &DiffOptions::new()).expect("staged");
    assert_eq!(staged.hunks.len(), 1);
    assert!(staged.raw_patch.contains("+line 2 edited"));
    assert!(!staged.raw_patch.contains("line 28 edited"));

    let remaining =
        unstaged_file_diff(&r, repo.path(), "multi.txt", &DiffOptions::new()).expect("remaining");
    assert_eq!(remaining.hunks.len(), 1);
    assert!(remaining.raw_patch.contains("+line 28 edited"));

    unstage_hunk(&r, repo.path(), &staged, 0, false).expect("unstage hunk 0");
    let after_unstage =
        staged_file_diff(&r, repo.path(), "multi.txt", &DiffOptions::new()).expect("staged");
    assert!(after_unstage.hunks.is_empty());
    let restored =
        unstaged_file_diff(&r, repo.path(), "multi.txt", &DiffOptions::new()).expect("restored");
    assert_eq!(restored.hunks.len(), 2);
}

#[test]
fn stages_and_unstages_discontinuous_lines_within_one_hunk() {
    let repo = TestRepo::init();
    repo.write_file("one.txt", "a\nb\nc\nd\ne\n");
    repo.commit_all("initial");

    repo.write_file("one.txt", "a\nB\nc\nD\nE\n");
    let r = runner();
    let diff = unstaged_file_diff(&r, repo.path(), "one.txt", &DiffOptions::new()).expect("diff");
    assert_eq!(diff.hunks.len(), 1);

    let mut selected = BTreeSet::new();
    for (idx, line) in diff.hunks[0].lines.iter().enumerate() {
        if (line.content == "b" && line.kind == DiffLineKind::Removed)
            || (line.content == "B" && line.kind == DiffLineKind::Added)
            || (line.content == "E" && line.kind == DiffLineKind::Added)
        {
            selected.insert(idx);
        }
    }
    stage_lines(&r, repo.path(), &diff, 0, &selected, false).expect("stage selected lines");

    let staged_content = repo.git_ok(&["show", ":one.txt"]);
    assert_eq!(staged_content, "a\nB\nc\nd\ne\nE\n");

    let wt_content = std::fs::read_to_string(repo.path().join("one.txt")).unwrap();
    assert_eq!(wt_content, "a\nB\nc\nD\nE\n");
}

#[test]
fn partial_staging_preserves_crlf_and_missing_trailing_newline() {
    let repo = TestRepo::init();
    repo.write_file("win.txt", "first\r\nsecond\r\nthird");
    repo.commit_all("initial crlf");

    repo.write_file("win.txt", "FIRST\r\nsecond\r\nTHIRD");
    let r = runner();
    let diff = unstaged_file_diff(&r, repo.path(), "win.txt", &DiffOptions::new()).expect("diff");

    let mut selected = BTreeSet::new();
    for (idx, line) in diff.hunks[0].lines.iter().enumerate() {
        if line.content == "first" || line.content == "FIRST" {
            selected.insert(idx);
        }
    }
    stage_lines(&r, repo.path(), &diff, 0, &selected, false).expect("stage first crlf line");

    let staged_raw = repo.git_ok(&["show", ":win.txt"]);
    assert_eq!(staged_raw, "FIRST\r\nsecond\r\nthird");
    assert!(!staged_raw.ends_with('\n'));

    let rest = unstaged_file_diff(&r, repo.path(), "win.txt", &DiffOptions::new()).expect("rest");
    stage_hunk(&r, repo.path(), &rest, 0, false).expect("stage eof hunk");
    assert_eq!(
        repo.git_ok(&["show", ":win.txt"]),
        "FIRST\r\nsecond\r\nTHIRD"
    );

    let staged_full =
        staged_file_diff(&r, repo.path(), "win.txt", &DiffOptions::new()).expect("staged");
    let mut eof_sel = BTreeSet::new();
    for (idx, line) in staged_full.hunks[0].lines.iter().enumerate() {
        if line.content == "third" || line.content == "THIRD" {
            eof_sel.insert(idx);
        }
    }
    unstage_lines(&r, repo.path(), &staged_full, 0, &eof_sel, false).expect("unstage eof lines");
    assert_eq!(
        repo.git_ok(&["show", ":win.txt"]),
        "FIRST\r\nsecond\r\nthird"
    );
}

#[test]
fn partial_staging_untracked_file_and_full_unstage_restores_untracked() {
    let repo = TestRepo::init();
    repo.commit_file("base.txt", "base\n", "init");
    repo.write_file("new.txt", "l1\nl2\nl3\nl4\nl5\n");

    let r = runner();
    let diff = untracked_file_diff(repo.path(), "new.txt", &DiffOptions::new()).expect("untracked");
    let selected: BTreeSet<usize> = [0usize, 1usize].into_iter().collect();
    stage_lines(&r, repo.path(), &diff, 0, &selected, true).expect("stage 2 untracked lines");

    assert_eq!(repo.git_ok(&["show", ":new.txt"]), "l1\nl2\n");
    assert_eq!(
        std::fs::read_to_string(repo.path().join("new.txt")).unwrap(),
        "l1\nl2\nl3\nl4\nl5\n"
    );

    let staged = staged_file_diff(&r, repo.path(), "new.txt", &DiffOptions::new()).expect("staged");
    unstage_hunk(&r, repo.path(), &staged, 0, false).expect("unstage all intent-to-add");

    let wt = status::status(&r, repo.path()).expect("status");
    assert!(wt.staged.iter().all(|e| e.path != "new.txt"));
    assert!(wt.untracked.iter().any(|e| e.path == "new.txt"));
}

#[test]
fn partial_unstage_in_unborn_repo_uses_rm_cached() {
    let repo = TestRepo::init();
    repo.write_file("first.txt", "a\nb\nc\n");

    let r = runner();
    let diff = untracked_file_diff(repo.path(), "first.txt", &DiffOptions::new()).expect("diff");
    let selected: BTreeSet<usize> = [0usize].into_iter().collect();
    stage_lines(&r, repo.path(), &diff, 0, &selected, true).expect("stage line in unborn repo");
    assert_eq!(repo.git_ok(&["show", ":first.txt"]), "a\n");

    let staged =
        staged_file_diff(&r, repo.path(), "first.txt", &DiffOptions::new()).expect("staged");
    unstage_hunk(&r, repo.path(), &staged, 0, true).expect("unstage in unborn repo");

    let wt = status::status(&r, repo.path()).expect("status");
    assert!(wt.staged.is_empty());
    assert!(wt.untracked.iter().any(|e| e.path == "first.txt"));
}

#[test]
fn discard_hunk_reverts_only_selected_hunk() {
    let repo = TestRepo::init();
    let mut lines: Vec<String> = (1..=25).map(|i| format!("row {i}")).collect();
    repo.write_file("d.txt", &(lines.join("\n") + "\n"));
    repo.commit_all("init");

    lines[0] = "row 1 changed".to_string();
    lines[24] = "row 25 changed".to_string();
    repo.write_file("d.txt", &(lines.join("\n") + "\n"));

    let r = runner();
    let diff = unstaged_file_diff(&r, repo.path(), "d.txt", &DiffOptions::new()).expect("diff");
    assert_eq!(diff.hunks.len(), 2);

    discard_hunk(&r, repo.path(), &diff, 0).expect("discard hunk 0");
    let content = std::fs::read_to_string(repo.path().join("d.txt")).unwrap();
    assert!(content.starts_with("row 1\n"));
    assert!(content.contains("row 25 changed"));
}

#[test]
fn rejects_binary_and_mode_only_diffs() {
    let repo = TestRepo::init();
    let bin_path = repo.path().join("blob.bin");
    std::fs::write(&bin_path, [0u8, 1, 2, 3, 255]).unwrap();
    repo.commit_all("init bin");

    std::fs::write(&bin_path, [0u8, 1, 9, 3, 255]).unwrap();
    let r = runner();
    let bin_diff =
        unstaged_file_diff(&r, repo.path(), "blob.bin", &DiffOptions::new()).expect("bin diff");
    assert!(matches!(
        stage_hunk(&r, repo.path(), &bin_diff, 0, false),
        Err(PatchError::Unsupported(_))
    ));

    let mode_diff = corallum_core::diff::FileDiff {
        old_path: Some("script.sh".into()),
        new_path: Some("script.sh".into()),
        status: corallum_core::diff::FileDiffStatus::Modified,
        is_binary: false,
        is_truncated: false,
        old_mode: Some(0o100644),
        new_mode: Some(0o100755),
        hunks: Vec::new(),
        raw_patch: String::new(),
    };
    assert!(matches!(
        stage_hunk(&r, repo.path(), &mode_diff, 0, false),
        Err(PatchError::Unsupported(_))
    ));
}
