//! Shared bridge between `corallum-plugin` and `corallum-ui`.
//!
//! Centralizes:
//! * Native scrollable Markdown report dialog (`show_markdown_dialog`).
//! * Non-blocking `EventBus` lifecycle dispatching (`RepoOpened`,
//!   `CommitCreated`, `BranchCheckedOut`, `RefsChanged`, `OperationFailed`).
//! * Mounted command lookup (`Toolbar`, `CommitMenu`, `BranchMenu`, `FileMenu`)
//!   and contextual execution from `RepoView`.

use std::collections::BTreeMap;

use corallum_plugin::{
    PluginContext, PluginEffect, PluginEventKind, PluginMountPoint, PluginPermission,
    RegisteredPluginCommand, validate_http_url,
};
use corallum_workspace::RefreshScope;
use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::scroll::ScrollableElement as _;
use gpui_kit::component::{ActiveTheme as _, WindowExt as _, h_flex, v_flex};
use gpui_kit::prelude::*;
use gpui_kit::*;

use crate::app_state::AppState;
use crate::repo_view::RepoView;

/// Return all active plugin commands mounted at `mount` (non-blocking).
pub fn mounted_commands(cx: &App, mount: PluginMountPoint) -> Vec<RegisteredPluginCommand> {
    AppState::plugin_host(cx)
        .try_lock()
        .ok()
        .map(|host| host.command_registry().commands_for_mount(mount))
        .unwrap_or_default()
}

/// Open a native scrollable dialog rendering simple Markdown (`#`, `##`, `###`,
/// bullet lists `- / *`, fenced code blocks ```` ``` ````, dividers `---`, and
/// body paragraphs) with a one-click copy button.
pub fn show_markdown_dialog(window: &mut Window, cx: &mut App, title: String, markdown: String) {
    let md_copy = markdown.clone();
    window.open_dialog(cx, move |dialog, _, _| {
        let markdown = markdown.clone();
        let md_copy = md_copy.clone();
        dialog
            .title(title.clone())
            .width(px(640.))
            .content(move |content, _, cx| {
                let theme = cx.theme();
                let fg = theme.foreground;
                let muted = theme.muted;
                let muted_fg = theme.muted_foreground;
                let border = theme.border;
                let mono = theme.mono_font_family.clone();

                let mut col = v_flex().w_full().gap_1p5().pr_2();
                let mut in_code = false;
                let mut code_buf: Vec<String> = Vec::new();

                for raw_line in markdown.lines() {
                    let line = raw_line.trim_end_matches('\r');
                    if line.trim_start().starts_with("```") {
                        if in_code {
                            let block = code_buf.join("\n");
                            code_buf.clear();
                            col = col.child(
                                div()
                                    .w_full()
                                    .p_2()
                                    .rounded_md()
                                    .border_1()
                                    .border_color(border)
                                    .bg(muted.opacity(0.35))
                                    .font_family(mono.clone())
                                    .text_xs()
                                    .text_color(fg)
                                    .child(block),
                            );
                        }
                        in_code = !in_code;
                        continue;
                    }
                    if in_code {
                        code_buf.push(line.to_string());
                        continue;
                    }
                    let trimmed = line.trim();
                    if trimmed.is_empty() {
                        col = col.child(div().h(px(4.)));
                    } else if trimmed == "---" || trimmed == "***" {
                        col = col.child(div().w_full().h(px(1.)).bg(border).my_1());
                    } else if let Some(h) = trimmed.strip_prefix("### ") {
                        col = col.child(
                            div()
                                .text_xs()
                                .font_weight(FontWeight::BOLD)
                                .text_color(fg)
                                .child(h.to_string()),
                        );
                    } else if let Some(h) = trimmed.strip_prefix("## ") {
                        col = col.child(
                            div()
                                .pt_1()
                                .text_sm()
                                .font_weight(FontWeight::BOLD)
                                .text_color(fg)
                                .child(h.to_string()),
                        );
                    } else if let Some(h) = trimmed.strip_prefix("# ") {
                        col = col.child(
                            div()
                                .text_base()
                                .font_weight(FontWeight::BOLD)
                                .text_color(fg)
                                .child(h.to_string()),
                        );
                    } else if let Some(item) = trimmed
                        .strip_prefix("- ")
                        .or_else(|| trimmed.strip_prefix("* "))
                    {
                        col = col.child(
                            h_flex()
                                .w_full()
                                .pl_2()
                                .gap_1p5()
                                .items_start()
                                .text_xs()
                                .child(div().text_color(muted_fg).child("•"))
                                .child(
                                    div()
                                        .flex_1()
                                        .min_w_0()
                                        .text_color(fg)
                                        .child(item.to_string()),
                                ),
                        );
                    } else {
                        col = col.child(div().text_xs().text_color(fg).child(line.to_string()));
                    }
                }
                if in_code && !code_buf.is_empty() {
                    col = col.child(
                        div()
                            .w_full()
                            .p_2()
                            .rounded_md()
                            .border_1()
                            .border_color(border)
                            .bg(muted.opacity(0.35))
                            .font_family(mono)
                            .text_xs()
                            .text_color(fg)
                            .child(code_buf.join("\n")),
                    );
                }

                content.child(
                    div()
                        .id("plugin-markdown-dialog-scroll")
                        .w_full()
                        .max_h(px(540.))
                        .overflow_y_scrollbar()
                        .child(col),
                )
            })
            .footer(
                h_flex()
                    .w_full()
                    .justify_end()
                    .gap_2()
                    .child(
                        Button::new("plugin-md-copy")
                            .outline()
                            .label("复制 Markdown")
                            .on_click(move |_, _, cx| {
                                cx.write_to_clipboard(ClipboardItem::new_string(md_copy.clone()));
                            }),
                    )
                    .child(
                        Button::new("plugin-md-close")
                            .primary()
                            .label("关闭")
                            .on_click(|_, window, cx| window.close_dialog(cx)),
                    )
                    .into_any_element(),
            )
    });
}

/// Dispatch a repository lifecycle event to all subscribed active plugins off
/// the UI thread (non-blocking, fault-isolated).
pub fn dispatch_event(
    event: PluginEventKind,
    repo_path: String,
    branch: String,
    selected_commit: String,
    selected_file: String,
    view: Option<Entity<RepoView>>,
    cx: &mut App,
) {
    let plugin_host = AppState::plugin_host(cx);
    let prepared_list = plugin_host
        .try_lock()
        .map(|h| h.prepare_event_subscribers(event))
        .unwrap_or_default();
    if prepared_list.is_empty() {
        return;
    }
    let platform = AppState::platform(cx);
    let ctx = PluginContext {
        repo_path,
        branch,
        selected_commit,
        selected_file,
        event: Some(event),
        action_id: None,
        inputs: BTreeMap::new(),
    };
    cx.spawn(async move |cx| {
        let results = cx
            .background_executor()
            .spawn(async move {
                let mut out = Vec::new();
                for prepared in prepared_list {
                    let can_notify = prepared.has_permission(PluginPermission::NotifyUi);
                    let pid = prepared.plugin_id.clone();
                    match prepared.execute(&*platform, &ctx) {
                        Ok(res) => out.push((can_notify, res)),
                        Err(err) => {
                            corallum_core::perf_log::app_error(
                                "plugin",
                                format!("event {event:?} failed in plugin '{pid}': {err}"),
                            );
                            if let Ok(mut host) = plugin_host.lock() {
                                host.mark_faulted(&pid, err.to_string());
                            }
                        }
                    }
                }
                out
            })
            .await;
        cx.update(|cx| {
            for (can_notify, res) in results {
                if let Some(msg) = res.notify
                    && can_notify
                    && let Some(ref v) = view
                {
                    v.update(cx, |repo_view, cx| {
                        repo_view.notice = Some((msg.clone(), false));
                        cx.notify();
                    });
                }
                for effect in res.effects {
                    match effect {
                        PluginEffect::Notify { message, is_error } => {
                            if can_notify && let Some(ref v) = view {
                                v.update(cx, |repo_view, cx| {
                                    repo_view.notice = Some((message.clone(), is_error));
                                    cx.notify();
                                });
                            }
                        }
                        PluginEffect::CopyToClipboard { text } => {
                            cx.write_to_clipboard(ClipboardItem::new_string(text));
                        }
                        PluginEffect::OpenUrl { url } => {
                            if let Ok(valid) = validate_http_url(&url) {
                                cx.open_url(valid);
                            }
                        }
                        PluginEffect::RefreshRepo => {
                            if let Some(ref v) = view {
                                v.update(cx, |repo_view, cx| {
                                    repo_view
                                        .repo
                                        .update(cx, |repo, cx| repo.refresh(RefreshScope::ALL, cx));
                                });
                            }
                        }
                        PluginEffect::ApplyTheme { style } => {
                            crate::ui_kit::apply_plugin_theme(cx, *style);
                        }
                        PluginEffect::ResetTheme => {
                            let swiss = AppState::get(cx).config.config().theme_preset
                                == corallum_workspace::ThemePreset::SwissCoral;
                            crate::ui_kit::reset_plugin_theme(cx, swiss);
                        }
                        PluginEffect::SetCommitMessage { .. }
                        | PluginEffect::ShowMarkdownDialog { .. }
                        | PluginEffect::CloseDialog => {}
                    }
                }
            }
        });
    })
    .detach();
}

/// Run a plugin command invoked from a `RepoView` mount point (`toolbar`,
/// `commit_menu`, `branch_menu`, `file_menu`) with optional contextual overrides.
#[allow(clippy::too_many_arguments)]
pub fn invoke_from_repo_view(
    view: Entity<RepoView>,
    plugin_id: String,
    command_id: String,
    branch_override: Option<String>,
    commit_override: Option<String>,
    file_override: Option<String>,
    window: &mut Window,
    cx: &mut App,
) {
    let (root, branch, selected_commit, selected_file) = {
        let rv = view.read(cx);
        let repo = rv.repo.read(cx);
        (
            repo.root.clone(),
            branch_override
                .or_else(|| repo.status.branch.branch.clone())
                .unwrap_or_default(),
            commit_override
                .or_else(|| rv.selected_commit.clone())
                .unwrap_or_default(),
            file_override
                .or_else(|| rv.diff_selection.as_ref().map(|s| s.path().to_string()))
                .unwrap_or_default(),
        )
    };
    let plugin_host = AppState::plugin_host(cx);
    let platform = AppState::platform(cx);
    let runner = AppState::runner(cx);
    let ctx = PluginContext {
        repo_path: root.display().to_string(),
        branch,
        selected_commit,
        selected_file,
        event: None,
        action_id: None,
        inputs: BTreeMap::new(),
    };

    window
        .spawn(cx, async move |cx| {
            let p_id = plugin_id.clone();
            let c_id = command_id.clone();
            let started = std::time::Instant::now();
            let result = cx
                .background_executor()
                .spawn(async move {
                    let prepared = plugin_host
                        .lock()
                        .map_err(|_| "plugin host lock poisoned".to_string())?
                        .prepare_command(&p_id, &c_id)
                        .map_err(|err| err.to_string())?;
                    let can_notify = prepared.has_permission(PluginPermission::NotifyUi);
                    let outcome = prepared.execute(&*platform, &ctx);
                    if let Err(ref err) = outcome
                        && let Ok(mut host) = plugin_host.lock()
                    {
                        host.mark_faulted(&p_id, err.to_string());
                    }
                    outcome
                        .map(|res| (can_notify, res))
                        .map_err(|err| err.to_string())
                })
                .await;
            let duration_ms = started.elapsed().as_millis() as u64;
            let (exit_code, stdout, stderr) = match &result {
                Ok((_, res)) => (
                    Some(0),
                    res.output.clone().unwrap_or_default(),
                    String::new(),
                ),
                Err(err) => (Some(1), String::new(), err.clone()),
            };
            runner.record_external(
                format!("plugin:{plugin_id}"),
                root,
                vec![command_id],
                corallum_core::cli::CommandMode::Read,
                duration_ms,
                exit_code,
                &stdout,
                &stderr,
            );
            let _ = cx.update(|window, cx| match result {
                Ok((can_notify, res)) => {
                    if let Some(msg) = res.notify
                        && can_notify
                    {
                        view.update(cx, |rv, cx| {
                            rv.notice = Some((msg.clone(), false));
                            cx.notify();
                        });
                    }
                    for effect in res.effects {
                        match effect {
                            PluginEffect::Notify { message, is_error } => {
                                if can_notify {
                                    view.update(cx, |rv, cx| {
                                        rv.notice = Some((message, is_error));
                                        cx.notify();
                                    });
                                }
                            }
                            PluginEffect::CopyToClipboard { text } => {
                                cx.write_to_clipboard(ClipboardItem::new_string(text));
                            }
                            PluginEffect::SetCommitMessage { message } => {
                                view.update(cx, |rv, cx| {
                                    rv.center_mode = crate::repo_view::CenterMode::Changes;
                                    rv.message_input.update(cx, |state, cx| {
                                        state.set_value(message.as_str(), window, cx);
                                    });
                                    cx.notify();
                                });
                            }
                            PluginEffect::OpenUrl { url } => match validate_http_url(&url) {
                                Ok(valid) => cx.open_url(valid),
                                Err(err) => {
                                    view.update(cx, |rv, cx| {
                                        rv.notice =
                                            Some((format!("已阻止打开不安全链接：{err}"), true));
                                        cx.notify();
                                    });
                                }
                            },
                            PluginEffect::ShowMarkdownDialog { title, markdown } => {
                                show_markdown_dialog(window, cx, title, markdown);
                            }
                            PluginEffect::ApplyTheme { style } => {
                                crate::ui_kit::apply_plugin_theme(cx, *style);
                                window.refresh();
                            }
                            PluginEffect::ResetTheme => {
                                let swiss = AppState::get(cx).config.config().theme_preset
                                    == corallum_workspace::ThemePreset::SwissCoral;
                                crate::ui_kit::reset_plugin_theme(cx, swiss);
                                window.refresh();
                            }
                            PluginEffect::RefreshRepo => {
                                view.update(cx, |rv, cx| {
                                    rv.repo
                                        .update(cx, |repo, cx| repo.refresh(RefreshScope::ALL, cx));
                                });
                            }
                            PluginEffect::CloseDialog => {
                                window.close_dialog(cx);
                            }
                        }
                    }
                }
                Err(err) => {
                    corallum_core::perf_log::app_error(
                        "plugin",
                        format!("plugin command failed: {err}"),
                    );
                    view.update(cx, |rv, cx| {
                        rv.notice = Some((format!("插件执行失败：{err}"), true));
                        cx.notify();
                    });
                }
            });
        })
        .detach();
}
