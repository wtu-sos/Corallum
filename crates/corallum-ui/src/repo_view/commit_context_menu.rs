//! Fork-style right-click context menu for commit graph rows.

use std::path::PathBuf;

use corallum_core::advanced_ops::{self, ResetMode};
use corallum_core::bisect;
use corallum_core::ops;
use corallum_core::patch_io;
use gpui_kit::component::{ActiveTheme as _, h_flex, v_flex};
use gpui_kit::prelude::*;
use gpui_kit::*;

use super::{InspectorMode, RepoView};
use crate::dialogs;

/// Open state of the commit graph right-click context menu.
#[derive(Debug, Clone)]
pub struct CommitContextMenuState {
    pub oid: String,
    pub short_id: String,
    pub summary: String,
    pub is_merge: bool,
    pub position: Point<Pixels>,
}

const MENU_WIDTH: f32 = 220.;
const MENU_EST_HEIGHT: f32 = 430.;

type MenuAction = Box<dyn FnOnce(&mut RepoView, &mut Window, &mut Context<RepoView>)>;

impl RepoView {
    /// Open the Fork-style context menu for a commit row at `position`.
    pub(super) fn open_commit_context_menu(
        &mut self,
        oid: String,
        short_id: String,
        summary: String,
        is_merge: bool,
        position: Point<Pixels>,
        cx: &mut Context<Self>,
    ) {
        self.select_commit(oid.clone(), cx);
        self.commit_menu = Some(CommitContextMenuState {
            oid,
            short_id,
            summary,
            is_merge,
            position,
        });
        cx.notify();
    }

    pub(super) fn close_commit_context_menu(&mut self, cx: &mut Context<Self>) {
        if self.commit_menu.take().is_some() {
            cx.notify();
        }
    }

    pub(super) fn render_commit_context_menu(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let menu = self.commit_menu.clone()?;
        let theme = cx.theme();
        let bg = theme.popover;
        let border = theme.border;
        let fg = theme.foreground;
        let muted = theme.muted;
        let muted_fg = theme.muted_foreground;
        let danger = theme.danger;

        let vp = window.viewport_size();
        // `ev.position` is in window coordinates; convert cleanly relative to RepoView
        // bounds by clamping to viewport with margins.
        let left = menu
            .position
            .x
            .min((vp.width - px(MENU_WIDTH + 12.)).max(px(8.)))
            .max(px(8.));
        let top = menu
            .position
            .y
            .min((vp.height - px(MENU_EST_HEIGHT + 12.)).max(px(8.)))
            .max(px(8.));

        let divider = || div().w_full().h(px(1.)).my_1().bg(border);

        let make_item = |id: &'static str,
                         label: &'static str,
                         is_danger: bool,
                         cx: &mut Context<Self>,
                         on_click: MenuAction| {
            let cell = std::cell::RefCell::new(Some(on_click));
            h_flex()
                .id(ElementId::from(format!("cctx-{id}:{}", self.id)))
                .w_full()
                .px_3()
                .py_1p5()
                .rounded_sm()
                .text_xs()
                .text_color(if is_danger { danger } else { fg })
                .cursor_pointer()
                .hover(|s| s.bg(muted.opacity(0.75)))
                .child(label)
                .on_mouse_down(MouseButton::Left, |_ev, _window, cx| {
                    cx.stop_propagation();
                })
                .on_click(cx.listener(move |this, _, window, cx| {
                    this.commit_menu = None;
                    if let Some(cb) = cell.borrow_mut().take() {
                        cb(this, window, cx);
                    }
                    cx.notify();
                }))
        };

        let lang = crate::app_state::AppState::language(cx);
        let git_dir = self.repo.read(cx).git_dir.clone();
        let oid = menu.oid.clone();
        let short = menu.short_id.clone();
        let summary = menu.summary.clone();
        let is_merge = menu.is_merge;

        let mut panel = v_flex()
            .id(ElementId::from(format!("commit-ctx-panel:{}", self.id)))
            .w(px(MENU_WIDTH))
            .p_1()
            .rounded_md()
            .border_1()
            .border_color(border)
            .bg(bg)
            .shadow_lg()
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .on_mouse_down(MouseButton::Right, |_, _, cx| cx.stop_propagation())
            .child(
                div()
                    .px_3()
                    .py_1()
                    .text_xs()
                    .font_family(theme.mono_font_family.clone())
                    .text_color(muted_fg)
                    .child(format!(
                        "{} {}",
                        crate::i18n::tr(lang, "提交", "Commit"),
                        short
                    )),
            )
            .child(divider())
            .child(make_item(
                "checkout",
                crate::i18n::tr(lang, "签出此提交 (Checkout)", "Checkout Commit"),
                false,
                cx,
                {
                    let oid = oid.clone();
                    Box::new(move |this, _w, cx| {
                        this.run_simple_op("签出提交", cx, move |runner, root| {
                            ops::checkout_branch(&runner, &root, &oid).map_err(|e| e.to_string())
                        });
                    })
                },
            ))
            .child(make_item(
                "branch",
                crate::i18n::tr(lang, "创建分支…", "Create Branch…"),
                false,
                cx,
                {
                    let oid = oid.clone();
                let short = short.clone();
                Box::new(move |_this, window, cx| {
                    let entity = cx.entity();
                    dialogs::prompt_input_dialog(
                        window,
                        cx,
                        "从提交创建分支",
                        format!("基于提交 {short} 创建新分支。"),
                        "分支名，例如 feature/from-commit",
                        None,
                        "创建",
                        false,
                        move |name, _w, cx| {
                            if name.is_empty() {
                                return;
                            }
                            let oid = oid.clone();
                            entity.update(cx, |this, cx| {
                                this.run_simple_op("新建分支", cx, move |runner, root| {
                                    ops::create_branch(&runner, &root, &name, Some(&oid))
                                        .map_err(|e| e.to_string())
                                });
                            });
                        },
                    );
                })
            }))
            .child(make_item("tag", "创建标签…", false, cx, {
                let oid = oid.clone();
                let short = short.clone();
                Box::new(move |_this, window, cx| {
                    let entity = cx.entity();
                    dialogs::prompt_input_dialog(
                        window,
                        cx,
                        "从提交创建标签",
                        format!("在提交 {short} 上创建轻量标签。"),
                        "标签名，例如 v1.0.0",
                        None,
                        "创建",
                        false,
                        move |name, _w, cx| {
                            if name.is_empty() {
                                return;
                            }
                            let oid = oid.clone();
                            entity.update(cx, |this, cx| {
                                this.run_simple_op("新建标签", cx, move |runner, root| {
                                    ops::create_tag(&runner, &root, &name, Some(&oid), None)
                                        .map_err(|e| e.to_string())
                                });
                            });
                        },
                    );
                })
            }))
            .child(divider())
            .child(make_item("cherry-pick", "Cherry-pick", false, cx, {
                let oid = oid.clone();
                let gd = git_dir.clone();
                Box::new(move |this, _w, cx| {
                    this.run_simple_op("Cherry-pick", cx, move |runner, root| {
                        advanced_ops::cherry_pick(&runner, &root, &gd, &oid)
                            .map(|_| ())
                            .map_err(|e| e.to_string())
                    });
                })
            }))
            .child(make_item("revert", "Revert", false, cx, {
                let oid = oid.clone();
                let gd = git_dir.clone();
                Box::new(move |this, _w, cx| {
                    let mainline = is_merge.then_some(1);
                    this.run_simple_op("Revert", cx, move |runner, root| {
                        advanced_ops::revert(&runner, &root, &gd, &oid, mainline)
                            .map(|_| ())
                            .map_err(|e| e.to_string())
                    });
                })
            }))
            .child(make_item(
                "irb",
                crate::i18n::tr(lang, "交互式 Rebase 到此提交", "Interactive Rebase Here"),
                false,
                cx,
                {
                    let oid = oid.clone();
                    Box::new(move |this, window, cx| {
                        this.begin_interactive_rebase(oid, window, cx);
                    })
                },
            ))
            .child(make_item(
                "fixup",
                crate::i18n::tr(lang, "创建 Fixup 提交 (fixup!)", "Create Fixup Commit (fixup!)"),
                false,
                cx,
                {
                    let oid = oid.clone();
                let short = short.clone();
                Box::new(move |this, _w, cx| {
                    let sign = this.sign_commit;
                    let undo = this.repo.read(cx).head_oid().map(|prev| {
                        crate::repo_entity::UndoAction::RestoreHead {
                            prev_oid: prev.to_string(),
                            hard: false,
                            label: format!("Fixup 提交 ({short})"),
                        }
                    });
                    this.run_simple_op_with_undo(
                        &format!("Fixup 提交 ({short})"),
                        undo,
                        cx,
                        move |runner, root| {
                            ops::commit_fixup(&runner, &root, &oid, sign)
                                .map(|_| ())
                                .map_err(|e| e.to_string())
                        },
                    );
                })
            }))
            .child(make_item(
                "fixup-autosquash",
                crate::i18n::tr(lang, "Fixup 并 Autosquash…", "Fixup & Autosquash…"),
                false,
                cx,
                {
                    let oid = oid.clone();
                    let short = short.clone();
                    Box::new(move |_this, window, cx| {
                        let entity = cx.entity();
                        dialogs::confirm_dialog(
                            window,
                            cx,
                            format!("Fixup 并 Autosquash 到 {short}"),
                            "将暂存区改动创建为 fixup! 提交，并立即执行非交互式 rebase -i --autosquash 合并进目标提交。仅建议用于尚未推送的本地提交。",
                            "执行",
                            false,
                            move |_, _, cx| {
                                let oid = oid.clone();
                                let short = short.clone();
                                entity.update(cx, |this, cx| {
                                    let sign = this.sign_commit;
                                    let git_dir = this.repo.read(cx).git_dir.clone();
                                    let undo = this.repo.read(cx).head_oid().map(|prev| {
                                        crate::repo_entity::UndoAction::RestoreHead {
                                            prev_oid: prev.to_string(),
                                            hard: true,
                                            label: format!("Fixup 并 Autosquash ({short})"),
                                        }
                                    });
                                    this.run_simple_op_with_undo(
                                        &format!("Fixup 并 Autosquash ({short})"),
                                        undo,
                                        cx,
                                        move |runner, root| {
                                            ops::commit_fixup(&runner, &root, &oid, sign)
                                                .map_err(|e| e.to_string())?;
                                            let outcome = advanced_ops::rebase_autosquash(
                                                &runner, &root, &git_dir, &oid,
                                            )
                                            .map_err(|e| e.to_string())?;
                                            if !outcome.completed {
                                                return Err(
                                                    "Autosquash 遇到冲突，请在上方操作横幅中继续解决"
                                                        .to_string(),
                                                );
                                            }
                                            Ok(())
                                        },
                                    );
                                });
                            },
                        );
                    })
                },
            ))
            .child(make_item(
                "autosquash",
                crate::i18n::tr(lang, "Autosquash 至此提交…", "Autosquash to Here…"),
                false,
                cx,
                {
                    let oid = oid.clone();
                    let short = short.clone();
                    Box::new(move |_this, window, cx| {
                        let entity = cx.entity();
                        dialogs::confirm_dialog(
                            window,
                            cx,
                            format!("Autosquash 至 {short}"),
                            "将执行非交互式 git rebase -i --autosquash --autostash，自动折叠所有 fixup! / squash! 提交。仅建议用于尚未推送的本地提交。",
                            "执行 Autosquash",
                            false,
                            move |_, _, cx| {
                                let oid = oid.clone();
                                let short = short.clone();
                                entity.update(cx, |this, cx| {
                                    let git_dir = this.repo.read(cx).git_dir.clone();
                                    let undo = this.repo.read(cx).head_oid().map(|prev| {
                                        crate::repo_entity::UndoAction::RestoreHead {
                                            prev_oid: prev.to_string(),
                                            hard: true,
                                            label: format!("Autosquash ({short})"),
                                        }
                                    });
                                    this.run_simple_op_with_undo(
                                        &format!("Autosquash ({short})"),
                                        undo,
                                        cx,
                                        move |runner, root| {
                                            let outcome = advanced_ops::rebase_autosquash(
                                                &runner, &root, &git_dir, &oid,
                                            )
                                            .map_err(|e| e.to_string())?;
                                            if !outcome.completed {
                                                return Err(
                                                    "Autosquash 遇到冲突，请在上方操作横幅中继续解决"
                                                        .to_string(),
                                                );
                                            }
                                            Ok(())
                                        },
                                    );
                                });
                            },
                        );
                    })
                },
            ))
            .child(make_item(
                "bisect",
                "Bisect 标记起点 (Good)",
                false,
                cx,
                {
                    let oid = oid.clone();
                    Box::new(move |this, _w, cx| {
                        this.run_simple_op("启动 Bisect", cx, move |runner, root| {
                            bisect::bisect_start(&runner, &root, "HEAD", &oid)
                                .map(|_| ())
                                .map_err(|e| e.to_string())
                        });
                    })
                },
            ))
            .child(divider())
            .child(make_item("reset-soft", "Reset Soft", false, cx, {
                let oid = oid.clone();
                let short = short.clone();
                Box::new(move |this, _w, cx| {
                    let undo = this.repo.read(cx).head_oid().map(|prev| {
                        crate::repo_entity::UndoAction::RestoreHead {
                            prev_oid: prev.to_string(),
                            hard: false,
                            label: format!("Reset Soft ({short})"),
                        }
                    });
                    this.run_simple_op_with_undo("Reset Soft", undo, cx, move |runner, root| {
                        advanced_ops::reset(&runner, &root, &oid, ResetMode::Soft)
                            .map_err(|e| e.to_string())
                    });
                })
            }))
            .child(make_item("reset-mixed", "Reset Mixed", false, cx, {
                let oid = oid.clone();
                let short = short.clone();
                Box::new(move |this, _w, cx| {
                    let undo = this.repo.read(cx).head_oid().map(|prev| {
                        crate::repo_entity::UndoAction::RestoreHead {
                            prev_oid: prev.to_string(),
                            hard: true,
                            label: format!("Reset Mixed ({short})"),
                        }
                    });
                    this.run_simple_op_with_undo("Reset Mixed", undo, cx, move |runner, root| {
                        advanced_ops::reset(&runner, &root, &oid, ResetMode::Mixed)
                            .map_err(|e| e.to_string())
                    });
                })
            }))
            .child(make_item("reset-hard", "Reset Hard…", true, cx, {
                let oid = oid.clone();
                let short = short.clone();
                Box::new(move |_this, window, cx| {
                    let entity = cx.entity();
                    dialogs::confirm_dialog(
                        window,
                        cx,
                        format!("Hard Reset 到 {short}"),
                        "警告：Hard Reset 将丢弃所有未提交的追踪文件修改！确定继续吗？",
                        "确定 Reset --hard",
                        true,
                        move |_, _, cx| {
                            let oid = oid.clone();
                            let short = short.clone();
                            entity.update(cx, |this, cx| {
                                let undo = this.repo.read(cx).head_oid().map(|prev| {
                                    crate::repo_entity::UndoAction::RestoreHead {
                                        prev_oid: prev.to_string(),
                                        hard: true,
                                        label: format!("Reset Hard ({short})"),
                                    }
                                });
                                this.run_simple_op_with_undo(
                                    "Reset Hard",
                                    undo,
                                    cx,
                                    move |runner, root| {
                                        advanced_ops::reset(&runner, &root, &oid, ResetMode::Hard)
                                            .map_err(|e| e.to_string())
                                    },
                                );
                            });
                        },
                    );
                })
            }))
            .child(divider())
            .child(make_item(
                "patch",
                "生成补丁 (format-patch)…",
                false,
                cx,
                {
                    let oid = oid.clone();
                    Box::new(move |_this, window, cx| {
                        let entity = cx.entity();
                        dialogs::prompt_input_dialog(
                            window,
                            cx,
                            "导出补丁 (format-patch)",
                            "输入补丁输出目录路径：",
                            r"例如：D:\temp\patches",
                            None,
                            "导出",
                            false,
                            move |dir, _w, cx| {
                                if dir.is_empty() {
                                    return;
                                }
                                let out = PathBuf::from(dir);
                                let oid = oid.clone();
                                entity.update(cx, |this, cx| {
                                    this.run_simple_op("导出补丁", cx, move |runner, root| {
                                        patch_io::format_patch(&runner, &root, &oid, &out)
                                            .map(|_| ())
                                            .map_err(|e| e.to_string())
                                    });
                                });
                            },
                        );
                    })
                },
            ))
            .child(divider())
            .child(make_item(
                "view-changes",
                crate::i18n::tr(lang, "查看变更 (Changes)", "Inspect Changes"),
                false,
                cx,
                {
                    Box::new(move |this, _w, cx| {
                        this.inspector_mode = InspectorMode::Changes;
                        cx.notify();
                    })
                },
            ))
            .child(make_item(
                "view-tree",
                crate::i18n::tr(lang, "浏览文件树 (File Tree)", "Browse File Tree"),
                false,
                cx,
                {
                    let oid = oid.clone();
                    Box::new(move |this, _w, cx| {
                        this.load_tree_dir(oid, String::new(), cx);
                    })
                },
            ))
            .child(divider())
            .child(make_item(
                "copy-sha",
                crate::i18n::tr(lang, "复制 SHA", "Copy SHA"),
                false,
                cx,
                {
                    let oid = oid.clone();
                    Box::new(move |this, _w, cx| {
                        cx.write_to_clipboard(ClipboardItem::new_string(oid.clone()));
                        this.notice = Some((
                            format!(
                                "{}: {}",
                                crate::i18n::tr(lang, "已复制 SHA", "Copied SHA"),
                                &oid[..oid.len().min(10)]
                            ),
                            false,
                        ));
                    })
                },
            ))
            .child(make_item(
                "copy-summary",
                crate::i18n::tr(lang, "复制提交标题", "Copy Summary"),
                false,
                cx,
                {
                    Box::new(move |this, _w, cx| {
                        cx.write_to_clipboard(ClipboardItem::new_string(summary));
                        this.notice = Some((
                            crate::i18n::tr(lang, "已复制提交标题", "Copied summary").to_string(),
                            false,
                        ));
                    })
                },
            ));

        if let Some(hosting) = self
            .repo
            .read(cx)
            .remotes
            .iter()
            .find(|r| r.name == "origin")
            .or_else(|| self.repo.read(cx).remotes.first())
            .and_then(|r| {
                corallum_core::HostingRemote::parse(&r.fetch_url)
                    .or_else(|| corallum_core::HostingRemote::parse(&r.push_url))
            })
        {
            let url = hosting.commit_url(&oid);
            panel = panel.child(make_item(
                "open-in-browser",
                crate::i18n::tr(lang, "在浏览器打开此提交", "Open Commit in Browser"),
                false,
                cx,
                Box::new(move |_this, _w, cx| {
                    cx.open_url(&url);
                }),
            ));
        }

        let commit_plugins = crate::plugin_bridge::mounted_commands(
            cx,
            corallum_plugin::PluginMountPoint::CommitMenu,
        );
        if !commit_plugins.is_empty() {
            panel = panel.child(divider());
            for cmd in commit_plugins {
                let pid = cmd.plugin_id.clone();
                let cid = cmd.command_id.clone();
                let oid_p = oid.clone();
                let item_id = format!("commit-ctx-plug-{}-{pid}-{cid}", self.id);
                let title = cmd.title.clone();
                panel = panel.child(
                    h_flex()
                        .id(ElementId::from(item_id))
                        .w_full()
                        .px_3()
                        .py_1()
                        .rounded_sm()
                        .items_center()
                        .cursor_pointer()
                        .text_xs()
                        .text_color(fg)
                        .hover(move |s| s.bg(muted.opacity(0.85)))
                        .on_click(cx.listener(move |this, _, window, cx| {
                            this.close_commit_context_menu(cx);
                            crate::plugin_bridge::invoke_from_repo_view(
                                cx.entity(),
                                pid.clone(),
                                cid.clone(),
                                None,
                                Some(oid_p.clone()),
                                None,
                                window,
                                cx,
                            );
                        }))
                        .child(title),
                );
            }
        }

        // `deferred` + `anchored` places the floating menu directly in window
        // coordinates (so header height and sidebar width never offset it).
        Some(
            deferred(
                div()
                    .id(ElementId::from(format!("commit-ctx-backdrop:{}", self.id)))
                    .absolute()
                    .inset_0()
                    .on_mouse_down(
                        MouseButton::Left,
                        cx.listener(|this, _, _w, cx| {
                            this.close_commit_context_menu(cx);
                        }),
                    )
                    .on_mouse_down(
                        MouseButton::Right,
                        cx.listener(|this, _, _w, cx| {
                            this.close_commit_context_menu(cx);
                        }),
                    )
                    .child(
                        anchored()
                            .position(point(left, top))
                            .snap_to_window_with_margin(px(8.))
                            .child(panel),
                    ),
            )
            .with_priority(1)
            .into_any_element(),
        )
    }
}
