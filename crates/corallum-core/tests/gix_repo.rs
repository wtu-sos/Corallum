mod common;

use std::collections::HashSet;
use std::path::Path;
use std::time::{Duration, Instant};

use common::TestRepo;
use corallum_core::gix_repo::{
    CommitSummary, GixHandleCache, GixRepo, HeadInfo, RefBadgeKind, RefInfo, RepoError,
    RevwalkCursor, WalkScope,
};

fn canonical(path: &Path) -> std::path::PathBuf {
    std::fs::canonicalize(path).expect("canonicalize path")
}

fn names(refs: &[RefInfo]) -> Vec<&str> {
    refs.iter().map(|info| info.name.as_str()).collect()
}

#[test]
fn gix_repo_is_send_and_sync() {
    fn assert_send_sync<T: Send + Sync>() {}
    assert_send_sync::<GixRepo>();
}

#[test]
fn discovers_repository_from_root_and_nested_subdirectory() {
    let repo = TestRepo::init();
    let head = repo.commit_file("a.txt", "a\n", "first");
    let nested = repo.path().join("nested").join("deeper");
    std::fs::create_dir_all(&nested).expect("create nested dirs");

    let from_root = GixRepo::discover(repo.path()).expect("discover from root");
    assert_eq!(
        from_root.head_info().expect("head info"),
        HeadInfo::Branch {
            name: "main".to_string(),
            oid: head.clone(),
        }
    );
    assert_eq!(
        canonical(from_root.work_dir().expect("work dir")),
        canonical(repo.path())
    );
    assert!(
        !from_root
            .work_dir()
            .expect("work dir")
            .to_string_lossy()
            .starts_with(r"\\?\"),
        "extended-length prefix should be stripped"
    );

    let from_nested = GixRepo::discover(&nested).expect("discover from nested dir");
    assert_eq!(
        canonical(from_nested.work_dir().expect("work dir")),
        canonical(repo.path())
    );
    assert_eq!(
        from_nested.head_info().expect("head info").oid(),
        Some(head.as_str())
    );
}

#[test]
fn discovers_linked_worktree_and_nested_directory() {
    let repo = TestRepo::init();
    let head = repo.commit_file("a.txt", "a\n", "first");
    let wt_parent = tempfile::tempdir().expect("worktree parent");
    let wt_path = wt_parent.path().join("linked-wt");
    let wt_str = wt_path.to_str().expect("UTF-8 worktree path");
    repo.git_ok(&["worktree", "add", "-b", "worktree-branch", wt_str]);

    let nested = wt_path.join("nested").join("deeper");
    std::fs::create_dir_all(&nested).expect("create nested dirs in worktree");
    let gix = GixRepo::discover(&nested).expect("discover from worktree subdir");
    let work_dir = gix.work_dir().expect("worktree is not bare");
    assert_eq!(canonical(work_dir), canonical(&wt_path));
    assert!(!work_dir.to_string_lossy().starts_with(r"\\?\"));
    assert_eq!(
        gix.head_info().expect("head info"),
        HeadInfo::Branch {
            name: "worktree-branch".to_string(),
            oid: head,
        }
    );
}

#[test]
fn non_repository_directory_returns_not_a_repository() {
    let dir = tempfile::tempdir().expect("temp dir");
    match GixRepo::discover(dir.path()) {
        Err(RepoError::NotARepository { path }) => assert_eq!(path, dir.path()),
        Ok(_) => panic!("a plain temp directory must not be discovered as a repository"),
        Err(other) => panic!("expected NotARepository, got {other:?}"),
    }
}

#[test]
fn empty_repository_reports_unborn_head_and_empty_history() {
    let repo = TestRepo::init();
    let gix = GixRepo::discover(repo.path()).expect("discover empty repo");

    assert_eq!(
        gix.head_info().expect("head info"),
        HeadInfo::Unborn {
            name: "main".to_string(),
        }
    );
    let page = gix.revwalk_page(None, 10).expect("revwalk empty");
    assert!(page.commits.is_empty());
    assert!(page.next_cursor.is_none());

    let refs = gix.list_refs().expect("list refs");
    assert!(refs.local_branches.is_empty());
    assert!(refs.remote_branches.is_empty());
    assert!(refs.tags.is_empty());
}

#[test]
fn enumerates_local_branches_remote_branches_and_tags() {
    let repo = TestRepo::init();
    let first = repo.commit_file("a.txt", "a\n", "first");
    repo.git_ok(&["branch", "feature"]);
    repo.git_ok(&["tag", "v1.0"]);
    repo.git_ok(&["tag", "-a", "v2.0", "-m", "annotated tag"]);
    repo.git_ok(&["update-ref", "refs/remotes/origin/main", &first]);
    let second = repo.commit_file("a.txt", "b\n", "second");

    let gix = GixRepo::discover(repo.path()).expect("discover");
    assert_eq!(
        gix.head_info().expect("head info"),
        HeadInfo::Branch {
            name: "main".to_string(),
            oid: second.clone(),
        }
    );

    let refs = gix.list_refs().expect("list refs");
    assert_eq!(names(&refs.local_branches), vec!["feature", "main"]);
    assert_eq!(names(&refs.remote_branches), vec!["origin/main"]);
    assert_eq!(names(&refs.tags), vec!["v1.0", "v2.0"]);

    assert_eq!(
        refs.local_branches[0].target_oid.as_deref(),
        Some(first.as_str())
    );
    assert_eq!(
        refs.local_branches[1].target_oid.as_deref(),
        Some(second.as_str())
    );
    assert_eq!(
        refs.remote_branches[0].target_oid.as_deref(),
        Some(first.as_str())
    );
    assert_eq!(refs.tags[0].target_oid.as_deref(), Some(first.as_str()));
    assert_eq!(
        refs.tags[1].target_oid.as_deref(),
        Some(first.as_str()),
        "annotated tags must be peeled to their target commit"
    );
}

#[test]
fn detached_head_is_reported() {
    let repo = TestRepo::init();
    let first = repo.commit_file("a.txt", "a\n", "first");
    repo.commit_file("a.txt", "b\n", "second");
    repo.git_ok(&["checkout", "--detach", &first]);

    let gix = GixRepo::discover(repo.path()).expect("discover");
    assert_eq!(
        gix.head_info().expect("head info"),
        HeadInfo::Detached { oid: first.clone() }
    );
}

#[test]
fn paginated_revwalk_returns_10_10_5_without_duplicates_or_gaps() {
    let repo = TestRepo::init();
    for index in 1..=22 {
        repo.commit_file(
            "history.txt",
            &format!("version {index}\n"),
            &format!("main commit {index:02}"),
        );
    }
    repo.git_ok(&["checkout", "-b", "side"]);
    let side_oid = repo.commit_file("side.txt", "side\n", "side commit");
    repo.git_ok(&["checkout", "main"]);
    let main_oid = repo.commit_file("main.txt", "main\n", "main commit 23");
    repo.git_ok(&["merge", "--no-ff", "side", "-m", "merge side"]);
    let merge_oid = repo.head();

    let expected: HashSet<String> = repo
        .git_ok(&["rev-list", "HEAD"])
        .lines()
        .map(str::to_string)
        .collect();
    assert_eq!(
        expected.len(),
        25,
        "fixture must contain exactly 25 reachable commits"
    );

    let gix = GixRepo::discover(repo.path()).expect("discover");
    let mut cursor: Option<RevwalkCursor> = None;
    let mut page_sizes = Vec::new();
    let mut collected: Vec<CommitSummary> = Vec::new();
    loop {
        let page = gix.revwalk_page(cursor.as_ref(), 10).expect("revwalk page");
        page_sizes.push(page.commits.len());
        collected.extend(page.commits);
        cursor = page.next_cursor;
        if cursor.is_none() {
            break;
        }
    }

    assert_eq!(page_sizes, vec![10, 10, 5]);
    let unique: HashSet<String> = collected.iter().map(|commit| commit.id.clone()).collect();
    assert_eq!(unique.len(), 25, "pages must not contain duplicate commits");
    assert_eq!(unique, expected, "pages must cover every reachable commit");

    let merge = collected
        .iter()
        .find(|commit| commit.id == merge_oid)
        .expect("merge commit must be present");
    assert_eq!(merge.parent_ids, vec![main_oid, side_oid]);
    assert_eq!(merge.summary, "merge side");
    assert_eq!(merge.short_id, merge_oid[..7]);
    assert_eq!(merge.author_name, "Corallum Test");
    assert_eq!(merge.author_email, "test@example.com");
    assert!(merge.author_timestamp > 0);
}

#[test]
fn get_commit_returns_full_details_and_rejects_invalid_ids() {
    let repo = TestRepo::init();
    let first = repo.commit_file("a.txt", "a\n", "first");
    repo.write_file("a.txt", "b\n");
    repo.git_ok(&["add", "a.txt"]);
    repo.git_ok(&[
        "commit",
        "-m",
        "feat: 支持中文提交",
        "-m",
        "详细说明第一行\n第二行",
    ]);

    let head = repo.head();
    let gix = GixRepo::discover(repo.path()).expect("discover");
    let detail = gix.get_commit(&head).expect("commit detail");
    assert_eq!(detail.id, head);
    assert_eq!(detail.short_id, head[..7]);
    assert_eq!(detail.parent_ids, vec![first]);
    assert_eq!(detail.author_name, "Corallum Test");
    assert_eq!(detail.author_email, "test@example.com");
    assert!(detail.author_timestamp > 0);
    assert_eq!(detail.committer_name, "Corallum Test");
    assert_eq!(detail.committer_email, "test@example.com");
    assert!(detail.committer_timestamp > 0);
    assert_eq!(detail.summary, "feat: 支持中文提交");
    assert!(detail.message.contains("feat: 支持中文提交"));
    assert!(detail.message.contains("详细说明第一行"));
    assert!(detail.message.contains("第二行"));

    assert!(matches!(
        gix.get_commit("not-a-hash"),
        Err(RepoError::InvalidOid(_))
    ));
}

#[test]
fn revwalk_page_baseline_performance_on_1000_commits() {
    let repo = TestRepo::init();
    repo.fast_import_linear_history(1000);
    let gix = GixRepo::discover(repo.path()).expect("discover");

    let started = Instant::now();
    let first = gix.revwalk_page(None, 500).expect("first page");
    let first_page_elapsed = started.elapsed();

    assert_eq!(first.commits.len(), 500);
    let cursor = first.next_cursor.clone().expect("more history available");

    let started = Instant::now();
    let second = gix.revwalk_page(Some(&cursor), 500).expect("second page");
    let second_page_elapsed = started.elapsed();

    assert_eq!(second.commits.len(), 500);
    assert!(
        second.next_cursor.is_none(),
        "history of 1000 commits is exhausted"
    );
    let unique: HashSet<String> = first
        .commits
        .iter()
        .chain(second.commits.iter())
        .map(|commit| commit.id.clone())
        .collect();
    assert_eq!(unique.len(), 1000, "two pages must cover all 1000 commits");

    eprintln!(
        "revwalk baseline (1000 commits): first page (500) = {first_page_elapsed:?}, second page = {second_page_elapsed:?}"
    );
    assert!(
        first_page_elapsed < Duration::from_secs(10),
        "first page took too long: {first_page_elapsed:?}"
    );
    assert!(
        second_page_elapsed < Duration::from_secs(10),
        "second page took too long: {second_page_elapsed:?}"
    );
}

fn collect_all(gix: &GixRepo, scope: WalkScope, page_size: usize) -> Vec<CommitSummary> {
    let mut out = Vec::new();
    let mut cursor: Option<RevwalkCursor> = None;
    loop {
        let page = gix
            .revwalk_page_scoped(scope, cursor.as_ref(), page_size)
            .expect("revwalk page");
        assert!(page.commits.len() <= page_size);
        out.extend(page.commits);
        cursor = page.next_cursor;
        if cursor.is_none() {
            break;
        }
    }
    out
}

#[test]
fn all_refs_walk_includes_unmerged_branch_commits() {
    let repo = TestRepo::init();
    let main_first = repo.commit_file("main.txt", "m1\n", "main first");
    repo.git_ok(&["tag", "v0.1", &main_first]);
    repo.git_ok(&["checkout", "-b", "feature/unmerged"]);
    let feature_first = repo.commit_file("feature.txt", "f1\n", "feature one");
    let feature_second = repo.commit_file("feature.txt", "f2\n", "feature two");
    repo.git_ok(&["checkout", "main"]);
    let main_second = repo.commit_file("main.txt", "m2\n", "main second");

    let gix = GixRepo::discover(repo.path()).expect("discover");

    let head_only = collect_all(&gix, WalkScope::HeadOnly, 10);
    let head_ids: HashSet<String> = head_only.iter().map(|commit| commit.id.clone()).collect();
    assert!(head_ids.contains(&main_second));
    assert!(head_ids.contains(&main_first));
    assert!(!head_ids.contains(&feature_first));
    assert!(!head_ids.contains(&feature_second));

    let all_refs = collect_all(&gix, WalkScope::AllRefs, 3);
    let all_ids: HashSet<String> = all_refs.iter().map(|commit| commit.id.clone()).collect();
    let expected: HashSet<String> = repo
        .git_ok(&["rev-list", "--all"])
        .lines()
        .map(str::to_string)
        .collect();
    assert_eq!(all_ids, expected);
    assert_eq!(
        all_refs.len(),
        4,
        "no duplicate commits across pages or tips"
    );
    assert!(all_ids.contains(&feature_second));
    assert!(all_ids.contains(&feature_first));

    // Explicit tip list returns only commits reachable from the chosen tips.
    let single_page = gix
        .revwalk_page_for_tips(std::slice::from_ref(&feature_second), None, 1)
        .expect("single tip page 1");
    assert_eq!(single_page.commits.len(), 1);
    let single_page_2 = gix
        .revwalk_page_for_tips(&[], single_page.next_cursor.as_ref(), 10)
        .expect("single tip page 2");
    let single_ids: HashSet<String> = single_page
        .commits
        .into_iter()
        .chain(single_page_2.commits)
        .map(|commit| commit.id)
        .collect();
    assert!(single_ids.contains(&feature_second));
    assert!(single_ids.contains(&feature_first));
    assert!(single_ids.contains(&main_first));
    assert!(!single_ids.contains(&main_second));

    // Empty or invalid tips return an empty page cleanly.
    let empty_page = gix
        .revwalk_page_for_tips(&["not-an-oid".to_string()], None, 10)
        .expect("invalid tip page");
    assert!(empty_page.commits.is_empty());
    assert!(empty_page.next_cursor.is_none());
}

#[test]
fn ref_badge_map_aggregates_head_branch_remote_and_tags() {
    let repo = TestRepo::init();
    let first = repo.commit_file("a.txt", "a\n", "first");
    repo.git_ok(&["branch", "feature"]);
    repo.git_ok(&["tag", "v1.0"]);
    repo.git_ok(&["tag", "-a", "v2.0", "-m", "annotated tag"]);
    repo.git_ok(&["update-ref", "refs/remotes/origin/main", &first]);
    let second = repo.commit_file("a.txt", "b\n", "second");

    let gix = GixRepo::discover(repo.path()).expect("discover");
    let map = gix.ref_badge_map().expect("badge map");

    let first_badges = map.get(&first).expect("badges for first commit");
    assert!(first_badges.iter().any(|badge| {
        badge.name == "feature" && badge.kind == RefBadgeKind::LocalBranch && !badge.is_head
    }));
    assert!(
        first_badges.iter().any(|badge| {
            badge.name == "origin/main" && badge.kind == RefBadgeKind::RemoteBranch
        })
    );
    assert!(
        first_badges
            .iter()
            .any(|badge| { badge.name == "v1.0" && badge.kind == RefBadgeKind::Tag })
    );
    assert!(
        first_badges
            .iter()
            .any(|badge| { badge.name == "v2.0" && badge.kind == RefBadgeKind::Tag })
    );

    let second_badges = map.get(&second).expect("badges for second commit");
    let main_badge = second_badges
        .iter()
        .find(|badge| badge.name == "main")
        .expect("main badge");
    assert_eq!(main_badge.kind, RefBadgeKind::LocalBranch);
    assert!(main_badge.is_head);
    assert_eq!(second_badges.len(), 1);

    // Detached HEAD produces an explicit leading Head badge.
    repo.git_ok(&["checkout", "--detach", &first]);
    let detached_map = gix.ref_badge_map().expect("badge map after detach");
    let detached_badges = detached_map
        .get(&first)
        .expect("badges for detached commit");
    assert_eq!(detached_badges[0].kind, RefBadgeKind::Head);
    assert!(detached_badges[0].is_head);
    let feature_badge = detached_badges
        .iter()
        .find(|badge| badge.name == "feature")
        .expect("feature badge");
    assert!(!feature_badge.is_head);
}

#[test]
fn all_refs_walk_on_empty_repository_returns_empty_page() {
    let repo = TestRepo::init();
    let gix = GixRepo::discover(repo.path()).expect("discover");
    let page = gix
        .revwalk_page_scoped(WalkScope::AllRefs, None, 10)
        .expect("all refs walk");
    assert!(page.commits.is_empty());
    assert!(page.next_cursor.is_none());
    assert!(gix.ref_badge_map().expect("badge map").is_empty());
}

#[test]
fn large_history_5000_commits_paginates_with_cached_walk_baseline() {
    let repo = TestRepo::init();
    repo.fast_import_linear_history(5000);
    let gix = GixRepo::discover(repo.path()).expect("discover");

    let started = Instant::now();
    let first = gix
        .revwalk_page_scoped(WalkScope::AllRefs, None, 500)
        .expect("first page");
    let first_elapsed = started.elapsed();
    assert_eq!(first.commits.len(), 500);
    let mut cursor: Option<RevwalkCursor> = first.next_cursor.clone();
    assert!(cursor.is_some(), "more pages available");

    let started = Instant::now();
    let second = gix
        .revwalk_page_scoped(WalkScope::AllRefs, cursor.as_ref(), 500)
        .expect("second page");
    let second_elapsed = started.elapsed();
    assert_eq!(second.commits.len(), 500);

    let mut seen: HashSet<String> = first
        .commits
        .iter()
        .chain(second.commits.iter())
        .map(|commit| commit.id.clone())
        .collect();
    assert_eq!(seen.len(), 1000);
    cursor = second.next_cursor.clone();
    assert!(cursor.is_some(), "more pages available");

    let started_rest = Instant::now();
    let mut pages = 2usize;
    while let Some(next) = cursor {
        let page = gix
            .revwalk_page_scoped(WalkScope::AllRefs, Some(&next), 500)
            .expect("next page");
        pages += 1;
        assert!(!page.commits.is_empty());
        for commit in page.commits {
            assert!(seen.insert(commit.id), "duplicate commit across pages");
        }
        cursor = page.next_cursor;
    }
    let rest_elapsed = started_rest.elapsed();
    assert_eq!(pages, 10);
    assert_eq!(seen.len(), 5000);

    eprintln!(
        "revwalk baseline (5000 commits): first page (500) = {first_elapsed:?}, second page = {second_elapsed:?}, remaining 8 pages = {rest_elapsed:?}"
    );
    assert!(
        first_elapsed < Duration::from_secs(20),
        "first page took too long: {first_elapsed:?}"
    );
    assert!(
        second_elapsed < Duration::from_secs(5),
        "cached next page took too long: {second_elapsed:?}"
    );
}

#[test]
fn gix_handle_cache_evicts_lru_and_reopens_transparently() {
    let repos: Vec<TestRepo> = (0..15).map(|_| TestRepo::init()).collect();
    let cache = GixHandleCache::new(12);
    assert_eq!(cache.capacity(), 12);

    // Open repos 0..12.
    for (idx, repo) in repos.iter().enumerate().take(12) {
        let key = format!("repo-{idx}");
        let _ = cache.get_or_open(&key, repo.path()).expect("open repo");
    }
    assert_eq!(cache.len(), 12);

    // Touch repo-0 so it becomes MRU and repo-1 becomes LRU.
    let zero_first = cache.get_or_open("repo-0", repos[0].path()).expect("hit");
    let zero_second = cache.get_or_open("repo-0", repos[0].path()).expect("hit2");
    assert!(std::sync::Arc::ptr_eq(&zero_first, &zero_second));

    // Open repos 12, 13, 14 -> should evict repo-1, repo-2, repo-3.
    for (idx, repo) in repos.iter().enumerate().skip(12) {
        let key = format!("repo-{idx}");
        let _ = cache.get_or_open(&key, repo.path()).expect("open repo");
    }
    assert_eq!(cache.len(), 12);
    assert!(cache.contains_key("repo-0"), "promoted repo-0 must remain");
    assert!(!cache.contains_key("repo-1"));
    assert!(!cache.contains_key("repo-2"));
    assert!(!cache.contains_key("repo-3"));
    assert!(cache.contains_key("repo-4"));
    assert!(cache.contains_key("repo-14"));

    // Evicted repo transparently reopens.
    let reopened = cache
        .get_or_open("repo-1", repos[1].path())
        .expect("reopen repo-1");
    assert!(reopened.git_dir().is_dir());
    assert_eq!(cache.len(), 12);
    assert!(cache.contains_key("repo-1"));
    assert!(!cache.contains_key("repo-4"));

    // Explicit evict & clear.
    assert!(cache.evict("repo-1"));
    assert!(!cache.evict("repo-1"));
    assert_eq!(cache.len(), 11);
    cache.clear();
    assert!(cache.is_empty());
}

#[test]
fn empty_gitmodules_skips_git_submodule_subprocess() {
    let repo = TestRepo::init();
    let _ = repo.commit_file("a.txt", "a\n", "first");
    std::fs::write(repo.path().join(".gitmodules"), "# empty\n\n").expect("write .gitmodules");
    let runner = corallum_core::CliRunner::new(corallum_platform::default_platform());
    let submodules =
        corallum_core::submodule::list_submodules(&runner, repo.path()).expect("list submodules");
    assert!(submodules.is_empty());
    assert_eq!(
        runner.record_count(),
        0,
        "empty .gitmodules must not spawn git submodule"
    );
}

#[test]
fn zero_subprocess_remotes_stashes_signature_and_ref_cache() {
    let repo = TestRepo::init();
    let first = repo.commit_file("a.txt", "one\n", "first");
    repo.git_ok(&[
        "remote",
        "add",
        "origin",
        "https://example.com/org/repo.git",
    ]);
    repo.git_ok(&[
        "remote",
        "set-url",
        "--push",
        "origin",
        "git@example.com:org/repo.git",
    ]);
    repo.git_ok(&[
        "remote",
        "add",
        "upstream",
        "https://example.com/up/repo.git",
    ]);
    repo.git_ok(&["update-ref", "refs/remotes/origin/main", &first]);
    repo.git_ok(&[
        "symbolic-ref",
        "refs/remotes/origin/HEAD",
        "refs/remotes/origin/main",
    ]);
    repo.git_ok(&["tag", "-a", "v1.0", "-m", "annotated"]);

    // Create two stashes (newest should be index 0).
    std::fs::write(repo.path().join("a.txt"), "two\n").expect("modify");
    repo.git_ok(&["stash", "push", "-m", "first stash"]);
    std::fs::write(repo.path().join("a.txt"), "three\n").expect("modify");
    repo.git_ok(&["stash", "push", "-m", "second stash"]);

    let gix = GixRepo::discover(repo.path()).expect("discover");

    // GixRepo::list_remotes matches sorted fetch/push URLs with fetch fallback.
    let remotes = gix.list_remotes().expect("list remotes via gix");
    assert_eq!(remotes.len(), 2);
    assert_eq!(remotes[0].name, "origin");
    assert_eq!(remotes[0].fetch_url, "https://example.com/org/repo.git");
    assert_eq!(remotes[0].push_url, "git@example.com:org/repo.git");
    assert_eq!(remotes[1].name, "upstream");
    assert_eq!(remotes[1].fetch_url, "https://example.com/up/repo.git");
    assert_eq!(remotes[1].push_url, "https://example.com/up/repo.git");

    // list_stashes_fast matches ops::list_stashes newest-first.
    let runner = corallum_core::CliRunner::new(corallum_platform::default_platform());
    let fast_stashes = corallum_core::ops::list_stashes_fast(gix.common_dir()).expect("fast stash");
    let cli_stashes = corallum_core::ops::list_stashes(&runner, repo.path()).expect("cli stash");
    assert_eq!(fast_stashes, cli_stashes);
    assert_eq!(fast_stashes.len(), 2);
    assert!(fast_stashes[0].message.contains("second stash"));
    assert!(fast_stashes[1].message.contains("first stash"));

    // Unsigned commit reports has_gpg_signature == false.
    assert!(!gix.has_gpg_signature(&first).expect("sig check"));

    // Single-ref resolution works for direct and symbolic refs.
    assert_eq!(
        gix.resolve_ref_oid("refs/heads/main")
            .expect("resolve main"),
        Some(first.clone())
    );
    assert_eq!(
        gix.resolve_ref_oid("refs/remotes/origin/HEAD")
            .expect("resolve symbolic"),
        Some(first.clone())
    );
    assert_eq!(
        gix.resolve_ref_oid("refs/heads/does-not-exist")
            .expect("resolve missing"),
        None
    );

    // Direct-OID list_refs + symbolic ref + annotated tag peeling + cache invalidation.
    let listing_1 = gix.list_refs().expect("list refs 1");
    assert!(
        listing_1
            .remote_branches
            .iter()
            .any(|r| r.name == "origin/main" && r.target_oid.as_deref() == Some(first.as_str()))
    );
    assert!(
        listing_1
            .remote_branches
            .iter()
            .any(|r| r.name == "origin/HEAD" && r.target_oid.as_deref() == Some(first.as_str()))
    );
    assert!(
        listing_1
            .tags
            .iter()
            .any(|t| t.name == "v1.0" && t.target_oid.as_deref() == Some(first.as_str()))
    );

    let second = repo.commit_file("b.txt", "b\n", "second");
    repo.git_ok(&["update-ref", "refs/remotes/origin/feature", &second]);
    gix.invalidate_refs_cache();
    let listing_2 = gix.list_refs().expect("list refs 2");
    assert!(
        listing_2
            .remote_branches
            .iter()
            .any(|r| r.name == "origin/feature" && r.target_oid.as_deref() == Some(second.as_str()))
    );
}
