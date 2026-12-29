//! SimpleGit core engine.
//!
//! The crate is UI-agnostic and contains two complementary layers:
//!
//! * [`cli`]: a unified [`cli::CliRunner`] that executes `git.exe` with
//!   consistent UTF-8 / windowless / lock-avoidance flags, per-repository
//!   serialized write queues, cancellation, and structured command logging.
//! * [`gix_repo`]: fast read-only access to repositories via `gix`
//!   ([`gix_repo::GixRepo`]) for refs, HEAD, and paginated commit history.

pub mod cli;
pub mod diff;
pub mod gix_repo;
pub mod graph;
pub mod ops;
pub mod status;

pub use cli::{
    CancellationToken, CliError, CliOutput, CliRequest, CliRunner, CommandMode, CommandRecord,
    GitProgress,
};
pub use diff::{
    CommitFileChange, DiffError, DiffHunk, DiffLimits, DiffLine, DiffLineKind, DiffOptions,
    FileDiff, FileDiffStatus, LineEnding, commit_changed_files, commit_file_diff,
    parse_unified_patch, staged_file_diff, unstaged_file_diff, untracked_file_diff,
};
pub use gix_repo::{
    CommitDetail, CommitSummary, GixRepo, HeadInfo, RefBadge, RefBadgeKind, RefBadgeMap, RefInfo,
    RefListing, RepoError, RevwalkCursor, RevwalkPage, WalkScope,
};
pub use graph::{EdgeKind, GraphEdge, GraphLayoutEngine, GraphRow, LANE_COLOR_COUNT};
pub use ops::{DiscardTarget, OpsError, RemoteInfo, StashEntry};
pub use status::{BranchStatus, StatusEntry, WorkingTreeStatus};
