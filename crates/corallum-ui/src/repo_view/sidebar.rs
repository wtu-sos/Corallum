//! Left repository navigation sidebar: branches, remote branches, tags,
//! stashes and remotes, with quick management actions.

use gpui_kit::component::button::{Button, ButtonVariant, ButtonVariants as _};
use gpui_kit::component::{ActiveTheme as _, WindowExt as _, h_flex, v_flex};
use gpui_kit::prelude::*;
use gpui_kit::*;

use corallum_core::advanced_ops::{self, MergeOptions};
use corallum_core::gix_repo::{HeadInfo, RefInfo};
use corallum_core::ops::{self, RemoteInfo, StashEntry};
use corallum_core::submodule::{self, SubmoduleState};

use super::RepoView;
use crate::dialogs;
use crate::widgets;

/// Collapse state of sidebar sections.
#[derive(Debug, Clone)]
pub struct SidebarSections {
    pub local_branches: bool,
    pub remote_branches: bool,
    pub tags: bool,
    pub stashes: bool,
    pub submodules: bool,
    pub remotes: bool,
}

impl Default for SidebarSections {
    fn default() -> Self {
        Self {
            local_branches: true,
            remote_branches: true,
            tags: true,
            stashes: true,
            submodules: true,
            remotes: true,
        }
    }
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

        let (local_branches, remote_branches, tags, stashes, remotes, head_branch, loaded) = {
            let repo = self.repo.read(cx);
            (
                repo.refs.local_branches.clone(),
                repo.refs.remote_branches.clone(),
                repo.refs.tags.clone(),
                repo.stashes.clone(),
                repo.remotes.clone(),
                match &repo.head {
                    Some(HeadInfo::Branch { name, .. }) => Some(name.clone()),
                    _ => None,
                },
                repo.loaded_once,
            )
        };

        let mut list = v_flex().gap_1().p_2();

        // ---------------- Local branches ----------------
        let open = self.sidebar_sections.local_branches;
        let toggle = Button::new("sidebar-toggle-branches")
            .ghost()
            .compact()
            .label(if open { "▾" } else { "▸" })
            .on_click(cx.listener(|this, _, _window, cx| {
                this.sidebar_sections.local_branches = !this.sidebar_sections.local_branches;
                cx.notify();
            }));
        let add_branch = Button::new("sidebar-add-branch")
            .ghost()
            .compact()
            .label("＋")
            .tooltip("新建分支")
            .on_click(cx.listener(|_this, _, window, cx| {
                let entity = cx.entity();
                dialogs::prompt_input_dialog(
                    window,
                    cx,
                    "新建分支",
                    "基于当前 HEAD 创建新的本地分支。",
                    "分支名，例如 feature/login",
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
        list = list.child(
            h_flex()
                .w_full()
                .items_center()
                .gap_1()
                .child(toggle)
                .child(widgets::section_title(
                    format!("本地分支 ({})", local_branches.len()),
                    muted_fg,
                ))
                .child(div().flex_1())
                .child(add_branch),
        );
        if open {
            if local_branches.is_empty() {
                list = list.child(widgets::empty_hint(
                    if loaded {
                        "(暂无本地分支)"
                    } else {
                        "(加载中…)"
                    },
                    muted_fg,
                ));
            }
            for branch in local_branches {
                list = list.child(self.render_branch_row(
                    &branch,
                    head_branch.as_deref(),
                    muted,
                    muted_fg,
                    fg,
                    primary,
                    primary_fg,
                    cx,
                ));
            }
        }

        // ---------------- Remote branches ----------------
        let open = self.sidebar_sections.remote_branches;
        let toggle = Button::new("sidebar-toggle-remote-branches")
            .ghost()
            .compact()
            .label(if open { "▾" } else { "▸" })
            .on_click(cx.listener(|this, _, _window, cx| {
                this.sidebar_sections.remote_branches = !this.sidebar_sections.remote_branches;
                cx.notify();
            }));
        list = list.child(
            h_flex()
                .mt_2()
                .w_full()
                .items_center()
                .gap_1()
                .child(toggle)
                .child(widgets::section_title(
                    format!("远端分支 ({})", remote_branches.len()),
                    muted_fg,
                )),
        );
        if open {
            if remote_branches.is_empty() {
                list = list.child(widgets::empty_hint("(暂无远端分支)", muted_fg));
            }
            for branch in remote_branches {
                list = list.child(
                    h_flex()
                        .w_full()
                        .px_2()
                        .py_1()
                        .gap_2()
                        .items_center()
                        .child(
                            div()
                                .w(px(14.))
                                .flex()
                                .justify_center()
                                .child(div().text_xs().text_color(muted_fg).child("◆")),
                        )
                        .child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .truncate()
                                .text_sm()
                                .child(branch.name.clone()),
                        ),
                );
            }
        }

        // ---------------- Tags ----------------
        let open = self.sidebar_sections.tags;
        let toggle = Button::new("sidebar-toggle-tags")
            .ghost()
            .compact()
            .label(if open { "▾" } else { "▸" })
            .on_click(cx.listener(|this, _, _window, cx| {
                this.sidebar_sections.tags = !this.sidebar_sections.tags;
                cx.notify();
            }));
        let add_tag = Button::new("sidebar-add-tag")
            .ghost()
            .compact()
            .label("＋")
            .tooltip("新建标签")
            .on_click(cx.listener(|_this, _, window, cx| {
                let entity = cx.entity();
                dialogs::prompt_input_dialog(
                    window,
                    cx,
                    "新建标签",
                    "在当前 HEAD 提交上创建轻量标签。",
                    "标签名，例如 v1.0.0",
                    None,
                    "创建",
                    false,
                    move |name, _window, cx| {
                        entity.update(cx, |this, cx| {
                            this.run_simple_op("新建标签", cx, move |runner, root| {
                                ops::create_tag(&runner, &root, &name, None, None)
                                    .map_err(|err| err.to_string())
                            });
                        });
                    },
                );
            }));
        list = list.child(
            h_flex()
                .mt_2()
                .w_full()
                .items_center()
                .gap_1()
                .child(toggle)
                .child(widgets::section_title(
                    format!("标签 ({})", tags.len()),
                    muted_fg,
                ))
                .child(div().flex_1())
                .child(add_tag),
        );
        if open {
            if tags.is_empty() {
                list = list.child(widgets::empty_hint("(暂无标签)", muted_fg));
            }
            for tag in tags {
                let name = tag.name.clone();
                let delete_entity = cx.entity();
                let delete_name = name.clone();
                let delete_btn = Button::new(format!("tag-delete:{:?}:{}", self.id, name))
                    .ghost()
                    .compact()
                    .label("删除")
                    .on_click(cx.listener(move |_this, _, window, cx| {
                        let entity = delete_entity.clone();
                        let name = delete_name.clone();
                        dialogs::confirm_dialog(
                            window,
                            cx,
                            format!("删除标签 {name}"),
                            format!("确定删除标签 `{name}` 吗？此操作不可撤销。"),
                            "删除",
                            true,
                            move |_, _, cx| {
                                let name = name.clone();
                                entity.update(cx, |this, cx| {
                                    this.run_simple_op("删除标签", cx, move |runner, root| {
                                        ops::delete_tag(&runner, &root, &name)
                                            .map_err(|err| err.to_string())
                                    });
                                });
                            },
                        );
                    }));
                list = list.child(
                    h_flex()
                        .w_full()
                        .px_2()
                        .py_1()
                        .gap_2()
                        .items_center()
                        .child(
                            div()
                                .w(px(14.))
                                .flex()
                                .justify_center()
                                .child(div().text_xs().text_color(muted_fg).child("⚑")),
                        )
                        .child(div().flex_1().min_w_0().truncate().text_sm().child(name))
                        .child(delete_btn),
                );
            }
        }

        // ---------------- Stashes ----------------
        let open = self.sidebar_sections.stashes;
        let toggle = Button::new("sidebar-toggle-stashes")
            .ghost()
            .compact()
            .label(if open { "▾" } else { "▸" })
            .on_click(cx.listener(|this, _, _window, cx| {
                this.sidebar_sections.stashes = !this.sidebar_sections.stashes;
                cx.notify();
            }));
        let add_stash = Button::new("sidebar-stash-push")
            .ghost()
            .compact()
            .label("＋")
            .tooltip("暂存当前工作区变更")
            .on_click(cx.listener(|_this, _, window, cx| {
                let entity = cx.entity();
                dialogs::prompt_input_dialog(
                    window,
                    cx,
                    "Stash 暂存",
                    "输入可选的暂存说明（留空自动生成），将暂存已追踪文件的修改。",
                    "暂存说明（可选）",
                    None,
                    "暂存",
                    false,
                    move |message, _window, cx| {
                        entity.update(cx, |this, cx| {
                            this.run_simple_op("Stash 暂存", cx, move |runner, root| {
                                let message = if message.is_empty() {
                                    None
                                } else {
                                    Some(message.as_str())
                                };
                                ops::stash_push(&runner, &root, message, false)
                                    .map_err(|err| err.to_string())
                            });
                        });
                    },
                );
            }));
        list = list.child(
            h_flex()
                .mt_2()
                .w_full()
                .items_center()
                .gap_1()
                .child(toggle)
                .child(widgets::section_title(
                    format!("Stashes ({})", stashes.len()),
                    muted_fg,
                ))
                .child(div().flex_1())
                .child(add_stash),
        );
        if open {
            if stashes.is_empty() {
                list = list.child(widgets::empty_hint("(暂无 Stash)", muted_fg));
            }
            for stash in stashes {
                list = list.child(self.render_stash_row(&stash, muted_fg, cx));
            }
        }

        // ---------------- Submodules ----------------
        let submodules = self.repo.read(cx).submodules.clone();
        let sub_open = self.sidebar_sections.submodules;
        let sub_toggle = Button::new("sidebar-toggle-submodules")
            .ghost()
            .compact()
            .label(if sub_open { "▾" } else { "▸" })
            .on_click(cx.listener(|this, _, _window, cx| {
                this.sidebar_sections.submodules = !this.sidebar_sections.submodules;
                cx.notify();
            }));
        list = list.child(
            h_flex()
                .mt_2()
                .w_full()
                .items_center()
                .gap_1()
                .child(sub_toggle)
                .child(widgets::section_title(
                    format!("Submodules ({})", submodules.len()),
                    muted_fg,
                ))
                .child(div().flex_1())
                .when(!submodules.is_empty(), |row| {
                    row.child(
                        Button::new("sidebar-sub-update-all")
                            .ghost()
                            .compact()
                            .label("更新")
                            .on_click(cx.listener(|this, _, _window, cx| {
                                this.run_simple_op("更新子模块", cx, |runner, root| {
                                    submodule::submodule_update(&runner, &root, None, true, true)
                                        .map_err(|err| err.to_string())
                                });
                            })),
                    )
                    .child(
                        Button::new("sidebar-sub-sync-all")
                            .ghost()
                            .compact()
                            .label("同步")
                            .on_click(cx.listener(|this, _, _window, cx| {
                                this.run_simple_op("同步子模块", cx, |runner, root| {
                                    submodule::submodule_sync(&runner, &root, None)
                                        .map_err(|err| err.to_string())
                                });
                            })),
                    )
                }),
        );
        if sub_open {
            if submodules.is_empty() {
                list = list.child(widgets::empty_hint("(无子模块)", muted_fg));
            }
            for sub in submodules {
                let sub_path = self.repo.read(cx).root.join(&sub.path);
                let badge_color = match sub.state {
                    SubmoduleState::Clean => success,
                    SubmoduleState::Conflict => danger,
                    _ => warning,
                };
                list = list.child(
                    h_flex()
                        .w_full()
                        .px_2()
                        .py_1()
                        .gap_1()
                        .items_center()
                        .child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .truncate()
                                .text_xs()
                                .child(sub.path.clone()),
                        )
                        .child(widgets::chip(
                            sub.state.label(),
                            badge_color.opacity(0.25),
                            badge_color,
                        ))
                        .child(
                            Button::new(format!("sub-open:{}:{}", self.id, sub.path))
                                .ghost()
                                .compact()
                                .label("打开")
                                .on_click(move |_, _window, cx| {
                                    if sub_path.is_dir() {
                                        crate::main_shell::open_secondary_window_for(
                                            cx,
                                            Some(sub_path.clone()),
                                        );
                                    }
                                }),
                        ),
                );
            }
        }

        // ---------------- Remotes ----------------
        let open = self.sidebar_sections.remotes;
        let toggle = Button::new("sidebar-toggle-remotes")
            .ghost()
            .compact()
            .label(if open { "▾" } else { "▸" })
            .on_click(cx.listener(|this, _, _window, cx| {
                this.sidebar_sections.remotes = !this.sidebar_sections.remotes;
                cx.notify();
            }));
        list = list.child(
            h_flex()
                .mt_2()
                .w_full()
                .items_center()
                .gap_1()
                .child(toggle)
                .child(widgets::section_title(
                    format!("Remotes ({})", remotes.len()),
                    muted_fg,
                )),
        );
        if open {
            if remotes.is_empty() {
                list = list.child(widgets::empty_hint("(未配置远端)", muted_fg));
            }
            for remote in remotes {
                list = list.child(self.render_remote_row(&remote, muted_fg));
            }
        }

        v_flex()
            .size_full()
            .min_h_0()
            .bg(muted.opacity(0.18))
            .border_r_1()
            .border_color(border)
            .child(
                div()
                    .id("repo-sidebar-scroll")
                    .flex_1()
                    .min_h_0()
                    .overflow_y_scroll()
                    .child(list),
            )
            .into_any_element()
    }

    #[allow(clippy::too_many_arguments)]
    fn render_branch_row(
        &self,
        branch: &RefInfo,
        head_branch: Option<&str>,
        muted: Hsla,
        muted_fg: Hsla,
        _fg: Hsla,
        primary: Hsla,
        primary_fg: Hsla,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let name = branch.name.clone();
        let is_current = head_branch == Some(name.as_str());

        let checkout_click = {
            let name = name.clone();
            cx.listener(move |this, _, _window, cx| {
                if this.busy_label.is_some() {
                    return;
                }
                let name = name.clone();
                this.run_simple_op("切换分支", cx, move |runner, root| {
                    ops::checkout_branch(&runner, &root, &name).map_err(|err| err.to_string())
                });
            })
        };
        let rename_click = {
            let name = name.clone();
            cx.listener(move |_this, _, window, cx| {
                let entity = cx.entity();
                let title_old = name.clone();
                let initial = name.clone();
                let old_for_submit = name.clone();
                dialogs::prompt_input_dialog(
                    window,
                    cx,
                    format!("重命名分支 {title_old}"),
                    "输入新的分支名称。",
                    "新分支名",
                    Some(initial.as_str()),
                    "重命名",
                    false,
                    move |new_name, _window, cx| {
                        if new_name.is_empty() || new_name == old_for_submit {
                            return;
                        }
                        let old = old_for_submit.clone();
                        entity.update(cx, |this, cx| {
                            this.run_simple_op("重命名分支", cx, move |runner, root| {
                                ops::rename_branch(&runner, &root, &old, &new_name)
                                    .map_err(|err| err.to_string())
                            });
                        });
                    },
                );
            })
        };
        let delete_click = {
            let name = name.clone();
            cx.listener(move |_this, _, window, cx| {
                let entity = cx.entity();
                let branch_name = name.clone();
                open_branch_delete_dialog(window, cx, entity, branch_name);
            })
        };

        let delete_btn = Button::new(format!("branch-delete:{:?}:{}", self.id, name))
            .ghost()
            .compact()
            .label("✕")
            .tooltip("删除分支")
            .on_click(delete_click);
        let rename_btn = Button::new(format!("branch-rename:{:?}:{}", self.id, name))
            .ghost()
            .compact()
            .label("✎")
            .tooltip("重命名分支")
            .on_click(rename_click);

        let mut row = h_flex()
            .id(ElementId::from(format!(
                "branch-row:{:?}:{}",
                self.id, name
            )))
            .w_full()
            .px_2()
            .py_1()
            .rounded_md()
            .gap_1()
            .items_center()
            .cursor_pointer()
            .hover(|style| style.bg(muted.opacity(0.5)))
            .on_click(checkout_click);
        if is_current {
            row = row.bg(primary.opacity(0.10));
        }
        let name_widget = v_flex()
            .gap_0()
            .min_w_0()
            .flex_1()
            .child(div().text_sm().truncate().child(name.clone()));
        row = row.child(
            div()
                .w(px(14.))
                .flex()
                .justify_center()
                .text_xs()
                .text_color(if is_current { primary } else { muted_fg })
                .child(if is_current { "●" } else { "○" }),
        );
        row = row.child(name_widget);
        if is_current {
            row = row.child(widgets::chip("HEAD", primary, primary_fg));
        }
        if branch.target_oid.is_some() {
            if !is_current {
                let m_name = name.clone();
                let r_name = name.clone();
                let git_dir_m = self.repo.read(cx).git_dir.clone();
                let git_dir_r = git_dir_m.clone();
                row = row
                    .child(
                        Button::new(format!("branch-merge:{:?}:{}", self.id, name))
                            .ghost()
                            .compact()
                            .label("合")
                            .tooltip("合并到当前分支")
                            .on_click(cx.listener(move |this, _, _window, cx| {
                                let target = m_name.clone();
                                let gd = git_dir_m.clone();
                                this.run_simple_op("合并分支", cx, move |runner, root| {
                                    advanced_ops::merge(
                                        &runner,
                                        &root,
                                        &gd,
                                        &target,
                                        MergeOptions::default(),
                                    )
                                    .map(|_| ())
                                    .map_err(|err| err.to_string())
                                });
                            })),
                    )
                    .child(
                        Button::new(format!("branch-rebase:{:?}:{}", self.id, name))
                            .ghost()
                            .compact()
                            .label("变")
                            .tooltip("变基到该分支")
                            .on_click(cx.listener(move |this, _, _window, cx| {
                                let target = r_name.clone();
                                let gd = git_dir_r.clone();
                                this.run_simple_op("变基", cx, move |runner, root| {
                                    advanced_ops::rebase(&runner, &root, &gd, &target)
                                        .map(|_| ())
                                        .map_err(|err| err.to_string())
                                });
                            })),
                    );
            }
            row = row.child(rename_btn).child(delete_btn);
        }
        row.into_any_element()
    }

    fn render_stash_row(
        &self,
        stash: &StashEntry,
        muted_fg: Hsla,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let index = stash.index;
        let message = stash.message.clone();

        let apply_btn = Button::new(format!("stash-apply:{:?}:{}", self.id, index))
            .ghost()
            .compact()
            .label("应用")
            .on_click(cx.listener(move |this, _, _window, cx| {
                this.run_simple_op("应用 Stash", cx, move |runner, root| {
                    ops::stash_apply(&runner, &root, index).map_err(|err| err.to_string())
                });
            }));
        let pop_btn = Button::new(format!("stash-pop:{:?}:{}", self.id, index))
            .ghost()
            .compact()
            .label("弹出")
            .on_click(cx.listener(move |this, _, _window, cx| {
                this.run_simple_op("弹出 Stash", cx, move |runner, root| {
                    ops::stash_pop(&runner, &root, index).map_err(|err| err.to_string())
                });
            }));
        let drop_btn = Button::new(format!("stash-drop:{:?}:{}", self.id, index))
            .ghost()
            .compact()
            .label("删除")
            .on_click(cx.listener(move |_this, _, window, cx| {
                let entity = cx.entity();
                dialogs::confirm_dialog(
                    window,
                    cx,
                    format!("删除 Stash #{}", index),
                    "确定永久丢弃该 Stash 条目吗？此操作不可撤销。",
                    "丢弃",
                    true,
                    move |_, _, cx| {
                        entity.update(cx, |this, cx| {
                            this.run_simple_op("丢弃 Stash", cx, move |runner, root| {
                                ops::stash_drop(&runner, &root, index)
                                    .map_err(|err| err.to_string())
                            });
                        });
                    },
                );
            }));

        v_flex()
            .w_full()
            .px_2()
            .py_1()
            .gap_1()
            .rounded_md()
            .child(
                div()
                    .text_xs()
                    .text_color(muted_fg)
                    .w_full()
                    .truncate()
                    .child(format!("stash@{{{index}}}: {message}")),
            )
            .child(
                h_flex()
                    .gap_1()
                    .items_center()
                    .child(apply_btn)
                    .child(pop_btn)
                    .child(drop_btn),
            )
            .into_any_element()
    }

    fn render_remote_row(&self, remote: &RemoteInfo, muted_fg: Hsla) -> AnyElement {
        v_flex()
            .w_full()
            .px_2()
            .py_1()
            .gap_0()
            .child(div().text_sm().child(remote.name.clone()))
            .child(
                div()
                    .text_xs()
                    .text_color(muted_fg)
                    .truncate()
                    .child(remote.fetch_url.clone()),
            )
            .into_any_element()
    }
}

/// Open the delete-branch dialog offering safe (`-d`) and force (`-D`) deletion.
fn open_branch_delete_dialog(
    window: &mut Window,
    cx: &mut App,
    entity: Entity<RepoView>,
    name: String,
) {
    let title = format!("删除分支 {name}");
    let description =
        "· 安全删除（git branch -d）：分支未合并时会拒绝删除。\n· 强制删除（git branch -D）：丢弃未合并提交，无法恢复。"
            .to_string();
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
            .width(px(440.))
            .content({
                let description = description.clone();
                move |content, _, _| content.child(div().text_sm().child(description.clone()))
            })
            .footer(
                h_flex()
                    .w_full()
                    .justify_end()
                    .gap_2()
                    .child(
                        Button::new("branch-del-cancel")
                            .outline()
                            .label("取消")
                            .on_click(|_, window, cx| {
                                window.close_dialog(cx);
                            }),
                    )
                    .child(
                        Button::new("branch-del-safe")
                            .outline()
                            .label("安全删除 (-d)")
                            .on_click(move |_, window, cx| {
                                window.close_dialog(cx);
                                let name = name_safe.clone();
                                entity.update(cx, |this, cx| {
                                    this.run_simple_op("删除分支", cx, move |runner, root| {
                                        ops::delete_branch(&runner, &root, &name, false)
                                            .map_err(|err| err.to_string())
                                    });
                                });
                            }),
                    )
                    .child(
                        Button::new("branch-del-force")
                            .with_variant(ButtonVariant::Danger)
                            .label("强制删除 (-D)")
                            .on_click(move |_, window, cx| {
                                window.close_dialog(cx);
                                let name = name_force.clone();
                                entity_force.update(cx, |this, cx| {
                                    this.run_simple_op(
                                        "强制删除分支",
                                        cx,
                                        move |runner, root| {
                                            ops::delete_branch(&runner, &root, &name, true)
                                                .map_err(|err| err.to_string())
                                        },
                                    );
                                });
                            }),
                    ),
            )
    });
}
