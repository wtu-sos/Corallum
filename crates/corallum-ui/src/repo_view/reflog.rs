//! Reflog browsing and recovery view inside `RepoView`.

use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::scroll::ScrollableElement as _;
use gpui_kit::component::{ActiveTheme as _, h_flex, v_flex};
use gpui_kit::prelude::*;
use gpui_kit::*;

use corallum_core::advanced_ops::{self, ResetMode};
use corallum_core::ops;

use super::{RepoView, format_timestamp};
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
        let muted = theme.muted;
        let muted_fg = theme.muted_foreground;
        let primary = theme.primary;
        let mono = theme.mono_font_family.clone();

        let header = h_flex()
            .w_full()
            .px_3()
            .py_2()
            .gap_2()
            .items_center()
            .child(widgets::section_title(
                format!("HEAD Reflog ({})", self.reflog_entries.len()),
                muted_fg,
            ))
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
            );

        let mut list = v_flex().w_full().gap_1().p_3();
        if self.reflog_loading {
            list = list.child(widgets::empty_hint("正在读取 Reflog…", muted_fg));
        } else if self.reflog_entries.is_empty() {
            list = list.child(widgets::empty_hint("暂无 Reflog 记录。", muted_fg));
        } else {
            let entries = self.reflog_entries.clone();
            for (idx, entry) in entries.into_iter().enumerate() {
                let oid_sel = entry.oid.clone();
                let oid_branch = entry.oid.clone();
                let oid_reset = entry.oid.clone();
                let short_for_reset = entry.short_oid.clone();
                let selector = entry.selector.clone();
                let row = h_flex()
                    .id(ElementId::from(format!("reflog-row:{}:{idx}", self.id)))
                    .w_full()
                    .px_2()
                    .py_1()
                    .gap_2()
                    .rounded_md()
                    .bg(muted.opacity(0.25))
                    .items_center()
                    .cursor_pointer()
                    .on_click(cx.listener(move |this, _, _window, cx| {
                        this.select_commit(oid_sel.clone(), cx);
                    }))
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
                            .text_sm()
                            .child(entry.message),
                    )
                    .child(
                        div()
                            .text_xs()
                            .text_color(muted_fg)
                            .child(format_timestamp(entry.timestamp)),
                    )
                    .child(
                        Button::new(format!("reflog-branch:{}:{idx}", self.id))
                            .ghost()
                            .compact()
                            .label("建分支")
                            .tooltip("从该 Reflog 历史提交创建新分支以恢复记录")
                            .on_click(cx.listener(move |_this, _, window, cx| {
                                let entity = cx.entity();
                                let oid = oid_branch.clone();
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
                                            this.run_simple_op("恢复分支", cx, move |runner, root| {
                                                ops::create_branch(&runner, &root, &name, Some(&oid))
                                                    .map_err(|err| err.to_string())
                                            });
                                        });
                                    },
                                );
                            })),
                    )
                    .child(
                        Button::new(format!("reflog-reset:{}:{idx}", self.id))
                            .ghost()
                            .compact()
                            .label("Hard Reset")
                            .tooltip("将 HEAD 与工作区强制重置到该 Reflog 提交（丢弃未提交修改）")
                            .on_click(cx.listener(move |_this, _, window, cx| {
                                let entity = cx.entity();
                                let oid = oid_reset.clone();
                                let short = short_for_reset.clone();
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
                                            this.run_simple_op("Hard Reset", cx, move |runner, root| {
                                                advanced_ops::reset(&runner, &root, &oid, ResetMode::Hard)
                                                    .map_err(|err| err.to_string())
                                            });
                                        });
                                    },
                                );
                            })),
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
