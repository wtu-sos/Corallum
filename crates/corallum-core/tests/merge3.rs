mod common;

use common::TestRepo;
use corallum_core::advanced_ops::{MergeOptions, merge};
use corallum_core::cli::CliRunner;
use corallum_core::gix_repo::GixRepo;
use corallum_core::merge3::{
    AlignedCell, BlockResolution, ConflictKind, DominantEol, MergeBlockKind, MergeCompareOptions,
    MergeDocument,
};
use corallum_core::status;

#[test]
fn non_overlapping_and_identical_overlapping_edits_auto_merge_cleanly() {
    let base = "l1\nl2\nl3\nl4\nl5\n";
    let ours = "OURS1\nl2\nSAME3\nl4\nl5\n";
    let theirs = "l1\nl2\nSAME3\nl4\nTHEIRS5\n";

    let doc = MergeDocument::from_texts(base, ours, theirs, MergeCompareOptions::default());
    assert_eq!(doc.unresolved_count(), 0);
    assert_eq!(doc.total_conflict_count(), 0);
    assert!(
        doc.blocks
            .iter()
            .any(|b| b.kind == MergeBlockKind::AutoOurs)
    );
    assert!(
        doc.blocks
            .iter()
            .any(|b| b.kind == MergeBlockKind::AutoBothEqual)
    );
    assert!(
        doc.blocks
            .iter()
            .any(|b| b.kind == MergeBlockKind::AutoTheirs)
    );
    assert_eq!(doc.render_output(), "OURS1\nl2\nSAME3\nl4\nTHEIRS5\n");
}

#[test]
fn conflicting_edits_insert_ghost_lines_intraline_highlights_and_preserve_crlf() {
    let base = "head\r\nlet value = 1;\r\ntail\r\n";
    let ours = "head\r\nlet value = 2;\r\nextra_a\r\nextra_b\r\ntail\r\n";
    let theirs = "head\r\nlet value = 3;\r\ntail\r\n";

    let mut doc = MergeDocument::from_texts(base, ours, theirs, MergeCompareOptions::default());
    assert_eq!(doc.output_eol, DominantEol::CrLf);
    assert_eq!(doc.total_conflict_count(), 1);
    assert_eq!(doc.unresolved_count(), 1);

    let conflict_idx = doc.conflict_block_indices()[0];
    let block_rows: Vec<_> = doc
        .aligned_rows
        .iter()
        .filter(|r| r.block_index == conflict_idx)
        .collect();
    assert_eq!(block_rows.len(), 3);
    assert!(matches!(block_rows[1].base, AlignedCell::Ghost));
    assert!(matches!(block_rows[2].theirs, AlignedCell::Ghost));
    if let AlignedCell::Line { highlights, .. } = &block_rows[0].ours {
        assert!(
            !highlights.is_empty(),
            "expected intra-line highlight on edited token"
        );
    } else {
        panic!("expected line cell on ours row 0");
    }

    assert!(doc.resolve_block(conflict_idx, BlockResolution::BothOursFirst));
    assert_eq!(doc.unresolved_count(), 0);
    let output = doc.render_output();
    assert!(output.contains("let value = 2;\r\nextra_a\r\nextra_b\r\nlet value = 3;\r\n"));
}

#[test]
fn ignore_eol_and_whitespace_suppress_false_conflicts() {
    let base = "fn foo() {}\n";
    let ours = "fn  foo()  {}\r\n";
    let theirs = "fn foo() {}\n";

    let strict = MergeDocument::from_texts(base, ours, theirs, MergeCompareOptions::default());
    assert_eq!(strict.unresolved_count(), 0); // Theirs == Base so AutoOurs

    let base_w = "a = 1\n";
    let ours_w = "a   =  2\r\n";
    let theirs_w = "a = 2\n";
    let strict_w =
        MergeDocument::from_texts(base_w, ours_w, theirs_w, MergeCompareOptions::default());
    assert_eq!(strict_w.unresolved_count(), 1);

    let relaxed = MergeDocument::from_texts(
        base_w,
        ours_w,
        theirs_w,
        MergeCompareOptions {
            ignore_whitespace: true,
            ignore_eol: true,
        },
    );
    assert_eq!(relaxed.unresolved_count(), 0);
    assert_eq!(relaxed.output_eol, DominantEol::CrLf);
}

#[test]
fn loads_real_uu_and_ud_conflicts_directly_from_gix_stage_oids() {
    let repo = TestRepo::init();
    repo.commit_file("shared.txt", "line1\nline2\n", "base");
    repo.commit_file("mod_del.txt", "alpha\n", "add mod_del");

    repo.git_ok(&["checkout", "-b", "topic"]);
    repo.commit_file("shared.txt", "line1\ntopic2\n", "topic edit");
    std::fs::remove_file(repo.path().join("mod_del.txt")).unwrap();
    repo.commit_all("topic deletes mod_del");

    repo.git_ok(&["checkout", "main"]);
    repo.commit_file("shared.txt", "line1\nmain2\n", "main edit");
    repo.commit_file("mod_del.txt", "alpha modified\n", "main modifies mod_del");

    let runner = CliRunner::new(corallum_platform::default_platform());
    let git_dir = repo.path().join(".git");
    let outcome = merge(
        &runner,
        repo.path(),
        &git_dir,
        "topic",
        MergeOptions::default(),
    )
    .unwrap();
    assert!(!outcome.completed);

    let st = status::status(&runner, repo.path()).expect("status");
    let gix = GixRepo::discover(repo.path()).expect("gix");

    let uu = st
        .conflicted
        .iter()
        .find(|e| e.path == "shared.txt")
        .expect("UU entry");
    assert!(uu.stage1_oid.is_some());
    assert!(uu.stage2_oid.is_some());
    assert!(uu.stage3_oid.is_some());
    let doc_uu =
        MergeDocument::from_status_entry(&gix, uu, MergeCompareOptions::default()).unwrap();
    assert_eq!(doc_uu.kind, ConflictKind::Text);
    assert_eq!(doc_uu.unresolved_count(), 1);

    let ud = st
        .conflicted
        .iter()
        .find(|e| e.path == "mod_del.txt")
        .expect("UD entry");
    let doc_ud =
        MergeDocument::from_status_entry(&gix, ud, MergeCompareOptions::default()).unwrap();
    assert!(matches!(
        doc_ud.kind,
        ConflictKind::ModifyDelete {
            ours_modified: true
        }
    ));
}
