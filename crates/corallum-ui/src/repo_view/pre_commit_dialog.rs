//! Pre-commit Hook Failure Notification Dialog.
//!
//! Shown ONLY when at least one configured pre-commit hook fails, times out, or
//! is interrupted. When all hooks pass (or none are configured), Corallum
//! commits directly without opening a dialog.

use corallum_core::cli::CommandMode;
use corallum_workspace::pre_commit::{HookStatus, PreCommitReport};
use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::{ActiveTheme as _, WindowExt as _, h_flex, v_flex};
use gpui_kit::prelude::*;
use gpui_kit::*;

use super::RepoView;
use crate::app_state::AppState;
use crate::widgets;

impl RepoView {
    /// Open the failure notification dialog for `report`, offering:
    /// * `返回编辑` (dismiss without committing)
    /// * `重新检查` (re-run hooks + commit)
    /// * `跳过 Hook 本次直接提交` (audit override in Command Log and commit)
    pub(super) fn open_pre_commit_failure_dialog(
        &mut self,
        report: PreCommitReport,
        message: String,
        amend: bool,
        sign: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let entity = cx.entity();
        let lang = AppState::language(cx);
        window.open_dialog(cx, move |dialog, _, _| {
            let report = report.clone();
            let entity_retry = entity.clone();
            let entity_skip = entity.clone();
            let msg_skip = message.clone();
            dialog
                .title(crate::i18n::tr(lang, "提交前 Hook 未通过", "Pre-commit Hooks Failed"))
                .width(px(580.))
                .content(move |content, _, cx| {
                    let theme = cx.theme();
                    let muted = theme.muted;
                    let muted_fg = theme.muted_foreground;
                    let success = theme.success;
                    let warning = theme.warning;
                    let danger = theme.danger;
                    let primary_fg = theme.primary_foreground;
                    let mono = theme.mono_font_family.clone();

                    let mut col = v_flex().gap_2().w_full();
                    col = col.child(div().text_sm().child(if report.early_stopped {
                        crate::i18n::tr(
                            lang,
                            "检测到 Hook 失败/超时/中断，已立即终止其余运行中的 Hook 并阻止提交。",
                            "A hook failed, timed out, or was interrupted. Remaining hooks were stopped and commit was blocked.",
                        )
                    } else {
                        crate::i18n::tr(
                            lang,
                            "提交前 Hook 未通过，已阻止本次提交。",
                            "Pre-commit hooks failed. Commit was blocked.",
                        )
                    }));

                    for res in &report.results {
                        let badge_bg = match res.status {
                            HookStatus::Passed => success,
                            HookStatus::Failed { .. } => danger,
                            HookStatus::TimedOut { .. } => warning,
                            HookStatus::Interrupted => muted,
                        };
                        let badge_fg = match res.status {
                            HookStatus::Interrupted => muted_fg,
                            _ => primary_fg,
                        };
                        let detail = match &res.status {
                            HookStatus::Passed => String::new(),
                            HookStatus::Failed { exit_code, reason } => {
                                format!("退出码 {:?}：{reason}", exit_code)
                            }
                            HookStatus::TimedOut { timeout_secs } => {
                                format!("超过 {timeout_secs}s 超时被终止")
                            }
                            HookStatus::Interrupted => "已随急停/取消被中断".to_string(),
                        };

                        let mut card = v_flex()
                            .w_full()
                            .p_2()
                            .gap_1()
                            .rounded_md()
                            .bg(muted.opacity(0.28))
                            .child(
                                h_flex()
                                    .w_full()
                                    .gap_2()
                                    .items_center()
                                    .child(widgets::chip(res.status.label(), badge_bg, badge_fg))
                                    .child(
                                        div()
                                            .flex_1()
                                            .text_sm()
                                            .font_weight(FontWeight::SEMIBOLD)
                                            .child(res.name.clone()),
                                    )
                                    .child(
                                        div()
                                            .text_xs()
                                            .text_color(muted_fg)
                                            .child(format!("{} ms", res.duration_ms)),
                                    ),
                            );
                        if !detail.is_empty() {
                            card = card.child(
                                div()
                                    .text_xs()
                                    .text_color(danger)
                                    .child(truncate_summary(&detail, 400)),
                            );
                        }
                        if matches!(
                            res.status,
                            HookStatus::Failed { .. } | HookStatus::TimedOut { .. }
                        ) {
                            let combined = format!("{}\n{}", res.stderr.trim(), res.stdout.trim())
                                .trim()
                                .to_string();
                            if !combined.is_empty() {
                                card = card.child(
                                    div()
                                        .w_full()
                                        .p_2()
                                        .rounded_sm()
                                        .bg(muted.opacity(0.45))
                                        .font_family(mono.clone())
                                        .text_xs()
                                        .child(truncate_summary(&combined, 600)),
                                );
                            }
                        }
                        col = col.child(card);
                    }

                    content.child(
                        div()
                            .id("pre-commit-fail-scroll")
                            .max_h(px(360.))
                            .overflow_y_scroll()
                            .child(col),
                    )
                })
                .footer(
                    h_flex()
                        .w_full()
                        .justify_end()
                        .gap_2()
                        .child(
                            Button::new("pc-fail-back")
                                .outline()
                                .label(crate::i18n::tr(lang, "返回编辑", "Back to Edit"))
                                .tooltip(crate::i18n::tr(
                                    lang,
                                    "关闭此弹窗并返回提交区继续修改文件",
                                    "Close dialog and return to the commit composer",
                                ))
                                .on_click(|_, window, cx| window.close_dialog(cx)),
                        )
                        .child(
                            Button::new("pc-fail-retry")
                                .outline()
                                .label(crate::i18n::tr(lang, "重新检查", "Retry Hooks"))
                                .tooltip(crate::i18n::tr(
                                    lang,
                                    "重新执行所有启用的 Pre-commit Hooks 检查",
                                    "Re-run all enabled pre-commit hooks",
                                ))
                                .on_click(move |_, window, cx| {
                                    window.close_dialog(cx);
                                    entity_retry.update(cx, |view, cx| {
                                        view.do_commit(window, cx);
                                    });
                                }),
                        )
                        .child(
                            Button::new("pc-fail-skip")
                                .primary()
                                .label(crate::i18n::tr(
                                    lang,
                                    "跳过 Hook 本次直接提交",
                                    "Skip Hooks & Commit",
                                ))
                                .tooltip(crate::i18n::tr(
                                    lang,
                                    "忽略本次 Pre-commit 检查失败并直接完成提交",
                                    "Bypass failed hooks and commit this time",
                                ))
                                .on_click(move |_, window, cx| {
                                    window.close_dialog(cx);
                                    let msg = msg_skip.clone();
                                    entity_skip.update(cx, |view, cx| {
                                        let root = view.repo.read(cx).root.clone();
                                        AppState::runner(cx).record_external(
                                            "pre-commit-skip",
                                            root,
                                            vec!["--skip-hooks".to_string()],
                                            CommandMode::Write,
                                            0,
                                            Some(0),
                                            "user skipped failed pre-commit hooks for this commit",
                                            "",
                                        );
                                        view.execute_git_commit(
                                            msg.clone(),
                                            amend,
                                            sign,
                                            window,
                                            cx,
                                        );
                                    });
                                }),
                        )
                        .into_any_element(),
                )
        });
    }
}

fn truncate_summary(text: &str, max_chars: usize) -> String {
    if text.chars().count() <= max_chars {
        text.to_string()
    } else {
        let mut out: String = text.chars().take(max_chars).collect();
        out.push('…');
        out
    }
}
