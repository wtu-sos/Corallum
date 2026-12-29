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

use gpui_kit::component::button::{Button, ButtonVariant, ButtonVariants as _};
use gpui_kit::component::input::Input;
use gpui_kit::component::menu::{ContextMenuExt as _, PopupMenuItem};
use gpui_kit::component::scroll::ScrollableElement as _;
use gpui_kit::component::{ActiveTheme as _, WindowExt as _, h_flex, v_flex};
use gpui_kit::prelude::*;
use gpui_kit::*;

use corallum_core::advanced_ops::{self, MergeOptions};
use corallum_core::cli::CliRequest;
use corallum_core::gix_repo::{HeadInfo, RefInfo};
use corallum_core::ops::{self, StashEntry};
use corallum_core::submodule::{self, SubmoduleState};
use corallum_workspace::RefreshScope;

use super::{CenterMode, RepoView};
use crate::dialogs;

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
        }
    }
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

impl RepoView {
    pub(super) fn render_sidebar(&mut self, cx: &mut Context<Self>) -> AnyElement {
        let theme = cx.theme();
        let border = theme.border;
        let muted = theme.muted;
        let muted_fg = theme.muted_foreground;
        let fg = theme.foreground;
        let primary = theme.primary;
        let primary_fg = theme.primary_foreground;
        let success = theme.success;
        let danger = theme.danger;
        let warning = theme.warning;

        let filter_query = self
            .sidebar_filter_input
            .read(cx)
            .value()
            .trim()
            .to_lowercase();
        let filtering = !filter_query.is_empty();

        let (
            repo_name,
            repo_root,
            git_dir,
            dirty_count,
            local_branches,
            remote_branches,
            tags,
            stashes,
            remotes,
            submodules,
            head_branch,
            loaded,
        ) = {
            let repo = self.repo.read(cx);
            (
                repo.display_name(),
                repo.root.clone(),
                repo.git_dir.clone(),
                repo.status.total_changes(),
                repo.refs.local_branches.clone(),
                repo.refs.remote_branches.clone(),
                repo.refs.tags.clone(),
                repo.stashes.clone(),
                repo.remotes.clone(),
                repo.submodules.clone(),
                match &repo.head {
                    Some(HeadInfo::Branch { name, .. }) => Some(name.clone()),
                    _ => None,
                },
                repo.loaded_once,
            )
        };

        let matches_filter =
            |text: &str| filter_query.is_empty() || text.to_lowercase().contains(&filter_query);

        // ---------------- Pinned Fork-style top navigation ----------------
        let changes_active = self.center_mode == CenterMode::Changes;
        let commits_active = self.center_mode == CenterMode::Graph;
        let nav_row = |id: String, icon: &'static str, label: String, active: bool| {
            h_flex()
                .id(ElementId::from(id))
                .w_full()
                .px_2()
                .py_1()
                .rounded_md()
                .gap_2()
                .items_center()
                .cursor_pointer()
                .text_xs()
                .font_weight(if active {
                    FontWeight::SEMIBOLD
                } else {
                    FontWeight::NORMAL
                })
                .bg(if active {
                    muted.opacity(0.95)
                } else {
                    Hsla::transparent_black()
                })
                .text_color(if active { fg } else { fg.opacity(0.88) })
                .hover(|s| s.bg(muted.opacity(0.65)))
                .child(
                    div()
                        .w(px(14.))
                        .flex_shrink_0()
                        .flex()
                        .justify_center()
                        .text_color(muted_fg)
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
                    .child(repo_name),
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
                    format!("sb-nav-commits:{}", self.id),
                    "◉",
                    "All Commits".to_string(),
                    commits_active,
                )
                .on_click(cx.listener(|this, _, _window, cx| {
                    this.set_center_mode(CenterMode::Graph, cx);
                })),
            )
            .child(
                div()
                    .pt_1p5()
                    .px_1()
                    .child(Input::new(&self.sidebar_filter_input)),
            );

        let mut list = v_flex().w_full().gap_0p5().px_1p5().pb_3();

        // ---------------- Branches (hierarchical `/` tree) ----------------
        let local_filtered: Vec<RefInfo> = local_branches
            .into_iter()
            .filter(|b| matches_filter(&b.name))
            .collect();
        let open = self.sidebar_sections.local_branches || filtering;
        let toggle = Button::new(format!("sb-tog-br:{}", self.id))
            .ghost()
            .compact()
            .label(if open { "▾" } else { "▸" })
            .on_click(cx.listener(|this, _, _window, cx| {
                this.sidebar_sections.local_branches = !this.sidebar_sections.local_branches;
                cx.notify();
            }));
        let add_branch = Button::new(format!("sb-add-br:{}", self.id))
            .ghost()
            .compact()
            .label("+")
            .tooltip("新建分支")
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
                            this.run_simple_op("新建分支", cx, move |runner, root| {
                                ops::create_branch(&runner, &root, &name, None)
                                    .map_err(|err| err.to_string())
                            });
                        });
                    },
                );
            }));
        list = list.child(section_header(
            toggle,
            "Branches",
            Some(add_branch),
            muted_fg,
        ));
        if open {
            if local_filtered.is_empty() {
                list = list.child(tiny_empty(
                    if loaded {
                        "无匹配分支"
                    } else {
                        "加载中…"
                    },
                    muted_fg,
                ));
            } else {
                let tree = build_ref_tree(&local_filtered);
                let mut rows = Vec::new();
                self.render_local_tree(
                    &tree,
                    "",
                    0,
                    filtering,
                    head_branch.as_deref(),
                    &git_dir,
                    muted,
                    muted_fg,
                    fg,
                    primary,
                    primary_fg,
                    &mut rows,
                    cx,
                );
                list = list.children(rows);
            }
        }

        // ---------------- Remotes (remote -> `/` folder tree) ----------------
        let remote_filtered: Vec<RefInfo> = remote_branches
            .into_iter()
            .filter(|b| matches_filter(&b.name))
            .collect();
        let r_open = self.sidebar_sections.remote_branches || filtering;
        let r_toggle = Button::new(format!("sb-tog-rem:{}", self.id))
            .ghost()
            .compact()
            .label(if r_open { "▾" } else { "▸" })
            .on_click(cx.listener(|this, _, _window, cx| {
                this.sidebar_sections.remote_branches = !this.sidebar_sections.remote_branches;
                cx.notify();
            }));
        list = list.child(section_header(r_toggle, "Remotes", None, muted_fg));
        if r_open {
            if remote_filtered.is_empty() && remotes.is_empty() {
                list = list.child(tiny_empty("无远端", muted_fg));
            } else {
                // Group remote-tracking branches under their remote name.
                let mut remote_map: BTreeMap<String, Vec<RefInfo>> = BTreeMap::new();
                for r in &remotes {
                    remote_map.entry(r.name.clone()).or_default();
                }
                for b in remote_filtered {
                    let (rem, rest) = b
                        .name
                        .split_once('/')
                        .map(|(a, c)| (a.to_string(), c.to_string()))
                        .unwrap_or_else(|| (b.name.clone(), b.name.clone()));
                    remote_map.entry(rem).or_default().push(RefInfo {
                        name: rest,
                        target_oid: b.target_oid,
                    });
                }
                let url_by_remote: BTreeMap<&str, &str> = remotes
                    .iter()
                    .map(|r| (r.name.as_str(), r.fetch_url.as_str()))
                    .collect();
                for (rem_name, branches) in remote_map {
                    if filtering && branches.is_empty() && !matches_filter(&rem_name) {
                        continue;
                    }
                    let folder_key = format!("rem:{rem_name}");
                    let expanded = filtering
                        || self
                            .sidebar_sections
                            .expanded_remote_folders
                            .contains(&folder_key);
                    let fetch_url = url_by_remote
                        .get(rem_name.as_str())
                        .copied()
                        .unwrap_or("")
                        .to_string();
                    let fk_click = folder_key.clone();
                    let rem_for_fetch = rem_name.clone();
                    let rem_for_url = fetch_url.clone();
                    let entity_rem = cx.entity();
                    let header_row = h_flex()
                        .id(ElementId::from(format!(
                            "sb-rem-hdr:{}:{rem_name}",
                            self.id
                        )))
                        .w_full()
                        .pl(px(14.))
                        .pr_2()
                        .py_0p5()
                        .rounded_md()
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
                            cx.notify();
                        }))
                        .context_menu(move |menu, _window, _cx| {
                            let rem_fetch = rem_for_fetch.clone();
                            let url_copy = rem_for_url.clone();
                            let entity = entity_rem.clone();
                            menu.item(PopupMenuItem::new(format!("Fetch '{rem_fetch}'")).on_click(
                                move |_, _, cx| {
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
                                },
                            ))
                            .separator()
                            .item(
                                PopupMenuItem::new("Copy Remote URL")
                                    .disabled(url_copy.is_empty())
                                    .on_click(move |_, _, cx| {
                                        cx.write_to_clipboard(ClipboardItem::new_string(
                                            url_copy.clone(),
                                        ));
                                    }),
                            )
                        })
                        .child(div().w(px(12.)).text_color(muted_fg).child(if expanded {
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
                                .child(rem_name.clone()),
                        );
                    list = list.child(header_row);
                    if expanded {
                        let tree = build_ref_tree(&branches);
                        let mut rows = Vec::new();
                        self.render_remote_tree(
                            &tree,
                            &rem_name,
                            "",
                            1,
                            filtering,
                            head_branch.as_deref(),
                            &git_dir,
                            muted,
                            muted_fg,
                            fg,
                            primary,
                            primary_fg,
                            &mut rows,
                            cx,
                        );
                        list = list.children(rows);
                    }
                }
            }
        }

        // ---------------- Tags ----------------
        let tags_filtered: Vec<RefInfo> = tags
            .into_iter()
            .filter(|t| matches_filter(&t.name))
            .collect();
        let t_open = self.sidebar_sections.tags || filtering;
        let t_toggle = Button::new(format!("sb-tog-tag:{}", self.id))
            .ghost()
            .compact()
            .label(if t_open { "▾" } else { "▸" })
            .on_click(cx.listener(|this, _, _window, cx| {
                this.sidebar_sections.tags = !this.sidebar_sections.tags;
                cx.notify();
            }));
        let add_tag = Button::new(format!("sb-add-tag:{}", self.id))
            .ghost()
            .compact()
            .label("+")
            .tooltip("新建标签")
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
        list = list.child(section_header(t_toggle, "Tags", Some(add_tag), muted_fg));
        if t_open {
            if tags_filtered.is_empty() {
                list = list.child(tiny_empty("无标签", muted_fg));
            } else {
                for tag in tags_filtered {
                    list = list.child(
                        self.render_tag_row(&tag, muted, muted_fg, fg, primary, primary_fg, cx),
                    );
                }
            }
        }

        // ---------------- Stashes ----------------
        let stashes_filtered: Vec<StashEntry> = stashes
            .into_iter()
            .filter(|s| matches_filter(&s.message))
            .collect();
        let st_open = self.sidebar_sections.stashes || filtering;
        let st_toggle = Button::new(format!("sb-tog-st:{}", self.id))
            .ghost()
            .compact()
            .label(if st_open { "▾" } else { "▸" })
            .on_click(cx.listener(|this, _, _window, cx| {
                this.sidebar_sections.stashes = !this.sidebar_sections.stashes;
                cx.notify();
            }));
        let add_stash = Button::new(format!("sb-add-st:{}", self.id))
            .ghost()
            .compact()
            .label("+")
            .tooltip("保存当前变更到 Stash")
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
                            this.run_simple_op_scoped(
                                "创建 Stash",
                                RefreshScope::STATUS | RefreshScope::STASH,
                                cx,
                                move |runner, root| {
                                    ops::stash_push(&runner, &root, msg.as_deref(), false)
                                        .map_err(|err| err.to_string())
                                },
                            );
                        });
                    },
                );
            }));
        list = list.child(section_header(
            st_toggle,
            "Stashes",
            Some(add_stash),
            muted_fg,
        ));
        if st_open {
            if stashes_filtered.is_empty() {
                list = list.child(tiny_empty("无 Stash", muted_fg));
            } else {
                for stash in stashes_filtered {
                    list = list.child(self.render_stash_row(&stash, muted, muted_fg, fg, cx));
                }
            }
        }

        // ---------------- Submodules ----------------
        let subs_filtered: Vec<_> = submodules
            .into_iter()
            .filter(|s| matches_filter(&s.path))
            .collect();
        if !subs_filtered.is_empty() || !filtering {
            let sub_open = self.sidebar_sections.submodules || filtering;
            let sub_toggle = Button::new(format!("sb-tog-sub:{}", self.id))
                .ghost()
                .compact()
                .label(if sub_open { "▾" } else { "▸" })
                .on_click(cx.listener(|this, _, _window, cx| {
                    this.sidebar_sections.submodules = !this.sidebar_sections.submodules;
                    cx.notify();
                }));
            list = list.child(section_header(sub_toggle, "Submodules", None, muted_fg));
            if sub_open {
                if subs_filtered.is_empty() {
                    list = list.child(tiny_empty("无子模块", muted_fg));
                } else {
                    for sub in subs_filtered {
                        let sub_path = repo_root.join(&sub.path);
                        let sub_rel = sub.path.clone();
                        let entity_sub = cx.entity();
                        let badge_color = match sub.state {
                            SubmoduleState::Clean => success,
                            SubmoduleState::Conflict => danger,
                            _ => warning,
                        };
                        let sub_row = h_flex()
                            .id(ElementId::from(format!("sb-sub:{}:{}", self.id, sub.path)))
                            .w_full()
                            .pl(px(20.))
                            .pr_2()
                            .py_0p5()
                            .rounded_md()
                            .gap_1p5()
                            .items_center()
                            .cursor_pointer()
                            .text_xs()
                            .hover(|s| s.bg(muted.opacity(0.6)))
                            .context_menu(move |menu, _window, _cx| {
                                let open_p = sub_path.clone();
                                let rel_u = sub_rel.clone();
                                let rel_s = sub_rel.clone();
                                let rel_c = sub_rel.clone();
                                let e_u = entity_sub.clone();
                                let e_s = entity_sub.clone();
                                menu.item(PopupMenuItem::new("Open in New Window").on_click(
                                    move |_, _, cx| {
                                        if open_p.is_dir() {
                                            crate::main_shell::open_secondary_window_for(
                                                cx,
                                                Some(open_p.clone()),
                                            );
                                        }
                                    },
                                ))
                                .separator()
                                .item(PopupMenuItem::new("Update").on_click(move |_, _, cx| {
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
                                }))
                                .item(PopupMenuItem::new("Sync").on_click(move |_, _, cx| {
                                    let p = rel_s.clone();
                                    e_s.update(cx, |this, cx| {
                                        this.run_simple_op_scoped(
                                            "同步子模块",
                                            RefreshScope::SUBMODULES,
                                            cx,
                                            move |runner, root| {
                                                submodule::submodule_sync(&runner, &root, Some(&p))
                                                    .map_err(|err| err.to_string())
                                            },
                                        );
                                    });
                                }))
                                .separator()
                                .item(
                                    PopupMenuItem::new("Copy Path").on_click(move |_, _, cx| {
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
                            });
                        list = list.child(sub_row);
                    }
                }
            }
        }

        v_flex()
            .size_full()
            .min_h_0()
            .bg(muted.opacity(0.14))
            .border_r_1()
            .border_color(border)
            .child(top_nav)
            .child(
                div()
                    .flex_1()
                    .min_h_0()
                    .overflow_y_scrollbar()
                    .id(ElementId::from(format!("repo-sidebar-scroll:{}", self.id)))
                    .child(list),
            )
            .into_any_element()
    }

    #[allow(clippy::too_many_arguments)]
    fn render_local_tree(
        &self,
        node: &RefTreeNode<'_>,
        prefix: &str,
        depth: usize,
        filtering: bool,
        head_branch: Option<&str>,
        git_dir: &std::path::Path,
        muted: Hsla,
        muted_fg: Hsla,
        fg: Hsla,
        primary: Hsla,
        primary_fg: Hsla,
        out: &mut Vec<AnyElement>,
        cx: &mut Context<Self>,
    ) {
        let indent = px(14. + depth as f32 * 14.);
        for (folder, child) in &node.folders {
            let folder_path = if prefix.is_empty() {
                (*folder).to_string()
            } else {
                format!("{prefix}/{folder}")
            };
            let collapsed = !filtering
                && self
                    .sidebar_sections
                    .collapsed_local_folders
                    .contains(&folder_path);
            let fp_click = folder_path.clone();
            let row = h_flex()
                .id(ElementId::from(format!(
                    "sb-lfold:{}:{folder_path}",
                    self.id
                )))
                .w_full()
                .pl(indent)
                .pr_2()
                .py_0p5()
                .rounded_md()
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
                    cx.notify();
                }))
                .child(div().w(px(12.)).text_color(muted_fg).child(if collapsed {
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
                        .child((*folder).to_string()),
                );
            out.push(row.into_any_element());
            if !collapsed {
                self.render_local_tree(
                    child,
                    &folder_path,
                    depth + 1,
                    filtering,
                    head_branch,
                    git_dir,
                    muted,
                    muted_fg,
                    fg,
                    primary,
                    primary_fg,
                    out,
                    cx,
                );
            }
        }
        for (leaf, branch) in &node.leaves {
            let row = self.render_local_branch_row(
                leaf,
                branch,
                indent,
                head_branch,
                git_dir,
                muted,
                muted_fg,
                fg,
                primary,
                primary_fg,
                cx,
            );
            out.push(row.into_any_element());
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn render_remote_tree(
        &self,
        node: &RefTreeNode<'_>,
        remote_name: &str,
        prefix: &str,
        depth: usize,
        filtering: bool,
        head_branch: Option<&str>,
        git_dir: &std::path::Path,
        muted: Hsla,
        muted_fg: Hsla,
        fg: Hsla,
        primary: Hsla,
        primary_fg: Hsla,
        out: &mut Vec<AnyElement>,
        cx: &mut Context<Self>,
    ) {
        let indent = px(14. + depth as f32 * 14.);
        for (folder, child) in &node.folders {
            let folder_path = if prefix.is_empty() {
                (*folder).to_string()
            } else {
                format!("{prefix}/{folder}")
            };
            let key = format!("rem:{remote_name}/{folder_path}");
            let expanded =
                filtering || self.sidebar_sections.expanded_remote_folders.contains(&key);
            let k_click = key.clone();
            let row = h_flex()
                .id(ElementId::from(format!("sb-rfold:{}:{key}", self.id)))
                .w_full()
                .pl(indent)
                .pr_2()
                .py_0p5()
                .rounded_md()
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
                    cx.notify();
                }))
                .child(div().w(px(12.)).text_color(muted_fg).child(if expanded {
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
                        .child((*folder).to_string()),
                );
            out.push(row.into_any_element());
            if expanded {
                self.render_remote_tree(
                    child,
                    remote_name,
                    &folder_path,
                    depth + 1,
                    filtering,
                    head_branch,
                    git_dir,
                    muted,
                    muted_fg,
                    fg,
                    primary,
                    primary_fg,
                    out,
                    cx,
                );
            }
        }
        for (leaf, info) in &node.leaves {
            let full_name = format!("{remote_name}/{}", info.name);
            let row = self.render_remote_branch_row(
                leaf,
                &full_name,
                info.name.as_str(),
                info.target_oid.as_deref(),
                indent,
                head_branch,
                git_dir,
                muted,
                muted_fg,
                fg,
                primary,
                primary_fg,
                cx,
            );
            out.push(row.into_any_element());
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn render_local_branch_row(
        &self,
        leaf: &str,
        branch: &RefInfo,
        indent: Pixels,
        head_branch: Option<&str>,
        git_dir: &std::path::Path,
        muted: Hsla,
        muted_fg: Hsla,
        fg: Hsla,
        primary: Hsla,
        primary_fg: Hsla,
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

        h_flex()
            .id(ElementId::from(format!("sb-lbr:{}:{name}", self.id)))
            .w_full()
            .pl(indent + px(4.))
            .pr_2()
            .py_0p5()
            .rounded_md()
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
                } else if let Some(oid) = &click_oid {
                    this.center_mode = CenterMode::Graph;
                    this.select_commit(oid.clone(), cx);
                }
                cx.notify();
            }))
            .context_menu(move |menu, _window, _cx| {
                let n_co = name.clone();
                let n_m = name.clone();
                let n_rb = name.clone();
                let n_nb = name.clone();
                let n_nt = name.clone();
                let n_rn = name.clone();
                let n_del = name.clone();
                let n_cp = name.clone();
                let oid_irb = oid_opt.clone();
                let gd_m = git_dir_owned.clone();
                let gd_rb = git_dir_owned.clone();
                let e_co = entity.clone();
                let e_m = entity.clone();
                let e_rb = entity.clone();
                let e_irb = entity.clone();
                let e_nb = entity.clone();
                let e_nt = entity.clone();
                let e_rn = entity.clone();
                let e_del = entity.clone();

                let can_merge_rebase = !is_current && oid_opt.is_some();
                menu.item(
                    PopupMenuItem::new(format!("Checkout '{name}'"))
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
                    PopupMenuItem::new(format!("Merge '{name}' into '{head_label}'…"))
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
                    PopupMenuItem::new(format!("Rebase '{head_label}' on '{name}'…"))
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
                    PopupMenuItem::new(format!("Interactive Rebase '{head_label}' on '{name}'…"))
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
                    PopupMenuItem::new("New Branch…").on_click(move |_, window, cx| {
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
                    PopupMenuItem::new("New Tag…").on_click(move |_, window, cx| {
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
                    PopupMenuItem::new("Rename…").on_click(move |_, window, cx| {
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
                                            ops::rename_branch(&runner, &root, &old, &new_name)
                                                .map_err(|err| err.to_string())
                                        },
                                    );
                                });
                            },
                        );
                    }),
                )
                .item(PopupMenuItem::new("Delete…").disabled(is_current).on_click(
                    move |_, window, cx| {
                        open_delete_branch_dialog(window, cx, e_del.clone(), n_del.clone());
                    },
                ))
                .separator()
                .item(
                    PopupMenuItem::new("Copy Branch Name").on_click(move |_, _, cx| {
                        cx.write_to_clipboard(ClipboardItem::new_string(n_cp.clone()));
                    }),
                )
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
            .into_any_element()
    }

    #[allow(clippy::too_many_arguments)]
    fn render_remote_branch_row(
        &self,
        leaf: &str,
        full_name: &str,
        default_local_name: &str,
        target_oid: Option<&str>,
        indent: Pixels,
        head_branch: Option<&str>,
        git_dir: &std::path::Path,
        muted: Hsla,
        muted_fg: Hsla,
        fg: Hsla,
        primary: Hsla,
        primary_fg: Hsla,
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

        h_flex()
            .id(ElementId::from(format!("sb-rbr:{}:{full}", self.id)))
            .w_full()
            .pl(indent + px(4.))
            .pr_2()
            .py_0p5()
            .rounded_md()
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
            .context_menu(move |menu, _window, _cx| {
                let f_co = full.clone();
                let dl_co = default_local.clone();
                let f_m = full.clone();
                let f_rb = full.clone();
                let f_nb = full.clone();
                let f_nt = full.clone();
                let f_cp = full.clone();
                let oid_irb = oid_opt.clone();
                let gd_m = git_dir_owned.clone();
                let gd_rb = git_dir_owned.clone();
                let e_co = entity.clone();
                let e_m = entity.clone();
                let e_rb = entity.clone();
                let e_irb = entity.clone();
                let e_nb = entity.clone();
                let e_nt = entity.clone();

                let can_act = oid_opt.is_some();
                menu.item(
                    PopupMenuItem::new("Checkout…").on_click(move |_, window, cx| {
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
                    PopupMenuItem::new(format!("Merge into '{head_label}'…"))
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
                    PopupMenuItem::new(format!("Rebase '{head_label}' on '{full}'…"))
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
                    PopupMenuItem::new(format!("Interactive Rebase '{head_label}' on '{full}'…"))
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
                    PopupMenuItem::new("New Branch…").on_click(move |_, window, cx| {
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
                    PopupMenuItem::new("New Tag…").on_click(move |_, window, cx| {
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
                )
                .separator()
                .item(
                    PopupMenuItem::new("Copy Branch Name").on_click(move |_, _, cx| {
                        cx.write_to_clipboard(ClipboardItem::new_string(f_cp.clone()));
                    }),
                )
            })
            .child(
                div()
                    .w(px(12.))
                    .flex_shrink_0()
                    .text_color(if is_selected { primary_fg } else { muted_fg })
                    .child("⑂"),
            )
            .child(div().flex_1().min_w_0().truncate().child(leaf.to_string()))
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
            .pl(px(20.))
            .pr_2()
            .py_0p5()
            .rounded_md()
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
                move |menu, _window, _cx| {
                    let oid_jmp = oid_opt.clone();
                    let n_nb = name.clone();
                    let n_del = name.clone();
                    let n_cp = name.clone();
                    let e_jmp = entity.clone();
                    let e_nb = entity.clone();
                    let e_del = entity.clone();
                    menu.item(
                        PopupMenuItem::new("Jump to Commit")
                            .disabled(oid_jmp.is_none())
                            .on_click(move |_, _, cx| {
                                if let Some(oid) = oid_jmp.clone() {
                                    e_jmp.update(cx, |this, cx| {
                                        this.center_mode = CenterMode::Graph;
                                        this.select_commit(oid, cx);
                                        cx.notify();
                                    });
                                }
                            }),
                    )
                    .item(
                        PopupMenuItem::new("New Branch…").on_click(move |_, window, cx| {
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
                        PopupMenuItem::new("Delete Tag…").on_click(move |_, window, cx| {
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
                        PopupMenuItem::new("Copy Tag Name").on_click(move |_, _, cx| {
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

    fn render_stash_row(
        &self,
        stash: &StashEntry,
        muted: Hsla,
        muted_fg: Hsla,
        fg: Hsla,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let index = stash.index;
        let message = stash.message.clone();
        let entity = cx.entity();

        h_flex()
            .id(ElementId::from(format!("sb-stash:{}:{index}", self.id)))
            .w_full()
            .pl(px(20.))
            .pr_2()
            .py_0p5()
            .rounded_md()
            .gap_1p5()
            .items_center()
            .cursor_pointer()
            .text_xs()
            .text_color(fg)
            .hover(|s| s.bg(muted.opacity(0.6)))
            .tooltip(move |window, cx| {
                let text = format!("stash@{{{index}}}: {message}");
                gpui_kit::component::tooltip::Tooltip::new(text).build(window, cx)
            })
            .context_menu(move |menu, _window, _cx| {
                let e_a = entity.clone();
                let e_p = entity.clone();
                let e_d = entity.clone();
                menu.item(PopupMenuItem::new("Apply Stash").on_click(move |_, _, cx| {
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
                }))
                .item(PopupMenuItem::new("Pop Stash").on_click(move |_, _, cx| {
                    e_p.update(cx, |this, cx| {
                        this.run_simple_op_scoped(
                            "弹出 Stash",
                            RefreshScope::STATUS | RefreshScope::STASH,
                            cx,
                            move |runner, root| {
                                ops::stash_pop(&runner, &root, index).map_err(|err| err.to_string())
                            },
                        );
                    });
                }))
                .separator()
                .item(
                    PopupMenuItem::new("Drop Stash…").on_click(move |_, window, cx| {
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
        .mt_2()
        .w_full()
        .px_1()
        .items_center()
        .gap_0p5()
        .child(toggle)
        .child(
            div()
                .text_xs()
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(muted_fg)
                .child(title),
        )
        .child(div().flex_1())
        .when_some(action, |row, btn| row.child(btn))
        .into_any_element()
}

fn tiny_empty(text: &'static str, muted_fg: Hsla) -> AnyElement {
    div()
        .pl(px(28.))
        .py_0p5()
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
    let title = format!("删除分支：{name}");
    let description =
        format!("请选择删除 `{name}` 的方式：安全删除（-d）会拒绝删除尚未合并的分支。");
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
                            .label("取消")
                            .on_click(|_, window, cx| {
                                window.close_dialog(cx);
                            }),
                    )
                    .child(
                        Button::new("branch-delete-safe")
                            .outline()
                            .label("安全删除 (-d)")
                            .on_click(move |_, window, cx| {
                                let name = name_safe.clone();
                                entity.update(cx, |this, cx| {
                                    this.run_simple_op_scoped(
                                        "删除分支",
                                        RefreshScope::REFS | RefreshScope::GRAPH,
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
                            .label("强制删除 (-D)")
                            .on_click(move |_, window, cx| {
                                let name = name_force.clone();
                                entity_force.update(cx, |this, cx| {
                                    this.run_simple_op_scoped(
                                        "强制删除分支",
                                        RefreshScope::REFS | RefreshScope::GRAPH,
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
