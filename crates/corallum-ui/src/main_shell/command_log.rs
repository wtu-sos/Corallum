//! Collapsible bottom Command Log drawer showing `CliRunner` audit records.

use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::scroll::ScrollableElement as _;
use gpui_kit::component::{ActiveTheme as _, h_flex, v_flex};
use gpui_kit::prelude::*;
use gpui_kit::*;

use corallum_core::cli::{CommandMode, CommandRecord};

use super::MainShell;
use crate::app_state::AppState;
use crate::widgets;

impl MainShell {
    pub(super) fn render_command_log(&mut self, cx: &mut Context<Self>) -> AnyElement {
        let lang = AppState::language(cx);
        let theme = cx.theme();
        let border = theme.border;
        let muted = theme.muted;
        let muted_fg = theme.muted_foreground;
        let primary = theme.primary;
        let primary_fg = theme.primary_foreground;
        let success = theme.success;
        let danger = theme.danger;
        let warning = theme.warning;
        let mono = theme.mono_font_family.clone();

        let errors_only = self.log_errors_only;
        let (total, recent): (usize, Vec<CommandRecord>) = if self.log_expanded {
            AppState::runner(cx).recent_records(50, errors_only)
        } else {
            (AppState::runner(cx).record_count(), Vec::new())
        };
        self.last_log_count = total;

        let mut header = h_flex()
            .w_full()
            .px_3()
            .py_1()
            .gap_2()
            .items_center()
            .bg(muted.opacity(0.5))
            .child(
                Button::new("log-toggle")
                    .ghost()
                    .compact()
                    .label(if self.log_expanded { "▾" } else { "▸" })
                    .tooltip(crate::i18n::tr(
                        lang,
                        "展开或折叠 Git 命令执行日志面板",
                        "Expand or collapse Git command log panel",
                    ))
                    .on_click(cx.listener(|this, _, _window, cx| {
                        this.log_expanded = !this.log_expanded;
                        cx.notify();
                    })),
            )
            .child(widgets::section_title(
                format!("{} ({total})", crate::i18n::t(lang, "log.title")),
                muted_fg,
            ));
        if errors_only {
            header = header.child(widgets::chip(
                crate::i18n::t(lang, "log.errors_only"),
                warning,
                primary_fg,
            ));
        }
        header = header
            .child(div().flex_1())
            .child(
                Button::new("log-errors-only")
                    .ghost()
                    .compact()
                    .label(if errors_only {
                        crate::i18n::t(lang, "log.show_all")
                    } else {
                        crate::i18n::t(lang, "log.errors_only")
                    })
                    .tooltip(crate::i18n::tr(
                        lang,
                        "在全部命令记录与仅失败命令之间切换",
                        "Toggle between all commands and failed commands only",
                    ))
                    .on_click(cx.listener(|this, _, _window, cx| {
                        this.log_errors_only = !this.log_errors_only;
                        cx.notify();
                    })),
            )
            .child(
                Button::new("log-clear")
                    .ghost()
                    .compact()
                    .label(crate::i18n::t(lang, "log.clear"))
                    .tooltip(crate::i18n::tr(
                        lang,
                        "清空内存中的命令执行日志记录",
                        "Clear in-memory command log records",
                    ))
                    .on_click(cx.listener(|this, _, _window, cx| {
                        AppState::runner(cx).clear_records();
                        this.last_log_count = 0;
                        cx.notify();
                    })),
            );

        let mut container = v_flex()
            .w_full()
            .border_t_1()
            .border_color(border)
            .bg(muted.opacity(0.18))
            .child(header);

        if self.log_expanded {
            let mut list = v_flex().gap_1().px_3().py_2();
            if recent.is_empty() {
                list = list.child(div().text_xs().text_color(muted_fg).child(if total == 0 {
                    crate::i18n::tr(
                        lang,
                        "暂无命令记录。打开仓库或执行 Git 操作后，命令会记录在这里。",
                        "No command records yet. Git commands executed here will appear below.",
                    )
                } else {
                    crate::i18n::tr(lang, "没有失败的命令。", "No failed commands.")
                }));
            }
            for record in &recent {
                list = list.child(render_record_row(
                    lang, record, &mono, muted, muted_fg, primary, primary_fg, success, danger,
                ));
            }
            container = container.child(
                div()
                    .w_full()
                    .max_h(px(210.))
                    .overflow_y_scrollbar()
                    .id("command-log-scroll")
                    .child(list),
            );
        }
        container.into_any_element()
    }
}

#[allow(clippy::too_many_arguments)]
fn render_record_row(
    lang: corallum_workspace::AppLanguage,
    record: &CommandRecord,
    mono: &SharedString,
    muted: Hsla,
    muted_fg: Hsla,
    primary: Hsla,
    primary_fg: Hsla,
    success: Hsla,
    danger: Hsla,
) -> AnyElement {
    let (mode_label, mode_bg) = match record.mode {
        CommandMode::Read => ("READ", primary),
        CommandMode::Write => ("WRITE", success),
    };
    let ok = record.exit_code == Some(0) && !record.cancelled;
    let status = if record.cancelled {
        "cancelled".to_string()
    } else {
        match record.exit_code {
            Some(code) => format!("exit {code}"),
            None => "no exit code".to_string(),
        }
    };
    let command_line = format!("{} {}", record.program, record.args.join(" "));
    let copy_target = command_line.clone();

    let mut row = v_flex()
        .w_full()
        .gap_1()
        .px_2()
        .py_1()
        .rounded_md()
        .bg(muted.opacity(0.35))
        .child(
            h_flex()
                .w_full()
                .gap_2()
                .items_center()
                .child(widgets::chip(mode_label, mode_bg, primary_fg))
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .truncate()
                        .font_family(mono.clone())
                        .text_xs()
                        .child(command_line),
                )
                .child(
                    div()
                        .text_xs()
                        .text_color(if ok { success } else { danger })
                        .child(status),
                )
                .child(
                    div()
                        .text_xs()
                        .text_color(muted_fg)
                        .child(format!("{} ms", record.duration_ms)),
                )
                .child(
                    div()
                        .text_xs()
                        .text_color(muted_fg)
                        .max_w(px(220.))
                        .truncate()
                        .child(record.repo_path.display().to_string()),
                )
                .child(
                    Button::new(format!("log-copy:{}", record.id))
                        .ghost()
                        .compact()
                        .label(crate::i18n::t(lang, "log.copy"))
                        .tooltip(crate::i18n::tr(
                            lang,
                            "将该条命令完整参数复制到剪贴板",
                            "Copy full command line to clipboard",
                        ))
                        .on_click(move |_, _window, cx| {
                            cx.write_to_clipboard(ClipboardItem::new_string(copy_target.clone()));
                        }),
                ),
        );
    if !ok && !record.stderr_summary.is_empty() {
        row = row.child(
            div().text_xs().text_color(danger).truncate().child(
                record
                    .stderr_summary
                    .lines()
                    .next()
                    .unwrap_or("")
                    .to_string(),
            ),
        );
    }
    row.into_any_element()
}
