//! Shared per-repository entity holding cached Git data and refresh logic.
//!
//! A single [`RepoEntity`] exists per repository per process (registered in
//! [`crate::app_state::AppState`]), shared across tabs and windows. Refreshes
//! are scoped with [`RefreshScope`] and serialized so bursts coalesce and stale
//! results can never overwrite newer data. `GixRepo` handles are fetched on
//! demand from the process-wide LRU [`GixHandleCache`] so idle tabs can have
//! their object caches reclaimed cleanly.

use std::path::{Path, PathBuf};
use std::sync::Arc;

use chrono::Utc;
use corallum_core::cli::CliRunner;
use corallum_core::gix_repo::{
    CommitSummary, GixHandleCache, HeadInfo, RefBadgeMap, RefListing, RevwalkCursor, WalkScope,
};
use corallum_core::operation_state::{RepoOperationInfo, detect_operation_state};
use corallum_core::ops::{RemoteInfo, StashEntry, list_remotes, list_stashes};
use corallum_core::search::{CommitSearchFilter, search_commits};
use corallum_core::status::{WorkingTreeStatus, status};
use corallum_core::submodule::{SubmoduleInfo, list_submodules};
use corallum_workspace::{RefreshScope, RepoBadgeSummary};
use gpui_kit::{Context, Subscription};

use crate::app_state::AppState;

/// Number of commits fetched per graph page.
pub const GRAPH_PAGE_SIZE: usize = 400;
/// Prefetch more commits when the rendered window comes within this many rows
/// of the end of the loaded history.
pub const GRAPH_PREFETCH_THRESHOLD: usize = 60;

struct RefreshOutcome {
    scope: RefreshScope,
    status: Option<Result<WorkingTreeStatus, String>>,
    head: Option<Result<HeadInfo, String>>,
    refs: Option<Result<RefListing, String>>,
    badges: Option<Result<RefBadgeMap, String>>,
    remotes: Option<Result<Vec<RemoteInfo>, String>>,
    stashes: Option<Result<Vec<StashEntry>, String>>,
    operation: Option<Option<RepoOperationInfo>>,
    submodules: Option<Result<Vec<SubmoduleInfo>, String>>,
    graph: Option<Result<GraphSnapshot, String>>,
}

struct GraphSnapshot {
    commits: Vec<CommitSummary>,
    next_cursor: Option<RevwalkCursor>,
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
    /// Loaded commit summaries across pages.
    pub commits: Vec<CommitSummary>,
    /// Incremental graph layout aligned 1:1 with [`commits`](Self::commits).
    pub graph: corallum_core::graph::GraphLayoutEngine,
    /// Cursor for the next commit page, if any.
    pub next_cursor: Option<RevwalkCursor>,
    /// Whether a "load more" graph page is in flight.
    pub graph_loading: bool,
    /// Whether a scoped refresh is currently running.
    pub refreshing: bool,
    /// Scope queued while a refresh is running.
    pending_scope: RefreshScope,
    /// Bumped every time a refresh or page append completes, so views can
    /// react to changes in a single comparison.
    pub revision: u64,
    /// Bumped only when working tree `status` is refreshed (`Ok`).
    pub status_revision: u64,
    /// Most recent locally triggered refresh `(timestamp, scope)` used to
    /// suppress duplicate `GitMetadata` watcher events immediately after a UI
    /// write operation.
    pub last_local_refresh: Option<(std::time::Instant, RefreshScope)>,
    /// Monotonic generation used to discard stale async results.
    generation: u64,
    /// Last refresh error, if any.
    pub last_error: Option<String>,
    /// Whether the first refresh has completed at least once.
    pub loaded_once: bool,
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
            commits: Vec::new(),
            graph: corallum_core::graph::GraphLayoutEngine::new(),
            next_cursor: None,
            graph_loading: false,
            refreshing: false,
            pending_scope: RefreshScope::NONE,
            revision: 0,
            status_revision: 0,
            last_local_refresh: None,
            generation: 0,
            last_error: None,
            loaded_once: false,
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

    /// Schedule a scoped refresh. Multiple calls while a refresh is running are
    /// merged into a single follow-up pass.
    pub fn refresh(&mut self, scope: RefreshScope, cx: &mut Context<Self>) {
        self.refresh_inner(scope, true, cx);
    }

    /// Schedule a scoped refresh originating from the filesystem watcher (does
    /// not stamp `last_local_refresh`).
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
        self.pending_scope |= scope;
        if !self.refreshing {
            self.start_refresh(cx);
        }
    }

    fn start_refresh(&mut self, cx: &mut Context<Self>) {
        let scope = self.pending_scope;
        if scope.is_empty() {
            return;
        }
        self.pending_scope = RefreshScope::NONE;
        self.refreshing = true;
        self.generation = self.generation.wrapping_add(1);
        let generation = self.generation;
        let gix_cache = AppState::gix_cache(cx);
        let runner = AppState::runner(cx);
        let root = self.root.clone();
        let repo_key = self.repo_key.clone();
        let git_dir = self.git_dir.clone();

        cx.spawn(async move |this, cx| {
            let outcome =
                cx.background_executor()
                    .spawn(async move {
                        compute_refresh(scope, root, repo_key, git_dir, gix_cache, runner)
                    })
                    .await;
            let _ = this.update(cx, |this, cx| {
                if this.generation == generation {
                    this.apply_outcome(outcome);
                    this.loaded_once = true;
                    this.revision = this.revision.wrapping_add(1);
                    let badge = this.badge_summary();
                    let key = this.repo_key.clone();
                    cx.global_mut::<AppState>().badge_cache.insert(key, badge);
                }
                this.refreshing = false;
                if !this.pending_scope.is_empty() {
                    this.start_refresh(cx);
                }
                cx.notify();
            });
        })
        .detach();
    }

    fn apply_outcome(&mut self, outcome: RefreshOutcome) {
        let mut errors: Vec<String> = Vec::new();
        if let Some(result) = outcome.status {
            match result {
                Ok(value) => {
                    self.status = value;
                    self.status_revision = self.status_revision.wrapping_add(1);
                }
                Err(err) => errors.push(format!("status: {err}")),
            }
        }
        if let Some(result) = outcome.head {
            match result {
                Ok(value) => self.head = Some(value),
                Err(err) => errors.push(format!("head: {err}")),
            }
        }
        if let Some(result) = outcome.refs {
            match result {
                Ok(value) => self.refs = value,
                Err(err) => errors.push(format!("refs: {err}")),
            }
        }
        if let Some(result) = outcome.badges {
            match result {
                Ok(value) => self.badges = value,
                Err(err) => errors.push(format!("badges: {err}")),
            }
        }
        if let Some(result) = outcome.remotes {
            match result {
                Ok(value) => self.remotes = value,
                Err(err) => errors.push(format!("remotes: {err}")),
            }
        }
        if let Some(result) = outcome.stashes {
            match result {
                Ok(value) => self.stashes = value,
                Err(err) => errors.push(format!("stashes: {err}")),
            }
        }
        if let Some(op) = outcome.operation {
            self.operation = op;
        }
        if let Some(result) = outcome.submodules {
            match result {
                Ok(value) => self.submodules = value,
                Err(err) => errors.push(format!("submodules: {err}")),
            }
        }
        if let Some(result) = outcome.graph {
            self.graph_loading = false;
            match result {
                Ok(snapshot) => {
                    let unchanged = self.commits.len() >= snapshot.commits.len()
                        && (snapshot.next_cursor.is_some()
                            || self.commits.len() == snapshot.commits.len())
                        && self
                            .commits
                            .iter()
                            .zip(snapshot.commits.iter())
                            .all(|(existing, fresh)| existing.id == fresh.id);
                    if !unchanged {
                        let mut engine = corallum_core::graph::GraphLayoutEngine::new();
                        engine.push_batch(&snapshot.commits);
                        self.commits = snapshot.commits;
                        self.graph = engine;
                        self.next_cursor = snapshot.next_cursor;
                    }
                }
                Err(err) => errors.push(format!("graph: {err}")),
            }
        }
        if outcome.scope.contains(RefreshScope::STATUS) {
            self.last_error = if errors.is_empty() {
                None
            } else {
                Some(errors.join("; "))
            };
        } else if !errors.is_empty() {
            self.last_error = Some(errors.join("; "));
        }
    }

    /// Append the next page of commits to the graph (called when the commit
    /// graph scrolls close to the bottom).
    pub fn load_more_commits(&mut self, cx: &mut Context<Self>) {
        if self.graph_loading || self.refreshing {
            return;
        }
        let Some(cursor) = self.next_cursor.clone() else {
            return;
        };
        self.graph_loading = true;
        let gix_cache = AppState::gix_cache(cx);
        let repo_key = self.repo_key.clone();
        let root = self.root.clone();
        let generation = self.generation;
        cx.spawn(async move |this, cx| {
            let result = cx
                .background_executor()
                .spawn(async move {
                    let gix = gix_cache
                        .get_or_open(&repo_key, &root)
                        .map_err(|err| err.to_string())?;
                    gix.revwalk_page_scoped(WalkScope::AllRefs, Some(&cursor), GRAPH_PAGE_SIZE)
                        .map_err(|err| err.to_string())
                })
                .await;
            let _ = this.update(cx, |this, cx| {
                if this.generation == generation {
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

fn compute_refresh(
    scope: RefreshScope,
    root: PathBuf,
    repo_key: String,
    git_dir: PathBuf,
    gix_cache: Arc<GixHandleCache>,
    runner: Arc<CliRunner>,
) -> RefreshOutcome {
    let mut outcome = RefreshOutcome {
        scope,
        status: None,
        head: None,
        refs: None,
        badges: None,
        remotes: None,
        stashes: None,
        operation: None,
        submodules: None,
        graph: None,
    };

    if scope.contains(RefreshScope::STATUS) {
        outcome.status = Some(status(&runner, &root).map_err(|err| err.to_string()));
    }
    if scope.contains(RefreshScope::OPERATION_STATE) || scope.contains(RefreshScope::STATUS) {
        outcome.operation = Some(detect_operation_state(&git_dir));
    }
    if scope.contains(RefreshScope::REFS) || scope.contains(RefreshScope::GRAPH) {
        match gix_cache.get_or_open(&repo_key, &root) {
            Ok(gix) => {
                if scope.contains(RefreshScope::REFS) {
                    let head_res = gix.head_info();
                    let refs_res = gix.list_refs();
                    let badges_res = match (&refs_res, &head_res) {
                        (Ok(listing), Ok(head)) => {
                            Ok(corallum_core::GixRepo::ref_badge_map_from(listing, head))
                        }
                        (Err(err), _) | (_, Err(err)) => Err(err.to_string()),
                    };
                    outcome.head = Some(head_res.map_err(|err| err.to_string()));
                    outcome.refs = Some(refs_res.map_err(|err| err.to_string()));
                    outcome.badges = Some(badges_res);
                    outcome.remotes =
                        Some(list_remotes(&runner, &root).map_err(|err| err.to_string()));
                }
                if scope.contains(RefreshScope::GRAPH) {
                    outcome.graph = Some(
                        gix.revwalk_page_scoped(WalkScope::AllRefs, None, GRAPH_PAGE_SIZE)
                            .map(|page| GraphSnapshot {
                                commits: page.commits,
                                next_cursor: page.next_cursor,
                            })
                            .map_err(|err| err.to_string()),
                    );
                }
            }
            Err(err) => {
                let msg = err.to_string();
                if scope.contains(RefreshScope::REFS) {
                    outcome.head = Some(Err(msg.clone()));
                }
                if scope.contains(RefreshScope::GRAPH) {
                    outcome.graph = Some(Err(msg));
                }
            }
        }
    }
    if scope.contains(RefreshScope::STASH) {
        outcome.stashes = Some(list_stashes(&runner, &root).map_err(|err| err.to_string()));
    }
    if scope.contains(RefreshScope::SUBMODULES) {
        // Only invoke `git submodule status` if `.gitmodules` exists, avoiding
        // unnecessary subprocess overhead on repos without submodules.
        if root.join(".gitmodules").is_file() {
            outcome.submodules =
                Some(list_submodules(&runner, &root).map_err(|err| err.to_string()));
        } else {
            outcome.submodules = Some(Ok(Vec::new()));
        }
    }
    outcome
}
