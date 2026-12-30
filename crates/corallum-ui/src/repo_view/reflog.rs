//! Reflog browsing, live search, and right-click recovery actions inside `RepoView`.

use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::input::Input;
use gpui_kit::component::menu::{ContextMenuExt as _, PopupMenuItem};
use gpui_kit::component::scroll::ScrollableElement as _;
use gpui_kit::component::{ActiveTheme as _, h_flex, v_flex};
use gpui_kit::prelude::*;
use gpui_kit::*;

use corallum_core::advanced_ops::{self, ResetMode};
use corallum_core::ops;
use corallum_workspace::RefreshScope;

use super::{InspectorMode, RepoView, format_timestamp};
use crate::app_state::AppState;
use crate::dialogs;
use crate::widgets;

impl RepoView {
    /// Load HEAD reflog entries on a background thread.
    pub fn load_reflog(&mut self, cx: &mut Context<Self>) {
        self.reflog_loading = true;
        let runner = AppState::runner(cx);
        let root = self.repo.read(cx).root.clone();
        cx.spawn(async move |this, cx| {
            let result = cx
                .background_executor()
                .spawn(async move {
                    advanced_ops::list_reflog(&runner, &root, 120).map_err(|err| err.to_string())
                })
                .await;
            let _ = this.update(cx, |this, cx| {
                this.reflog_loading = false;
                match result {
                    Ok(entries) => this.reflog_entries = entries,
                    Err(err) => this.notice = Some((format!("读取 Reflog 失败：{err}"), true)),
                }
                cx.notify();
            });
        })
        .detach();
    }

    pub(super) fn render_reflog(&mut self, cx: &mut Context<Self>) -> AnyElement {
        let theme = cx.theme();
        let border = theme.border;
        let muted = theme.muted;
        let muted_fg = theme.muted_foreground;
        let fg = theme.foreground;
        let primary = theme.primary;
        let mono = theme.mono_font_family.clone();

        let query = self
            .reflog_filter_input
            .read(cx)
            .value()
            .trim()
            .to_lowercase();
        let total_len = self.reflog_entries.len();
        let filtered: Vec<_> = self
            .reflog_entries
            .iter()
            .filter(|entry| {
                query.is_empty()
                    || entry.short_oid.to_lowercase().contains(&query)
                    || entry.oid.to_lowercase().contains(&query)
                    || entry.selector.to_lowercase().contains(&query)
                    || entry.message.to_lowercase().contains(&query)
            })
            .cloned()
            .collect();

        let count_label = if query.is_empty() {
            format!("HEAD Reflog ({total_len})")
        } else {
            format!("HEAD Reflog ({}/{total_len})", filtered.len())
        };

        let header = v_flex()
            .w_full()
            .flex_shrink_0()
            .px_3()
            .py_2()
            .gap_2()
            .border_b_1()
            .border_color(border)
            .child(
                h_flex()
                    .w_full()
                    .gap_2()
                    .items_center()
                    .child(widgets::section_title(count_label, muted_fg))
                    .child(div().flex_1())
                    .child(
                        Button::new(format!("reflog-refresh:{}", self.id))
                            .outline()
                            .compact()
                            .label("刷新 Reflog")
                            .tooltip("重新读取 HEAD 的 Reflog 引用日志记录")
                            .on_click(cx.listener(|this, _, _window, cx| {
                                this.load_reflog(cx);
                                cx.notify();
                            })),
                    ),
            )
            .child(
                h_flex()
                    .w_full()
                    .gap_2()
                    .items_center()
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .child(Input::new(&self.reflog_filter_input)),
                    )
                    .when(!query.is_empty(), |row| {
                        row.child(
                            Button::new(format!("reflog-clear-filter:{}", self.id))
                                .ghost()
                                .compact()
                                .label("清空")
                                .on_click(cx.listener(|this, _, window, cx| {
                                    this.reflog_filter_input.update(cx, |state, cx| {
                                        state.set_value("", window, cx);
                                    });
                                    cx.notify();
                                })),
                        )
                    }),
            );

        let mut list = v_flex().w_full().gap_1().p_3();
        if self.reflog_loading {
            list = list.child(widgets::empty_hint("正在读取 Reflog…", muted_fg));
        } else if self.reflog_entries.is_empty() {
            list = list.child(widgets::empty_hint("暂无 Reflog 记录。", muted_fg));
        } else if filtered.is_empty() {
            list = list.child(widgets::empty_hint("没有匹配的 Reflog 记录。", muted_fg));
        } else {
            for (idx, entry) in filtered.into_iter().enumerate() {
                let is_selected = self.selected_commit.as_deref() == Some(entry.oid.as_str());
                let oid_sel = entry.oid.clone();
                let oid_ctx = entry.oid.clone();
                let short_ctx = entry.short_oid.clone();
                let sel_ctx = entry.selector.clone();
                let msg_ctx = entry.message.clone();
                let selector = entry.selector.clone();
                let message = entry.message.clone();
                let entity = cx.entity();

                let row = h_flex()
                    .id(ElementId::from(format!("reflog-row:{}:{idx}", self.id)))
                    .w_full()
                    .px_2()
                    .py_1()
                    .gap_2()
                    .rounded_md()
                    .bg(if is_selected {
                        primary.opacity(0.14)
                    } else {
                        muted.opacity(0.22)
                    })
                    .items_center()
                    .cursor_pointer()
                    .hover(|s| {
                        if is_selected {
                            s.bg(primary.opacity(0.18))
                        } else {
                            s.bg(muted.opacity(0.45))
                        }
                    })
                    .on_click(cx.listener(move |this, _, _window, cx| {
                        this.inspector_mode = InspectorMode::Details;
                        this.select_commit(oid_sel.clone(), cx);
                        cx.notify();
                    }))
                    .context_menu(move |menu, _window, _cx| {
                        let o_view = oid_ctx.clone();
                        let o_br = oid_ctx.clone();
                        let o_co = oid_ctx.clone();
                        let o_cp = oid_ctx.clone();
                        let o_soft = oid_ctx.clone();
                        let o_mix = oid_ctx.clone();
                        let o_hard = oid_ctx.clone();
                        let o_copy_sha = oid_ctx.clone();
                        let s_co = short_ctx.clone();
                        let s_hard = short_ctx.clone();
                        let sel_copy = sel_ctx.clone();
                        let msg_copy = msg_ctx.clone();

                        let e_view = entity.clone();
                        let e_br = entity.clone();
                        let e_co = entity.clone();
                        let e_cp = entity.clone();
                        let e_soft = entity.clone();
                        let e_mix = entity.clone();
                        let e_hard = entity.clone();

                        menu.item(PopupMenuItem::new("查看提交详情").on_click(move |_, _, cx| {
                            let oid = o_view.clone();
                            e_view.update(cx, |this, cx| {
                                this.inspector_mode = InspectorMode::Details;
                                this.select_commit(oid, cx);
                                cx.notify();
                            });
                        }))
                        .item(PopupMenuItem::new("从此处创建分支…").on_click(
                            move |_, window, cx| {
                                let entity = e_br.clone();
                                let oid = o_br.clone();
                                dialogs::prompt_input_dialog(
                                    window,
                                    cx,
                                    "从 Reflog 恢复分支",
                                    format!("基于提交 {} 创建新分支。", &oid[..oid.len().min(8)]),
                                    "例如 recovery/backup",
                                    None,
                                    "创建",
                                    false,
                                    move |name, _window, cx| {
                                        if name.is_empty() {
                                            return;
                                        }
                                        let oid = oid.clone();
                                        entity.update(cx, |this, cx| {
                                            this.run_simple_op(
                                                "恢复分支",
                                                cx,
                                                move |runner, root| {
                                                    ops::create_branch(
                                                        &runner,
                                                        &root,
                                                        &name,
                                                        Some(&oid),
                                                    )
                                                    .map_err(|err| err.to_string())
                                                },
                                            );
                                        });
                                    },
                                );
                            },
                        ))
                        .item(PopupMenuItem::new("Checkout (Detached HEAD)…").on_click(
                            move |_, window, cx| {
                                let entity = e_co.clone();
                                let oid = o_co.clone();
                                let short = s_co.clone();
                                dialogs::confirm_dialog(
                                    window,
                                    cx,
                                    format!("检出提交 {short}"),
                                    "将以分离头指针（Detached HEAD）检出该历史提交，确定继续吗？",
                                    "检出",
                                    false,
                                    move |_, _, cx| {
                                        let oid = oid.clone();
                                        entity.update(cx, |this, cx| {
                                            this.run_simple_op_scoped(
                                                "检出提交",
                                                RefreshScope::STATUS
                                                    | RefreshScope::REFS
                                                    | RefreshScope::GRAPH,
                                                cx,
                                                move |runner, root| {
                                                    ops::checkout_branch(&runner, &root, &oid)
                                                        .map_err(|err| err.to_string())
                                                },
                                            );
                                        });
                                    },
                                );
                            },
                        ))
                        .item(PopupMenuItem::new("Cherry-pick").on_click(move |_, _, cx| {
                            let oid = o_cp.clone();
                            e_cp.update(cx, |this, cx| {
                                let git_dir = this.repo.read(cx).git_dir.clone();
                                this.run_simple_op_scoped(
                                    "Cherry-pick",
                                    RefreshScope::STATUS
                                        | RefreshScope::GRAPH
                                        | RefreshScope::OPERATION_STATE,
                                    cx,
                                    move |runner, root| {
                                        advanced_ops::cherry_pick(&runner, &root, &git_dir, &oid)
                                            .map(|_| ())
                                            .map_err(|err| err.to_string())
                                    },
                                );
                            });
                        }))
                        .separator()
                        .item(PopupMenuItem::new("Reset (Soft)").on_click(move |_, _, cx| {
                            let oid = o_soft.clone();
                            e_soft.update(cx, |this, cx| {
                                this.run_simple_op("Soft Reset", cx, move |runner, root| {
                                    advanced_ops::reset(&runner, &root, &oid, ResetMode::Soft)
                                        .map_err(|err| err.to_string())
                                });
                            });
                        }))
                        .item(PopupMenuItem::new("Reset (Mixed)").on_click(move |_, _, cx| {
                            let oid = o_mix.clone();
                            e_mix.update(cx, |this, cx| {
                                this.run_simple_op("Mixed Reset", cx, move |runner, root| {
                                    advanced_ops::reset(&runner, &root, &oid, ResetMode::Mixed)
                                        .map_err(|err| err.to_string())
                                });
                            });
                        }))
                        .item(PopupMenuItem::new("Reset (Hard)…").on_click(
                            move |_, window, cx| {
                                let entity = e_hard.clone();
                                let oid = o_hard.clone();
                                let short = s_hard.clone();
                                dialogs::confirm_dialog(
                                    window,
                                    cx,
                                    format!("Hard Reset 到 {short}"),
                                    "警告：Hard Reset 将丢弃当前所有未提交的追踪文件修改！确定继续吗？",
                                    "确定 Reset --hard",
                                    true,
                                    move |_, _, cx| {
                                        let oid = oid.clone();
                                        entity.update(cx, |this, cx| {
                                            this.run_simple_op(
                                                "Hard Reset",
                                                cx,
                                                move |runner, root| {
                                                    advanced_ops::reset(
                                                        &runner,
                                                        &root,
                                                        &oid,
                                                        ResetMode::Hard,
                                                    )
                                                    .map_err(|err| err.to_string())
                                                },
                                            );
                                        });
                                    },
                                );
                            },
                        ))
                        .separator()
                        .item(PopupMenuItem::new("复制完整 SHA").on_click(move |_, _, cx| {
                            cx.write_to_clipboard(ClipboardItem::new_string(o_copy_sha.clone()));
                        }))
                        .item(
                            PopupMenuItem::new(format!("复制选择器 ({sel_copy})")).on_click(
                                move |_, _, cx| {
                                    cx.write_to_clipboard(ClipboardItem::new_string(
                                        sel_copy.clone(),
                                    ));
                                },
                            ),
                        )
                        .item(PopupMenuItem::new("复制操作信息").on_click(move |_, _, cx| {
                            cx.write_to_clipboard(ClipboardItem::new_string(msg_copy.clone()));
                        }))
                    })
                    .child(
                        div()
                            .font_family(mono.clone())
                            .text_xs()
                            .text_color(primary)
                            .child(entry.short_oid),
                    )
                    .child(div().text_xs().text_color(muted_fg).child(selector))
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .truncate()
                            .text_xs()
                            .text_color(fg)
                            .child(message),
                    )
                    .child(
                        div()
                            .text_xs()
                            .text_color(muted_fg)
                            .flex_shrink_0()
                            .child(format_timestamp(entry.timestamp)),
                    );
                list = list.child(row);
            }
        }

        v_flex()
            .size_full()
            .min_h_0()
            .child(header)
            .child(
                div()
                    .flex_1()
                    .min_h_0()
                    .overflow_y_scrollbar()
                    .id(ElementId::from(format!("reflog-scroll:{}", self.id)))
                    .child(list),
            )
            .into_any_element()
    }
}
