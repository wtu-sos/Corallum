mod common;

use std::path::Path;
use std::process::Command;

use common::TestRepo;
use corallum_core::cli::CliRunner;
use corallum_core::gix_repo::{GixRepo, HeadInfo};
use corallum_core::ops::{
    DiscardTarget, OpsError, checkout_branch, clone_repo, commit, commit_amend, create_branch,
    create_tag, delete_branch, delete_tag, discard_files, fetch, init_repo, list_remotes,
    list_stashes, pull, push, rename_branch, stage_all, stage_files, stash_apply, stash_drop,
    stash_pop, stash_push, unstage_all, unstage_files,
};
use corallum_core::status::status;
use corallum_platform::default_platform;

fn runner() -> CliRunner {
    CliRunner::new(default_platform())
}

fn paths(items: &[&str]) -> Vec<String> {
    items.iter().map(|item| (*item).to_string()).collect()
}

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
fn stage_unstage_and_commit_work_including_unborn_head() {
    let repo = TestRepo::init();
    let runner = runner();

    repo.write_file("a.txt", "hello\n");
    stage_files(&runner, repo.path(), &paths(&["a.txt"])).expect("stage a.txt");
    let ws = status(&runner, repo.path()).expect("status");
    assert_eq!(ws.staged.len(), 1);
    assert_eq!(ws.staged[0].path, "a.txt");
    assert!(ws.untracked.is_empty());

    // Unborn HEAD must fall back to `git rm --cached`.
    unstage_files(&runner, repo.path(), &paths(&["a.txt"]), true).expect("unstage unborn");
    let ws = status(&runner, repo.path()).expect("status");
    assert!(ws.staged.is_empty());
    assert_eq!(ws.untracked.len(), 1);
    assert_eq!(ws.untracked[0].path, "a.txt");

    stage_files(&runner, repo.path(), &paths(&["a.txt"])).expect("stage again");
    let message = "feat: 多行提交 \"quoted\" \\ backslash\n\n第二段：详细说明\n第三行";
    let first_oid = commit(&runner, repo.path(), message).expect("commit");
    assert_eq!(first_oid, repo.head());

    let gix = GixRepo::discover(repo.path()).expect("discover");
    let detail = gix.get_commit(&first_oid).expect("detail");
    assert_eq!(detail.summary, "feat: 多行提交 \"quoted\" \\ backslash");
    assert!(detail.message.contains("第二段：详细说明"));
    assert!(status(&runner, repo.path()).expect("status").is_clean());

    // Amend a staged change with a new message.
    repo.write_file("a.txt", "hello amended\n");
    stage_files(&runner, repo.path(), &paths(&["a.txt"])).expect("stage amend");
    let amended_oid = commit_amend(&runner, repo.path(), "feat: 修正后的提交信息").expect("amend");
    assert_ne!(amended_oid, first_oid);
    assert_eq!(amended_oid, repo.head());
    let amended = gix.get_commit(&amended_oid).expect("amended detail");
    assert_eq!(amended.summary, "feat: 修正后的提交信息");
    assert!(
        amended.parent_ids.is_empty(),
        "amending a root commit keeps it root"
    );
    assert_eq!(repo.git_ok(&["rev-list", "--count", "HEAD"]).trim(), "1");

    // Unstage with a born HEAD uses `git reset HEAD --`.
    repo.write_file("a.txt", "hello staged again\n");
    stage_files(&runner, repo.path(), &paths(&["a.txt"])).expect("stage for born unstage");
    unstage_files(&runner, repo.path(), &paths(&["a.txt"]), false).expect("unstage born");
    let ws = status(&runner, repo.path()).expect("status");
    assert!(ws.staged.is_empty());
    assert_eq!(ws.unstaged.len(), 1);
    assert_eq!(ws.unstaged[0].path, "a.txt");
}

#[test]
fn stage_all_and_unstage_all_partition_changes() {
    let repo = TestRepo::init();
    let runner = runner();
    repo.commit_file("a.txt", "one\n", "first");
    repo.write_file("a.txt", "one changed\n");
    repo.write_file("new.txt", "new\n");

    stage_all(&runner, repo.path()).expect("stage all");
    let ws = status(&runner, repo.path()).expect("status");
    assert_eq!(ws.staged.len(), 2);
    assert!(ws.unstaged.is_empty());
    assert!(ws.untracked.is_empty());

    unstage_all(&runner, repo.path(), false).expect("unstage all");
    let ws = status(&runner, repo.path()).expect("status");
    assert!(ws.staged.is_empty());
    assert_eq!(ws.unstaged.len(), 1);
    assert_eq!(ws.untracked.len(), 1);
    assert_eq!(ws.untracked[0].path, "new.txt");
}

#[test]
fn discard_restores_tracked_and_removes_untracked_and_rejects_escaping_paths() {
    let repo = TestRepo::init();
    let runner = runner();
    repo.commit_file("a.txt", "base\n", "first");
    repo.write_file("a.txt", "changed\n");
    repo.write_file("scratch.txt", "temp\n");
    repo.write_file("tmpdir/nested.txt", "nested\n");

    discard_files(
        &runner,
        repo.path(),
        repo.path(),
        &[
            DiscardTarget {
                path: "a.txt".to_string(),
                untracked: false,
            },
            DiscardTarget {
                path: "scratch.txt".to_string(),
                untracked: true,
            },
            DiscardTarget {
                path: "tmpdir/nested.txt".to_string(),
                untracked: true,
            },
        ],
    )
    .expect("discard files");

    assert_eq!(
        std::fs::read_to_string(repo.path().join("a.txt")).unwrap(),
        "base\n"
    );
    assert!(!repo.path().join("scratch.txt").exists());
    assert!(!repo.path().join("tmpdir/nested.txt").exists());
    assert!(status(&runner, repo.path()).expect("status").is_clean());

    // Paths escaping the workdir are rejected.
    let escaped = discard_files(
        &runner,
        repo.path(),
        repo.path(),
        &[DiscardTarget {
            path: "../outside.txt".to_string(),
            untracked: true,
        }],
    );
    assert!(matches!(escaped, Err(OpsError::InvalidPath(_))));

    let absolute_path = std::env::temp_dir().join("corallum-outside.txt");
    let absolute = discard_files(
        &runner,
        repo.path(),
        repo.path(),
        &[DiscardTarget {
            path: absolute_path.to_string_lossy().into_owned(),
            untracked: true,
        }],
    );
    assert!(matches!(absolute, Err(OpsError::InvalidPath(_))));

    // Windows-style absolute paths are rejected on every platform.
    let win_absolute = discard_files(
        &runner,
        repo.path(),
        repo.path(),
        &[DiscardTarget {
            path: r"C:\Windows\System32\drivers\etc\hosts".to_string(),
            untracked: true,
        }],
    );
    assert!(matches!(win_absolute, Err(OpsError::InvalidPath(_))));
}

#[test]
fn init_and_clone_repositories_work() {
    let runner = runner();
    let parent = tempfile::tempdir().expect("parent temp dir");

    // Init a fresh repository.
    let fresh = parent.path().join("fresh-repo");
    init_repo(&runner, &fresh).expect("init repo");
    let gix = GixRepo::discover(&fresh).expect("discover fresh repo");
    assert!(matches!(gix.head_info().unwrap(), HeadInfo::Unborn { .. }));

    // Clone from a source repository.
    let source = TestRepo::init();
    let source_head = source.commit_file("hello.txt", "hello\n", "initial");
    let target = parent.path().join("cloned-repo");
    let url = source.path().to_str().expect("UTF-8 source path");
    clone_repo(&runner, url, &target, None, |_| {}).expect("clone repo");
    let cloned = GixRepo::discover(&target).expect("discover clone");
    let cloned_head = cloned.head_info().expect("clone head");
    assert_eq!(cloned_head.oid(), Some(source_head.as_str()));
}

#[test]
fn branch_create_checkout_rename_and_delete_lifecycle() {
    let repo = TestRepo::init();
    let runner = runner();
    repo.commit_file("a.txt", "a\n", "first");

    create_branch(&runner, repo.path(), "feature/a", None).expect("create branch");
    let gix = GixRepo::discover(repo.path()).expect("discover");
    assert!(
        gix.list_refs()
            .unwrap()
            .local_branches
            .iter()
            .any(|info| info.name == "feature/a")
    );

    checkout_branch(&runner, repo.path(), "feature/a").expect("checkout");
    assert!(matches!(
        gix.head_info().unwrap(),
        HeadInfo::Branch { ref name, .. } if name == "feature/a"
    ));

    rename_branch(&runner, repo.path(), "feature/a", "feature/b").expect("rename");
    let refs = gix.list_refs().unwrap();
    assert!(
        refs.local_branches
            .iter()
            .any(|info| info.name == "feature/b")
    );
    assert!(
        !refs
            .local_branches
            .iter()
            .any(|info| info.name == "feature/a")
    );
    assert!(matches!(
        gix.head_info().unwrap(),
        HeadInfo::Branch { ref name, .. } if name == "feature/b"
    ));

    // Deleting a branch with an unmerged commit fails unless forced.
    repo.commit_file("only-on-branch.txt", "x\n", "branch commit");
    checkout_branch(&runner, repo.path(), "main").expect("checkout main");
    assert!(delete_branch(&runner, repo.path(), "feature/b", false).is_err());
    delete_branch(&runner, repo.path(), "feature/b", true).expect("force delete");
    assert!(
        !gix.list_refs()
            .unwrap()
            .local_branches
            .iter()
            .any(|info| info.name == "feature/b")
    );
}

#[test]
fn tag_create_lightweight_annotated_and_delete() {
    let repo = TestRepo::init();
    let runner = runner();
    let head = repo.commit_file("a.txt", "a\n", "first");

    create_tag(&runner, repo.path(), "v0.1.0", None, None).expect("lightweight tag");
    create_tag(
        &runner,
        repo.path(),
        "v0.2.0",
        Some(&head),
        Some("release 0.2.0"),
    )
    .expect("annotated tag");

    let gix = GixRepo::discover(repo.path()).expect("discover");
    let refs = gix.list_refs().expect("refs");
    let tags: Vec<(&str, Option<&str>)> = refs
        .tags
        .iter()
        .map(|info| (info.name.as_str(), info.target_oid.as_deref()))
        .collect();
    assert_eq!(
        tags,
        vec![
            ("v0.1.0", Some(head.as_str())),
            ("v0.2.0", Some(head.as_str()))
        ],
        "annotated tag should be peeled to the commit"
    );

    delete_tag(&runner, repo.path(), "v0.1.0").expect("delete v0.1.0");
    delete_tag(&runner, repo.path(), "v0.2.0").expect("delete v0.2.0");
    assert!(gix.list_refs().unwrap().tags.is_empty());
}

#[test]
fn stash_push_list_apply_pop_and_drop() {
    let repo = TestRepo::init();
    let runner = runner();
    repo.commit_file("tracked.txt", "base\n", "first");
    repo.write_file("tracked.txt", "modified\n");
    repo.write_file("untracked.txt", "untracked\n");

    stash_push(&runner, repo.path(), Some("wip: 我的暂存"), true).expect("stash push");
    let ws = status(&runner, repo.path()).expect("status after stash");
    assert!(
        ws.is_clean(),
        "including untracked should leave a clean tree"
    );

    let stashes = list_stashes(&runner, repo.path()).expect("stash list");
    assert_eq!(stashes.len(), 1);
    assert_eq!(stashes[0].index, 0);
    assert!(
        stashes[0].message.contains("wip: 我的暂存"),
        "stash message: {}",
        stashes[0].message
    );

    stash_pop(&runner, repo.path(), 0).expect("stash pop");
    let ws = status(&runner, repo.path()).expect("status after pop");
    assert_eq!(ws.unstaged.len(), 1);
    assert_eq!(ws.unstaged[0].path, "tracked.txt");
    assert_eq!(ws.untracked.len(), 1);
    assert_eq!(ws.untracked[0].path, "untracked.txt");
    assert_eq!(
        std::fs::read_to_string(repo.path().join("tracked.txt")).unwrap(),
        "modified\n"
    );
    assert!(list_stashes(&runner, repo.path()).unwrap().is_empty());

    // Prepare a second stash: apply keeps it, drop removes it.
    std::fs::remove_file(repo.path().join("untracked.txt")).expect("remove untracked");
    repo.git_ok(&["checkout", "--", "tracked.txt"]);
    repo.write_file("tracked.txt", "second-modified\n");
    stash_push(&runner, repo.path(), None, false).expect("second stash push");
    let stashes = list_stashes(&runner, repo.path()).expect("stash list");
    assert_eq!(stashes.len(), 1);

    stash_apply(&runner, repo.path(), 0).expect("stash apply");
    assert_eq!(list_stashes(&runner, repo.path()).unwrap().len(), 1);
    assert_eq!(
        std::fs::read_to_string(repo.path().join("tracked.txt")).unwrap(),
        "second-modified\n"
    );

    stash_drop(&runner, repo.path(), 0).expect("stash drop");
    assert!(list_stashes(&runner, repo.path()).unwrap().is_empty());
}

#[test]
fn fetch_pull_push_and_list_remotes_against_local_bare_remote() {
    let repo = TestRepo::init();
    let runner = runner();
    let first = repo.commit_file("a.txt", "one\n", "first");

    let bare_parent = tempfile::tempdir().expect("bare parent");
    let bare_path = bare_parent.path().join("origin.git");
    let bare_str = bare_path.to_str().expect("UTF-8 bare path").to_string();
    repo.git_ok(&["init", "--bare", &bare_str]);
    repo.git_ok(&["remote", "add", "origin", &bare_str]);
    assert!(!list_remotes(&runner, repo.path()).unwrap().is_empty());

    // Initial push with --set-upstream.
    push(
        &runner,
        repo.path(),
        Some("origin"),
        Some("main"),
        true,
        None,
        |_| {},
    )
    .expect("initial push");
    let remotes = list_remotes(&runner, repo.path()).expect("list remotes");
    assert_eq!(remotes.len(), 1);
    assert_eq!(remotes[0].name, "origin");
    assert_eq!(remotes[0].fetch_url, bare_str);
    assert_eq!(remotes[0].push_url, bare_str);
    let ws = status(&runner, repo.path()).expect("status after push");
    assert_eq!(ws.branch.upstream.as_deref(), Some("origin/main"));
    assert_eq!((ws.branch.ahead, ws.branch.behind), (0, 0));

    // A second clone pushes a new commit to the bare remote.
    let clone_parent = tempfile::tempdir().expect("clone parent");
    let clone_path = clone_parent.path().join("second");
    let clone_str = clone_path.to_str().expect("UTF-8 clone path");
    git_at(repo.path(), &["clone", "-b", "main", &bare_str, clone_str]);
    git_at(&clone_path, &["config", "user.name", "Other User"]);
    git_at(&clone_path, &["config", "user.email", "other@example.com"]);
    git_at(&clone_path, &["config", "commit.gpgsign", "false"]);
    std::fs::write(clone_path.join("remote.txt"), "from clone\n").expect("write remote file");
    git_at(&clone_path, &["add", "-A"]);
    git_at(&clone_path, &["commit", "-m", "remote commit"]);
    git_at(&clone_path, &["push", "origin", "main"]);
    let remote_head = git_at(&clone_path, &["rev-parse", "HEAD"])
        .trim()
        .to_string();

    // Fetch updates origin/main without moving HEAD.
    fetch(&runner, repo.path(), None, None, |_| {}).expect("fetch");
    assert_eq!(repo.head(), first, "fetch must not move local HEAD");
    let ws = status(&runner, repo.path()).expect("status after fetch");
    assert_eq!(ws.branch.ahead, 0);
    assert_eq!(ws.branch.behind, 1);
    let gix = GixRepo::discover(repo.path()).expect("discover");
    let refs = gix.list_refs().expect("refs");
    let origin_main = refs
        .remote_branches
        .iter()
        .find(|info| info.name == "origin/main")
        .expect("origin/main ref");
    assert_eq!(
        origin_main.target_oid.as_deref(),
        Some(remote_head.as_str())
    );

    // Pull fast-forwards local main.
    pull(&runner, repo.path(), None, None, |_| {}).expect("pull");
    assert_eq!(repo.head(), remote_head);
    assert!(
        status(&runner, repo.path())
            .expect("status after pull")
            .is_clean()
    );

    // New local commit then push updates the bare remote.
    let local_oid = repo.commit_file("local.txt", "local\n", "local commit");
    push(
        &runner,
        repo.path(),
        Some("origin"),
        Some("main"),
        false,
        None,
        |_| {},
    )
    .expect("push local commit");
    let bare_head = git_at(&bare_path, &["rev-parse", "main"])
        .trim()
        .to_string();
    assert_eq!(bare_head, local_oid);

    let ws = status(&runner, repo.path()).expect("status after push");
    assert_eq!((ws.branch.ahead, ws.branch.behind), (0, 0));
}

#[test]
fn list_remotes_returns_empty_without_remotes() {
    let repo = TestRepo::init();
    let runner = runner();
    assert!(list_remotes(&runner, repo.path()).unwrap().is_empty());
}
