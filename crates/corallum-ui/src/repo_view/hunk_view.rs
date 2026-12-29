//! Interactive Hunk-level and Line-level staging/unstaging/discard view for
//! working-tree text diffs inside the Inspector pane.

use std::collections::BTreeSet;

use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::{ActiveTheme as _, h_flex, v_flex};
use gpui_kit::prelude::*;
use gpui_kit::*;

use corallum_core::diff::{DiffLineKind, FileDiff};
use corallum_core::patch;

use super::{DiffSelection, RepoView};
use crate::dialogs;
use crate::widgets;

impl RepoView {
    pub(super) fn render_hunk_staging_view(&mut self, cx: &mut Context<Self>) -> AnyElement {
        let theme = cx.theme();
        let border = theme.border;
        let muted = theme.muted;
        let muted_fg = theme.muted_foreground;
        let primary = theme.primary;
        let primary_fg = theme.primary_foreground;
        let success = theme.success;
        let danger = theme.danger;
        let mono = theme.mono_font_family.clone();

        let Some(selection) = self.diff_selection.clone() else {
            return widgets::empty_hint("请选择文件", muted_fg);
        };
        let Some(file_diff) = self.diff_raw.clone() else {
            return widgets::empty_hint("无 Diff 数据", muted_fg);
        };

        if let Err(err) = patch::validate_partial_diff(&file_diff) {
            return v_flex()
                .p_4()
                .gap_2()
                .child(widgets::empty_hint(
                    format!("此文件不支持 Hunk/行级操作：{err}"),
                    muted_fg,
                ))
                .into_any_element();
        }

        let is_staged = matches!(selection, DiffSelection::Staged(_));
        let is_untracked = matches!(selection, DiffSelection::Untracked(_));
        let head_is_unborn = self.repo.read(cx).status.branch.is_unborn();

        let mut column = v_flex().w_full().gap_2().p_2();
        for (hunk_idx, hunk) in file_diff.hunks.iter().enumerate() {
            let selected_set: BTreeSet<usize> = self
                .selected_hunk_lines
                .get(&hunk_idx)
                .cloned()
                .unwrap_or_default();
            let sel_count = selected_set.len();

            let mut hunk_header = h_flex()
                .w_full()
                .px_2()
                .py_1()
                .gap_1()
                .items_center()
                .bg(muted.opacity(0.45))
                .border_b_1()
                .border_color(border)
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .truncate()
                        .font_family(mono.clone())
                        .text_xs()
                        .text_color(primary)
                        .child(hunk.header.clone()),
                );

            if is_staged {
                let d_hunk = file_diff.clone();
                hunk_header = hunk_header.child(
                    Button::new(format!("hunk-unstage:{}:{hunk_idx}", self.id))
                        .outline()
                        .compact()
                        .label("取消暂存 Hunk")
                        .on_click(cx.listener(move |this, _, _window, cx| {
                            let diff = d_hunk.clone();
                            this.run_simple_op("取消暂存 Hunk", cx, move |runner, root| {
                                patch::unstage_hunk(&runner, &root, &diff, hunk_idx, head_is_unborn)
                                    .map_err(|e| e.to_string())
                            });
                        })),
                );
                if sel_count > 0 {
                    let d_lines = file_diff.clone();
                    let sel = selected_set.clone();
                    hunk_header = hunk_header.child(
                        Button::new(format!("lines-unstage:{}:{hunk_idx}", self.id))
                            .primary()
                            .compact()
                            .label(format!("取消暂存选中行 ({sel_count})"))
                            .on_click(cx.listener(move |this, _, _window, cx| {
                                let diff = d_lines.clone();
                                let sel = sel.clone();
                                this.selected_hunk_lines.remove(&hunk_idx);
                                this.run_simple_op(
                                    "取消暂存选中行",
                                    cx,
                                    move |runner, root| {
                                        patch::unstage_lines(
                                            &runner,
                                            &root,
                                            &diff,
                                            hunk_idx,
                                            &sel,
                                            head_is_unborn,
                                        )
                                        .map_err(|e| e.to_string())
                                    },
                                );
                            })),
                    );
                }
            } else {
                let d_hunk = file_diff.clone();
                hunk_header = hunk_header.child(
                    Button::new(format!("hunk-stage:{}:{hunk_idx}", self.id))
                        .outline()
                        .compact()
                        .label("暂存 Hunk")
                        .on_click(cx.listener(move |this, _, _window, cx| {
                            let diff = d_hunk.clone();
                            this.run_simple_op("暂存 Hunk", cx, move |runner, root| {
                                patch::stage_hunk(&runner, &root, &diff, hunk_idx, is_untracked)
                                    .map_err(|e| e.to_string())
                            });
                        })),
                );
                if !is_untracked {
                    let d_disc = file_diff.clone();
                    hunk_header = hunk_header.child(
                        Button::new(format!("hunk-discard:{}:{hunk_idx}", self.id))
                            .ghost()
                            .compact()
                            .label("丢弃 Hunk")
                            .on_click(cx.listener(move |_this, _, window, cx| {
                                let entity = cx.entity();
                                let diff = d_disc.clone();
                                dialogs::confirm_dialog(
                                    window,
                                    cx,
                                    "丢弃 Hunk",
                                    "确定丢弃此 Hunk 的工作区修改吗？此操作不可撤销。",
                                    "丢弃",
                                    true,
                                    move |_, _, cx| {
                                        let diff = diff.clone();
                                        entity.update(cx, |this, cx| {
                                            this.run_simple_op(
                                                "丢弃 Hunk",
                                                cx,
                                                move |runner, root| {
                                                    patch::discard_hunk(
                                                        &runner, &root, &diff, hunk_idx,
                                                    )
                                                    .map_err(|e| e.to_string())
                                                },
                                            );
                                        });
                                    },
                                );
                            })),
                    );
                }
                if sel_count > 0 {
                    let d_lines = file_diff.clone();
                    let sel = selected_set.clone();
                    hunk_header = hunk_header.child(
                        Button::new(format!("lines-stage:{}:{hunk_idx}", self.id))
                            .primary()
                            .compact()
                            .label(format!("暂存选中行 ({sel_count})"))
                            .on_click(cx.listener(move |this, _, _window, cx| {
                                let diff = d_lines.clone();
                                let sel = sel.clone();
                                this.selected_hunk_lines.remove(&hunk_idx);
                                this.run_simple_op("暂存选中行", cx, move |runner, root| {
                                    patch::stage_lines(
                                        &runner,
                                        &root,
                                        &diff,
                                        hunk_idx,
                                        &sel,
                                        is_untracked,
                                    )
                                    .map_err(|e| e.to_string())
                                });
                            })),
                    );
                    if !is_untracked {
                        let d_disc = file_diff.clone();
                        let sel = selected_set.clone();
                        hunk_header = hunk_header.child(
                            Button::new(format!("lines-discard:{}:{hunk_idx}", self.id))
                                .ghost()
                                .compact()
                                .label(format!("丢弃选中行 ({sel_count})"))
                                .on_click(cx.listener(move |_this, _, window, cx| {
                                    let entity = cx.entity();
                                    let diff = d_disc.clone();
                                    let sel = sel.clone();
                                    dialogs::confirm_dialog(
                                        window,
                                        cx,
                                        "丢弃选中行",
                                        "确定丢弃所选行的工作区修改吗？此操作不可撤销。",
                                        "丢弃",
                                        true,
                                        move |_, _, cx| {
                                            let diff = diff.clone();
                                            let sel = sel.clone();
                                            entity.update(cx, |this, cx| {
                                                this.run_simple_op(
                                                    "丢弃选中行",
                                                    cx,
                                                    move |runner, root| {
                                                        patch::discard_lines(
                                                            &runner, &root, &diff, hunk_idx, &sel,
                                                        )
                                                        .map_err(|e| e.to_string())
                                                    },
                                                );
                                            });
                                        },
                                    );
                                })),
                        );
                    }
                }
            }

            let mut hunk_box = v_flex()
                .w_full()
                .rounded_md()
                .border_1()
                .border_color(border)
                .overflow_hidden()
                .child(hunk_header);

            for (line_idx, line) in hunk.lines.iter().enumerate() {
                let selectable = matches!(line.kind, DiffLineKind::Added | DiffLineKind::Removed);
                let is_sel = selected_set.contains(&line_idx);
                let (prefix, bg) = match line.kind {
                    DiffLineKind::Added => (
                        "+",
                        if is_sel {
                            success.opacity(0.32)
                        } else {
                            success.opacity(0.14)
                        },
                    ),
                    DiffLineKind::Removed => (
                        "-",
                        if is_sel {
                            danger.opacity(0.32)
                        } else {
                            danger.opacity(0.14)
                        },
                    ),
                    DiffLineKind::Context => (" ", Hsla::transparent_black()),
                    DiffLineKind::NoNewlineMarker => ("\\", muted.opacity(0.25)),
                };
                let old_no = line
                    .old_lineno
                    .map(|n| format!("{n:>4}"))
                    .unwrap_or_else(|| "    ".to_string());
                let new_no = line
                    .new_lineno
                    .map(|n| format!("{n:>4}"))
                    .unwrap_or_else(|| "    ".to_string());

                let mut row = h_flex()
                    .id(ElementId::from(format!(
                        "hl:{}:{hunk_idx}:{line_idx}",
                        self.id
                    )))
                    .w_full()
                    .px_2()
                    .gap_2()
                    .bg(bg)
                    .font_family(mono.clone())
                    .text_xs()
                    .items_center()
                    .child(
                        div()
                            .w(px(16.))
                            .text_color(if is_sel { primary } else { muted_fg })
                            .child(if !selectable {
                                " "
                            } else if is_sel {
                                "☑"
                            } else {
                                "☐"
                            }),
                    )
                    .child(div().text_color(muted_fg).child(old_no))
                    .child(div().text_color(muted_fg).child(new_no))
                    .child(
                        div()
                            .text_color(if is_sel { primary_fg } else { muted_fg })
                            .child(prefix),
                    )
                    .child(div().flex_1().min_w_0().child(line.content.clone()));

                if selectable {
                    let fd = file_diff.clone();
                    row = row.cursor_pointer().on_click(cx.listener(
                        move |this, ev: &ClickEvent, _window, cx| {
                            this.toggle_hunk_line_selection(
                                &fd,
                                hunk_idx,
                                line_idx,
                                ev.modifiers(),
                            );
                            cx.notify();
                        },
                    ));
                }
                hunk_box = hunk_box.child(row);
            }
            column = column.child(hunk_box);
        }

        div()
            .id(ElementId::from(format!("hunk-staging-scroll:{}", self.id)))
            .size_full()
            .overflow_y_scroll()
            .child(column)
            .into_any_element()
    }

    fn toggle_hunk_line_selection(
        &mut self,
        file_diff: &FileDiff,
        hunk_idx: usize,
        line_idx: usize,
        modifiers: Modifiers,
    ) {
        let entry = self.selected_hunk_lines.entry(hunk_idx).or_default();
        if modifiers.shift
            && let Some((anchor_hunk, anchor_line)) = self.last_line_anchor
            && anchor_hunk == hunk_idx
            && let Some(hunk) = file_diff.hunks.get(hunk_idx)
        {
            let (lo, hi) = if anchor_line <= line_idx {
                (anchor_line, line_idx)
            } else {
                (line_idx, anchor_line)
            };
            for idx in lo..=hi {
                if hunk
                    .lines
                    .get(idx)
                    .is_some_and(|l| matches!(l.kind, DiffLineKind::Added | DiffLineKind::Removed))
                {
                    entry.insert(idx);
                }
            }
        } else if entry.contains(&line_idx) {
            entry.remove(&line_idx);
            self.last_line_anchor = Some((hunk_idx, line_idx));
        } else {
            entry.insert(line_idx);
            self.last_line_anchor = Some((hunk_idx, line_idx));
        }
    }
}
