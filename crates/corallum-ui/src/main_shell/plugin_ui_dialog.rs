//! Native GPUI renderer and interactive session state for declarative plugin
//! UI views (`corallum-plugin::ui`).

use std::collections::BTreeMap;

use corallum_plugin::{
    PluginContext, PluginEffect, PluginPermission, PluginUiView, UiButtonVariant, UiNode, UiTone,
    validate_http_url,
};
use corallum_workspace::RefreshScope;
use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::input::{Input, InputState, Textarea, TextareaState};
use gpui_kit::component::scroll::ScrollableElement as _;
use gpui_kit::component::{ActiveTheme as _, Disableable as _, WindowExt as _, h_flex, v_flex};
use gpui_kit::prelude::*;
use gpui_kit::*;

use super::MainShell;
use crate::app_state::AppState;
use crate::repo_view::CenterMode;

/// Persistent stateful backing store for an active declarative plugin UI dialog.
pub struct PluginUiSession {
    plugin_id: String,
    command_id: String,
    base_ctx: PluginContext,
    can_notify: bool,
    view: PluginUiView,
    inputs: BTreeMap<String, Entity<InputState>>,
    textareas: BTreeMap<String, Entity<TextareaState>>,
    checkboxes: BTreeMap<String, bool>,
    selects: BTreeMap<String, String>,
    loading: bool,
    error: Option<String>,
    seq: u64,
}

impl PluginUiSession {
    pub fn new(
        plugin_id: String,
        command_id: String,
        base_ctx: PluginContext,
        can_notify: bool,
        view: PluginUiView,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let mut session = Self {
            plugin_id,
            command_id,
            base_ctx,
            can_notify,
            view,
            inputs: BTreeMap::new(),
            textareas: BTreeMap::new(),
            checkboxes: BTreeMap::new(),
            selects: BTreeMap::new(),
            loading: false,
            error: None,
            seq: 0,
        };
        let initial_root = session.view.root.clone();
        session.sync_controls_node(&initial_root, window, cx);
        session
    }

    pub fn apply_view(&mut self, view: PluginUiView, window: &mut Window, cx: &mut Context<Self>) {
        let root = view.root.clone();
        self.view = view;
        self.sync_controls_node(&root, window, cx);
        cx.notify();
    }

    fn sync_controls_node(&mut self, node: &UiNode, window: &mut Window, cx: &mut Context<Self>) {
        match node {
            UiNode::VStack { children, .. } | UiNode::HStack { children, .. } => {
                for child in children {
                    self.sync_controls_node(child, window, cx);
                }
            }
            UiNode::Input {
                id,
                placeholder,
                value,
                ..
            } => {
                let placeholder = placeholder.clone().unwrap_or_default();
                let value = value.clone();
                if let Some(existing) = self.inputs.get(id).cloned() {
                    if let Some(val) = value {
                        existing.update(cx, |state, cx| {
                            state.set_value(val.as_str(), window, cx);
                        });
                    }
                } else {
                    let entity = cx.new(|cx| {
                        let mut state = InputState::new(window, cx).placeholder(placeholder);
                        if let Some(val) = value {
                            state = state.default_value(val);
                        }
                        state
                    });
                    self.inputs.insert(id.clone(), entity);
                }
            }
            UiNode::Textarea {
                id,
                placeholder,
                value,
                rows,
                ..
            } => {
                let placeholder = placeholder.clone().unwrap_or_default();
                let value = value.clone();
                let row_count = rows.unwrap_or(4).clamp(2, 16) as usize;
                if let Some(existing) = self.textareas.get(id).cloned() {
                    if let Some(val) = value {
                        existing.update(cx, |state, cx| {
                            state.set_value(val.as_str(), window, cx);
                        });
                    }
                } else {
                    let entity = cx.new(|cx| {
                        let mut state = TextareaState::new(window, cx)
                            .rows(row_count)
                            .placeholder(placeholder);
                        if let Some(val) = value {
                            state = state.default_value(val);
                        }
                        state
                    });
                    self.textareas.insert(id.clone(), entity);
                }
            }
            UiNode::Checkbox { id, checked, .. } => {
                self.checkboxes.entry(id.clone()).or_insert(*checked);
            }
            UiNode::Select {
                id, options, value, ..
            } => {
                let default_val = value
                    .clone()
                    .or_else(|| options.first().cloned())
                    .unwrap_or_default();
                self.selects.entry(id.clone()).or_insert(default_val);
            }
            UiNode::Divider
            | UiNode::Text { .. }
            | UiNode::Heading { .. }
            | UiNode::Badge { .. }
            | UiNode::Code { .. }
            | UiNode::KeyValue { .. }
            | UiNode::Table { .. }
            | UiNode::Button { .. } => {}
        }
    }

    fn collect_inputs(&self, cx: &App) -> BTreeMap<String, String> {
        let mut map = BTreeMap::new();
        for (id, entity) in &self.inputs {
            map.insert(id.clone(), entity.read(cx).value().to_string());
        }
        for (id, entity) in &self.textareas {
            map.insert(id.clone(), entity.read(cx).value().to_string());
        }
        for (id, checked) in &self.checkboxes {
            map.insert(
                id.clone(),
                if *checked { "true" } else { "false" }.to_string(),
            );
        }
        for (id, val) in &self.selects {
            map.insert(id.clone(), val.clone());
        }
        map
    }

    fn dispatch_action(
        &mut self,
        action_id: String,
        shell: Entity<MainShell>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.loading {
            return;
        }
        self.seq = self.seq.wrapping_add(1);
        let seq = self.seq;
        self.loading = true;
        self.error = None;

        let mut next_ctx = self.base_ctx.clone();
        next_ctx.action_id = Some(action_id);
        next_ctx.inputs = self.collect_inputs(cx);

        let plugin_id = self.plugin_id.clone();
        let command_id = self.command_id.clone();
        let can_notify = self.can_notify;
        let plugin_host = AppState::plugin_host(cx);
        let platform = AppState::platform(cx);

        window.refresh();
        cx.notify();

        cx.spawn_in(window, async move |this, cx| {
            let p_id = plugin_id.clone();
            let c_id = command_id.clone();
            let result = cx
                .background_executor()
                .spawn(async move {
                    let prepared = plugin_host
                        .lock()
                        .map_err(|_| "plugin host lock poisoned".to_string())?
                        .prepare_command(&p_id, &c_id)
                        .map_err(|err| err.to_string())?;
                    let outcome = prepared.execute(&*platform, &next_ctx);
                    if let Err(ref err) = outcome
                        && let Ok(mut host) = plugin_host.lock()
                    {
                        host.mark_faulted(&p_id, err.to_string());
                    }
                    outcome.map_err(|err| err.to_string())
                })
                .await;

            let _ = this.update_in(cx, |session, window, cx| {
                if session.seq != seq {
                    return;
                }
                session.loading = false;
                match result {
                    Ok(res) => {
                        if let Some(msg) = res.notify.clone()
                            && can_notify
                        {
                            shell.update(cx, |shell, cx| {
                                shell.show_plugin_notice(msg, false, cx);
                            });
                        }
                        if !res.effects.is_empty() {
                            shell.update(cx, |shell, cx| {
                                shell.execute_plugin_effects(res.effects, can_notify, window, cx);
                            });
                        }
                        if let Some(next_view) = res.ui {
                            session.apply_view(next_view, window, cx);
                        }
                    }
                    Err(err) => {
                        session.error = Some(err);
                    }
                }
                window.refresh();
                cx.notify();
            });
        })
        .detach();
    }
}

impl MainShell {
    /// Display a plugin notification in the active tab (if any) and shell banner.
    pub(super) fn show_plugin_notice(
        &mut self,
        message: String,
        is_error: bool,
        cx: &mut Context<Self>,
    ) {
        if is_error {
            self.manager_error = Some(message.clone());
        } else {
            self.manager_notice = Some(message.clone());
        }
        if let Some(tab) = self.active_tab.and_then(|idx| self.tabs.get(idx)) {
            tab.view.update(cx, |view, cx| {
                view.notice = Some((message, is_error));
                cx.notify();
            });
        }
        cx.notify();
    }

    /// Execute structured host side-effects emitted by a plugin invocation.
    pub(super) fn execute_plugin_effects(
        &mut self,
        effects: Vec<PluginEffect>,
        can_notify: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        for effect in effects {
            match effect {
                PluginEffect::Notify { message, is_error } => {
                    if can_notify {
                        self.show_plugin_notice(message, is_error, cx);
                    }
                }
                PluginEffect::CopyToClipboard { text } => {
                    cx.write_to_clipboard(ClipboardItem::new_string(text));
                }
                PluginEffect::SetCommitMessage { message } => {
                    if let Some(tab) = self.active_tab.and_then(|idx| self.tabs.get(idx)) {
                        tab.view.update(cx, |view, cx| {
                            view.center_mode = CenterMode::Changes;
                            view.message_input.update(cx, |state, cx| {
                                state.set_value(message.as_str(), window, cx);
                            });
                            cx.notify();
                        });
                    }
                }
                PluginEffect::OpenUrl { url } => match validate_http_url(&url) {
                    Ok(valid) => cx.open_url(valid),
                    Err(err) => {
                        self.show_plugin_notice(format!("已阻止打开不安全链接：{err}"), true, cx);
                    }
                },
                PluginEffect::ShowMarkdownDialog { title, markdown } => {
                    crate::plugin_bridge::show_markdown_dialog(window, cx, title, markdown);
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
                    if let Some(tab) = self.active_tab.and_then(|idx| self.tabs.get(idx)) {
                        tab.repo.update(cx, |repo, cx| {
                            repo.refresh(RefreshScope::ALL, cx);
                        });
                    }
                }
                PluginEffect::CloseDialog => {
                    window.close_dialog(cx);
                }
            }
        }
        cx.notify();
    }

    /// Open a native modal dialog rendering a plugin's declarative [`PluginUiView`].
    #[allow(clippy::too_many_arguments)]
    pub(super) fn open_plugin_ui_dialog(
        &mut self,
        plugin_id: String,
        command_id: String,
        base_ctx: PluginContext,
        can_notify: bool,
        view: PluginUiView,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let initial_title = view.title.clone();
        let width = view.clamped_width() as f32;
        let session = cx.new(|cx| {
            PluginUiSession::new(
                plugin_id, command_id, base_ctx, can_notify, view, window, cx,
            )
        });
        let shell = cx.entity().clone();

        window.open_dialog(cx, move |dialog, _, _| {
            let session = session.clone();
            let shell = shell.clone();
            dialog
                .title(initial_title.clone())
                .width(px(width))
                .content(move |content, _, cx| {
                    let s = session.read(cx);
                    let muted = cx.theme().muted;
                    let muted_fg = cx.theme().muted_foreground;
                    let danger = cx.theme().danger;
                    let loading = s.loading;
                    let error = s.error.clone();
                    let root = s.view.root.clone();

                    let body = render_ui_node(&root, "root", &session, &shell, cx);

                    content.child(
                        v_flex()
                            .w_full()
                            .gap_2()
                            .when(loading, |v| {
                                v.child(
                                    div()
                                        .w_full()
                                        .px_2()
                                        .py_1()
                                        .rounded_md()
                                        .bg(muted.opacity(0.45))
                                        .text_xs()
                                        .text_color(muted_fg)
                                        .child("插件处理中…"),
                                )
                            })
                            .when_some(error, |v, err| {
                                v.child(
                                    div()
                                        .w_full()
                                        .px_2()
                                        .py_1()
                                        .rounded_md()
                                        .bg(danger.opacity(0.12))
                                        .text_xs()
                                        .text_color(danger)
                                        .child(format!("插件错误：{err}")),
                                )
                            })
                            .child(
                                div()
                                    .id("plugin-ui-dialog-scroll")
                                    .w_full()
                                    .max_h(px(540.))
                                    .overflow_y_scrollbar()
                                    .child(body),
                            ),
                    )
                })
                .footer(
                    h_flex()
                        .w_full()
                        .justify_end()
                        .child(
                            Button::new("plugin-ui-close")
                                .outline()
                                .label("关闭")
                                .on_click(|_, window, cx| window.close_dialog(cx)),
                        )
                        .into_any_element(),
                )
        });
    }

    /// Open a dedicated Plugins launcher & manager dialog (independent of `Ctrl+P`).
    pub(super) fn open_plugins_dialog(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let initial_lang = AppState::language(cx);
        let shell_entity = cx.entity().clone();
        window.open_dialog(cx, move |dialog, _, _| {
            let shell = shell_entity.clone();
            dialog
                .title(crate::i18n::tr(initial_lang, "插件", "Plugins"))
                .width(px(580.))
                .content(move |content, _, cx| {
                    let lang = AppState::language(cx);
                    let theme = cx.theme();
                    let border = theme.border;
                    let muted = theme.muted;
                    let muted_fg = theme.muted_foreground;
                    let fg = theme.foreground;
                    let primary = theme.primary;
                    let success = theme.success;
                    let danger = theme.danger;

                    let (plugins, plugins_dir) = AppState::plugin_host(cx)
                        .try_lock()
                        .map(|h| (h.plugins().to_vec(), h.plugins_dir().to_path_buf()))
                        .unwrap_or_default();

                    let e_reload = shell.clone();
                    let pdir_open = plugins_dir.clone();
                    let mut col = v_flex().w_full().gap_2().pr_2();
                    col = col.child(
                        h_flex()
                            .w_full()
                            .items_center()
                            .gap_2()
                            .child(
                                div()
                                    .flex_1()
                                    .text_xs()
                                    .text_color(muted_fg)
                                    .child(plugins_dir.display().to_string()),
                            )
                            .child(
                                Button::new("plug-dlg-reload")
                                    .outline()
                                    .compact()
                                    .label(crate::i18n::tr(lang, "重载插件", "Reload"))
                                    .on_click(move |_, window, cx| {
                                        let disabled = AppState::get(cx)
                                            .config
                                            .config()
                                            .disabled_plugins
                                            .clone();
                                        if let Ok(mut host) = AppState::plugin_host(cx).lock() {
                                            host.reload(&disabled);
                                        }
                                        e_reload.update(cx, |_, cx| cx.notify());
                                        window.refresh();
                                    }),
                            )
                            .child(
                                Button::new("plug-dlg-open-dir")
                                    .ghost()
                                    .compact()
                                    .label(crate::i18n::tr(lang, "打开目录", "Open Folder"))
                                    .on_click(move |_, _window, cx| {
                                        let _ = std::fs::create_dir_all(&pdir_open);
                                        let _ = AppState::platform(cx)
                                            .reveal_in_file_manager(&pdir_open);
                                    }),
                            ),
                    );

                    if plugins.is_empty() {
                        col = col.child(div().py_4().text_xs().text_color(muted_fg).child(
                            crate::i18n::tr(lang, "当前未安装任何插件。", "No plugins installed."),
                        ));
                    } else {
                        for p in plugins {
                            let pid = p.manifest.id.clone();
                            let is_active =
                                matches!(p.status, corallum_plugin::PluginStatus::Active);
                            let is_disabled =
                                matches!(p.status, corallum_plugin::PluginStatus::Disabled);
                            let status_color = match p.status {
                                corallum_plugin::PluginStatus::Active => success,
                                corallum_plugin::PluginStatus::Disabled => muted_fg,
                                corallum_plugin::PluginStatus::Faulted(_) => danger,
                            };
                            let e_tog = shell.clone();
                            let pid_tog = pid.clone();

                            let mut card = v_flex()
                                .w_full()
                                .p_2p5()
                                .gap_1p5()
                                .rounded_md()
                                .border_1()
                                .border_color(border)
                                .bg(muted.opacity(0.22))
                                .child(
                                    h_flex()
                                        .w_full()
                                        .items_center()
                                        .gap_2()
                                        .child(
                                            div()
                                                .text_sm()
                                                .font_weight(FontWeight::SEMIBOLD)
                                                .text_color(fg)
                                                .child(format!(
                                                    "{} v{}",
                                                    p.manifest.name, p.manifest.version
                                                )),
                                        )
                                        .child(
                                            div()
                                                .px_1p5()
                                                .py_0p5()
                                                .rounded_sm()
                                                .bg(status_color.opacity(0.14))
                                                .text_xs()
                                                .text_color(status_color)
                                                .child(format!(
                                                    "{} · {}",
                                                    p.manifest.runtime.label(),
                                                    p.status.label()
                                                )),
                                        )
                                        .child(div().flex_1())
                                        .child(
                                            Button::new(format!("plug-dlg-tog-{pid_tog}"))
                                                .outline()
                                                .compact()
                                                .label(if is_disabled {
                                                    crate::i18n::tr(lang, "启用", "Enable")
                                                } else {
                                                    crate::i18n::tr(lang, "禁用", "Disable")
                                                })
                                                .on_click(move |_, window, cx| {
                                                    let state = cx.global_mut::<AppState>();
                                                    let list = &mut state
                                                        .config
                                                        .config_mut()
                                                        .disabled_plugins;
                                                    let enable_now = is_disabled;
                                                    if enable_now {
                                                        list.retain(|x| x != &pid_tog);
                                                    } else if !list.contains(&pid_tog) {
                                                        list.push(pid_tog.clone());
                                                    }
                                                    let _ = state.config.save();
                                                    if let Ok(mut host) = state.plugin_host.lock() {
                                                        host.set_enabled(&pid_tog, enable_now);
                                                    }
                                                    e_tog.update(cx, |_, cx| cx.notify());
                                                    window.refresh();
                                                }),
                                        ),
                                );

                            if !p.manifest.description.trim().is_empty() {
                                card = card.child(
                                    div()
                                        .text_xs()
                                        .text_color(muted_fg)
                                        .child(p.manifest.description.clone()),
                                );
                            }
                            if let corallum_plugin::PluginStatus::Faulted(err) = &p.status {
                                card = card.child(
                                    div()
                                        .text_xs()
                                        .text_color(danger)
                                        .child(format!("Error: {err}")),
                                );
                            }
                            if is_active && !p.manifest.commands.is_empty() {
                                let mut cmd_row = h_flex().w_full().gap_1p5().flex_wrap().pt_1();
                                for cmd in &p.manifest.commands {
                                    let sh = shell.clone();
                                    let p_exec = pid.clone();
                                    let c_exec = cmd.id.clone();
                                    cmd_row = cmd_row.child(
                                        Button::new(format!("plug-dlg-run-{pid}-{c_exec}"))
                                            .primary()
                                            .compact()
                                            .label(cmd.title.clone())
                                            .on_click(move |_, window, cx| {
                                                let sh = sh.clone();
                                                let p_exec = p_exec.clone();
                                                let c_exec = c_exec.clone();
                                                window.close_dialog(cx);
                                                window.defer(cx, move |window, cx| {
                                                    sh.update(cx, |shell, cx| {
                                                        shell.run_plugin_command(
                                                            p_exec, c_exec, window, cx,
                                                        );
                                                    });
                                                });
                                            }),
                                    );
                                }
                                card = card.child(cmd_row);
                            }
                            let _ = primary;
                            col = col.child(card);
                        }
                    }

                    content.child(
                        div()
                            .id("plugins-dialog-scroll")
                            .w_full()
                            .max_h(px(480.))
                            .overflow_y_scrollbar()
                            .child(col),
                    )
                })
                .footer(
                    h_flex()
                        .w_full()
                        .justify_end()
                        .child(
                            Button::new("plug-dlg-close")
                                .outline()
                                .label(crate::i18n::t(initial_lang, "common.close"))
                                .on_click(|_, window, cx| window.close_dialog(cx)),
                        )
                        .into_any_element(),
                )
        });
    }
}

fn tone_color(tone: UiTone, cx: &App) -> Hsla {
    let theme = cx.theme();
    match tone {
        UiTone::Default => theme.foreground,
        UiTone::Muted => theme.muted_foreground,
        UiTone::Info => theme.primary,
        UiTone::Success => theme.success,
        UiTone::Warning => theme.warning,
        UiTone::Danger => theme.danger,
    }
}

fn render_ui_node(
    node: &UiNode,
    path: &str,
    session: &Entity<PluginUiSession>,
    shell: &Entity<MainShell>,
    cx: &App,
) -> AnyElement {
    let theme = cx.theme();
    let border = theme.border;
    let muted = theme.muted;
    let muted_fg = theme.muted_foreground;
    let fg = theme.foreground;
    let mono = theme.mono_font_family.clone();

    match node {
        UiNode::VStack { children, gap } => {
            let mut el = v_flex().w_full().gap(px(gap.unwrap_or(8) as f32));
            for (idx, child) in children.iter().enumerate() {
                el = el.child(render_ui_node(
                    child,
                    &format!("{path}-v{idx}"),
                    session,
                    shell,
                    cx,
                ));
            }
            el.into_any_element()
        }
        UiNode::HStack { children, gap } => {
            let mut el = h_flex()
                .w_full()
                .items_center()
                .flex_wrap()
                .gap(px(gap.unwrap_or(8) as f32));
            for (idx, child) in children.iter().enumerate() {
                el = el.child(render_ui_node(
                    child,
                    &format!("{path}-h{idx}"),
                    session,
                    shell,
                    cx,
                ));
            }
            el.into_any_element()
        }
        UiNode::Divider => div()
            .w_full()
            .h(px(1.))
            .bg(border)
            .my_1()
            .into_any_element(),
        UiNode::Text { text, tone } => div()
            .text_sm()
            .text_color(tone_color(*tone, cx))
            .child(text.clone())
            .into_any_element(),
        UiNode::Heading { text, level } => {
            let (el, weight) = match level.unwrap_or(2) {
                1 => (div().text_lg(), FontWeight::BOLD),
                3 => (div().text_xs(), FontWeight::SEMIBOLD),
                _ => (div().text_sm(), FontWeight::SEMIBOLD),
            };
            el.font_weight(weight)
                .text_color(fg)
                .child(text.clone())
                .into_any_element()
        }
        UiNode::Badge { label, tone } => {
            let color = tone_color(*tone, cx);
            div()
                .px_2()
                .py_0p5()
                .rounded_md()
                .bg(color.opacity(0.14))
                .text_xs()
                .font_weight(FontWeight::MEDIUM)
                .text_color(color)
                .child(label.clone())
                .into_any_element()
        }
        UiNode::Code { code, .. } => div()
            .w_full()
            .p_2()
            .rounded_md()
            .border_1()
            .border_color(border)
            .bg(muted.opacity(0.3))
            .font_family(mono)
            .text_xs()
            .text_color(fg)
            .child(code.clone())
            .into_any_element(),
        UiNode::KeyValue { items } => {
            let mut col = v_flex().w_full().gap_1();
            for item in items {
                col = col.child(
                    h_flex()
                        .w_full()
                        .gap_2()
                        .text_xs()
                        .child(
                            div()
                                .w(px(120.))
                                .flex_shrink_0()
                                .text_color(muted_fg)
                                .truncate()
                                .child(item.label.clone()),
                        )
                        .child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .text_color(tone_color(item.tone, cx))
                                .child(item.value.clone()),
                        ),
                );
            }
            col.into_any_element()
        }
        UiNode::Table { columns, rows } => {
            let mut tbl = v_flex()
                .w_full()
                .rounded_md()
                .border_1()
                .border_color(border)
                .overflow_hidden();
            if !columns.is_empty() {
                let mut hdr = h_flex()
                    .w_full()
                    .px_2()
                    .py_1()
                    .gap_2()
                    .bg(muted.opacity(0.45))
                    .border_b_1()
                    .border_color(border);
                for col in columns {
                    hdr = hdr.child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .truncate()
                            .text_xs()
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(fg)
                            .child(col.clone()),
                    );
                }
                tbl = tbl.child(hdr);
            }
            for (r_idx, row) in rows.iter().enumerate() {
                let mut line = h_flex()
                    .w_full()
                    .px_2()
                    .py_1()
                    .gap_2()
                    .when(r_idx > 0, |l| l.border_t_1().border_color(border));
                for cell in row {
                    line = line.child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .truncate()
                            .text_xs()
                            .text_color(fg)
                            .child(cell.clone()),
                    );
                }
                tbl = tbl.child(line);
            }
            tbl.into_any_element()
        }
        UiNode::Button {
            label,
            action_id,
            variant,
        } => {
            let loading = session.read(cx).loading;
            let btn = Button::new(SharedString::from(format!("pui-btn-{path}-{action_id}")));
            let btn = match variant {
                UiButtonVariant::Primary => btn.primary(),
                UiButtonVariant::Secondary => btn.outline(),
                UiButtonVariant::Outline => btn.outline(),
                UiButtonVariant::Ghost => btn.ghost(),
                UiButtonVariant::Danger => btn.danger(),
            };
            let s_click = session.clone();
            let sh_click = shell.clone();
            let aid = action_id.clone();
            btn.compact()
                .disabled(loading)
                .label(label.clone())
                .on_click(move |_, window, cx| {
                    let sh = sh_click.clone();
                    let aid = aid.clone();
                    s_click.update(cx, |sess, cx| {
                        sess.dispatch_action(aid, sh, window, cx);
                    });
                })
                .into_any_element()
        }
        UiNode::Input { id, label, .. } => {
            let state_opt = session.read(cx).inputs.get(id).cloned();
            let mut col = v_flex().w_full().gap_1();
            if let Some(lbl) = label {
                col = col.child(div().text_xs().text_color(muted_fg).child(lbl.clone()));
            }
            if let Some(state) = state_opt {
                col = col.child(Input::new(&state));
            }
            col.into_any_element()
        }
        UiNode::Textarea { id, label, .. } => {
            let state_opt = session.read(cx).textareas.get(id).cloned();
            let mut col = v_flex().w_full().gap_1();
            if let Some(lbl) = label {
                col = col.child(div().text_xs().text_color(muted_fg).child(lbl.clone()));
            }
            if let Some(state) = state_opt {
                col = col.child(Textarea::new(&state));
            }
            col.into_any_element()
        }
        UiNode::Checkbox { id, label, .. } => {
            let checked = session
                .read(cx)
                .checkboxes
                .get(id)
                .copied()
                .unwrap_or(false);
            let s_click = session.clone();
            let id_owned = id.clone();
            h_flex()
                .id(SharedString::from(format!("pui-chk-{path}-{id}")))
                .gap_2()
                .items_center()
                .cursor_pointer()
                .text_xs()
                .on_click(move |_, window, cx| {
                    let key = id_owned.clone();
                    s_click.update(cx, |sess, cx| {
                        let entry = sess.checkboxes.entry(key).or_insert(false);
                        *entry = !*entry;
                        cx.notify();
                    });
                    window.refresh();
                })
                .child(
                    div()
                        .w(px(14.))
                        .h(px(14.))
                        .rounded_sm()
                        .border_1()
                        .border_color(if checked { theme.primary } else { border })
                        .bg(if checked {
                            theme.primary
                        } else {
                            Hsla::transparent_black()
                        })
                        .flex()
                        .items_center()
                        .justify_center()
                        .text_color(theme.primary_foreground)
                        .child(if checked { "✓" } else { "" }),
                )
                .child(div().text_color(fg).child(label.clone()))
                .into_any_element()
        }
        UiNode::Select {
            id, label, options, ..
        } => {
            let selected = session
                .read(cx)
                .selects
                .get(id)
                .cloned()
                .unwrap_or_default();
            let mut col = v_flex().w_full().gap_1();
            if let Some(lbl) = label {
                col = col.child(div().text_xs().text_color(muted_fg).child(lbl.clone()));
            }
            let mut row = h_flex().w_full().gap_1().flex_wrap();
            for opt in options {
                let is_sel = &selected == opt;
                let btn = Button::new(SharedString::from(format!("pui-sel-{path}-{id}-{opt}")));
                let btn = if is_sel { btn.primary() } else { btn.outline() };
                let s_click = session.clone();
                let id_owned = id.clone();
                let val_owned = opt.clone();
                row = row.child(
                    btn.compact()
                        .label(opt.clone())
                        .on_click(move |_, window, cx| {
                            let key = id_owned.clone();
                            let val = val_owned.clone();
                            s_click.update(cx, |sess, cx| {
                                sess.selects.insert(key, val);
                                cx.notify();
                            });
                            window.refresh();
                        }),
                );
            }
            col.child(row).into_any_element()
        }
    }
}

/// Check whether a prepared plugin command allows UI notifications.
pub(super) fn can_notify_ui(prepared: &corallum_plugin::PreparedCommand) -> bool {
    prepared.has_permission(PluginPermission::NotifyUi)
}
