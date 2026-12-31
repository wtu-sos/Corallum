//! Shared per-repository entity holding cached Git data and refresh logic.
//!
//! A single [`RepoEntity`] exists per repository per process (registered in
//! [`crate::app_state::AppState`]), shared across tabs and windows. Refreshes
//! are scoped with [`RefreshScope`] and serialized so bursts coalesce and stale
//! results can never overwrite newer data. `GixRepo` handles are fetched on
//! demand from the process-wide LRU [`GixHandleCache`] so idle tabs can have
//! their object caches reclaimed cleanly.

use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::Arc;

use chrono::Utc;
use corallum_core::cli::CliRunner;
use corallum_core::gix_repo::{
    CommitSummary, GixHandleCache, HeadInfo, RefBadgeMap, RefListing, RevwalkCursor, WalkScope,
};
use corallum_core::operation_state::{RepoOperationInfo, detect_operation_state};
use corallum_core::ops::{
    BranchTracking, RemoteInfo, StashEntry, list_branch_tracking, list_stashes_fast,
};
use corallum_core::perf_log::PerfSpan;
use corallum_core::search::{CommitSearchFilter, search_commits};
use corallum_core::status::{WorkingTreeStatus, status_with_untracked_flag};
use corallum_core::submodule::{SubmoduleInfo, list_submodules, list_submodules_from_gitmodules};
use corallum_workspace::{RefreshScope, RepoBadgeSummary};
use gpui_kit::{Context, Subscription};

use crate::app_state::AppState;

/// Initial commit count fetched on open for instant first paint.
pub const GRAPH_INITIAL_PREVIEW_SIZE: usize = 200;
/// Number of commits fetched per subsequent graph page.
pub const GRAPH_PAGE_SIZE: usize = 400;
/// Automatically backfill commit history in the background up to this count
/// after the initial 200-commit preview paints; deeper history loads on scroll.
pub const GRAPH_AUTO_BACKFILL_CAP: usize = 1_200;
/// Prefetch more commits when the rendered window comes within this many rows
/// of the end of the loaded history.
pub const GRAPH_PREFETCH_THRESHOLD: usize = 60;

#[derive(Debug, Default)]
struct RefreshLaneState {
    in_flight: bool,
    pending: RefreshScope,
    generation: u64,
}

struct GraphSnapshot {
    filter_key: String,
    head: Option<HeadInfo>,
    commits: Vec<CommitSummary>,
    next_cursor: Option<RevwalkCursor>,
}

struct StatusOutcome {
    status: Option<Result<WorkingTreeStatus, String>>,
    operation: Option<Option<RepoOperationInfo>>,
}

struct MetaOutcome {
    head: Option<Result<HeadInfo, String>>,
    refs: Option<Result<RefListing, String>>,
    badges: Option<Result<RefBadgeMap, String>>,
    remotes: Option<Result<Vec<RemoteInfo>, String>>,
    branch_tracking: Option<Result<HashMap<String, BranchTracking>, String>>,
    stashes: Option<Result<Vec<StashEntry>, String>>,
    submodules: Option<Result<Vec<SubmoduleInfo>, String>>,
}

/// Branch filtering and pin state for the commit graph (Fork-style controls).
///
/// Defaults to showing only the current branch (`HEAD`), matching user
/// preference. Branch keys use `"local:<name>"` or `"remote:<name>"`.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct GraphBranchFilter {
    /// When `true`, start from all refs (minus `hidden_branches`).
    /// When `false`, start from the current branch (unless hidden) plus any
    /// branches in `extra_visible`.
    pub show_all_refs: bool,
    /// Exclusive single-branch filter (funnel icon: show only this branch).
    pub only_branch: Option<String>,
    /// Branches explicitly toggled visible (eye icon ON) while not in `show_all_refs` mode.
    pub extra_visible: HashSet<String>,
    /// Branches explicitly hidden (eye icon OFF).
    pub hidden_branches: HashSet<String>,
    /// Branches pinned to the top of the sidebar branch list (pin icon).
    pub pinned_branches: HashSet<String>,
}

impl GraphBranchFilter {
    /// Returns `true` when showing the unmodified default current branch view.
    pub fn is_default_current_branch(&self) -> bool {
        !self.show_all_refs
            && self.only_branch.is_none()
            && self.extra_visible.is_empty()
            && self.hidden_branches.is_empty()
    }

    /// Returns `true` when showing all refs without exclusions.
    pub fn is_unfiltered_all_refs(&self) -> bool {
        self.show_all_refs && self.only_branch.is_none() && self.hidden_branches.is_empty()
    }

    /// Whether `ref_key` is pinned.
    pub fn is_pinned(&self, ref_key: &str) -> bool {
        self.pinned_branches.contains(ref_key)
    }

    /// Whether `ref_key` is currently the exclusive filter branch.
    pub fn is_only(&self, ref_key: &str) -> bool {
        self.only_branch.as_deref() == Some(ref_key)
    }

    /// Whether `ref_key` is currently included in the commit graph.
    pub fn is_visible(&self, ref_key: &str, is_current: bool) -> bool {
        if let Some(only) = &self.only_branch {
            only == ref_key
        } else if self.show_all_refs {
            !self.hidden_branches.contains(ref_key)
        } else {
            (is_current && !self.hidden_branches.contains(ref_key))
                || self.extra_visible.contains(ref_key)
        }
    }

    /// Toggle pin status for `ref_key`.
    pub fn toggle_pin(&mut self, ref_key: &str) {
        if !self.pinned_branches.remove(ref_key) {
            self.pinned_branches.insert(ref_key.to_string());
        }
    }

    /// Toggle exclusive single-branch filter for `ref_key`.
    pub fn toggle_only(&mut self, ref_key: &str) {
        if self.only_branch.as_deref() == Some(ref_key) {
            self.only_branch = None;
        } else {
            self.only_branch = Some(ref_key.to_string());
        }
    }

    /// Toggle graph visibility (eye button) for `ref_key`.
    pub fn toggle_visible(&mut self, ref_key: &str, is_current: bool, head_key: Option<&str>) {
        if let Some(only) = self.only_branch.take() {
            if only == ref_key {
                self.hidden_branches.insert(ref_key.to_string());
                self.extra_visible.remove(ref_key);
            } else {
                self.show_all_refs = false;
                self.hidden_branches.remove(&only);
                self.hidden_branches.remove(ref_key);
                if let Some(hk) = head_key
                    && hk != only
                    && hk != ref_key
                {
                    self.hidden_branches.insert(hk.to_string());
                }
                self.extra_visible.insert(only);
                self.extra_visible.insert(ref_key.to_string());
            }
            return;
        }
        if self.show_all_refs || is_current {
            if !self.hidden_branches.remove(ref_key) {
                self.hidden_branches.insert(ref_key.to_string());
            }
        } else if !self.extra_visible.remove(ref_key) {
            self.extra_visible.insert(ref_key.to_string());
            self.hidden_branches.remove(ref_key);
        }
    }

    /// Reset to default current-branch-only view (preserving pinned branches).
    pub fn select_current_branch(&mut self) {
        self.show_all_refs = false;
        self.only_branch = None;
        self.extra_visible.clear();
        self.hidden_branches.clear();
    }

    /// Switch to all commits view (preserving pinned branches).
    pub fn select_all_refs(&mut self) {
        self.show_all_refs = true;
        self.only_branch = None;
        self.extra_visible.clear();
        self.hidden_branches.clear();
    }

    /// Deterministic key representing the active revwalk filter (excluding pins).
    pub fn filter_key(&self) -> String {
        let mut extra: Vec<&str> = self.extra_visible.iter().map(String::as_str).collect();
        extra.sort_unstable();
        let mut hidden: Vec<&str> = self.hidden_branches.iter().map(String::as_str).collect();
        hidden.sort_unstable();
        format!(
            "all={}|only={}|extra={}|hidden={}",
            u8::from(self.show_all_refs),
            self.only_branch.as_deref().unwrap_or(""),
            extra.join(","),
            hidden.join(",")
        )
    }

    /// Short human-readable summary of the active branch filter, if not default.
    pub fn active_summary(&self) -> Option<String> {
        if let Some(only) = &self.only_branch {
            let label = only
                .strip_prefix("local:")
                .or_else(|| only.strip_prefix("remote:"))
                .unwrap_or(only);
            return Some(format!("仅显示: {label}"));
        }
        if self.show_all_refs {
            if self.hidden_branches.is_empty() {
                return Some("全部分支".to_string());
            }
            return Some(format!("全部（已隐藏 {}）", self.hidden_branches.len()));
        }
        if !self.extra_visible.is_empty() || !self.hidden_branches.is_empty() {
            return Some(format!(
                "自定义（+{} / -{}）",
                self.extra_visible.len(),
                self.hidden_branches.len()
            ));
        }
        None
    }
}

/// Maximum number of Undo entries retained per repository in memory.
pub const MAX_UNDO_STACK: usize = 20;

/// Reversible Git action recorded before a mutating operation succeeds.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum UndoAction {
    /// Restore `HEAD` to `prev_oid` using `git reset --soft` (or `--mixed` /
    /// `--hard` only with explicit confirmation).
    RestoreHead {
        prev_oid: String,
        hard: bool,
        label: String,
    },
    /// Switch back to the branch or detached OID active before checkout.
    CheckoutBack { prev_ref: String, label: String },
    /// Unstage paths that were just staged.
    UnstagePaths { paths: Vec<String>, label: String },
    /// Re-stage paths that were just unstaged.
    StagePaths { paths: Vec<String>, label: String },
    /// Recreate a deleted local branch at its former target OID.
    RecreateBranch {
        name: String,
        oid: String,
        label: String,
    },
    /// Pop the most recent stash entry created by `stash push`.
    PopStash { label: String },
}

impl UndoAction {
    /// Short human-readable description shown in tooltips and notices.
    pub fn label(&self) -> &str {
        match self {
            Self::RestoreHead { label, .. }
            | Self::CheckoutBack { label, .. }
            | Self::UnstagePaths { label, .. }
            | Self::StagePaths { label, .. }
            | Self::RecreateBranch { label, .. }
            | Self::PopStash { label } => label,
        }
    }
}

/// Cached repository state shared by every view displaying this repository.
pub struct RepoEntity {
    /// Normalized repository root directory.
    pub root: PathBuf,
    /// Canonical lookup key (matches `AppState::registry` and `GixHandleCache`).
    pub repo_key: String,
    /// Resolved `.git` admin directory (handles linked worktrees).
    pub git_dir: PathBuf,
    /// Common `.git` directory.
    pub common_dir: PathBuf,
    /// Current `HEAD` state (loaded after first refresh).
    pub head: Option<HeadInfo>,
    /// Local branches, remote branches and tags.
    pub refs: RefListing,
    /// Reference badges aggregated by commit OID.
    pub badges: RefBadgeMap,
    /// Working tree status (porcelain v2).
    pub status: WorkingTreeStatus,
    /// Active multi-step operation (merge/rebase/cherry-pick/revert/bisect).
    pub operation: Option<RepoOperationInfo>,
    /// Stash entries (newest first).
    pub stashes: Vec<StashEntry>,
    /// Submodules in this repository.
    pub submodules: Vec<SubmoduleInfo>,
    /// Configured remotes.
    pub remotes: Vec<RemoteInfo>,
    /// Ahead / behind / gone tracking status for local branches.
    pub branch_tracking: HashMap<String, BranchTracking>,
    /// Loaded commit summaries across pages.
    pub commits: Vec<CommitSummary>,
    /// Incremental graph layout aligned 1:1 with [`commits`](Self::commits).
    pub graph: corallum_core::graph::GraphLayoutEngine,
    /// Cursor for the next commit page, if any.
    pub next_cursor: Option<RevwalkCursor>,
    /// Branch filtering and pin state for the commit graph (defaults to current branch only).
    pub graph_filter: GraphBranchFilter,
    /// Filter key that produced the currently stored `commits`.
    applied_graph_filter_key: Option<String>,
    /// Whether a "load more" graph page is in flight.
    pub graph_loading: bool,
    /// Whether any refresh lane is currently running.
    pub refreshing: bool,
    /// Independent Graph lane (`HEAD` + revwalk).
    graph_lane: RefreshLaneState,
    /// Independent Status lane (`status` + operation state).
    status_lane: RefreshLaneState,
    /// Independent Meta lane (`refs`, `badges`, `remotes`, `stashes`, `submodules`).
    meta_lane: RefreshLaneState,
    /// Whether the next `Meta` refs refresh should invalidate cached remote refs.
    pending_invalidate_refs: bool,
    /// Whether this entity currently holds a slot in the global full-refresh
    /// scheduler (released once all lanes and meta probes finish).
    holds_refresh_slot: bool,
    /// Number of detached meta probe tasks (branch tracking / submodule
    /// status) still running for the current refresh burst.
    pending_meta_probes: usize,
    /// Bumped every time a refresh or page append completes, so views can
    /// react to changes in a single comparison.
    pub revision: u64,
    /// Bumped only when working tree `status` is refreshed (`Ok`).
    pub status_revision: u64,
    /// Bumped when `head`, `refs`, `badges`, or `remotes` update.
    pub refs_revision: u64,
    /// Bumped when `stashes` or `submodules` update.
    pub meta_revision: u64,
    /// Bumped whenever `graph_filter` changes (pin / only / visible / scope).
    pub graph_filter_revision: u64,
    /// Most recent locally triggered refresh `(timestamp, scope)` used to
    /// suppress duplicate `GitMetadata` watcher events immediately after a UI
    /// write operation.
    pub last_local_refresh: Option<(std::time::Instant, RefreshScope)>,
    /// Last refresh error, if any.
    pub last_error: Option<String>,
    /// Whether the first refresh has completed at least once.
    pub loaded_once: bool,
    /// In-memory per-repository Undo stack for recent reversible Git actions.
    pub undo_stack: Vec<UndoAction>,
    _subscriptions: Vec<Subscription>,
}

impl RepoEntity {
    /// Create an entity for an already-discovered repository root.
    pub fn new(
        root: PathBuf,
        repo_key: String,
        git_dir: PathBuf,
        common_dir: PathBuf,
        _cx: &mut Context<Self>,
    ) -> Self {
        Self {
            root,
            repo_key,
            git_dir,
            common_dir,
            head: None,
            refs: RefListing::default(),
            badges: RefBadgeMap::new(),
            status: WorkingTreeStatus::default(),
            operation: None,
            stashes: Vec::new(),
            submodules: Vec::new(),
            remotes: Vec::new(),
            branch_tracking: HashMap::new(),
            commits: Vec::new(),
            graph: corallum_core::graph::GraphLayoutEngine::new(),
            next_cursor: None,
            graph_filter: GraphBranchFilter::default(),
            applied_graph_filter_key: None,
            graph_loading: false,
            refreshing: false,
            graph_lane: RefreshLaneState::default(),
            status_lane: RefreshLaneState::default(),
            meta_lane: RefreshLaneState::default(),
            pending_invalidate_refs: false,
            holds_refresh_slot: false,
            pending_meta_probes: 0,
            revision: 0,
            status_revision: 0,
            refs_revision: 0,
            meta_revision: 0,
            graph_filter_revision: 0,
            last_local_refresh: None,
            last_error: None,
            loaded_once: false,
            undo_stack: Vec::new(),
            _subscriptions: Vec::new(),
        }
    }

    /// Repository root directory.
    pub fn root_path(&self) -> &Path {
        &self.root
    }

    /// Display name (final path component).
    pub fn display_name(&self) -> String {
        self.root
            .file_name()
            .map(|name| name.to_string_lossy().into_owned())
            .unwrap_or_else(|| self.root.display().to_string())
    }

    /// Record a reversible action onto this repository's Undo stack.
    pub fn push_undo(&mut self, action: UndoAction) {
        if self.undo_stack.len() >= MAX_UNDO_STACK {
            self.undo_stack.remove(0);
        }
        self.undo_stack.push(action);
    }

    /// Peek at the most recent undoable action.
    pub fn peek_undo(&self) -> Option<&UndoAction> {
        self.undo_stack.last()
    }

    /// Pop and return the most recent undoable action.
    pub fn pop_undo(&mut self) -> Option<UndoAction> {
        self.undo_stack.pop()
    }

    /// Current `HEAD` commit OID, if resolvable.
    pub fn head_oid(&self) -> Option<&str> {
        self.head.as_ref().and_then(HeadInfo::oid)
    }

    /// Short branch label for the toolbar (branch name / detached / unborn).
    pub fn head_label(&self) -> String {
        match &self.head {
            Some(HeadInfo::Branch { name, .. }) => name.clone(),
            Some(HeadInfo::Detached { oid }) => format!("detached @ {}", &oid[..oid.len().min(7)]),
            Some(HeadInfo::Unborn { name }) => format!("{name} (无提交)"),
            None => "加载中…".to_string(),
        }
    }

    /// Compute the compact [`RepoBadgeSummary`] for Workspace panels.
    pub fn badge_summary(&self) -> RepoBadgeSummary {
        RepoBadgeSummary {
            branch: self.status.branch.branch.clone().or_else(|| {
                self.head_oid()
                    .map(|oid| oid[..oid.len().min(7)].to_string())
            }),
            dirty_count: self.status.unstaged.len() + self.status.untracked.len(),
            staged_count: self.status.staged.len(),
            ahead: self.status.branch.ahead,
            behind: self.status.branch.behind,
            stash_count: self.stashes.len(),
            in_progress: self.operation.as_ref().map(|info| info.state),
            has_conflicts: !self.status.conflicted.is_empty(),
            last_checked_at: Some(Utc::now()),
        }
    }

    /// Current branch ref key (`"local:<name>"`) when `HEAD` is on a branch.
    pub fn head_branch_key(&self) -> Option<String> {
        match &self.head {
            Some(HeadInfo::Branch { name, .. }) => Some(format!("local:{name}")),
            _ => None,
        }
    }

    /// Toggle pin state for a branch in the sidebar (no git refresh required).
    pub fn toggle_branch_pin(&mut self, ref_key: &str, cx: &mut Context<Self>) {
        self.graph_filter.toggle_pin(ref_key);
        self.graph_filter_revision = self.graph_filter_revision.wrapping_add(1);
        cx.notify();
    }

    /// Toggle exclusive single-branch filter (funnel icon) and reload the graph.
    pub fn toggle_branch_only(&mut self, ref_key: &str, cx: &mut Context<Self>) {
        self.graph_filter.toggle_only(ref_key);
        self.reload_graph_for_filter(cx);
    }

    /// Toggle branch visibility (eye icon) and reload the graph.
    pub fn toggle_branch_visible(
        &mut self,
        ref_key: &str,
        is_current: bool,
        cx: &mut Context<Self>,
    ) {
        let head_key = self.head_branch_key();
        self.graph_filter
            .toggle_visible(ref_key, is_current, head_key.as_deref());
        self.reload_graph_for_filter(cx);
    }

    /// Ensure `ref_key` is included in the commit graph filter. Returns `true`
    /// when the filter changed and a graph reload was triggered.
    pub fn ensure_branch_visible(
        &mut self,
        ref_key: &str,
        is_current: bool,
        cx: &mut Context<Self>,
    ) -> bool {
        if self.graph_filter.is_visible(ref_key, is_current) {
            return false;
        }
        if self.graph_filter.only_branch.is_some() {
            self.graph_filter.only_branch = None;
        }
        self.graph_filter.hidden_branches.remove(ref_key);
        if !self.graph_filter.show_all_refs && !is_current {
            self.graph_filter.extra_visible.insert(ref_key.to_string());
        }
        self.reload_graph_for_filter(cx);
        true
    }

    /// Reset the commit graph to show only the current branch (`HEAD`).
    pub fn show_current_branch_graph(&mut self, cx: &mut Context<Self>) {
        if self.graph_filter.is_default_current_branch() {
            return;
        }
        self.graph_filter.select_current_branch();
        self.reload_graph_for_filter(cx);
    }

    /// Switch the commit graph to show all refs (`All Commits`).
    pub fn show_all_commits_graph(&mut self, cx: &mut Context<Self>) {
        if self.graph_filter.is_unfiltered_all_refs() {
            return;
        }
        self.graph_filter.select_all_refs();
        self.reload_graph_for_filter(cx);
    }

    fn reload_graph_for_filter(&mut self, cx: &mut Context<Self>) {
        self.graph_filter_revision = self.graph_filter_revision.wrapping_add(1);
        self.applied_graph_filter_key = None;
        self.next_cursor = None;
        self.graph_lane.pending |= RefreshScope::GRAPH;
        self.start_graph_lane(cx);
        cx.notify();
    }

    fn sync_refreshing_flag(&mut self, cx: &mut Context<Self>) {
        self.refreshing =
            self.graph_lane.in_flight || self.status_lane.in_flight || self.meta_lane.in_flight;
        // Release the global full-refresh slot only once all lanes, any queued
        // lane work, and detached meta probes have finished.
        let has_pending_lane_work = !self.graph_lane.pending.is_empty()
            || !self.status_lane.pending.is_empty()
            || !self.meta_lane.pending.is_empty();
        if self.holds_refresh_slot
            && !self.refreshing
            && !has_pending_lane_work
            && self.pending_meta_probes == 0
        {
            self.holds_refresh_slot = false;
            let key = self.repo_key.clone();
            crate::refresh_scheduler::release_refresh_slot(cx, &key);
        }
    }

    fn finish_lane_update(&mut self, cx: &mut Context<Self>) {
        self.loaded_once = true;
        self.revision = self.revision.wrapping_add(1);
        let badge = self.badge_summary();
        let key = self.repo_key.clone();
        cx.global_mut::<AppState>().badge_cache.insert(key, badge);
    }

    /// Schedule a scoped refresh. Work is split across independent concurrent
    /// lanes (`Graph`, `Status`, `Meta`) so the commit graph renders without
    /// waiting for working-tree status, refs, stashes, or submodules.
    ///
    /// Full refreshes (`RefreshScope::ALL`) are routed through the global
    /// concurrency scheduler; repositories that were already loaded (e.g. the
    /// user clicked Refresh or performed a Git action) are prioritized so they
    /// start immediately.
    pub fn refresh(&mut self, scope: RefreshScope, cx: &mut Context<Self>) {
        let priority = self.loaded_once;
        self.refresh_with_priority(scope, priority, cx);
    }

    /// Schedule a full refresh prioritized as the active repository: it starts
    /// immediately and holds back other queued background full refreshes until
    /// it finishes.
    pub fn refresh_priority(&mut self, scope: RefreshScope, cx: &mut Context<Self>) {
        self.refresh_with_priority(scope, true, cx);
    }

    /// Schedule a background full refresh that respects the global
    /// concurrency limit and any active prioritized repository.
    pub fn refresh_background(&mut self, scope: RefreshScope, cx: &mut Context<Self>) {
        self.refresh_with_priority(scope, false, cx);
    }

    fn refresh_with_priority(
        &mut self,
        scope: RefreshScope,
        priority: bool,
        cx: &mut Context<Self>,
    ) {
        if scope == RefreshScope::ALL {
            let key = self.repo_key.clone();
            let decision = {
                let state = cx.global_mut::<AppState>();
                let AppState {
                    refresh_scheduler,
                    registry,
                    ..
                } = state;
                refresh_scheduler
                    .prune_dead(|k| registry.get(k).and_then(|w| w.upgrade()).is_some());
                refresh_scheduler.request_full(&key, scope, priority)
            };
            match decision {
                crate::refresh_scheduler::FullRefreshDecision::StartNow { already_active } => {
                    if !already_active {
                        self.holds_refresh_slot = true;
                    }
                    self.refresh_inner(scope, true, cx);
                }
                crate::refresh_scheduler::FullRefreshDecision::Queued => {
                    // Will be started by the scheduler via
                    // `begin_scheduled_refresh` once a slot is available.
                }
            }
            return;
        }
        self.refresh_inner(scope, true, cx);
    }

    /// Start a full refresh granted by the global scheduler.
    pub(crate) fn begin_scheduled_refresh(&mut self, scope: RefreshScope, cx: &mut Context<Self>) {
        self.holds_refresh_slot = true;
        self.refresh_inner(scope, true, cx);
    }

    /// Schedule a scoped refresh originating from the filesystem watcher (does
    /// not stamp `last_local_refresh` and bypasses the full-refresh queue).
    pub fn refresh_from_watcher(&mut self, scope: RefreshScope, cx: &mut Context<Self>) {
        self.refresh_inner(scope, false, cx);
    }

    fn refresh_inner(&mut self, scope: RefreshScope, mark_local: bool, cx: &mut Context<Self>) {
        if scope.is_empty() {
            return;
        }
        if mark_local {
            let now = std::time::Instant::now();
            let merged = match self.last_local_refresh {
                Some((prev_at, prev_scope))
                    if now.duration_since(prev_at) < std::time::Duration::from_millis(350) =>
                {
                    prev_scope | scope
                }
                _ => scope,
            };
            self.last_local_refresh = Some((now, merged));
        }

        let graph_scope = scope.intersect(RefreshScope::GRAPH);
        if !graph_scope.is_empty() {
            self.graph_lane.pending |= graph_scope;
            if !self.graph_lane.in_flight {
                self.start_graph_lane(cx);
            }
        }

        let status_scope = scope.intersect(RefreshScope::STATUS | RefreshScope::OPERATION_STATE);
        if !status_scope.is_empty() {
            self.status_lane.pending |= status_scope;
            if !self.status_lane.in_flight {
                self.start_status_lane(cx);
            }
        }

        let meta_scope =
            scope.intersect(RefreshScope::REFS | RefreshScope::STASH | RefreshScope::SUBMODULES);
        if !meta_scope.is_empty() {
            if meta_scope.contains(RefreshScope::REFS) {
                self.pending_invalidate_refs = true;
            }
            self.meta_lane.pending |= meta_scope;
            if !self.meta_lane.in_flight {
                self.start_meta_lane(cx);
            }
        }
    }

    fn start_graph_lane(&mut self, cx: &mut Context<Self>) {
        let scope = self.graph_lane.pending;
        if scope.is_empty() {
            return;
        }
        self.graph_lane.pending = RefreshScope::NONE;
        self.graph_lane.in_flight = true;
        self.graph_lane.generation = self.graph_lane.generation.wrapping_add(1);
        self.sync_refreshing_flag(cx);
        let generation = self.graph_lane.generation;
        let gix_cache = AppState::gix_cache(cx);
        let root = self.root.clone();
        let repo_key = self.repo_key.clone();
        let slot_key = self.repo_key.clone();
        let graph_filter = self.graph_filter.clone();

        cx.spawn(async move |this, cx| {
            let result = cx
                .background_executor()
                .spawn(
                    async move { compute_graph_refresh(root, repo_key, graph_filter, gix_cache) },
                )
                .await;
            let updated = this.update(cx, |this, cx| {
                this.graph_lane.in_flight = false;
                if this.graph_lane.generation == generation {
                    this.graph_loading = false;
                    match result {
                        Ok(snapshot) => {
                            if let Some(head) = snapshot.head
                                && this.head.as_ref() != Some(&head)
                            {
                                this.head = Some(head);
                                this.refs_revision = this.refs_revision.wrapping_add(1);
                            }
                            let current_filter_key = this.graph_filter.filter_key();
                            if snapshot.filter_key == current_filter_key {
                                let same_filter = this.applied_graph_filter_key.as_deref()
                                    == Some(snapshot.filter_key.as_str());
                                let unchanged = same_filter
                                    && this.commits.len() >= snapshot.commits.len()
                                    && (snapshot.next_cursor.is_some()
                                        || this.commits.len() == snapshot.commits.len())
                                    && this
                                        .commits
                                        .iter()
                                        .zip(snapshot.commits.iter())
                                        .all(|(existing, fresh)| existing.id == fresh.id);
                                if !unchanged {
                                    let mut layout_span = PerfSpan::start_threshold(
                                        "ui",
                                        "graph_layout.push_batch",
                                        2.0,
                                    );
                                    let mut engine = corallum_core::graph::GraphLayoutEngine::new();
                                    engine.push_batch(&snapshot.commits);
                                    layout_span
                                        .set_detail(format!("commits={}", snapshot.commits.len()));
                                    this.commits = snapshot.commits;
                                    this.graph = engine;
                                    this.next_cursor = snapshot.next_cursor;
                                    this.applied_graph_filter_key = Some(snapshot.filter_key);
                                }
                            }
                        }
                        Err(err) => {
                            this.last_error = Some(format!("graph: {err}"));
                        }
                    }
                    this.finish_lane_update(cx);
                }
                this.sync_refreshing_flag(cx);
                if !this.graph_lane.pending.is_empty() {
                    this.start_graph_lane(cx);
                } else {
                    this.maybe_schedule_graph_backfill(cx);
                }
                cx.notify();
            });
            if updated.is_err() {
                // Entity dropped mid-refresh: release its scheduler slot.
                cx.update(|cx| crate::refresh_scheduler::abort_refresh_slot(cx, &slot_key));
            }
        })
        .detach();
    }

    fn start_status_lane(&mut self, cx: &mut Context<Self>) {
        let scope = self.status_lane.pending;
        if scope.is_empty() {
            return;
        }
        self.status_lane.pending = RefreshScope::NONE;
        self.status_lane.in_flight = true;
        self.status_lane.generation = self.status_lane.generation.wrapping_add(1);
        self.sync_refreshing_flag(cx);
        let generation = self.status_lane.generation;
        let slot_key = self.repo_key.clone();
        let runner = AppState::runner(cx);
        let root = self.root.clone();
        let git_dir = self.git_dir.clone();
        let untracked_flag = AppState::get(cx)
            .config
            .config()
            .status_untracked_mode
            .git_flag();

        cx.spawn(async move |this, cx| {
            let outcome = cx
                .background_executor()
                .spawn(async move {
                    compute_status_refresh(scope, root, git_dir, untracked_flag, runner)
                })
                .await;
            let updated = this.update(cx, |this, cx| {
                this.status_lane.in_flight = false;
                if this.status_lane.generation == generation {
                    let mut error: Option<String> = None;
                    if let Some(result) = outcome.status {
                        match result {
                            Ok(value) => {
                                this.status = value;
                                this.status_revision = this.status_revision.wrapping_add(1);
                            }
                            Err(err) => error = Some(format!("status: {err}")),
                        }
                    }
                    if let Some(op) = outcome.operation {
                        this.operation = op;
                    }
                    if scope.contains(RefreshScope::STATUS) {
                        this.last_error = error;
                    } else if let Some(err) = error {
                        this.last_error = Some(err);
                    }
                    this.finish_lane_update(cx);
                }
                this.sync_refreshing_flag(cx);
                if !this.status_lane.pending.is_empty() {
                    this.start_status_lane(cx);
                }
                cx.notify();
            });
            if updated.is_err() {
                cx.update(|cx| crate::refresh_scheduler::abort_refresh_slot(cx, &slot_key));
            }
        })
        .detach();
    }

    fn start_meta_lane(&mut self, cx: &mut Context<Self>) {
        let scope = self.meta_lane.pending;
        if scope.is_empty() {
            return;
        }
        let invalidate_refs = self.pending_invalidate_refs;
        self.pending_invalidate_refs = false;
        self.meta_lane.pending = RefreshScope::NONE;
        self.meta_lane.in_flight = true;
        self.meta_lane.generation = self.meta_lane.generation.wrapping_add(1);
        self.sync_refreshing_flag(cx);
        let generation = self.meta_lane.generation;
        let slot_key = self.repo_key.clone();
        let gix_cache = AppState::gix_cache(cx);
        let runner = AppState::runner(cx);
        let root = self.root.clone();
        let repo_key = self.repo_key.clone();
        let common_dir = self.common_dir.clone();

        // Spawn slow CLI metadata probes (`for-each-ref` tracking and `git submodule status`)
        // independently so they never block in-process `gix` refs/HEAD/badges rendering.
        if scope.contains(RefreshScope::REFS) {
            self.pending_meta_probes += 1;
            let runner_trk = runner.clone();
            let root_trk = root.clone();
            let key_trk = repo_key.clone();
            let gix_trk = gix_cache.clone();
            let probe_key = slot_key.clone();
            cx.spawn(async move |this, cx| {
                let repo_label = root_trk
                    .file_name()
                    .map(|n| n.to_string_lossy().into_owned())
                    .unwrap_or_else(|| root_trk.display().to_string());
                let res = cx
                    .background_executor()
                    .spawn(async move {
                        let _trk_span = PerfSpan::start_threshold(
                            "refresh",
                            format!("branch_tracking({repo_label})"),
                            5.0,
                        );
                        if let Ok(gix) = gix_trk.get_or_open(&key_trk, &root_trk) {
                            if let Some(fast) = corallum_core::list_branch_tracking_fast(&gix) {
                                return Ok(fast);
                            }
                            let fresh = list_branch_tracking(&runner_trk, &root_trk)
                                .map_err(|err| err.to_string())?;
                            gix.record_branch_tracking_cache(&fresh);
                            return Ok(fresh);
                        }
                        list_branch_tracking(&runner_trk, &root_trk).map_err(|err| err.to_string())
                    })
                    .await;
                let updated = this.update(cx, |this, cx| {
                    if this.pending_meta_probes > 0 {
                        this.pending_meta_probes -= 1;
                    }
                    if this.meta_lane.generation == generation
                        && let Ok(value) = res
                    {
                        this.branch_tracking = value;
                        this.refs_revision = this.refs_revision.wrapping_add(1);
                        this.finish_lane_update(cx);
                    }
                    this.sync_refreshing_flag(cx);
                });
                if updated.is_err() {
                    cx.update(|cx| crate::refresh_scheduler::abort_refresh_slot(cx, &probe_key));
                }
            })
            .detach();
        }
        if scope.contains(RefreshScope::SUBMODULES) {
            if !root.join(".gitmodules").is_file() {
                if !self.submodules.is_empty() {
                    self.submodules.clear();
                    self.meta_revision = self.meta_revision.wrapping_add(1);
                }
            } else {
                // Immediately populate names/paths/URLs from `.gitmodules` (~0ms)
                // while the slow `git submodule status --recursive` runs in background.
                if self.submodules.is_empty() {
                    let preview = list_submodules_from_gitmodules(&root);
                    if !preview.is_empty() {
                        self.submodules = preview;
                        self.meta_revision = self.meta_revision.wrapping_add(1);
                    }
                }
                self.pending_meta_probes += 1;
                let runner_sub = runner.clone();
                let root_sub = root.clone();
                let probe_key = slot_key.clone();
                cx.spawn(async move |this, cx| {
                    let repo_label = root_sub
                        .file_name()
                        .map(|n| n.to_string_lossy().into_owned())
                        .unwrap_or_else(|| root_sub.display().to_string());
                    let res = cx
                        .background_executor()
                        .spawn(async move {
                            let _s = PerfSpan::start_threshold(
                                "refresh",
                                format!("list_submodules({repo_label})"),
                                2.0,
                            );
                            list_submodules(&runner_sub, &root_sub).map_err(|err| err.to_string())
                        })
                        .await;
                    let updated = this.update(cx, |this, cx| {
                        if this.pending_meta_probes > 0 {
                            this.pending_meta_probes -= 1;
                        }
                        if this.meta_lane.generation == generation
                            && let Ok(value) = res
                        {
                            this.submodules = value;
                            this.meta_revision = this.meta_revision.wrapping_add(1);
                            this.finish_lane_update(cx);
                        }
                        this.sync_refreshing_flag(cx);
                    });
                    if updated.is_err() {
                        cx.update(|cx| {
                            crate::refresh_scheduler::abort_refresh_slot(cx, &probe_key)
                        });
                    }
                })
                .detach();
            }
        }

        let meta_slot_key = slot_key;
        cx.spawn(async move |this, cx| {
            let outcome = cx
                .background_executor()
                .spawn(async move {
                    compute_meta_refresh(
                        scope,
                        invalidate_refs,
                        root,
                        repo_key,
                        common_dir,
                        gix_cache,
                    )
                })
                .await;
            let updated = this.update(cx, |this, cx| {
                this.meta_lane.in_flight = false;
                if this.meta_lane.generation == generation {
                    let mut errors = Vec::new();
                    let mut refs_changed = false;
                    let mut meta_changed = false;
                    if let Some(result) = outcome.head {
                        match result {
                            Ok(value) => {
                                if this.head.as_ref() != Some(&value) {
                                    this.head = Some(value);
                                    refs_changed = true;
                                }
                            }
                            Err(err) => errors.push(format!("head: {err}")),
                        }
                    }
                    if let Some(result) = outcome.refs {
                        match result {
                            Ok(value) => {
                                this.refs = value;
                                refs_changed = true;
                            }
                            Err(err) => errors.push(format!("refs: {err}")),
                        }
                    }
                    if let Some(result) = outcome.badges {
                        match result {
                            Ok(value) => {
                                this.badges = value;
                                refs_changed = true;
                            }
                            Err(err) => errors.push(format!("badges: {err}")),
                        }
                    }
                    if let Some(result) = outcome.remotes {
                        match result {
                            Ok(value) => {
                                this.remotes = value;
                                refs_changed = true;
                            }
                            Err(err) => errors.push(format!("remotes: {err}")),
                        }
                    }
                    if let Some(result) = outcome.branch_tracking {
                        match result {
                            Ok(value) => {
                                this.branch_tracking = value;
                                refs_changed = true;
                            }
                            Err(err) => errors.push(format!("tracking: {err}")),
                        }
                    }
                    if let Some(result) = outcome.stashes {
                        match result {
                            Ok(value) => {
                                this.stashes = value;
                                meta_changed = true;
                            }
                            Err(err) => errors.push(format!("stashes: {err}")),
                        }
                    }
                    if let Some(result) = outcome.submodules {
                        match result {
                            Ok(value) => {
                                this.submodules = value;
                                meta_changed = true;
                            }
                            Err(err) => errors.push(format!("submodules: {err}")),
                        }
                    }
                    let was_loaded = this.loaded_once;
                    if refs_changed {
                        this.refs_revision = this.refs_revision.wrapping_add(1);
                    }
                    if meta_changed {
                        this.meta_revision = this.meta_revision.wrapping_add(1);
                    }
                    if !errors.is_empty() {
                        this.last_error = Some(errors.join("; "));
                    }
                    this.finish_lane_update(cx);
                    if refs_changed && was_loaded {
                        let repo_path = this.root.display().to_string();
                        let branch = this.status.branch.branch.clone().unwrap_or_default();
                        crate::plugin_bridge::dispatch_event(
                            corallum_plugin::PluginEventKind::RefsChanged,
                            repo_path,
                            branch,
                            String::new(),
                            String::new(),
                            None,
                            cx,
                        );
                    }
                }
                this.sync_refreshing_flag(cx);
                if !this.meta_lane.pending.is_empty() {
                    this.start_meta_lane(cx);
                }
                cx.notify();
            });
            if updated.is_err() {
                cx.update(|cx| crate::refresh_scheduler::abort_refresh_slot(cx, &meta_slot_key));
            }
        })
        .detach();
    }

    /// Append the next page of commits to the graph (called when the commit
    /// graph scrolls close to the bottom).
    pub fn load_more_commits(&mut self, cx: &mut Context<Self>) {
        self.load_more_commits_inner(cx, false);
    }

    /// Gently backfill commits up to [`GRAPH_AUTO_BACKFILL_CAP`] after the
    /// initial 200-commit preview renders so opening huge repos stays instant.
    fn maybe_schedule_graph_backfill(&mut self, cx: &mut Context<Self>) {
        if self.graph_loading
            || self.graph_lane.in_flight
            || self.next_cursor.is_none()
            || self.commits.len() >= GRAPH_AUTO_BACKFILL_CAP
        {
            return;
        }
        self.load_more_commits_inner(cx, true);
    }

    fn load_more_commits_inner(&mut self, cx: &mut Context<Self>, auto_backfill: bool) {
        if self.graph_loading || self.graph_lane.in_flight {
            return;
        }
        let Some(cursor) = self.next_cursor.clone() else {
            return;
        };
        self.graph_loading = true;
        let gix_cache = AppState::gix_cache(cx);
        let repo_key = self.repo_key.clone();
        let root = self.root.clone();
        let generation = self.graph_lane.generation;
        cx.spawn(async move |this, cx| {
            if auto_backfill {
                cx.background_executor()
                    .timer(std::time::Duration::from_millis(80))
                    .await;
            }
            let result = cx
                .background_executor()
                .spawn(async move {
                    let gix = gix_cache
                        .get_or_open(&repo_key, &root)
                        .map_err(|err| err.to_string())?;
                    gix.revwalk_page_for_tips(&[], Some(&cursor), GRAPH_PAGE_SIZE)
                        .map_err(|err| err.to_string())
                })
                .await;
            let _ = this.update(cx, |this, cx| {
                if this.graph_lane.generation == generation {
                    match result {
                        Ok(page) => {
                            this.graph.push_batch(&page.commits);
                            this.commits.extend(page.commits);
                            this.next_cursor = page.next_cursor;
                            this.revision = this.revision.wrapping_add(1);
                        }
                        Err(err) => {
                            this.last_error = Some(format!("加载提交历史失败：{err}"));
                        }
                    }
                }
                this.graph_loading = false;
                if auto_backfill {
                    this.maybe_schedule_graph_backfill(cx);
                }
                cx.notify();
            });
        })
        .detach();
    }

    /// Run a filtered commit search off the UI thread without mutating the
    /// cached unfiltered revwalk.
    pub fn run_search(
        &self,
        filter: CommitSearchFilter,
        skip: usize,
        limit: usize,
        cx: &Context<Self>,
    ) -> gpui_kit::Task<Result<corallum_core::search::SearchPage, String>> {
        let runner = AppState::runner(cx);
        let root = self.root.clone();
        cx.background_executor().spawn(async move {
            search_commits(&runner, &root, &filter, skip, limit, None)
                .map_err(|err| err.to_string())
        })
    }
}

fn resolve_filtered_tips(
    filter: &GraphBranchFilter,
    head: Option<&HeadInfo>,
    refs: &RefListing,
) -> Vec<String> {
    let head_key = head.and_then(|h| match h {
        HeadInfo::Branch { name, .. } => Some(format!("local:{name}")),
        _ => None,
    });
    let head_oid = head.and_then(HeadInfo::oid);
    let mut tips = Vec::new();

    if let Some(only) = &filter.only_branch {
        if let Some(name) = only.strip_prefix("local:") {
            if let Some(oid) = refs
                .local_branches
                .iter()
                .find(|r| r.name == name)
                .and_then(|r| r.target_oid.as_ref())
            {
                tips.push(oid.clone());
            }
        } else if let Some(name) = only.strip_prefix("remote:")
            && let Some(oid) = refs
                .remote_branches
                .iter()
                .find(|r| r.name == name)
                .and_then(|r| r.target_oid.as_ref())
        {
            tips.push(oid.clone());
        }
        return tips;
    }

    if filter.show_all_refs {
        for r in &refs.local_branches {
            let key = format!("local:{}", r.name);
            if !filter.hidden_branches.contains(&key)
                && let Some(oid) = &r.target_oid
            {
                tips.push(oid.clone());
            }
        }
        for r in &refs.remote_branches {
            let key = format!("remote:{}", r.name);
            if !filter.hidden_branches.contains(&key)
                && let Some(oid) = &r.target_oid
            {
                tips.push(oid.clone());
            }
        }
        for t in &refs.tags {
            if let Some(oid) = &t.target_oid {
                tips.push(oid.clone());
            }
        }
        let head_hidden = head_key
            .as_deref()
            .is_some_and(|k| filter.hidden_branches.contains(k));
        if !head_hidden && let Some(oid) = head_oid {
            tips.push(oid.to_string());
        }
        return tips;
    }

    // Default current-branch mode (+ extra_visible - hidden_branches).
    let head_hidden = head_key
        .as_deref()
        .is_some_and(|k| filter.hidden_branches.contains(k));
    if !head_hidden && let Some(oid) = head_oid {
        tips.push(oid.to_string());
    }
    for key in &filter.extra_visible {
        if filter.hidden_branches.contains(key) {
            continue;
        }
        if let Some(name) = key.strip_prefix("local:") {
            if let Some(oid) = refs
                .local_branches
                .iter()
                .find(|r| r.name == name)
                .and_then(|r| r.target_oid.as_ref())
            {
                tips.push(oid.clone());
            }
        } else if let Some(name) = key.strip_prefix("remote:")
            && let Some(oid) = refs
                .remote_branches
                .iter()
                .find(|r| r.name == name)
                .and_then(|r| r.target_oid.as_ref())
        {
            tips.push(oid.clone());
        }
    }
    tips
}

fn resolve_ref_key_oid(gix: &corallum_core::GixRepo, key: &str) -> Option<String> {
    let full = if let Some(name) = key.strip_prefix("local:") {
        format!("refs/heads/{name}")
    } else {
        let name = key.strip_prefix("remote:")?;
        format!("refs/remotes/{name}")
    };
    gix.resolve_ref_oid(&full).ok().flatten()
}

fn compute_graph_refresh(
    root: PathBuf,
    repo_key: String,
    graph_filter: GraphBranchFilter,
    gix_cache: Arc<GixHandleCache>,
) -> Result<GraphSnapshot, String> {
    let repo_label = root
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_else(|| root.display().to_string());
    let filter_key = graph_filter.filter_key();
    let mut graph_span = PerfSpan::start("refresh", format!("revwalk({repo_label})"));

    let gix = gix_cache
        .get_or_open(&repo_key, &root)
        .map_err(|err| err.to_string())?;
    let head = gix.head_info().ok();

    let page = if graph_filter.is_default_current_branch() {
        gix.revwalk_page_scoped(WalkScope::HeadOnly, None, GRAPH_INITIAL_PREVIEW_SIZE)
    } else if graph_filter.is_unfiltered_all_refs() {
        gix.revwalk_page_scoped(WalkScope::AllRefs, None, GRAPH_INITIAL_PREVIEW_SIZE)
    } else if graph_filter.show_all_refs {
        match gix.list_refs() {
            Ok(refs) => {
                let tips = resolve_filtered_tips(&graph_filter, head.as_ref(), &refs);
                gix.revwalk_page_for_tips(&tips, None, GRAPH_INITIAL_PREVIEW_SIZE)
            }
            Err(err) => Err(err),
        }
    } else {
        let mut tips = Vec::new();
        if let Some(only) = &graph_filter.only_branch {
            if let Some(oid) = resolve_ref_key_oid(&gix, only) {
                tips.push(oid);
            }
        } else {
            let head_key = head.as_ref().and_then(|h| match h {
                HeadInfo::Branch { name, .. } => Some(format!("local:{name}")),
                _ => None,
            });
            let head_hidden = head_key
                .as_deref()
                .is_some_and(|k| graph_filter.hidden_branches.contains(k));
            if !head_hidden && let Some(oid) = head.as_ref().and_then(HeadInfo::oid) {
                tips.push(oid.to_string());
            }
            for key in &graph_filter.extra_visible {
                if !graph_filter.hidden_branches.contains(key)
                    && let Some(oid) = resolve_ref_key_oid(&gix, key)
                {
                    tips.push(oid);
                }
            }
        }
        gix.revwalk_page_for_tips(&tips, None, GRAPH_INITIAL_PREVIEW_SIZE)
    }
    .map_err(|err| err.to_string())?;

    graph_span.set_detail(format!(
        "commits={} has_more={} filter={filter_key}",
        page.commits.len(),
        page.next_cursor.is_some()
    ));
    Ok(GraphSnapshot {
        filter_key,
        head,
        commits: page.commits,
        next_cursor: page.next_cursor,
    })
}

fn compute_status_refresh(
    scope: RefreshScope,
    root: PathBuf,
    git_dir: PathBuf,
    untracked_flag: &'static str,
    runner: Arc<CliRunner>,
) -> StatusOutcome {
    let repo_label = root
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_else(|| root.display().to_string());
    let mut outcome = StatusOutcome {
        status: None,
        operation: None,
    };
    if scope.contains(RefreshScope::STATUS) {
        let mut s = PerfSpan::start("refresh", format!("status({repo_label})"));
        let res = status_with_untracked_flag(&runner, &root, untracked_flag)
            .map_err(|err| err.to_string());
        if let Ok(ref st) = res {
            s.set_detail(format!(
                "mode={untracked_flag} changes={}",
                st.total_changes()
            ));
        }
        outcome.status = Some(res);
    }
    if scope.contains(RefreshScope::OPERATION_STATE) || scope.contains(RefreshScope::STATUS) {
        let _s =
            PerfSpan::start_threshold("refresh", format!("operation_state({repo_label})"), 5.0);
        outcome.operation = Some(detect_operation_state(&git_dir));
    }
    outcome
}

fn compute_meta_refresh(
    scope: RefreshScope,
    invalidate_refs: bool,
    root: PathBuf,
    repo_key: String,
    common_dir: PathBuf,
    gix_cache: Arc<GixHandleCache>,
) -> MetaOutcome {
    let repo_label = root
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_else(|| root.display().to_string());
    let _total = PerfSpan::start("refresh", format!("meta_lane({repo_label})"));
    let mut outcome = MetaOutcome {
        head: None,
        refs: None,
        badges: None,
        remotes: None,
        branch_tracking: None,
        stashes: None,
        submodules: None,
    };

    if scope.contains(RefreshScope::REFS) {
        match gix_cache.get_or_open(&repo_key, &root) {
            Ok(gix) => {
                if invalidate_refs {
                    gix.invalidate_refs_cache();
                }
                let head_span =
                    PerfSpan::start_threshold("refresh", format!("head_info({repo_label})"), 5.0);
                let head_res = gix.head_info();
                drop(head_span);

                let mut refs_span = PerfSpan::start("refresh", format!("list_refs({repo_label})"));
                let refs_res = gix.list_refs();
                if let Ok(ref listing) = refs_res {
                    refs_span.set_detail(format!(
                        "local={} remote={} tags={}",
                        listing.local_branches.len(),
                        listing.remote_branches.len(),
                        listing.tags.len()
                    ));
                }
                drop(refs_span);

                let mut badge_span = PerfSpan::start_threshold(
                    "refresh",
                    format!("ref_badge_map({repo_label})"),
                    5.0,
                );
                let badges_res = match (&refs_res, &head_res) {
                    (Ok(listing), Ok(head)) => {
                        let map = corallum_core::GixRepo::ref_badge_map_from(listing, head);
                        badge_span.set_detail(format!("commits_with_badges={}", map.len()));
                        Ok(map)
                    }
                    (Err(err), _) | (_, Err(err)) => Err(err.to_string()),
                };
                drop(badge_span);

                let _rem_span = PerfSpan::start_threshold(
                    "refresh",
                    format!("list_remotes({repo_label})"),
                    2.0,
                );
                outcome.remotes = Some(gix.list_remotes().map_err(|err| err.to_string()));
                outcome.head = Some(head_res.map_err(|err| err.to_string()));
                outcome.refs = Some(refs_res.map_err(|err| err.to_string()));
                outcome.badges = Some(badges_res);
            }
            Err(err) => {
                outcome.head = Some(Err(err.to_string()));
            }
        }
    }
    if scope.contains(RefreshScope::STASH) {
        let _s = PerfSpan::start_threshold("refresh", format!("list_stashes({repo_label})"), 2.0);
        outcome.stashes = Some(list_stashes_fast(&common_dir).map_err(|err| err.to_string()));
    }
    outcome
}

#[cfg(test)]
mod tests {
    use super::*;
    use corallum_core::gix_repo::RefInfo;

    fn sample_refs() -> (HeadInfo, RefListing) {
        let head = HeadInfo::Branch {
            name: "main".to_string(),
            oid: "aaa".to_string(),
        };
        let refs = RefListing {
            local_branches: vec![
                RefInfo {
                    name: "main".to_string(),
                    target_oid: Some("aaa".to_string()),
                },
                RefInfo {
                    name: "feat".to_string(),
                    target_oid: Some("bbb".to_string()),
                },
                RefInfo {
                    name: "other".to_string(),
                    target_oid: Some("ccc".to_string()),
                },
            ],
            remote_branches: vec![RefInfo {
                name: "origin/main".to_string(),
                target_oid: Some("ddd".to_string()),
            }],
            tags: vec![RefInfo {
                name: "v1".to_string(),
                target_oid: Some("eee".to_string()),
            }],
        };
        (head, refs)
    }

    #[test]
    fn default_filter_shows_only_current_branch() {
        let filter = GraphBranchFilter::default();
        assert!(filter.is_default_current_branch());
        assert!(filter.is_visible("local:main", true));
        assert!(!filter.is_visible("local:feat", false));
        assert!(!filter.is_visible("remote:origin/main", false));

        let (head, refs) = sample_refs();
        let tips = resolve_filtered_tips(&filter, Some(&head), &refs);
        assert_eq!(tips, vec!["aaa".to_string()]);
    }

    #[test]
    fn only_and_eye_buttons_transition_cleanly() {
        let (head, refs) = sample_refs();
        let mut filter = GraphBranchFilter::default();

        // Funnel button on feat shows only feat.
        filter.toggle_only("local:feat");
        assert!(filter.is_only("local:feat"));
        assert!(filter.is_visible("local:feat", false));
        assert!(!filter.is_visible("local:main", true));
        assert_eq!(
            resolve_filtered_tips(&filter, Some(&head), &refs),
            vec!["bbb".to_string()]
        );

        // Clicking eye on another branch while in "only" mode shows {feat, other}.
        filter.toggle_visible("local:other", false, Some("local:main"));
        assert!(filter.only_branch.is_none());
        assert!(!filter.is_visible("local:main", true));
        assert!(filter.is_visible("local:feat", false));
        assert!(filter.is_visible("local:other", false));
        let mut tips = resolve_filtered_tips(&filter, Some(&head), &refs);
        tips.sort();
        assert_eq!(tips, vec!["bbb".to_string(), "ccc".to_string()]);

        // All commits mode shows all refs minus hidden ones.
        filter.select_all_refs();
        assert!(filter.is_unfiltered_all_refs());
        filter.toggle_visible("local:feat", false, Some("local:main"));
        assert!(!filter.is_visible("local:feat", false));
        let tips = resolve_filtered_tips(&filter, Some(&head), &refs);
        assert!(!tips.contains(&"bbb".to_string()));
        assert!(tips.contains(&"aaa".to_string()));
        assert!(tips.contains(&"ddd".to_string()));
        assert!(tips.contains(&"eee".to_string()));

        // Pinning is preserved when switching back to current branch.
        filter.toggle_pin("local:feat");
        filter.select_current_branch();
        assert!(filter.is_default_current_branch());
        assert!(filter.is_pinned("local:feat"));
    }
}
