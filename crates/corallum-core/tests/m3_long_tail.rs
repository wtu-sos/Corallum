mod common;

use common::TestRepo;
use corallum_core::bisect::{
    bisect_bad, bisect_good, bisect_is_active, bisect_reset, bisect_start,
};
use corallum_core::cli::CliRunner;
use corallum_core::git_flow::{
    GitFlowConfig, feature_finish, feature_start, git_flow_init, hotfix_finish, hotfix_start,
};
use corallum_core::gix_repo::GixRepo;
use corallum_core::lfs::detect_lfs;
use corallum_core::ops::{SignatureStatus, commit_signature, parse_commit_signature};
use corallum_core::stats::compute_repo_stats;

fn runner() -> CliRunner {
    CliRunner::new(corallum_platform::default_platform())
}

#[test]
fn bisect_locates_first_bad_commit_and_resets_cleanly() {
    let repo = TestRepo::init();
    let c1 = repo.commit_file("v.txt", "1\n", "c1");
    let _c2 = repo.commit_file("v.txt", "2\n", "c2");
    let c3 = repo.commit_file("v.txt", "3-bad\n", "c3-bad");
    let _c4 = repo.commit_file("v.txt", "4-bad\n", "c4");
    let c5 = repo.commit_file("v.txt", "5-bad\n", "c5");

    let r = runner();
    let git_dir = repo.path().join(".git");
    let _ = bisect_start(&r, repo.path(), &c5, &c1).expect("bisect start");
    assert!(bisect_is_active(&git_dir));

    let mut found = None;
    let mut last_msg = String::new();
    for _ in 0..6 {
        let cur = std::fs::read_to_string(repo.path().join("v.txt")).unwrap();
        let outcome = if cur.contains("bad") {
            bisect_bad(&r, repo.path(), None).expect("bisect bad")
        } else {
            bisect_good(&r, repo.path(), None).expect("bisect good")
        };
        last_msg = outcome.message.clone();
        if outcome.found_culprit {
            found = outcome.culprit_oid;
            break;
        }
    }
    assert_eq!(
        found.as_deref(),
        Some(c3.as_str()),
        "last bisect output: {last_msg}"
    );
    bisect_reset(&r, repo.path()).expect("bisect reset");
    assert!(!bisect_is_active(&git_dir));
}

#[test]
fn git_flow_init_feature_and_hotfix_lifecycle() {
    let repo = TestRepo::init();
    repo.commit_file("app.txt", "v1\n", "initial");

    let r = runner();
    let cfg = GitFlowConfig::default();
    git_flow_init(&r, repo.path(), &cfg).expect("git flow init");

    let feat = feature_start(&r, repo.path(), &cfg, "login").expect("feature start");
    assert_eq!(feat, "feature/login");
    repo.commit_file("login.txt", "ok\n", "add login");
    feature_finish(&r, repo.path(), &cfg, "login").expect("feature finish");
    assert!(
        !repo
            .git_ok(&["branch", "--list", "feature/login"])
            .contains("feature/login")
    );

    let hf = hotfix_start(&r, repo.path(), &cfg, "1.0.1").expect("hotfix start");
    assert_eq!(hf, "hotfix/1.0.1");
    repo.commit_file("fix.txt", "patch\n", "hotfix");
    hotfix_finish(&r, repo.path(), &cfg, "1.0.1").expect("hotfix finish");
    assert!(repo.git_ok(&["tag", "--list", "1.0.1"]).contains("1.0.1"));
}

#[test]
fn lfs_detection_signature_parsing_and_gix_stats() {
    let repo = TestRepo::init();
    repo.git_ok(&["config", "user.name", "Alice"]);
    repo.git_ok(&["config", "user.email", "alice@example.com"]);
    repo.write_file(
        ".gitattributes",
        "*.psd filter=lfs diff=lfs merge=lfs -text\n",
    );
    let c1 = repo.commit_all("add lfs rule");

    repo.git_ok(&["config", "user.name", "Bob"]);
    repo.git_ok(&["config", "user.email", "bob@example.com"]);
    repo.commit_file("b.txt", "b\n", "bob 1");
    repo.commit_file("b.txt", "b2\n", "bob 2");

    let r = runner();
    let lfs = detect_lfs(&r, repo.path());
    assert!(lfs.uses_lfs_in_attributes);
    assert_eq!(lfs.tracked_patterns, vec!["*.psd"]);

    let unsigned = commit_signature(&r, repo.path(), &c1).expect("sig");
    assert_eq!(unsigned.status, SignatureStatus::None);
    assert_eq!(
        parse_commit_signature("G\x1fAlice\x1fKEY123").status,
        SignatureStatus::Good
    );
    assert_eq!(
        parse_commit_signature("B\x1fMallory\x1fBAD").status,
        SignatureStatus::Bad
    );
    assert_eq!(
        parse_commit_signature("U\x1fBob\x1fUNK").status,
        SignatureStatus::Untrusted
    );

    let gix = GixRepo::discover(repo.path()).expect("gix");
    let stats = compute_repo_stats(&gix, 100).expect("stats");
    assert_eq!(stats.total_commits_sampled, 3);
    assert_eq!(stats.contributors[0].name, "Bob");
    assert_eq!(stats.contributors[0].commits, 2);
    assert_eq!(stats.contributors[1].name, "Alice");
    assert_eq!(
        stats
            .commits_by_month
            .iter()
            .map(|(_, c)| *c)
            .sum::<usize>(),
        3
    );
    assert_eq!(stats.commits_by_hour.iter().sum::<usize>(), 3);
}
