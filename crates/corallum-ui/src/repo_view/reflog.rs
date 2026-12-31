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

fn is_noop_reset_head(message: &str) -> bool {
    message.trim().eq_ignore_ascii_case("reset: moving to head")
}

/// Classify a Reflog message into a compact uppercase tag and accent color.
fn classify_reflog_op(
    message: &str,
    primary: Hsla,
    success: Hsla,
    warning: Hsla,
    muted_fg: Hsla,
) -> (&'static str, Hsla) {
    let lower = message.trim().to_ascii_lowercase();
    if lower.starts_with("commit") {
        ("COMMIT", success)
    } else if lower.starts_with("checkout:") {
        ("CHECKOUT", hsla(0.60, 0.72, 0.44, 1.0))
    } else if lower.starts_with("rebase") {
        ("REBASE", warning)
    } else if lower.starts_with("reset:") {
        ("RESET", primary)
    } else if lower.starts_with("merge") {
        ("MERGE", warning)
    } else if lower.starts_with("cherry-pick") {
        ("PICK", warning)
    } else if lower.starts_with("pull") {
        ("PULL", hsla(0.50, 0.65, 0.34, 1.0))
    } else {
        ("REF", muted_fg)
    }
}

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
        let lang = AppState::language(cx);
        let theme = cx.theme();
        let border = theme.border;
        let muted = theme.muted;
        let muted_fg = theme.muted_foreground;
        let fg = theme.foreground;
        let primary = theme.primary;
        let success = theme.success;
        let warning = theme.warning;
        let mono = theme.mono_font_family.clone();

        let hide_noop = self.reflog_hide_noop_reset;
        let query = self
            .reflog_filter_input
            .read(cx)
            .value()
            .trim()
            .to_lowercase();
        let total_len = self.reflog_entries.len();
        let hidden_noop_count = self
            .reflog_entries
            .iter()
            .filter(|e| is_noop_reset_head(&e.message))
            .count();
        let filtered: Vec<_> = self
            .reflog_entries
            .iter()
            .filter(|entry| !(hide_noop && is_noop_reset_head(&entry.message)))
            .filter(|entry| {
                query.is_empty()
                    || entry.short_oid.to_lowercase().contains(&query)
                    || entry.oid.to_lowercase().contains(&query)
                    || entry.selector.to_lowercase().contains(&query)
                    || entry.message.to_lowercase().contains(&query)
            })
            .cloned()
            .collect();

        let count_label = if query.is_empty() && !(hide_noop && hidden_noop_count > 0) {
            format!("HEAD Reflog ({total_len})")
        } else if hide_noop && hidden_noop_count > 0 && query.is_empty() {
            match lang {
                corallum_workspace::AppLanguage::ZhCn => format!(
                    "HEAD Reflog ({}/{total_len} · 已过滤 {hidden_noop_count} 条 reset HEAD)",
                    filtered.len()
                ),
                corallum_workspace::AppLanguage::EnUs => format!(
                    "HEAD Reflog ({}/{total_len} · {hidden_noop_count} reset HEAD hidden)",
                    filtered.len()
                ),
            }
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
                        if hide_noop {
                            Button::new(format!("reflog-hide-noop:{}", self.id)).primary()
                        } else {
                            Button::new(format!("reflog-hide-noop:{}", self.id)).outline()
                        }
                        .compact()
                        .label(crate::i18n::tr(lang, "隐藏 reset HEAD", "Hide reset HEAD"))
                        .tooltip(crate::i18n::tr(
                            lang,
                            "隐藏无变化的 reset: moving to HEAD 噪声记录",
                            "Hide no-op reset: moving to HEAD noise entries",
                        ))
                        .on_click(cx.listener(|this, _, _window, cx| {
                            this.reflog_hide_noop_reset = !this.reflog_hide_noop_reset;
                            cx.notify();
                        })),
                    )
                    .child(
                        Button::new(format!("reflog-refresh:{}", self.id))
                            .outline()
                            .compact()
                            .icon(widgets::btn_icon("icons/refresh-cw.svg"))
                            .label(crate::i18n::tr(lang, "刷新 Reflog", "Refresh Reflog"))
                            .tooltip(crate::i18n::tr(
                                lang,
                                "重新读取 HEAD 的 Reflog 引用日志记录",
                                "Reload HEAD reflog entries",
                            ))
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
                                .label(crate::i18n::tr(lang, "清空", "Clear"))
                                .tooltip(crate::i18n::tr(
                                    lang,
                                    "清空 Reflog 搜索过滤词",
                                    "Clear Reflog search filter",
                                ))
                                .on_click(cx.listener(|this, _, window, cx| {
                                    this.reflog_filter_input.update(cx, |state, cx| {
                                        state.set_value("", window, cx);
                                    });
                                    cx.notify();
                                })),
                        )
                    }),
            );

        let mut list = v_flex().w_full().gap_0().px_3().py_2();
        if self.reflog_loading {
            list = list.child(widgets::empty_hint(
                crate::i18n::tr(lang, "正在读取 Reflog…", "Loading Reflog…"),
                muted_fg,
            ));
        } else if self.reflog_entries.is_empty() {
            list = list.child(widgets::empty_hint(
                crate::i18n::tr(lang, "暂无 Reflog 记录。", "No Reflog entries yet."),
                muted_fg,
            ));
        } else if filtered.is_empty() {
            list = list.child(widgets::empty_hint(
                crate::i18n::tr(
                    lang,
                    "没有匹配的 Reflog 记录。",
                    "No matching Reflog entries.",
                ),
                muted_fg,
            ));
        } else {
            let visible_count = filtered.len();
            let oids: Vec<String> = filtered.iter().map(|e| e.oid.clone()).collect();
            for (idx, entry) in filtered.into_iter().enumerate() {
                let is_exact_selected =
                    self.reflog_selected_selector.as_deref() == Some(entry.selector.as_str());
                let is_same_sha = !is_exact_selected
                    && self.selected_commit.as_deref() == Some(entry.oid.as_str());
                let prev_same_sha = idx > 0 && oids[idx - 1] == entry.oid;
                let next_same_sha = idx + 1 < visible_count && oids[idx + 1] == entry.oid;
                let is_first = idx == 0;
                let is_last = idx + 1 == visible_count;

                let (op_tag, op_color) =
                    classify_reflog_op(&entry.message, primary, success, warning, muted_fg);
                let oid_sel = entry.oid.clone();
                let sel_click = entry.selector.clone();
                let oid_ctx = entry.oid.clone();
                let sel_for_ctx = entry.selector.clone();
                let short_ctx = entry.short_oid.clone();
                let sel_ctx = entry.selector.clone();
                let msg_ctx = entry.message.clone();
                let selector = entry.selector.clone();
                let message = entry.message.clone();
                let entity = cx.entity();

                // Vertical chronological connector rail (top half + node + bottom half).
                let top_line_color = if is_first {
                    Hsla::transparent_black()
                } else if prev_same_sha {
                    primary.opacity(0.65)
                } else {
                    border
                };
                let bottom_line_color = if is_last {
                    Hsla::transparent_black()
                } else if next_same_sha {
                    primary.opacity(0.65)
                } else {
                    border
                };
                let rail = div()
                    .relative()
                    .w(px(18.))
                    .h(px(30.))
                    .flex_shrink_0()
                    .child(
                        div()
                            .absolute()
                            .left(px(8.))
                            .top_0()
                            .h(px(15.))
                            .w(px(if prev_same_sha { 2. } else { 1. }))
                            .bg(top_line_color),
                    )
                    .child(
                        div()
                            .absolute()
                            .left(px(8.))
                            .top(px(15.))
                            .bottom_0()
                            .w(px(if next_same_sha { 2. } else { 1. }))
                            .bg(bottom_line_color),
                    )
                    .child(
                        div()
                            .absolute()
                            .left(px(5.))
                            .top(px(11.))
                            .size(px(8.))
                            .rounded_none()
                            .border_1()
                            .border_color(op_color)
                            .bg(if is_exact_selected || op_tag == "COMMIT" {
                                op_color
                            } else {
                                theme.background
                            }),
                    );

                let row = h_flex()
                    .id(ElementId::from(format!("reflog-row:{}:{idx}", self.id)))
                    .relative()
                    .w_full()
                    .h(px(30.))
                    .px_2()
                    .gap_2()
                    .items_center()
                    .overflow_hidden()
                    .rounded_none()
                    .border_b_1()
                    .border_color(border.opacity(0.45))
                    .bg(if is_exact_selected {
                        primary.opacity(0.11)
                    } else if is_same_sha {
                        muted.opacity(0.55)
                    } else {
                        Hsla::transparent_black()
                    })
                    .items_center()
                    .cursor_pointer()
                    .hover(|s| {
                        if is_exact_selected {
                            s.bg(primary.opacity(0.15))
                        } else {
                            s.bg(muted.opacity(0.55))
                        }
                    })
                    .when(is_exact_selected, |el| {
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
                    .on_click(cx.listener(move |this, _, _window, cx| {
                        this.reflog_selected_selector = Some(sel_click.clone());
                        this.inspector_mode = InspectorMode::Details;
                        this.select_commit(oid_sel.clone(), cx);
                        cx.notify();
                    }))
                    .context_menu(move |menu, _window, _cx| {
                        let o_view = oid_ctx.clone();
                        let sel_view = sel_for_ctx.clone();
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

                        menu.item(
                            PopupMenuItem::new(crate::i18n::tr(
                                lang,
                                "查看提交详情",
                                "Inspect Commit",
                            ))
                            .on_click(move |_, _, cx| {
                                let oid = o_view.clone();
                                let sel = sel_view.clone();
                                e_view.update(cx, |this, cx| {
                                    this.reflog_selected_selector = Some(sel);
                                    this.inspector_mode = InspectorMode::Details;
                                    this.select_commit(oid, cx);
                                    cx.notify();
                                });
                            }),
                        )
                        .item(
                            PopupMenuItem::new(crate::i18n::tr(
                                lang,
                                "从此处创建分支…",
                                "Create Branch Here…",
                            ))
                            .on_click(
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
                        .item(
                            PopupMenuItem::new(crate::i18n::tr(
                                lang,
                                "复制完整 SHA",
                                "Copy Full SHA",
                            ))
                            .on_click(move |_, _, cx| {
                                cx.write_to_clipboard(ClipboardItem::new_string(
                                    o_copy_sha.clone(),
                                ));
                            }),
                        )
                        .item(
                            PopupMenuItem::new(format!(
                                "{} ({sel_copy})",
                                crate::i18n::tr(lang, "复制选择器", "Copy Selector")
                            ))
                            .on_click(move |_, _, cx| {
                                cx.write_to_clipboard(ClipboardItem::new_string(
                                    sel_copy.clone(),
                                ));
                            }),
                        )
                        .item(
                            PopupMenuItem::new(crate::i18n::tr(
                                lang,
                                "复制操作信息",
                                "Copy Reflog Message",
                            ))
                            .on_click(move |_, _, cx| {
                                cx.write_to_clipboard(ClipboardItem::new_string(msg_copy.clone()));
                            }),
                        )
                    })
                    .child(rail)
                    .child(
                        div()
                            .w(px(72.))
                            .flex_shrink_0()
                            .whitespace_nowrap()
                            .font_family(mono.clone())
                            .text_xs()
                            .font_weight(if is_exact_selected {
                                FontWeight::SEMIBOLD
                            } else {
                                FontWeight::NORMAL
                            })
                            .text_color(if is_exact_selected || is_same_sha {
                                primary
                            } else {
                                muted_fg
                            })
                            .child(entry.short_oid),
                    )
                    .child(
                        h_flex()
                            .w(px(86.))
                            .flex_shrink_0()
                            .items_center()
                            .child(widgets::outline_chip(op_tag, op_color, op_color)),
                    )
                    .child(
                        div()
                            .w(px(78.))
                            .flex_shrink_0()
                            .whitespace_nowrap()
                            .text_xs()
                            .text_color(muted_fg)
                            .child(selector),
                    )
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

#[cfg(test)]
mod tests {
    use super::*;

    #[::core::prelude::v1::test]
    fn reflog_filters_noop_reset_and_classifies_all_operations() {
        assert!(is_noop_reset_head("reset: moving to HEAD"));
        assert!(is_noop_reset_head("  Reset: moving to head  "));
        assert!(!is_noop_reset_head("reset: moving to HEAD~1"));
        assert!(!is_noop_reset_head("commit: feat"));

        let p = hsla(0.0, 1.0, 0.5, 1.0);
        let s = hsla(0.3, 1.0, 0.5, 1.0);
        let w = hsla(0.1, 1.0, 0.5, 1.0);
        let m = hsla(0.0, 0.0, 0.5, 1.0);

        assert_eq!(
            classify_reflog_op("commit (amend): fix", p, s, w, m),
            ("COMMIT", s)
        );
        let (co_tag, co_col) = classify_reflog_op("checkout: moving from main to feat", p, s, w, m);
        assert_eq!(co_tag, "CHECKOUT");
        assert_ne!(co_col, m);
        assert_eq!(
            classify_reflog_op("rebase (pick): abc", p, s, w, m),
            ("REBASE", w)
        );
        assert_eq!(
            classify_reflog_op("reset: moving to HEAD~1", p, s, w, m),
            ("RESET", p)
        );
        assert_eq!(
            classify_reflog_op("merge origin/main", p, s, w, m),
            ("MERGE", w)
        );
        assert_eq!(
            classify_reflog_op("cherry-pick: fix", p, s, w, m),
            ("PICK", w)
        );
        let (pull_tag, pull_col) = classify_reflog_op("pull: Fast-forward", p, s, w, m);
        assert_eq!(pull_tag, "PULL");
        assert_ne!(pull_col, m);
        assert_eq!(
            classify_reflog_op("branch: Created from HEAD", p, s, w, m),
            ("REF", m)
        );
    }
}
