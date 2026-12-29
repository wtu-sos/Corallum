//! Shared per-repository entity holding cached Git data and refresh logic.
//!
//! A single [`RepoEntity`] exists per repository per process (registered in
//! [`crate::app_state::AppState`]), shared across tabs and windows. Refreshes
//! are scoped with [`RefreshScope`] and serialized so bursts coalesce and stale
//! results can never overwrite newer data.

use std::path::{Path, PathBuf};
use std::sync::Arc;

use gpui_kit::{Context, Subscription};
use simplegit_core::cli::CliRunner;
use simplegit_core::gix_repo::{
    CommitSummary, GixRepo, HeadInfo, RefBadgeMap, RefListing, RevwalkCursor, WalkScope,
};
use simplegit_core::ops::{RemoteInfo, StashEntry, list_remotes, list_stashes};
use simplegit_core::status::{WorkingTreeStatus, status};
use simplegit_workspace::RefreshScope;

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
    /// Read engine used for background graph/ref queries.
    pub gix: Arc<GixRepo>,
    /// Current `HEAD` state (loaded after first refresh).
    pub head: Option<HeadInfo>,
    /// Local branches, remote branches and tags.
    pub refs: RefListing,
    /// Reference badges aggregated by commit OID.
    pub badges: RefBadgeMap,
    /// Working tree status (porcelain v2).
    pub status: WorkingTreeStatus,
    /// Stash entries (newest first).
    pub stashes: Vec<StashEntry>,
    /// Configured remotes.
    pub remotes: Vec<RemoteInfo>,
    /// Loaded commit summaries across pages.
    pub commits: Vec<CommitSummary>,
    /// Incremental graph layout aligned 1:1 with [`commits`](Self::commits).
    pub graph: simplegit_core::graph::GraphLayoutEngine,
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
    pub fn new(root: PathBuf, gix: Arc<GixRepo>, _cx: &mut Context<Self>) -> Self {
        Self {
            root,
            gix,
            head: None,
            refs: RefListing::default(),
            badges: RefBadgeMap::new(),
            status: WorkingTreeStatus::default(),
            stashes: Vec::new(),
            remotes: Vec::new(),
            commits: Vec::new(),
            graph: simplegit_core::graph::GraphLayoutEngine::new(),
            next_cursor: None,
            graph_loading: false,
            refreshing: false,
            pending_scope: RefreshScope::NONE,
            revision: 0,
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

    /// Schedule a scoped refresh. Multiple calls while a refresh is running are
    /// merged into a single follow-up pass.
    pub fn refresh(&mut self, scope: RefreshScope, cx: &mut Context<Self>) {
        if scope.is_empty() {
            return;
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
        let gix = Arc::clone(&self.gix);
        let runner = AppState::runner(cx);
        let root = self.root.clone();

        cx.spawn(async move |this, cx| {
            let outcome = cx
                .background_executor()
                .spawn(async move { compute_refresh(scope, root, gix, runner) })
                .await;
            let _ = this.update(cx, |this, cx| {
                if this.generation == generation {
                    this.apply_outcome(outcome);
                    this.loaded_once = true;
                    this.revision = this.revision.wrapping_add(1);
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
                Ok(value) => self.status = value,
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
        if let Some(result) = outcome.graph {
            self.graph_loading = false;
            match result {
                Ok(snapshot) => {
                    let mut engine = simplegit_core::graph::GraphLayoutEngine::new();
                    engine.push_batch(&snapshot.commits);
                    self.commits = snapshot.commits;
                    self.graph = engine;
                    self.next_cursor = snapshot.next_cursor;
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
        let gix = Arc::clone(&self.gix);
        let generation = self.generation;
        cx.spawn(async move |this, cx| {
            let result = cx
                .background_executor()
                .spawn(async move {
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
}

fn compute_refresh(
    scope: RefreshScope,
    root: PathBuf,
    gix: Arc<GixRepo>,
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
        graph: None,
    };

    if scope.contains(RefreshScope::STATUS) {
        outcome.status = Some(status(&runner, &root).map_err(|err| err.to_string()));
    }
    if scope.contains(RefreshScope::REFS) {
        outcome.head = Some(gix.head_info().map_err(|err| err.to_string()));
        outcome.refs = Some(gix.list_refs().map_err(|err| err.to_string()));
        outcome.badges = Some(gix.ref_badge_map().map_err(|err| err.to_string()));
        outcome.remotes = Some(list_remotes(&runner, &root).map_err(|err| err.to_string()));
    }
    if scope.contains(RefreshScope::STASH) {
        outcome.stashes = Some(list_stashes(&runner, &root).map_err(|err| err.to_string()));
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
    outcome
}
