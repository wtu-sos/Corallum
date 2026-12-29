//! Right-hand inspector pane: selected commit details, changed file list and
//! the virtualized Unified/Split diff viewer (`gpui-component` `Diff`).

use gpui_kit::component::button::Button;
use gpui_kit::component::diff::{Diff, DiffMode};
use gpui_kit::component::{ActiveTheme as _, h_flex, v_flex};
use gpui_kit::prelude::*;
use gpui_kit::*;

use simplegit_core::diff::FileDiffStatus;

use super::{DiffSelection, RepoView, format_timestamp};
use crate::widgets;

fn status_label(status: FileDiffStatus) -> &'static str {
    match status {
        FileDiffStatus::Added => "A",
        FileDiffStatus::Modified => "M",
        FileDiffStatus::Deleted => "D",
        FileDiffStatus::Renamed => "R",
        FileDiffStatus::Copied => "C",
        FileDiffStatus::TypeChanged => "T",
        FileDiffStatus::Unmerged => "U",
        FileDiffStatus::Unknown => "?",
    }
}

impl RepoView {
    pub(super) fn render_inspector(&mut self, cx: &mut Context<Self>) -> AnyElement {
        let theme = cx.theme();
        let border = theme.border;
        let muted = theme.muted;
        let fg = theme.foreground;

        let title = match &self.selected_commit {
            Some(oid) => format!("提交详情 · {}", &oid[..oid.len().min(7)]),
            None => "提交详情".to_string(),
        };
        let header = h_flex()
            .w_full()
            .px_3()
            .py_2()
            .gap_2()
            .items_center()
            .border_b_1()
            .border_color(border)
            .child(widgets::section_title(title, fg));

        v_flex()
            .size_full()
            .min_h_0()
            .min_w_0()
            .border_l_1()
            .border_color(border)
            .bg(muted.opacity(0.08))
            .child(header)
            .child(
                div()
                    .id(ElementId::from(format!("inspector-meta:{}", self.id)))
                    .w_full()
                    .max_h(px(280.))
                    .overflow_y_scroll()
                    .border_b_1()
                    .border_color(border)
                    .child(self.render_commit_summary(cx)),
            )
            .child(self.render_diff_toolbar(cx))
            .child(div().flex_1().min_h_0().child(self.render_diff_content(cx)))
            .into_any_element()
    }

    fn render_commit_summary(&mut self, cx: &mut Context<Self>) -> AnyElement {
        let theme = cx.theme();
        let muted = theme.muted;
        let muted_fg = theme.muted_foreground;
        let primary = theme.primary;
        let mono = theme.mono_font_family.clone();

        let mut col = v_flex().gap_2().p_3().w_full();

        if self.detail_loading {
            return col
                .child(
                    div()
                        .text_sm()
                        .text_color(muted_fg)
                        .child("正在加载提交详情…"),
                )
                .into_any_element();
        }

        let Some(detail) = self.commit_detail.clone() else {
            let hint = if let Some(oid) = &self.selected_commit {
                format!("提交 {} 的详情尚未加载", &oid[..oid.len().min(10)])
            } else {
                "在提交图中选择一个提交以查看详情与 Diff。".to_string()
            };
            return col
                .child(div().text_sm().text_color(muted_fg).child(hint))
                .into_any_element();
        };

        col = col.child(
            div()
                .text_base()
                .font_weight(FontWeight::SEMIBOLD)
                .child(detail.summary.clone()),
        );
        let trimmed = detail.message.trim();
        if trimmed.lines().count() > 1 {
            col = col.child(
                div()
                    .text_sm()
                    .text_color(muted_fg)
                    .child(trimmed.to_string()),
            );
        }
        col = col
            .child(widgets::info_row("SHA", detail.id.clone(), muted_fg))
            .child(widgets::info_row(
                "作者",
                format!(
                    "{} <{}>  {}",
                    detail.author_name,
                    detail.author_email,
                    format_timestamp(detail.author_timestamp)
                ),
                muted_fg,
            ))
            .child(widgets::info_row(
                "提交者",
                format!(
                    "{} <{}>  {}",
                    detail.committer_name,
                    detail.committer_email,
                    format_timestamp(detail.committer_timestamp)
                ),
                muted_fg,
            ))
            .child(widgets::info_row(
                "父提交",
                if detail.parent_ids.is_empty() {
                    "(根提交)".to_string()
                } else {
                    detail
                        .parent_ids
                        .iter()
                        .map(|parent| parent.chars().take(8).collect::<String>())
                        .collect::<Vec<_>>()
                        .join(", ")
                },
                muted_fg,
            ))
            .child(widgets::section_title(
                format!("变更文件 ({})", self.commit_changes.len()),
                muted_fg,
            ));

        if self.commit_changes.is_empty() {
            col = col.child(
                div()
                    .text_xs()
                    .text_color(muted_fg)
                    .child("(该提交没有相对第一父提交的文件变更)"),
            );
        }

        let changes = self.commit_changes.clone();
        for change in changes {
            let selection = DiffSelection::Commit {
                commit_id: detail.id.clone(),
                path: change.path.clone(),
            };
            let selected = self.diff_selection.as_ref() == Some(&selection);
            let click_selection = selection.clone();
            let mut row = h_flex()
                .id(ElementId::from(format!(
                    "commit-file:{:?}:{}:{}",
                    self.id, detail.id, change.path
                )))
                .w_full()
                .px_2()
                .py_1()
                .rounded_md()
                .gap_2()
                .items_center()
                .cursor_pointer()
                .hover(|style| style.bg(muted.opacity(0.5)))
                .on_click(cx.listener(move |this, _, _window, cx| {
                    this.load_diff(click_selection.clone(), false, cx);
                    cx.notify();
                }));
            if selected {
                row = row.bg(primary.opacity(0.12));
            }
            let label = if let Some(old) = &change.old_path
                && old != &change.path
            {
                format!("{old} → {}", change.path)
            } else {
                change.path.clone()
            };
            row = row
                .child(
                    div()
                        .font_family(mono.clone())
                        .text_xs()
                        .text_color(primary)
                        .child(status_label(change.status)),
                )
                .child(div().flex_1().min_w_0().truncate().text_sm().child(label))
                .child(
                    div()
                        .text_xs()
                        .text_color(muted_fg)
                        .child(format!("+{} -{}", change.additions, change.deletions)),
                );
            col = col.child(row);
        }
        col.into_any_element()
    }

    fn render_diff_toolbar(&mut self, cx: &mut Context<Self>) -> AnyElement {
        let theme = cx.theme();
        let border = theme.border;
        let muted = theme.muted;
        let muted_fg = theme.muted_foreground;
        let warning = theme.warning;

        let Some(meta) = self.diff_meta.clone() else {
            return div()
                .w_full()
                .px_3()
                .py_2()
                .border_b_1()
                .border_color(border)
                .child(
                    div()
                        .text_xs()
                        .text_color(muted_fg)
                        .child(if self.diff_loading {
                            "正在加载 Diff…"
                        } else {
                            "Diff 预览"
                        }),
                )
                .into_any_element();
        };

        let mode_label = if self.diff_mode == DiffMode::Split {
            "切换为 Unified"
        } else {
            "切换为 Split"
        };
        let mut bar = h_flex()
            .w_full()
            .px_3()
            .py_2()
            .gap_2()
            .items_center()
            .border_b_1()
            .border_color(border)
            .bg(muted.opacity(0.2))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .truncate()
                    .text_sm()
                    .child(meta.path.clone()),
            );
        if !meta.is_binary {
            bar = bar.child(widgets::chip(
                format!("+{} -{}", meta.additions, meta.deletions),
                muted,
                muted_fg,
            ));
        }
        if meta.is_binary {
            bar = bar.child(widgets::chip("二进制", muted, muted_fg));
        }
        if meta.is_truncated {
            bar = bar.child(widgets::chip("已截断", warning.opacity(0.25), warning));
        }
        bar = bar.child(
            Button::new(format!("diff-mode-toggle:{}", self.id))
                .outline()
                .compact()
                .label(mode_label)
                .on_click(cx.listener(|this, _, _window, cx| {
                    this.toggle_diff_mode(cx);
                })),
        );
        if meta.is_truncated {
            bar = bar.child(
                Button::new(format!("diff-force-full:{}", self.id))
                    .outline()
                    .compact()
                    .label("加载完整 Diff")
                    .on_click(cx.listener(|this, _, _window, cx| {
                        if let Some(selection) = this.diff_selection.clone() {
                            this.load_diff(selection, true, cx);
                            cx.notify();
                        }
                    })),
            );
        }
        bar.into_any_element()
    }

    fn render_diff_content(&mut self, cx: &mut Context<Self>) -> AnyElement {
        let theme = cx.theme();
        let muted_fg = theme.muted_foreground;
        let fg = theme.foreground;
        let danger = theme.danger;
        let mono = theme.mono_font_family.clone();

        let centered = |text: String, color: Hsla| -> AnyElement {
            v_flex()
                .size_full()
                .items_center()
                .justify_center()
                .p_4()
                .child(div().text_sm().text_color(color).child(text))
                .into_any_element()
        };

        if self.diff_loading {
            return centered("正在加载 Diff…".to_string(), muted_fg);
        }
        if let Some(err) = self.diff_error.clone() {
            return centered(format!("加载 Diff 失败：{err}"), danger);
        }
        let Some(meta) = self.diff_meta.clone() else {
            return centered("选择文件以查看 Diff".to_string(), muted_fg);
        };
        if meta.is_binary {
            return centered("二进制文件：不支持文本 Diff 预览".to_string(), muted_fg);
        }
        if let Some(err) = meta.parse_error.clone() {
            let raw = self
                .diff_raw
                .as_ref()
                .map(|diff| diff.raw_patch.clone())
                .unwrap_or_default();
            return div()
                .id(ElementId::from(format!("raw-patch:{}", self.id)))
                .size_full()
                .overflow_y_scroll()
                .p_3()
                .child(
                    v_flex()
                        .gap_2()
                        .child(widgets::error_line(
                            format!("Diff 渲染解析失败：{err}"),
                            danger,
                        ))
                        .child(widgets::mono_lines(&raw, 500, &mono, fg)),
                )
                .into_any_element();
        }
        if meta.is_empty {
            return centered(
                "无文本差异（可能是纯重命名、模式变更或空文件）".to_string(),
                muted_fg,
            );
        }
        let Some(state) = self.diff_state.clone() else {
            return centered("无可显示的 Diff".to_string(), muted_fg);
        };
        div()
            .size_full()
            .min_h_0()
            .child(Diff::new(&state).header_visible(false).sticky_header(false))
            .into_any_element()
    }
}
