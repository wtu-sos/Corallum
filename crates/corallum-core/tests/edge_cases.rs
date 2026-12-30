mod common;

use common::TestRepo;
use corallum_core::advanced_ops::{abort_operation, rebase_autosquash};
use corallum_core::cli::CliRunner;
use corallum_core::diff::{FileDiffStatus, commit_changed_files_gix, commit_file_diff_with_hints};
use corallum_core::gix_repo::GixRepo;
use corallum_core::operation_state::{RepoOperationState, detect_operation_state};
use corallum_core::ops::{commit, commit_fixup, stage_files};
use corallum_core::status;
use corallum_core::tree::{
    DEFAULT_MAX_SEARCH_ENTRIES, ImageDiffSource, load_image_diff_pair, search_tree_entries,
};

fn runner() -> CliRunner {
    CliRunner::new(corallum_platform::default_platform())
}

#[test]
fn unicode_spaces_and_long_paths_round_trip_cleanly() {
    let repo = TestRepo::init();
    let long_dir = format!("deep/{}/{}/中文 目录 100%", "a".repeat(36), "b".repeat(36));
    let rel = format!("{long_dir}/测试 文件 name with spaces.txt");
    repo.write_file(&rel, "line one\n");

    let r = runner();
    let st = status::status(&r, repo.path()).expect("status");
    assert_eq!(st.untracked.len(), 1);
    assert_eq!(st.untracked[0].path, rel);

    stage_files(&r, repo.path(), std::slice::from_ref(&rel)).expect("stage unicode path");
    let oid = commit(&r, repo.path(), "feat: 中文长路径提交").expect("commit");

    let gix = GixRepo::discover(repo.path()).expect("discover");
    let found = search_tree_entries(&gix, &oid, "", "测试 文件", 20, DEFAULT_MAX_SEARCH_ENTRIES)
        .expect("tree search");
    assert_eq!(found.entries.len(), 1);
    assert_eq!(found.entries[0].path, rel);

    let gix_changes = commit_changed_files_gix(&gix, &oid).expect("gix tree diff");
    assert_eq!(gix_changes.len(), 1);
    assert_eq!(gix_changes[0].status, FileDiffStatus::Added);
    assert_eq!(gix_changes[0].path, rel);
}

#[test]
fn gix_tree_diff_matches_add_modify_delete_and_hints_avoid_extra_scan() {
    let repo = TestRepo::init();
    repo.write_file("keep.txt", "v1\n");
    repo.write_file("gone.txt", "bye\n");
    repo.commit_all("seed");

    repo.write_file("keep.txt", "v2\n");
    repo.write_file("added.txt", "hi\n");
    std::fs::remove_file(repo.path().join("gone.txt")).unwrap();
    let c2 = repo.commit_all("add mod del");

    let gix = GixRepo::discover(repo.path()).expect("discover");
    let changes = commit_changed_files_gix(&gix, &c2).expect("gix diff");
    assert_eq!(changes.len(), 3);
    assert_eq!(changes[0].path, "added.txt");
    assert_eq!(changes[0].status, FileDiffStatus::Added);
    assert_eq!(changes[1].path, "gone.txt");
    assert_eq!(changes[1].status, FileDiffStatus::Deleted);
    assert_eq!(changes[2].path, "keep.txt");
    assert_eq!(changes[2].status, FileDiffStatus::Modified);

    let r = runner();
    let detail = gix.get_commit(&c2).expect("detail");
    let parent = detail.parent_ids.first().map(String::as_str);
    let diff = commit_file_diff_with_hints(
        &r,
        repo.path(),
        &c2,
        "added.txt",
        Some(parent),
        Some((FileDiffStatus::Added, None)),
        &corallum_core::diff::DiffOptions::new(),
    )
    .expect("diff with hints");
    assert_eq!(diff.status, FileDiffStatus::Added);
}

#[test]
fn oversized_image_returns_error_instead_of_allocating_unbounded_buffer() {
    let repo = TestRepo::init();
    let fake_png = vec![0x89u8; 2048];
    std::fs::write(repo.path().join("big.png"), &fake_png).unwrap();

    let r = runner();
    let gix = GixRepo::discover(repo.path()).expect("discover");
    let err = load_image_diff_pair(
        &r,
        &gix,
        repo.path(),
        &ImageDiffSource::Untracked("big.png".to_string()),
        512,
    )
    .expect_err("must reject image larger than max_bytes");
    assert!(err.to_string().contains("exceeds"));
}

#[test]
fn fixup_autosquash_conflict_pauses_and_aborts_cleanly() {
    let repo = TestRepo::init();
    let target = repo.commit_file("a.txt", "line1\n", "feat: target");
    repo.commit_file("a.txt", "line1-conflict\n", "feat: conflicting edit");

    repo.write_file("a.txt", "line1-fixup\n");
    let r = runner();
    stage_files(&r, repo.path(), &["a.txt".to_string()]).expect("stage");
    commit_fixup(&r, repo.path(), &target, false).expect("fixup");

    let git_dir = repo.path().join(".git");
    let outcome = rebase_autosquash(&r, repo.path(), &git_dir, &target).expect("autosquash");
    assert!(!outcome.completed);
    assert_eq!(outcome.paused_state, Some(RepoOperationState::Rebasing));

    abort_operation(&r, repo.path(), &git_dir).expect("abort");
    assert!(detect_operation_state(&git_dir).is_none());
}
