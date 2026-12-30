mod common;

use common::TestRepo;
use corallum_core::blame::{file_blame, file_history};
use corallum_core::cli::CliRunner;
use corallum_core::gix_repo::{GixRepo, WalkScope};
use corallum_core::patch_io::{ArchiveFormat, am_patch, export_archive, format_patch};
use corallum_core::search::{CommitSearchFilter, search_commits};
use corallum_core::submodule::{SubmoduleState, list_submodules, submodule_update};
use corallum_core::tree::{
    DEFAULT_MAX_SEARCH_ENTRIES, TreeEntryKind, list_tree_entries, read_blob, search_tree_entries,
};

fn runner() -> CliRunner {
    CliRunner::new(corallum_platform::default_platform())
}

#[test]
fn search_commits_filters_by_grep_author_and_path() {
    let repo = TestRepo::init();
    repo.git_ok(&["config", "user.name", "Alice"]);
    repo.commit_file("src/main.rs", "fn main() {}\n", "feat: initial main");
    repo.git_ok(&["config", "user.name", "Bob"]);
    repo.commit_file("src/main.rs", "fn main() { /* fix */ }\n", "fix: bob patch");
    repo.git_ok(&["config", "user.name", "Alice"]);
    repo.commit_file("src/main.rs", "fn main() { /* v2 */ }\n", "fix: alice bug");
    repo.commit_file("README.md", "# doc\n", "fix: doc typo");

    let r = runner();
    let filter = CommitSearchFilter {
        grep: "fix".to_string(),
        author: "Alice".to_string(),
        path: "src/main.rs".to_string(),
        since: String::new(),
        until: String::new(),
        scope: WalkScope::HeadOnly,
    };
    let page = search_commits(&r, repo.path(), &filter, 0, 20, None).expect("search");
    assert_eq!(page.commits.len(), 1);
    assert_eq!(page.commits[0].summary, "fix: alice bug");
    assert!(!page.has_more);
}

#[test]
fn file_history_follows_rename_and_blame_drills_to_previous_commit() {
    let repo = TestRepo::init();
    let c1 = repo.commit_file("old.txt", "line1\nline2\n", "create old");
    repo.git_ok(&["mv", "old.txt", "new.txt"]);
    let c2 = repo.commit_all("rename old to new");
    let c3 = repo.commit_file("new.txt", "line1\nline2 edited\n", "edit new");

    let r = runner();
    let history = file_history(&r, repo.path(), "new.txt", 20).expect("file history");
    assert!(history.len() >= 3);
    assert_eq!(history[0].commit_id, c3);
    assert_eq!(history[0].path_at_commit, "new.txt");
    assert_eq!(history[1].commit_id, c2);
    assert!(
        history
            .iter()
            .any(|h| h.commit_id == c1 && h.path_at_commit == "old.txt")
    );

    let blame = file_blame(&r, repo.path(), "new.txt", None).expect("blame HEAD");
    assert_eq!(blame.len(), 2);
    assert_eq!(blame[0].commit_id, c1);
    assert_eq!(blame[1].commit_id, c3);
    let prev = blame[1]
        .previous_commit
        .as_deref()
        .expect("previous commit for line 2");

    let older = file_blame(&r, repo.path(), "new.txt", Some(prev)).expect("drill blame");
    assert_eq!(older[1].content, "line2");
}

#[test]
fn gix_tree_browser_reads_historical_deleted_file() {
    let repo = TestRepo::init();
    let c1 = repo.commit_file("dir/deleted.txt", "secret history\n", "add deleted file");
    repo.write_file("keep.txt", "stay\n");
    std::fs::remove_file(repo.path().join("dir/deleted.txt")).unwrap();
    repo.commit_all("remove file");

    let gix = GixRepo::discover(repo.path()).expect("discover");
    let root = list_tree_entries(&gix, &c1, "").expect("root tree");
    assert!(
        root.iter()
            .any(|e| e.name == "dir" && e.kind == TreeEntryKind::Directory)
    );

    let sub = list_tree_entries(&gix, &c1, "dir").expect("sub tree");
    assert_eq!(sub.len(), 1);
    assert_eq!(sub[0].name, "deleted.txt");
    assert_eq!(sub[0].kind, TreeEntryKind::File);

    let blob = read_blob(&gix, &c1, "dir/deleted.txt", 1024).expect("blob");
    assert!(!blob.is_binary);
    assert!(!blob.is_truncated);
    assert_eq!(blob.as_text(), "secret history\n");
}

#[test]
fn search_tree_entries_filters_recursively_and_respects_subdir_and_limit() {
    let repo = TestRepo::init();
    repo.write_file("README.md", "# root\n");
    repo.write_file("src/ui/Sidebar.rs", "// sidebar\n");
    repo.write_file("src/ui/tree_panel.rs", "// tree\n");
    repo.write_file("docs/sidebar_notes.md", "# notes\n");
    let c1 = repo.commit_all("seed files");

    let gix = GixRepo::discover(repo.path()).expect("discover");

    // Case-insensitive recursive search from root finds nested files.
    let res = search_tree_entries(&gix, &c1, "", "SIDEBAR", 20, DEFAULT_MAX_SEARCH_ENTRIES)
        .expect("root search");
    assert!(!res.truncated);
    let paths: Vec<&str> = res.entries.iter().map(|e| e.path.as_str()).collect();
    assert_eq!(paths, vec!["src/ui/Sidebar.rs", "docs/sidebar_notes.md"]);

    // Subdirectory-scoped search excludes siblings and does not match the prefix itself.
    let sub = search_tree_entries(&gix, &c1, "src", "src", 20, DEFAULT_MAX_SEARCH_ENTRIES)
        .expect("subdir self-name search");
    assert!(sub.entries.is_empty());

    let sub_sidebar =
        search_tree_entries(&gix, &c1, "src", "sidebar", 20, DEFAULT_MAX_SEARCH_ENTRIES)
            .expect("subdir search");
    assert_eq!(sub_sidebar.entries.len(), 1);
    assert_eq!(sub_sidebar.entries[0].path, "src/ui/Sidebar.rs");

    // Respects max_results bound and marks truncated.
    let limited = search_tree_entries(&gix, &c1, "", ".", 2, DEFAULT_MAX_SEARCH_ENTRIES)
        .expect("limited search");
    assert_eq!(limited.entries.len(), 2);
    assert!(limited.truncated);
}

#[test]
fn format_patch_am_and_archive_export() {
    let repo_a = TestRepo::init();
    repo_a.commit_file("base.txt", "base\n", "base");
    let c2 = repo_a.commit_file("feat.txt", "patch body\n", "feat: exported patch");

    let patch_dir = tempfile::tempdir().expect("patch dir");
    let r = runner();
    let patches = format_patch(&r, repo_a.path(), &c2, patch_dir.path()).expect("format-patch");
    assert_eq!(patches.len(), 1);
    assert!(patches[0].is_file());

    // Archive export to zip.
    let zip_path = patch_dir.path().join("snapshot.zip");
    export_archive(&r, repo_a.path(), "HEAD", ArchiveFormat::Zip, &zip_path)
        .expect("export archive");
    assert!(std::fs::metadata(&zip_path).unwrap().len() > 0);

    // Apply exported patch to repo_b via `git am`.
    let repo_b = TestRepo::init();
    repo_b.commit_file("base.txt", "base\n", "base");
    am_patch(&r, repo_b.path(), &patches[0]).expect("am patch");
    assert_eq!(
        std::fs::read_to_string(repo_b.path().join("feat.txt")).unwrap(),
        "patch body\n"
    );
}

#[test]
fn submodule_listing_and_update() {
    let child = TestRepo::init();
    child.commit_file("lib.txt", "submodule content\n", "child init");

    let parent = TestRepo::init();
    parent.commit_file("README.md", "parent\n", "parent init");
    let child_url = child.path().to_string_lossy().replace('\\', "/");
    parent.git_ok(&[
        "-c",
        "protocol.file.allow=always",
        "submodule",
        "add",
        &child_url,
        "deps/child",
    ]);
    parent.commit_all("add submodule");

    let r = runner();
    let subs = list_submodules(&r, parent.path()).expect("list submodules");
    assert_eq!(subs.len(), 1);
    assert_eq!(subs[0].path, "deps/child");
    assert_eq!(subs[0].state, SubmoduleState::Clean);
    assert!(subs[0].url.is_some());

    submodule_update(&r, parent.path(), Some("deps/child"), true, true).expect("submodule update");
}

#[test]
fn image_dimensions_and_image_diff_pair_cover_commit_staged_and_worktree() {
    use corallum_core::tree::{
        DEFAULT_MAX_IMAGE_BYTES, ImageDiffSource, image_dimensions_from_bytes, is_supported_image,
        load_image_diff_pair,
    };

    assert!(is_supported_image("assets/logo.PNG"));
    assert!(is_supported_image("icons/mark.svg"));
    assert!(!is_supported_image("src/main.rs"));

    // Minimal valid PNG header carrying dimensions (16x24).
    let mut png_v1 = b"\x89PNG\r\n\x1a\n\x00\x00\x00\rIHDR".to_vec();
    png_v1.extend_from_slice(&16u32.to_be_bytes());
    png_v1.extend_from_slice(&24u32.to_be_bytes());
    png_v1.extend_from_slice(&[8, 6, 0, 0, 0, 0, 0, 0, 0]);
    assert_eq!(image_dimensions_from_bytes(&png_v1), Some((16, 24)));

    // Minimal GIF89a header carrying dimensions (32x10).
    let gif_v2 = b"GIF89a\x20\x00\x0a\x00\x00\x00\x00".to_vec();
    assert_eq!(image_dimensions_from_bytes(&gif_v2), Some((32, 10)));

    let repo = TestRepo::init();
    std::fs::write(repo.path().join("logo.png"), &png_v1).unwrap();
    let c1 = repo.commit_all("add logo v1");

    let mut png_v2 = png_v1.clone();
    png_v2[16..20].copy_from_slice(&64u32.to_be_bytes());
    png_v2[20..24].copy_from_slice(&48u32.to_be_bytes());
    std::fs::write(repo.path().join("logo.png"), &png_v2).unwrap();
    let c2 = repo.commit_all("resize logo v2");

    let r = runner();
    let gix = GixRepo::discover(repo.path()).expect("discover");

    // Commit diff reads parent vs commit blobs.
    let pair = load_image_diff_pair(
        &r,
        &gix,
        repo.path(),
        &ImageDiffSource::Commit {
            commit_id: c2,
            path: "logo.png".to_string(),
        },
        DEFAULT_MAX_IMAGE_BYTES,
    )
    .expect("commit image diff");
    assert_eq!(
        pair.before.as_ref().and_then(|v| v.dimensions),
        Some((16, 24))
    );
    assert_eq!(
        pair.after.as_ref().and_then(|v| v.dimensions),
        Some((64, 48))
    );

    // First commit (no parent) reports after-only.
    let root_pair = load_image_diff_pair(
        &r,
        &gix,
        repo.path(),
        &ImageDiffSource::Commit {
            commit_id: c1,
            path: "logo.png".to_string(),
        },
        DEFAULT_MAX_IMAGE_BYTES,
    )
    .expect("root image diff");
    assert!(root_pair.before.is_none());
    assert_eq!(
        root_pair.after.as_ref().and_then(|v| v.dimensions),
        Some((16, 24))
    );

    // Unstaged diff compares index vs working tree.
    let mut png_v3 = png_v1.clone();
    png_v3[16..20].copy_from_slice(&128u32.to_be_bytes());
    png_v3[20..24].copy_from_slice(&96u32.to_be_bytes());
    std::fs::write(repo.path().join("logo.png"), &png_v3).unwrap();
    let wt_pair = load_image_diff_pair(
        &r,
        &gix,
        repo.path(),
        &ImageDiffSource::Unstaged("logo.png".to_string()),
        DEFAULT_MAX_IMAGE_BYTES,
    )
    .expect("unstaged image diff");
    assert_eq!(
        wt_pair.before.as_ref().and_then(|v| v.dimensions),
        Some((64, 48))
    );
    assert_eq!(
        wt_pair.after.as_ref().and_then(|v| v.dimensions),
        Some((128, 96))
    );
}
