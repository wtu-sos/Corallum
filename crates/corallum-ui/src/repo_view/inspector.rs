//! Right-hand inspector pane: selected commit details, changed file list and
//! the virtualized Unified/Split diff viewer (`gpui-component` `Diff`).

use std::path::PathBuf;

use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::diff::{Diff, DiffMode};
use gpui_kit::component::scroll::ScrollableElement as _;
use gpui_kit::component::{ActiveTheme as _, h_flex, v_flex};
use gpui_kit::prelude::*;
use gpui_kit::*;

use corallum_core::advanced_ops::{self, ResetMode};
use corallum_core::diff::FileDiffStatus;
use corallum_core::external_tools;
use corallum_core::patch_io;

use super::{DiffSelection, InspectorMode, RepoView, format_timestamp};
use crate::app_state::AppState;
use crate::dialogs;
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

        let primary = theme.primary;
        let muted_fg = theme.muted_foreground;
        let mono = theme.mono_font_family.clone();
        let title = match &self.selected_commit {
            Some(oid) => oid[..oid.len().min(7)].to_string(),
            None => String::new(),
        };
        let tab_btn =
            |id: &'static str, mode: InspectorMode, label: &'static str, cx: &mut Context<Self>| {
                widgets::underline_tab(
                    format!("{id}:{}", self.id),
                    label,
                    self.inspector_mode == mode,
                    primary,
                    fg,
                    muted_fg,
                )
                .on_click(cx.listener(move |this, _, _window, cx| {
                    this.inspector_mode = mode;
                    if mode == InspectorMode::Tree
                        && let Some(oid) = this.selected_commit.clone()
                    {
                        this.load_tree_dir(oid, String::new(), cx);
                    }
                    cx.notify();
                }))
            };
        let details_btn = tab_btn("insp-details", InspectorMode::Details, "详情", cx);
        let history_btn = tab_btn("insp-history", InspectorMode::FileHistory, "历史", cx);
        let blame_btn = tab_btn("insp-blame", InspectorMode::Blame, "Blame", cx);
        let tree_btn = tab_btn("insp-tree", InspectorMode::Tree, "文件树", cx);

        let header = h_flex()
            .w_full()
            .px_2()
            .gap_1()
            .items_center()
            .border_b_1()
            .border_color(border)
            .child(details_btn)
            .child(history_btn)
            .child(blame_btn)
            .child(tree_btn)
            .child(div().flex_1())
            .when(!title.is_empty(), |row| {
                row.child(
                    div()
                        .pr_1()
                        .font_family(mono)
                        .text_xs()
                        .text_color(muted_fg)
                        .child(title),
                )
            });

        let body: AnyElement = match self.inspector_mode {
            InspectorMode::Details => v_flex()
                .size_full()
                .min_h_0()
                .child(
                    div()
                        .w_full()
                        .max_h(px(220.))
                        .border_b_1()
                        .border_color(border)
                        .overflow_y_scrollbar()
                        .id(ElementId::from(format!("inspector-meta:{}", self.id)))
                        .child(self.render_commit_summary(cx)),
                )
                .child(self.render_diff_toolbar(cx))
                .child(div().flex_1().min_h_0().child(self.render_diff_content(cx)))
                .into_any_element(),
            InspectorMode::FileHistory => self.render_file_history_tab(cx),
            InspectorMode::Blame => self.render_blame_tab(cx),
            InspectorMode::Tree => self.render_tree_tab(cx),
        };

        v_flex()
            .size_full()
            .min_h_0()
            .min_w_0()
            .border_l_1()
            .border_color(border)
            .bg(muted.opacity(0.08))
            .child(header)
            .child(div().flex_1().min_h_0().child(body))
            .into_any_element()
    }

    fn render_commit_summary(&mut self, cx: &mut Context<Self>) -> AnyElement {
        let theme = cx.theme();
        let muted = theme.muted;
        let muted_fg = theme.muted_foreground;
        let primary = theme.primary;
        let mono = theme.mono_font_family.clone();

        let mut col = v_flex().gap_1p5().px_3().py_2().w_full();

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
        let body_after_summary = trimmed
            .split_once('\n')
            .map(|(_, rest)| rest.trim())
            .unwrap_or("");
        if !body_after_summary.is_empty() {
            col = col.child(
                div()
                    .text_xs()
                    .text_color(muted_fg)
                    .child(body_after_summary.to_string()),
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
            ));
        let oid_cp = detail.id.clone();
        let oid_rev = detail.id.clone();
        let is_merge = detail.parent_ids.len() > 1;
        let oid_soft = detail.id.clone();
        let oid_mixed = detail.id.clone();
        let oid_hard = detail.id.clone();
        let short_hard = detail.short_id.clone();
        let oid_patch = detail.id.clone();
        let oid_irb = detail.id.clone();
        let oid_bisect = detail.id.clone();
        let git_dir_cp = self.repo.read(cx).git_dir.clone();
        let git_dir_rev = git_dir_cp.clone();

        if let Some(sig) = &self.commit_signature
            && sig.status != corallum_core::ops::SignatureStatus::None
        {
            let sig_color = match sig.status {
                corallum_core::ops::SignatureStatus::Good => cx.theme().success,
                corallum_core::ops::SignatureStatus::Bad => cx.theme().danger,
                _ => cx.theme().warning,
            };
            col = col.child(widgets::chip(
                format!("{} {}", sig.status.label(), sig.signer),
                sig_color.opacity(0.22),
                sig_color,
            ));
        }

        col = col.child(
            h_flex()
                .w_full()
                .gap_1()
                .flex_wrap()
                .child(
                    Button::new(format!("commit-irb:{}", self.id))
                        .outline()
                        .compact()
                        .label("交互式 Rebase")
                        .on_click(cx.listener(move |this, _, window, cx| {
                            this.begin_interactive_rebase(oid_irb.clone(), window, cx);
                        })),
                )
                .child(
                    Button::new(format!("commit-bisect:{}", self.id))
                        .ghost()
                        .compact()
                        .label("Bisect 起点")
                        .on_click(cx.listener(move |this, _, _window, cx| {
                            let good = oid_bisect.clone();
                            this.run_simple_op("启动 Bisect", cx, move |runner, root| {
                                corallum_core::bisect::bisect_start(&runner, &root, "HEAD", &good)
                                    .map(|_| ())
                                    .map_err(|e| e.to_string())
                            });
                        })),
                )
                .child(
                    Button::new(format!("commit-cp:{}", self.id))
                        .outline()
                        .compact()
                        .label("Cherry-pick")
                        .on_click(cx.listener(move |this, _, _window, cx| {
                            let oid = oid_cp.clone();
                            let gd = git_dir_cp.clone();
                            this.run_simple_op("Cherry-pick", cx, move |runner, root| {
                                advanced_ops::cherry_pick(&runner, &root, &gd, &oid)
                                    .map(|_| ())
                                    .map_err(|err| err.to_string())
                            });
                        })),
                )
                .child(
                    Button::new(format!("commit-rev:{}", self.id))
                        .outline()
                        .compact()
                        .label("Revert")
                        .on_click(cx.listener(move |this, _, _window, cx| {
                            let oid = oid_rev.clone();
                            let gd = git_dir_rev.clone();
                            let mainline = is_merge.then_some(1);
                            this.run_simple_op("Revert", cx, move |runner, root| {
                                advanced_ops::revert(&runner, &root, &gd, &oid, mainline)
                                    .map(|_| ())
                                    .map_err(|err| err.to_string())
                            });
                        })),
                )
                .child(
                    Button::new(format!("commit-reset-soft:{}", self.id))
                        .ghost()
                        .compact()
                        .label("Reset Soft")
                        .on_click(cx.listener(move |this, _, _window, cx| {
                            let oid = oid_soft.clone();
                            this.run_simple_op("Reset Soft", cx, move |runner, root| {
                                advanced_ops::reset(&runner, &root, &oid, ResetMode::Soft)
                                    .map_err(|err| err.to_string())
                            });
                        })),
                )
                .child(
                    Button::new(format!("commit-reset-mixed:{}", self.id))
                        .ghost()
                        .compact()
                        .label("Reset Mixed")
                        .on_click(cx.listener(move |this, _, _window, cx| {
                            let oid = oid_mixed.clone();
                            this.run_simple_op("Reset Mixed", cx, move |runner, root| {
                                advanced_ops::reset(&runner, &root, &oid, ResetMode::Mixed)
                                    .map_err(|err| err.to_string())
                            });
                        })),
                )
                .child(
                    Button::new(format!("commit-reset-hard:{}", self.id))
                        .ghost()
                        .compact()
                        .label("Reset Hard")
                        .on_click(cx.listener(move |_this, _, window, cx| {
                            let entity = cx.entity();
                            let oid = oid_hard.clone();
                            let short = short_hard.clone();
                            dialogs::confirm_dialog(
                                window,
                                cx,
                                format!("Hard Reset 到 {short}"),
                                "警告：Hard Reset 将丢弃所有未提交的追踪文件修改！确定继续吗？",
                                "确定 Reset --hard",
                                true,
                                move |_, _, cx| {
                                    let oid = oid.clone();
                                    entity.update(cx, |this, cx| {
                                        this.run_simple_op(
                                            "Reset Hard",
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
                        })),
                )
                .child(
                    Button::new(format!("commit-patch:{}", self.id))
                        .ghost()
                        .compact()
                        .label("生成补丁")
                        .on_click(cx.listener(move |_this, _, window, cx| {
                            let entity = cx.entity();
                            let oid = oid_patch.clone();
                            dialogs::prompt_input_dialog(
                                window,
                                cx,
                                "导出补丁 (format-patch)",
                                "输入补丁输出目录路径：",
                                r"例如：D:\temp\patches",
                                None,
                                "导出",
                                false,
                                move |dir, _window, cx| {
                                    if dir.is_empty() {
                                        return;
                                    }
                                    let out = PathBuf::from(dir);
                                    let oid = oid.clone();
                                    entity.update(cx, |this, cx| {
                                        this.run_simple_op(
                                            "导出补丁",
                                            cx,
                                            move |runner, root| {
                                                patch_io::format_patch(&runner, &root, &oid, &out)
                                                    .map(|_| ())
                                                    .map_err(|err| err.to_string())
                                            },
                                        );
                                    });
                                },
                            );
                        })),
                ),
        );

        col = col.child(widgets::section_title(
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
            "Unified"
        } else {
            "Split"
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
        let is_worktree = self
            .diff_selection
            .as_ref()
            .is_some_and(DiffSelection::is_worktree);
        if is_worktree && !meta.is_binary && !meta.is_truncated {
            let toggle_label = if self.hunk_staging_mode {
                "预览视图"
            } else {
                "Hunk 暂存"
            };
            bar = bar.child(
                Button::new(format!("diff-hunk-toggle:{}", self.id))
                    .outline()
                    .compact()
                    .label(toggle_label)
                    .on_click(cx.listener(|this, _, _window, cx| {
                        this.hunk_staging_mode = !this.hunk_staging_mode;
                        cx.notify();
                    })),
            );
        }
        let hist_path = meta.path.clone();
        let blame_path = meta.path.clone();
        bar = bar
            .child(
                Button::new(format!("diff-open-history:{}", self.id))
                    .ghost()
                    .compact()
                    .label("历史")
                    .on_click(cx.listener(move |this, _, _window, cx| {
                        this.open_file_history(hist_path.clone(), cx);
                    })),
            )
            .child(
                Button::new(format!("diff-open-blame:{}", self.id))
                    .ghost()
                    .compact()
                    .label("Blame")
                    .on_click(cx.listener(move |this, _, _window, cx| {
                        this.open_blame(blame_path.clone(), None, false, cx);
                    })),
            );
        if is_worktree {
            let ext_path = meta.path.clone();
            bar = bar.child(
                Button::new(format!("diff-external:{}", self.id))
                    .ghost()
                    .compact()
                    .label("外部 Diff")
                    .on_click(cx.listener(move |this, _, _window, cx| {
                        let Some((program, args)) = AppState::resolve_diff_tool(cx) else {
                            this.notice = Some((
                                "未探测到外部 Diff 工具，请在“设置”中配置。".to_string(),
                                true,
                            ));
                            cx.notify();
                            return;
                        };
                        let runner = AppState::runner(cx);
                        let platform = AppState::platform(cx);
                        let root = this.repo.read(cx).root.clone();
                        let rel = ext_path.clone();
                        cx.spawn(async move |this, cx| {
                            let res = cx
                                .background_executor()
                                .spawn(async move {
                                    external_tools::launch_external_diff(
                                        &runner, &*platform, &root, &rel, &program, &args,
                                    )
                                    .map_err(|err| err.to_string())
                                })
                                .await;
                            let _ = this.update(cx, |this, cx| {
                                if let Err(err) = res {
                                    this.notice =
                                        Some((format!("外部 Diff 启动失败：{err}"), true));
                                    cx.notify();
                                }
                            });
                        })
                        .detach();
                    })),
            );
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
                .size_full()
                .p_3()
                .overflow_y_scrollbar()
                .id(ElementId::from(format!("raw-patch:{}", self.id)))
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
        if self.hunk_staging_mode
            && self
                .diff_selection
                .as_ref()
                .is_some_and(DiffSelection::is_worktree)
            && !meta.is_truncated
            && self.diff_mode != DiffMode::Split
        {
            return self.render_hunk_staging_view(cx);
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
