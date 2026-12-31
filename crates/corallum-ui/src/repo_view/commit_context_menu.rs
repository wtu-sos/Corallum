//! Fork-style right-click context menu for commit graph rows.
//!
//! Executable commands are grouped at the top; commands that cannot run in the
//! current repository state are visually separated at the bottom in light gray.
//! Both executable and unavailable items show a functional description card
//! after hovering for 10 seconds.

use std::path::PathBuf;
use std::time::Duration;

use corallum_core::advanced_ops::{self, ResetMode};
use corallum_core::bisect;
use corallum_core::operation_state::RepoOperationState;
use corallum_core::ops;
use corallum_core::patch_io;
use gpui_kit::component::{ActiveTheme as _, h_flex, v_flex};
use gpui_kit::prelude::*;
use gpui_kit::*;

use super::{InspectorMode, RepoView};
use crate::dialogs;
use crate::i18n;

/// Open state of the commit graph right-click context menu.
#[derive(Debug, Clone)]
pub struct CommitContextMenuState {
    pub oid: String,
    pub short_id: String,
    pub summary: String,
    pub is_merge: bool,
    pub position: Point<Pixels>,
    pub hovered_item_id: Option<String>,
    pub hover_seq: u64,
    pub shown_tooltip: Option<(String, String)>,
}

const MENU_WIDTH: f32 = 236.;
const TOOLTIP_WIDTH: f32 = 260.;
const MENU_EST_HEIGHT: f32 = 460.;
const HOVER_TOOLTIP_DELAY: Duration = Duration::from_secs(10);

type MenuAction = Box<dyn FnOnce(&mut RepoView, &mut Window, &mut Context<RepoView>)>;

/// Repository state snapshot used to determine whether commit menu commands
/// are currently executable.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct CommitMenuAvailabilityCtx {
    has_staged: bool,
    has_unstaged: bool,
    is_head: bool,
    has_operation: bool,
    is_bisecting: bool,
    has_fixup_commits: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct CommitMenuDisabledReasons {
    checkout: Option<&'static str>,
    cherry_pick: Option<&'static str>,
    revert: Option<&'static str>,
    irb: Option<&'static str>,
    fixup: Option<&'static str>,
    fixup_autosquash: Option<&'static str>,
    autosquash: Option<&'static str>,
    bisect: Option<&'static str>,
    reset_soft: Option<&'static str>,
    reset_mixed: Option<&'static str>,
    reset_hard: Option<&'static str>,
}

fn compute_menu_disabled_reasons(
    ctx: CommitMenuAvailabilityCtx,
    lang: corallum_workspace::AppLanguage,
) -> CommitMenuDisabledReasons {
    let op_reason = ctx.has_operation.then_some(i18n::tr(
        lang,
        "当前有进行中的操作（Merge/Rebase 等），请先完成或中止",
        "An operation is in progress; finish or abort it first",
    ));
    let no_staged_reason = (!ctx.has_staged).then_some(i18n::tr(
        lang,
        "暂存区为空，请先暂存文件",
        "Staging area is empty; stage files first",
    ));
    let is_head_reason = ctx.is_head.then_some(i18n::tr(
        lang,
        "目标已经是当前 HEAD 提交",
        "Target is already the current HEAD commit",
    ));
    let no_fixup_reason = (!ctx.has_fixup_commits).then_some(i18n::tr(
        lang,
        "当前提交列表中没有 fixup! / squash! 提交",
        "No fixup! or squash! commits found in the current list",
    ));
    let bisect_reason = if ctx.is_bisecting {
        Some(i18n::tr(
            lang,
            "当前已在 Bisect 过程中",
            "A bisect session is already active",
        ))
    } else if ctx.has_operation {
        op_reason
    } else if ctx.is_head {
        Some(i18n::tr(
            lang,
            "目标是 HEAD，请选择更早的提交作为 Good 起点",
            "Target is HEAD; pick an earlier commit as Good",
        ))
    } else {
        None
    };
    let reset_hard_reason = if ctx.has_operation {
        op_reason
    } else if ctx.is_head && !ctx.has_staged && !ctx.has_unstaged {
        Some(i18n::tr(
            lang,
            "当前已在该提交且工作区无未提交修改",
            "Already at this commit with a clean working tree",
        ))
    } else {
        None
    };

    CommitMenuDisabledReasons {
        checkout: op_reason,
        cherry_pick: op_reason,
        revert: op_reason,
        irb: op_reason.or(is_head_reason),
        fixup: op_reason.or(no_staged_reason),
        fixup_autosquash: op_reason.or(no_staged_reason),
        autosquash: op_reason.or(no_fixup_reason),
        bisect: bisect_reason,
        reset_soft: op_reason.or(is_head_reason),
        reset_mixed: op_reason.or(is_head_reason),
        reset_hard: reset_hard_reason,
    }
}

struct MenuEntrySpec {
    group: usize,
    id: String,
    label: String,
    description: String,
    disabled_reason: Option<&'static str>,
    is_danger: bool,
    on_click: MenuAction,
}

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
            hovered_item_id: None,
            hover_seq: 0,
            shown_tooltip: None,
        });
        cx.notify();
    }

    pub(super) fn close_commit_context_menu(&mut self, cx: &mut Context<Self>) {
        if self.commit_menu.take().is_some() {
            cx.notify();
        }
    }

    fn schedule_menu_tooltip(
        &mut self,
        item_id: String,
        description: String,
        cx: &mut Context<Self>,
    ) {
        let Some(menu) = &mut self.commit_menu else {
            return;
        };
        menu.hover_seq = menu.hover_seq.wrapping_add(1);
        let seq = menu.hover_seq;
        menu.hovered_item_id = Some(item_id.clone());
        menu.shown_tooltip = None;
        cx.notify();

        cx.spawn(async move |this, cx| {
            cx.background_executor().timer(HOVER_TOOLTIP_DELAY).await;
            let _ = this.update(cx, |this, cx| {
                let Some(menu) = &mut this.commit_menu else {
                    return;
                };
                if menu.hover_seq == seq && menu.hovered_item_id.as_deref() == Some(&item_id) {
                    menu.shown_tooltip = Some((item_id, description));
                    cx.notify();
                }
            });
        })
        .detach();
    }

    fn clear_menu_tooltip(&mut self, item_id: &str, cx: &mut Context<Self>) {
        let Some(menu) = &mut self.commit_menu else {
            return;
        };
        if menu.hovered_item_id.as_deref() == Some(item_id) {
            menu.hover_seq = menu.hover_seq.wrapping_add(1);
            menu.hovered_item_id = None;
            menu.shown_tooltip = None;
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
        let disabled_fg = muted_fg.opacity(0.45);

        let vp = window.viewport_size();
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
        let tooltip_on_left = left + px(MENU_WIDTH + TOOLTIP_WIDTH + 20.) > vp.width;

        let divider = || div().w_full().h(px(1.)).my_1().bg(border);

        let lang = crate::app_state::AppState::language(cx);
        let (git_dir, avail_ctx, hosting_url) = {
            let repo = self.repo.read(cx);
            let ctx = CommitMenuAvailabilityCtx {
                has_staged: !repo.status.staged.is_empty(),
                has_unstaged: !repo.status.unstaged.is_empty(),
                is_head: repo.head_oid().is_some_and(|h| h == menu.oid),
                has_operation: repo.operation.is_some(),
                is_bisecting: repo
                    .operation
                    .as_ref()
                    .is_some_and(|op| op.state == RepoOperationState::Bisecting),
                has_fixup_commits: repo
                    .commits
                    .iter()
                    .any(|c| c.summary.starts_with("fixup! ") || c.summary.starts_with("squash! ")),
            };
            let hosting = repo
                .remotes
                .iter()
                .find(|r| r.name == "origin")
                .or_else(|| repo.remotes.first())
                .and_then(|r| {
                    corallum_core::HostingRemote::parse(&r.fetch_url)
                        .or_else(|| corallum_core::HostingRemote::parse(&r.push_url))
                })
                .map(|h| h.commit_url(&menu.oid));
            (repo.git_dir.clone(), ctx, hosting)
        };
        let reasons = compute_menu_disabled_reasons(avail_ctx, lang);

        let oid = menu.oid.clone();
        let short = menu.short_id.clone();
        let summary = menu.summary.clone();
        let is_merge = menu.is_merge;

        let mut entries = vec![
            MenuEntrySpec {
                group: 0,
                id: "checkout".to_string(),
                label: i18n::tr(lang, "签出此提交 (Checkout)", "Checkout Commit").to_string(),
                description: i18n::tr(
                    lang,
                    "将 HEAD 切换到该提交（进入分离头指针 Detached HEAD 状态），用于临时查看或测试该版本代码。",
                    "Switch HEAD to this commit (detached HEAD) to inspect or test this snapshot.",
                )
                .to_string(),
                disabled_reason: reasons.checkout,
                is_danger: false,
                on_click: {
                    let oid = oid.clone();
                    Box::new(move |this, _w, cx| {
                        this.run_simple_op("签出提交", cx, move |runner, root| {
                            ops::checkout_branch(&runner, &root, &oid).map_err(|e| e.to_string())
                        });
                    })
                },
            },
            MenuEntrySpec {
                group: 0,
                id: "branch".to_string(),
                label: i18n::tr(lang, "创建分支…", "Create Branch…").to_string(),
                description: i18n::tr(
                    lang,
                    "以该提交为起点创建一个新的本地分支（不会自动切换当前分支）。",
                    "Create a new local branch pointing at this commit.",
                )
                .to_string(),
                disabled_reason: None,
                is_danger: false,
                on_click: {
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
                },
            },
            MenuEntrySpec {
                group: 0,
                id: "tag".to_string(),
                label: i18n::tr(lang, "创建标签…", "Create Tag…").to_string(),
                description: i18n::tr(
                    lang,
                    "在该提交上创建轻量标签（Tag），用于标记版本号或关键里程碑。",
                    "Create a lightweight tag pointing at this commit.",
                )
                .to_string(),
                disabled_reason: None,
                is_danger: false,
                on_click: {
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
                },
            },
            MenuEntrySpec {
                group: 1,
                id: "cherry-pick".to_string(),
                label: "Cherry-pick".to_string(),
                description: i18n::tr(
                    lang,
                    "将该提交的改动单独复制并应用到当前分支顶部（生成一个新的提交）。",
                    "Apply the changes introduced by this commit onto the current branch as a new commit.",
                )
                .to_string(),
                disabled_reason: reasons.cherry_pick,
                is_danger: false,
                on_click: {
                    let oid = oid.clone();
                    let gd = git_dir.clone();
                    Box::new(move |this, _w, cx| {
                        this.run_simple_op("Cherry-pick", cx, move |runner, root| {
                            advanced_ops::cherry_pick(&runner, &root, &gd, &oid)
                                .map(|_| ())
                                .map_err(|e| e.to_string())
                        });
                    })
                },
            },
            MenuEntrySpec {
                group: 1,
                id: "revert".to_string(),
                label: "Revert".to_string(),
                description: i18n::tr(
                    lang,
                    "创建一个反向抵消该提交改动的新提交，不改写已有历史，适合用于已推送分支。",
                    "Create a new commit that undoes the changes of this commit without rewriting history.",
                )
                .to_string(),
                disabled_reason: reasons.revert,
                is_danger: false,
                on_click: {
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
                },
            },
            MenuEntrySpec {
                group: 1,
                id: "irb".to_string(),
                label: i18n::tr(lang, "交互式 Rebase 到此提交", "Interactive Rebase Here")
                    .to_string(),
                description: i18n::tr(
                    lang,
                    "打开可视化交互式 Rebase，自由重排、合并（squash/fixup）、编辑或丢弃该提交之后的本地提交。",
                    "Open visual interactive rebase to reorder, squash, edit, or drop commits after this one.",
                )
                .to_string(),
                disabled_reason: reasons.irb,
                is_danger: false,
                on_click: {
                    let oid = oid.clone();
                    Box::new(move |this, window, cx| {
                        this.begin_interactive_rebase(oid, window, cx);
                    })
                },
            },
            MenuEntrySpec {
                group: 1,
                id: "fixup".to_string(),
                label: i18n::tr(lang, "创建 Fixup 提交 (fixup!)", "Create Fixup Commit (fixup!)")
                    .to_string(),
                description: i18n::tr(
                    lang,
                    "将当前已暂存的改动提交为一个 fixup! 标记提交，便于后续通过 Autosquash 自动合并进目标提交。",
                    "Commit staged changes as a fixup! commit targeting this commit for later autosquash.",
                )
                .to_string(),
                disabled_reason: reasons.fixup,
                is_danger: false,
                on_click: {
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
                },
            },
            MenuEntrySpec {
                group: 1,
                id: "fixup-autosquash".to_string(),
                label: i18n::tr(lang, "Fixup 并 Autosquash…", "Fixup & Autosquash…").to_string(),
                description: i18n::tr(
                    lang,
                    "将暂存区改动创建为 fixup! 提交，并立即执行 autosquash rebase 折叠进目标提交（会改写历史，仅建议用于未推送提交）。",
                    "Create a fixup! commit from staged changes and immediately autosquash it into this commit (rewrites history).",
                )
                .to_string(),
                disabled_reason: reasons.fixup_autosquash,
                is_danger: false,
                on_click: {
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
            },
            MenuEntrySpec {
                group: 1,
                id: "autosquash".to_string(),
                label: i18n::tr(lang, "Autosquash 至此提交…", "Autosquash to Here…").to_string(),
                description: i18n::tr(
                    lang,
                    "执行 git rebase -i --autosquash --autostash，把该提交之后所有 fixup! / squash! 提交自动合并进各自目标提交（会改写历史）。",
                    "Run non-interactive autosquash rebase to fold all fixup!/squash! commits after this commit.",
                )
                .to_string(),
                disabled_reason: reasons.autosquash,
                is_danger: false,
                on_click: {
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
            },
            MenuEntrySpec {
                group: 1,
                id: "bisect".to_string(),
                label: i18n::tr(lang, "Bisect 标记起点 (Good)", "Start Bisect (Good)")
                    .to_string(),
                description: i18n::tr(
                    lang,
                    "以当前 HEAD 为 Bad、该提交为 Good 启动二分查找（git bisect），快速定位引入 Bug 的提交。",
                    "Start git bisect with HEAD as bad and this commit as good to locate a regression.",
                )
                .to_string(),
                disabled_reason: reasons.bisect,
                is_danger: false,
                on_click: {
                    let oid = oid.clone();
                    Box::new(move |this, _w, cx| {
                        this.run_simple_op("启动 Bisect", cx, move |runner, root| {
                            bisect::bisect_start(&runner, &root, "HEAD", &oid)
                                .map(|_| ())
                                .map_err(|e| e.to_string())
                        });
                    })
                },
            },
            MenuEntrySpec {
                group: 2,
                id: "reset-soft".to_string(),
                label: "Reset Soft".to_string(),
                description: i18n::tr(
                    lang,
                    "将当前分支指针移动到该提交，但保留之后所有改动在暂存区（Staged）中。",
                    "Move current branch pointer to this commit while keeping changes staged.",
                )
                .to_string(),
                disabled_reason: reasons.reset_soft,
                is_danger: false,
                on_click: {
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
                },
            },
            MenuEntrySpec {
                group: 2,
                id: "reset-mixed".to_string(),
                label: "Reset Mixed".to_string(),
                description: i18n::tr(
                    lang,
                    "将当前分支指针移动到该提交，并清空暂存区，但改动保留在工作区（Unstaged）中。",
                    "Move current branch pointer to this commit and keep changes unstaged in the working tree.",
                )
                .to_string(),
                disabled_reason: reasons.reset_mixed,
                is_danger: false,
                on_click: {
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
                        this.run_simple_op_with_undo(
                            "Reset Mixed",
                            undo,
                            cx,
                            move |runner, root| {
                                advanced_ops::reset(&runner, &root, &oid, ResetMode::Mixed)
                                    .map_err(|e| e.to_string())
                            },
                        );
                    })
                },
            },
            MenuEntrySpec {
                group: 2,
                id: "reset-hard".to_string(),
                label: i18n::tr(lang, "Reset Hard…", "Reset Hard…").to_string(),
                description: i18n::tr(
                    lang,
                    "将当前分支指针与工作区强制回退到该提交，会丢弃所有未提交的已跟踪修改（危险操作）。",
                    "Force branch, index, and working tree to match this commit, discarding tracked local changes.",
                )
                .to_string(),
                disabled_reason: reasons.reset_hard,
                is_danger: true,
                on_click: {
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
                                            advanced_ops::reset(
                                                &runner,
                                                &root,
                                                &oid,
                                                ResetMode::Hard,
                                            )
                                            .map_err(|e| e.to_string())
                                        },
                                    );
                                });
                            },
                        );
                    })
                },
            },
            MenuEntrySpec {
                group: 3,
                id: "patch".to_string(),
                label: i18n::tr(lang, "生成补丁 (format-patch)…", "Format Patch…").to_string(),
                description: i18n::tr(
                    lang,
                    "将该提交导出为 .patch 补丁文件到指定目录，方便通过邮件或离线环境分享。",
                    "Export this commit as a .patch file into a chosen directory.",
                )
                .to_string(),
                disabled_reason: None,
                is_danger: false,
                on_click: {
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
            },
            MenuEntrySpec {
                group: 4,
                id: "view-changes".to_string(),
                label: i18n::tr(lang, "查看变更 (Changes)", "Inspect Changes").to_string(),
                description: i18n::tr(
                    lang,
                    "在右侧面板切换至“变更”标签页，查看该提交修改的文件列表和 Diff 详情。",
                    "Switch the inspector panel to the Changes tab for this commit.",
                )
                .to_string(),
                disabled_reason: None,
                is_danger: false,
                on_click: Box::new(move |this, _w, cx| {
                    this.inspector_mode = InspectorMode::Changes;
                    cx.notify();
                }),
            },
            MenuEntrySpec {
                group: 4,
                id: "view-tree".to_string(),
                label: i18n::tr(lang, "浏览文件树 (File Tree)", "Browse File Tree").to_string(),
                description: i18n::tr(
                    lang,
                    "在右侧面板浏览该提交时刻的完整仓库目录树与文件内容快照。",
                    "Browse the repository file tree snapshot at this commit.",
                )
                .to_string(),
                disabled_reason: None,
                is_danger: false,
                on_click: {
                    let oid = oid.clone();
                    Box::new(move |this, _w, cx| {
                        this.load_tree_dir(oid, String::new(), cx);
                    })
                },
            },
            MenuEntrySpec {
                group: 5,
                id: "copy-sha".to_string(),
                label: i18n::tr(lang, "复制 SHA", "Copy SHA").to_string(),
                description: i18n::tr(
                    lang,
                    "将该提交的完整 40 位 Commit SHA 复制到系统剪贴板。",
                    "Copy the full 40-character commit SHA to the clipboard.",
                )
                .to_string(),
                disabled_reason: None,
                is_danger: false,
                on_click: {
                    let oid = oid.clone();
                    Box::new(move |this, _w, cx| {
                        cx.write_to_clipboard(ClipboardItem::new_string(oid.clone()));
                        this.notice = Some((
                            format!(
                                "{}: {}",
                                i18n::tr(lang, "已复制 SHA", "Copied SHA"),
                                &oid[..oid.len().min(10)]
                            ),
                            false,
                        ));
                    })
                },
            },
            MenuEntrySpec {
                group: 5,
                id: "copy-summary".to_string(),
                label: i18n::tr(lang, "复制提交标题", "Copy Summary").to_string(),
                description: i18n::tr(
                    lang,
                    "将该提交的第一行标题摘要复制到系统剪贴板。",
                    "Copy the commit summary line to the clipboard.",
                )
                .to_string(),
                disabled_reason: None,
                is_danger: false,
                on_click: Box::new(move |this, _w, cx| {
                    cx.write_to_clipboard(ClipboardItem::new_string(summary));
                    this.notice = Some((
                        i18n::tr(lang, "已复制提交标题", "Copied summary").to_string(),
                        false,
                    ));
                }),
            },
        ];

        if let Some(url) = hosting_url {
            entries.push(MenuEntrySpec {
                group: 5,
                id: "open-in-browser".to_string(),
                label: i18n::tr(lang, "在浏览器打开此提交", "Open Commit in Browser").to_string(),
                description: i18n::tr(
                    lang,
                    "在系统默认浏览器中打开远端托管平台（GitHub/GitLab/Gitee 等）上对应的提交页面。",
                    "Open this commit on the remote hosting web page in your default browser.",
                )
                .to_string(),
                disabled_reason: None,
                is_danger: false,
                on_click: Box::new(move |_this, _w, cx| {
                    cx.open_url(&url);
                }),
            });
        }

        let mut enabled_entries = Vec::new();
        let mut disabled_entries = Vec::new();
        for entry in entries {
            if entry.disabled_reason.is_some() {
                disabled_entries.push(entry);
            } else {
                enabled_entries.push(entry);
            }
        }

        let render_enabled = |entry: MenuEntrySpec, cx: &mut Context<Self>| {
            let item_id = entry.id.clone();
            let hover_id = item_id.clone();
            let hover_desc = entry.description.clone();
            let cell = std::cell::RefCell::new(Some(entry.on_click));
            let is_hovered = menu.hovered_item_id.as_deref() == Some(item_id.as_str());
            h_flex()
                .id(ElementId::from(format!("cctx-{item_id}:{}", self.id)))
                .w_full()
                .px_3()
                .py_1p5()
                .rounded_sm()
                .text_xs()
                .text_color(if entry.is_danger { danger } else { fg })
                .when(is_hovered, |s| s.bg(muted.opacity(0.75)))
                .cursor_pointer()
                .hover(|s| s.bg(muted.opacity(0.75)))
                .child(entry.label)
                .on_hover(cx.listener(move |this, hovered: &bool, _w, cx| {
                    if *hovered {
                        this.schedule_menu_tooltip(hover_id.clone(), hover_desc.clone(), cx);
                    } else {
                        this.clear_menu_tooltip(&hover_id, cx);
                    }
                }))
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

        let render_disabled = |entry: MenuEntrySpec, cx: &mut Context<Self>| {
            let item_id = entry.id.clone();
            let hover_id = item_id.clone();
            let reason = entry.disabled_reason.unwrap_or_default();
            let hover_desc = format!(
                "{}\n\n{}：{reason}",
                entry.description,
                i18n::tr(lang, "暂不可用原因", "Unavailable reason")
            );
            h_flex()
                .id(ElementId::from(format!("cctx-{item_id}:{}", self.id)))
                .w_full()
                .px_3()
                .py_1p5()
                .rounded_sm()
                .text_xs()
                .text_color(disabled_fg)
                .cursor_default()
                .child(entry.label)
                .on_hover(cx.listener(move |this, hovered: &bool, _w, cx| {
                    if *hovered {
                        this.schedule_menu_tooltip(hover_id.clone(), hover_desc.clone(), cx);
                    } else {
                        this.clear_menu_tooltip(&hover_id, cx);
                    }
                }))
                .on_mouse_down(MouseButton::Left, |_ev, _window, cx| {
                    cx.stop_propagation();
                })
        };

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
                    .child(format!("{} {}", i18n::tr(lang, "提交", "Commit"), short)),
            )
            .child(divider());

        let mut last_group: Option<usize> = None;
        for entry in enabled_entries {
            if let Some(prev) = last_group
                && prev != entry.group
            {
                panel = panel.child(divider());
            }
            last_group = Some(entry.group);
            panel = panel.child(render_enabled(entry, cx));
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
                let item_id = format!("plug-{pid}-{cid}");
                let hover_id = item_id.clone();
                let title = cmd.title.clone();
                let desc = format!(
                    "{}: {title}",
                    i18n::tr(lang, "运行插件命令", "Run plugin command")
                );
                panel = panel.child(
                    h_flex()
                        .id(ElementId::from(format!("commit-ctx-{item_id}:{}", self.id)))
                        .w_full()
                        .px_3()
                        .py_1()
                        .rounded_sm()
                        .items_center()
                        .cursor_pointer()
                        .text_xs()
                        .text_color(fg)
                        .hover(move |s| s.bg(muted.opacity(0.85)))
                        .on_hover(cx.listener(move |this, hovered: &bool, _w, cx| {
                            if *hovered {
                                this.schedule_menu_tooltip(hover_id.clone(), desc.clone(), cx);
                            } else {
                                this.clear_menu_tooltip(&hover_id, cx);
                            }
                        }))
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

        if !disabled_entries.is_empty() {
            panel = panel.child(divider()).child(
                div()
                    .px_3()
                    .py_0p5()
                    .text_xs()
                    .text_color(disabled_fg)
                    .child(i18n::tr(lang, "暂不可用", "Unavailable")),
            );
            for entry in disabled_entries {
                panel = panel.child(render_disabled(entry, cx));
            }
        }

        let content: AnyElement = if let Some((_, tip_text)) = menu.shown_tooltip {
            let tip_card = div()
                .w(px(TOOLTIP_WIDTH))
                .p_3()
                .rounded_md()
                .border_1()
                .border_color(border)
                .bg(bg)
                .shadow_lg()
                .text_xs()
                .text_color(fg)
                .child(tip_text);
            let mut row = h_flex().items_start().gap_2();
            if tooltip_on_left {
                row = row.child(tip_card).child(panel);
            } else {
                row = row.child(panel).child(tip_card);
            }
            row.into_any_element()
        } else {
            panel.into_any_element()
        };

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
                            .child(content),
                    ),
            )
            .with_priority(1)
            .into_any_element(),
        )
    }
}

#[cfg(test)]
mod tests {
    use std::time::Duration;

    use super::{CommitMenuAvailabilityCtx, HOVER_TOOLTIP_DELAY, compute_menu_disabled_reasons};
    use corallum_workspace::AppLanguage;

    #[::core::prelude::v1::test]
    fn hover_delay_is_ten_seconds_and_availability_rules_match_repo_state() {
        assert_eq!(HOVER_TOOLTIP_DELAY, Duration::from_secs(10));

        // Clean working tree on HEAD with no fixup commits or active operation.
        let r_head_clean = compute_menu_disabled_reasons(
            CommitMenuAvailabilityCtx {
                has_staged: false,
                has_unstaged: false,
                is_head: true,
                has_operation: false,
                is_bisecting: false,
                has_fixup_commits: false,
            },
            AppLanguage::ZhCn,
        );
        assert!(r_head_clean.checkout.is_none());
        assert!(r_head_clean.cherry_pick.is_none());
        assert!(r_head_clean.revert.is_none());
        assert!(r_head_clean.fixup.is_some());
        assert!(r_head_clean.fixup_autosquash.is_some());
        assert!(r_head_clean.autosquash.is_some());
        assert!(r_head_clean.irb.is_some());
        assert!(r_head_clean.bisect.is_some());
        assert!(r_head_clean.reset_soft.is_some());
        assert!(r_head_clean.reset_mixed.is_some());
        assert!(r_head_clean.reset_hard.is_some());

        // Non-HEAD commit with staged changes and fixup commits present.
        let r_ready = compute_menu_disabled_reasons(
            CommitMenuAvailabilityCtx {
                has_staged: true,
                has_unstaged: false,
                is_head: false,
                has_operation: false,
                is_bisecting: false,
                has_fixup_commits: true,
            },
            AppLanguage::EnUs,
        );
        assert!(r_ready.fixup.is_none());
        assert!(r_ready.fixup_autosquash.is_none());
        assert!(r_ready.autosquash.is_none());
        assert!(r_ready.irb.is_none());
        assert!(r_ready.bisect.is_none());
        assert!(r_ready.reset_soft.is_none());
        assert!(r_ready.reset_mixed.is_none());
        assert!(r_ready.reset_hard.is_none());

        // In-progress operation disables all mutating commands.
        let r_busy = compute_menu_disabled_reasons(
            CommitMenuAvailabilityCtx {
                has_staged: true,
                has_unstaged: true,
                is_head: false,
                has_operation: true,
                is_bisecting: true,
                has_fixup_commits: true,
            },
            AppLanguage::ZhCn,
        );
        assert!(r_busy.checkout.is_some());
        assert!(r_busy.cherry_pick.is_some());
        assert!(r_busy.revert.is_some());
        assert!(r_busy.fixup.is_some());
        assert!(r_busy.autosquash.is_some());
        assert!(r_busy.bisect.is_some());
        assert!(r_busy.reset_hard.is_some());
    }
}
