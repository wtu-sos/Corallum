//! Fork-style left repository navigation sidebar.
//!
//! Layout mirrors Fork:
//! * Pinned quick-nav header (`Local Changes (N)`, `All Commits`)
//! * Live `Filter` search box (auto-expands matching folders)
//! * Hierarchical collapsible `/` folder trees for **Branches** and **Remotes**
//! * Clean single-line rows (zero permanent inline action buttons)
//! * Full native right-click context menus (`ContextMenuExt`) on local branches,
//!   remote branches, remotes, tags, stashes, and submodules.

use std::collections::{BTreeMap, HashSet};
use std::rc::Rc;

use gpui_kit::component::button::{Button, ButtonVariant, ButtonVariants as _};
use gpui_kit::component::input::Input;
use gpui_kit::component::menu::{ContextMenuExt as _, PopupMenuItem};
use gpui_kit::component::scroll::ScrollableElement as _;
use gpui_kit::component::{ActiveTheme as _, Icon, WindowExt as _, h_flex, v_flex, v_virtual_list};
use gpui_kit::prelude::*;
use gpui_kit::*;

use corallum_core::advanced_ops::{self, MergeOptions};
use corallum_core::cli::CliRequest;
use corallum_core::gix_repo::{HeadInfo, RefInfo};
use corallum_core::ops::{self, StashEntry};
use corallum_core::submodule::{self, SubmoduleInfo, SubmoduleState};
use corallum_workspace::RefreshScope;

use super::{CenterMode, RepoView};
use crate::app_state::AppState;
use crate::dialogs;
use crate::repo_entity::GraphBranchFilter;

const SIDEBAR_HEADER_HEIGHT: f32 = 28.;
const SIDEBAR_PINNED_HEADER_HEIGHT: f32 = 24.;
const SIDEBAR_ROW_HEIGHT: f32 = 24.;

/// Collapse state of sidebar sections and ref-folder trees.
#[derive(Debug, Clone)]
pub struct SidebarSections {
    pub local_branches: bool,
    pub remote_branches: bool,
    pub tags: bool,
    pub stashes: bool,
    pub submodules: bool,
    /// Local branch folders explicitly collapsed by the user (expanded by default).
    pub collapsed_local_folders: HashSet<String>,
    /// Remote branch folders explicitly expanded by the user (collapsed by default
    /// so repos with hundreds of remote branches stay calm and scannable).
    pub expanded_remote_folders: HashSet<String>,
    /// Currently highlighted ref key (for Fork-style row selection).
    pub selected_ref: Option<String>,
    /// Monotonic counter bumped whenever any section or folder toggle changes.
    pub sections_rev: u64,
}

impl Default for SidebarSections {
    fn default() -> Self {
        Self {
            local_branches: true,
            remote_branches: true,
            tags: true,
            stashes: true,
            submodules: true,
            collapsed_local_folders: HashSet::new(),
            expanded_remote_folders: HashSet::new(),
            selected_ref: None,
            sections_rev: 0,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct SidebarCacheKey {
    refs_revision: u64,
    meta_revision: u64,
    graph_filter_revision: u64,
    loaded_once: bool,
    filter_query: String,
    sections_rev: u64,
}

#[derive(Clone)]
enum SidebarRow {
    PinnedHeader,
    BranchesHeader {
        open: bool,
    },
    RemotesHeader {
        open: bool,
    },
    TagsHeader {
        open: bool,
    },
    StashesHeader {
        open: bool,
    },
    SubmodulesHeader {
        open: bool,
    },
    LocalFolder {
        folder: String,
        folder_path: String,
        depth: usize,
        collapsed: bool,
    },
    LocalBranch {
        leaf: String,
        branch: RefInfo,
        id_prefix: &'static str,
        depth: usize,
    },
    RemoteRoot {
        name: String,
        fetch_url: String,
        expanded: bool,
    },
    RemoteFolder {
        remote_name: String,
        folder: String,
        folder_path: String,
        depth: usize,
        expanded: bool,
    },
    RemoteBranch {
        leaf: String,
        full_name: String,
        default_local_name: String,
        target_oid: Option<String>,
        id_prefix: &'static str,
        depth: usize,
    },
    Tag(RefInfo),
    Stash(StashEntry),
    Submodule(SubmoduleInfo),
    Empty(&'static str),
}

impl SidebarRow {
    fn height(&self) -> f32 {
        match self {
            SidebarRow::PinnedHeader => SIDEBAR_PINNED_HEADER_HEIGHT,
            SidebarRow::BranchesHeader { .. }
            | SidebarRow::RemotesHeader { .. }
            | SidebarRow::TagsHeader { .. }
            | SidebarRow::StashesHeader { .. }
            | SidebarRow::SubmodulesHeader { .. } => SIDEBAR_HEADER_HEIGHT,
            _ => SIDEBAR_ROW_HEIGHT,
        }
    }
}

/// Cached flattened sidebar rows and heights aligned 1:1 for `v_virtual_list`.
pub struct SidebarCache {
    key: SidebarCacheKey,
    rows: Rc<Vec<SidebarRow>>,
    sizes: Rc<Vec<Size<Pixels>>>,
}

/// Hierarchical folder tree built by splitting ref names on `/`.
struct RefTreeNode<'a> {
    folders: BTreeMap<&'a str, RefTreeNode<'a>>,
    leaves: Vec<(&'a str, &'a RefInfo)>,
}

impl<'a> RefTreeNode<'a> {
    fn new() -> Self {
        Self {
            folders: BTreeMap::new(),
            leaves: Vec::new(),
        }
    }

    fn insert(&mut self, parts: &[&'a str], info: &'a RefInfo) {
        if parts.len() <= 1 {
            let leaf = parts.first().copied().unwrap_or(info.name.as_str());
            self.leaves.push((leaf, info));
        } else {
            self.folders
                .entry(parts[0])
                .or_insert_with(RefTreeNode::new)
                .insert(&parts[1..], info);
        }
    }
}

fn build_ref_tree<'a>(refs: &'a [RefInfo]) -> RefTreeNode<'a> {
    let mut root = RefTreeNode::new();
    for info in refs {
        let parts: Vec<&'a str> = info.name.split('/').collect();
        root.insert(&parts, info);
    }
    root
}

fn flatten_local_tree(
    node: &RefTreeNode<'_>,
    prefix: &str,
    depth: usize,
    filtering: bool,
    collapsed_folders: &HashSet<String>,
    out: &mut Vec<SidebarRow>,
) {
    for (folder, child) in &node.folders {
        let folder_path = if prefix.is_empty() {
            (*folder).to_string()
        } else {
            format!("{prefix}/{folder}")
        };
        let collapsed = !filtering && collapsed_folders.contains(&folder_path);
        out.push(SidebarRow::LocalFolder {
            folder: (*folder).to_string(),
            folder_path: folder_path.clone(),
            depth,
            collapsed,
        });
        if !collapsed {
            flatten_local_tree(
                child,
                &folder_path,
                depth + 1,
                filtering,
                collapsed_folders,
                out,
            );
        }
    }
    for (leaf, branch) in &node.leaves {
        out.push(SidebarRow::LocalBranch {
            leaf: (*leaf).to_string(),
            branch: (*branch).clone(),
            id_prefix: "sb-lbr",
            depth,
        });
    }
}

fn flatten_remote_tree(
    node: &RefTreeNode<'_>,
    remote_name: &str,
    prefix: &str,
    depth: usize,
    filtering: bool,
    expanded_folders: &HashSet<String>,
    out: &mut Vec<SidebarRow>,
) {
    for (folder, child) in &node.folders {
        let folder_path = if prefix.is_empty() {
            (*folder).to_string()
        } else {
            format!("{prefix}/{folder}")
        };
        let key = format!("rem:{remote_name}/{folder_path}");
        let expanded = filtering || expanded_folders.contains(&key);
        out.push(SidebarRow::RemoteFolder {
            remote_name: remote_name.to_string(),
            folder: (*folder).to_string(),
            folder_path: folder_path.clone(),
            depth,
            expanded,
        });
        if expanded {
            flatten_remote_tree(
                child,
                remote_name,
                &folder_path,
                depth + 1,
                filtering,
                expanded_folders,
                out,
            );
        }
    }
    for (leaf, info) in &node.leaves {
        out.push(SidebarRow::RemoteBranch {
            leaf: (*leaf).to_string(),
            full_name: format!("{remote_name}/{}", info.name),
            default_local_name: info.name.clone(),
            target_oid: info.target_oid.clone(),
            id_prefix: "sb-rbr",
            depth,
        });
    }
}

impl RepoView {
    pub(super) fn render_sidebar(&mut self, cx: &mut Context<Self>) -> AnyElement {
        let mut _sb_span =
            corallum_core::perf_log::PerfSpan::start_threshold("render", "render_sidebar", 4.0);
        let theme = cx.theme();
        let border = theme.border;
        let muted = theme.muted;
        let muted_fg = theme.muted_foreground;
        let primary = theme.primary;
        let fg = theme.foreground;

        let filter_query = self
            .sidebar_filter_input
            .read(cx)
            .value()
            .trim()
            .to_lowercase();

        let (repo_name, dirty_count, head_branch, graph_filter, cache_key) = {
            let repo = self.repo.read(cx);
            (
                repo.display_name(),
                repo.status.total_changes(),
                match &repo.head {
                    Some(HeadInfo::Branch { name, .. }) => Some(name.clone()),
                    _ => None,
                },
                repo.graph_filter.clone(),
                SidebarCacheKey {
                    refs_revision: repo.refs_revision,
                    meta_revision: repo.meta_revision,
                    graph_filter_revision: repo.graph_filter_revision,
                    loaded_once: repo.loaded_once,
                    filter_query: filter_query.clone(),
                    sections_rev: self.sidebar_sections.sections_rev,
                },
            )
        };

        // ---------------- Pinned Fork-style top navigation ----------------
        let changes_active = self.center_mode == CenterMode::Changes;
        let current_active =
            self.center_mode == CenterMode::Graph && graph_filter.is_default_current_branch();
        let all_commits_active =
            self.center_mode == CenterMode::Graph && graph_filter.is_unfiltered_all_refs();
        let nav_row = |id: String, icon: &'static str, label: String, active: bool| {
            h_flex()
                .id(ElementId::from(id))
                .relative()
                .w_full()
                .px_2()
                .py_1()
                .rounded_none()
                .gap_2()
                .items_center()
                .cursor_pointer()
                .text_xs()
                .font_weight(if active {
                    FontWeight::BOLD
                } else {
                    FontWeight::NORMAL
                })
                .bg(if active {
                    primary.opacity(0.09)
                } else {
                    Hsla::transparent_black()
                })
                .text_color(if active { fg } else { fg.opacity(0.85) })
                .hover(|s| s.bg(muted.opacity(0.65)))
                .when(active, |el| {
                    el.child(
                        div()
                            .absolute()
                            .left_0()
                            .top_0()
                            .bottom_0()
                            .w(px(2.))
                            .bg(primary),
                    )
                })
                .child(
                    div()
                        .w(px(14.))
                        .flex_shrink_0()
                        .flex()
                        .justify_center()
                        .text_color(if active { primary } else { muted_fg })
                        .child(icon),
                )
                .child(div().flex_1().min_w_0().truncate().child(label))
        };

        let changes_label = if dirty_count > 0 {
            format!("Local Changes ({dirty_count})")
        } else {
            "Local Changes".to_string()
        };
        let top_nav = v_flex()
            .w_full()
            .flex_shrink_0()
            .px_2()
            .pt_2()
            .pb_1p5()
            .gap_0p5()
            .child(
                div()
                    .px_2()
                    .pb_1()
                    .text_sm()
                    .font_weight(FontWeight::SEMIBOLD)
                    .truncate()
                    .child(repo_name.clone()),
            )
            .child(
                nav_row(
                    format!("sb-nav-changes:{}", self.id),
                    "▤",
                    changes_label,
                    changes_active,
                )
                .on_click(cx.listener(|this, _, _window, cx| {
                    this.set_center_mode(CenterMode::Changes, cx);
                })),
            )
            .child(
                nav_row(
                    format!("sb-nav-current:{}", self.id),
                    "⑂",
                    match &head_branch {
                        Some(name) => format!("Current ({name})"),
                        None => "Current Branch".to_string(),
                    },
                    current_active,
                )
                .on_click(cx.listener(|this, _, _window, cx| {
                    this.repo.update(cx, |repo, cx| {
                        repo.show_current_branch_graph(cx);
                    });
                    this.set_center_mode(CenterMode::Graph, cx);
                })),
            )
            .child(
                nav_row(
                    format!("sb-nav-commits:{}", self.id),
                    "◉",
                    "All Commits".to_string(),
                    all_commits_active,
                )
                .on_click(cx.listener(|this, _, _window, cx| {
                    this.repo.update(cx, |repo, cx| {
                        repo.show_all_commits_graph(cx);
                    });
                    this.set_center_mode(CenterMode::Graph, cx);
                })),
            )
            .child(
                div()
                    .pt_1p5()
                    .px_1()
                    .child(Input::new(&self.sidebar_filter_input)),
            );

        let (cache_rebuilt, row_count, sizes) = self.ensure_sidebar_cache(cache_key, cx);
        _sb_span.set_detail(format!(
            "repo={repo_name} rows={row_count} rebuilt={cache_rebuilt}"
        ));

        let vlist = v_virtual_list(
            cx.entity(),
            ("repo-sidebar-vlist", self.id),
            sizes,
            move |this, range, _window, cx| this.render_sidebar_rows(range, cx),
        )
        .track_scroll(&self.sidebar_scroll_handle);

        v_flex()
            .size_full()
            .min_h_0()
            .bg(cx.theme().sidebar)
            .border_r_1()
            .border_color(border)
            .child(top_nav)
            .child(
                div()
                    .relative()
                    .flex_1()
                    .min_h_0()
                    .w_full()
                    .overflow_hidden()
                    .px_1p5()
                    .child(vlist)
                    .vertical_scrollbar(&self.sidebar_scroll_handle),
            )
            .into_any_element()
    }

    fn ensure_sidebar_cache(
        &mut self,
        key: SidebarCacheKey,
        cx: &App,
    ) -> (bool, usize, Rc<Vec<Size<Pixels>>>) {
        if let Some(cache) = &self.sidebar_cache
            && cache.key == key
        {
            return (false, cache.rows.len(), Rc::clone(&cache.sizes));
        }

        let filtering = !key.filter_query.is_empty();
        let query = key.filter_query.as_str();
        let matches_filter = |text: &str| query.is_empty() || text.to_lowercase().contains(query);
        let mut rows: Vec<SidebarRow> = Vec::new();

        {
            let repo = self.repo.read(cx);
            let graph_filter = &repo.graph_filter;

            // ---------------- Pinned branches (if any) ----------------
            if !graph_filter.pinned_branches.is_empty() {
                let mut pinned_rows = Vec::new();
                for branch in &repo.refs.local_branches {
                    if graph_filter.is_pinned(&format!("local:{}", branch.name))
                        && matches_filter(&branch.name)
                    {
                        pinned_rows.push(SidebarRow::LocalBranch {
                            leaf: branch.name.clone(),
                            branch: branch.clone(),
                            id_prefix: "sb-pin-lbr",
                            depth: 0,
                        });
                    }
                }
                for branch in &repo.refs.remote_branches {
                    if graph_filter.is_pinned(&format!("remote:{}", branch.name))
                        && matches_filter(&branch.name)
                    {
                        let default_local = branch
                            .name
                            .split_once('/')
                            .map(|(_, rest)| rest)
                            .unwrap_or(branch.name.as_str())
                            .to_string();
                        pinned_rows.push(SidebarRow::RemoteBranch {
                            leaf: branch.name.clone(),
                            full_name: branch.name.clone(),
                            default_local_name: default_local,
                            target_oid: branch.target_oid.clone(),
                            id_prefix: "sb-pin-rbr",
                            depth: 0,
                        });
                    }
                }
                if !pinned_rows.is_empty() {
                    rows.push(SidebarRow::PinnedHeader);
                    rows.extend(pinned_rows);
                }
            }

            // ---------------- Branches (hierarchical `/` tree) ----------------
            let br_open = self.sidebar_sections.local_branches || filtering;
            rows.push(SidebarRow::BranchesHeader { open: br_open });
            if br_open {
                let local_filtered: Vec<RefInfo> = repo
                    .refs
                    .local_branches
                    .iter()
                    .filter(|b| matches_filter(&b.name))
                    .cloned()
                    .collect();
                if local_filtered.is_empty() {
                    rows.push(SidebarRow::Empty(if repo.loaded_once {
                        "无匹配分支"
                    } else {
                        "加载中…"
                    }));
                } else {
                    let tree = build_ref_tree(&local_filtered);
                    flatten_local_tree(
                        &tree,
                        "",
                        0,
                        filtering,
                        &self.sidebar_sections.collapsed_local_folders,
                        &mut rows,
                    );
                }
            }

            // ---------------- Remotes (skip scanning collapsed remotes!) ----------------
            let r_open = self.sidebar_sections.remote_branches || filtering;
            rows.push(SidebarRow::RemotesHeader { open: r_open });
            if r_open {
                if !filtering {
                    // Fast path: do NOT scan remote_branches for collapsed remotes.
                    let mut expanded_remotes: HashSet<String> = HashSet::new();
                    let mut remote_names: BTreeMap<String, String> = BTreeMap::new();
                    for r in &repo.remotes {
                        let key = format!("rem:{}", r.name);
                        if self.sidebar_sections.expanded_remote_folders.contains(&key) {
                            expanded_remotes.insert(r.name.clone());
                        }
                        remote_names.insert(r.name.clone(), r.fetch_url.clone());
                    }
                    if remote_names.is_empty() && repo.refs.remote_branches.is_empty() {
                        rows.push(SidebarRow::Empty("无远端"));
                    } else {
                        let mut branches_by_remote: BTreeMap<String, Vec<RefInfo>> =
                            BTreeMap::new();
                        if !expanded_remotes.is_empty() {
                            for b in &repo.refs.remote_branches {
                                let (rem, rest) = b
                                    .name
                                    .split_once('/')
                                    .unwrap_or((b.name.as_str(), b.name.as_str()));
                                if expanded_remotes.contains(rem) {
                                    branches_by_remote.entry(rem.to_string()).or_default().push(
                                        RefInfo {
                                            name: rest.to_string(),
                                            target_oid: b.target_oid.clone(),
                                        },
                                    );
                                }
                            }
                        }
                        for (rem_name, fetch_url) in remote_names {
                            let expanded = expanded_remotes.contains(&rem_name);
                            rows.push(SidebarRow::RemoteRoot {
                                name: rem_name.clone(),
                                fetch_url,
                                expanded,
                            });
                            if expanded && let Some(branches) = branches_by_remote.get(&rem_name) {
                                let tree = build_ref_tree(branches);
                                flatten_remote_tree(
                                    &tree,
                                    &rem_name,
                                    "",
                                    1,
                                    false,
                                    &self.sidebar_sections.expanded_remote_folders,
                                    &mut rows,
                                );
                            }
                        }
                    }
                } else {
                    // Filtering mode: scan and auto-expand matching branches.
                    let mut remote_map: BTreeMap<String, Vec<RefInfo>> = BTreeMap::new();
                    for r in &repo.remotes {
                        remote_map.entry(r.name.clone()).or_default();
                    }
                    for b in &repo.refs.remote_branches {
                        if matches_filter(&b.name) {
                            let (rem, rest) = b
                                .name
                                .split_once('/')
                                .unwrap_or((b.name.as_str(), b.name.as_str()));
                            remote_map
                                .entry(rem.to_string())
                                .or_default()
                                .push(RefInfo {
                                    name: rest.to_string(),
                                    target_oid: b.target_oid.clone(),
                                });
                        }
                    }
                    let url_by_remote: BTreeMap<&str, &str> = repo
                        .remotes
                        .iter()
                        .map(|r| (r.name.as_str(), r.fetch_url.as_str()))
                        .collect();
                    let mut any = false;
                    for (rem_name, branches) in remote_map {
                        if branches.is_empty() && !matches_filter(&rem_name) {
                            continue;
                        }
                        any = true;
                        rows.push(SidebarRow::RemoteRoot {
                            name: rem_name.clone(),
                            fetch_url: url_by_remote
                                .get(rem_name.as_str())
                                .copied()
                                .unwrap_or("")
                                .to_string(),
                            expanded: true,
                        });
                        if !branches.is_empty() {
                            let tree = build_ref_tree(&branches);
                            flatten_remote_tree(
                                &tree,
                                &rem_name,
                                "",
                                1,
                                true,
                                &self.sidebar_sections.expanded_remote_folders,
                                &mut rows,
                            );
                        }
                    }
                    if !any {
                        rows.push(SidebarRow::Empty("无远端"));
                    }
                }
            }

            // ---------------- Tags ----------------
            let t_open = self.sidebar_sections.tags || filtering;
            rows.push(SidebarRow::TagsHeader { open: t_open });
            if t_open {
                let tags_filtered: Vec<RefInfo> = repo
                    .refs
                    .tags
                    .iter()
                    .filter(|t| matches_filter(&t.name))
                    .cloned()
                    .collect();
                if tags_filtered.is_empty() {
                    rows.push(SidebarRow::Empty("无标签"));
                } else {
                    rows.extend(tags_filtered.into_iter().map(SidebarRow::Tag));
                }
            }

            // ---------------- Stashes ----------------
            let st_open = self.sidebar_sections.stashes || filtering;
            rows.push(SidebarRow::StashesHeader { open: st_open });
            if st_open {
                let stashes_filtered: Vec<StashEntry> = repo
                    .stashes
                    .iter()
                    .filter(|s| matches_filter(&s.message))
                    .cloned()
                    .collect();
                if stashes_filtered.is_empty() {
                    rows.push(SidebarRow::Empty("无 Stash"));
                } else {
                    rows.extend(stashes_filtered.into_iter().map(SidebarRow::Stash));
                }
            }

            // ---------------- Submodules ----------------
            let subs_filtered: Vec<SubmoduleInfo> = repo
                .submodules
                .iter()
                .filter(|s| matches_filter(&s.path))
                .cloned()
                .collect();
            if !subs_filtered.is_empty() || !filtering {
                let sub_open = self.sidebar_sections.submodules || filtering;
                rows.push(SidebarRow::SubmodulesHeader { open: sub_open });
                if sub_open {
                    if subs_filtered.is_empty() {
                        rows.push(SidebarRow::Empty("无子模块"));
                    } else {
                        rows.extend(subs_filtered.into_iter().map(SidebarRow::Submodule));
                    }
                }
            }
        }

        let sizes: Rc<Vec<Size<Pixels>>> = Rc::new(
            rows.iter()
                .map(|row| size(px(268.), px(row.height())))
                .collect(),
        );
        let rows = Rc::new(rows);
        let row_count = rows.len();
        self.sidebar_cache = Some(SidebarCache {
            key,
            rows,
            sizes: Rc::clone(&sizes),
        });
        (true, row_count, sizes)
    }

    fn render_sidebar_rows(
        &mut self,
        range: std::ops::Range<usize>,
        cx: &mut Context<Self>,
    ) -> Vec<AnyElement> {
        let Some(rows) = self
            .sidebar_cache
            .as_ref()
            .map(|cache| Rc::clone(&cache.rows))
        else {
            return Vec::new();
        };

        let theme = cx.theme();
        let muted = theme.muted;
        let muted_fg = theme.muted_foreground;
        let fg = theme.foreground;
        let primary = theme.primary;
        let primary_fg = theme.primary_foreground;
        let success = theme.success;
        let danger = theme.danger;
        let warning = theme.warning;

        let (repo_root, git_dir, head_branch, graph_filter) = {
            let repo = self.repo.read(cx);
            (
                repo.root.clone(),
                repo.git_dir.clone(),
                match &repo.head {
                    Some(HeadInfo::Branch { name, .. }) => Some(name.clone()),
                    _ => None,
                },
                repo.graph_filter.clone(),
            )
        };

        let lang = AppState::language(cx);
        let end = range.end.min(rows.len());
        let start = range.start.min(end);
        let mut out = Vec::with_capacity(end - start);

        for row in &rows[start..end] {
            let el = match row {
                SidebarRow::PinnedHeader => h_flex()
                    .w_full()
                    .h(px(SIDEBAR_PINNED_HEADER_HEIGHT))
                    .overflow_hidden()
                    .px_2()
                    .items_center()
                    .gap_1()
                    .text_xs()
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(muted_fg)
                    .child(
                        Icon::default()
                            .path("icons/pin.svg")
                            .size(px(11.))
                            .text_color(primary),
                    )
                    .child("Pinned")
                    .into_any_element(),
                SidebarRow::BranchesHeader { open } => {
                    let toggle = Button::new(format!("sb-tog-br:{}", self.id))
                        .ghost()
                        .compact()
                        .label(if *open { "▾" } else { "▸" })
                        .tooltip(crate::i18n::tr(
                            lang,
                            "展开或折叠本地分支列表",
                            "Expand or collapse local branches",
                        ))
                        .on_click(cx.listener(|this, _, _window, cx| {
                            this.sidebar_sections.local_branches =
                                !this.sidebar_sections.local_branches;
                            this.sidebar_sections.sections_rev =
                                this.sidebar_sections.sections_rev.wrapping_add(1);
                            cx.notify();
                        }));
                    let add_branch = Button::new(format!("sb-add-br:{}", self.id))
                        .ghost()
                        .compact()
                        .label("+")
                        .tooltip(crate::i18n::tr(lang, "新建分支", "New Branch"))
                        .on_click(cx.listener(|_this, _, window, cx| {
                            let entity = cx.entity();
                            dialogs::prompt_input_dialog(
                                window,
                                cx,
                                "新建分支",
                                "基于当前 HEAD 创建新的本地分支。",
                                "例如：feature/my-change",
                                None,
                                "创建",
                                false,
                                move |name, _window, cx| {
                                    entity.update(cx, |this, cx| {
                                        this.run_simple_op(
                                            "新建分支",
                                            cx,
                                            move |runner, root| {
                                                ops::create_branch(&runner, &root, &name, None)
                                                    .map_err(|err| err.to_string())
                                            },
                                        );
                                    });
                                },
                            );
                        }));
                    section_header(toggle, "Branches", Some(add_branch), muted_fg)
                }
                SidebarRow::RemotesHeader { open } => {
                    let toggle = Button::new(format!("sb-tog-rem:{}", self.id))
                        .ghost()
                        .compact()
                        .label(if *open { "▾" } else { "▸" })
                        .tooltip(crate::i18n::tr(
                            lang,
                            "展开或折叠远端分支列表",
                            "Expand or collapse remote branches",
                        ))
                        .on_click(cx.listener(|this, _, _window, cx| {
                            this.sidebar_sections.remote_branches =
                                !this.sidebar_sections.remote_branches;
                            this.sidebar_sections.sections_rev =
                                this.sidebar_sections.sections_rev.wrapping_add(1);
                            cx.notify();
                        }));
                    section_header(toggle, "Remotes", None, muted_fg)
                }
                SidebarRow::TagsHeader { open } => {
                    let toggle = Button::new(format!("sb-tog-tag:{}", self.id))
                        .ghost()
                        .compact()
                        .label(if *open { "▾" } else { "▸" })
                        .tooltip(crate::i18n::tr(
                            lang,
                            "展开或折叠标签列表",
                            "Expand or collapse tags",
                        ))
                        .on_click(cx.listener(|this, _, _window, cx| {
                            this.sidebar_sections.tags = !this.sidebar_sections.tags;
                            this.sidebar_sections.sections_rev =
                                this.sidebar_sections.sections_rev.wrapping_add(1);
                            cx.notify();
                        }));
                    let add_tag = Button::new(format!("sb-add-tag:{}", self.id))
                        .ghost()
                        .compact()
                        .label("+")
                        .tooltip(crate::i18n::tr(lang, "新建标签", "New Tag"))
                        .on_click(cx.listener(|_this, _, window, cx| {
                            let entity = cx.entity();
                            dialogs::prompt_input_dialog(
                                window,
                                cx,
                                "新建标签",
                                "在当前 HEAD 创建轻量标签。",
                                "例如：v1.0.0",
                                None,
                                "创建",
                                false,
                                move |name, _window, cx| {
                                    entity.update(cx, |this, cx| {
                                        this.run_simple_op_scoped(
                                            "新建标签",
                                            RefreshScope::REFS | RefreshScope::GRAPH,
                                            cx,
                                            move |runner, root| {
                                                ops::create_tag(&runner, &root, &name, None, None)
                                                    .map_err(|err| err.to_string())
                                            },
                                        );
                                    });
                                },
                            );
                        }));
                    section_header(toggle, "Tags", Some(add_tag), muted_fg)
                }
                SidebarRow::StashesHeader { open } => {
                    let toggle = Button::new(format!("sb-tog-st:{}", self.id))
                        .ghost()
                        .compact()
                        .label(if *open { "▾" } else { "▸" })
                        .tooltip(crate::i18n::tr(
                            lang,
                            "展开或折叠 Stash 列表",
                            "Expand or collapse stashes",
                        ))
                        .on_click(cx.listener(|this, _, _window, cx| {
                            this.sidebar_sections.stashes = !this.sidebar_sections.stashes;
                            this.sidebar_sections.sections_rev =
                                this.sidebar_sections.sections_rev.wrapping_add(1);
                            cx.notify();
                        }));
                    let add_stash = Button::new(format!("sb-add-st:{}", self.id))
                        .ghost()
                        .compact()
                        .label("+")
                        .tooltip(crate::i18n::tr(
                            lang,
                            "保存当前变更到 Stash",
                            "Save current changes to a stash",
                        ))
                        .on_click(cx.listener(|_this, _, window, cx| {
                            let entity = cx.entity();
                            dialogs::prompt_input_dialog(
                                window,
                                cx,
                                "创建 Stash",
                                "可选：填写 Stash 说明信息（留空使用 Git 默认描述）。",
                                "例如：临时保存登录页样式",
                                None,
                                "保存",
                                true,
                                move |message, _window, cx| {
                                    let msg = if message.is_empty() {
                                        None
                                    } else {
                                        Some(message)
                                    };
                                    entity.update(cx, |this, cx| {
                                        this.run_simple_op_with_undo(
                                            "创建 Stash",
                                            Some(crate::repo_entity::UndoAction::PopStash {
                                                label: "创建 Stash".to_string(),
                                            }),
                                            cx,
                                            move |runner, root| {
                                                ops::stash_push(
                                                    &runner,
                                                    &root,
                                                    msg.as_deref(),
                                                    false,
                                                )
                                                .map_err(|err| err.to_string())
                                            },
                                        );
                                    });
                                },
                            );
                        }));
                    section_header(toggle, "Stashes", Some(add_stash), muted_fg)
                }
                SidebarRow::SubmodulesHeader { open } => {
                    let toggle = Button::new(format!("sb-tog-sub:{}", self.id))
                        .ghost()
                        .compact()
                        .label(if *open { "▾" } else { "▸" })
                        .tooltip(crate::i18n::tr(
                            lang,
                            "展开或折叠子模块列表",
                            "Expand or collapse submodules",
                        ))
                        .on_click(cx.listener(|this, _, _window, cx| {
                            this.sidebar_sections.submodules = !this.sidebar_sections.submodules;
                            this.sidebar_sections.sections_rev =
                                this.sidebar_sections.sections_rev.wrapping_add(1);
                            cx.notify();
                        }));
                    section_header(toggle, "Submodules", None, muted_fg)
                }
                SidebarRow::LocalFolder {
                    folder,
                    folder_path,
                    depth,
                    collapsed,
                } => {
                    let indent = px(14. + *depth as f32 * 14.);
                    let fp_click = folder_path.clone();
                    h_flex()
                        .id(ElementId::from(format!(
                            "sb-lfold:{}:{folder_path}",
                            self.id
                        )))
                        .w_full()
                        .h(px(SIDEBAR_ROW_HEIGHT))
                        .overflow_hidden()
                        .pl(indent)
                        .pr_2()
                        .rounded_none()
                        .gap_1()
                        .items_center()
                        .cursor_pointer()
                        .text_xs()
                        .text_color(fg)
                        .hover(|s| s.bg(muted.opacity(0.6)))
                        .on_click(cx.listener(move |this, _, _window, cx| {
                            if !this
                                .sidebar_sections
                                .collapsed_local_folders
                                .remove(&fp_click)
                            {
                                this.sidebar_sections
                                    .collapsed_local_folders
                                    .insert(fp_click.clone());
                            }
                            this.sidebar_sections.sections_rev =
                                this.sidebar_sections.sections_rev.wrapping_add(1);
                            cx.notify();
                        }))
                        .child(div().w(px(12.)).text_color(muted_fg).child(if *collapsed {
                            "▸"
                        } else {
                            "▾"
                        }))
                        .child(div().text_color(muted_fg).child("📁"))
                        .child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .truncate()
                                .font_weight(FontWeight::MEDIUM)
                                .child(folder.clone()),
                        )
                        .into_any_element()
                }
                SidebarRow::LocalBranch {
                    leaf,
                    branch,
                    id_prefix,
                    depth,
                } => self.render_local_branch_row(
                    leaf,
                    branch,
                    id_prefix,
                    px(14. + *depth as f32 * 14.),
                    head_branch.as_deref(),
                    &graph_filter,
                    &git_dir,
                    muted,
                    muted_fg,
                    fg,
                    primary,
                    primary_fg,
                    warning,
                    cx,
                ),
                SidebarRow::RemoteRoot {
                    name,
                    fetch_url,
                    expanded,
                } => {
                    let fk_click = format!("rem:{name}");
                    let rem_for_fetch = name.clone();
                    let rem_for_url = fetch_url.clone();
                    let entity_rem = cx.entity();
                    h_flex()
                        .id(ElementId::from(format!("sb-rem-hdr:{}:{name}", self.id)))
                        .w_full()
                        .h(px(SIDEBAR_ROW_HEIGHT))
                        .overflow_hidden()
                        .pl(px(14.))
                        .pr_2()
                        .rounded_none()
                        .gap_1p5()
                        .items_center()
                        .cursor_pointer()
                        .text_xs()
                        .text_color(fg)
                        .hover(|s| s.bg(muted.opacity(0.6)))
                        .on_click(cx.listener(move |this, _, _window, cx| {
                            if !this
                                .sidebar_sections
                                .expanded_remote_folders
                                .remove(&fk_click)
                            {
                                this.sidebar_sections
                                    .expanded_remote_folders
                                    .insert(fk_click.clone());
                            }
                            this.sidebar_sections.sections_rev =
                                this.sidebar_sections.sections_rev.wrapping_add(1);
                            cx.notify();
                        }))
                        .context_menu(move |menu, _window, cx| {
                            let lang = crate::app_state::AppState::language(cx);
                            let rem_fetch = rem_for_fetch.clone();
                            let url_copy = rem_for_url.clone();
                            let entity = entity_rem.clone();
                            menu.item(
                                PopupMenuItem::new(format!(
                                    "{} '{rem_fetch}'",
                                    crate::i18n::tr(lang, "拉取 Fetch", "Fetch")
                                ))
                                .on_click(move |_, _, cx| {
                                    let rem = rem_fetch.clone();
                                    entity.update(cx, |this, cx| {
                                        this.run_simple_op_scoped(
                                            "Fetch",
                                            RefreshScope::STATUS
                                                | RefreshScope::REFS
                                                | RefreshScope::GRAPH,
                                            cx,
                                            move |runner, root| {
                                                ops::fetch(&runner, &root, Some(&rem), None, |_| {})
                                                    .map_err(|e| e.to_string())
                                            },
                                        );
                                    });
                                }),
                            )
                            .separator()
                            .item(
                                PopupMenuItem::new(crate::i18n::tr(
                                    lang,
                                    "复制远端地址",
                                    "Copy Remote URL",
                                ))
                                .disabled(url_copy.is_empty())
                                .on_click(move |_, _, cx| {
                                    cx.write_to_clipboard(ClipboardItem::new_string(
                                        url_copy.clone(),
                                    ));
                                }),
                            )
                        })
                        .child(div().w(px(12.)).text_color(muted_fg).child(if *expanded {
                            "▾"
                        } else {
                            "▸"
                        }))
                        .child(div().text_color(muted_fg).child("☁"))
                        .child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .truncate()
                                .font_weight(FontWeight::MEDIUM)
                                .child(name.clone()),
                        )
                        .into_any_element()
                }
                SidebarRow::RemoteFolder {
                    remote_name,
                    folder,
                    folder_path,
                    depth,
                    expanded,
                } => {
                    let indent = px(14. + *depth as f32 * 14.);
                    let key = format!("rem:{remote_name}/{folder_path}");
                    let k_click = key.clone();
                    h_flex()
                        .id(ElementId::from(format!("sb-rfold:{}:{key}", self.id)))
                        .w_full()
                        .h(px(SIDEBAR_ROW_HEIGHT))
                        .overflow_hidden()
                        .pl(indent)
                        .pr_2()
                        .rounded_none()
                        .gap_1()
                        .items_center()
                        .cursor_pointer()
                        .text_xs()
                        .text_color(fg)
                        .hover(|s| s.bg(muted.opacity(0.6)))
                        .on_click(cx.listener(move |this, _, _window, cx| {
                            if !this
                                .sidebar_sections
                                .expanded_remote_folders
                                .remove(&k_click)
                            {
                                this.sidebar_sections
                                    .expanded_remote_folders
                                    .insert(k_click.clone());
                            }
                            this.sidebar_sections.sections_rev =
                                this.sidebar_sections.sections_rev.wrapping_add(1);
                            cx.notify();
                        }))
                        .child(div().w(px(12.)).text_color(muted_fg).child(if *expanded {
                            "▾"
                        } else {
                            "▸"
                        }))
                        .child(div().text_color(muted_fg).child("📁"))
                        .child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .truncate()
                                .font_weight(FontWeight::MEDIUM)
                                .child(folder.clone()),
                        )
                        .into_any_element()
                }
                SidebarRow::RemoteBranch {
                    leaf,
                    full_name,
                    default_local_name,
                    target_oid,
                    id_prefix,
                    depth,
                } => self.render_remote_branch_row(
                    leaf,
                    full_name,
                    default_local_name,
                    target_oid.as_deref(),
                    id_prefix,
                    px(14. + *depth as f32 * 14.),
                    head_branch.as_deref(),
                    &graph_filter,
                    &git_dir,
                    muted,
                    muted_fg,
                    fg,
                    primary,
                    primary_fg,
                    warning,
                    cx,
                ),
                SidebarRow::Tag(tag) => {
                    self.render_tag_row(tag, muted, muted_fg, fg, primary, primary_fg, cx)
                }
                SidebarRow::Stash(stash) => {
                    self.render_stash_row(stash, muted, muted_fg, fg, primary, primary_fg, cx)
                }
                SidebarRow::Submodule(sub) => {
                    let sub_path = repo_root.join(&sub.path);
                    let sub_rel = sub.path.clone();
                    let entity_sub = cx.entity();
                    let badge_color = match sub.state {
                        SubmoduleState::Clean => success,
                        SubmoduleState::Conflict => danger,
                        _ => warning,
                    };
                    h_flex()
                        .id(ElementId::from(format!("sb-sub:{}:{}", self.id, sub.path)))
                        .w_full()
                        .h(px(SIDEBAR_ROW_HEIGHT))
                        .overflow_hidden()
                        .pl(px(20.))
                        .pr_2()
                        .rounded_none()
                        .gap_1p5()
                        .items_center()
                        .cursor_pointer()
                        .text_xs()
                        .hover(|s| s.bg(muted.opacity(0.6)))
                        .context_menu(move |menu, _window, cx| {
                            let lang = crate::app_state::AppState::language(cx);
                            let open_p = sub_path.clone();
                            let rel_u = sub_rel.clone();
                            let rel_s = sub_rel.clone();
                            let rel_c = sub_rel.clone();
                            let e_u = entity_sub.clone();
                            let e_s = entity_sub.clone();
                            menu.item(
                                PopupMenuItem::new(crate::i18n::tr(
                                    lang,
                                    "在新窗口中打开",
                                    "Open in New Window",
                                ))
                                .on_click(move |_, _, cx| {
                                    if open_p.is_dir() {
                                        crate::main_shell::open_secondary_window_for(
                                            cx,
                                            Some(open_p.clone()),
                                        );
                                    }
                                }),
                            )
                            .separator()
                            .item(
                                PopupMenuItem::new(crate::i18n::tr(lang, "更新子模块", "Update"))
                                    .on_click(move |_, _, cx| {
                                        let p = rel_u.clone();
                                        e_u.update(cx, |this, cx| {
                                            this.run_simple_op_scoped(
                                                "更新子模块",
                                                RefreshScope::STATUS | RefreshScope::SUBMODULES,
                                                cx,
                                                move |runner, root| {
                                                    submodule::submodule_update(
                                                        &runner,
                                                        &root,
                                                        Some(&p),
                                                        true,
                                                        true,
                                                    )
                                                    .map_err(|err| err.to_string())
                                                },
                                            );
                                        });
                                    }),
                            )
                            .item(
                                PopupMenuItem::new(crate::i18n::tr(lang, "同步子模块", "Sync"))
                                    .on_click(move |_, _, cx| {
                                        let p = rel_s.clone();
                                        e_s.update(cx, |this, cx| {
                                            this.run_simple_op_scoped(
                                                "同步子模块",
                                                RefreshScope::SUBMODULES,
                                                cx,
                                                move |runner, root| {
                                                    submodule::submodule_sync(
                                                        &runner,
                                                        &root,
                                                        Some(&p),
                                                    )
                                                    .map_err(|err| err.to_string())
                                                },
                                            );
                                        });
                                    }),
                            )
                            .separator()
                            .item(
                                PopupMenuItem::new(crate::i18n::tr(lang, "复制路径", "Copy Path"))
                                    .on_click(move |_, _, cx| {
                                        cx.write_to_clipboard(ClipboardItem::new_string(
                                            rel_c.clone(),
                                        ));
                                    }),
                            )
                        })
                        .child(div().text_color(muted_fg).child("▸"))
                        .child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .truncate()
                                .text_color(fg)
                                .child(sub.path.clone()),
                        )
                        .when(sub.state != SubmoduleState::Clean, |r| {
                            r.child(div().w(px(6.)).h(px(6.)).rounded_full().bg(badge_color))
                        })
                        .into_any_element()
                }
                SidebarRow::Empty(text) => tiny_empty(text, muted_fg),
            };
            out.push(el);
        }
        out
    }

    #[allow(clippy::too_many_arguments)]
    fn render_branch_filter_buttons(
        &self,
        id_prefix: &str,
        ref_key: &str,
        branch_name: &str,
        is_current: bool,
        is_selected: bool,
        graph_filter: &GraphBranchFilter,
        muted: Hsla,
        muted_fg: Hsla,
        primary: Hsla,
        primary_fg: Hsla,
        warning: Hsla,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let is_pinned = graph_filter.is_pinned(ref_key);
        let is_only = graph_filter.is_only(ref_key);
        let is_visible = graph_filter.is_visible(ref_key, is_current);

        let inactive_color = if is_selected {
            primary_fg.opacity(0.55)
        } else {
            muted_fg.opacity(0.55)
        };
        let hover_bg = if is_selected {
            primary_fg.opacity(0.18)
        } else {
            muted.opacity(0.95)
        };
        let active_pin_color = if is_selected { primary_fg } else { warning };
        let active_only_color = if is_selected { primary_fg } else { primary };
        let active_eye_color = if is_selected { primary_fg } else { primary };

        let key_pin = ref_key.to_string();
        let key_only = ref_key.to_string();
        let key_eye = ref_key.to_string();

        let pin_tip = if is_pinned {
            format!("取消固定 '{branch_name}'")
        } else {
            format!("固定 '{branch_name}'")
        };
        let only_tip = if is_only {
            format!("取消仅显示 '{branch_name}'")
        } else {
            format!("仅显示 '{branch_name}' 的提交")
        };
        let eye_tip = if is_visible {
            format!("在提交图中隐藏 '{branch_name}'")
        } else {
            format!("在提交图中显示 '{branch_name}'")
        };

        let pin_btn = div()
            .id(ElementId::from(format!(
                "{id_prefix}-pin:{}:{ref_key}",
                self.id
            )))
            .w(px(16.))
            .h(px(16.))
            .rounded_sm()
            .flex()
            .items_center()
            .justify_center()
            .flex_shrink_0()
            .cursor_pointer()
            .hover(|s| s.bg(hover_bg))
            .tooltip(move |window, cx| {
                gpui_kit::component::tooltip::Tooltip::new(pin_tip.clone()).build(window, cx)
            })
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .on_click(cx.listener(move |this, _, _window, cx| {
                cx.stop_propagation();
                let key = key_pin.clone();
                this.repo.update(cx, |repo, cx| {
                    repo.toggle_branch_pin(&key, cx);
                });
            }))
            .child(
                Icon::default()
                    .path("icons/pin.svg")
                    .size(px(11.))
                    .text_color(if is_pinned {
                        active_pin_color
                    } else {
                        inactive_color
                    }),
            );

        let only_btn = div()
            .id(ElementId::from(format!(
                "{id_prefix}-only:{}:{ref_key}",
                self.id
            )))
            .w(px(16.))
            .h(px(16.))
            .rounded_sm()
            .flex()
            .items_center()
            .justify_center()
            .flex_shrink_0()
            .cursor_pointer()
            .hover(|s| s.bg(hover_bg))
            .tooltip(move |window, cx| {
                gpui_kit::component::tooltip::Tooltip::new(only_tip.clone()).build(window, cx)
            })
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .on_click(cx.listener(move |this, _, _window, cx| {
                cx.stop_propagation();
                let key = key_only.clone();
                this.repo.update(cx, |repo, cx| {
                    repo.toggle_branch_only(&key, cx);
                });
                this.set_center_mode(CenterMode::Graph, cx);
            }))
            .child(
                Icon::default()
                    .path("icons/funnel.svg")
                    .size(px(11.))
                    .text_color(if is_only {
                        active_only_color
                    } else {
                        inactive_color
                    }),
            );

        let eye_btn = div()
            .id(ElementId::from(format!(
                "{id_prefix}-eye:{}:{ref_key}",
                self.id
            )))
            .w(px(16.))
            .h(px(16.))
            .rounded_sm()
            .flex()
            .items_center()
            .justify_center()
            .flex_shrink_0()
            .cursor_pointer()
            .hover(|s| s.bg(hover_bg))
            .tooltip(move |window, cx| {
                gpui_kit::component::tooltip::Tooltip::new(eye_tip.clone()).build(window, cx)
            })
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .on_click(cx.listener(move |this, _, _window, cx| {
                cx.stop_propagation();
                let key = key_eye.clone();
                this.repo.update(cx, |repo, cx| {
                    repo.toggle_branch_visible(&key, is_current, cx);
                });
                this.set_center_mode(CenterMode::Graph, cx);
            }))
            .child(
                Icon::default()
                    .path(if is_visible {
                        "icons/eye.svg"
                    } else {
                        "icons/eye-off.svg"
                    })
                    .size(px(11.))
                    .text_color(if is_visible {
                        active_eye_color
                    } else {
                        inactive_color
                    }),
            );

        h_flex()
            .flex_shrink_0()
            .items_center()
            .gap_0p5()
            .child(pin_btn)
            .child(only_btn)
            .child(eye_btn)
            .into_any_element()
    }

    #[allow(clippy::too_many_arguments)]
    fn render_local_branch_row(
        &self,
        leaf: &str,
        branch: &RefInfo,
        id_prefix: &str,
        indent: Pixels,
        head_branch: Option<&str>,
        graph_filter: &GraphBranchFilter,
        git_dir: &std::path::Path,
        muted: Hsla,
        muted_fg: Hsla,
        fg: Hsla,
        primary: Hsla,
        primary_fg: Hsla,
        warning: Hsla,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let is_current = head_branch == Some(branch.name.as_str());
        let name = branch.name.clone();
        let ref_key = format!("local:{name}");
        let is_selected = self.sidebar_sections.selected_ref.as_deref() == Some(ref_key.as_str());
        let oid_opt = branch.target_oid.clone();
        let head_label = head_branch.unwrap_or("HEAD").to_string();
        let git_dir_owned = git_dir.to_path_buf();
        let entity = cx.entity();

        let click_name = name.clone();
        let click_oid = oid_opt.clone();
        let click_key = ref_key.clone();
        let tracking = self.repo.read(cx).branch_tracking.get(&name).cloned();
        let tracking_label = tracking.as_ref().and_then(|t| match (t.ahead, t.behind) {
            (0, 0) => None,
            (a, 0) => Some(format!("{a}↑")),
            (0, b) => Some(format!("{b}↓")),
            (a, b) => Some(format!("{a}↑ {b}↓")),
        });
        let upstream_gone = tracking.as_ref().is_some_and(|t| t.gone);
        let action_buttons = self.render_branch_filter_buttons(
            id_prefix,
            &ref_key,
            &name,
            is_current,
            is_selected,
            graph_filter,
            muted,
            muted_fg,
            primary,
            primary_fg,
            warning,
            cx,
        );

        h_flex()
            .id(ElementId::from(format!("{id_prefix}:{}:{name}", self.id)))
            .w_full()
            .h(px(SIDEBAR_ROW_HEIGHT))
            .overflow_hidden()
            .pl(indent + px(4.))
            .pr_2()
            .rounded_none()
            .gap_1p5()
            .items_center()
            .cursor_pointer()
            .text_xs()
            .bg(if is_selected {
                primary
            } else {
                Hsla::transparent_black()
            })
            .text_color(if is_selected { primary_fg } else { fg })
            .hover(|s| {
                if is_selected {
                    s.bg(primary)
                } else {
                    s.bg(muted.opacity(0.6))
                }
            })
            .on_click(cx.listener(move |this, ev: &ClickEvent, _window, cx| {
                this.sidebar_sections.selected_ref = Some(click_key.clone());
                if ev.click_count() >= 2 && !is_current {
                    let target = click_name.clone();
                    let prev_ref = {
                        let repo = this.repo.read(cx);
                        match &repo.head {
                            Some(corallum_core::gix_repo::HeadInfo::Branch { name, .. }) => {
                                Some(name.clone())
                            }
                            Some(corallum_core::gix_repo::HeadInfo::Detached { oid }) => {
                                Some(oid.clone())
                            }
                            _ => None,
                        }
                    };
                    let undo = prev_ref.map(|r| crate::repo_entity::UndoAction::CheckoutBack {
                        prev_ref: r,
                        label: format!("切换到分支 {target}"),
                    });
                    this.run_simple_op_with_undo("切换分支", undo, cx, move |runner, root| {
                        ops::checkout_branch(&runner, &root, &target).map_err(|err| err.to_string())
                    });
                } else if let Some(oid) = &click_oid {
                    this.center_mode = CenterMode::Graph;
                    this.select_commit(oid.clone(), cx);
                }
                cx.notify();
            }))
            .context_menu(move |menu, _window, cx| {
                let lang = crate::app_state::AppState::language(cx);
                let n_co = name.clone();
                let n_m = name.clone();
                let n_rb = name.clone();
                let n_nb = name.clone();
                let n_nt = name.clone();
                let n_rn = name.clone();
                let n_del = name.clone();
                let n_cp = name.clone();
                let oid_jmp = oid_opt.clone();
                let key_jmp = ref_key.clone();
                let oid_irb = oid_opt.clone();
                let gd_m = git_dir_owned.clone();
                let gd_rb = git_dir_owned.clone();
                let e_jmp = entity.clone();
                let e_co = entity.clone();
                let e_m = entity.clone();
                let e_rb = entity.clone();
                let e_irb = entity.clone();
                let e_nb = entity.clone();
                let e_nt = entity.clone();
                let e_rn = entity.clone();
                let e_del = entity.clone();

                let can_merge_rebase = !is_current && oid_opt.is_some();
                let menu = menu
                    .item(
                        PopupMenuItem::new(crate::i18n::tr(
                            lang,
                            "跳转到最新提交",
                            "Jump to Latest Commit",
                        ))
                        .disabled(oid_jmp.is_none())
                        .on_click(move |_, _, cx| {
                            if let Some(oid) = oid_jmp.clone() {
                                let rk = key_jmp.clone();
                                e_jmp.update(cx, |this, cx| {
                                    this.jump_to_commit_in_graph(oid, Some((rk, is_current)), cx);
                                });
                            }
                        }),
                    )
                    .item(
                        PopupMenuItem::new(format!(
                            "{} '{name}'",
                            crate::i18n::tr(lang, "切换到", "Checkout")
                        ))
                        .disabled(is_current)
                        .on_click(move |_, _, cx| {
                            let target = n_co.clone();
                            e_co.update(cx, |this, cx| {
                                this.run_simple_op_scoped(
                                    "切换分支",
                                    RefreshScope::STATUS
                                        | RefreshScope::REFS
                                        | RefreshScope::GRAPH
                                        | RefreshScope::OPERATION_STATE,
                                    cx,
                                    move |runner, root| {
                                        ops::checkout_branch(&runner, &root, &target)
                                            .map_err(|err| err.to_string())
                                    },
                                );
                            });
                        }),
                    )
                    .separator()
                    .item(
                        PopupMenuItem::new(if lang == corallum_workspace::AppLanguage::ZhCn {
                            format!("将 '{name}' 合并到 '{head_label}'…")
                        } else {
                            format!("Merge '{name}' into '{head_label}'…")
                        })
                        .disabled(!can_merge_rebase)
                        .on_click(move |_, _, cx| {
                            let target = n_m.clone();
                            let gd = gd_m.clone();
                            e_m.update(cx, |this, cx| {
                                this.run_simple_op_scoped(
                                    "合并分支",
                                    RefreshScope::STATUS
                                        | RefreshScope::REFS
                                        | RefreshScope::GRAPH
                                        | RefreshScope::OPERATION_STATE,
                                    cx,
                                    move |runner, root| {
                                        advanced_ops::merge(
                                            &runner,
                                            &root,
                                            &gd,
                                            &target,
                                            MergeOptions::default(),
                                        )
                                        .map(|_| ())
                                        .map_err(|err| err.to_string())
                                    },
                                );
                            });
                        }),
                    )
                    .item(
                        PopupMenuItem::new(if lang == corallum_workspace::AppLanguage::ZhCn {
                            format!("将 '{head_label}' 变基到 '{name}'…")
                        } else {
                            format!("Rebase '{head_label}' on '{name}'…")
                        })
                        .disabled(!can_merge_rebase)
                        .on_click(move |_, _, cx| {
                            let target = n_rb.clone();
                            let gd = gd_rb.clone();
                            e_rb.update(cx, |this, cx| {
                                this.run_simple_op_scoped(
                                    "变基",
                                    RefreshScope::STATUS
                                        | RefreshScope::REFS
                                        | RefreshScope::GRAPH
                                        | RefreshScope::OPERATION_STATE,
                                    cx,
                                    move |runner, root| {
                                        advanced_ops::rebase(&runner, &root, &gd, &target)
                                            .map(|_| ())
                                            .map_err(|err| err.to_string())
                                    },
                                );
                            });
                        }),
                    )
                    .item(
                        PopupMenuItem::new(if lang == corallum_workspace::AppLanguage::ZhCn {
                            format!("交互式变基 '{head_label}' 到 '{name}'…")
                        } else {
                            format!("Interactive Rebase '{head_label}' on '{name}'…")
                        })
                        .disabled(!can_merge_rebase)
                        .on_click(move |_, window, cx| {
                            if let Some(oid) = oid_irb.clone() {
                                e_irb.update(cx, |this, cx| {
                                    this.begin_interactive_rebase(oid, window, cx);
                                });
                            }
                        }),
                    )
                    .separator()
                    .item(
                        PopupMenuItem::new(crate::i18n::tr(lang, "新建分支…", "New Branch…"))
                            .on_click(move |_, window, cx| {
                                let base = n_nb.clone();
                                let entity = e_nb.clone();
                                dialogs::prompt_input_dialog(
                                    window,
                                    cx,
                                    "新建分支",
                                    format!("基于 `{base}` 创建新的本地分支："),
                                    "例如：feature/my-change",
                                    None,
                                    "创建",
                                    false,
                                    move |new_name, _window, cx| {
                                        let base = base.clone();
                                        entity.update(cx, |this, cx| {
                                            this.run_simple_op_scoped(
                                                "新建分支",
                                                RefreshScope::REFS | RefreshScope::GRAPH,
                                                cx,
                                                move |runner, root| {
                                                    ops::create_branch(
                                                        &runner,
                                                        &root,
                                                        &new_name,
                                                        Some(&base),
                                                    )
                                                    .map_err(|err| err.to_string())
                                                },
                                            );
                                        });
                                    },
                                );
                            }),
                    )
                    .item(
                        PopupMenuItem::new(crate::i18n::tr(lang, "新建标签…", "New Tag…"))
                            .on_click(move |_, window, cx| {
                                let base = n_nt.clone();
                                let entity = e_nt.clone();
                                dialogs::prompt_input_dialog(
                                    window,
                                    cx,
                                    "新建标签",
                                    format!("在 `{base}` 上创建轻量标签："),
                                    "例如：v1.0.0",
                                    None,
                                    "创建",
                                    false,
                                    move |tag_name, _window, cx| {
                                        let base = base.clone();
                                        entity.update(cx, |this, cx| {
                                            this.run_simple_op_scoped(
                                                "新建标签",
                                                RefreshScope::REFS | RefreshScope::GRAPH,
                                                cx,
                                                move |runner, root| {
                                                    ops::create_tag(
                                                        &runner,
                                                        &root,
                                                        &tag_name,
                                                        Some(&base),
                                                        None,
                                                    )
                                                    .map_err(|err| err.to_string())
                                                },
                                            );
                                        });
                                    },
                                );
                            }),
                    )
                    .item(
                        PopupMenuItem::new(crate::i18n::tr(lang, "重命名…", "Rename…")).on_click(
                            move |_, window, cx| {
                                let old = n_rn.clone();
                                let initial = old.clone();
                                let entity = e_rn.clone();
                                dialogs::prompt_input_dialog(
                                    window,
                                    cx,
                                    format!("重命名分支：{old}"),
                                    "输入新的分支名称。",
                                    "new-branch-name",
                                    Some(&initial),
                                    "重命名",
                                    false,
                                    move |new_name, _window, cx| {
                                        let old = old.clone();
                                        entity.update(cx, |this, cx| {
                                            this.run_simple_op_scoped(
                                                "重命名分支",
                                                RefreshScope::REFS | RefreshScope::GRAPH,
                                                cx,
                                                move |runner, root| {
                                                    ops::rename_branch(
                                                        &runner, &root, &old, &new_name,
                                                    )
                                                    .map_err(|err| err.to_string())
                                                },
                                            );
                                        });
                                    },
                                );
                            },
                        ),
                    )
                    .item(
                        PopupMenuItem::new(crate::i18n::tr(lang, "删除分支…", "Delete…"))
                            .disabled(is_current)
                            .on_click(move |_, window, cx| {
                                open_delete_branch_dialog(window, cx, e_del.clone(), n_del.clone());
                            }),
                    );
                let br_plugins = crate::plugin_bridge::mounted_commands(
                    cx,
                    corallum_plugin::PluginMountPoint::BranchMenu,
                );
                let hosting_opt = {
                    let repo = entity.read(cx).repo.read(cx);
                    repo.remotes
                        .iter()
                        .find(|r| r.name == "origin")
                        .or_else(|| repo.remotes.first())
                        .and_then(|r| {
                            corallum_core::HostingRemote::parse(&r.fetch_url)
                                .or_else(|| corallum_core::HostingRemote::parse(&r.push_url))
                        })
                };
                let mut menu = menu.separator().item(
                    PopupMenuItem::new(crate::i18n::tr(lang, "复制分支名", "Copy Branch Name"))
                        .on_click(move |_, _, cx| {
                            cx.write_to_clipboard(ClipboardItem::new_string(n_cp.clone()));
                        }),
                );
                if let Some(hosting) = hosting_opt {
                    let br_url = hosting.branch_url(&name);
                    let pr_url = hosting.pr_compare_url(&name);
                    menu = menu
                        .item(
                            PopupMenuItem::new(crate::i18n::tr(
                                lang,
                                "在浏览器中打开分支",
                                "Open Branch in Browser",
                            ))
                            .on_click(move |_, _, cx| {
                                cx.open_url(&br_url);
                            }),
                        )
                        .item(
                            PopupMenuItem::new(crate::i18n::tr(
                                lang,
                                "在浏览器中创建 PR / MR",
                                "Create PR / MR in Browser",
                            ))
                            .on_click(move |_, _, cx| {
                                cx.open_url(&pr_url);
                            }),
                        );
                }
                if !br_plugins.is_empty() {
                    menu = menu.separator();
                    for cmd in br_plugins {
                        let pid = cmd.plugin_id.clone();
                        let cid = cmd.command_id.clone();
                        let bname = name.clone();
                        let view = entity.clone();
                        menu = menu.item(PopupMenuItem::new(cmd.title).on_click(
                            move |_, window, cx| {
                                crate::plugin_bridge::invoke_from_repo_view(
                                    view.clone(),
                                    pid.clone(),
                                    cid.clone(),
                                    Some(bname.clone()),
                                    None,
                                    None,
                                    window,
                                    cx,
                                );
                            },
                        ));
                    }
                }
                menu
            })
            .child(
                div()
                    .w(px(12.))
                    .flex_shrink_0()
                    .text_color(if is_selected {
                        primary_fg
                    } else if is_current {
                        fg
                    } else {
                        muted_fg
                    })
                    .child(if is_current { "✓" } else { "⑂" }),
            )
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .truncate()
                    .font_weight(if is_current {
                        FontWeight::BOLD
                    } else {
                        FontWeight::NORMAL
                    })
                    .child(leaf.to_string()),
            )
            .when(upstream_gone, |row| {
                row.child(
                    div()
                        .flex_shrink_0()
                        .text_color(if is_selected { primary_fg } else { warning })
                        .child("⚠"),
                )
            })
            .when_some(tracking_label, |row, text| {
                row.child(
                    div()
                        .flex_shrink_0()
                        .pr_1()
                        .text_xs()
                        .text_color(if is_selected {
                            primary_fg.opacity(0.9)
                        } else {
                            muted_fg
                        })
                        .child(text),
                )
            })
            .child(action_buttons)
            .into_any_element()
    }

    #[allow(clippy::too_many_arguments)]
    fn render_remote_branch_row(
        &self,
        leaf: &str,
        full_name: &str,
        default_local_name: &str,
        target_oid: Option<&str>,
        id_prefix: &str,
        indent: Pixels,
        head_branch: Option<&str>,
        graph_filter: &GraphBranchFilter,
        git_dir: &std::path::Path,
        muted: Hsla,
        muted_fg: Hsla,
        fg: Hsla,
        primary: Hsla,
        primary_fg: Hsla,
        warning: Hsla,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let full = full_name.to_string();
        let default_local = default_local_name.to_string();
        let ref_key = format!("remote:{full}");
        let is_selected = self.sidebar_sections.selected_ref.as_deref() == Some(ref_key.as_str());
        let oid_opt = target_oid.map(str::to_string);
        let head_label = head_branch.unwrap_or("HEAD").to_string();
        let git_dir_owned = git_dir.to_path_buf();
        let entity = cx.entity();

        let click_oid = oid_opt.clone();
        let click_key = ref_key.clone();
        let action_buttons = self.render_branch_filter_buttons(
            id_prefix,
            &ref_key,
            &full,
            false,
            is_selected,
            graph_filter,
            muted,
            muted_fg,
            primary,
            primary_fg,
            warning,
            cx,
        );

        h_flex()
            .id(ElementId::from(format!("{id_prefix}:{}:{full}", self.id)))
            .w_full()
            .h(px(SIDEBAR_ROW_HEIGHT))
            .overflow_hidden()
            .pl(indent + px(4.))
            .pr_2()
            .rounded_none()
            .gap_1p5()
            .items_center()
            .cursor_pointer()
            .text_xs()
            .bg(if is_selected {
                primary
            } else {
                Hsla::transparent_black()
            })
            .text_color(if is_selected { primary_fg } else { fg })
            .hover(|s| {
                if is_selected {
                    s.bg(primary)
                } else {
                    s.bg(muted.opacity(0.6))
                }
            })
            .on_click(cx.listener(move |this, _, _window, cx| {
                this.sidebar_sections.selected_ref = Some(click_key.clone());
                if let Some(oid) = &click_oid {
                    this.center_mode = CenterMode::Graph;
                    this.select_commit(oid.clone(), cx);
                }
                cx.notify();
            }))
            .context_menu(move |menu, _window, cx| {
                let lang = crate::app_state::AppState::language(cx);
                let f_co = full.clone();
                let dl_co = default_local.clone();
                let f_m = full.clone();
                let f_rb = full.clone();
                let f_nb = full.clone();
                let f_nt = full.clone();
                let f_cp = full.clone();
                let oid_jmp = oid_opt.clone();
                let key_jmp = ref_key.clone();
                let oid_irb = oid_opt.clone();
                let gd_m = git_dir_owned.clone();
                let gd_rb = git_dir_owned.clone();
                let e_jmp = entity.clone();
                let e_co = entity.clone();
                let e_m = entity.clone();
                let e_rb = entity.clone();
                let e_irb = entity.clone();
                let e_nb = entity.clone();
                let e_nt = entity.clone();

                let can_act = oid_opt.is_some();
                let menu = menu
                    .item(
                        PopupMenuItem::new(crate::i18n::tr(
                            lang,
                            "跳转到最新提交",
                            "Jump to Latest Commit",
                        ))
                        .disabled(oid_jmp.is_none())
                        .on_click(move |_, _, cx| {
                            if let Some(oid) = oid_jmp.clone() {
                                let rk = key_jmp.clone();
                                e_jmp.update(cx, |this, cx| {
                                    this.jump_to_commit_in_graph(oid, Some((rk, false)), cx);
                                });
                            }
                        }),
                    )
                    .item(
                        PopupMenuItem::new(crate::i18n::tr(lang, "检出远端分支…", "Checkout…"))
                            .on_click(move |_, window, cx| {
                                let remote_ref = f_co.clone();
                                let initial = dl_co.clone();
                                let entity = e_co.clone();
                                dialogs::prompt_input_dialog(
                                    window,
                                    cx,
                                    "检出远端分支",
                                    format!("从 `{remote_ref}` 创建并切换本地跟踪分支："),
                                    "本地分支名",
                                    Some(&initial),
                                    "检出",
                                    false,
                                    move |local_name, _window, cx| {
                                        let remote_ref = remote_ref.clone();
                                        entity.update(cx, |this, cx| {
                                            this.run_simple_op_scoped(
                                                "检出远端分支",
                                                RefreshScope::STATUS
                                                    | RefreshScope::REFS
                                                    | RefreshScope::GRAPH
                                                    | RefreshScope::OPERATION_STATE,
                                                cx,
                                                move |runner, root| {
                                                    runner
                                                        .run(CliRequest::write(
                                                            root,
                                                            [
                                                                "checkout",
                                                                "-b",
                                                                local_name.as_str(),
                                                                "--track",
                                                                remote_ref.as_str(),
                                                            ],
                                                        ))
                                                        .map(|_| ())
                                                        .map_err(|err| err.to_string())
                                                },
                                            );
                                        });
                                    },
                                );
                            }),
                    )
                    .separator()
                    .item(
                        PopupMenuItem::new(if lang == corallum_workspace::AppLanguage::ZhCn {
                            format!("合并到 '{head_label}'…")
                        } else {
                            format!("Merge into '{head_label}'…")
                        })
                        .disabled(!can_act)
                        .on_click(move |_, _, cx| {
                            let target = f_m.clone();
                            let gd = gd_m.clone();
                            e_m.update(cx, |this, cx| {
                                this.run_simple_op_scoped(
                                    "合并远端分支",
                                    RefreshScope::STATUS
                                        | RefreshScope::REFS
                                        | RefreshScope::GRAPH
                                        | RefreshScope::OPERATION_STATE,
                                    cx,
                                    move |runner, root| {
                                        advanced_ops::merge(
                                            &runner,
                                            &root,
                                            &gd,
                                            &target,
                                            MergeOptions::default(),
                                        )
                                        .map(|_| ())
                                        .map_err(|err| err.to_string())
                                    },
                                );
                            });
                        }),
                    )
                    .item(
                        PopupMenuItem::new(if lang == corallum_workspace::AppLanguage::ZhCn {
                            format!("将 '{head_label}' 变基到 '{full}'…")
                        } else {
                            format!("Rebase '{head_label}' on '{full}'…")
                        })
                        .disabled(!can_act)
                        .on_click(move |_, _, cx| {
                            let target = f_rb.clone();
                            let gd = gd_rb.clone();
                            e_rb.update(cx, |this, cx| {
                                this.run_simple_op_scoped(
                                    "变基",
                                    RefreshScope::STATUS
                                        | RefreshScope::REFS
                                        | RefreshScope::GRAPH
                                        | RefreshScope::OPERATION_STATE,
                                    cx,
                                    move |runner, root| {
                                        advanced_ops::rebase(&runner, &root, &gd, &target)
                                            .map(|_| ())
                                            .map_err(|err| err.to_string())
                                    },
                                );
                            });
                        }),
                    )
                    .item(
                        PopupMenuItem::new(if lang == corallum_workspace::AppLanguage::ZhCn {
                            format!("交互式变基 '{head_label}' 到 '{full}'…")
                        } else {
                            format!("Interactive Rebase '{head_label}' on '{full}'…")
                        })
                        .disabled(!can_act)
                        .on_click(move |_, window, cx| {
                            if let Some(oid) = oid_irb.clone() {
                                e_irb.update(cx, |this, cx| {
                                    this.begin_interactive_rebase(oid, window, cx);
                                });
                            }
                        }),
                    )
                    .separator()
                    .item(
                        PopupMenuItem::new(crate::i18n::tr(lang, "新建分支…", "New Branch…"))
                            .on_click(move |_, window, cx| {
                                let base = f_nb.clone();
                                let entity = e_nb.clone();
                                dialogs::prompt_input_dialog(
                                    window,
                                    cx,
                                    "新建分支",
                                    format!("基于 `{base}` 创建新的本地分支："),
                                    "例如：feature/my-change",
                                    None,
                                    "创建",
                                    false,
                                    move |new_name, _window, cx| {
                                        let base = base.clone();
                                        entity.update(cx, |this, cx| {
                                            this.run_simple_op_scoped(
                                                "新建分支",
                                                RefreshScope::REFS | RefreshScope::GRAPH,
                                                cx,
                                                move |runner, root| {
                                                    ops::create_branch(
                                                        &runner,
                                                        &root,
                                                        &new_name,
                                                        Some(&base),
                                                    )
                                                    .map_err(|err| err.to_string())
                                                },
                                            );
                                        });
                                    },
                                );
                            }),
                    )
                    .item(
                        PopupMenuItem::new(crate::i18n::tr(lang, "新建标签…", "New Tag…"))
                            .on_click(move |_, window, cx| {
                                let base = f_nt.clone();
                                let entity = e_nt.clone();
                                dialogs::prompt_input_dialog(
                                    window,
                                    cx,
                                    "新建标签",
                                    format!("在 `{base}` 上创建轻量标签："),
                                    "例如：v1.0.0",
                                    None,
                                    "创建",
                                    false,
                                    move |tag_name, _window, cx| {
                                        let base = base.clone();
                                        entity.update(cx, |this, cx| {
                                            this.run_simple_op_scoped(
                                                "新建标签",
                                                RefreshScope::REFS | RefreshScope::GRAPH,
                                                cx,
                                                move |runner, root| {
                                                    ops::create_tag(
                                                        &runner,
                                                        &root,
                                                        &tag_name,
                                                        Some(&base),
                                                        None,
                                                    )
                                                    .map_err(|err| err.to_string())
                                                },
                                            );
                                        });
                                    },
                                );
                            }),
                    );
                let br_plugins = crate::plugin_bridge::mounted_commands(
                    cx,
                    corallum_plugin::PluginMountPoint::BranchMenu,
                );
                let mut menu = menu.separator().item(
                    PopupMenuItem::new(crate::i18n::tr(lang, "复制分支名", "Copy Branch Name"))
                        .on_click(move |_, _, cx| {
                            cx.write_to_clipboard(ClipboardItem::new_string(f_cp.clone()));
                        }),
                );
                if !br_plugins.is_empty() {
                    menu = menu.separator();
                    for cmd in br_plugins {
                        let pid = cmd.plugin_id.clone();
                        let cid = cmd.command_id.clone();
                        let bname = full.clone();
                        let view = entity.clone();
                        menu = menu.item(PopupMenuItem::new(cmd.title).on_click(
                            move |_, window, cx| {
                                crate::plugin_bridge::invoke_from_repo_view(
                                    view.clone(),
                                    pid.clone(),
                                    cid.clone(),
                                    Some(bname.clone()),
                                    None,
                                    None,
                                    window,
                                    cx,
                                );
                            },
                        ));
                    }
                }
                menu
            })
            .child(
                div()
                    .w(px(12.))
                    .flex_shrink_0()
                    .text_color(if is_selected { primary_fg } else { muted_fg })
                    .child("⑂"),
            )
            .child(div().flex_1().min_w_0().truncate().child(leaf.to_string()))
            .child(action_buttons)
            .into_any_element()
    }

    #[allow(clippy::too_many_arguments)]
    fn render_tag_row(
        &self,
        tag: &RefInfo,
        muted: Hsla,
        muted_fg: Hsla,
        fg: Hsla,
        primary: Hsla,
        primary_fg: Hsla,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let name = tag.name.clone();
        let ref_key = format!("tag:{name}");
        let is_selected = self.sidebar_sections.selected_ref.as_deref() == Some(ref_key.as_str());
        let oid_opt = tag.target_oid.clone();
        let entity = cx.entity();
        let click_oid = oid_opt.clone();
        let click_key = ref_key.clone();

        h_flex()
            .id(ElementId::from(format!("sb-tag:{}:{name}", self.id)))
            .w_full()
            .h(px(SIDEBAR_ROW_HEIGHT))
            .overflow_hidden()
            .pl(px(20.))
            .pr_2()
            .rounded_none()
            .gap_1p5()
            .items_center()
            .cursor_pointer()
            .text_xs()
            .bg(if is_selected {
                primary
            } else {
                Hsla::transparent_black()
            })
            .text_color(if is_selected { primary_fg } else { fg })
            .hover(|s| {
                if is_selected {
                    s.bg(primary)
                } else {
                    s.bg(muted.opacity(0.6))
                }
            })
            .on_click(cx.listener(move |this, _, _window, cx| {
                this.sidebar_sections.selected_ref = Some(click_key.clone());
                if let Some(oid) = &click_oid {
                    this.center_mode = CenterMode::Graph;
                    this.select_commit(oid.clone(), cx);
                }
                cx.notify();
            }))
            .context_menu({
                let name = name.clone();
                move |menu, _window, cx| {
                    let lang = crate::app_state::AppState::language(cx);
                    let oid_jmp = oid_opt.clone();
                    let n_nb = name.clone();
                    let n_del = name.clone();
                    let n_cp = name.clone();
                    let e_jmp = entity.clone();
                    let e_nb = entity.clone();
                    let e_del = entity.clone();
                    menu.item(
                        PopupMenuItem::new(crate::i18n::tr(
                            lang,
                            "跳转到对应提交",
                            "Jump to Commit",
                        ))
                        .disabled(oid_jmp.is_none())
                        .on_click(move |_, _, cx| {
                            if let Some(oid) = oid_jmp.clone() {
                                e_jmp.update(cx, |this, cx| {
                                    this.jump_to_commit_in_graph(oid, None, cx);
                                });
                            }
                        }),
                    )
                    .item(
                        PopupMenuItem::new(crate::i18n::tr(lang, "新建分支…", "New Branch…"))
                            .on_click(move |_, window, cx| {
                                let base = n_nb.clone();
                                let entity = e_nb.clone();
                                dialogs::prompt_input_dialog(
                                    window,
                                    cx,
                                    "新建分支",
                                    format!("基于标签 `{base}` 创建分支："),
                                    "例如：hotfix/v1",
                                    None,
                                    "创建",
                                    false,
                                    move |new_name, _window, cx| {
                                        let base = base.clone();
                                        entity.update(cx, |this, cx| {
                                            this.run_simple_op_scoped(
                                                "新建分支",
                                                RefreshScope::REFS | RefreshScope::GRAPH,
                                                cx,
                                                move |runner, root| {
                                                    ops::create_branch(
                                                        &runner,
                                                        &root,
                                                        &new_name,
                                                        Some(&base),
                                                    )
                                                    .map_err(|err| err.to_string())
                                                },
                                            );
                                        });
                                    },
                                );
                            }),
                    )
                    .separator()
                    .item(
                        PopupMenuItem::new(crate::i18n::tr(lang, "删除标签…", "Delete Tag…"))
                            .on_click(move |_, window, cx| {
                                let tname = n_del.clone();
                                let entity = e_del.clone();
                                dialogs::confirm_dialog(
                                    window,
                                    cx,
                                    format!("删除标签：{tname}"),
                                    "删除本地标签无法自动恢复，确定继续吗？",
                                    "删除",
                                    true,
                                    move |_, _, cx| {
                                        let tname = tname.clone();
                                        entity.update(cx, |this, cx| {
                                            this.run_simple_op_scoped(
                                                "删除标签",
                                                RefreshScope::REFS | RefreshScope::GRAPH,
                                                cx,
                                                move |runner, root| {
                                                    ops::delete_tag(&runner, &root, &tname)
                                                        .map_err(|err| err.to_string())
                                                },
                                            );
                                        });
                                    },
                                );
                            }),
                    )
                    .separator()
                    .item(
                        PopupMenuItem::new(crate::i18n::tr(lang, "复制标签名", "Copy Tag Name"))
                            .on_click(move |_, _, cx| {
                                cx.write_to_clipboard(ClipboardItem::new_string(n_cp.clone()));
                            }),
                    )
                }
            })
            .child(
                div()
                    .w(px(12.))
                    .flex_shrink_0()
                    .text_color(if is_selected { primary_fg } else { muted_fg })
                    .child("◇"),
            )
            .child(div().flex_1().min_w_0().truncate().child(name))
            .into_any_element()
    }

    #[allow(clippy::too_many_arguments)]
    fn render_stash_row(
        &self,
        stash: &StashEntry,
        muted: Hsla,
        muted_fg: Hsla,
        fg: Hsla,
        primary: Hsla,
        primary_fg: Hsla,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let index = stash.index;
        let message = stash.message.clone();
        let ref_key = format!("stash:{index}");
        let is_selected = self.sidebar_sections.selected_ref.as_deref() == Some(ref_key.as_str());
        let oid_click = stash.oid.clone();
        let key_click = ref_key.clone();
        let entity = cx.entity();

        h_flex()
            .id(ElementId::from(format!("sb-stash:{}:{index}", self.id)))
            .w_full()
            .h(px(SIDEBAR_ROW_HEIGHT))
            .overflow_hidden()
            .pl(px(20.))
            .pr_2()
            .rounded_none()
            .gap_1p5()
            .items_center()
            .cursor_pointer()
            .text_xs()
            .bg(if is_selected {
                primary
            } else {
                Hsla::transparent_black()
            })
            .text_color(if is_selected { primary_fg } else { fg })
            .hover(|s| {
                if is_selected {
                    s.bg(primary)
                } else {
                    s.bg(muted.opacity(0.6))
                }
            })
            .tooltip(move |window, cx| {
                let text = format!("stash@{{{index}}}: {message}");
                gpui_kit::component::tooltip::Tooltip::new(text).build(window, cx)
            })
            .on_click(cx.listener(move |this, _, _window, cx| {
                this.sidebar_sections.selected_ref = Some(key_click.clone());
                this.inspector_mode = super::InspectorMode::Details;
                if let Some(oid) = &oid_click {
                    this.select_commit(oid.clone(), cx);
                } else {
                    let runner = crate::app_state::AppState::runner(cx);
                    let root = this.repo.read(cx).root.clone();
                    let selector = format!("stash@{{{index}}}");
                    cx.spawn(async move |this, cx| {
                        let resolved = cx
                            .background_executor()
                            .spawn(async move {
                                runner
                                    .run(CliRequest::read(root, ["rev-parse", &selector]))
                                    .ok()
                                    .map(|o| o.stdout.trim().to_string())
                                    .filter(|s| !s.is_empty())
                            })
                            .await;
                        if let Some(oid) = resolved {
                            let _ = this.update(cx, |this, cx| {
                                this.select_commit(oid, cx);
                                cx.notify();
                            });
                        }
                    })
                    .detach();
                }
                cx.notify();
            }))
            .context_menu(move |menu, _window, cx| {
                let lang = crate::app_state::AppState::language(cx);
                let e_a = entity.clone();
                let e_p = entity.clone();
                let e_d = entity.clone();
                menu.item(
                    PopupMenuItem::new(crate::i18n::tr(lang, "应用 Stash (Apply)", "Apply Stash"))
                        .on_click(move |_, _, cx| {
                            e_a.update(cx, |this, cx| {
                                this.run_simple_op_scoped(
                                    "应用 Stash",
                                    RefreshScope::STATUS | RefreshScope::STASH,
                                    cx,
                                    move |runner, root| {
                                        ops::stash_apply(&runner, &root, index)
                                            .map_err(|err| err.to_string())
                                    },
                                );
                            });
                        }),
                )
                .item(
                    PopupMenuItem::new(crate::i18n::tr(lang, "弹出 Stash (Pop)", "Pop Stash"))
                        .on_click(move |_, _, cx| {
                            e_p.update(cx, |this, cx| {
                                this.run_simple_op_scoped(
                                    "弹出 Stash",
                                    RefreshScope::STATUS | RefreshScope::STASH,
                                    cx,
                                    move |runner, root| {
                                        ops::stash_pop(&runner, &root, index)
                                            .map_err(|err| err.to_string())
                                    },
                                );
                            });
                        }),
                )
                .separator()
                .item(
                    PopupMenuItem::new(crate::i18n::tr(lang, "删除 Stash…", "Drop Stash…"))
                        .on_click(move |_, window, cx| {
                            let entity = e_d.clone();
                            dialogs::confirm_dialog(
                                window,
                                cx,
                                format!("丢弃 stash@{{{index}}}"),
                                "该 Stash 将被永久删除，确定继续吗？",
                                "丢弃",
                                true,
                                move |_, _, cx| {
                                    entity.update(cx, |this, cx| {
                                        this.run_simple_op_scoped(
                                            "丢弃 Stash",
                                            RefreshScope::STASH,
                                            cx,
                                            move |runner, root| {
                                                ops::stash_drop(&runner, &root, index)
                                                    .map_err(|err| err.to_string())
                                            },
                                        );
                                    });
                                },
                            );
                        }),
                )
            })
            .child(
                div()
                    .w(px(12.))
                    .flex_shrink_0()
                    .text_color(muted_fg)
                    .child("▤"),
            )
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .truncate()
                    .child(stash.message.clone()),
            )
            .into_any_element()
    }
}

fn section_header(
    toggle: Button,
    title: &'static str,
    action: Option<Button>,
    muted_fg: Hsla,
) -> AnyElement {
    h_flex()
        .w_full()
        .h(px(SIDEBAR_HEADER_HEIGHT))
        .overflow_hidden()
        .px_1()
        .items_center()
        .gap_0p5()
        .child(toggle)
        .child(
            div()
                .text_xs()
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(muted_fg)
                .truncate()
                .child(title),
        )
        .child(div().flex_1())
        .when_some(action, |row, btn| row.child(btn))
        .into_any_element()
}

fn tiny_empty(text: &'static str, muted_fg: Hsla) -> AnyElement {
    h_flex()
        .w_full()
        .h(px(SIDEBAR_ROW_HEIGHT))
        .overflow_hidden()
        .pl(px(28.))
        .items_center()
        .text_xs()
        .text_color(muted_fg)
        .child(text)
        .into_any_element()
}

/// Three-button delete dialog matching Fork/Git Extensions safety semantics:
/// Cancel / Safe delete (`-d`) / Force delete (`-D`).
fn open_delete_branch_dialog(
    window: &mut Window,
    cx: &mut App,
    entity: Entity<RepoView>,
    name: String,
) {
    let lang = AppState::language(cx);
    let title = match lang {
        corallum_workspace::AppLanguage::ZhCn => format!("删除分支：{name}"),
        corallum_workspace::AppLanguage::EnUs => format!("Delete Branch: {name}"),
    };
    let description = match lang {
        corallum_workspace::AppLanguage::ZhCn => {
            format!("请选择删除 `{name}` 的方式：安全删除（-d）会拒绝删除尚未合并的分支。")
        }
        corallum_workspace::AppLanguage::EnUs => format!(
            "Choose how to delete `{name}`: Safe Delete (-d) refuses to delete unmerged branches."
        ),
    };
    let name_safe = name.clone();
    let name_force = name.clone();
    let entity_force = entity.clone();
    window.open_dialog(cx, move |dialog, _, _| {
        let entity = entity.clone();
        let entity_force = entity_force.clone();
        let name_safe = name_safe.clone();
        let name_force = name_force.clone();
        dialog
            .title(title.clone())
            .overlay_closable(true)
            .child(div().text_sm().child(description.clone()))
            .footer(
                h_flex()
                    .w_full()
                    .justify_end()
                    .gap_2()
                    .child(
                        Button::new("branch-delete-cancel")
                            .ghost()
                            .label(crate::i18n::t(lang, "common.cancel"))
                            .tooltip(crate::i18n::tr(
                                lang,
                                "取消删除并关闭对话框",
                                "Cancel deletion and close dialog",
                            ))
                            .on_click(|_, window, cx| {
                                window.close_dialog(cx);
                            }),
                    )
                    .child(
                        Button::new("branch-delete-safe")
                            .outline()
                            .label(crate::i18n::tr(lang, "安全删除 (-d)", "Safe Delete (-d)"))
                            .tooltip(crate::i18n::tr(
                                lang,
                                "仅在分支已合并时删除（git branch -d）",
                                "Delete only if fully merged (git branch -d)",
                            ))
                            .on_click(move |_, window, cx| {
                                let name = name_safe.clone();
                                entity.update(cx, |this, cx| {
                                    let undo = this
                                        .repo
                                        .read(cx)
                                        .refs
                                        .local_branches
                                        .iter()
                                        .find(|b| b.name == name)
                                        .and_then(|b| b.target_oid.clone())
                                        .map(|oid| {
                                            crate::repo_entity::UndoAction::RecreateBranch {
                                                name: name.clone(),
                                                oid,
                                                label: format!("删除分支 {name}"),
                                            }
                                        });
                                    this.run_simple_op_with_undo(
                                        "删除分支",
                                        undo,
                                        cx,
                                        move |runner, root| {
                                            ops::delete_branch(&runner, &root, &name, false)
                                                .map_err(|err| err.to_string())
                                        },
                                    );
                                });
                                window.close_dialog(cx);
                            }),
                    )
                    .child(
                        Button::new("branch-delete-force")
                            .with_variant(ButtonVariant::Danger)
                            .label(crate::i18n::tr(lang, "强制删除 (-D)", "Force Delete (-D)"))
                            .tooltip(crate::i18n::tr(
                                lang,
                                "即使分支未合并也强制删除（git branch -D）",
                                "Force delete even if unmerged (git branch -D)",
                            ))
                            .on_click(move |_, window, cx| {
                                let name = name_force.clone();
                                entity_force.update(cx, |this, cx| {
                                    let undo = this
                                        .repo
                                        .read(cx)
                                        .refs
                                        .local_branches
                                        .iter()
                                        .find(|b| b.name == name)
                                        .and_then(|b| b.target_oid.clone())
                                        .map(|oid| {
                                            crate::repo_entity::UndoAction::RecreateBranch {
                                                name: name.clone(),
                                                oid,
                                                label: format!("强制删除分支 {name}"),
                                            }
                                        });
                                    this.run_simple_op_with_undo(
                                        "强制删除分支",
                                        undo,
                                        cx,
                                        move |runner, root| {
                                            ops::delete_branch(&runner, &root, &name, true)
                                                .map_err(|err| err.to_string())
                                        },
                                    );
                                });
                                window.close_dialog(cx);
                            }),
                    )
                    .into_any_element(),
            )
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample_ref(name: &str) -> RefInfo {
        RefInfo {
            name: name.to_string(),
            target_oid: Some("0123456789abcdef0123456789abcdef01234567".to_string()),
        }
    }

    #[::core::prelude::v1::test]
    fn sidebar_row_heights_distinguish_headers_and_items() {
        assert_eq!(
            SidebarRow::PinnedHeader.height(),
            SIDEBAR_PINNED_HEADER_HEIGHT
        );
        assert_eq!(
            SidebarRow::BranchesHeader { open: true }.height(),
            SIDEBAR_HEADER_HEIGHT
        );
        assert_eq!(
            SidebarRow::RemotesHeader { open: false }.height(),
            SIDEBAR_HEADER_HEIGHT
        );
        assert_eq!(
            SidebarRow::LocalFolder {
                folder: "feat".into(),
                folder_path: "feat".into(),
                depth: 0,
                collapsed: false,
            }
            .height(),
            SIDEBAR_ROW_HEIGHT
        );
    }

    #[::core::prelude::v1::test]
    fn local_and_remote_ref_trees_group_and_respect_fold_state() {
        let refs = vec![
            sample_ref("main"),
            sample_ref("feat/ui/merge"),
            sample_ref("feat/core/diff"),
        ];
        let tree = build_ref_tree(&refs);

        let mut collapsed = HashSet::new();
        collapsed.insert("feat/ui".to_string());
        let mut local_rows = Vec::new();
        flatten_local_tree(&tree, "", 0, false, &collapsed, &mut local_rows);
        assert!(local_rows.iter().any(|r| matches!(r, SidebarRow::LocalFolder { folder_path, collapsed: true, .. } if folder_path == "feat/ui")));
        assert!(
            !local_rows
                .iter()
                .any(|r| matches!(r, SidebarRow::LocalBranch { leaf, .. } if leaf == "merge"))
        );
        assert!(
            local_rows
                .iter()
                .any(|r| matches!(r, SidebarRow::LocalBranch { leaf, .. } if leaf == "diff"))
        );

        // While filtering, collapsed folders are auto-expanded.
        let mut filtered_rows = Vec::new();
        flatten_local_tree(&tree, "", 0, true, &collapsed, &mut filtered_rows);
        assert!(
            filtered_rows
                .iter()
                .any(|r| matches!(r, SidebarRow::LocalBranch { leaf, .. } if leaf == "merge"))
        );

        // Remote tree starts collapsed unless expanded or filtering.
        let mut rem_collapsed = Vec::new();
        flatten_remote_tree(
            &tree,
            "origin",
            "",
            0,
            false,
            &HashSet::new(),
            &mut rem_collapsed,
        );
        assert!(rem_collapsed.iter().any(|r| matches!(
            r,
            SidebarRow::RemoteFolder {
                expanded: false,
                ..
            }
        )));
        assert!(
            !rem_collapsed
                .iter()
                .any(|r| matches!(r, SidebarRow::RemoteBranch { leaf, .. } if leaf == "diff"))
        );

        let mut expanded = HashSet::new();
        expanded.insert("rem:origin/feat".to_string());
        expanded.insert("rem:origin/feat/core".to_string());
        let mut rem_expanded = Vec::new();
        flatten_remote_tree(&tree, "origin", "", 0, false, &expanded, &mut rem_expanded);
        assert!(rem_expanded.iter().any(|r| matches!(r, SidebarRow::RemoteBranch { full_name, depth: 2, .. } if full_name == "origin/feat/core/diff")));
        let folder_order: Vec<&str> = rem_expanded
            .iter()
            .filter_map(|r| match r {
                SidebarRow::RemoteFolder { folder_path, .. } => Some(folder_path.as_str()),
                _ => None,
            })
            .collect();
        assert_eq!(folder_order, vec!["feat", "feat/core", "feat/ui"]);
    }
}
