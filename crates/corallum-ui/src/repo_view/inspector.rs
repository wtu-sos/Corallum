//! Right-hand inspector pane: selected commit details, changed file list and
//! the virtualized Unified/Split diff viewer (`gpui-component` `Diff`).

use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::diff::{Diff, DiffMode};
use gpui_kit::component::scroll::ScrollableElement as _;
use gpui_kit::component::{ActiveTheme as _, h_flex, v_flex};
use gpui_kit::prelude::*;
use gpui_kit::*;

use corallum_core::diff::FileDiffStatus;
use corallum_core::external_tools;

use super::{DiffSelection, InspectorMode, RepoView, format_timestamp};
use crate::app_state::AppState;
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
                    this.inspector_mode = mode.clone();
                    if mode == InspectorMode::Tree
                        && let Some(oid) = this.selected_commit.clone()
                    {
                        this.load_tree_dir(oid, String::new(), cx);
                    }
                    cx.notify();
                }))
            };
        let lang = crate::app_state::AppState::language(cx);
        let changes_count = self.commit_changes.len();
        let details_btn = tab_btn(
            "insp-details",
            InspectorMode::Details,
            crate::i18n::t(lang, "inspector.commit"),
            cx,
        );
        let changes_label = if changes_count > 0 {
            format!(
                "{} ({changes_count})",
                crate::i18n::t(lang, "inspector.changes")
            )
        } else {
            crate::i18n::t(lang, "inspector.changes").to_string()
        };
        let changes_btn = widgets::underline_tab(
            format!("insp-changes:{}", self.id),
            changes_label,
            self.inspector_mode == InspectorMode::Changes,
            primary,
            fg,
            muted_fg,
        )
        .on_click(cx.listener(|this, _, _window, cx| {
            this.inspector_mode = InspectorMode::Changes;
            cx.notify();
        }));
        let history_btn = tab_btn(
            "insp-history",
            InspectorMode::FileHistory,
            crate::i18n::t(lang, "inspector.history"),
            cx,
        );
        let blame_btn = tab_btn(
            "insp-blame",
            InspectorMode::Blame,
            crate::i18n::t(lang, "inspector.blame"),
            cx,
        );
        let tree_btn = tab_btn(
            "insp-tree",
            InspectorMode::Tree,
            crate::i18n::t(lang, "inspector.tree"),
            cx,
        );
        let plugin_tabs = crate::plugin_bridge::mounted_commands(
            cx,
            corallum_plugin::PluginMountPoint::InspectorTab,
        );

        let mut header = h_flex()
            .w_full()
            .px_2()
            .gap_1()
            .items_center()
            .border_b_1()
            .border_color(border)
            .child(details_btn)
            .child(changes_btn)
            .child(history_btn)
            .child(blame_btn)
            .child(tree_btn);
        for cmd in plugin_tabs.into_iter().take(4) {
            let pid = cmd.plugin_id.clone();
            let cid = cmd.command_id.clone();
            let active = matches!(
                &self.inspector_mode,
                InspectorMode::PluginTab {
                    plugin_id,
                    command_id
                } if plugin_id == &pid && command_id == &cid
            );
            let tab_id = format!("insp-plug-{}-{pid}-{cid}", self.id);
            header = header.child(
                widgets::underline_tab(tab_id, cmd.title, active, primary, fg, muted_fg).on_click(
                    cx.listener(move |this, _, _window, cx| {
                        this.inspector_mode = InspectorMode::PluginTab {
                            plugin_id: pid.clone(),
                            command_id: cid.clone(),
                        };
                        this.load_plugin_inspector_tab(pid.clone(), cid.clone(), cx);
                        cx.notify();
                    }),
                ),
            );
        }
        header = header.child(div().flex_1()).when(!title.is_empty(), |row| {
            row.child(
                div()
                    .pr_1()
                    .font_family(mono)
                    .text_xs()
                    .text_color(muted_fg)
                    .child(title),
            )
        });

        let body: AnyElement = match self.inspector_mode.clone() {
            InspectorMode::Details => div()
                .id(ElementId::from(format!("inspector-meta:{}", self.id)))
                .size_full()
                .min_h_0()
                .overflow_y_scrollbar()
                .child(self.render_commit_summary(cx))
                .into_any_element(),
            InspectorMode::Changes => v_flex()
                .size_full()
                .min_h_0()
                .child(
                    div()
                        .id(ElementId::from(format!(
                            "inspector-changes-files:{}",
                            self.id
                        )))
                        .w_full()
                        .max_h(px(220.))
                        .border_b_1()
                        .border_color(border)
                        .overflow_y_scrollbar()
                        .child(self.render_commit_files_list(cx)),
                )
                .child(self.render_diff_toolbar(cx))
                .child(div().flex_1().min_h_0().child(self.render_diff_content(cx)))
                .into_any_element(),
            InspectorMode::FileHistory => self.render_file_history_tab(cx),
            InspectorMode::Blame => self.render_blame_tab(cx),
            InspectorMode::Tree => self.render_tree_tab(cx),
            InspectorMode::PluginTab {
                plugin_id,
                command_id,
            } => self.render_plugin_inspector_tab(plugin_id, command_id, cx),
        };

        v_flex()
            .size_full()
            .min_h_0()
            .min_w_0()
            .border_l_1()
            .border_color(border)
            .bg(cx.theme().background)
            .child(header)
            .child(div().flex_1().min_h_0().child(body))
            .into_any_element()
    }

    fn load_plugin_inspector_tab(
        &mut self,
        plugin_id: String,
        command_id: String,
        cx: &mut Context<Self>,
    ) {
        let prepared = AppState::plugin_host(cx)
            .try_lock()
            .ok()
            .and_then(|host| host.prepare_command(&plugin_id, &command_id).ok());
        let Some(prepared) = prepared else {
            self.plugin_tab_cache.insert(
                (plugin_id, command_id),
                "插件命令不可用或已被禁用。".to_string(),
            );
            return;
        };
        let plugin_host = AppState::plugin_host(cx);
        let platform = AppState::platform(cx);
        let repo = self.repo.read(cx);
        let ctx = corallum_plugin::PluginContext {
            repo_path: repo.root.display().to_string(),
            branch: repo.status.branch.branch.clone().unwrap_or_default(),
            selected_commit: self.selected_commit.clone().unwrap_or_default(),
            selected_file: self
                .diff_selection
                .as_ref()
                .map(|s| s.path().to_string())
                .unwrap_or_default(),
            ..Default::default()
        };
        self.plugin_tab_loading = true;
        let key = (plugin_id.clone(), command_id.clone());
        cx.spawn(async move |this, cx| {
            let output = cx
                .background_executor()
                .spawn(async move {
                    match prepared.execute(&*platform, &ctx) {
                        Ok(res) => Ok(res.notify.unwrap_or_else(|| {
                            res.effects
                                .into_iter()
                                .find_map(|eff| match eff {
                                    corallum_plugin::PluginEffect::ShowMarkdownDialog {
                                        markdown,
                                        ..
                                    } => Some(markdown),
                                    _ => None,
                                })
                                .unwrap_or_else(|| {
                                    if res.logs.is_empty() {
                                        "(插件执行完成，无输出)".to_string()
                                    } else {
                                        res.logs.join("\n")
                                    }
                                })
                        })),
                        Err(err) => {
                            if let Ok(mut host) = plugin_host.lock() {
                                host.mark_faulted(&plugin_id, err.to_string());
                            }
                            Err(err.to_string())
                        }
                    }
                })
                .await;
            let _ = this.update(cx, |this, cx| {
                this.plugin_tab_loading = false;
                let text = match output {
                    Ok(body) => body,
                    Err(err) => format!("插件执行失败：{err}"),
                };
                this.plugin_tab_cache.insert(key, text);
                cx.notify();
            });
        })
        .detach();
    }

    fn render_plugin_inspector_tab(
        &mut self,
        plugin_id: String,
        command_id: String,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let lang = AppState::language(cx);
        let theme = cx.theme();
        let border = theme.border;
        let muted_fg = theme.muted_foreground;
        let fg = theme.foreground;
        let mono = theme.mono_font_family.clone();
        let text = self
            .plugin_tab_cache
            .get(&(plugin_id.clone(), command_id.clone()))
            .cloned();
        let pid_r = plugin_id.clone();
        let cid_r = command_id.clone();

        v_flex()
            .size_full()
            .min_h_0()
            .child(
                h_flex()
                    .w_full()
                    .px_3()
                    .py_1p5()
                    .gap_2()
                    .items_center()
                    .border_b_1()
                    .border_color(border)
                    .child(widgets::section_title(
                        format!("{plugin_id} / {command_id}"),
                        muted_fg,
                    ))
                    .child(div().flex_1())
                    .child(
                        Button::new(format!("insp-plug-refresh:{}", self.id))
                            .ghost()
                            .compact()
                            .icon(widgets::btn_icon("icons/refresh-cw.svg"))
                            .label(crate::i18n::tr(lang, "重新运行", "Re-run"))
                            .tooltip(crate::i18n::tr(
                                lang,
                                "重新执行该插件命令并刷新标签内容",
                                "Re-run this plugin command and refresh the tab",
                            ))
                            .on_click(cx.listener(move |this, _, _window, cx| {
                                this.load_plugin_inspector_tab(pid_r.clone(), cid_r.clone(), cx);
                                cx.notify();
                            })),
                    ),
            )
            .child(
                div()
                    .flex_1()
                    .min_h_0()
                    .p_3()
                    .overflow_y_scrollbar()
                    .id(ElementId::from(format!("insp-plug-scroll:{}", self.id)))
                    .child(if self.plugin_tab_loading {
                        widgets::empty_hint(
                            crate::i18n::tr(lang, "正在执行插件命令…", "Running plugin command…"),
                            muted_fg,
                        )
                    } else if let Some(body) = text {
                        widgets::mono_lines(&body, 500, &mono, fg)
                    } else {
                        widgets::empty_hint(
                            crate::i18n::tr(
                                lang,
                                "点击“重新运行”执行该插件。",
                                "Click \"Re-run\" to execute this plugin.",
                            ),
                            muted_fg,
                        )
                    }),
            )
            .into_any_element()
    }

    fn render_commit_summary(&mut self, cx: &mut Context<Self>) -> AnyElement {
        let lang = AppState::language(cx);
        let theme = cx.theme();
        let border = theme.border;
        let muted_fg = theme.muted_foreground;

        let mut col = v_flex().gap_1p5().px_3().py_3().w_full();

        if self.detail_loading {
            return col
                .child(div().text_sm().text_color(muted_fg).child(crate::i18n::tr(
                    lang,
                    "正在加载提交详情…",
                    "Loading commit details…",
                )))
                .into_any_element();
        }

        let Some(detail) = self.commit_detail.clone() else {
            let hint = if let Some(oid) = &self.selected_commit {
                match lang {
                    corallum_workspace::AppLanguage::ZhCn => {
                        format!("提交 {} 的详情尚未加载", &oid[..oid.len().min(10)])
                    }
                    corallum_workspace::AppLanguage::EnUs => {
                        format!(
                            "Commit {} details not loaded yet",
                            &oid[..oid.len().min(10)]
                        )
                    }
                }
            } else {
                crate::i18n::tr(
                    lang,
                    "在提交图中选择一个提交以查看详情与 Diff。",
                    "Select a commit in the graph to inspect details and diff.",
                )
                .to_string()
            };
            return col
                .child(div().text_sm().text_color(muted_fg).child(hint))
                .into_any_element();
        };

        col = col.child(
            div()
                .pb_2()
                .border_b_1()
                .border_color(border)
                .text_base()
                .font_weight(FontWeight::BLACK)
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
                    .pt_1()
                    .text_xs()
                    .text_color(muted_fg)
                    .child(body_after_summary.to_string()),
            );
        }
        col = col
            .child(
                div()
                    .pt_1()
                    .child(widgets::info_row("SHA", detail.id.clone(), muted_fg)),
            )
            .child(widgets::info_row(
                crate::i18n::tr(lang, "作者", "Author"),
                format!(
                    "{} <{}>  {}",
                    detail.author_name,
                    detail.author_email,
                    format_timestamp(detail.author_timestamp)
                ),
                muted_fg,
            ))
            .child(widgets::info_row(
                crate::i18n::tr(lang, "提交者", "Committer"),
                format!(
                    "{} <{}>  {}",
                    detail.committer_name,
                    detail.committer_email,
                    format_timestamp(detail.committer_timestamp)
                ),
                muted_fg,
            ))
            .child(widgets::info_row(
                crate::i18n::tr(lang, "父提交", "Parents"),
                if detail.parent_ids.is_empty() {
                    crate::i18n::tr(lang, "(根提交)", "(root commit)").to_string()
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

        col = col.child(div().pt_1().child(self.render_commit_files_list(cx)));
        col.into_any_element()
    }

    fn render_commit_files_list(&mut self, cx: &mut Context<Self>) -> AnyElement {
        let lang = AppState::language(cx);
        let theme = cx.theme();
        let border = theme.border;
        let muted = theme.muted;
        let muted_fg = theme.muted_foreground;
        let primary = theme.primary;
        let success = theme.success;
        let warning = theme.warning;
        let mono = theme.mono_font_family.clone();

        let mut col = v_flex().gap_0().px_3().py_2().w_full();
        let Some(detail) = self.commit_detail.clone() else {
            return col
                .child(div().text_xs().text_color(muted_fg).child(crate::i18n::tr(
                    lang,
                    "未选择提交",
                    "No commit selected",
                )))
                .into_any_element();
        };

        col = col.child(div().pb_1p5().border_b_1().border_color(border).child(
            widgets::section_title(
                format!(
                    "{} ({})",
                    crate::i18n::tr(lang, "变更文件", "Changed Files"),
                    self.commit_changes.len()
                ),
                cx.theme().foreground,
            ),
        ));

        if self.commit_changes.is_empty() {
            col = col.child(
                div()
                    .pt_1p5()
                    .text_xs()
                    .text_color(muted_fg)
                    .child(crate::i18n::tr(
                        lang,
                        "(该提交没有相对第一父提交的文件变更)",
                        "(No file changes relative to first parent)",
                    )),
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
            let status_color = match change.status {
                FileDiffStatus::Added => success,
                FileDiffStatus::Deleted | FileDiffStatus::Unmerged => primary,
                FileDiffStatus::Modified | FileDiffStatus::TypeChanged => warning,
                FileDiffStatus::Renamed | FileDiffStatus::Copied => hsla(0.60, 0.72, 0.44, 1.0),
                FileDiffStatus::Unknown => muted_fg,
            };
            let mut row = h_flex()
                .id(ElementId::from(format!(
                    "commit-file:{:?}:{}:{}",
                    self.id, detail.id, change.path
                )))
                .relative()
                .w_full()
                .px_2()
                .py_1p5()
                .rounded_none()
                .gap_2()
                .items_center()
                .border_b_1()
                .border_color(border.opacity(0.45))
                .cursor_pointer()
                .hover(|style| style.bg(muted.opacity(0.6)))
                .on_click(cx.listener(move |this, _, _window, cx| {
                    this.inspector_mode = InspectorMode::Changes;
                    this.load_diff(click_selection.clone(), false, cx);
                    cx.notify();
                }));
            if selected {
                row = row.bg(primary.opacity(0.09)).child(
                    div()
                        .absolute()
                        .left_0()
                        .top_0()
                        .bottom_0()
                        .w(px(2.))
                        .bg(primary),
                );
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
                        .w(px(16.))
                        .h(px(16.))
                        .flex()
                        .items_center()
                        .justify_center()
                        .rounded_none()
                        .border_1()
                        .border_color(status_color)
                        .font_family(mono.clone())
                        .text_xs()
                        .font_weight(FontWeight::BOLD)
                        .text_color(status_color)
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
        let lang = AppState::language(cx);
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
                            crate::i18n::tr(lang, "正在加载 Diff…", "Loading Diff…")
                        } else {
                            crate::i18n::tr(lang, "Diff 预览", "Diff Preview")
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
                    .tooltip("在交互式 Hunk/行级暂存视图与语法高亮预览视图之间切换")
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
                    .label(crate::i18n::tr(lang, "历史", "History"))
                    .tooltip(crate::i18n::tr(
                        lang,
                        "查看当前文件的跨重命名提交历史（git log --follow）",
                        "View file history across renames (git log --follow)",
                    ))
                    .on_click(cx.listener(move |this, _, _window, cx| {
                        this.open_file_history(hist_path.clone(), cx);
                    })),
            )
            .child(
                Button::new(format!("diff-open-blame:{}", self.id))
                    .ghost()
                    .compact()
                    .label("Blame")
                    .tooltip(crate::i18n::tr(
                        lang,
                        "查看当前文件逐行归属提交与作者（git blame）",
                        "View line-by-line blame annotations (git blame)",
                    ))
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
                    .tooltip("使用设置中配置的外部 Diff 工具打开当前文件对比")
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
                .tooltip(crate::i18n::tr(
                    lang,
                    "在 Unified（单列）与 Split（左右双栏）Diff 布局之间切换",
                    "Toggle between Unified and Split diff layouts",
                ))
                .on_click(cx.listener(|this, _, _window, cx| {
                    this.toggle_diff_mode(cx);
                })),
        );
        if meta.is_truncated {
            bar = bar.child(
                Button::new(format!("diff-force-full:{}", self.id))
                    .outline()
                    .compact()
                    .label(crate::i18n::tr(lang, "加载完整 Diff", "Load Full Diff"))
                    .tooltip(crate::i18n::tr(
                        lang,
                        "忽略大小与行数截断保护，强制加载该文件的完整差异",
                        "Bypass truncation guards and load the full diff",
                    ))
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
        let lang = AppState::language(cx);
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
            return centered(
                crate::i18n::tr(lang, "正在加载 Diff…", "Loading Diff…").to_string(),
                muted_fg,
            );
        }
        if let Some(err) = self.diff_error.clone() {
            return centered(
                format!(
                    "{}: {err}",
                    crate::i18n::tr(lang, "加载 Diff 失败", "Failed to load diff")
                ),
                danger,
            );
        }
        let Some(meta) = self.diff_meta.clone() else {
            return centered(
                crate::i18n::tr(lang, "选择文件以查看 Diff", "Select a file to view diff")
                    .to_string(),
                muted_fg,
            );
        };
        let selected_path = self.diff_selection.as_ref().map(|s| match s {
            DiffSelection::Commit { path, .. }
            | DiffSelection::Staged(path)
            | DiffSelection::Unstaged(path)
            | DiffSelection::Untracked(path) => path.as_str(),
        });
        if meta.is_binary && selected_path.is_some_and(corallum_core::tree::is_supported_image) {
            return self.render_image_diff(cx);
        }
        if meta.is_binary {
            return centered(
                crate::i18n::tr(
                    lang,
                    "二进制文件：不支持文本 Diff 预览",
                    "Binary file: text diff preview unavailable",
                )
                .to_string(),
                muted_fg,
            );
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
                            format!(
                                "{}: {err}",
                                crate::i18n::tr(lang, "Diff 渲染解析失败", "Diff parse failed")
                            ),
                            danger,
                        ))
                        .child(widgets::mono_lines(&raw, 500, &mono, fg)),
                )
                .into_any_element();
        }
        if meta.is_empty {
            return centered(
                crate::i18n::tr(
                    lang,
                    "无文本差异（可能是纯重命名、模式变更或空文件）",
                    "No text differences (rename, mode change, or empty file)",
                )
                .to_string(),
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
            return centered(
                crate::i18n::tr(lang, "无可显示的 Diff", "No diff to display").to_string(),
                muted_fg,
            );
        };
        div()
            .size_full()
            .min_h_0()
            .child(Diff::new(&state).header_visible(false).sticky_header(false))
            .into_any_element()
    }
}
