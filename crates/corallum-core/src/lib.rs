//! Corallum core engine.
//!
//! The crate is UI-agnostic and contains two complementary layers:
//!
//! * [`cli`]: a unified [`cli::CliRunner`] that executes `git.exe` with
//!   consistent UTF-8 / windowless / lock-avoidance flags, per-repository
//!   serialized write queues, cancellation, and structured command logging.
//! * [`gix_repo`]: fast read-only access to repositories via `gix`
//!   ([`gix_repo::GixRepo`]) for refs, HEAD, and paginated commit history.

pub mod advanced_ops;
pub mod blame;
pub mod cli;
pub mod diff;
pub mod external_tools;
pub mod gix_repo;
pub mod graph;
pub mod operation_state;
pub mod ops;
pub mod patch;
pub mod patch_io;
pub mod search;
pub mod status;
pub mod submodule;
pub mod tree;

pub use advanced_ops::{
    MergeOptions, OperationOutcome, ReflogEntry, ResetMode, abort_operation, checkout_ours,
    checkout_theirs, cherry_pick, continue_operation, list_reflog, mark_resolved, merge, rebase,
    reset, revert, skip_operation,
};
pub use blame::{BlameLine, FileHistoryEntry, file_blame, file_history};
pub use cli::{
    CancellationToken, CliError, CliOutput, CliRequest, CliRunner, CommandMode, CommandRecord,
    GitProgress,
};
pub use diff::{
    CommitFileChange, DiffError, DiffHunk, DiffLimits, DiffLine, DiffLineKind, DiffOptions,
    FileDiff, FileDiffStatus, LineEnding, commit_changed_files, commit_file_diff,
    parse_unified_patch, staged_file_diff, unstaged_file_diff, untracked_file_diff,
};
pub use external_tools::{
    ExternalMergeResult, ExternalToolError, has_conflict_markers, launch_external_diff,
    launch_external_merge,
};
pub use gix_repo::{
    CommitDetail, CommitSummary, DEFAULT_GIX_CACHE_CAPACITY, GixHandleCache, GixRepo, HeadInfo,
    RefBadge, RefBadgeKind, RefBadgeMap, RefInfo, RefListing, RepoError, RevwalkCursor,
    RevwalkPage, WalkScope,
};
pub use graph::{EdgeKind, GraphEdge, GraphLayoutEngine, GraphRow, LANE_COLOR_COUNT};
pub use operation_state::{RepoOperationInfo, RepoOperationState, detect_operation_state};
pub use ops::{DiscardTarget, OpsError, RemoteInfo, StashEntry};
pub use patch::{
    PatchError, PatchMode, apply_patch_bytes, build_hunk_patch, build_selected_lines_patch,
    discard_hunk, discard_lines, stage_hunk, stage_lines, unstage_hunk, unstage_lines,
    validate_partial_diff,
};
pub use patch_io::{
    ArchiveFormat, am_abort, am_continue, am_patch, apply_patch, export_archive, format_patch,
};
pub use search::{CommitSearchFilter, SearchPage, search_commits};
pub use status::{BranchStatus, StatusEntry, WorkingTreeStatus};
pub use submodule::{
    SubmoduleInfo, SubmoduleState, list_submodules, read_gitmodules, submodule_sync,
    submodule_update, write_gitmodules,
};
pub use tree::{
    BlobPreview, DEFAULT_MAX_BLOB_BYTES, TreeEntry, TreeEntryKind, list_tree_entries, read_blob,
};
