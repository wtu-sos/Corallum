//! Per-tab repository view: three-pane workbench (sidebar / center / inspector).
//!
//! Each tab owns a `RepoView` entity with its own selection, diff mode and
//! draft commit message, while sharing the underlying [`RepoEntity`] across
//! tabs and windows.

mod changes;
mod commit_context_menu;
mod graph;
mod hunk_view;
mod image_diff;
mod inspector;
mod inspector_tabs;
mod interactive_rebase;
mod lfs_flow_dialogs;
mod merge_view;
mod merge_window;
mod pre_commit_dialog;
mod reflog;
mod sidebar;
mod stats_view;

use std::collections::{BTreeMap, BTreeSet};
use std::path::PathBuf;
use std::rc::Rc;
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};

use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::diff::{DiffMode, DiffState};
use gpui_kit::component::input::{InputState, TextareaState};
use gpui_kit::component::{
    ActiveTheme as _, VirtualListScrollHandle, h_flex, h_resizable, resizable_panel, v_flex,
};
use gpui_kit::prelude::*;
use gpui_kit::*;

use corallum_core::advanced_ops::{self, ReflogEntry};
use corallum_core::bisect;
use corallum_core::blame::{BlameLine, FileHistoryEntry};
use corallum_core::diff::{self, CommitFileChange, DiffOptions, FileDiff, FileDiffStatus};
use corallum_core::gix_repo::{CommitDetail, CommitSummary, WalkScope};
use corallum_core::ipc::IpcDecision;
use corallum_core::operation_state::RepoOperationState;
use corallum_core::ops::{self, CommitSignature};
use corallum_core::patch_io::{self, ArchiveFormat};
use corallum_core::search::CommitSearchFilter;
use corallum_core::stats::RepoStats;
use corallum_core::tree::{BlobPreview, TreeEntry};
use corallum_workspace::RefreshScope;

use crate::app_state::AppState;
use crate::dialogs;
use crate::i18n;
use crate::repo_entity::RepoEntity;
use crate::widgets;

static NEXT_VIEW_ID: AtomicUsize = AtomicUsize::new(1);

/// Center pane mode.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CenterMode {
    /// Commit graph with history list and filter bar.
    Graph,
    /// Working tree changes (staged / unstaged / untracked / conflicted) + commit composer.
    Changes,
    /// HEAD Reflog browsing & recovery.
    Reflog,
    /// Repository statistics (`GixRepo`-backed contributor/trend/hour charts).
    Stats,
    /// Built-in 3-way conflict resolver (Layout A).
    Merge,
    /// Visual Interactive Rebase editor (`--git-editor-ipc`).
    InteractiveRebase,
}

/// Right-hand inspector tab mode.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum InspectorMode {
    /// Clean read-only commit details (metadata, full message, changed file summary).
    Details,
    /// Dedicated commit/working-tree Changes pane (file list + full-height diff viewer).
    Changes,
    /// Cross-rename File History (`git log --follow -M`).
    FileHistory,
    /// Drillable Blame (`git blame --porcelain`).
    Blame,
    /// `gix`-backed commit File Tree browser.
    Tree,
    /// Dynamic tab contributed by an active plugin (`PluginMountPoint::InspectorTab`).
    PluginTab {
        plugin_id: String,
        command_id: String,
    },
}

/// What file diff is currently shown in the inspector's diff viewer.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum DiffSelection {
    /// File changed by a specific commit.
    Commit {
        /// Commit OID.
        commit_id: String,
        /// Path relative to the repository root.
        path: String,
    },
    /// Staged change of a working tree file.
    Staged(String),
    /// Unstaged change of a tracked working tree file.
    Unstaged(String),
    /// Untracked working tree file.
    Untracked(String),
}

impl DiffSelection {
    /// Selected file path.
    pub fn path(&self) -> &str {
        match self {
            DiffSelection::Commit { path, .. }
            | DiffSelection::Staged(path)
            | DiffSelection::Unstaged(path)
            | DiffSelection::Untracked(path) => path,
        }
    }

    /// Whether this selection refers to the live working tree.
    pub fn is_worktree(&self) -> bool {
        !matches!(self, DiffSelection::Commit { .. })
    }
}

/// Metadata about the diff currently loaded into the inspector viewer.
#[derive(Debug, Clone)]
pub struct DiffMeta {
    pub path: String,
    pub status: FileDiffStatus,
    pub is_binary: bool,
    pub is_truncated: bool,
    pub additions: usize,
    pub deletions: usize,
    pub is_empty: bool,
    pub parse_error: Option<String>,
}

struct GraphLayoutCache {
    revision: u64,
    visible_len: usize,
    cols: usize,
    sizes: Rc<Vec<Size<Pixels>>>,
}

/// Per-tab repository workbench view.
pub struct RepoView {
    /// Unique view id (for element sizing keys).
    id: usize,
    /// Shared repository entity.
    pub repo: Entity<RepoEntity>,
    /// Current center mode.
    pub center_mode: CenterMode,
    /// Display changed files as a collapsible folder tree instead of a flat list.
    pub changes_tree_view: bool,
    /// Folder keys collapsed inside the Changes tree view (`"<kind>:<dir>"`).
    pub collapsed_change_folders: std::collections::HashSet<String>,
    /// Collapse state of sidebar sections.
    pub sidebar_sections: sidebar::SidebarSections,
    /// Inline live filter box at the top of the Fork-style sidebar.
    pub sidebar_filter_input: Entity<InputState>,
    /// Selected commit OID (in graph view).
    pub selected_commit: Option<String>,
    /// Loaded details for [`selected_commit`](Self::selected_commit).
    pub commit_detail: Option<CommitDetail>,
    /// Changed files of the selected commit.
    pub commit_changes: Vec<CommitFileChange>,
    /// Whether commit details are loading.
    pub detail_loading: bool,
    detail_seq: u64,
    /// Selected file for the diff inspector.
    pub diff_selection: Option<DiffSelection>,
    /// Virtualized diff state entity when a parseable patch is loaded.
    pub diff_state: Option<Entity<DiffState>>,
    /// Metadata about the currently loaded diff.
    pub diff_meta: Option<DiffMeta>,
    /// Raw parsed diff from `corallum-core`, shared via `Arc` to avoid cloning
    /// full patch buffers per row/button closure in the hunk staging view.
    pub diff_raw: Option<Arc<FileDiff>>,
    /// Flattened `(hunk_idx, line_idx)` index for virtualized hunk staging.
    hunk_rows: hunk_view::HunkRowIndex,
    /// Cached row sizes aligned 1:1 with `hunk_rows` for `v_virtual_list`.
    hunk_sizes: Rc<Vec<Size<Pixels>>>,
    /// Precomputed word-level inline diff highlight ranges for hunk lines.
    hunk_word_highlights: Arc<hunk_view::HunkWordHighlights>,
    /// Loaded state for the visual Image Diff viewer (side-by-side / swipe).
    pub image_diff: Option<image_diff::ImageDiffState>,
    pub image_diff_loading: bool,
    pub image_diff_error: Option<String>,
    image_diff_seq: u64,
    /// Persistent scroll handle for the commit graph virtual list.
    graph_scroll_handle: VirtualListScrollHandle,
    /// Target commit OID waiting to be scrolled into view after a graph reload
    /// or pagination step, with remaining load-more attempts.
    pending_scroll_oid: Option<(String, u8)>,
    /// Persistent scroll handle for the left sidebar virtual list.
    sidebar_scroll_handle: VirtualListScrollHandle,
    /// Cached flattened row model for the left sidebar.
    sidebar_cache: Option<sidebar::SidebarCache>,
    /// Persistent scroll handle for the hunk staging virtual list.
    hunk_scroll_handle: VirtualListScrollHandle,
    /// Whether a diff request is in flight.
    pub diff_loading: bool,
    /// Error message from the last diff load.
    pub diff_error: Option<String>,
    diff_seq: u64,
    /// Preferred diff layout (Unified / Split).
    pub diff_mode: DiffMode,
    /// Whether the current diff was loaded with `force_full`.
    diff_force_full: bool,
    /// Commit message composer.
    pub message_input: Entity<TextareaState>,
    /// Amend mode toggle for the composer.
    pub amend_mode: bool,
    /// Draft message saved when entering Amend mode so leaving restores it.
    pre_amend_draft: Option<String>,
    /// Recent commit messages for quick reuse.
    pub message_history: Vec<String>,
    /// Label of the operation currently running in this tab.
    pub busy_label: Option<String>,
    /// Streaming progress text (fetch/pull/push/clone).
    pub progress: Option<String>,
    /// Inline status notice: `(message, is_error)`.
    pub notice: Option<(String, bool)>,
    /// Last observed [`RepoEntity::revision`].
    pub last_revision: u64,
    /// Last observed [`RepoEntity::status_revision`] (used to avoid reloading
    /// worktree diffs on non-status refreshes).
    last_status_revision: u64,
    /// Current right-hand inspector mode.
    pub inspector_mode: InspectorMode,
    /// Interactive Hunk/line staging view toggle (for working-tree text diffs).
    pub hunk_staging_mode: bool,
    /// Selected changed lines per hunk index in Hunk staging mode.
    pub selected_hunk_lines: BTreeMap<usize, BTreeSet<usize>>,
    /// Anchor `(hunk_idx, line_idx)` for Shift-click range selection.
    pub last_line_anchor: Option<(usize, usize)>,
    /// Reflog entries and loading state.
    pub reflog_entries: Vec<ReflogEntry>,
    /// Live search filter input for Reflog entries.
    pub reflog_filter_input: Entity<InputState>,
    /// Hide noisy no-op `reset: moving to HEAD` entries in Reflog view (default on).
    pub reflog_hide_noop_reset: bool,
    /// Currently clicked Reflog selector (e.g. `HEAD@{3}`) for precise row highlight.
    pub reflog_selected_selector: Option<String>,
    pub reflog_loading: bool,
    /// Commit graph filter controls and results.
    pub filter_open: bool,
    /// Whether secondary repository tools (`Git Flow`, `LFS`, patch, archive)
    /// are expanded in the repo toolbar.
    pub repo_tools_open: bool,
    pub filter_grep_input: Entity<InputState>,
    pub filter_author_input: Entity<InputState>,
    pub filter_path_input: Entity<InputState>,
    pub filter_scope: WalkScope,
    pub filter_results: Option<Vec<CommitSummary>>,
    pub filter_loading: bool,
    pub filter_seq: u64,
    /// Cooperative cancellation token for the active graph filter search.
    pub filter_token: Option<corallum_core::cli::CancellationToken>,
    /// Cached layout sizing for the virtualized commit graph list.
    graph_layout_cache: Option<GraphLayoutCache>,
    /// File History tab state.
    pub history_path: Option<String>,
    pub history_entries: Vec<FileHistoryEntry>,
    pub history_loading: bool,
    /// Blame tab state.
    pub blame_path: Option<String>,
    pub blame_rev: Option<String>,
    pub blame_lines: Vec<BlameLine>,
    pub blame_loading: bool,
    pub blame_stack: Vec<(String, Option<String>)>,
    /// Commit File Tree tab state.
    pub tree_dir: String,
    pub tree_entries: Vec<TreeEntry>,
    pub tree_filter_input: Entity<InputState>,
    pub tree_search_query: String,
    pub tree_search_results: Option<Vec<TreeEntry>>,
    pub tree_search_truncated: bool,
    pub tree_search_loading: bool,
    tree_search_seq: u64,
    tree_search_timer: Option<Task<()>>,
    _tree_filter_sub: Subscription,
    pub tree_preview: Option<Arc<BlobPreview>>,
    /// Pre-decoded preview snippet (first 400 lines) computed off the UI thread.
    pub tree_preview_text: Option<String>,
    pub tree_loading: bool,
    /// GPG/SSH signing toggle in the commit composer (`-S`).
    pub sign_commit: bool,
    /// Signature metadata for the selected commit.
    pub commit_signature: Option<CommitSignature>,
    /// Active built-in 3-way merge conflict resolver state.
    pub merge_view: Option<merge_view::MergeViewState>,
    /// Active visual interactive rebase session state.
    pub rebase_state: Option<interactive_rebase::InteractiveRebaseState>,
    /// Pending `GIT_EDITOR` commit-message callback (`reword` / `squash`).
    pub pending_commit_msg_cb: Option<(String, std::sync::mpsc::Sender<IpcDecision>, String)>,
    /// Cached repository statistics.
    pub repo_stats: Option<RepoStats>,
    pub stats_loading: bool,
    /// Cancellation handle for an active pre-commit hook run.
    pub hook_cancel_token: Option<corallum_core::cli::CancellationToken>,
    /// Open state of the Fork-style commit graph right-click context menu.
    pub commit_menu: Option<commit_context_menu::CommitContextMenuState>,
    /// Multi-selected working-tree file paths for batch stage/unstage/discard.
    pub selected_change_paths: BTreeSet<String>,
    /// Cached inline output rendered inside an active plugin Inspector tab.
    pub plugin_tab_cache: BTreeMap<(String, String), String>,
    /// Whether a plugin Inspector tab command is currently running.
    pub plugin_tab_loading: bool,
    _repo_sub: Subscription,
}

impl RepoView {
    /// Create a view for `repo`.
    pub fn new(repo: Entity<RepoEntity>, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let lang = AppState::language(cx);
        let message_input = cx.new(|cx| {
            TextareaState::new(window, cx).placeholder(crate::i18n::tr(
                lang,
                "提交信息（第一行为标题，空行后为详细说明）",
                "Commit message (subject on first line, blank line, then body)",
            ))
        });
        let filter_grep_input = cx.new(|cx| {
            InputState::new(window, cx).placeholder(crate::i18n::tr(
                lang,
                "搜索提交…",
                "Search commits or SHA…",
            ))
        });
        let filter_author_input = cx.new(|cx| {
            InputState::new(window, cx).placeholder(crate::i18n::tr(lang, "作者", "Author"))
        });
        let filter_path_input = cx.new(|cx| {
            InputState::new(window, cx).placeholder(crate::i18n::tr(lang, "路径", "Path"))
        });
        let sidebar_filter_input = cx.new(|cx| InputState::new(window, cx).placeholder("Filter"));
        let reflog_filter_input = cx.new(|cx| {
            InputState::new(window, cx).placeholder(crate::i18n::tr(
                lang,
                "搜索 SHA / HEAD@{n} / 操作描述…",
                "Search SHA / HEAD@{n} / message…",
            ))
        });
        let tree_filter_input = cx.new(|cx| {
            InputState::new(window, cx).placeholder(crate::i18n::tr(
                lang,
                "搜索文件或目录…",
                "Search files or folders…",
            ))
        });
        let tree_filter_sub = cx.observe(&tree_filter_input, |this, _, cx| {
            this.on_tree_filter_changed(cx)
        });
        let history = {
            let key = repo.read(cx).root.clone();
            let platform = AppState::platform(cx);
            AppState::get(cx)
                .recent
                .commit_messages(&platform.repo_path_key(&key))
        };
        let repo_sub = cx.observe(&repo, |this, _repo, cx| {
            this.sync_with_repo(cx);
            cx.notify();
        });
        let mut view = Self {
            id: NEXT_VIEW_ID.fetch_add(1, Ordering::Relaxed),
            repo,
            center_mode: CenterMode::Graph,
            changes_tree_view: false,
            collapsed_change_folders: std::collections::HashSet::new(),
            sidebar_sections: sidebar::SidebarSections::default(),
            sidebar_filter_input,
            selected_commit: None,
            commit_detail: None,
            commit_changes: Vec::new(),
            detail_loading: false,
            detail_seq: 0,
            diff_selection: None,
            diff_state: None,
            diff_meta: None,
            diff_raw: None,
            hunk_rows: Vec::new(),
            hunk_sizes: Rc::new(Vec::new()),
            hunk_word_highlights: Arc::new(BTreeMap::new()),
            image_diff: None,
            image_diff_loading: false,
            image_diff_error: None,
            image_diff_seq: 0,
            graph_scroll_handle: VirtualListScrollHandle::new(),
            pending_scroll_oid: None,
            sidebar_scroll_handle: VirtualListScrollHandle::new(),
            sidebar_cache: None,
            hunk_scroll_handle: VirtualListScrollHandle::new(),
            diff_loading: false,
            diff_error: None,
            diff_seq: 0,
            diff_mode: DiffMode::Unified,
            diff_force_full: false,
            message_input,
            amend_mode: false,
            pre_amend_draft: None,
            message_history: history,
            busy_label: None,
            progress: None,
            notice: None,
            last_revision: 0,
            last_status_revision: 0,
            inspector_mode: InspectorMode::Details,
            hunk_staging_mode: true,
            selected_hunk_lines: BTreeMap::new(),
            last_line_anchor: None,
            reflog_entries: Vec::new(),
            reflog_filter_input,
            reflog_hide_noop_reset: true,
            reflog_selected_selector: None,
            reflog_loading: false,
            filter_open: false,
            repo_tools_open: false,
            filter_grep_input,
            filter_author_input,
            filter_path_input,
            filter_scope: WalkScope::AllRefs,
            filter_results: None,
            filter_loading: false,
            filter_seq: 0,
            filter_token: None,
            graph_layout_cache: None,
            history_path: None,
            history_entries: Vec::new(),
            history_loading: false,
            blame_path: None,
            blame_rev: None,
            blame_lines: Vec::new(),
            blame_loading: false,
            blame_stack: Vec::new(),
            tree_dir: String::new(),
            tree_entries: Vec::new(),
            tree_filter_input,
            tree_search_query: String::new(),
            tree_search_results: None,
            tree_search_truncated: false,
            tree_search_loading: false,
            tree_search_seq: 0,
            tree_search_timer: None,
            _tree_filter_sub: tree_filter_sub,
            tree_preview: None,
            tree_preview_text: None,
            tree_loading: false,
            sign_commit: false,
            commit_signature: None,
            merge_view: None,
            rebase_state: None,
            pending_commit_msg_cb: None,
            repo_stats: None,
            stats_loading: false,
            hook_cancel_token: None,
            commit_menu: None,
            selected_change_paths: BTreeSet::new(),
            plugin_tab_cache: BTreeMap::new(),
            plugin_tab_loading: false,
            _repo_sub: repo_sub,
        };
        view.sync_with_repo(cx);
        view
    }

    /// Switch the center pane mode (used by Command Palette and tab buttons).
    pub fn set_center_mode(&mut self, mode: CenterMode, cx: &mut Context<Self>) {
        self.center_mode = mode;
        if mode == CenterMode::Reflog {
            self.load_reflog(cx);
        } else if mode == CenterMode::Stats && self.repo_stats.is_none() {
            self.load_stats(cx);
        }
        cx.notify();
    }

    /// Execute the commit graph search filter asynchronously, cancelling any
    /// stale prior query via generation sequence number.
    /// Focus the most relevant search input for the active view (`Ctrl+F`).
    pub fn focus_active_search(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.inspector_mode == InspectorMode::Tree {
            self.tree_filter_input
                .update(cx, |input, cx| input.focus(window, cx));
        } else if self.center_mode == CenterMode::Reflog {
            self.reflog_filter_input
                .update(cx, |input, cx| input.focus(window, cx));
        } else {
            self.center_mode = CenterMode::Graph;
            self.filter_open = true;
            self.filter_grep_input
                .update(cx, |input, cx| input.focus(window, cx));
        }
        cx.notify();
    }

    pub fn apply_graph_filter(&mut self, cx: &mut Context<Self>) {
        let filter = CommitSearchFilter {
            grep: self.filter_grep_input.read(cx).value().to_string(),
            author: self.filter_author_input.read(cx).value().to_string(),
            path: self.filter_path_input.read(cx).value().to_string(),
            since: String::new(),
            until: String::new(),
            scope: self.filter_scope,
        };
        if let Some(prev) = self.filter_token.take() {
            prev.cancel();
        }
        if !filter.has_criteria() {
            self.filter_results = None;
            self.filter_loading = false;
            self.filter_seq = self.filter_seq.wrapping_add(1);
            cx.notify();
            return;
        }
        // Direct SHA jump: when only a 7..=40 hex string is entered, resolve and
        // scroll directly to that commit in the graph.
        let grep_trim = filter.grep.trim();
        let is_hex_sha = filter.author.trim().is_empty()
            && filter.path.trim().is_empty()
            && (7..=40).contains(&grep_trim.len())
            && grep_trim.bytes().all(|b| b.is_ascii_hexdigit());
        if is_hex_sha {
            let sha_query = grep_trim.to_string();
            let sha_query_bg = sha_query.clone();
            let runner = AppState::runner(cx);
            let root = self.repo.read(cx).root.clone();
            cx.spawn(async move |this, cx| {
                let resolved = cx
                    .background_executor()
                    .spawn(async move {
                        let rev = format!("{sha_query_bg}^{{commit}}");
                        runner
                            .run(corallum_core::cli::CliRequest::read(
                                root,
                                ["rev-parse", "--verify", "--quiet", &rev],
                            ))
                            .ok()
                            .map(|out| out.stdout.trim().to_string())
                            .filter(|s| !s.is_empty())
                    })
                    .await;
                let _ = this.update(cx, |this, cx| {
                    if let Some(full_oid) = resolved {
                        this.jump_to_commit_in_graph(full_oid, None, cx);
                    } else {
                        this.notice = Some((format!("未找到匹配 SHA 的提交：{sha_query}"), false));
                        cx.notify();
                    }
                });
            })
            .detach();
            return;
        }
        self.filter_seq = self.filter_seq.wrapping_add(1);
        let seq = self.filter_seq;
        self.filter_loading = true;
        let token = corallum_core::cli::CancellationToken::new();
        self.filter_token = Some(token.clone());
        let runner = AppState::runner(cx);
        let root = self.repo.read(cx).root.clone();
        cx.spawn(async move |this, cx| {
            let result = cx
                .background_executor()
                .spawn(async move {
                    corallum_core::search::search_commits(
                        &runner,
                        &root,
                        &filter,
                        0,
                        200,
                        Some(&token),
                    )
                    .map_err(|err| err.to_string())
                })
                .await;
            let _ = this.update(cx, |this, cx| {
                if this.filter_seq != seq {
                    return;
                }
                this.filter_token = None;
                this.filter_loading = false;
                match result {
                    Ok(page) => this.filter_results = Some(page.commits),
                    Err(err) => this.notice = Some((format!("搜索失败：{err}"), true)),
                }
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    /// React to a new [`RepoEntity::revision`]: refresh default selection and
    /// worktree diffs as needed.
    pub fn sync_with_repo(&mut self, cx: &mut Context<Self>) {
        let (revision, status_revision) = {
            let repo = self.repo.read(cx);
            (repo.revision, repo.status_revision)
        };
        if revision == self.last_revision {
            return;
        }
        self.last_revision = revision;
        let status_changed = status_revision != self.last_status_revision;
        self.last_status_revision = status_revision;

        let (head_oid, commits_len, has_selected) = {
            let repo = self.repo.read(cx);
            let has_selected = self
                .selected_commit
                .as_ref()
                .is_some_and(|oid| repo.commits.iter().any(|commit| &commit.id == oid));
            (
                repo.head_oid().map(str::to_string),
                repo.commits.len(),
                has_selected,
            )
        };

        if let Some((target_oid, remaining)) = self.pending_scroll_oid.clone() {
            let found_row = {
                let repo = self.repo.read(cx);
                let synthetic = usize::from(!repo.status.is_clean());
                repo.commits
                    .iter()
                    .position(|c| c.id == target_oid)
                    .map(|idx| idx + synthetic)
            };
            if let Some(row_idx) = found_row {
                self.pending_scroll_oid = None;
                self.graph_scroll_handle
                    .scroll_to_item(row_idx, ScrollStrategy::Center);
            } else {
                let (loading, has_more) = {
                    let repo = self.repo.read(cx);
                    (
                        repo.graph_loading || repo.refreshing,
                        repo.next_cursor.is_some(),
                    )
                };
                if !loading && has_more && remaining > 0 {
                    self.pending_scroll_oid = Some((target_oid, remaining - 1));
                    self.repo.update(cx, |repo, cx| repo.load_more_commits(cx));
                } else if !loading {
                    self.pending_scroll_oid = None;
                }
            }
        }

        if !has_selected
            && commits_len > 0
            && let Some(oid) = head_oid
                .clone()
                .or_else(|| self.repo.read(cx).commits.first().map(|c| c.id.clone()))
            && (self.selected_commit.as_deref() != Some(oid.as_str())
                || self.commit_detail.is_none())
        {
            self.select_commit(oid, cx);
        }

        // Keep a worktree diff selection alive; reload only when `status` refreshed.
        if status_changed
            && let Some(selection) = self.diff_selection.clone()
            && selection.is_worktree()
        {
            let still_present = {
                let repo = self.repo.read(cx);
                match &selection {
                    DiffSelection::Staged(path) => {
                        repo.status.staged.iter().any(|entry| &entry.path == path)
                    }
                    DiffSelection::Unstaged(path) => {
                        repo.status.unstaged.iter().any(|entry| &entry.path == path)
                    }
                    DiffSelection::Untracked(path) => repo
                        .status
                        .untracked
                        .iter()
                        .any(|entry| &entry.path == path),
                    DiffSelection::Commit { .. } => true,
                }
            };
            if still_present {
                self.load_diff(selection, self.diff_force_full, cx);
            } else {
                self.clear_diff();
            }
        }
    }

    /// Clear the currently shown diff.
    pub fn clear_diff(&mut self) {
        self.diff_selection = None;
        self.diff_state = None;
        self.diff_meta = None;
        self.diff_raw = None;
        self.hunk_rows.clear();
        self.hunk_sizes = Rc::new(Vec::new());
        self.hunk_word_highlights = Arc::new(BTreeMap::new());
        self.image_diff = None;
        self.image_diff_loading = false;
        self.image_diff_error = None;
        self.image_diff_seq = self.image_diff_seq.wrapping_add(1);
        self.hunk_scroll_handle.set_offset(point(px(0.), px(0.)));
        self.diff_error = None;
        self.diff_loading = false;
        self.diff_seq = self.diff_seq.wrapping_add(1);
    }

    /// Switch to the commit graph, ensure `branch_ref_key` (if provided) is
    /// visible, select `oid`, and scroll the graph directly to that commit.
    pub fn jump_to_commit_in_graph(
        &mut self,
        oid: String,
        branch_ref_key: Option<(String, bool)>,
        cx: &mut Context<Self>,
    ) {
        self.center_mode = CenterMode::Graph;
        if self.filter_results.is_some() {
            self.filter_results = None;
            self.filter_loading = false;
            self.filter_seq = self.filter_seq.wrapping_add(1);
        }
        let reloaded = if let Some((ref_key, is_current)) = branch_ref_key {
            self.repo.update(cx, |repo, cx| {
                repo.ensure_branch_visible(&ref_key, is_current, cx)
            })
        } else {
            false
        };
        self.select_commit(oid.clone(), cx);

        let (found_row, has_more) = {
            let repo = self.repo.read(cx);
            let synthetic = usize::from(!repo.status.is_clean());
            let row = repo
                .commits
                .iter()
                .position(|c| c.id == oid)
                .map(|idx| idx + synthetic);
            (row, repo.next_cursor.is_some())
        };
        if !reloaded && let Some(row_idx) = found_row {
            self.pending_scroll_oid = None;
            self.graph_scroll_handle
                .scroll_to_item(row_idx, ScrollStrategy::Center);
        } else if reloaded || has_more {
            self.pending_scroll_oid = Some((oid, 15));
            if !reloaded {
                self.repo.update(cx, |repo, cx| repo.load_more_commits(cx));
            }
        } else {
            self.pending_scroll_oid = None;
            self.notice = Some(("未在当前提交图中找到该提交".to_string(), false));
        }
        cx.notify();
    }

    /// Select a commit in the graph and load its details and changed files.
    pub fn select_commit(&mut self, oid: String, cx: &mut Context<Self>) {
        self.selected_commit = Some(oid.clone());
        self.detail_seq = self.detail_seq.wrapping_add(1);
        let seq = self.detail_seq;
        self.commit_detail = None;
        self.commit_changes.clear();
        self.detail_loading = true;

        if let Some(DiffSelection::Commit { commit_id, .. }) = &self.diff_selection
            && commit_id != &oid
        {
            self.clear_diff();
        }

        let runner = AppState::runner(cx);
        let gix_cache = AppState::gix_cache(cx);
        let (root, repo_key) = {
            let repo = self.repo.read(cx);
            (repo.root.clone(), repo.repo_key.clone())
        };
        cx.spawn(async move |this, cx| {
            let oid_bg = oid.clone();
            let result = cx
                .background_executor()
                .spawn(async move {
                    let mut total_span = corallum_core::perf_log::PerfSpan::start(
                        "commit",
                        format!("select_commit({})", &oid_bg[..oid_bg.len().min(7)]),
                    );
                    let gix = gix_cache
                        .get_or_open(&repo_key, &root)
                        .map_err(|err| format!("打开仓库失败：{err}"))?;
                    let s_detail = corallum_core::perf_log::PerfSpan::start_threshold(
                        "commit",
                        "get_commit",
                        5.0,
                    );
                    let detail = gix
                        .get_commit(&oid_bg)
                        .map_err(|err| format!("读取提交详情失败：{err}"))?;
                    drop(s_detail);
                    let first_parent = detail.parent_ids.first().map(String::as_str);
                    let mut s_files =
                        corallum_core::perf_log::PerfSpan::start("commit", "commit_changed_files");
                    let changes = match diff::commit_changed_files_gix(&gix, &oid_bg) {
                        Ok(fast) => fast,
                        Err(_) => diff::commit_changed_files_with_parent(
                            &runner,
                            &root,
                            &oid_bg,
                            Some(first_parent),
                        )
                        .map_err(|err| format!("读取提交文件列表失败：{err}"))?,
                    };
                    s_files.set_detail(format!("files={}", changes.len()));
                    drop(s_files);
                    let signature = if gix.has_gpg_signature(&oid_bg).unwrap_or(true) {
                        let s_sig =
                            corallum_core::perf_log::PerfSpan::start("commit", "commit_signature");
                        let sig = ops::commit_signature(&runner, &root, &oid_bg).ok();
                        drop(s_sig);
                        sig
                    } else {
                        Some(ops::CommitSignature {
                            status: ops::SignatureStatus::None,
                            signer: String::new(),
                            key: String::new(),
                        })
                    };
                    total_span.set_detail(format!("files={}", changes.len()));
                    Ok::<_, String>((detail, changes, signature))
                })
                .await;
            let _ = this.update(cx, |this, cx| {
                if this.detail_seq != seq {
                    return;
                }
                this.detail_loading = false;
                match result {
                    Ok((detail, changes, signature)) => {
                        this.commit_detail = Some(detail);
                        this.commit_signature = signature;
                        let first_path = changes
                            .iter()
                            .find(|change| {
                                !matches!(change.status, FileDiffStatus::Renamed)
                                    || change.additions > 0
                                    || change.deletions > 0
                            })
                            .or_else(|| changes.first())
                            .map(|change| change.path.clone());
                        this.commit_changes = changes;
                        if let Some(path) = first_path
                            && this.diff_selection.is_none()
                        {
                            this.load_diff(
                                DiffSelection::Commit {
                                    commit_id: oid,
                                    path,
                                },
                                false,
                                cx,
                            );
                        }
                    }
                    Err(err) => {
                        this.notice = Some((err, true));
                    }
                }
                cx.notify();
            });
        })
        .detach();
    }

    /// Load the diff for `selection` in the background and apply it.
    pub fn load_diff(
        &mut self,
        selection: DiffSelection,
        force_full: bool,
        cx: &mut Context<Self>,
    ) {
        self.diff_selection = Some(selection.clone());
        self.diff_force_full = force_full;
        self.diff_seq = self.diff_seq.wrapping_add(1);
        let seq = self.diff_seq;
        self.diff_loading = true;
        self.diff_error = None;
        self.diff_state = None;
        self.diff_meta = None;
        self.diff_raw = None;
        self.hunk_rows.clear();
        self.hunk_sizes = Rc::new(Vec::new());
        self.hunk_word_highlights = Arc::new(BTreeMap::new());
        self.image_diff = None;
        self.image_diff_error = None;
        self.image_diff_seq = self.image_diff_seq.wrapping_add(1);

        let image_path = match &selection {
            DiffSelection::Commit { path, .. }
            | DiffSelection::Staged(path)
            | DiffSelection::Unstaged(path)
            | DiffSelection::Untracked(path) => path.clone(),
        };
        if corallum_core::tree::is_supported_image(&image_path) {
            self.load_image_diff(&selection, cx);
        } else {
            self.image_diff_loading = false;
        }

        let runner = AppState::runner(cx);
        let root = self.repo.read(cx).root.clone();
        let known_parent: Option<Option<String>> = match &selection {
            DiffSelection::Commit { commit_id, .. } => self
                .commit_detail
                .as_ref()
                .filter(|d| &d.id == commit_id)
                .map(|d| d.parent_ids.first().cloned()),
            _ => None,
        };
        let known_change: Option<(FileDiffStatus, Option<String>)> = match &selection {
            DiffSelection::Commit { commit_id, path }
                if self.selected_commit.as_deref() == Some(commit_id.as_str()) =>
            {
                self.commit_changes
                    .iter()
                    .find(|c| &c.path == path)
                    .map(|c| (c.status, c.old_path.clone()))
            }
            _ => None,
        };
        let options = if force_full {
            DiffOptions::force_full()
        } else {
            DiffOptions::new()
        };
        let gix_cache = AppState::gix_cache(cx);
        let repo_key = self.repo.read(cx).repo_key.clone();
        cx.spawn(async move |this, cx| {
            let selection_bg = selection.clone();
            let result = cx
                .background_executor()
                .spawn(async move {
                    let mut diff_span = corallum_core::perf_log::PerfSpan::start(
                        "diff",
                        format!("load_diff(force_full={force_full})"),
                    );
                    let file_diff = match selection_bg {
                        DiffSelection::Commit { commit_id, path } => {
                            diff_span.set_detail(format!(
                                "commit={} path={}",
                                &commit_id[..commit_id.len().min(7)],
                                path
                            ));
                            let parent_ref = known_parent.as_ref().map(|opt| opt.as_deref());
                            let change_hint = known_change
                                .as_ref()
                                .map(|(status, old)| (*status, old.as_deref()));
                            let is_rename_or_copy = change_hint.is_some_and(|(st, _)| {
                                matches!(st, FileDiffStatus::Renamed | FileDiffStatus::Copied)
                            });
                            let gix_try = if !is_rename_or_copy {
                                gix_cache
                                    .get_or_open(&repo_key, &root)
                                    .ok()
                                    .and_then(|gix| {
                                        diff::commit_file_diff_gix(
                                            &gix, &commit_id, &path, &options,
                                        )
                                        .ok()
                                        .flatten()
                                    })
                            } else {
                                None
                            };
                            match gix_try {
                                Some(fast) => Ok(fast),
                                None => diff::commit_file_diff_with_hints(
                                    &runner,
                                    &root,
                                    &commit_id,
                                    &path,
                                    parent_ref,
                                    change_hint,
                                    &options,
                                ),
                            }
                        }
                        DiffSelection::Staged(path) => {
                            diff_span.set_detail(format!("staged path={path}"));
                            diff::staged_file_diff(&runner, &root, &path, &options)
                        }
                        DiffSelection::Unstaged(path) => {
                            diff_span.set_detail(format!("unstaged path={path}"));
                            diff::unstaged_file_diff(&runner, &root, &path, &options)
                        }
                        DiffSelection::Untracked(path) => {
                            diff_span.set_detail(format!("untracked path={path}"));
                            diff::untracked_file_diff(&root, &path, &options)
                        }
                    }
                    .map_err(|err| err.to_string())?;
                    drop(diff_span);
                    let _parse_span = corallum_core::perf_log::PerfSpan::start_threshold(
                        "diff",
                        "parse_diff_in_background",
                        5.0,
                    );
                    Ok::<_, String>(parse_diff_in_background(file_diff))
                })
                .await;
            let _ = this.update(cx, |this, cx| {
                if this.diff_seq != seq {
                    return;
                }
                this.diff_loading = false;
                match result {
                    Ok((file_diff, files, meta)) => {
                        this.apply_loaded_diff(file_diff, files, meta, cx)
                    }
                    Err(err) => {
                        this.diff_error = Some(err);
                    }
                }
                cx.notify();
            });
        })
        .detach();
    }

    fn apply_loaded_diff(
        &mut self,
        file_diff: FileDiff,
        files: Vec<gpui_kit::component::diff::DiffFile>,
        meta: DiffMeta,
        cx: &mut Context<Self>,
    ) {
        let state = if files.is_empty() {
            None
        } else {
            let mode = self.diff_mode;
            let state = cx.new(|cx| DiffState::new(files, cx));
            if mode != DiffMode::Unified {
                state.update(cx, |state, cx| state.set_mode(mode, cx));
            }
            Some(state)
        };

        let (hunk_rows, hunk_sizes) = hunk_view::build_hunk_index(&file_diff);
        let hunk_word_highlights = hunk_view::build_hunk_word_highlights(&file_diff);
        self.diff_raw = Some(Arc::new(file_diff));
        self.hunk_rows = hunk_rows;
        self.hunk_sizes = hunk_sizes;
        self.hunk_word_highlights = hunk_word_highlights;
        self.diff_meta = Some(meta);
        self.diff_state = state;
        self.diff_error = None;
        self.selected_hunk_lines.clear();
        self.last_line_anchor = None;
    }

    /// Toggle between Unified and Split (side-by-side) diff layout.
    pub fn toggle_diff_mode(&mut self, cx: &mut Context<Self>) {
        let next = match self.diff_mode {
            DiffMode::Unified => DiffMode::Split,
            DiffMode::Split => DiffMode::Unified,
            _ => DiffMode::Unified,
        };
        self.diff_mode = next;
        if let Some(state) = &self.diff_state {
            state.update(cx, |state, cx| state.set_mode(next, cx));
        }
        cx.notify();
    }

    fn set_busy(&mut self, label: Option<&str>, cx: &mut Context<Self>) {
        self.busy_label = label.map(str::to_string);
        if label.is_none() {
            self.progress = None;
        }
        cx.notify();
    }

    fn render_toolbar(&mut self, cx: &mut Context<Self>) -> AnyElement {
        let theme = cx.theme();
        let border = theme.border;
        let muted = theme.muted;
        let muted_fg = theme.muted_foreground;
        let primary = theme.primary;
        let primary_fg = theme.primary_foreground;
        let danger = theme.danger;

        let (name, head_label, ahead, behind, dirty, error, loaded) = {
            let repo = self.repo.read(cx);
            (
                repo.display_name(),
                repo.head_label(),
                repo.status.branch.ahead,
                repo.status.branch.behind,
                repo.status.total_changes(),
                repo.last_error.clone(),
                repo.loaded_once,
            )
        };
        let lang = AppState::language(cx);
        let busy = self.busy_label.is_some();
        let refresh_btn = Button::new("repo-refresh")
            .ghost()
            .compact()
            .icon(widgets::btn_icon("icons/refresh-cw.svg"))
            .label(if busy {
                crate::i18n::tr(lang, "同步中…", "Syncing…")
            } else {
                crate::i18n::tr(lang, "刷新", "Refresh")
            })
            .tooltip(crate::i18n::tr(
                lang,
                "重新读取工作区状态、分支、提交图、Stash 与子模块",
                "Refresh working tree status, branches, graph, stashes, and submodules",
            ))
            .loading(busy)
            .on_click(cx.listener(|this, _, _window, cx| {
                this.repo
                    .update(cx, |repo, cx| repo.refresh(RefreshScope::ALL, cx));
            }));
        let fetch_btn = Button::new("repo-fetch")
            .ghost()
            .compact()
            .icon(widgets::btn_icon("icons/cloud-download.svg"))
            .label("Fetch")
            .tooltip(crate::i18n::tr(
                lang,
                "从远程仓库拉取最新提交与引用（不修改本地工作区）",
                "Fetch latest commits and refs from remote without modifying working tree",
            ))
            .loading(busy)
            .on_click(cx.listener(|this, _, _window, cx| this.run_remote_op(RemoteOp::Fetch, cx)));
        let pull_btn = Button::new("repo-pull")
            .ghost()
            .compact()
            .icon(widgets::btn_icon("icons/arrow-down-to-line.svg"))
            .label("Pull")
            .tooltip(crate::i18n::tr(
                lang,
                "从远程仓库拉取并合并到当前分支",
                "Fetch and integrate remote changes into the current branch",
            ))
            .loading(busy)
            .on_click(cx.listener(|this, _, _window, cx| this.run_remote_op(RemoteOp::Pull, cx)));
        let push_btn = Button::new("repo-push")
            .ghost()
            .compact()
            .icon(widgets::btn_icon("icons/arrow-up-from-line.svg"))
            .label("Push")
            .tooltip(crate::i18n::tr(
                lang,
                "将当前分支的本地提交推送到远程仓库",
                "Push local commits on the current branch to remote",
            ))
            .loading(busy)
            .on_click(cx.listener(|this, _, _window, cx| this.run_remote_op(RemoteOp::Push, cx)));
        let reveal_btn = Button::new("repo-reveal")
            .ghost()
            .compact()
            .icon(widgets::btn_icon("icons/folder-open.svg"))
            .label(crate::i18n::t(lang, "toolbar.reveal"))
            .tooltip(crate::i18n::tr(
                lang,
                "在资源管理器中显示",
                "Reveal in file manager",
            ))
            .on_click(cx.listener(|this, _, _window, cx| {
                let root = this.repo.read(cx).root.clone();
                let platform = AppState::platform(cx);
                if let Err(err) = platform.reveal_in_file_manager(&root) {
                    this.notice = Some((format!("打开资源管理器失败：{err}"), true));
                }
                cx.notify();
            }));
        let terminal_btn = Button::new("repo-terminal")
            .ghost()
            .compact()
            .icon(widgets::btn_icon("icons/terminal.svg"))
            .label(crate::i18n::t(lang, "toolbar.terminal"))
            .tooltip(crate::i18n::tr(lang, "在终端中打开", "Open in terminal"))
            .on_click(cx.listener(|this, _, _window, cx| {
                let root = this.repo.read(cx).root.clone();
                let platform = AppState::platform(cx);
                if let Err(err) = platform.open_in_terminal(&root) {
                    this.notice = Some((format!("打开终端失败：{err}"), true));
                }
                cx.notify();
            }));

        let branch_chip = h_flex()
            .px_1p5()
            .py_0p5()
            .gap_1()
            .items_center()
            .rounded_none()
            .border_1()
            .border_color(border)
            .text_xs()
            .font_weight(FontWeight::MEDIUM)
            .text_color(cx.theme().foreground)
            .child(
                widgets::btn_icon("icons/git-branch.svg")
                    .size(px(12.))
                    .text_color(primary),
            )
            .child(head_label);

        let mut bar = h_flex()
            .w_full()
            .flex_shrink_0()
            .px_3()
            .py_1p5()
            .gap_2()
            .items_center()
            .border_b_1()
            .border_color(border)
            .child(div().text_sm().font_weight(FontWeight::BLACK).child(name))
            .child(branch_chip);

        if ahead > 0 || behind > 0 {
            bar = bar.child(widgets::outline_chip(
                format!("⇡{ahead} ⇣{behind}"),
                border,
                muted_fg,
            ));
        }
        if dirty > 0 {
            bar = bar.child(widgets::chip(format!("● {dirty}"), primary, primary_fg));
        }
        if let Some(label) = &self.busy_label {
            bar = bar.child(div().text_xs().text_color(muted_fg).child(label.clone()));
        }
        if let Some(progress) = &self.progress {
            bar = bar.child(div().text_xs().text_color(muted_fg).child(progress.clone()));
        }
        let more_btn = Button::new("repo-more-tools")
            .ghost()
            .compact()
            .icon(widgets::btn_icon(if self.repo_tools_open {
                "icons/chevron-up.svg"
            } else {
                "icons/chevron-down.svg"
            }))
            .label(crate::i18n::t(lang, "toolbar.more"))
            .tooltip(crate::i18n::tr(
                lang,
                "展开或收起低频工具栏（Git Flow、LFS、补丁、归档）",
                "Expand or collapse secondary tools (Git Flow, LFS, patch, archive)",
            ))
            .on_click(cx.listener(|this, _, _window, cx| {
                this.repo_tools_open = !this.repo_tools_open;
                cx.notify();
            }));

        bar = bar
            .child(div().flex_1())
            .when_some(
                self.repo
                    .read(cx)
                    .peek_undo()
                    .map(|u| u.label().to_string()),
                |row, undo_label| {
                    row.child(
                        Button::new("repo-undo")
                            .ghost()
                            .compact()
                            .icon(widgets::btn_icon("icons/undo-2.svg"))
                            .label(crate::i18n::tr(lang, "撤销", "Undo"))
                            .tooltip(match lang {
                                corallum_workspace::AppLanguage::ZhCn => {
                                    format!("撤销上次操作：{undo_label}（Ctrl+Z）")
                                }
                                corallum_workspace::AppLanguage::EnUs => {
                                    format!("Undo last action: {undo_label} (Ctrl+Z)")
                                }
                            })
                            .on_click(cx.listener(|this, _, window, cx| {
                                this.execute_undo(window, cx);
                            })),
                    )
                    .child(widgets::toolbar_divider(border))
                },
            )
            .child(refresh_btn)
            .child(fetch_btn)
            .child(pull_btn)
            .child(push_btn)
            .child(widgets::toolbar_divider(border));
        let toolbar_plugins =
            crate::plugin_bridge::mounted_commands(cx, corallum_plugin::PluginMountPoint::Toolbar);
        let bar = bar
            .child(reveal_btn)
            .child(terminal_btn)
            .when(!toolbar_plugins.is_empty(), |row| {
                let mut r = row.child(widgets::toolbar_divider(border));
                for cmd in toolbar_plugins {
                    let pid = cmd.plugin_id.clone();
                    let cid = cmd.command_id.clone();
                    let view = cx.entity();
                    r = r.child(
                        Button::new(format!("tb-plug:{}:{}:{pid}:{cid}", self.id, cmd.title))
                            .ghost()
                            .compact()
                            .label(cmd.title.clone())
                            .on_click(move |_, window, cx| {
                                crate::plugin_bridge::invoke_from_repo_view(
                                    view.clone(),
                                    pid.clone(),
                                    cid.clone(),
                                    None,
                                    None,
                                    None,
                                    window,
                                    cx,
                                );
                            }),
                    );
                }
                r
            })
            .child(
                div()
                    .border_b_2()
                    .border_color(if self.repo_tools_open {
                        primary
                    } else {
                        Hsla::transparent_black()
                    })
                    .child(more_btn),
            );

        let mut container = v_flex().w_full().child(bar);
        if self.repo_tools_open {
            let patch_btn = Button::new("repo-apply-patch")
                .ghost()
                .compact()
                .icon(widgets::btn_icon("icons/file-diff.svg"))
                .label(crate::i18n::tr(lang, "应用补丁", "Apply Patch"))
                .tooltip(crate::i18n::tr(
                    lang,
                    "使用 git am 将 .patch 补丁文件应用到当前分支",
                    "Apply a .patch file using git am",
                ))
                .on_click(cx.listener(|_this, _, window, cx| {
                    let entity = cx.entity();
                    dialogs::prompt_input_dialog(
                        window,
                        cx,
                        "应用补丁 (git am / apply)",
                        "输入 .patch 文件路径（使用 git am 应用邮箱格式补丁）：",
                        r"例如：D:\temp\0001-feat.patch",
                        None,
                        "应用",
                        false,
                        move |raw, _window, cx| {
                            if raw.is_empty() {
                                return;
                            }
                            let path = PathBuf::from(raw);
                            entity.update(cx, |this, cx| {
                                this.run_simple_op("应用补丁", cx, move |runner, root| {
                                    patch_io::am_patch(&runner, &root, &path)
                                        .map_err(|err| err.to_string())
                                });
                            });
                        },
                    );
                }));
            let archive_btn = Button::new("repo-archive")
                .ghost()
                .compact()
                .icon(widgets::btn_icon("icons/archive.svg"))
                .label(crate::i18n::tr(lang, "导出归档", "Export Archive"))
                .tooltip(crate::i18n::tr(
                    lang,
                    "将当前选中提交（或 HEAD）导出为 Zip 归档文件",
                    "Export the selected commit (or HEAD) as a Zip archive",
                ))
                .on_click(cx.listener(|this, _, window, cx| {
                    let entity = cx.entity();
                    let rev = this
                        .selected_commit
                        .clone()
                        .unwrap_or_else(|| "HEAD".to_string());
                    let suggested = format!("{}.zip", this.repo.read(cx).display_name());
                    dialogs::prompt_input_dialog(
                        window,
                        cx,
                        "导出 Zip 归档",
                        format!("导出版本 {} 为 .zip 文件：", &rev[..rev.len().min(8)]),
                        r"例如：D:\temp\snapshot.zip",
                        Some(&suggested),
                        "导出",
                        false,
                        move |raw, _window, cx| {
                            if raw.is_empty() {
                                return;
                            }
                            let out = PathBuf::from(raw);
                            let rev = rev.clone();
                            entity.update(cx, |this, cx| {
                                this.run_simple_op("导出归档", cx, move |runner, root| {
                                    patch_io::export_archive(
                                        &runner,
                                        &root,
                                        &rev,
                                        ArchiveFormat::Zip,
                                        &out,
                                    )
                                    .map_err(|err| err.to_string())
                                });
                            });
                        },
                    );
                }));
            let flow_btn = Button::new("repo-git-flow")
                .ghost()
                .compact()
                .icon(widgets::btn_icon("icons/workflow.svg"))
                .label("Git Flow")
                .tooltip(crate::i18n::tr(
                    lang,
                    "打开 Git Flow 分支工作流对话框（Feature / Release / Hotfix）",
                    "Open Git Flow workflow dialog (Feature / Release / Hotfix)",
                ))
                .on_click(cx.listener(|this, _, window, cx| {
                    this.open_git_flow_dialog(window, cx);
                }));
            let lfs_btn = Button::new("repo-lfs")
                .ghost()
                .compact()
                .icon(widgets::btn_icon("icons/database.svg"))
                .label("LFS")
                .tooltip(crate::i18n::tr(
                    lang,
                    "打开 Git LFS 管理对话框（状态、追踪规则与文件锁）",
                    "Open Git LFS manager (status, tracking rules, and locks)",
                ))
                .on_click(cx.listener(|this, _, window, cx| {
                    this.open_lfs_dialog(window, cx);
                }));
            container = container.child(
                h_flex()
                    .w_full()
                    .flex_shrink_0()
                    .px_3()
                    .py_1()
                    .gap_1()
                    .items_center()
                    .border_b_1()
                    .border_color(border)
                    .bg(muted.opacity(0.45))
                    .child(div().flex_1())
                    .child(flow_btn)
                    .child(lfs_btn)
                    .child(widgets::toolbar_divider(border))
                    .child(patch_btn)
                    .child(archive_btn),
            );
        }

        // In-progress operation banner (Merge / Rebase / Cherry-pick / Revert / Bisect).
        let (operation, conflict_count, git_dir) = {
            let repo = self.repo.read(cx);
            (
                repo.operation.clone(),
                repo.status.conflicted.len(),
                repo.git_dir.clone(),
            )
        };
        if let Some(op_info) = operation {
            let lang = AppState::language(cx);
            let step_text = match (op_info.step, op_info.total_steps) {
                (Some(s), Some(t)) => format!("（第 {s} / {t} 步）"),
                _ => String::new(),
            };
            let banner_text = format!(
                "{} 进行中{step_text} — {} 个冲突文件",
                op_info.state.badge_label(),
                conflict_count
            );
            let git_cont = git_dir.clone();
            let git_skip = git_dir.clone();
            let git_abort = git_dir.clone();
            let supports_skip = matches!(
                op_info.state,
                RepoOperationState::Rebasing
                    | RepoOperationState::CherryPicking
                    | RepoOperationState::Reverting
            );
            let supports_continue = op_info.state != RepoOperationState::Bisecting;
            let mut banner = h_flex()
                .w_full()
                .px_3()
                .py_1()
                .gap_2()
                .items_center()
                .border_b_1()
                .border_color(danger.opacity(0.6))
                .bg(danger.opacity(0.14))
                .child(widgets::chip(
                    op_info.state.badge_label(),
                    danger,
                    primary_fg,
                ))
                .child(
                    div()
                        .flex_1()
                        .text_xs()
                        .font_weight(FontWeight::SEMIBOLD)
                        .child(banner_text),
                );
            if op_info.state == RepoOperationState::Bisecting {
                banner = banner
                    .child(
                        Button::new("bisect-good")
                            .primary()
                            .compact()
                            .label("Good")
                            .tooltip("标记当前 Bisect 提交为正常（git bisect good）")
                            .on_click(cx.listener(|this, _, _window, cx| {
                                this.run_simple_op("Bisect Good", cx, |runner, root| {
                                    bisect::bisect_good(&runner, &root, None)
                                        .map(|_| ())
                                        .map_err(|e| e.to_string())
                                });
                            })),
                    )
                    .child(
                        Button::new("bisect-bad")
                            .outline()
                            .compact()
                            .label("Bad")
                            .tooltip("标记当前 Bisect 提交为异常（git bisect bad）")
                            .on_click(cx.listener(|this, _, _window, cx| {
                                this.run_simple_op("Bisect Bad", cx, |runner, root| {
                                    bisect::bisect_bad(&runner, &root, None)
                                        .map(|_| ())
                                        .map_err(|e| e.to_string())
                                });
                            })),
                    )
                    .child(
                        Button::new("bisect-skip")
                            .outline()
                            .compact()
                            .label("Skip")
                            .tooltip("跳过当前难以判断的 Bisect 提交（git bisect skip）")
                            .on_click(cx.listener(|this, _, _window, cx| {
                                this.run_simple_op("Bisect Skip", cx, |runner, root| {
                                    bisect::bisect_skip(&runner, &root, None)
                                        .map(|_| ())
                                        .map_err(|e| e.to_string())
                                });
                            })),
                    );
            }
            if supports_continue {
                banner = banner.child(
                    Button::new("op-continue")
                        .primary()
                        .compact()
                        .label(i18n::t(lang, "op.continue"))
                        .tooltip("继续执行当前暂停的合并/变基/拣选/回退操作")
                        .on_click(cx.listener(move |this, _, _window, cx| {
                            let git_dir = git_cont.clone();
                            this.run_simple_op("Continue", cx, move |runner, root| {
                                advanced_ops::continue_operation(&runner, &root, &git_dir)
                                    .map(|_| ())
                                    .map_err(|err| err.to_string())
                            });
                        })),
                );
            }
            if supports_skip {
                banner = banner.child(
                    Button::new("op-skip")
                        .outline()
                        .compact()
                        .label(i18n::t(lang, "op.skip"))
                        .tooltip("跳过当前冲突提交并继续后续步骤")
                        .on_click(cx.listener(move |this, _, _window, cx| {
                            let git_dir = git_skip.clone();
                            this.run_simple_op("Skip", cx, move |runner, root| {
                                advanced_ops::skip_operation(&runner, &root, &git_dir)
                                    .map(|_| ())
                                    .map_err(|err| err.to_string())
                            });
                        })),
                );
            }
            banner = banner.child(
                Button::new("op-abort")
                    .outline()
                    .compact()
                    .label(i18n::t(lang, "op.abort"))
                    .tooltip("中止当前进行中的操作并尽量恢复到开始前状态")
                    .on_click(cx.listener(move |this, _, _window, cx| {
                        let git_dir = git_abort.clone();
                        this.run_simple_op("Abort", cx, move |runner, root| {
                            advanced_ops::abort_operation(&runner, &root, &git_dir)
                                .map_err(|err| err.to_string())
                        });
                    })),
            );
            container = container.child(banner);
        }

        if let Some(err) = error {
            let err_copy = format!("仓库刷新错误：{err}");
            let copy_err_btn = Button::new("repo-refresh-error-copy")
                .ghost()
                .compact()
                .icon(widgets::btn_icon("icons/copy.svg"))
                .label(crate::i18n::tr(lang, "复制", "Copy"))
                .tooltip(crate::i18n::tr(
                    lang,
                    "复制刷新错误信息到剪贴板",
                    "Copy refresh error message to clipboard",
                ))
                .on_click(move |_, _window, cx| {
                    cx.write_to_clipboard(ClipboardItem::new_string(err_copy.clone()));
                });
            container =
                container.child(
                    h_flex()
                        .w_full()
                        .px_3()
                        .py_1()
                        .gap_2()
                        .items_center()
                        .border_b_1()
                        .border_color(border)
                        .child(div().flex_1().min_w_0().text_xs().text_color(danger).child(
                            format!(
                                "{}: {err}",
                                crate::i18n::tr(lang, "仓库刷新错误", "Refresh error")
                            ),
                        ))
                        .child(copy_err_btn),
                );
        }
        if let Some((message, is_error)) = &self.notice {
            let color = if *is_error { danger } else { theme.success };
            let text = message.clone();
            let text_copy = message.clone();
            let copy_btn = Button::new("repo-notice-copy")
                .ghost()
                .compact()
                .icon(widgets::btn_icon("icons/copy.svg"))
                .label(crate::i18n::tr(lang, "复制", "Copy"))
                .tooltip(crate::i18n::tr(
                    lang,
                    "复制当前提示/错误信息到剪贴板",
                    "Copy this notice or error message to clipboard",
                ))
                .on_click(move |_, _window, cx| {
                    cx.write_to_clipboard(ClipboardItem::new_string(text_copy.clone()));
                });
            let dismiss = Button::new("repo-notice-dismiss")
                .ghost()
                .compact()
                .label("×")
                .tooltip(crate::i18n::tr(lang, "关闭此提示信息", "Dismiss notice"))
                .on_click(cx.listener(|this, _, _window, cx| {
                    this.notice = None;
                    cx.notify();
                }));
            container = container.child(
                h_flex()
                    .w_full()
                    .px_3()
                    .py_1()
                    .gap_2()
                    .items_center()
                    .border_b_1()
                    .border_color(border)
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .text_xs()
                            .text_color(color)
                            .child(text),
                    )
                    .child(copy_btn)
                    .child(dismiss),
            );
        }
        if !loaded {
            container = container.child(
                h_flex().w_full().px_3().py_1().child(
                    div()
                        .text_xs()
                        .text_color(muted_fg)
                        .child("正在读取仓库数据…"),
                ),
            );
        }
        container.into_any_element()
    }

    fn render_center(&mut self, cx: &mut Context<Self>) -> AnyElement {
        let theme = cx.theme();
        let border = theme.border;
        let fg = theme.foreground;

        let (dirty, commits_len, has_more) = {
            let repo = self.repo.read(cx);
            (
                repo.status.total_changes(),
                repo.commits.len(),
                repo.next_cursor.is_some(),
            )
        };
        let primary = theme.primary;
        let muted_fg = theme.muted_foreground;
        let lang = AppState::language(cx);
        let graph_label = if has_more {
            format!("{} ({commits_len}+)", crate::i18n::t(lang, "tab.graph"))
        } else {
            format!("{} ({commits_len})", crate::i18n::t(lang, "tab.graph"))
        };
        let changes_label = if dirty > 0 {
            format!("{} ({dirty})", crate::i18n::t(lang, "tab.changes"))
        } else {
            crate::i18n::t(lang, "tab.changes").to_string()
        };
        let filter_active = self.filter_open || self.filter_results.is_some();

        let header = h_flex()
            .w_full()
            .px_2()
            .gap_1()
            .items_center()
            .border_b_1()
            .border_color(border)
            .child(
                widgets::underline_tab(
                    "center-mode-graph",
                    graph_label,
                    self.center_mode == CenterMode::Graph,
                    primary,
                    fg,
                    muted_fg,
                )
                .on_click(cx.listener(|this, _, _window, cx| {
                    this.set_center_mode(CenterMode::Graph, cx);
                })),
            )
            .child(
                widgets::underline_tab(
                    "center-mode-changes",
                    changes_label,
                    self.center_mode == CenterMode::Changes,
                    primary,
                    fg,
                    muted_fg,
                )
                .on_click(cx.listener(|this, _, _window, cx| {
                    this.set_center_mode(CenterMode::Changes, cx);
                })),
            )
            .child(
                widgets::underline_tab(
                    "center-mode-reflog",
                    "Reflog",
                    self.center_mode == CenterMode::Reflog,
                    primary,
                    fg,
                    muted_fg,
                )
                .on_click(cx.listener(|this, _, _window, cx| {
                    this.set_center_mode(CenterMode::Reflog, cx);
                })),
            )
            .child(
                widgets::underline_tab(
                    "center-mode-stats",
                    crate::i18n::t(lang, "tab.stats"),
                    self.center_mode == CenterMode::Stats,
                    primary,
                    fg,
                    muted_fg,
                )
                .on_click(cx.listener(|this, _, _window, cx| {
                    this.set_center_mode(CenterMode::Stats, cx);
                })),
            )
            .when(self.merge_view.is_some(), |row| {
                row.child(
                    widgets::underline_tab(
                        "center-mode-merge",
                        "三方合并",
                        self.center_mode == CenterMode::Merge,
                        primary,
                        fg,
                        muted_fg,
                    )
                    .on_click(cx.listener(|this, _, _window, cx| {
                        this.set_center_mode(CenterMode::Merge, cx);
                    })),
                )
            })
            .when(self.rebase_state.is_some(), |row| {
                row.child(
                    widgets::underline_tab(
                        "center-mode-irb",
                        "交互 Rebase",
                        self.center_mode == CenterMode::InteractiveRebase,
                        primary,
                        fg,
                        muted_fg,
                    )
                    .on_click(cx.listener(|this, _, _window, cx| {
                        this.set_center_mode(CenterMode::InteractiveRebase, cx);
                    })),
                )
            })
            .child(div().flex_1())
            .when(self.center_mode == CenterMode::Graph, |row| {
                let btn = if filter_active {
                    Button::new(format!("center-filter-toggle:{}", self.id)).outline()
                } else {
                    Button::new(format!("center-filter-toggle:{}", self.id)).ghost()
                };
                row.child(
                    btn.compact()
                        .label(crate::i18n::tr(lang, "筛选", "Filter"))
                        .tooltip(crate::i18n::tr(
                            lang,
                            "展开或折叠提交图搜索与筛选栏",
                            "Toggle the commit graph search and filter bar",
                        ))
                        .on_click(cx.listener(|this, _, _window, cx| {
                            this.filter_open = !this.filter_open;
                            cx.notify();
                        })),
                )
            });

        let body = match self.center_mode {
            CenterMode::Graph => self.render_graph(cx),
            CenterMode::Changes => self.render_changes(cx),
            CenterMode::Reflog => self.render_reflog(cx),
            CenterMode::Stats => self.render_stats_view(cx),
            CenterMode::Merge => self.render_merge_view(cx),
            CenterMode::InteractiveRebase => self.render_interactive_rebase(cx),
        };

        v_flex()
            .size_full()
            .min_h_0()
            .min_w_0()
            .bg(cx.theme().background)
            .text_color(fg)
            .child(header)
            .child(body)
            .into_any_element()
    }
}

impl Render for RepoView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let _render_span =
            corallum_core::perf_log::PerfSpan::start_threshold("render", "RepoView::render", 8.0);
        let bg = cx.theme().background;
        let fg = cx.theme().foreground;
        let context_menu = self.render_commit_context_menu(window, cx);

        div()
            .relative()
            .size_full()
            .min_h_0()
            .child(
                v_flex()
                    .size_full()
                    .min_h_0()
                    .bg(bg)
                    .text_color(fg)
                    .child(self.render_toolbar(cx))
                    .child(
                        div().w_full().flex_1().min_h_0().child(
                            h_resizable(("repo-panes", self.id))
                                .child(
                                    resizable_panel()
                                        .size(px(268.))
                                        .size_range(px(180.)..px(420.))
                                        .child(self.render_sidebar(cx)),
                                )
                                .child(resizable_panel().child(self.render_center(cx)))
                                .child(
                                    resizable_panel()
                                        .size(px(480.))
                                        .size_range(px(300.)..px(900.))
                                        .child(self.render_inspector(cx)),
                                ),
                        ),
                    ),
            )
            .when_some(context_menu, |root, menu| root.child(menu))
    }
}

/// Remote synchronization operations triggered from the toolbar.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RemoteOp {
    Fetch,
    Pull,
    Push,
}

impl RepoView {
    /// Run a blocking Git operation on the background executor, then refresh
    /// the whole repository and surface success/failure as an inline notice.
    fn load_image_diff(&mut self, selection: &DiffSelection, cx: &mut Context<Self>) {
        self.image_diff_loading = true;
        self.image_diff_error = None;
        self.image_diff = None;
        let seq = self.image_diff_seq;
        let source = match selection {
            DiffSelection::Commit { commit_id, path } => {
                corallum_core::tree::ImageDiffSource::Commit {
                    commit_id: commit_id.clone(),
                    path: path.clone(),
                }
            }
            DiffSelection::Staged(path) => {
                corallum_core::tree::ImageDiffSource::Staged(path.clone())
            }
            DiffSelection::Unstaged(path) => {
                corallum_core::tree::ImageDiffSource::Unstaged(path.clone())
            }
            DiffSelection::Untracked(path) => {
                corallum_core::tree::ImageDiffSource::Untracked(path.clone())
            }
        };
        let runner = AppState::runner(cx);
        let gix_cache = AppState::gix_cache(cx);
        let (root, key) = {
            let repo = self.repo.read(cx);
            (repo.root.clone(), repo.repo_key.clone())
        };
        cx.spawn(async move |this, cx| {
            let result = cx
                .background_executor()
                .spawn(async move {
                    let gix = gix_cache
                        .get_or_open(&key, &root)
                        .map_err(|err| err.to_string())?;
                    corallum_core::tree::load_image_diff_pair(
                        &runner,
                        &gix,
                        &root,
                        &source,
                        corallum_core::tree::DEFAULT_MAX_IMAGE_BYTES,
                    )
                    .map_err(|err| err.to_string())
                })
                .await;
            let _ = this.update(cx, |this, cx| {
                if this.image_diff_seq != seq {
                    return;
                }
                this.image_diff_loading = false;
                match result {
                    Ok(pair) => {
                        this.image_diff = Some(image_diff::ImageDiffState::from_pair(pair));
                    }
                    Err(err) => {
                        this.image_diff_error = Some(err);
                    }
                }
                cx.notify();
            });
        })
        .detach();
    }

    /// Record an undoable action on this repository's Undo stack when `task`
    /// succeeds.
    pub fn run_simple_op_with_undo<F>(
        &mut self,
        label: &str,
        undo: Option<crate::repo_entity::UndoAction>,
        cx: &mut Context<Self>,
        task: F,
    ) where
        F: FnOnce(Arc<corallum_core::cli::CliRunner>, std::path::PathBuf) -> Result<(), String>
            + Send
            + 'static,
    {
        if self.busy_label.is_some() {
            return;
        }
        self.set_busy(Some(&format!("{label} 中…")), cx);
        self.notice = None;
        let runner = AppState::runner(cx);
        let root = self.repo.read(cx).root.clone();
        let label_owned = label.to_string();
        cx.spawn(async move |this, cx| {
            let result = cx
                .background_executor()
                .spawn(async move { task(runner, root) })
                .await;
            let _ = this.update(cx, |this, cx| {
                this.busy_label = None;
                this.progress = None;
                match result {
                    Ok(()) => {
                        if let Some(action) = undo {
                            this.repo.update(cx, |repo, _| repo.push_undo(action));
                        }
                        this.notice = Some((format!("{label_owned} 成功"), false));
                    }
                    Err(err) => this.notice = Some((format!("{label_owned} 失败：{err}"), true)),
                }
                this.repo.update(cx, |repo, cx| {
                    repo.refresh(RefreshScope::ALL, cx);
                });
                cx.notify();
            });
        })
        .detach();
    }

    /// Pop and revert the most recent reversible Git operation recorded on the
    /// active repository's Undo stack.
    pub fn execute_undo(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.busy_label.is_some() {
            return;
        }
        let Some(action) = self.repo.update(cx, |repo, _| repo.pop_undo()) else {
            self.notice = Some(("没有可撤销的 Git 操作".to_string(), false));
            cx.notify();
            return;
        };
        let label = action.label().to_string();
        match action {
            crate::repo_entity::UndoAction::RestoreHead {
                prev_oid,
                hard,
                label: act_label,
            } => {
                if hard {
                    let entity = cx.entity();
                    let short = prev_oid[..prev_oid.len().min(7)].to_string();
                    dialogs::confirm_dialog(
                        window,
                        cx,
                        format!("撤销：{act_label}"),
                        format!(
                            "将使用 git reset --mixed 恢复 HEAD 至 {short}（保留工作区未提交文件），确定继续吗？"
                        ),
                        "确定撤销",
                        false,
                        move |_, _, cx| {
                            let oid = prev_oid.clone();
                            let lbl = act_label.clone();
                            entity.update(cx, |this, cx| {
                                this.run_simple_op(
                                    &format!("撤销 {lbl}"),
                                    cx,
                                    move |runner, root| {
                                        corallum_core::advanced_ops::reset(
                                            &runner,
                                            &root,
                                            &oid,
                                            corallum_core::advanced_ops::ResetMode::Mixed,
                                        )
                                        .map_err(|e| e.to_string())
                                    },
                                );
                            });
                        },
                    );
                } else {
                    self.run_simple_op(&format!("撤销 {label}"), cx, move |runner, root| {
                        corallum_core::advanced_ops::reset(
                            &runner,
                            &root,
                            &prev_oid,
                            corallum_core::advanced_ops::ResetMode::Soft,
                        )
                        .map_err(|e| e.to_string())
                    });
                }
            }
            crate::repo_entity::UndoAction::CheckoutBack { prev_ref, .. } => {
                self.run_simple_op(&format!("撤销 {label}"), cx, move |runner, root| {
                    ops::checkout_branch(&runner, &root, &prev_ref).map_err(|e| e.to_string())
                });
            }
            crate::repo_entity::UndoAction::UnstagePaths { paths, .. } => {
                let unborn = self.repo.read(cx).head_oid().is_none();
                self.run_simple_op_scoped(
                    &format!("撤销 {label}"),
                    RefreshScope::STATUS,
                    cx,
                    move |runner, root| {
                        ops::unstage_files(&runner, &root, &paths, unborn)
                            .map_err(|e| e.to_string())
                    },
                );
            }
            crate::repo_entity::UndoAction::StagePaths { paths, .. } => {
                self.run_simple_op_scoped(
                    &format!("撤销 {label}"),
                    RefreshScope::STATUS,
                    cx,
                    move |runner, root| {
                        ops::stage_files(&runner, &root, &paths).map_err(|e| e.to_string())
                    },
                );
            }
            crate::repo_entity::UndoAction::RecreateBranch { name, oid, .. } => {
                self.run_simple_op(&format!("撤销 {label}"), cx, move |runner, root| {
                    ops::create_branch(&runner, &root, &name, Some(&oid)).map_err(|e| e.to_string())
                });
            }
            crate::repo_entity::UndoAction::PopStash { .. } => {
                self.run_simple_op(&format!("撤销 {label}"), cx, move |runner, root| {
                    ops::stash_pop(&runner, &root, 0).map_err(|e| e.to_string())
                });
            }
        }
    }

    pub fn run_simple_op<F>(&mut self, label: &str, cx: &mut Context<Self>, task: F)
    where
        F: FnOnce(Arc<corallum_core::cli::CliRunner>, std::path::PathBuf) -> Result<(), String>
            + Send
            + 'static,
    {
        self.run_simple_op_scoped(label, RefreshScope::ALL, cx, task);
    }

    /// Run a blocking Git operation on the background executor, then refresh
    /// only the specified `scope`.
    pub fn run_simple_op_scoped<F>(
        &mut self,
        label: &str,
        scope: RefreshScope,
        cx: &mut Context<Self>,
        task: F,
    ) where
        F: FnOnce(Arc<corallum_core::cli::CliRunner>, std::path::PathBuf) -> Result<(), String>
            + Send
            + 'static,
    {
        if self.busy_label.is_some() {
            return;
        }
        self.set_busy(Some(&format!("{label} 中…")), cx);
        self.notice = None;
        let runner = AppState::runner(cx);
        let root = self.repo.read(cx).root.clone();
        let label_owned = label.to_string();
        cx.spawn(async move |this, cx| {
            let result = cx
                .background_executor()
                .spawn(async move { task(runner, root) })
                .await;
            let _ = this.update(cx, |this, cx| {
                this.busy_label = None;
                this.progress = None;
                match result {
                    Ok(()) => {
                        this.notice = Some((format!("{label_owned} 成功"), false));
                        if label_owned.contains("切换") || label_owned.contains("检出") {
                            let (rp, br) = {
                                let r = this.repo.read(cx);
                                (
                                    r.root.display().to_string(),
                                    r.status.branch.branch.clone().unwrap_or_default(),
                                )
                            };
                            crate::plugin_bridge::dispatch_event(
                                corallum_plugin::PluginEventKind::BranchCheckedOut,
                                rp,
                                br,
                                String::new(),
                                String::new(),
                                Some(cx.entity()),
                                cx,
                            );
                        }
                    }
                    Err(err) => {
                        corallum_core::perf_log::app_error(
                            "op",
                            format!("{label_owned} failed: {err}"),
                        );
                        this.notice = Some((format!("{label_owned} 失败：{err}"), true));
                        let (rp, br) = {
                            let r = this.repo.read(cx);
                            (
                                r.root.display().to_string(),
                                r.status.branch.branch.clone().unwrap_or_default(),
                            )
                        };
                        crate::plugin_bridge::dispatch_event(
                            corallum_plugin::PluginEventKind::OperationFailed,
                            rp,
                            br,
                            String::new(),
                            String::new(),
                            Some(cx.entity()),
                            cx,
                        );
                    }
                }
                this.repo.update(cx, |repo, cx| repo.refresh(scope, cx));
                cx.notify();
            });
        })
        .detach();
    }

    fn run_remote_op(&mut self, op: RemoteOp, cx: &mut Context<Self>) {
        if self.busy_label.is_some() {
            return;
        }
        let label = match op {
            RemoteOp::Fetch => "Fetch",
            RemoteOp::Pull => "Pull",
            RemoteOp::Push => "Push",
        };
        self.set_busy(Some(&format!("{label} 中…")), cx);
        self.notice = None;
        self.progress = None;

        let runner = AppState::runner(cx);
        let root = self.repo.read(cx).root.clone();
        let pull_autostash = AppState::get(cx).config.config().pull_autostash;
        let (progress_tx, progress_rx) = std::sync::mpsc::channel::<String>();
        let progress_tx = Arc::new(std::sync::Mutex::new(progress_tx));

        // Foreground poller drains progress lines sent from the stderr reader
        // thread; it exits once the background task drops its sender.
        cx.spawn(async move |this, cx| {
            loop {
                loop {
                    match progress_rx.try_recv() {
                        Ok(text) => {
                            let keep_going = this
                                .update(cx, |this, cx| {
                                    if this.busy_label.is_none() {
                                        return false;
                                    }
                                    this.progress = Some(text.clone());
                                    cx.notify();
                                    true
                                })
                                .unwrap_or(false);
                            if !keep_going {
                                return;
                            }
                        }
                        Err(std::sync::mpsc::TryRecvError::Empty) => break,
                        Err(std::sync::mpsc::TryRecvError::Disconnected) => return,
                    }
                }
                cx.background_executor()
                    .timer(std::time::Duration::from_millis(40))
                    .await;
                if this.upgrade().is_none() {
                    return;
                }
            }
        })
        .detach();

        cx.spawn(async move |this, cx| {
            let token = corallum_core::cli::CancellationToken::new();
            let result = cx
                .background_executor()
                .spawn(async move {
                    let tx = Arc::clone(&progress_tx);
                    let on_progress = move |update: corallum_core::cli::GitProgress| {
                        let text = format_progress(&update);
                        if let Ok(sender) = tx.lock() {
                            let _ = sender.send(text);
                        }
                    };
                    match op {
                        RemoteOp::Fetch => {
                            ops::fetch(&runner, &root, None, Some(&token), on_progress)
                        }
                        RemoteOp::Pull => ops::pull_with_options(
                            &runner,
                            &root,
                            None,
                            pull_autostash,
                            Some(&token),
                            on_progress,
                        ),
                        RemoteOp::Push => {
                            ops::push(&runner, &root, None, None, false, Some(&token), on_progress)
                        }
                    }
                    .map_err(|err| err.to_string())
                })
                .await;
            let _ = this.update(cx, |this, cx| {
                this.busy_label = None;
                this.progress = None;
                match result {
                    Ok(()) => {
                        this.notice = Some((format!("{label} 成功"), false));
                    }
                    Err(err) => {
                        this.notice = Some((format!("{label} 失败：{err}"), true));
                    }
                }
                this.repo.update(cx, |repo, cx| {
                    repo.refresh(
                        RefreshScope::STATUS | RefreshScope::REFS | RefreshScope::GRAPH,
                        cx,
                    )
                });
                cx.notify();
            });
        })
        .detach();
    }
}

/// Parse a `FileDiff`'s raw unified patch into `gpui-component` `DiffFile`s
/// off the UI thread.
fn parse_diff_in_background(
    file_diff: FileDiff,
) -> (FileDiff, Vec<gpui_kit::component::diff::DiffFile>, DiffMeta) {
    use gpui_kit::component::diff::{DiffFile, DiffParseOptions};

    let mut parse_error = None;
    let files: Vec<DiffFile> = if file_diff.is_binary || file_diff.raw_patch.trim().is_empty() {
        Vec::new()
    } else {
        match DiffFile::parse_with(
            &file_diff.raw_patch,
            DiffParseOptions::new().truncated_hunks(file_diff.is_truncated),
        ) {
            Ok(files) => files,
            Err(err) => {
                parse_error = Some(err.to_string());
                Vec::new()
            }
        }
    };
    let is_empty = files.is_empty() && parse_error.is_none() && !file_diff.is_binary;
    let meta = DiffMeta {
        path: file_diff.display_path(),
        status: file_diff.status,
        is_binary: file_diff.is_binary,
        is_truncated: file_diff.is_truncated,
        additions: file_diff.additions(),
        deletions: file_diff.deletions(),
        is_empty,
        parse_error,
    };
    (file_diff, files, meta)
}

/// Format a [`GitProgress`](corallum_core::cli::GitProgress) for inline display.
pub fn format_progress(update: &corallum_core::cli::GitProgress) -> String {
    match update.percent {
        Some(percent) => format!("{} {}%", update.phase, percent),
        None => update.phase.clone(),
    }
}

/// Format a commit timestamp (seconds since epoch) for graph rows.
pub fn format_timestamp(seconds: i64) -> String {
    chrono::DateTime::from_timestamp(seconds, 0)
        .map(|dt| dt.format("%Y-%m-%d %H:%M").to_string())
        .unwrap_or_default()
}

/// Short human-readable label for a commit summary author.
pub fn commit_author(commit: &CommitSummary) -> String {
    commit.author_name.clone()
}
