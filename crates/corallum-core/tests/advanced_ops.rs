mod common;

use common::TestRepo;
use corallum_core::advanced_ops::{
    MergeOptions, ResetMode, abort_operation, checkout_ours, checkout_theirs, cherry_pick,
    continue_operation, list_reflog, mark_resolved, merge, rebase, reset, revert,
};
use corallum_core::cli::CliRunner;
use corallum_core::external_tools::launch_external_merge;
use corallum_core::operation_state::{RepoOperationState, detect_operation_state};
use corallum_core::status;

fn runner() -> CliRunner {
    CliRunner::new(corallum_platform::default_platform())
}

#[test]
fn merge_cherry_pick_revert_reset_and_reflog_recovery() {
    let repo = TestRepo::init();
    let base = repo.commit_file("a.txt", "base\n", "base commit");

    repo.git_ok(&["checkout", "-b", "feat"]);
    let feat1 = repo.commit_file("f.txt", "feat1\n", "feat 1");
    repo.commit_file("g.txt", "feat2\n", "feat 2");

    repo.git_ok(&["checkout", "main"]);
    let r = runner();
    let git_dir = repo.path().join(".git");

    // Cherry-pick feat1 onto main.
    let cp = cherry_pick(&r, repo.path(), &git_dir, &feat1).expect("cherry-pick");
    assert!(cp.completed);
    assert!(repo.path().join("f.txt").is_file());

    // Revert the cherry-pick commit.
    let cp_head = repo.head();
    let rev = revert(&r, repo.path(), &git_dir, &cp_head, None).expect("revert");
    assert!(rev.completed);
    assert!(!repo.path().join("f.txt").exists());

    // Merge feat with --no-ff.
    let m = merge(
        &r,
        repo.path(),
        &git_dir,
        "feat",
        MergeOptions {
            no_ff: true,
            squash: false,
        },
    )
    .expect("merge --no-ff");
    assert!(m.completed);
    assert!(repo.path().join("g.txt").is_file());
    let merged_head = repo.head();

    // Reset --soft keeps changes staged.
    reset(&r, repo.path(), &base, ResetMode::Soft).expect("reset soft");
    assert_eq!(repo.head(), base);
    assert!(!status::status(&r, repo.path()).unwrap().staged.is_empty());

    // Reset --mixed unstages changes.
    reset(&r, repo.path(), &base, ResetMode::Mixed).expect("reset mixed");
    assert!(status::status(&r, repo.path()).unwrap().staged.is_empty());

    // Reset --hard discards tracked working tree modifications (untracked files
    // produced by the earlier --mixed reset remain on disk).
    repo.write_file("a.txt", "dirty tracked change\n");
    reset(&r, repo.path(), &base, ResetMode::Hard).expect("reset hard");
    let after_hard = status::status(&r, repo.path()).unwrap();
    assert!(after_hard.staged.is_empty());
    assert!(after_hard.unstaged.is_empty());
    assert!(after_hard.conflicted.is_empty());
    assert_eq!(
        std::fs::read_to_string(repo.path().join("a.txt")).unwrap(),
        "base\n"
    );

    // Reflog contains the pre-reset merged commit and recovers it.
    let reflog = list_reflog(&r, repo.path(), 20).expect("reflog");
    assert!(reflog.iter().any(|entry| entry.oid == merged_head));
    reset(&r, repo.path(), &merged_head, ResetMode::Hard).expect("recover via reflog");
    assert_eq!(repo.head(), merged_head);
    assert!(repo.path().join("g.txt").is_file());
}

#[test]
fn rebase_conflict_pauses_and_aborts_cleanly() {
    let repo = TestRepo::init();
    repo.commit_file("shared.txt", "line\n", "base");

    repo.git_ok(&["checkout", "-b", "topic"]);
    repo.commit_file("shared.txt", "topic\n", "topic edit");

    repo.git_ok(&["checkout", "main"]);
    repo.commit_file("shared.txt", "main\n", "main edit");

    repo.git_ok(&["checkout", "topic"]);
    let r = runner();
    let git_dir = repo.path().join(".git");

    let outcome = rebase(&r, repo.path(), &git_dir, "main").expect("rebase pauses on conflict");
    assert!(!outcome.completed);
    assert_eq!(outcome.paused_state, Some(RepoOperationState::Rebasing));
    assert_eq!(
        detect_operation_state(&git_dir).unwrap().state,
        RepoOperationState::Rebasing
    );

    abort_operation(&r, repo.path(), &git_dir).expect("abort rebase");
    assert!(detect_operation_state(&git_dir).is_none());
    assert_eq!(
        std::fs::read_to_string(repo.path().join("shared.txt")).unwrap(),
        "topic\n"
    );
}

#[test]
fn merge_conflict_checkout_ours_theirs_and_continue() {
    let repo = TestRepo::init();
    repo.commit_file("c.txt", "base\n", "base");

    repo.git_ok(&["checkout", "-b", "branch-b"]);
    repo.commit_file("c.txt", "theirs\n", "branch b edit");

    repo.git_ok(&["checkout", "main"]);
    repo.commit_file("c.txt", "ours\n", "main edit");

    let r = runner();
    let git_dir = repo.path().join(".git");
    let outcome = merge(
        &r,
        repo.path(),
        &git_dir,
        "branch-b",
        MergeOptions::default(),
    )
    .expect("merge conflict");
    assert!(!outcome.completed);
    assert_eq!(outcome.paused_state, Some(RepoOperationState::Merging));
    assert_eq!(status::status(&r, repo.path()).unwrap().conflicted.len(), 1);

    // Try checkout_theirs, then checkout_ours, then mark_resolved + continue.
    checkout_theirs(&r, repo.path(), "c.txt").expect("theirs");
    assert_eq!(
        std::fs::read_to_string(repo.path().join("c.txt")).unwrap(),
        "theirs\n"
    );
    checkout_ours(&r, repo.path(), "c.txt").expect("ours");
    assert_eq!(
        std::fs::read_to_string(repo.path().join("c.txt")).unwrap(),
        "ours\n"
    );
    mark_resolved(&r, repo.path(), "c.txt").expect("mark resolved");
    let done = continue_operation(&r, repo.path(), &git_dir).expect("continue merge");
    assert!(done.completed);
    assert!(detect_operation_state(&git_dir).is_none());
}

#[cfg(windows)]
#[test]
fn external_merge_tool_handles_uu_and_aa_missing_base_conflicts() {
    let repo = TestRepo::init();
    repo.commit_file("init.txt", "init\n", "base");

    // Create an AA (both-added) conflict where `:1:` Base stage does not exist.
    repo.git_ok(&["checkout", "-b", "side"]);
    repo.commit_file("both.txt", "from side\n", "add both on side");

    repo.git_ok(&["checkout", "main"]);
    repo.commit_file("both.txt", "from main\n", "add both on main");

    let r = runner();
    let git_dir = repo.path().join(".git");
    let outcome = merge(&r, repo.path(), &git_dir, "side", MergeOptions::default()).expect("merge");
    assert!(!outcome.completed);
    assert_eq!(outcome.paused_state, Some(RepoOperationState::Merging));

    // Mock merge tool writing resolved content to `$MERGED` and exiting 0.
    #[cfg(windows)]
    let (tool, template) = (
        std::path::PathBuf::from(r"C:\Windows\System32\WindowsPowerShell\v1.0\powershell.exe"),
        vec![
            "-NoProfile".to_string(),
            "-Command".to_string(),
            "Set-Content -Path '$MERGED' -Value 'resolved-by-mock' -NoNewline".to_string(),
        ],
    );
    #[cfg(not(windows))]
    let (tool, template) = (
        std::path::PathBuf::from("/bin/sh"),
        vec![
            "-c".to_string(),
            "printf 'resolved-by-mock' > \"$MERGED\"".to_string(),
        ],
    );
    let platform = corallum_platform::default_platform();
    let res = launch_external_merge(&r, &*platform, repo.path(), "both.txt", &tool, &template)
        .expect("external merge");
    assert_eq!(res.exit_code, Some(0));
    assert!(res.conflict_markers_cleared);
    assert_eq!(
        std::fs::read_to_string(repo.path().join("both.txt")).unwrap(),
        "resolved-by-mock"
    );

    mark_resolved(&r, repo.path(), "both.txt").expect("mark resolved");
    assert!(
        status::status(&r, repo.path())
            .unwrap()
            .conflicted
            .is_empty()
    );
}

#[test]
fn commit_fixup_and_autosquash_folds_into_target_commit() {
    let repo = TestRepo::init();
    repo.commit_file("base.txt", "base\n", "base");
    let target = repo.commit_file("feat.txt", "v1\n", "feat: add feature");
    repo.commit_file("other.txt", "other\n", "chore: unrelated");

    // Stage a fixup edit targeting `target`.
    repo.write_file("feat.txt", "v2\n");
    let r = runner();
    corallum_core::ops::stage_files(&r, repo.path(), &["feat.txt".to_string()]).expect("stage");
    let fixup_oid =
        corallum_core::ops::commit_fixup(&r, repo.path(), &target, false).expect("fixup");
    assert_ne!(fixup_oid, target);

    let git_dir = repo.path().join(".git");
    let outcome =
        corallum_core::advanced_ops::rebase_autosquash(&r, repo.path(), &git_dir, &target)
            .expect("autosquash");
    assert!(outcome.completed, "expected clean autosquash rebase");

    // Confirm the fixup! commit was folded into the target commit.
    let log = repo.git_ok(&["log", "--pretty=%s"]);
    let subjects: Vec<&str> = log.lines().collect();
    assert_eq!(
        subjects,
        vec!["chore: unrelated", "feat: add feature", "base"]
    );
    assert_eq!(
        std::fs::read_to_string(repo.path().join("feat.txt")).unwrap(),
        "v2\n"
    );
}
