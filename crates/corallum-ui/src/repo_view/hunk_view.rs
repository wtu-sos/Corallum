//! Virtualized Hunk-level and Line-level staging/unstaging/discard view for
//! working-tree text diffs inside the Inspector pane.
//!
//! Shares the underlying [`FileDiff`] behind an `Arc` so button and row click
//! closures never clone full patch buffers, and renders only visible rows via
//! `v_virtual_list`.

use std::collections::{BTreeMap, BTreeSet};
use std::ops::Range;
use std::rc::Rc;
use std::sync::Arc;

use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::scroll::ScrollableElement as _;
use gpui_kit::component::{ActiveTheme as _, h_flex, v_flex, v_virtual_list};
use gpui_kit::prelude::*;
use gpui_kit::*;

use corallum_core::diff::{DiffLineKind, FileDiff};
use corallum_core::merge3::intra_line_highlights;
use corallum_core::patch;

use super::{DiffSelection, RepoView};
use crate::dialogs;
use crate::widgets;

/// Height of a hunk header row in pixels.
const HUNK_HEADER_HEIGHT: f32 = 34.;
/// Height of a single diff line row in pixels.
const HUNK_LINE_HEIGHT: f32 = 22.;
/// Reference width passed to `v_virtual_list` (horizontal flex fills the pane).
const HUNK_ROW_REF_WIDTH: f32 = 900.;

/// Flattened `(hunk_idx, line_idx)` index (`None` for a hunk header row).
pub(super) type HunkRowIndex = Vec<(usize, Option<usize>)>;
/// Precomputed word-level byte highlight ranges keyed by `(hunk_idx, line_idx)`.
pub(super) type HunkWordHighlights = BTreeMap<(usize, usize), Vec<Range<usize>>>;

/// Compute paired word-level inline diff highlight ranges for contiguous
/// removed/added line runs inside each hunk of `file_diff`.
pub(super) fn build_hunk_word_highlights(file_diff: &FileDiff) -> Arc<HunkWordHighlights> {
    let mut out = BTreeMap::new();
    for (hunk_idx, hunk) in file_diff.hunks.iter().enumerate() {
        let lines = &hunk.lines;
        let mut i = 0usize;
        while i < lines.len() {
            if lines[i].kind != DiffLineKind::Removed {
                i += 1;
                continue;
            }
            let rem_start = i;
            while i < lines.len() && lines[i].kind == DiffLineKind::Removed {
                i += 1;
            }
            let rem_end = i;
            let add_start = i;
            while i < lines.len() && lines[i].kind == DiffLineKind::Added {
                i += 1;
            }
            let add_end = i;
            let pairs = (rem_end - rem_start).min(add_end - add_start);
            for offset in 0..pairs {
                let rem_idx = rem_start + offset;
                let add_idx = add_start + offset;
                let (add_ranges, rem_ranges) =
                    intra_line_highlights(&lines[rem_idx].content, &lines[add_idx].content);
                if !rem_ranges.is_empty() {
                    out.insert((hunk_idx, rem_idx), rem_ranges);
                }
                if !add_ranges.is_empty() {
                    out.insert((hunk_idx, add_idx), add_ranges);
                }
            }
        }
    }
    Arc::new(out)
}

/// Build the flattened `(hunk_idx, line_idx)` index and aligned row heights
/// for virtualized rendering of `file_diff`.
pub(super) fn build_hunk_index(file_diff: &FileDiff) -> (HunkRowIndex, Rc<Vec<Size<Pixels>>>) {
    let total: usize = file_diff.hunks.iter().map(|h| 1 + h.lines.len()).sum();
    let mut rows = Vec::with_capacity(total);
    let mut sizes = Vec::with_capacity(total);
    for (hunk_idx, hunk) in file_diff.hunks.iter().enumerate() {
        rows.push((hunk_idx, None));
        sizes.push(size(px(HUNK_ROW_REF_WIDTH), px(HUNK_HEADER_HEIGHT)));
        for line_idx in 0..hunk.lines.len() {
            rows.push((hunk_idx, Some(line_idx)));
            sizes.push(size(px(HUNK_ROW_REF_WIDTH), px(HUNK_LINE_HEIGHT)));
        }
    }
    (rows, Rc::new(sizes))
}

impl RepoView {
    pub(super) fn render_hunk_staging_view(&mut self, cx: &mut Context<Self>) -> AnyElement {
        let lang = crate::app_state::AppState::language(cx);
        let muted_fg = cx.theme().muted_foreground;

        let Some(selection) = self.diff_selection.clone() else {
            return widgets::empty_hint(
                crate::i18n::tr(lang, "请选择文件", "Select a file"),
                muted_fg,
            );
        };
        let Some(file_diff) = self.diff_raw.clone() else {
            return widgets::empty_hint(
                crate::i18n::tr(lang, "无 Diff 数据", "No diff data"),
                muted_fg,
            );
        };

        if let Err(err) = patch::validate_partial_diff(&file_diff) {
            return v_flex()
                .p_4()
                .gap_2()
                .child(widgets::empty_hint(
                    format!(
                        "{}: {err}",
                        crate::i18n::tr(
                            lang,
                            "此文件不支持 Hunk/行级操作",
                            "Partial hunk/line staging unavailable"
                        )
                    ),
                    muted_fg,
                ))
                .into_any_element();
        }

        if self.hunk_rows.is_empty() {
            return widgets::empty_hint(
                crate::i18n::tr(lang, "无 Hunk 内容", "No hunks"),
                muted_fg,
            );
        }

        let is_staged = matches!(selection, DiffSelection::Staged(_));
        let is_untracked = matches!(selection, DiffSelection::Untracked(_));
        let head_is_unborn = self.repo.read(cx).status.branch.is_unborn();
        let sizes = Rc::clone(&self.hunk_sizes);

        let list = v_virtual_list(
            cx.entity(),
            ("hunk-staging-list", self.id),
            sizes,
            move |this, range, _window, cx| {
                this.render_hunk_rows(
                    range,
                    Arc::clone(&file_diff),
                    is_staged,
                    is_untracked,
                    head_is_unborn,
                    cx,
                )
            },
        )
        .track_scroll(&self.hunk_scroll_handle);

        div()
            .relative()
            .size_full()
            .min_h_0()
            .child(list)
            .vertical_scrollbar(&self.hunk_scroll_handle)
            .into_any_element()
    }

    fn render_hunk_rows(
        &mut self,
        range: std::ops::Range<usize>,
        file_diff: Arc<FileDiff>,
        is_staged: bool,
        is_untracked: bool,
        head_is_unborn: bool,
        cx: &mut Context<Self>,
    ) -> Vec<AnyElement> {
        let lang = crate::app_state::AppState::language(cx);
        let theme = cx.theme();
        let border = theme.border;
        let muted = theme.muted;
        let muted_fg = theme.muted_foreground;
        let primary = theme.primary;
        let primary_fg = theme.primary_foreground;
        let success = theme.success;
        let danger = theme.danger;
        let mono = theme.mono_font_family.clone();

        let mut out = Vec::with_capacity(range.len());
        for flat_idx in range {
            let Some(&(hunk_idx, line_opt)) = self.hunk_rows.get(flat_idx) else {
                continue;
            };
            let Some(hunk) = file_diff.hunks.get(hunk_idx) else {
                continue;
            };
            match line_opt {
                None => {
                    let selected_set: BTreeSet<usize> = self
                        .selected_hunk_lines
                        .get(&hunk_idx)
                        .cloned()
                        .unwrap_or_default();
                    let sel_count = selected_set.len();
                    let mut hunk_header = h_flex()
                        .id(ElementId::from(format!("hh:{}:{hunk_idx}", self.id)))
                        .w_full()
                        .h(px(HUNK_HEADER_HEIGHT))
                        .px_2()
                        .gap_1()
                        .items_center()
                        .bg(muted.opacity(0.45))
                        .border_t_1()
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
                        let d_hunk = Arc::clone(&file_diff);
                        hunk_header = hunk_header.child(
                            Button::new(format!("hunk-unstage:{}:{hunk_idx}", self.id))
                                .outline()
                                .compact()
                                .label(crate::i18n::tr(lang, "取消暂存 Hunk", "Unstage Hunk"))
                                .tooltip(crate::i18n::tr(
                                    lang,
                                    "将该 Hunk 块从暂存区撤回到工作区",
                                    "Unstage this hunk back to the working tree",
                                ))
                                .on_click(cx.listener(move |this, _, _window, cx| {
                                    let diff = Arc::clone(&d_hunk);
                                    this.run_simple_op(
                                        "取消暂存 Hunk",
                                        cx,
                                        move |runner, root| {
                                            patch::unstage_hunk(
                                                &runner,
                                                &root,
                                                &diff,
                                                hunk_idx,
                                                head_is_unborn,
                                            )
                                            .map_err(|e| e.to_string())
                                        },
                                    );
                                })),
                        );
                        if sel_count > 0 {
                            let d_lines = Arc::clone(&file_diff);
                            let sel = selected_set;
                            hunk_header = hunk_header.child(
                                Button::new(format!("lines-unstage:{}:{hunk_idx}", self.id))
                                    .primary()
                                    .compact()
                                    .label(format!(
                                        "{} ({sel_count})",
                                        crate::i18n::tr(lang, "取消暂存选中行", "Unstage Lines")
                                    ))
                                    .tooltip(crate::i18n::tr(
                                        lang,
                                        "仅将勾选的变更行从暂存区撤回到工作区",
                                        "Unstage only the selected lines",
                                    ))
                                    .on_click(cx.listener(move |this, _, _window, cx| {
                                        let diff = Arc::clone(&d_lines);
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
                        let d_hunk = Arc::clone(&file_diff);
                        hunk_header = hunk_header.child(
                            Button::new(format!("hunk-stage:{}:{hunk_idx}", self.id))
                                .outline()
                                .compact()
                                .label(crate::i18n::tr(lang, "暂存 Hunk", "Stage Hunk"))
                                .tooltip(crate::i18n::tr(
                                    lang,
                                    "将该 Hunk 块加入 Git 暂存区",
                                    "Stage this hunk",
                                ))
                                .on_click(cx.listener(move |this, _, _window, cx| {
                                    let diff = Arc::clone(&d_hunk);
                                    this.run_simple_op("暂存 Hunk", cx, move |runner, root| {
                                        patch::stage_hunk(
                                            &runner,
                                            &root,
                                            &diff,
                                            hunk_idx,
                                            is_untracked,
                                        )
                                        .map_err(|e| e.to_string())
                                    });
                                })),
                        );
                        if !is_untracked {
                            let d_disc = Arc::clone(&file_diff);
                            hunk_header = hunk_header.child(
                                Button::new(format!("hunk-discard:{}:{hunk_idx}", self.id))
                                    .ghost()
                                    .compact()
                                    .label(crate::i18n::tr(lang, "丢弃 Hunk", "Discard Hunk"))
                                    .tooltip(crate::i18n::tr(
                                        lang,
                                        "永久丢弃该 Hunk 块的工作区修改（不可撤销）",
                                        "Permanently discard this hunk (cannot be undone)",
                                    ))
                                    .on_click(cx.listener(move |_this, _, window, cx| {
                                        let entity = cx.entity();
                                        let diff = Arc::clone(&d_disc);
                                        dialogs::confirm_dialog(
                                            window,
                                            cx,
                                            crate::i18n::tr(lang, "丢弃 Hunk", "Discard Hunk"),
                                            crate::i18n::tr(
                                                lang,
                                                "确定丢弃此 Hunk 的工作区修改吗？此操作不可撤销。",
                                                "Discard working tree changes in this hunk? This cannot be undone.",
                                            ),
                                            crate::i18n::tr(lang, "丢弃", "Discard"),
                                            true,
                                            move |_, _, cx| {
                                                let diff = Arc::clone(&diff);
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
                            let d_lines = Arc::clone(&file_diff);
                            let sel = selected_set.clone();
                            hunk_header = hunk_header.child(
                                Button::new(format!("lines-stage:{}:{hunk_idx}", self.id))
                                    .primary()
                                    .compact()
                                    .label(format!(
                                        "{} ({sel_count})",
                                        crate::i18n::tr(lang, "暂存选中行", "Stage Lines")
                                    ))
                                    .tooltip(crate::i18n::tr(
                                        lang,
                                        "仅将勾选的变更行加入 Git 暂存区",
                                        "Stage only the selected lines",
                                    ))
                                    .on_click(cx.listener(move |this, _, _window, cx| {
                                        let diff = Arc::clone(&d_lines);
                                        let sel = sel.clone();
                                        this.selected_hunk_lines.remove(&hunk_idx);
                                        this.run_simple_op(
                                            "暂存选中行",
                                            cx,
                                            move |runner, root| {
                                                patch::stage_lines(
                                                    &runner,
                                                    &root,
                                                    &diff,
                                                    hunk_idx,
                                                    &sel,
                                                    is_untracked,
                                                )
                                                .map_err(|e| e.to_string())
                                            },
                                        );
                                    })),
                            );
                            if !is_untracked {
                                let d_disc = Arc::clone(&file_diff);
                                let sel = selected_set;
                                hunk_header = hunk_header.child(
                                    Button::new(format!("lines-discard:{}:{hunk_idx}", self.id))
                                        .ghost()
                                        .compact()
                                        .label(format!(
                                            "{} ({sel_count})",
                                            crate::i18n::tr(lang, "丢弃选中行", "Discard Lines")
                                        ))
                                        .tooltip(crate::i18n::tr(
                                            lang,
                                            "永久丢弃所勾选行的工作区修改（不可撤销）",
                                            "Permanently discard selected lines (cannot be undone)",
                                        ))
                                        .on_click(cx.listener(move |_this, _, window, cx| {
                                            let entity = cx.entity();
                                            let diff = Arc::clone(&d_disc);
                                            let sel = sel.clone();
                                            dialogs::confirm_dialog(
                                                window,
                                                cx,
                                                crate::i18n::tr(lang, "丢弃选中行", "Discard Lines"),
                                                crate::i18n::tr(
                                                    lang,
                                                    "确定丢弃所选行的工作区修改吗？此操作不可撤销。",
                                                    "Discard selected working tree lines? This cannot be undone.",
                                                ),
                                                crate::i18n::tr(lang, "丢弃", "Discard"),
                                                true,
                                                move |_, _, cx| {
                                                    let diff = Arc::clone(&diff);
                                                    let sel = sel.clone();
                                                    entity.update(cx, |this, cx| {
                                                        this.run_simple_op(
                                                            "丢弃选中行",
                                                            cx,
                                                            move |runner, root| {
                                                                patch::discard_lines(
                                                                    &runner, &root, &diff,
                                                                    hunk_idx, &sel,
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
                    out.push(hunk_header.into_any_element());
                }
                Some(line_idx) => {
                    let Some(line) = hunk.lines.get(line_idx) else {
                        continue;
                    };
                    let selectable =
                        matches!(line.kind, DiffLineKind::Added | DiffLineKind::Removed);
                    let is_sel = self
                        .selected_hunk_lines
                        .get(&hunk_idx)
                        .is_some_and(|set| set.contains(&line_idx));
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
                    let is_last_in_hunk = line_idx + 1 == hunk.lines.len();

                    let mut row = h_flex()
                        .id(ElementId::from(format!(
                            "hl:{}:{hunk_idx}:{line_idx}",
                            self.id
                        )))
                        .w_full()
                        .h(px(HUNK_LINE_HEIGHT))
                        .px_2()
                        .gap_2()
                        .bg(bg)
                        .font_family(mono.clone())
                        .text_xs()
                        .items_center()
                        .when(is_last_in_hunk, |r| r.border_b_1().border_color(border))
                        .child(
                            div()
                                .w(px(16.))
                                .flex_shrink_0()
                                .text_color(if is_sel { primary } else { muted_fg })
                                .child(if !selectable {
                                    " "
                                } else if is_sel {
                                    "☑"
                                } else {
                                    "☐"
                                }),
                        )
                        .child(div().flex_shrink_0().text_color(muted_fg).child(old_no))
                        .child(div().flex_shrink_0().text_color(muted_fg).child(new_no))
                        .child(
                            div()
                                .flex_shrink_0()
                                .text_color(if is_sel { primary_fg } else { muted_fg })
                                .child(prefix),
                        )
                        .child(div().flex_1().min_w_0().truncate().child(
                            if let Some(ranges) =
                                self.hunk_word_highlights.get(&(hunk_idx, line_idx))
                            {
                                let word_bg = match line.kind {
                                    DiffLineKind::Added => success.opacity(0.38),
                                    DiffLineKind::Removed => danger.opacity(0.38),
                                    _ => Hsla::transparent_black(),
                                };
                                let len = line.content.len();
                                let styles: Vec<(Range<usize>, HighlightStyle)> = ranges
                                    .iter()
                                    .filter(|r| {
                                        r.start < r.end
                                            && r.end <= len
                                            && line.content.is_char_boundary(r.start)
                                            && line.content.is_char_boundary(r.end)
                                    })
                                    .map(|r| {
                                        (
                                            r.clone(),
                                            HighlightStyle {
                                                background_color: Some(word_bg),
                                                ..Default::default()
                                            },
                                        )
                                    })
                                    .collect();
                                if styles.is_empty() {
                                    line.content.clone().into_any_element()
                                } else {
                                    StyledText::new(line.content.clone())
                                        .with_highlights(styles)
                                        .into_any_element()
                                }
                            } else {
                                line.content.clone().into_any_element()
                            },
                        ));

                    if selectable {
                        let fd = Arc::clone(&file_diff);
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
                    out.push(row.into_any_element());
                }
            }
        }
        out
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

#[cfg(test)]
mod tests {
    use super::build_hunk_word_highlights;
    use corallum_core::diff::{DiffHunk, DiffLine, DiffLineKind, FileDiff, LineEnding};
    use std::path::PathBuf;

    #[test]
    fn word_highlights_pair_adjacent_removed_and_added_lines() {
        let diff = FileDiff {
            old_path: Some(PathBuf::from("demo.rs")),
            new_path: Some(PathBuf::from("demo.rs")),
            old_mode: None,
            new_mode: None,
            status: corallum_core::diff::FileDiffStatus::Modified,
            is_binary: false,
            is_truncated: false,
            raw_patch: String::new(),
            hunks: vec![DiffHunk {
                header: "@@ -1,2 +1,2 @@".to_string(),
                old_start: 1,
                old_lines: 2,
                new_start: 1,
                new_lines: 2,
                lines: vec![
                    DiffLine {
                        kind: DiffLineKind::Context,
                        old_lineno: Some(1),
                        new_lineno: Some(1),
                        content: "fn main() {}".to_string(),
                        line_ending: LineEnding::Lf,
                    },
                    DiffLine {
                        kind: DiffLineKind::Removed,
                        old_lineno: Some(2),
                        new_lineno: None,
                        content: "let greeting = \"hello\";".to_string(),
                        line_ending: LineEnding::Lf,
                    },
                    DiffLine {
                        kind: DiffLineKind::Added,
                        old_lineno: None,
                        new_lineno: Some(2),
                        content: "let greeting = \"world\";".to_string(),
                        line_ending: LineEnding::Lf,
                    },
                ],
            }],
        };

        let hl = build_hunk_word_highlights(&diff);
        let rem = hl.get(&(0, 1)).expect("removed line word highlight");
        let add = hl.get(&(0, 2)).expect("added line word highlight");
        let rem_text: String = rem
            .iter()
            .map(|r| &diff.hunks[0].lines[1].content[r.clone()])
            .collect();
        let add_text: String = add
            .iter()
            .map(|r| &diff.hunks[0].lines[2].content[r.clone()])
            .collect();
        assert!(rem_text.contains("hello"), "unexpected rem={rem_text:?}");
        assert!(add_text.contains("world"), "unexpected add={add_text:?}");
        assert!(!rem_text.contains("greeting"));
        assert!(!add_text.contains("greeting"));
    }
}
