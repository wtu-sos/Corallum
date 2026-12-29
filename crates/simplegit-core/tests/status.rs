mod common;

use std::path::Path;
use std::process::Command;

use common::TestRepo;
use simplegit_core::cli::CliRunner;
use simplegit_core::status::status;
use simplegit_platform::default_platform;

fn git_at(dir: &Path, args: &[&str]) -> String {
    let output = Command::new("git")
        .args(args)
        .current_dir(dir)
        .env("GIT_TERMINAL_PROMPT", "0")
        .output()
        .expect("spawn git");
    assert!(
        output.status.success(),
        "git {args:?} in {} failed: {}",
        dir.display(),
        String::from_utf8_lossy(&output.stderr)
    );
    String::from_utf8_lossy(&output.stdout).into_owned()
}

#[test]
fn classifies_staged_unstaged_and_untracked_entries() {
    let repo = TestRepo::init();
    repo.commit_file("a.txt", "one\n", "add a");
    repo.commit_file("b.txt", "two\n", "add b");

    // a.txt: unstaged modification only.
    repo.write_file("a.txt", "one changed\n");
    // b.txt: staged modification plus another unstaged modification (MM).
    repo.write_file("b.txt", "two staged\n");
    repo.git_ok(&["add", "b.txt"]);
    repo.write_file("b.txt", "two staged and unstaged\n");
    // c.txt: staged new file.
    repo.write_file("c.txt", "new file\n");
    repo.git_ok(&["add", "c.txt"]);
    // untracked file with Chinese characters and a space.
    repo.write_file("新文件 名称.txt", "untracked\n");

    let runner = CliRunner::new(default_platform());
    let ws = status(&runner, repo.path()).expect("status");

    assert_eq!(ws.branch.branch.as_deref(), Some("main"));
    assert_eq!(ws.branch.oid.as_deref(), Some(repo.head().as_str()));
    assert_eq!(ws.branch.upstream, None);
    assert_eq!((ws.branch.ahead, ws.branch.behind), (0, 0));

    let staged: Vec<(&str, char)> = ws.staged.iter().map(|e| (e.path.as_str(), e.x)).collect();
    assert!(staged.contains(&("b.txt", 'M')), "staged: {staged:?}");
    assert!(staged.contains(&("c.txt", 'A')), "staged: {staged:?}");
    assert!(!ws.staged.iter().any(|e| e.path == "a.txt"));
    assert!(!ws.staged.iter().any(|e| e.path == "新文件 名称.txt"));

    let unstaged: Vec<(&str, char)> = ws.unstaged.iter().map(|e| (e.path.as_str(), e.y)).collect();
    assert!(unstaged.contains(&("a.txt", 'M')), "unstaged: {unstaged:?}");
    assert!(unstaged.contains(&("b.txt", 'M')), "unstaged: {unstaged:?}");
    assert!(!ws.unstaged.iter().any(|e| e.path == "c.txt"));

    assert_eq!(ws.untracked.len(), 1);
    assert_eq!(ws.untracked[0].path, "新文件 名称.txt");
    assert!(ws.untracked[0].is_untracked);
    assert!(ws.conflicted.is_empty());
    assert!(!ws.is_clean());
}

#[test]
fn parses_staged_rename_with_original_path() {
    let repo = TestRepo::init();
    repo.commit_file("old.txt", "content\n", "add old");
    repo.git_ok(&["mv", "old.txt", "新名称.txt"]);

    let runner = CliRunner::new(default_platform());
    let ws = status(&runner, repo.path()).expect("status");
    let entry = ws
        .staged
        .iter()
        .find(|entry| entry.path == "新名称.txt")
        .expect("renamed entry in staged");
    assert_eq!(entry.orig_path.as_deref(), Some("old.txt"));
    assert_eq!(entry.x, 'R');
    assert_eq!(entry.y, '.');
    assert!(ws.unstaged.is_empty());
    assert!(ws.untracked.is_empty());
}

#[test]
fn tracks_ahead_and_behind_with_upstream() {
    let repo = TestRepo::init();
    repo.commit_file("a.txt", "one\n", "first");

    let bare_dir = tempfile::tempdir().expect("bare parent");
    let bare_path = bare_dir.path().join("origin.git");
    let bare_str = bare_path.to_str().expect("UTF-8 bare path");
    repo.git_ok(&["init", "--bare", bare_str]);
    repo.git_ok(&["remote", "add", "origin", bare_str]);
    repo.git_ok(&["push", "-u", "origin", "main"]);

    // Another clone pushes a new commit to origin.
    let clone_parent = tempfile::tempdir().expect("clone parent");
    let clone_path = clone_parent.path().join("second");
    let clone_str = clone_path.to_str().expect("UTF-8 clone path");
    git_at(repo.path(), &["clone", "-b", "main", bare_str, clone_str]);
    git_at(&clone_path, &["config", "user.name", "Other User"]);
    git_at(&clone_path, &["config", "user.email", "other@example.com"]);
    git_at(&clone_path, &["config", "commit.gpgsign", "false"]);
    std::fs::write(clone_path.join("remote.txt"), "from clone\n").expect("write clone file");
    git_at(&clone_path, &["add", "-A"]);
    git_at(&clone_path, &["commit", "-m", "remote commit"]);
    git_at(&clone_path, &["push", "origin", "main"]);

    // First repo commits locally and fetches: now ahead 1 and behind 1.
    repo.commit_file("local.txt", "local\n", "local commit");
    repo.git_ok(&["fetch", "origin"]);

    let runner = CliRunner::new(default_platform());
    let ws = status(&runner, repo.path()).expect("status");
    assert_eq!(ws.branch.branch.as_deref(), Some("main"));
    assert_eq!(ws.branch.upstream.as_deref(), Some("origin/main"));
    assert_eq!(ws.branch.ahead, 1);
    assert_eq!(ws.branch.behind, 1);
    assert!(ws.is_clean());
}

#[test]
fn unborn_repository_reports_oid_none_and_untracked_files() {
    let repo = TestRepo::init();
    repo.write_file("readme.md", "# hello\n");

    let runner = CliRunner::new(default_platform());
    let ws = status(&runner, repo.path()).expect("status");
    assert_eq!(ws.branch.branch.as_deref(), Some("main"));
    assert_eq!(ws.branch.oid, None);
    assert!(ws.branch.is_unborn());
    assert_eq!(ws.untracked.len(), 1);
    assert_eq!(ws.untracked[0].path, "readme.md");
    assert!(ws.staged.is_empty());
    assert!(ws.unstaged.is_empty());
}

#[test]
fn merge_conflict_paths_are_partitioned_as_conflicted() {
    let repo = TestRepo::init();
    repo.commit_file("conflict.txt", "base\n", "base");
    repo.git_ok(&["checkout", "-b", "other"]);
    repo.commit_file("conflict.txt", "theirs\n", "theirs side");
    repo.git_ok(&["checkout", "main"]);
    repo.commit_file("conflict.txt", "ours\n", "ours side");
    let merge = repo.git(&["merge", "other"]);
    assert!(!merge.status.success(), "merge should conflict");

    let runner = CliRunner::new(default_platform());
    let ws = status(&runner, repo.path()).expect("status");
    assert_eq!(ws.conflicted.len(), 1);
    let entry = &ws.conflicted[0];
    assert_eq!(entry.path, "conflict.txt");
    assert!(entry.is_conflicted);
    assert!(!ws.staged.iter().any(|e| e.path == "conflict.txt"));
    assert!(!ws.unstaged.iter().any(|e| e.path == "conflict.txt"));
}
