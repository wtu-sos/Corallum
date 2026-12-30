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
pub mod bisect;
pub mod blame;
pub mod cli;
pub mod diff;
pub mod external_tools;
pub mod git_flow;
pub mod gix_repo;
pub mod graph;
pub mod ipc;
pub mod lfs;
pub mod merge3;
pub mod operation_state;
pub mod ops;
pub mod patch;
pub mod patch_io;
pub mod perf_log;
pub mod rebase_todo;
pub mod remote_url;
pub mod search;
pub mod stats;
pub mod status;
pub mod submodule;
pub mod tree;

pub use advanced_ops::{
    MergeOptions, OperationOutcome, ReflogEntry, ResetMode, abort_operation, accept_delete,
    checkout_ours, checkout_theirs, cherry_pick, continue_operation, list_reflog, mark_resolved,
    merge, rebase, reset, revert, skip_operation,
};
pub use bisect::{
    BisectOutcome, bisect_bad, bisect_good, bisect_is_active, bisect_reset, bisect_skip,
    bisect_start,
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
pub use git_flow::{
    GitFlowConfig, feature_finish, feature_start, git_flow_init, hotfix_finish, hotfix_start,
    read_git_flow_config, release_finish, release_start,
};
pub use gix_repo::{
    CommitDetail, CommitSummary, DEFAULT_GIX_CACHE_CAPACITY, GixHandleCache, GixRepo, HeadInfo,
    RefBadge, RefBadgeKind, RefBadgeMap, RefInfo, RefListing, RepoError, RevwalkCursor,
    RevwalkPage, WalkScope,
};
pub use graph::{EdgeKind, GraphEdge, GraphLayoutEngine, GraphRow, LANE_COLOR_COUNT};
pub use ipc::{
    IpcDecision, IpcEditorKind, IpcRequest, IpcResponse, IpcServer, generate_token, ipc_client_send,
};
pub use lfs::{
    LfsLock, LfsStatus, detect_lfs, lfs_fetch, lfs_lock, lfs_locks, lfs_prune, lfs_pull, lfs_track,
    lfs_unlock, lfs_untrack, parse_gitattributes_lfs_patterns,
};
pub use merge3::{
    AlignedCell, AlignedRow, BlockResolution, ConflictKind, DominantEol, MAX_MERGE_BLOB_BYTES,
    MergeBlock, MergeBlockKind, MergeCompareOptions, MergeDocument, intra_line_highlights,
};
pub use operation_state::{RepoOperationInfo, RepoOperationState, detect_operation_state};
pub use ops::{
    BranchTracking, CommitSignature, DiscardTarget, OpsError, RemoteInfo, SignatureStatus,
    StashEntry, commit_signature, commit_with_options, list_branch_tracking,
    list_branch_tracking_fast, list_stashes_fast, parse_commit_signature, parse_upstream_track,
};
pub use patch::{
    PatchError, PatchMode, apply_patch_bytes, build_hunk_patch, build_selected_lines_patch,
    discard_hunk, discard_lines, stage_hunk, stage_lines, unstage_hunk, unstage_lines,
    validate_partial_diff,
};
pub use patch_io::{
    ArchiveFormat, am_abort, am_continue, am_patch, apply_patch, export_archive, format_patch,
};
pub use rebase_todo::{
    RebaseAction, RebaseTodo, RebaseTodoItem, build_editor_command, start_interactive_rebase,
};
pub use remote_url::{HostingKind, HostingRemote};
pub use search::{CommitSearchFilter, SearchPage, search_commits};
pub use stats::{ContributorStat, DEFAULT_STATS_MAX_COMMITS, RepoStats, compute_repo_stats};
pub use status::{BranchStatus, StatusEntry, WorkingTreeStatus};
pub use submodule::{
    SubmoduleInfo, SubmoduleState, list_submodules, list_submodules_from_gitmodules,
    read_gitmodules, submodule_sync, submodule_update, write_gitmodules,
};
pub use tree::{
    BlobPreview, DEFAULT_MAX_BLOB_BYTES, DEFAULT_MAX_IMAGE_BYTES, DEFAULT_MAX_SEARCH_ENTRIES,
    DEFAULT_MAX_SEARCH_RESULTS, ImageDiffPair, ImageDiffSource, ImageVersion, TreeEntry,
    TreeEntryKind, TreeSearchResult, image_dimensions_from_bytes, is_supported_image,
    list_tree_entries, load_image_diff_pair, read_blob, search_tree_entries,
};
