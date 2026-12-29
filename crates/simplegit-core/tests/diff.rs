mod common;

use common::TestRepo;
use simplegit_core::cli::CliRunner;
use simplegit_core::diff::{
    DiffLimits, DiffLineKind, DiffOptions, FileDiffStatus, LineEnding, commit_changed_files,
    commit_file_diff, staged_file_diff, unstaged_file_diff, untracked_file_diff,
};
use simplegit_platform::default_platform;

#[test]
fn unstaged_diffs_preserve_hunks_and_crlf_line_endings() {
    let repo = TestRepo::init();
    repo.commit_file("crlf.txt", "line1\r\nline2\r\n", "add crlf file");
    repo.write_file("crlf.txt", "line1\r\nline2 changed\r\nline3\r\n");

    let runner = CliRunner::new(default_platform());
    let diff = unstaged_file_diff(&runner, repo.path(), "crlf.txt", &DiffOptions::new())
        .expect("unstaged diff");

    assert_eq!(diff.status, FileDiffStatus::Modified);
    assert_eq!(
        diff.old_path.as_deref(),
        Some(std::path::Path::new("crlf.txt"))
    );
    assert_eq!(
        diff.new_path.as_deref(),
        Some(std::path::Path::new("crlf.txt"))
    );
    assert!(!diff.is_binary);
    assert!(!diff.is_truncated);
    assert!(!diff.hunks.is_empty());

    let removed: Vec<_> = diff
        .hunks
        .iter()
        .flat_map(|hunk| hunk.lines.iter())
        .filter(|line| line.kind == DiffLineKind::Removed)
        .collect();
    assert_eq!(removed.len(), 1);
    assert_eq!(removed[0].content, "line2");
    assert_eq!(removed[0].line_ending, LineEnding::CrLf);

    let added: Vec<_> = diff
        .hunks
        .iter()
        .flat_map(|hunk| hunk.lines.iter())
        .filter(|line| line.kind == DiffLineKind::Added)
        .collect();
    assert!(
        added
            .iter()
            .any(|line| line.content == "line2 changed" && line.line_ending == LineEnding::CrLf)
    );
    assert!(
        added
            .iter()
            .any(|line| line.content == "line3" && line.line_ending == LineEnding::CrLf)
    );
    assert!(added.iter().all(|line| line.old_lineno.is_none()));
}

#[test]
fn staged_diff_is_returned_after_staging_and_unstaged_becomes_empty() {
    let repo = TestRepo::init();
    repo.commit_file("note.txt", "one\ntwo\n", "add note");
    repo.write_file("note.txt", "one\nTWO\nthree\n");

    let runner = CliRunner::new(default_platform());
    let dirty = unstaged_file_diff(&runner, repo.path(), "note.txt", &DiffOptions::new())
        .expect("unstaged before staging");
    assert!(!dirty.hunks.is_empty());

    repo.git_ok(&["add", "note.txt"]);

    let staged = staged_file_diff(&runner, repo.path(), "note.txt", &DiffOptions::new())
        .expect("staged diff");
    assert_eq!(staged.status, FileDiffStatus::Modified);
    assert_eq!(staged.additions(), 2);
    assert_eq!(staged.deletions(), 1);

    let clean = unstaged_file_diff(&runner, repo.path(), "note.txt", &DiffOptions::new())
        .expect("unstaged after staging");
    assert!(clean.hunks.is_empty());
}

#[test]
fn untracked_file_diff_synthesizes_added_hunks_with_exact_endings() {
    let repo = TestRepo::init();
    // UTF-8 path with space, CRLF on first line, no trailing newline on last.
    repo.write_file("新 文件.txt", "第一行\r\n第二行");

    let diff = untracked_file_diff(repo.path(), "新 文件.txt", &DiffOptions::new())
        .expect("untracked diff");
    assert_eq!(diff.status, FileDiffStatus::Added);
    assert_eq!(diff.old_path, None);
    assert_eq!(
        diff.new_path.as_deref(),
        Some(std::path::Path::new("新 文件.txt"))
    );
    assert!(!diff.is_binary);
    assert_eq!(diff.additions(), 2);
    assert_eq!(diff.hunks.len(), 1);
    let lines = &diff.hunks[0].lines;
    assert_eq!(lines[0].kind, DiffLineKind::Added);
    assert_eq!(lines[0].content, "第一行");
    assert_eq!(lines[0].line_ending, LineEnding::CrLf);
    assert_eq!(lines[0].new_lineno, Some(1));
    assert_eq!(lines[1].kind, DiffLineKind::Added);
    assert_eq!(lines[1].content, "第二行");
    assert_eq!(lines[1].line_ending, LineEnding::Lf);
    assert_eq!(lines[1].new_lineno, Some(2));
    assert_eq!(lines[2].kind, DiffLineKind::NoNewlineMarker);
}

#[test]
fn binary_files_are_flagged_for_untracked_and_staged_diffs() {
    let repo = TestRepo::init();
    let binary = [0u8, 1, 2, 3, 255, 65, 0, 9];
    std::fs::write(repo.path().join("bin.dat"), binary).expect("write binary");

    let untracked = untracked_file_diff(repo.path(), "bin.dat", &DiffOptions::new())
        .expect("untracked binary diff");
    assert!(untracked.is_binary);
    assert_eq!(untracked.status, FileDiffStatus::Added);
    assert!(untracked.hunks.is_empty());

    repo.git_ok(&["add", "bin.dat"]);
    let runner = CliRunner::new(default_platform());
    let staged = staged_file_diff(&runner, repo.path(), "bin.dat", &DiffOptions::new())
        .expect("staged binary diff");
    assert!(staged.is_binary);
    assert_eq!(staged.status, FileDiffStatus::Added);
    assert!(staged.hunks.is_empty());
}

#[test]
fn large_files_are_truncated_unless_force_full_is_requested() {
    let repo = TestRepo::init();
    let mut content = String::new();
    for index in 1..=100 {
        content.push_str(&format!("line {index}\n"));
    }
    repo.write_file("big.txt", &content);

    let limited = DiffOptions {
        force_full: false,
        limits: DiffLimits {
            max_bytes: 1024 * 1024,
            max_lines: 12,
        },
    };
    let truncated = untracked_file_diff(repo.path(), "big.txt", &limited).expect("untracked big");
    assert!(truncated.is_truncated);
    let truncated_added = truncated.additions();
    assert!(
        truncated_added > 0 && truncated_added < 100,
        "got {truncated_added}"
    );

    let full = untracked_file_diff(repo.path(), "big.txt", &DiffOptions::force_full())
        .expect("untracked big full");
    assert!(!full.is_truncated);
    assert_eq!(full.additions(), 100);

    // Staged tracked file goes through git diff parsing and truncation.
    repo.git_ok(&["add", "big.txt"]);
    let runner = CliRunner::new(default_platform());
    let staged_truncated =
        staged_file_diff(&runner, repo.path(), "big.txt", &limited).expect("staged truncated big");
    assert!(staged_truncated.is_truncated);
    assert!(staged_truncated.additions() < 100);
    let staged_full = staged_file_diff(&runner, repo.path(), "big.txt", &DiffOptions::force_full())
        .expect("staged full big");
    assert!(!staged_full.is_truncated);
    assert_eq!(staged_full.additions(), 100);
}

#[test]
fn commit_changed_files_and_commit_file_diff_cover_root_regular_merge_and_rename() {
    let repo = TestRepo::init();
    let runner = CliRunner::new(default_platform());

    // Root commit.
    let root = repo.commit_file("a.txt", "a\n", "root commit");
    let root_changes = commit_changed_files(&runner, repo.path(), &root).expect("root changes");
    assert_eq!(root_changes.len(), 1);
    assert_eq!(root_changes[0].path, "a.txt");
    assert_eq!(root_changes[0].status, FileDiffStatus::Added);
    assert_eq!(
        (root_changes[0].additions, root_changes[0].deletions),
        (1, 0)
    );
    assert!(!root_changes[0].is_binary);

    let root_diff = commit_file_diff(&runner, repo.path(), &root, "a.txt", &DiffOptions::new())
        .expect("root diff");
    assert_eq!(root_diff.status, FileDiffStatus::Added);
    assert_eq!(root_diff.additions(), 1);
    assert_eq!(root_diff.old_path, None);

    // Regular commit.
    repo.write_file("a.txt", "a\nb\n");
    repo.write_file("new.txt", "brand new\n");
    repo.git_ok(&["add", "-A"]);
    repo.git_ok(&["commit", "-m", "second commit"]);
    let second = repo.head();
    let second_changes =
        commit_changed_files(&runner, repo.path(), &second).expect("second changes");
    let a_change = second_changes
        .iter()
        .find(|change| change.path == "a.txt")
        .expect("a.txt modified");
    assert_eq!(a_change.status, FileDiffStatus::Modified);
    assert_eq!((a_change.additions, a_change.deletions), (1, 0));
    let new_change = second_changes
        .iter()
        .find(|change| change.path == "new.txt")
        .expect("new.txt added");
    assert_eq!(new_change.status, FileDiffStatus::Added);

    let second_diff = commit_file_diff(&runner, repo.path(), &second, "a.txt", &DiffOptions::new())
        .expect("second diff");
    assert_eq!(second_diff.status, FileDiffStatus::Modified);
    assert!(second_diff.additions() >= 1);

    // Branch + merge commit: diff against first parent should report branch change.
    repo.git_ok(&["checkout", "-b", "side"]);
    repo.write_file("a.txt", "a\nb\nside\n");
    repo.git_ok(&["commit", "-am", "side commit"]);
    repo.git_ok(&["checkout", "main"]);
    repo.write_file("main-only.txt", "main\n");
    repo.git_ok(&["add", "-A"]);
    repo.git_ok(&["commit", "-m", "main commit"]);
    repo.git_ok(&["merge", "--no-ff", "side", "-m", "merge side"]);
    let merge_commit = repo.head();
    let merge_changes =
        commit_changed_files(&runner, repo.path(), &merge_commit).expect("merge changes");
    assert_eq!(
        merge_changes.len(),
        1,
        "merge vs first parent only touches a.txt"
    );
    assert_eq!(merge_changes[0].path, "a.txt");
    assert_eq!(merge_changes[0].status, FileDiffStatus::Modified);
    let merge_diff = commit_file_diff(
        &runner,
        repo.path(),
        &merge_commit,
        "a.txt",
        &DiffOptions::new(),
    )
    .expect("merge file diff");
    assert_eq!(merge_diff.additions(), 1);

    // Pure rename commit.
    repo.git_ok(&["mv", "new.txt", "renamed.txt"]);
    repo.git_ok(&["commit", "-m", "rename new to renamed"]);
    let rename_commit = repo.head();
    let rename_changes =
        commit_changed_files(&runner, repo.path(), &rename_commit).expect("rename changes");
    let renamed = rename_changes
        .iter()
        .find(|change| change.path == "renamed.txt")
        .expect("renamed entry");
    assert_eq!(renamed.status, FileDiffStatus::Renamed);
    assert_eq!(renamed.old_path.as_deref(), Some("new.txt"));
    let rename_diff = commit_file_diff(
        &runner,
        repo.path(),
        &rename_commit,
        "renamed.txt",
        &DiffOptions::new(),
    )
    .expect("rename file diff");
    assert_eq!(rename_diff.status, FileDiffStatus::Renamed);
    assert_eq!(
        rename_diff.old_path.as_deref(),
        Some(std::path::Path::new("new.txt"))
    );
    assert_eq!(
        rename_diff.new_path.as_deref(),
        Some(std::path::Path::new("renamed.txt"))
    );
}
