//! Working tree changes view: staged / unstaged / untracked file lists with
//! file-level actions and the commit / amend composer.

use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::input::Textarea;
use gpui_kit::component::scroll::ScrollableElement as _;
use gpui_kit::component::{ActiveTheme as _, h_flex, v_flex};
use gpui_kit::prelude::*;
use gpui_kit::*;

use corallum_core::advanced_ops;
use corallum_core::external_tools;
use corallum_core::ops::{self, DiscardTarget};
use corallum_core::status::{StatusEntry, WorkingTreeStatus};
use corallum_workspace::RefreshScope;

use super::{DiffSelection, RepoView};
use crate::app_state::AppState;
use crate::dialogs;
use crate::i18n;
use crate::widgets;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum ChangeKind {
    Staged,
    Unstaged,
    Untracked,
}

impl ChangeKind {
    fn slug(self) -> &'static str {
        match self {
            ChangeKind::Staged => "staged",
            ChangeKind::Unstaged => "unstaged",
            ChangeKind::Untracked => "untracked",
        }
    }

    fn title(self) -> &'static str {
        match self {
            ChangeKind::Staged => "已暂存 (Staged)",
            ChangeKind::Unstaged => "未暂存 (Unstaged)",
            ChangeKind::Untracked => "未追踪 (Untracked)",
        }
    }
}

impl RepoView {
    pub(super) fn render_changes(&mut self, cx: &mut Context<Self>) -> AnyElement {
        let theme = cx.theme();
        let border = theme.border;
        let muted = theme.muted;
        let muted_fg = theme.muted_foreground;
        let fg = theme.foreground;
        let primary = theme.primary;
        let primary_fg = theme.primary_foreground;
        let danger = theme.danger;

        let status = self.repo.read(cx).status.clone();
        let mono = cx.theme().mono_font_family.clone();

        let mut column = v_flex().gap_3().p_3();

        if !status.conflicted.is_empty() {
            let lang = AppState::language(cx);
            let mut section = v_flex()
                .gap_1()
                .p_2()
                .rounded_lg()
                .border_1()
                .border_color(danger.opacity(0.6))
                .child(widgets::section_title(
                    format!("冲突 (Conflicted) — {}", status.conflicted.len()),
                    danger,
                ));
            for entry in &status.conflicted {
                let p_ours = entry.path.clone();
                let p_theirs = entry.path.clone();
                let p_resolve = entry.path.clone();
                let p_merge = entry.path.clone();
                let entry_for_builtin = entry.clone();
                section = section.child(
                    h_flex()
                        .w_full()
                        .gap_1()
                        .items_center()
                        .flex_wrap()
                        .child(widgets::chip(entry.code(), danger, primary_fg))
                        .child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .truncate()
                                .text_sm()
                                .child(entry.path.clone()),
                        )
                        .child(
                            Button::new(format!("conflict-builtin:{}:{}", self.id, entry.path))
                                .primary()
                                .compact()
                                .label("内置三方解决")
                                .on_click(cx.listener(move |this, _, window, cx| {
                                    this.open_merge_resolver(entry_for_builtin.clone(), window, cx);
                                })),
                        )
                        .child(
                            Button::new(format!("conflict-merge:{}:{}", self.id, entry.path))
                                .outline()
                                .compact()
                                .label(i18n::t(lang, "conflict.external_merge"))
                                .on_click(cx.listener(move |this, _, _window, cx| {
                                    this.launch_merge_for_path(p_merge.clone(), cx);
                                })),
                        )
                        .child(
                            Button::new(format!("conflict-ours:{}:{}", self.id, entry.path))
                                .ghost()
                                .compact()
                                .label(i18n::t(lang, "conflict.ours"))
                                .on_click(cx.listener(move |this, _, _window, cx| {
                                    let p = p_ours.clone();
                                    this.run_simple_op_scoped(
                                        "采纳 Ours",
                                        RefreshScope::STATUS | RefreshScope::OPERATION_STATE,
                                        cx,
                                        move |runner, root| {
                                            advanced_ops::checkout_ours(&runner, &root, &p)
                                                .and_then(|()| {
                                                    advanced_ops::mark_resolved(&runner, &root, &p)
                                                })
                                                .map_err(|err| err.to_string())
                                        },
                                    );
                                })),
                        )
                        .child(
                            Button::new(format!("conflict-theirs:{}:{}", self.id, entry.path))
                                .ghost()
                                .compact()
                                .label(i18n::t(lang, "conflict.theirs"))
                                .on_click(cx.listener(move |this, _, _window, cx| {
                                    let p = p_theirs.clone();
                                    this.run_simple_op_scoped(
                                        "采纳 Theirs",
                                        RefreshScope::STATUS | RefreshScope::OPERATION_STATE,
                                        cx,
                                        move |runner, root| {
                                            advanced_ops::checkout_theirs(&runner, &root, &p)
                                                .and_then(|()| {
                                                    advanced_ops::mark_resolved(&runner, &root, &p)
                                                })
                                                .map_err(|err| err.to_string())
                                        },
                                    );
                                })),
                        )
                        .child(
                            Button::new(format!("conflict-done:{}:{}", self.id, entry.path))
                                .primary()
                                .compact()
                                .label(i18n::t(lang, "conflict.resolved"))
                                .on_click(cx.listener(move |this, _, _window, cx| {
                                    let p = p_resolve.clone();
                                    this.run_simple_op_scoped(
                                        "标记已解决",
                                        RefreshScope::STATUS | RefreshScope::OPERATION_STATE,
                                        cx,
                                        move |runner, root| {
                                            advanced_ops::mark_resolved(&runner, &root, &p)
                                                .map_err(|err| err.to_string())
                                        },
                                    );
                                })),
                        ),
                );
            }
            column = column.child(section);
        }

        column = column.child(self.render_change_section(
            ChangeKind::Staged,
            &status.staged,
            &status,
            mono.clone(),
            border,
            muted,
            muted_fg,
            fg,
            primary,
            danger,
            cx,
        ));
        column = column.child(self.render_change_section(
            ChangeKind::Unstaged,
            &status.unstaged,
            &status,
            mono.clone(),
            border,
            muted,
            muted_fg,
            fg,
            primary,
            danger,
            cx,
        ));
        column = column.child(self.render_change_section(
            ChangeKind::Untracked,
            &status.untracked,
            &status,
            mono.clone(),
            border,
            muted,
            muted_fg,
            fg,
            primary,
            danger,
            cx,
        ));

        let dirty = status.total_changes();
        if dirty == 0 {
            column = column.child(widgets::empty_hint(
                "工作区干净，没有待处理的变更。",
                muted_fg,
            ));
        }

        column = column.child(self.render_commit_composer(cx));

        div()
            .w_full()
            .flex_1()
            .min_h_0()
            .overflow_y_scrollbar()
            .id(ElementId::from(format!("working-tree-scroll:{}", self.id)))
            .child(column)
            .into_any_element()
    }

    #[allow(clippy::too_many_arguments)]
    fn render_change_section(
        &self,
        kind: ChangeKind,
        entries: &[StatusEntry],
        status: &WorkingTreeStatus,
        mono: SharedString,
        border: Hsla,
        muted: Hsla,
        muted_fg: Hsla,
        _fg: Hsla,
        primary: Hsla,
        danger: Hsla,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let unborn = status.branch.is_unborn();
        let mut header = h_flex()
            .w_full()
            .items_center()
            .gap_2()
            .child(widgets::section_title(
                format!("{} — {}", kind.title(), entries.len()),
                muted_fg,
            ))
            .child(div().flex_1());

        match kind {
            ChangeKind::Staged if !entries.is_empty() => {
                header = header.child(
                    Button::new(format!("changes-unstage-all:{}", self.id))
                        .ghost()
                        .compact()
                        .label("全部取消暂存")
                        .on_click(cx.listener(move |this, _, _window, cx| {
                            this.run_simple_op_scoped(
                                "取消暂存全部",
                                RefreshScope::STATUS,
                                cx,
                                move |runner, root| {
                                    ops::unstage_all(&runner, &root, unborn)
                                        .map_err(|err| err.to_string())
                                },
                            );
                        })),
                );
            }
            ChangeKind::Unstaged if !entries.is_empty() => {
                header = header.child(
                    Button::new(format!("changes-stage-all:{}", self.id))
                        .ghost()
                        .compact()
                        .label("全部暂存")
                        .on_click(cx.listener(|this, _, _window, cx| {
                            this.run_simple_op_scoped(
                                "暂存全部",
                                RefreshScope::STATUS,
                                cx,
                                move |runner, root| {
                                    ops::stage_all(&runner, &root).map_err(|err| err.to_string())
                                },
                            );
                        })),
                );
            }
            _ => {}
        }

        let mut section = v_flex()
            .gap_1()
            .p_2()
            .rounded_lg()
            .border_1()
            .border_color(border)
            .child(header);

        if entries.is_empty() {
            section = section.child(div().text_xs().text_color(muted_fg).child("(无)"));
            return section.into_any_element();
        }

        for entry in entries {
            section = section.child(self.render_change_row(
                kind, entry, unborn, &mono, muted, muted_fg, primary, danger, cx,
            ));
        }
        section.into_any_element()
    }

    #[allow(clippy::too_many_arguments)]
    fn render_change_row(
        &self,
        kind: ChangeKind,
        entry: &StatusEntry,
        unborn: bool,
        mono: &SharedString,
        muted: Hsla,
        muted_fg: Hsla,
        primary: Hsla,
        danger: Hsla,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let path = entry.path.clone();
        let selection = match kind {
            ChangeKind::Staged => DiffSelection::Staged(path.clone()),
            ChangeKind::Unstaged => DiffSelection::Unstaged(path.clone()),
            ChangeKind::Untracked => DiffSelection::Untracked(path.clone()),
        };
        let selected = self.diff_selection.as_ref() == Some(&selection);
        let selection_click = selection.clone();

        let mut row = h_flex()
            .id(ElementId::from(format!(
                "change-row:{:?}:{}:{}",
                self.id,
                kind.slug(),
                path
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
                this.load_diff(selection_click.clone(), false, cx);
                cx.notify();
            }));
        if selected {
            row = row.bg(primary.opacity(0.12));
        }

        let code_color = match kind {
            ChangeKind::Staged => primary,
            ChangeKind::Unstaged => danger,
            ChangeKind::Untracked => muted_fg,
        };
        row = row.child(
            div()
                .font_family(mono.clone())
                .text_xs()
                .text_color(code_color)
                .child(entry.code()),
        );

        let mut label = v_flex().flex_1().min_w_0();
        if let Some(orig) = &entry.orig_path {
            label = label.child(
                div()
                    .text_xs()
                    .text_color(muted_fg)
                    .truncate()
                    .child(format!("{orig} →")),
            );
        }
        label = label.child(div().text_sm().truncate().child(path.clone()));
        row = row.child(label);

        match kind {
            ChangeKind::Staged => {
                let p = path.clone();
                row = row.child(
                    Button::new(format!("change-unstage:{:?}:{}", self.id, path))
                        .ghost()
                        .compact()
                        .label("取消暂存")
                        .on_click(cx.listener(move |this, _, _window, cx| {
                            let p = p.clone();
                            this.run_simple_op_scoped(
                                "取消暂存",
                                RefreshScope::STATUS,
                                cx,
                                move |runner, root| {
                                    ops::unstage_files(&runner, &root, &[p], unborn)
                                        .map_err(|err| err.to_string())
                                },
                            );
                        })),
                );
            }
            ChangeKind::Unstaged => {
                let p_stage = path.clone();
                let p_discard = path.clone();
                row = row
                    .child(
                        Button::new(format!("change-stage:{:?}:{}", self.id, path))
                            .ghost()
                            .compact()
                            .label("暂存")
                            .on_click(cx.listener(move |this, _, _window, cx| {
                                let p = p_stage.clone();
                                this.run_simple_op_scoped(
                                    "暂存文件",
                                    RefreshScope::STATUS,
                                    cx,
                                    move |runner, root| {
                                        ops::stage_files(&runner, &root, &[p])
                                            .map_err(|err| err.to_string())
                                    },
                                );
                            })),
                    )
                    .child(
                        Button::new(format!("change-discard:{:?}:{}", self.id, path))
                            .ghost()
                            .compact()
                            .label("丢弃")
                            .on_click(cx.listener(move |_this, _, window, cx| {
                                let entity = cx.entity();
                                let p = p_discard.clone();
                                dialogs::confirm_dialog(
                                    window,
                                    cx,
                                    "丢弃工作区修改",
                                    format!("确定丢弃 `{p}` 的未暂存修改吗？此操作不可撤销。"),
                                    "丢弃",
                                    true,
                                    move |_, _, cx| {
                                        let p = p.clone();
                                        entity.update(cx, |this, cx| {
                                            this.run_simple_op_scoped(
                                                "丢弃修改",
                                                RefreshScope::STATUS,
                                                cx,
                                                move |runner, root| {
                                                    ops::discard_files(
                                                        &runner,
                                                        &root,
                                                        &root,
                                                        &[DiscardTarget {
                                                            path: p,
                                                            untracked: false,
                                                        }],
                                                    )
                                                    .map_err(|err| err.to_string())
                                                },
                                            );
                                        });
                                    },
                                );
                            })),
                    );
            }
            ChangeKind::Untracked => {
                let p_stage = path.clone();
                let p_delete = path.clone();
                row = row
                    .child(
                        Button::new(format!("change-stage:{:?}:{}", self.id, path))
                            .ghost()
                            .compact()
                            .label("暂存")
                            .on_click(cx.listener(move |this, _, _window, cx| {
                                let p = p_stage.clone();
                                this.run_simple_op_scoped(
                                    "暂存文件",
                                    RefreshScope::STATUS,
                                    cx,
                                    move |runner, root| {
                                        ops::stage_files(&runner, &root, &[p])
                                            .map_err(|err| err.to_string())
                                    },
                                );
                            })),
                    )
                    .child(
                        Button::new(format!("change-delete-untracked:{:?}:{}", self.id, path))
                            .ghost()
                            .compact()
                            .label("删除")
                            .on_click(cx.listener(move |_this, _, window, cx| {
                                let entity = cx.entity();
                                let p = p_delete.clone();
                                dialogs::confirm_dialog(
                                    window,
                                    cx,
                                    "删除未追踪文件",
                                    format!("确定删除未追踪文件 `{p}` 吗？文件将从磁盘移除，此操作不可撤销。"),
                                    "删除",
                                    true,
                                    move |_, _, cx| {
                                        let p = p.clone();
                                        entity.update(cx, |this, cx| {
                                            this.run_simple_op_scoped(
                                                "删除未追踪文件",
                                                RefreshScope::STATUS,
                                                cx,
                                                move |runner, root| {
                                                ops::discard_files(
                                                    &runner,
                                                    &root,
                                                    &root,
                                                    &[DiscardTarget {
                                                        path: p,
                                                        untracked: true,
                                                    }],
                                                )
                                                .map_err(|err| err.to_string())
                                            });
                                        });
                                    },
                                );
                            })),
                    );
            }
        }
        row.into_any_element()
    }

    fn render_commit_composer(&mut self, cx: &mut Context<Self>) -> AnyElement {
        let theme = cx.theme();
        let border = theme.border;
        let muted = theme.muted;
        let muted_fg = theme.muted_foreground;
        let fg = theme.foreground;
        let primary = theme.primary;
        let primary_fg = theme.primary_foreground;
        let danger = theme.danger;

        let (staged_count, _unborn) = {
            let repo = self.repo.read(cx);
            (repo.status.staged.len(), repo.status.branch.is_unborn())
        };
        let amend = self.amend_mode;
        let busy = self.busy_label.is_some();
        let committing = self
            .busy_label
            .as_deref()
            .is_some_and(|label| label.starts_with("提交") || label.starts_with("Amend"));

        let amend_btn = if amend {
            Button::new("composer-amend-cancel")
                .outline()
                .label("取消 Amend")
                .on_click(cx.listener(|this, _, window, cx| {
                    this.disable_amend(window, cx);
                }))
        } else {
            Button::new("composer-amend-enable")
                .ghost()
                .label("Amend 上次提交")
                .on_click(cx.listener(|this, _, window, cx| {
                    this.enable_amend(window, cx);
                }))
        };

        let mut composer = v_flex()
            .gap_2()
            .p_3()
            .rounded_lg()
            .border_1()
            .border_color(border)
            .bg(muted.opacity(0.25))
            .child(
                h_flex()
                    .w_full()
                    .items_center()
                    .gap_2()
                    .child(widgets::section_title("提交 (Commit)", fg))
                    .child(div().flex_1())
                    .child(
                        if self.sign_commit {
                            Button::new("composer-sign-toggle").primary()
                        } else {
                            Button::new("composer-sign-toggle").ghost()
                        }
                        .compact()
                        .label(if self.sign_commit {
                            "签名 -S: 开"
                        } else {
                            "签名 -S"
                        })
                        .on_click(cx.listener(|this, _, _window, cx| {
                            this.sign_commit = !this.sign_commit;
                            cx.notify();
                        })),
                    )
                    .child(amend_btn),
            );

        if amend {
            composer = composer.child(
                h_flex()
                    .gap_2()
                    .items_center()
                    .child(widgets::chip("Amend 模式", primary, primary_fg))
                    .child(
                        div()
                            .text_xs()
                            .text_color(muted_fg)
                            .child("将改写最近一次提交（保持其父提交不变）"),
                    ),
            );
        }

        composer = composer.child(Textarea::new(&self.message_input).h(px(88.)));

        let history = self.message_history.clone();
        if !history.is_empty() {
            let mut row = h_flex().w_full().gap_1().items_center().flex_wrap();
            row = row.child(div().text_xs().text_color(muted_fg).child("最近提交信息："));
            for (index, msg) in history.iter().take(4).enumerate() {
                let first_line = msg.lines().next().unwrap_or("").to_string();
                let label: String = first_line.chars().take(26).collect();
                let value = msg.clone();
                row = row.child(
                    Button::new(format!("composer-history:{:?}:{}", self.id, index))
                        .ghost()
                        .compact()
                        .label(label)
                        .on_click(cx.listener(move |this, _, window, cx| {
                            let value = value.clone();
                            this.message_input.update(cx, |state, cx| {
                                state.set_value(value.as_str(), window, cx);
                            });
                            cx.notify();
                        })),
                );
            }
            composer = composer.child(row);
        }

        let commit_label = if amend { "Amend 提交" } else { "提交" };
        let commit_btn = Button::new("composer-commit")
            .primary()
            .label(commit_label)
            .loading(committing)
            .on_click(cx.listener(|this, _, window, cx| {
                this.do_commit(window, cx);
            }));

        let hint = if amend {
            "Amend 模式：可仅修改提交信息，或同时提交暂存的更改。".to_string()
        } else if staged_count == 0 {
            "请先暂存要提交的更改（至少一个已暂存文件）。".to_string()
        } else {
            format!("已暂存 {staged_count} 个文件")
        };

        composer
            .child(
                h_flex()
                    .w_full()
                    .items_center()
                    .gap_2()
                    .child(commit_btn)
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .text_xs()
                            .text_color(if staged_count == 0 && !amend {
                                danger
                            } else {
                                muted_fg
                            })
                            .child(hint),
                    )
                    .child(if self.hook_cancel_token.is_some() {
                        Button::new("composer-hooks-cancel")
                            .outline()
                            .compact()
                            .label("取消 Hook")
                            .on_click(cx.listener(|this, _, _window, cx| {
                                if let Some(tok) = this.hook_cancel_token.take() {
                                    tok.cancel();
                                }
                                this.busy_label = None;
                                this.notice = Some(("已取消提交前 Hook".to_string(), false));
                                cx.notify();
                            }))
                            .into_any_element()
                    } else if busy && !committing {
                        div()
                            .text_xs()
                            .text_color(muted_fg)
                            .child("其他操作进行中…")
                            .into_any_element()
                    } else {
                        div().size_0().into_any_element()
                    }),
            )
            .into_any_element()
    }

    fn enable_amend(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.amend_mode {
            return;
        }
        let Some(head_oid) = self.repo.read(cx).head_oid().map(str::to_string) else {
            self.notice = Some(("仓库尚无提交，无法 Amend".to_string(), true));
            cx.notify();
            return;
        };
        let draft = self.message_input.read(cx).value().to_string();
        self.pre_amend_draft = Some(draft);
        self.amend_mode = true;
        let gix_cache = AppState::gix_cache(cx);
        let (repo_key, root) = {
            let repo = self.repo.read(cx);
            (repo.repo_key.clone(), repo.root.clone())
        };
        cx.spawn_in(window, async move |this, cx| {
            let result = cx
                .background_executor()
                .spawn(async move {
                    let gix = gix_cache
                        .get_or_open(&repo_key, &root)
                        .map_err(|err| err.to_string())?;
                    gix.get_commit(&head_oid).map_err(|err| err.to_string())
                })
                .await;
            let _ = this.update_in(cx, |this, window, cx| {
                match result {
                    Ok(detail) => {
                        let message = detail.message.trim_end().to_string();
                        this.message_input.update(cx, |state, cx| {
                            state.set_value(message.as_str(), window, cx);
                        });
                    }
                    Err(err) => {
                        this.notice = Some((format!("读取上次提交信息失败：{err}"), true));
                    }
                }
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    fn disable_amend(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if !self.amend_mode {
            return;
        }
        self.amend_mode = false;
        let draft = self.pre_amend_draft.take().unwrap_or_default();
        self.message_input.update(cx, |state, cx| {
            state.set_value(draft.as_str(), window, cx);
        });
        cx.notify();
    }

    fn launch_merge_for_path(&mut self, rel_path: String, cx: &mut Context<Self>) {
        let Some((program, args)) = AppState::resolve_merge_tool(cx) else {
            self.notice = Some(("未检测到外部合并工具，请在“设置”中配置。".to_string(), true));
            cx.notify();
            return;
        };
        let runner = AppState::runner(cx);
        let platform = AppState::platform(cx);
        let root = self.repo.read(cx).root.clone();
        self.set_busy(Some("等待外部合并工具退出…"), cx);
        cx.spawn(async move |this, cx| {
            let result = cx
                .background_executor()
                .spawn(async move {
                    external_tools::launch_external_merge(
                        &runner, &*platform, &root, &rel_path, &program, &args,
                    )
                    .map_err(|err| err.to_string())
                })
                .await;
            let _ = this.update(cx, |this, cx| {
                this.busy_label = None;
                match result {
                    Ok(res) if res.conflict_markers_cleared => {
                        this.notice = Some((
                            "外部合并完成（未检测到冲突标记），可点击“标记已解决”。".to_string(),
                            false,
                        ));
                    }
                    Ok(_) => {
                        this.notice = Some((
                            "外部合并工具已退出，但文件中仍检测到冲突标记。".to_string(),
                            true,
                        ));
                    }
                    Err(err) => {
                        this.notice = Some((format!("启动外部合并工具失败：{err}"), true));
                    }
                }
                this.repo.update(cx, |repo, cx| {
                    repo.refresh(RefreshScope::STATUS | RefreshScope::OPERATION_STATE, cx)
                });
                cx.notify();
            });
        })
        .detach();
    }

    pub(super) fn do_commit(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.busy_label.is_some() {
            return;
        }
        let message = self.message_input.read(cx).value().to_string();
        let trimmed = message.trim().to_string();
        if trimmed.is_empty() {
            self.notice = Some(("提交信息不能为空".to_string(), true));
            cx.notify();
            return;
        }
        let amend = self.amend_mode;
        let sign = self.sign_commit;

        // Gather enabled pre-commit hooks from `config.toml`.
        let (hooks, max_concurrency) = {
            let cfg = AppState::get(cx).config.config();
            let enabled: Vec<_> = cfg
                .pre_commit_hooks
                .iter()
                .filter(|h| h.enabled)
                .cloned()
                .collect();
            (enabled, cfg.pre_commit_max_concurrency)
        };

        // Zero enabled hooks → commit immediately with zero modal or extra threads.
        if hooks.is_empty() {
            self.execute_git_commit(trimmed, amend, sign, window, cx);
            return;
        }

        let (root, branch, staged_files) = {
            let repo = self.repo.read(cx);
            (
                repo.root.clone(),
                repo.status.branch.branch.clone().unwrap_or_default(),
                repo.status
                    .staged
                    .iter()
                    .map(|e| e.path.clone())
                    .collect::<Vec<_>>(),
            )
        };
        let ctx = corallum_workspace::pre_commit::PreCommitContext {
            repo_path: root,
            branch,
            message: trimmed.clone(),
            amend,
            sign,
            staged_files,
        };
        let token = corallum_core::cli::CancellationToken::new();
        self.hook_cancel_token = Some(token.clone());
        self.set_busy(
            Some(&format!("正在执行提交前 Hook ({} 个)…", hooks.len())),
            cx,
        );
        self.notice = None;

        let platform = AppState::platform(cx);
        let runner = AppState::runner(cx);
        let token_bg = token.clone();
        cx.spawn_in(window, async move |this, cx| {
            let report = cx
                .background_executor()
                .spawn(async move {
                    corallum_workspace::pre_commit::run_pre_commit_hooks(
                        platform,
                        runner,
                        &hooks,
                        &ctx,
                        max_concurrency,
                        Some(token_bg),
                    )
                })
                .await;
            let _ = this.update_in(cx, |this, window, cx| {
                this.hook_cancel_token = None;
                this.busy_label = None;
                this.progress = None;
                if token.is_cancelled() {
                    this.notice = Some(("已取消提交前 Hook".to_string(), false));
                    cx.notify();
                    return;
                }
                if report.all_passed {
                    // All hooks passed → NO confirmation modal, commit directly!
                    this.execute_git_commit(trimmed, amend, sign, window, cx);
                } else {
                    this.open_pre_commit_failure_dialog(report, trimmed, amend, sign, window, cx);
                    cx.notify();
                }
            });
        })
        .detach();
    }

    pub(super) fn execute_git_commit(
        &mut self,
        trimmed: String,
        amend: bool,
        sign: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.set_busy(
            Some(if amend {
                "Amend 提交中…"
            } else {
                "提交中…"
            }),
            cx,
        );
        self.notice = None;
        let runner = AppState::runner(cx);
        let root = self.repo.read(cx).root.clone();
        let platform = AppState::platform(cx);

        cx.spawn_in(window, async move |this, cx| {
            let message_bg = trimmed.clone();
            let root_bg = root.clone();
            let result = cx
                .background_executor()
                .spawn(async move {
                    let outcome =
                        ops::commit_with_options(&runner, &root_bg, &message_bg, amend, sign);
                    outcome.map(|_oid| ()).map_err(|err| err.to_string())
                })
                .await;
            let _ = this.update_in(cx, |this, window, cx| {
                this.busy_label = None;
                this.progress = None;
                match result {
                    Ok(()) => {
                        this.notice = Some((
                            if amend {
                                "Amend 提交 成功".to_string()
                            } else {
                                "提交 成功".to_string()
                            },
                            false,
                        ));
                        this.message_input.update(cx, |state, cx| {
                            state.set_value("", window, cx);
                        });
                        this.amend_mode = false;
                        this.pre_amend_draft = None;
                        let key = platform.repo_path_key(&root);
                        {
                            let state = cx.global_mut::<AppState>();
                            state.recent.record_commit_message(&key, &trimmed);
                            let _ = state.recent.save();
                        }
                        this.message_history = AppState::get(cx).recent.commit_messages(&key);
                    }
                    Err(err) => {
                        this.notice = Some((format!("提交 失败：{err}"), true));
                    }
                }
                this.repo.update(cx, |repo, cx| {
                    repo.refresh(
                        RefreshScope::STATUS
                            | RefreshScope::REFS
                            | RefreshScope::GRAPH
                            | RefreshScope::OPERATION_STATE,
                        cx,
                    )
                });
                cx.notify();
            });
        })
        .detach();
    }
}
