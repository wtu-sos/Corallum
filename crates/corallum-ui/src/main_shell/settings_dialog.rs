//! Settings dialog for UI language (`zh-CN` / `en-US`), external Diff/Merge/
//! Editor tool presets, custom scripts, Windows Explorer context menu, plugins,
//! update channel, and pre-commit hooks (`config.toml`).

use corallum_workspace::{
    AppLanguage, CustomScript, PreCommitHook, StatusUntrackedMode, ThemePreset, ToolSetting,
    UpdateChannel,
};
use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::input::{Input, InputState};
use gpui_kit::component::scroll::ScrollableElement as _;
use gpui_kit::component::{ActiveTheme as _, WindowExt as _, h_flex, v_flex};
use gpui_kit::prelude::*;
use gpui_kit::*;

use super::MainShell;
use crate::app_state::AppState;
use crate::dialogs;
use crate::i18n;
use crate::widgets;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub(super) enum SettingsCategory {
    #[default]
    General,
    Git,
    Tools,
    Automation,
    System,
}

impl SettingsCategory {
    const ALL: [Self; 5] = [
        Self::General,
        Self::Git,
        Self::Tools,
        Self::Automation,
        Self::System,
    ];

    fn id(self) -> &'static str {
        match self {
            Self::General => "general",
            Self::Git => "git",
            Self::Tools => "tools",
            Self::Automation => "automation",
            Self::System => "system",
        }
    }

    fn icon(self) -> &'static str {
        match self {
            Self::General => "icons/settings.svg",
            Self::Git => "icons/git-branch.svg",
            Self::Tools => "icons/wrench.svg",
            Self::Automation => "icons/blocks.svg",
            Self::System => "icons/file-text.svg",
        }
    }

    fn label(self, lang: AppLanguage) -> &'static str {
        match self {
            Self::General => i18n::tr(lang, "常规", "General"),
            Self::Git => i18n::tr(lang, "Git 与性能", "Git & Perf"),
            Self::Tools => i18n::tr(lang, "工具与集成", "Tools"),
            Self::Automation => i18n::tr(lang, "自动化与插件", "Automation"),
            Self::System => i18n::tr(lang, "日志与配置", "System"),
        }
    }
}

fn settings_card(border: Hsla, muted: Hsla) -> Div {
    v_flex()
        .w_full()
        .gap_2()
        .p_3()
        .rounded_md()
        .border_1()
        .border_color(border.opacity(0.6))
        .bg(muted.opacity(0.14))
}

impl MainShell {
    pub(super) fn open_settings_dialog(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.open_settings_dialog_at(SettingsCategory::General, window, cx);
    }

    pub(super) fn open_settings_dialog_at(
        &mut self,
        initial_category: SettingsCategory,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let initial_lang = AppState::language(cx);
        let entity = cx.entity().clone();
        let active_category = cx.new(|_| initial_category);

        window.open_dialog(cx, move |dialog, _, _| {
            let entity = entity.clone();
            let active_category = active_category.clone();
            dialog
                .title(i18n::t(initial_lang, "settings.title"))
                .width(px(740.))
                .content(move |content, _, cx| {
                    // Always read live state inside `content` so every toggle
                    // updates immediately in place without closing the dialog.
                    let (cfg, detected, update_status_msg, config_path) = {
                        let state = AppState::get(cx);
                        (
                            state.config.config().clone(),
                            state.detected_tools.clone(),
                            state.update_status_msg.clone(),
                            state.config.file_path().to_path_buf(),
                        )
                    };
                    let category = *active_category.read(cx);
                    let lang = cfg.language;
                    let border = cx.theme().border;
                    let primary = cx.theme().primary;
                    let muted = cx.theme().muted;
                    let muted_fg = cx.theme().muted_foreground;
                    let fg = cx.theme().foreground;
                    let danger = cx.theme().danger;

                    let mut col = v_flex().gap_3().w_full().pr_2();

                    // ---- General: Language ----
                    if category == SettingsCategory::General {
                        let e_zh = entity.clone();
                        let e_en = entity.clone();
                        col = col.child(
                            settings_card(border, muted)
                                .child(
                                    div()
                                        .text_sm()
                                        .font_weight(FontWeight::SEMIBOLD)
                                        .child(i18n::t(lang, "settings.language")),
                                )
                                .child(
                                    h_flex()
                                        .gap_2()
                                        .child(
                                            if cfg.language == AppLanguage::ZhCn {
                                                Button::new("set-lang-zh").primary()
                                            } else {
                                                Button::new("set-lang-zh").outline()
                                            }
                                            .compact()
                                            .label("简体中文 (zh-CN)")
                                            .tooltip("将界面语言切换为简体中文")
                                            .on_click(move |_, window, cx| {
                                                let state = cx.global_mut::<AppState>();
                                                state.config.config_mut().language =
                                                    AppLanguage::ZhCn;
                                                let _ = state.config.save();
                                                e_zh.update(cx, |_, cx| cx.notify());
                                                window.refresh();
                                            }),
                                        )
                                        .child(
                                            if cfg.language == AppLanguage::EnUs {
                                                Button::new("set-lang-en").primary()
                                            } else {
                                                Button::new("set-lang-en").outline()
                                            }
                                            .compact()
                                            .label("English (en-US)")
                                            .tooltip("Switch interface language to English")
                                            .on_click(move |_, window, cx| {
                                                let state = cx.global_mut::<AppState>();
                                                state.config.config_mut().language =
                                                    AppLanguage::EnUs;
                                                let _ = state.config.save();
                                                e_en.update(cx, |_, cx| cx.notify());
                                                window.refresh();
                                            }),
                                        ),
                                ),
                        );
                    }

                    // ---- General: Theme color preset (Default neutral vs Swiss Coral + plugin theme) ----
                    if category == SettingsCategory::General {
                        let preset = cfg.theme_preset;
                        let active_plugin_theme = crate::ui_kit::active_plugin_style_name(cx);
                        let e_def = entity.clone();
                        let e_sw = entity.clone();
                        let e_rst = entity.clone();
                        col = col.child(
                            settings_card(border, muted)
                                .child(
                                    h_flex()
                                        .gap_2()
                                        .items_center()
                                        .child(
                                            div()
                                                .text_sm()
                                                .font_weight(FontWeight::SEMIBOLD)
                                                .child(i18n::t(lang, "settings.appearance")),
                                        )
                                        .when_some(active_plugin_theme.clone(), |row, name| {
                                            row.child(
                                                div()
                                                    .text_xs()
                                                    .text_color(muted_fg)
                                                    .child(name),
                                            )
                                        }),
                                )
                                .child(
                                    h_flex()
                                        .gap_2()
                                        .flex_wrap()
                                        .child(
                                            if active_plugin_theme.is_none()
                                                && preset == ThemePreset::Default
                                            {
                                                Button::new("set-preset-default").primary()
                                            } else {
                                                Button::new("set-preset-default").outline()
                                            }
                                            .compact()
                                            .label(i18n::t(lang, "settings.preset_default"))
                                            .tooltip("使用简洁中性的默认主题配色")
                                            .on_click(move |_, window, cx| {
                                                let state = cx.global_mut::<AppState>();
                                                state.config.config_mut().theme_preset =
                                                    ThemePreset::Default;
                                                let _ = state.config.save();
                                                crate::ui_kit::apply_theme_preset(cx, false);
                                                e_def.update(cx, |_, cx| cx.notify());
                                                window.refresh();
                                            }),
                                        )
                                        .child(
                                            if active_plugin_theme.is_none()
                                                && preset == ThemePreset::SwissCoral
                                            {
                                                Button::new("set-preset-coral").primary()
                                            } else {
                                                Button::new("set-preset-coral").outline()
                                            }
                                            .compact()
                                            .label(i18n::t(lang, "settings.preset_coral"))
                                            .tooltip("启用 Swiss Coral 珊瑚红强调配色")
                                            .on_click(move |_, window, cx| {
                                                let state = cx.global_mut::<AppState>();
                                                state.config.config_mut().theme_preset =
                                                    ThemePreset::SwissCoral;
                                                let _ = state.config.save();
                                                crate::ui_kit::apply_theme_preset(cx, true);
                                                e_sw.update(cx, |_, cx| cx.notify());
                                                window.refresh();
                                            }),
                                        )
                                        .when(active_plugin_theme.is_some(), |row| {
                                            row.child(
                                                Button::new("set-preset-reset-plugin")
                                                    .ghost()
                                                    .compact()
                                                    .label(i18n::t(
                                                        lang,
                                                        "settings.clear_plugin_style",
                                                    ))
                                                    .tooltip("清除当前样式插件应用的配色与背景图")
                                                    .on_click(move |_, window, cx| {
                                                        let swiss =
                                                            AppState::get(cx).config.config().theme_preset
                                                                == ThemePreset::SwissCoral;
                                                        crate::ui_kit::reset_plugin_theme(
                                                            cx, swiss,
                                                        );
                                                        e_rst.update(cx, |_, cx| cx.notify());
                                                        window.refresh();
                                                    }),
                                            )
                                        }),
                                ),
                        );
                    }

                    // ---- Git & Performance: Status scan mode ----
                    if category == SettingsCategory::Git {
                        let mode = cfg.status_untracked_mode;
                        let mut mode_row = h_flex().gap_1().flex_wrap().items_center();
                        for (val, id_sfx, zh, en) in [
                            (
                                StatusUntrackedMode::All,
                                "all",
                                "全部文件 (-uall)",
                                "All files (-uall)",
                            ),
                            (
                                StatusUntrackedMode::Normal,
                                "normal",
                                "常规 (-unormal)",
                                "Normal (-unormal)",
                            ),
                            (
                                StatusUntrackedMode::No,
                                "no",
                                "忽略未追踪 (-uno)",
                                "Ignore untracked (-uno)",
                            ),
                        ] {
                            let e_m = entity.clone();
                            mode_row = mode_row.child(
                                if mode == val {
                                    Button::new(format!("set-status-u-{id_sfx}")).primary()
                                } else {
                                    Button::new(format!("set-status-u-{id_sfx}")).outline()
                                }
                                .compact()
                                .label(i18n::tr(lang, zh, en))
                                .tooltip(i18n::tr(
                                    lang,
                                    "控制 git status 扫描未追踪文件的粒度；大仓库切换为 -unormal 或 -uno 可显著提速",
                                    "Controls git status untracked file scanning; -unormal or -uno is much faster on large repos",
                                ))
                                .on_click(move |_, window, cx| {
                                    let state = cx.global_mut::<AppState>();
                                    state.config.config_mut().status_untracked_mode = val;
                                    let _ = state.config.save();
                                    e_m.update(cx, |shell, cx| {
                                        for tab in &shell.tabs {
                                            tab.repo.update(cx, |repo, cx| {
                                                repo.refresh(
                                                    corallum_workspace::RefreshScope::STATUS,
                                                    cx,
                                                );
                                            });
                                        }
                                        cx.notify();
                                    });
                                    window.refresh();
                                }),
                            );
                        }
                        col = col.child(
                            settings_card(border, muted)
                                .child(
                                    div()
                                        .text_sm()
                                        .font_weight(FontWeight::SEMIBOLD)
                                        .child(i18n::tr(
                                            lang,
                                            "状态扫描模式 (git status)",
                                            "Status Scan Mode (git status)",
                                        )),
                                )
                                .child(mode_row)
                                .child(div().text_xs().text_color(muted_fg).child(i18n::tr(
                                    lang,
                                    "默认保持 -uall 显示全部未追踪文件；若第三方大仓库状态刷新较慢，可切换为 -unormal 或 -uno。",
                                    "Defaults to -uall; switch to -unormal or -uno to speed up large repositories.",
                                ))),
                        );
                    }

                    // ---- Git & Performance: Full-refresh global concurrency limit ----
                    if category == SettingsCategory::Git {
                        let max_refresh = cfg.effective_refresh_max_concurrency();
                        let mut refresh_row = h_flex().gap_1().flex_wrap().items_center();
                        for n in [1usize, 2, 3, 4] {
                            let e_r = entity.clone();
                            refresh_row = refresh_row.child(
                                if max_refresh == n {
                                    Button::new(format!("set-refresh-max-{n}")).primary()
                                } else {
                                    Button::new(format!("set-refresh-max-{n}")).outline()
                                }
                                .compact()
                                .label(if lang == AppLanguage::ZhCn {
                                    format!("{n} 个仓库")
                                } else {
                                    format!("{n} repos")
                                })
                                .tooltip(i18n::tr(
                                    lang,
                                    "同时最多对 N 个仓库执行全量刷新；启动/切换工作区时优先立即刷新当前激活仓库，其余仓库排队等待",
                                    "Maximum repositories refreshed concurrently; the active repository refreshes first and others queue",
                                ))
                                .on_click(move |_, window, cx| {
                                    {
                                        let state = cx.global_mut::<AppState>();
                                        state.config.config_mut().refresh_max_concurrency = n;
                                        let _ = state.config.save();
                                    }
                                    crate::refresh_scheduler::pump_refresh_scheduler(cx);
                                    e_r.update(cx, |_, cx| cx.notify());
                                    window.refresh();
                                }),
                            );
                        }
                        col = col.child(
                            settings_card(border, muted)
                                .child(
                                    div()
                                        .text_sm()
                                        .font_weight(FontWeight::SEMIBOLD)
                                        .child(i18n::tr(
                                            lang,
                                            "全量刷新并发上限",
                                            "Full Refresh Concurrency Limit",
                                        )),
                                )
                                .child(refresh_row)
                                .child(div().text_xs().text_color(muted_fg).child(i18n::tr(
                                    lang,
                                    "同时最多刷新的仓库数量（默认 2，可在 config.toml 的 refresh_max_concurrency 中调整 1–8）；当前激活仓库始终优先刷新，其余在完成后按上限依次刷新。",
                                    "Maximum repositories refreshed at once (default 2; tune refresh_max_concurrency 1–8 in config.toml). The active repository always refreshes first, then others in order within the limit.",
                                ))),
                        );
                    }

                    // ---- Git & Performance: Git pull --autostash option ----
                    if category == SettingsCategory::Git {
                        let autostash = cfg.pull_autostash;
                        let mut pull_row = h_flex().gap_1().flex_wrap().items_center();
                        for (val, id_sfx, zh, en) in [
                            (
                                true,
                                "on",
                                "启用 --autostash（默认）",
                                "Enable --autostash (default)",
                            ),
                            (false, "off", "关闭 --autostash", "Disable --autostash"),
                        ] {
                            let e_p = entity.clone();
                            pull_row = pull_row.child(
                                if autostash == val {
                                    Button::new(format!("set-pull-autostash-{id_sfx}")).primary()
                                } else {
                                    Button::new(format!("set-pull-autostash-{id_sfx}")).outline()
                                }
                                .compact()
                                .label(i18n::tr(lang, zh, en))
                                .tooltip(i18n::tr(
                                    lang,
                                    "Pull 前自动暂存已跟踪文件的本地改动并在拉取后恢复；冲突时保留 stash 不丢弃数据",
                                    "Automatically stash tracked local changes before Pull and reapply afterwards; keeps stash on conflict",
                                ))
                                .on_click(move |_, window, cx| {
                                    let state = cx.global_mut::<AppState>();
                                    state.config.config_mut().pull_autostash = val;
                                    let _ = state.config.save();
                                    e_p.update(cx, |_, cx| cx.notify());
                                    window.refresh();
                                }),
                            );
                        }
                        col = col.child(
                            settings_card(border, muted)
                                .child(
                                    div()
                                        .text_sm()
                                        .font_weight(FontWeight::SEMIBOLD)
                                        .child(i18n::tr(
                                            lang,
                                            "Git Pull 选项",
                                            "Git Pull Options",
                                        )),
                                )
                                .child(pull_row)
                                .child(div().text_xs().text_color(muted_fg).child(i18n::tr(
                                    lang,
                                    "开启后执行 git pull --autostash（仅暂存已跟踪改动，不含未跟踪文件；若恢复冲突会保留在 Stashes 列表中）。",
                                    "Runs git pull --autostash (stashes tracked changes only; conflicts remain safely in Stashes).",
                                ))),
                        );
                    }

                    // ---- Tools: External Diff / Merge tools ----
                    if category == SettingsCategory::Tools {
                        let diff_setting = cfg.external_diff_tool.clone();
                    let diff_is_none = diff_setting.preset_id == "none";
                    let diff_is_custom =
                        !diff_is_none && !diff_setting.program.trim().is_empty();
                    let diff_presets: Vec<_> =
                        detected.iter().filter(|t| t.supports_diff).collect();
                    let mut diff_row = h_flex().gap_1().flex_wrap().items_center();
                    {
                        let e_none = entity.clone();
                        diff_row = diff_row.child(
                            if diff_is_none {
                                Button::new("set-diff-none").primary()
                            } else {
                                Button::new("set-diff-none").outline()
                            }
                            .compact()
                            .label(i18n::t(lang, "settings.tool_none"))
                            .on_click(move |_, window, cx| {
                                let state = cx.global_mut::<AppState>();
                                state.config.config_mut().external_diff_tool = ToolSetting {
                                    preset_id: "none".to_string(),
                                    program: String::new(),
                                    args: Vec::new(),
                                };
                                let _ = state.config.save();
                                e_none.update(cx, |_, cx| cx.notify());
                                window.refresh();
                            }),
                        );
                    }
                    for tool in &diff_presets {
                        let id = tool.id.clone();
                        let selected =
                            !diff_is_none && !diff_is_custom && diff_setting.preset_id == id;
                        let e_pick = entity.clone();
                        diff_row = diff_row.child(
                            if selected {
                                Button::new(format!("set-diff-{id}")).primary()
                            } else {
                                Button::new(format!("set-diff-{id}")).outline()
                            }
                            .compact()
                            .label(tool.name.clone())
                            .tooltip("将该工具设为默认外部 Diff 对比工具")
                            .on_click(move |_, window, cx| {
                                let state = cx.global_mut::<AppState>();
                                state.config.config_mut().external_diff_tool = ToolSetting {
                                    preset_id: id.clone(),
                                    program: String::new(),
                                    args: Vec::new(),
                                };
                                let _ = state.config.save();
                                e_pick.update(cx, |_, cx| cx.notify());
                                window.refresh();
                            }),
                        );
                    }
                    {
                        let e_cust = entity.clone();
                        let init_prog = diff_setting.program.clone();
                        let init_args = diff_setting.args.join(" ");
                        diff_row = diff_row.child(
                            if diff_is_custom {
                                Button::new("set-diff-custom").primary()
                            } else {
                                Button::new("set-diff-custom").outline()
                            }
                            .compact()
                            .label(i18n::t(lang, "settings.tool_custom"))
                            .tooltip("选择自定义外部 Diff 工具可执行文件")
                            .on_click(move |_, window, cx| {
                                let receiver = cx.prompt_for_paths(PathPromptOptions {
                                    files: true,
                                    directories: false,
                                    multiple: false,
                                    prompt: Some("选择外部 Diff 工具可执行文件".into()),
                                });
                                let e_inner = e_cust.clone();
                                let prev_args = init_args.clone();
                                let _prev_prog = init_prog.clone();
                                window
                                    .spawn(cx, async move |cx| {
                                        if let Ok(Ok(Some(paths))) = receiver.await
                                            && let Some(path) = paths.into_iter().next()
                                        {
                                            let prog = path.display().to_string();
                                            let _ = cx.update(|window, cx| {
                                                let args = if prev_args.trim().is_empty() {
                                                    vec!["$LOCAL".into(), "$REMOTE".into()]
                                                } else {
                                                    prev_args
                                                        .split_whitespace()
                                                        .map(str::to_string)
                                                        .collect()
                                                };
                                                let state = cx.global_mut::<AppState>();
                                                state.config.config_mut().external_diff_tool =
                                                    ToolSetting {
                                                        preset_id: "custom".to_string(),
                                                        program: prog,
                                                        args,
                                                    };
                                                let _ = state.config.save();
                                                e_inner.update(cx, |_, cx| cx.notify());
                                                window.refresh();
                                            });
                                        }
                                    })
                                    .detach();
                            }),
                        );
                    }
                    let diff_custom_label = diff_is_custom.then(|| {
                        let args = if diff_setting.args.is_empty() {
                            "$LOCAL $REMOTE".to_string()
                        } else {
                            diff_setting.args.join(" ")
                        };
                        format!("{}  [{args}]", diff_setting.program)
                    });

                    let merge_setting = cfg.external_merge_tool.clone();
                    let merge_is_none = merge_setting.preset_id == "none"
                        || (merge_setting.preset_id.trim().is_empty()
                            && merge_setting.program.trim().is_empty());
                    let merge_is_custom =
                        !merge_is_none && !merge_setting.program.trim().is_empty();
                    let merge_presets: Vec<_> =
                        detected.iter().filter(|t| t.supports_merge).collect();
                    let mut merge_row = h_flex().gap_1().flex_wrap().items_center();
                    {
                        let e_none = entity.clone();
                        merge_row = merge_row.child(
                            if merge_is_none {
                                Button::new("set-merge-none").primary()
                            } else {
                                Button::new("set-merge-none").outline()
                            }
                            .compact()
                            .label(i18n::t(lang, "settings.tool_none"))
                            .on_click(move |_, window, cx| {
                                let state = cx.global_mut::<AppState>();
                                state.config.config_mut().external_merge_tool = ToolSetting {
                                    preset_id: "none".to_string(),
                                    program: String::new(),
                                    args: Vec::new(),
                                };
                                let _ = state.config.save();
                                e_none.update(cx, |_, cx| cx.notify());
                                window.refresh();
                            }),
                        );
                    }
                    for tool in &merge_presets {
                        let id = tool.id.clone();
                        let selected =
                            !merge_is_none && !merge_is_custom && merge_setting.preset_id == id;
                        let e_pick = entity.clone();
                        merge_row = merge_row.child(
                            if selected {
                                Button::new(format!("set-merge-{id}")).primary()
                            } else {
                                Button::new(format!("set-merge-{id}")).outline()
                            }
                            .compact()
                            .label(tool.name.clone())
                            .tooltip("将该工具设为默认外部三方合并工具")
                            .on_click(move |_, window, cx| {
                                let state = cx.global_mut::<AppState>();
                                state.config.config_mut().external_merge_tool = ToolSetting {
                                    preset_id: id.clone(),
                                    program: String::new(),
                                    args: Vec::new(),
                                };
                                let _ = state.config.save();
                                e_pick.update(cx, |_, cx| cx.notify());
                                window.refresh();
                            }),
                        );
                    }
                    {
                        let e_cust = entity.clone();
                        let init_args = merge_setting.args.join(" ");
                        merge_row = merge_row.child(
                            if merge_is_custom {
                                Button::new("set-merge-custom").primary()
                            } else {
                                Button::new("set-merge-custom").outline()
                            }
                            .compact()
                            .label(i18n::t(lang, "settings.tool_custom"))
                            .tooltip("选择自定义外部三方 Merge 工具可执行文件")
                            .on_click(move |_, window, cx| {
                                let receiver = cx.prompt_for_paths(PathPromptOptions {
                                    files: true,
                                    directories: false,
                                    multiple: false,
                                    prompt: Some("选择外部 Merge 工具可执行文件".into()),
                                });
                                let e_inner = e_cust.clone();
                                let prev_args = init_args.clone();
                                window
                                    .spawn(cx, async move |cx| {
                                        if let Ok(Ok(Some(paths))) = receiver.await
                                            && let Some(path) = paths.into_iter().next()
                                        {
                                            let prog = path.display().to_string();
                                            let _ = cx.update(|window, cx| {
                                                let args = if prev_args.trim().is_empty() {
                                                    vec![
                                                        "$LOCAL".into(),
                                                        "$REMOTE".into(),
                                                        "$BASE".into(),
                                                        "$MERGED".into(),
                                                    ]
                                                } else {
                                                    prev_args
                                                        .split_whitespace()
                                                        .map(str::to_string)
                                                        .collect()
                                                };
                                                let state = cx.global_mut::<AppState>();
                                                state.config.config_mut().external_merge_tool =
                                                    ToolSetting {
                                                        preset_id: "custom".to_string(),
                                                        program: prog,
                                                        args,
                                                    };
                                                let _ = state.config.save();
                                                e_inner.update(cx, |_, cx| cx.notify());
                                                window.refresh();
                                            });
                                        }
                                    })
                                    .detach();
                            }),
                        );
                    }
                    let merge_custom_label = merge_is_custom.then(|| {
                        let args = if merge_setting.args.is_empty() {
                            "$LOCAL $REMOTE $BASE $MERGED".to_string()
                        } else {
                            merge_setting.args.join(" ")
                        };
                        format!("{}  [{args}]", merge_setting.program)
                    });

                    let e_redetect = entity.clone();
                    col = col
                        .child(
                            settings_card(border, muted)
                                .child(
                                    h_flex()
                                        .w_full()
                                        .items_center()
                                        .child(
                                            div()
                                                .text_sm()
                                                .font_weight(FontWeight::SEMIBOLD)
                                                .child(i18n::t(lang, "settings.diff_tool")),
                                        )
                                        .child(div().flex_1())
                                        .child(
                                            Button::new("set-tools-redetect")
                                                .ghost()
                                                .compact()
                                                .label(i18n::t(lang, "settings.tool_redetect"))
                                                .on_click(move |_, window, cx| {
                                                    let fresh = AppState::platform(cx)
                                                        .detect_external_tools();
                                                    cx.global_mut::<AppState>().detected_tools =
                                                        fresh;
                                                    e_redetect.update(cx, |_, cx| cx.notify());
                                                    window.refresh();
                                                }),
                                        ),
                                )
                                .child(diff_row)
                                .when_some(diff_custom_label, |v, txt| {
                                    v.child(
                                        div()
                                            .text_xs()
                                            .text_color(muted_fg)
                                            .truncate()
                                            .child(txt),
                                    )
                                }),
                        )
                        .child(
                            settings_card(border, muted)
                                .child(
                                    div()
                                        .text_sm()
                                        .font_weight(FontWeight::SEMIBOLD)
                                        .child(i18n::t(lang, "settings.merge_tool")),
                                )
                                .child(merge_row)
                                .when_some(merge_custom_label, |v, txt| {
                                    v.child(
                                        div()
                                            .text_xs()
                                            .text_color(muted_fg)
                                            .truncate()
                                            .child(txt),
                                    )
                                }),
                        );
                    }

                    // ---- Automation: Custom scripts ----
                    if category == SettingsCategory::Automation {
                        let mut scripts_col = v_flex().gap_1();
                    for script in &cfg.custom_scripts {
                        let sid = script.id.clone();
                        let e_del = entity.clone();
                        scripts_col = scripts_col.child(
                            h_flex()
                                .w_full()
                                .px_2()
                                .py_1()
                                .gap_2()
                                .rounded_md()
                                .bg(muted.opacity(0.35))
                                .items_center()
                                .child(
                                    div()
                                        .text_xs()
                                        .font_weight(FontWeight::SEMIBOLD)
                                        .child(script.name.clone()),
                                )
                                .child(
                                    div()
                                        .flex_1()
                                        .min_w_0()
                                        .truncate()
                                        .text_xs()
                                        .text_color(muted_fg)
                                        .child(format!(
                                            "{} {}",
                                            script.command,
                                            script.args.join(" ")
                                        )),
                                )
                                .child(
                                    Button::new(format!("set-script-del-{sid}"))
                                        .ghost()
                                        .compact()
                                        .label(i18n::t(lang, "common.delete"))
                                        .tooltip("从设置中删除该自定义脚本")
                                        .on_click(move |_, window, cx| {
                                            let state = cx.global_mut::<AppState>();
                                            state
                                                .config
                                                .config_mut()
                                                .custom_scripts
                                                .retain(|s| s.id != sid);
                                            let _ = state.config.save();
                                            e_del.update(cx, |_, cx| cx.notify());
                                            window.refresh();
                                        }),
                                ),
                        );
                    }
                    let e_add = entity.clone();
                    col = col.child(
                        settings_card(border, muted)
                            .child(
                                h_flex()
                                    .w_full()
                                    .items_center()
                                    .child(
                                        div()
                                            .text_sm()
                                            .font_weight(FontWeight::SEMIBOLD)
                                            .child(i18n::t(lang, "settings.scripts")),
                                    )
                                    .child(div().flex_1())
                                    .child(
                                        Button::new("set-script-add")
                                            .outline()
                                            .compact()
                                            .label(i18n::t(lang, "settings.add_script"))
                                            .tooltip("添加一条可在命令面板执行的自定义脚本")
                                            .on_click(move |_, window, cx| {
                                                let e_inner = e_add.clone();
                                                window.close_dialog(cx);
                                                dialogs::prompt_input_dialog(
                                                    window,
                                                    cx,
                                                    "添加自定义脚本",
                                                    "格式：名称 | 命令 | 参数1 参数2（支持 {repo} {branch} {commit} {file}）",
                                                    "示例：打开终端检查 | pwsh.exe | -NoExit -Command \"Set-Location '{repo}'\"",
                                                    None,
                                                    i18n::t(lang, "common.create"),
                                                    false,
                                                    move |raw, window, cx| {
                                                        let parts: Vec<&str> = raw
                                                            .splitn(3, '|')
                                                            .map(str::trim)
                                                            .collect();
                                                        if parts.len() >= 2
                                                            && !parts[0].is_empty()
                                                            && !parts[1].is_empty()
                                                        {
                                                            let args = parts
                                                                .get(2)
                                                                .map(|s| {
                                                                    s.split_whitespace()
                                                                        .map(str::to_string)
                                                                        .collect()
                                                                })
                                                                .unwrap_or_default();
                                                            let script = CustomScript {
                                                                id: uuid::Uuid::new_v4()
                                                                    .simple()
                                                                    .to_string()[..8]
                                                                    .to_string(),
                                                                name: parts[0].to_string(),
                                                                command: parts[1].to_string(),
                                                                args,
                                                                show_in_menu: true,
                                                                show_in_palette: true,
                                                            };
                                                            let state = cx.global_mut::<AppState>();
                                                            state
                                                                .config
                                                                .config_mut()
                                                                .custom_scripts
                                                                .push(script);
                                                            let _ = state.config.save();
                                                        }
                                                        let e_reopen = e_inner.clone();
                                                        window.defer(cx, move |window, cx| {
                                                            e_reopen.update(cx, |shell, cx| {
                                                                shell.open_settings_dialog_at(
                                                                    SettingsCategory::Automation,
                                                                    window,
                                                                    cx,
                                                                );
                                                                cx.notify();
                                                            });
                                                        });
                                                    },
                                                );
                                            }),
                                    ),
                            )
                            .child(scripts_col),
                    );
                    }

                    // ---- Tools: Windows Explorer context menu integration (HKCU, zero elevation) ----
                    #[cfg(windows)]
                    if category == SettingsCategory::Tools {
                        let installed = AppState::platform(cx).explorer_context_menu_installed();
                        let e_exp = entity.clone();
                        col = col.child(
                            settings_card(border, muted)
                                .child(
                                    div()
                                        .text_sm()
                                        .font_weight(FontWeight::SEMIBOLD)
                                        .child(i18n::t(lang, "settings.explorer")),
                                )
                                .child(
                                    h_flex()
                                        .gap_2()
                                        .items_center()
                                        .child(
                                            if installed {
                                                Button::new("set-explorer-toggle")
                                                    .outline()
                                                    .label(i18n::t(
                                                        lang,
                                                        "settings.explorer_uninstall",
                                                    ))
                                                    .tooltip("从当前用户注册表移除资源管理器右键菜单项")
                                            } else {
                                                Button::new("set-explorer-toggle")
                                                    .primary()
                                                    .label(i18n::t(
                                                        lang,
                                                        "settings.explorer_install",
                                                    ))
                                                    .tooltip(
                                                        "免管理员权限安装 Windows 资源管理器右键菜单（在 Corallum 中打开）",
                                                    )
                                            }
                                            .compact()
                                            .on_click(move |_, window, cx| {
                                                let platform = AppState::platform(cx);
                                                let installed_now =
                                                    platform.explorer_context_menu_installed();
                                                let res: Result<(), String> = if installed_now {
                                                    platform
                                                        .uninstall_explorer_context_menu()
                                                        .map_err(|e| e.to_string())
                                                } else {
                                                    std::env::current_exe()
                                                        .map_err(|e| e.to_string())
                                                        .and_then(|exe| {
                                                            platform
                                                                .install_explorer_context_menu(&exe)
                                                                .map_err(|e| e.to_string())
                                                        })
                                                };
                                                if let Err(err) = res {
                                                    e_exp.update(cx, |shell, cx| {
                                                        shell.manager_error = Some(format!(
                                                            "资源管理器右键菜单操作失败：{err}"
                                                        ));
                                                        cx.notify();
                                                    });
                                                } else {
                                                    e_exp.update(cx, |_, cx| cx.notify());
                                                }
                                                window.refresh();
                                            }),
                                        )
                                        .child(div().text_xs().text_color(muted_fg).child(
                                            if installed {
                                                i18n::t(lang, "settings.explorer_installed")
                                            } else {
                                                i18n::t(lang, "settings.explorer_not_installed")
                                            },
                                        )),
                                ),
                        );
                    }

                    // ---- Automation: Plugin Manager ----
                    if category == SettingsCategory::Automation {
                        let plugins_snapshot = AppState::plugin_host(cx)
                            .try_lock()
                            .map(|h| (h.plugins().to_vec(), h.plugins_dir().to_path_buf()))
                            .unwrap_or_default();
                        let e_reload = entity.clone();
                        let pdir_open = plugins_snapshot.1.clone();
                        let mut p_col = settings_card(border, muted);
                        p_col = p_col.child(
                            h_flex()
                                .w_full()
                                .items_center()
                                .gap_1()
                                .child(
                                    div()
                                        .text_sm()
                                        .font_weight(FontWeight::SEMIBOLD)
                                        .child(format!(
                                            "{} ({})",
                                            i18n::t(lang, "settings.plugins"),
                                            plugins_snapshot.0.len()
                                        )),
                                )
                                .child(div().flex_1())
                                .child(
                                    Button::new("set-plugins-reload")
                                        .outline()
                                        .compact()
                                        .label(i18n::t(lang, "settings.plugins_reload"))
                                        .tooltip("重新扫描插件目录并加载 plugin.toml 清单")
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
                                    Button::new("set-plugins-open-dir")
                                        .ghost()
                                        .compact()
                                        .label(i18n::t(lang, "settings.plugins_open_dir"))
                                        .tooltip("在文件管理器中打开插件安装目录")
                                        .on_click(move |_, _window, cx| {
                                            let _ = std::fs::create_dir_all(&pdir_open);
                                            let _ = AppState::platform(cx)
                                                .reveal_in_file_manager(&pdir_open);
                                        }),
                                ),
                        );
                        if plugins_snapshot.0.is_empty() {
                            p_col = p_col.child(div().text_xs().text_color(muted_fg).child(
                                format!(
                                    "未发现插件（将 plugin.toml 放入 {}）",
                                    plugins_snapshot.1.display()
                                ),
                            ));
                        } else {
                            for p in plugins_snapshot.0 {
                                let pid = p.manifest.id.clone();
                                let is_disabled = matches!(
                                    p.status,
                                    corallum_plugin::PluginStatus::Disabled
                                );
                                let is_active =
                                    matches!(p.status, corallum_plugin::PluginStatus::Active);
                                let first_cmd = p.manifest.commands.first().map(|c| c.id.clone());
                                let e_tog = entity.clone();
                                let e_run = entity.clone();
                                let pid_run = pid.clone();
                                let perms: Vec<&'static str> =
                                    p.manifest.permissions.iter().map(|pm| pm.label()).collect();
                                p_col = p_col.child(
                                    h_flex()
                                        .w_full()
                                        .px_2()
                                        .py_1()
                                        .gap_2()
                                        .rounded_md()
                                        .bg(muted.opacity(0.3))
                                        .items_center()
                                        .child(
                                            div()
                                                .text_xs()
                                                .font_weight(FontWeight::SEMIBOLD)
                                                .child(format!(
                                                    "{} v{}",
                                                    p.manifest.name, p.manifest.version
                                                )),
                                        )
                                        .child(div().text_xs().text_color(muted_fg).child(format!(
                                            "[{} · {} · {}]",
                                            p.manifest.runtime.label(),
                                            p.status.label(),
                                            perms.join(",")
                                        )))
                                        .child(div().flex_1())
                                        .when_some(
                                            if is_active { first_cmd } else { None },
                                            |row, cmd_id| {
                                                let e_run = e_run.clone();
                                                let pid_run = pid_run.clone();
                                                row.child(
                                                    Button::new(format!("set-plug-run-{pid_run}"))
                                                        .primary()
                                                        .compact()
                                                        .label(i18n::t(
                                                            lang,
                                                            "settings.plugins_run",
                                                        ))
                                                        .tooltip("立即执行该插件的主命令")
                                                        .on_click(move |_, window, cx| {
                                                            let e_exec = e_run.clone();
                                                            let p_exec = pid_run.clone();
                                                            let c_exec = cmd_id.clone();
                                                            window.close_dialog(cx);
                                                            window.defer(cx, move |window, cx| {
                                                                e_exec.update(cx, |shell, cx| {
                                                                    shell.run_plugin_command(
                                                                        p_exec, c_exec, window, cx,
                                                                    );
                                                                });
                                                            });
                                                        }),
                                                )
                                            },
                                        )
                                        .child(
                                            Button::new(format!("set-plug-tog-{pid}"))
                                                .outline()
                                                .compact()
                                                .label(if is_disabled {
                                                    i18n::t(lang, "settings.plugins_enable")
                                                } else {
                                                    i18n::t(lang, "settings.plugins_disable")
                                                })
                                                .tooltip("启用或禁用该插件")
                                                .on_click(move |_, window, cx| {
                                                    let state = cx.global_mut::<AppState>();
                                                    let list = &mut state
                                                        .config
                                                        .config_mut()
                                                        .disabled_plugins;
                                                    let enable_now = is_disabled;
                                                    if enable_now {
                                                        list.retain(|x| x != &pid);
                                                    } else if !list.contains(&pid) {
                                                        list.push(pid.clone());
                                                    }
                                                    let _ = state.config.save();
                                                    if let Ok(mut host) = state.plugin_host.lock() {
                                                        host.set_enabled(&pid, enable_now);
                                                    }
                                                    e_tog.update(cx, |_, cx| cx.notify());
                                                    window.refresh();
                                                }),
                                        ),
                                );
                            }
                        }
                        col = col.child(p_col);
                    }

                    // ---- General: Update Channel & Manual Check ----
                    if category == SettingsCategory::General {
                        let ch = cfg.update_channel;
                        let e_s = entity.clone();
                        let e_b = entity.clone();
                        let e_d = entity.clone();
                        let e_chk = entity.clone();
                        let mut u_row = h_flex().gap_1().items_center().flex_wrap();
                        for (val, label, id_sfx, ent) in [
                            (UpdateChannel::Stable, "Stable", "stable", e_s),
                            (UpdateChannel::Beta, "Beta", "beta", e_b),
                            (UpdateChannel::Disabled, "Disabled", "off", e_d),
                        ] {
                            u_row = u_row.child(
                                if ch == val {
                                    Button::new(format!("set-upd-{id_sfx}")).primary()
                                } else {
                                    Button::new(format!("set-upd-{id_sfx}")).outline()
                                }
                                .compact()
                                .label(label)
                                .tooltip("选择检查应用更新所使用的发布通道")
                                .on_click(move |_, window, cx| {
                                    let state = cx.global_mut::<AppState>();
                                    state.config.config_mut().update_channel = val;
                                    let _ = state.config.save();
                                    ent.update(cx, |_, cx| cx.notify());
                                    window.refresh();
                                }),
                            );
                        }
                        u_row = u_row.child(
                            Button::new("set-upd-check")
                                .outline()
                                .compact()
                                .label(i18n::t(lang, "settings.check_updates"))
                                .tooltip("立即从配置的更新源检查是否有新版本")
                                .on_click(move |_, window, cx| {
                                    e_chk.update(cx, |shell, cx| {
                                        shell.check_for_updates(true, cx);
                                    });
                                    window.refresh();
                                }),
                        );
                        col = col.child(
                            settings_card(border, muted)
                                .child(
                                    div()
                                        .text_sm()
                                        .font_weight(FontWeight::SEMIBOLD)
                                        .child(format!(
                                            "{} (v{})",
                                            i18n::t(lang, "settings.updates"),
                                            env!("CARGO_PKG_VERSION")
                                        )),
                                )
                                .child(u_row)
                                .when_some(update_status_msg, |v, msg| {
                                    v.child(div().text_xs().text_color(muted_fg).child(msg))
                                }),
                        );
                    }

                    // ---- Automation: Pre-Commit Hooks ----
                    if category == SettingsCategory::Automation {
                        let hooks = cfg.pre_commit_hooks.clone();
                        let conc = cfg.pre_commit_max_concurrency.max(1);
                        let e_add_h = entity.clone();
                        let mut h_col = settings_card(border, muted);
                        let mut h_header = h_flex()
                            .w_full()
                            .items_center()
                            .gap_1()
                            .child(
                                div()
                                    .text_sm()
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .child(format!(
                                        "{} ({})",
                                        i18n::t(lang, "settings.hooks"),
                                        hooks.len()
                                    )),
                            )
                            .child(div().flex_1())
                            .child(
                                div()
                                    .text_xs()
                                    .text_color(muted_fg)
                                    .child(i18n::t(lang, "settings.hooks_concurrency")),
                            );
                        for n in [1usize, 2, 4, 8] {
                            let e_c = entity.clone();
                            h_header = h_header.child(
                                if conc == n {
                                    Button::new(format!("set-hc-{n}")).primary()
                                } else {
                                    Button::new(format!("set-hc-{n}")).outline()
                                }
                                .compact()
                                .label(n.to_string())
                                .tooltip("设置 Pre-commit Hooks 的最大并行执行数量")
                                .on_click(move |_, window, cx| {
                                    let state = cx.global_mut::<AppState>();
                                    state.config.config_mut().pre_commit_max_concurrency = n;
                                    let _ = state.config.save();
                                    e_c.update(cx, |_, cx| cx.notify());
                                    window.refresh();
                                }),
                            );
                        }
                        h_header = h_header.child(
                            Button::new("set-hook-add")
                                .outline()
                                .compact()
                                .label(i18n::t(lang, "settings.hooks_add"))
                                .tooltip("新增一条提交前自动执行的 Pre-commit Hook 检查命令")
                                .on_click(move |_, window, cx| {
                                    let e_in = e_add_h.clone();
                                    window.close_dialog(cx);
                                    window.defer(cx, move |window, cx| {
                                        e_in.update(cx, |shell, cx| {
                                            shell.open_add_pre_commit_hook_dialog(window, cx);
                                        });
                                    });
                                }),
                        );
                        h_col = h_col.child(h_header);
                        for hook in hooks {
                            let hid_t = hook.id.clone();
                            let hid_d = hook.id.clone();
                            let enabled = hook.enabled;
                            let e_t = entity.clone();
                            let e_d = entity.clone();
                            h_col = h_col.child(
                                h_flex()
                                    .w_full()
                                    .px_2()
                                    .py_1()
                                    .gap_2()
                                    .rounded_md()
                                    .bg(muted.opacity(0.3))
                                    .items_center()
                                    .child(
                                        div()
                                            .text_xs()
                                            .font_weight(FontWeight::SEMIBOLD)
                                            .text_color(if enabled {
                                                cx.theme().foreground
                                            } else {
                                                muted_fg
                                            })
                                            .child(hook.name.clone()),
                                    )
                                    .child(
                                        div()
                                            .flex_1()
                                            .min_w_0()
                                            .truncate()
                                            .text_xs()
                                            .text_color(muted_fg)
                                            .child(format!(
                                                "{} ({}s)",
                                                hook.command, hook.timeout_secs
                                            )),
                                    )
                                    .child(
                                        Button::new(format!("set-hk-tog-{}", hook.id))
                                            .outline()
                                            .compact()
                                            .label(if enabled { "禁用" } else { "启用" })
                                            .tooltip("启用或禁用该 Pre-commit Hook 检查项")
                                            .on_click(move |_, window, cx| {
                                                let state = cx.global_mut::<AppState>();
                                                if let Some(h) = state
                                                    .config
                                                    .config_mut()
                                                    .pre_commit_hooks
                                                    .iter_mut()
                                                    .find(|h| h.id == hid_t)
                                                {
                                                    h.enabled = !enabled;
                                                }
                                                let _ = state.config.save();
                                                e_t.update(cx, |_, cx| cx.notify());
                                                window.refresh();
                                            }),
                                    )
                                    .child(
                                        Button::new(format!("set-hk-del-{}", hook.id))
                                            .ghost()
                                            .compact()
                                            .label(i18n::t(lang, "common.delete"))
                                            .tooltip("删除该 Pre-commit Hook 配置")
                                            .on_click(move |_, window, cx| {
                                                let state = cx.global_mut::<AppState>();
                                                state
                                                    .config
                                                    .config_mut()
                                                    .pre_commit_hooks
                                                    .retain(|h| h.id != hid_d);
                                                let _ = state.config.save();
                                                e_d.update(cx, |_, cx| cx.notify());
                                                window.refresh();
                                            }),
                                    ),
                            );
                        }
                        col = col.child(h_col);
                    }

                    // ---- System: Logging directory and file rotation mode (100 MiB roll) ----
                    if category == SettingsCategory::System {
                        let (log_dir_cfg, log_mode) = {
                            let cfg = AppState::get(cx).config.config();
                            (cfg.log_dir.clone(), cfg.log_mode)
                        };
                        let resolved_dir = {
                            let state = AppState::get(cx);
                            state
                                .config
                                .config()
                                .resolved_log_dir(&*state.platform)
                                .display()
                                .to_string()
                        };
                        let has_custom_dir = !log_dir_cfg.trim().is_empty();
                        let e_log_dir = entity.clone();
                        let e_log_reset = entity.clone();
                        let e_mode_append = entity.clone();
                        let e_mode_pid = entity.clone();
                        let init_dir = log_dir_cfg.clone();

                        col = col.child(
                            settings_card(border, muted)
                                .child(
                                    div()
                                        .text_sm()
                                        .font_weight(FontWeight::SEMIBOLD)
                                        .child(i18n::tr(lang, "日志设置", "Logging")),
                                )
                                .child(
                                    h_flex()
                                        .gap_2()
                                        .items_center()
                                        .child(
                                            div()
                                                .flex_1()
                                                .min_w_0()
                                                .truncate()
                                                .text_xs()
                                                .text_color(muted_fg)
                                                .child(format!(
                                                    "{}: {resolved_dir}",
                                                    i18n::tr(lang, "目录", "Dir")
                                                )),
                                        )
                                        .child(
                                            Button::new("settings-open-logs")
                                                .outline()
                                                .compact()
                                                .label(i18n::tr(lang, "打开日志目录", "Open Logs Folder"))
                                                .tooltip(i18n::tr(
                                                    lang,
                                                    "在文件管理器中打开性能日志与运行日志目录",
                                                    "Open the folder containing perf and runtime log files",
                                                ))
                                                .on_click(|_, _window, cx| {
                                                    let dir = corallum_core::perf_log::log_dir()
                                                        .unwrap_or_else(|| {
                                                            let state = AppState::get(cx);
                                                            state
                                                                .config
                                                                .config()
                                                                .resolved_log_dir(&*state.platform)
                                                        });
                                                    let _ = std::fs::create_dir_all(&dir);
                                                    let _ = AppState::platform(cx)
                                                        .reveal_in_file_manager(&dir);
                                                }),
                                        )
                                        .child(
                                            Button::new("set-log-dir-pick")
                                                .outline()
                                                .compact()
                                                .label(i18n::tr(lang, "设置目录…", "Choose Dir…"))
                                                .tooltip(i18n::tr(
                                                    lang,
                                                    "配置性能日志与运行日志的生成目录（重启后生效）",
                                                    "Configure directory for performance and runtime logs (takes effect on restart)",
                                                ))
                                                .on_click(move |_, window, cx| {
                                                    let entity = e_log_dir.clone();
                                                    let initial = (!init_dir.trim().is_empty())
                                                        .then_some(init_dir.as_str());
                                                    dialogs::prompt_directory_dialog(
                                                        window,
                                                        cx,
                                                        i18n::tr(
                                                            lang,
                                                            "设置日志目录",
                                                            "Set Log Directory",
                                                        ),
                                                        i18n::tr(
                                                            lang,
                                                            "输入或选择日志输出目录（留空则使用默认目录，重启后生效）：",
                                                            "Enter or pick a log directory (leave empty for default; applies on restart):",
                                                        ),
                                                        r"例如：D:\logs\corallum",
                                                        initial,
                                                        i18n::tr(lang, "选择日志目录", "Select log folder"),
                                                        i18n::t(lang, "common.save"),
                                                        move |raw, _window, cx| {
                                                            let state = cx.global_mut::<AppState>();
                                                            state.config.config_mut().log_dir = raw;
                                                            let _ = state.config.save();
                                                            entity.update(cx, |_, cx| cx.notify());
                                                        },
                                                    );
                                                }),
                                        )
                                        .when(has_custom_dir, |row| {
                                            row.child(
                                                Button::new("set-log-dir-reset")
                                                    .ghost()
                                                    .compact()
                                                    .label(i18n::tr(lang, "恢复默认", "Reset"))
                                                    .tooltip(i18n::tr(
                                                        lang,
                                                        "清空自定义日志目录，恢复默认缓存目录",
                                                        "Reset log directory to default cache location",
                                                    ))
                                                    .on_click(move |_, _window, cx| {
                                                        let state = cx.global_mut::<AppState>();
                                                        state.config.config_mut().log_dir.clear();
                                                        let _ = state.config.save();
                                                        e_log_reset.update(cx, |_, cx| cx.notify());
                                                    }),
                                            )
                                        }),
                                )
                                .child(
                                    h_flex()
                                        .gap_2()
                                        .items_center()
                                        .child(
                                            if log_mode
                                                == corallum_core::perf_log::LogFileMode::Append
                                            {
                                                Button::new("set-log-mode-append").primary()
                                            } else {
                                                Button::new("set-log-mode-append").outline()
                                            }
                                            .compact()
                                            .label(i18n::tr(
                                                lang,
                                                "追加文件 (100M 轮转)",
                                                "Append (100M rotate)",
                                            ))
                                            .tooltip(i18n::tr(
                                                lang,
                                                "持续追加写入 perf.log / corallum.log，达到 100 MiB 时轮转为 .1 / .2",
                                                "Append to perf.log / corallum.log and rotate at 100 MiB",
                                            ))
                                            .on_click(move |_, _window, cx| {
                                                let state = cx.global_mut::<AppState>();
                                                state.config.config_mut().log_mode =
                                                    corallum_core::perf_log::LogFileMode::Append;
                                                let _ = state.config.save();
                                                e_mode_append.update(cx, |_, cx| cx.notify());
                                            }),
                                        )
                                        .child(
                                            if log_mode
                                                == corallum_core::perf_log::LogFileMode::PidFile
                                            {
                                                Button::new("set-log-mode-pid").primary()
                                            } else {
                                                Button::new("set-log-mode-pid").outline()
                                            }
                                            .compact()
                                            .label(i18n::tr(
                                                lang,
                                                "含 PID 文件 (100M 轮转)",
                                                "PID files (100M rotate)",
                                            ))
                                            .tooltip(i18n::tr(
                                                lang,
                                                "每次启动按时间戳与 PID 创建独立日志文件，达到 100 MiB 时分片轮转",
                                                "Create per-process timestamp + PID log files and rotate at 100 MiB",
                                            ))
                                            .on_click(move |_, _window, cx| {
                                                let state = cx.global_mut::<AppState>();
                                                state.config.config_mut().log_mode =
                                                    corallum_core::perf_log::LogFileMode::PidFile;
                                                let _ = state.config.save();
                                                e_mode_pid.update(cx, |_, cx| cx.notify());
                                            }),
                                        )
                                        .child(div().text_xs().text_color(muted_fg).child(
                                            i18n::tr(
                                                lang,
                                                "下次启动生效",
                                                "Applies on restart",
                                            ),
                                        )),
                                ),
                        );
                    }

                    let err_msg = entity.read(cx).manager_error.clone();
                    if let Some(err) = err_msg {
                        col = col.child(div().text_xs().text_color(danger).child(err));
                    }

                    // ---- System: Config File (defaults next to executable) ----
                    if category == SettingsCategory::System {
                        let has_custom_cfg =
                            corallum_workspace::has_custom_config_dir(&*AppState::platform(cx));
                        let cfg_dir_current = config_path
                            .parent()
                            .map(|p| p.to_path_buf())
                            .unwrap_or_else(|| {
                                corallum_workspace::default_executable_config_dir(
                                    &*AppState::platform(cx),
                                )
                            });
                        let cfg_dir_open = cfg_dir_current.clone();
                        let cfg_dir_init = cfg_dir_current.display().to_string();
                        let e_cfg_pick = entity.clone();
                        let e_cfg_reset = entity.clone();

                        col = col.child(
                            settings_card(border, muted)
                                .child(
                                    div()
                                        .text_sm()
                                        .font_weight(FontWeight::SEMIBOLD)
                                        .child(i18n::tr(lang, "配置文件", "Configuration File")),
                                )
                                .child(
                                    div()
                                        .w_full()
                                        .text_xs()
                                        .text_color(muted_fg)
                                        .child(format!(
                                            "{} {}",
                                            i18n::t(lang, "settings.config_file"),
                                            config_path.display()
                                        )),
                                )
                                .child(
                                    h_flex()
                                        .w_full()
                                        .gap_2()
                                        .items_center()
                                        .child(
                                            Button::new("settings-open-config-dir")
                                                .outline()
                                                .compact()
                                                .label(i18n::tr(
                                                    lang,
                                                    "打开配置目录",
                                                    "Open Config Folder",
                                                ))
                                                .tooltip(i18n::tr(
                                                    lang,
                                                    "在文件管理器中打开 config.toml 所在目录",
                                                    "Open the folder containing config.toml",
                                                ))
                                                .on_click(move |_, _window, cx| {
                                                    let _ =
                                                        std::fs::create_dir_all(&cfg_dir_open);
                                                    let _ = AppState::platform(cx)
                                                        .reveal_in_file_manager(&cfg_dir_open);
                                                }),
                                        )
                                        .child(
                                            Button::new("set-config-dir-pick")
                                                .outline()
                                                .compact()
                                                .label(i18n::tr(lang, "设置目录…", "Choose Dir…"))
                                                .tooltip(i18n::tr(
                                                    lang,
                                                    "迁移 config.toml 到指定目录（默认位于可执行文件同级目录）",
                                                    "Move config.toml to a custom folder (defaults beside executable)",
                                                ))
                                                .on_click(move |_, window, cx| {
                                                    let entity = e_cfg_pick.clone();
                                                    let initial = cfg_dir_init.clone();
                                                    dialogs::prompt_directory_dialog(
                                                        window,
                                                        cx,
                                                        i18n::tr(
                                                            lang,
                                                            "设置配置文件目录",
                                                            "Set Config Directory",
                                                        ),
                                                        i18n::tr(
                                                            lang,
                                                            "选择存放 config.toml 的目录（默认放在执行文件同级目录）：",
                                                            "Choose where to store config.toml (defaults beside the executable):",
                                                        ),
                                                        r"例如：D:\config\corallum",
                                                        Some(&initial),
                                                        i18n::tr(
                                                            lang,
                                                            "选择配置目录",
                                                            "Select config folder",
                                                        ),
                                                        i18n::t(lang, "common.save"),
                                                        move |raw, _window, cx| {
                                                            let trimmed = raw.trim();
                                                            if trimmed.is_empty() {
                                                                return;
                                                            }
                                                            let target = std::path::PathBuf::from(trimmed);
                                                            let platform = AppState::platform(cx);
                                                            let res = corallum_workspace::save_custom_config_dir(
                                                                &*platform,
                                                                Some(&target),
                                                            )
                                                            .and_then(|dir| {
                                                                cx.global_mut::<AppState>()
                                                                    .config
                                                                    .relocate(&dir)
                                                            });
                                                            if let Err(err) = res {
                                                                entity.update(cx, |s, cx| {
                                                                    s.manager_error = Some(format!(
                                                                        "保存配置目录失败：{err}"
                                                                    ));
                                                                    cx.notify();
                                                                });
                                                            } else {
                                                                entity.update(cx, |s, cx| {
                                                                    s.manager_error = None;
                                                                    cx.notify();
                                                                });
                                                            }
                                                        },
                                                    );
                                                }),
                                        )
                                        .when(has_custom_cfg, |row| {
                                            row.child(
                                                Button::new("set-config-dir-reset")
                                                    .ghost()
                                                    .compact()
                                                    .label(i18n::tr(lang, "恢复默认", "Reset"))
                                                    .tooltip(i18n::tr(
                                                        lang,
                                                        "将 config.toml 恢复到可执行文件同级目录",
                                                        "Reset config.toml back beside the executable",
                                                    ))
                                                    .on_click(move |_, _window, cx| {
                                                        let platform = AppState::platform(cx);
                                                        if let Ok(default_dir) = corallum_workspace::save_custom_config_dir(
                                                            &*platform,
                                                            None,
                                                        ) {
                                                            let _ = cx
                                                                .global_mut::<AppState>()
                                                                .config
                                                                .relocate(&default_dir);
                                                        }
                                                        e_cfg_reset.update(cx, |_, cx| cx.notify());
                                                    }),
                                            )
                                        }),
                                ),
                        );
                    }

                    let mut nav = v_flex()
                        .w(px(152.))
                        .h_full()
                        .flex_shrink_0()
                        .pr_3()
                        .gap_1()
                        .border_r_1()
                        .border_color(border.opacity(0.6));
                    for cat in SettingsCategory::ALL {
                        let is_active = cat == category;
                        let cat_entity = active_category.clone();
                        let e_nav = entity.clone();
                        nav = nav.child(
                            h_flex()
                                .id(ElementId::from(format!("settings-nav-{}", cat.id())))
                                .relative()
                                .w_full()
                                .px_2p5()
                                .py_1p5()
                                .gap_2()
                                .rounded_md()
                                .items_center()
                                .cursor_pointer()
                                .text_xs()
                                .font_weight(if is_active {
                                    FontWeight::SEMIBOLD
                                } else {
                                    FontWeight::NORMAL
                                })
                                .text_color(if is_active { primary } else { fg })
                                .when(is_active, |el| el.bg(primary.opacity(0.10)))
                                .when(!is_active, |el| el.hover(|s| s.bg(muted.opacity(0.5))))
                                .when(is_active, |el| {
                                    el.child(
                                        div()
                                            .absolute()
                                            .left_0()
                                            .top_1()
                                            .bottom_1()
                                            .w(px(2.))
                                            .rounded_full()
                                            .bg(primary),
                                    )
                                })
                                .child(
                                    widgets::btn_icon(cat.icon())
                                        .size(px(13.))
                                        .text_color(if is_active { primary } else { muted_fg }),
                                )
                                .child(div().flex_1().min_w_0().truncate().child(cat.label(lang)))
                                .on_click(move |_, window, cx| {
                                    cat_entity.update(cx, |c, cx| {
                                        *c = cat;
                                        cx.notify();
                                    });
                                    e_nav.update(cx, |_, cx| cx.notify());
                                    window.refresh();
                                }),
                        );
                    }

                    content.child(
                        h_flex()
                            .w_full()
                            .h(px(460.))
                            .gap_3()
                            .items_start()
                            .child(nav)
                            .child(
                                div()
                                    .id("settings-dialog-scroll")
                                    .flex_1()
                                    .min_w_0()
                                    .h_full()
                                    .overflow_y_scrollbar()
                                    .child(col),
                            ),
                    )
                })
                .footer(
                    h_flex()
                        .w_full()
                        .justify_end()
                        .child(
                            Button::new("settings-close")
                                .outline()
                                .label(i18n::t(initial_lang, "common.close"))
                                .tooltip("关闭设置对话框")
                                .on_click(|_, window, cx| window.close_dialog(cx)),
                        )
                        .into_any_element(),
                )
        });
    }

    /// Open a structured multi-field modal dialog to add a Pre-commit Hook.
    pub(super) fn open_add_pre_commit_hook_dialog(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let lang = AppState::language(cx);
        let name_input = cx.new(|cx| {
            InputState::new(window, cx).placeholder(i18n::tr(
                lang,
                "例如：检查提交规范",
                "e.g. Check commit",
            ))
        });
        let cmd_input = cx.new(|cx| {
            InputState::new(window, cx).placeholder(i18n::tr(
                lang,
                "例如：scripts/check.py 或 cargo",
                "e.g. scripts/check.py or cargo",
            ))
        });
        let args_input = cx.new(|cx| {
            InputState::new(window, cx).placeholder(i18n::tr(
                lang,
                "可选，空格分隔（例如：--strict --fix）",
                "Optional, space-separated (e.g. --strict)",
            ))
        });
        let timeout_input = cx.new(|cx| {
            InputState::new(window, cx)
                .placeholder("10")
                .default_value("10")
        });
        let enabled_state = cx.new(|_| true);
        let error_state: Entity<Option<String>> = cx.new(|_| None);
        let shell_entity = cx.entity().clone();

        let title = i18n::tr(lang, "添加提交前 Hook", "Add Pre-commit Hook");
        window.open_dialog(cx, move |dialog, _, _| {
            let name_c = name_input.clone();
            let cmd_c = cmd_input.clone();
            let args_c = args_input.clone();
            let timeout_c = timeout_input.clone();
            let enabled_c = enabled_state.clone();
            let err_c = error_state.clone();

            let name_ok = name_input.clone();
            let cmd_ok = cmd_input.clone();
            let args_ok = args_input.clone();
            let timeout_ok = timeout_input.clone();
            let enabled_ok = enabled_state.clone();
            let err_ok = error_state.clone();
            let shell_ok = shell_entity.clone();
            let shell_cancel = shell_entity.clone();

            dialog
                .title(title)
                .width(px(500.))
                .content(move |content, _, cx| {
                    let muted_fg = cx.theme().muted_foreground;
                    let fg = cx.theme().foreground;
                    let border = cx.theme().border;
                    let primary = cx.theme().primary;
                    let primary_fg = cx.theme().primary_foreground;
                    let danger = cx.theme().danger;
                    let enabled = *enabled_c.read(cx);
                    let err_msg = err_c.read(cx).clone();
                    let cmd_browse = cmd_c.clone();
                    let enabled_toggle = enabled_c.clone();

                    content.child(
                        v_flex()
                            .w_full()
                            .gap_3()
                            .child(
                                v_flex()
                                    .w_full()
                                    .gap_1()
                                    .child(
                                        div()
                                            .text_xs()
                                            .font_weight(FontWeight::MEDIUM)
                                            .text_color(fg)
                                            .child(i18n::tr(lang, "名称 *", "Name *")),
                                    )
                                    .child(Input::new(&name_c)),
                            )
                            .child(
                                v_flex()
                                    .w_full()
                                    .gap_1()
                                    .child(
                                        div()
                                            .text_xs()
                                            .font_weight(FontWeight::MEDIUM)
                                            .text_color(fg)
                                            .child(i18n::tr(
                                                lang,
                                                "命令或脚本路径 *（.py 自动使用 Python 执行）",
                                                "Command or Script Path * (.py auto-uses Python)",
                                            )),
                                    )
                                    .child(
                                        h_flex()
                                            .w_full()
                                            .gap_2()
                                            .items_center()
                                            .child(
                                                div()
                                                    .flex_1()
                                                    .min_w_0()
                                                    .child(Input::new(&cmd_c)),
                                            )
                                            .child(
                                                Button::new("hook-browse-cmd")
                                                    .outline()
                                                    .label(i18n::tr(lang, "浏览…", "Browse…"))
                                                    .on_click(move |_, window, cx| {
                                                        let receiver = cx.prompt_for_paths(
                                                            PathPromptOptions {
                                                                files: true,
                                                                directories: false,
                                                                multiple: false,
                                                                prompt: Some(
                                                                    i18n::tr(
                                                                        lang,
                                                                        "选择 Hook 脚本或可执行文件",
                                                                        "Select Hook script or executable",
                                                                    )
                                                                    .into(),
                                                                ),
                                                            },
                                                        );
                                                        let input = cmd_browse.clone();
                                                        window
                                                            .spawn(cx, async move |cx| {
                                                                if let Ok(Ok(Some(paths))) =
                                                                    receiver.await
                                                                    && let Some(path) =
                                                                        paths.into_iter().next()
                                                                {
                                                                    let text = path
                                                                        .display()
                                                                        .to_string();
                                                                    let _ = cx.update(
                                                                        |window, cx| {
                                                                            input.update(
                                                                                cx,
                                                                                |state, cx| {
                                                                                    state.set_value(
                                                                                        text.as_str(),
                                                                                        window,
                                                                                        cx,
                                                                                    );
                                                                                },
                                                                            );
                                                                        },
                                                                    );
                                                                }
                                                            })
                                                            .detach();
                                                    }),
                                            ),
                                    ),
                            )
                            .child(
                                v_flex()
                                    .w_full()
                                    .gap_1()
                                    .child(
                                        div()
                                            .text_xs()
                                            .font_weight(FontWeight::MEDIUM)
                                            .text_color(fg)
                                            .child(i18n::tr(
                                                lang,
                                                "参数（可选，空格分隔）",
                                                "Arguments (optional, space-separated)",
                                            )),
                                    )
                                    .child(Input::new(&args_c)),
                            )
                            .child(
                                h_flex()
                                    .w_full()
                                    .gap_4()
                                    .items_end()
                                    .child(
                                        v_flex()
                                            .w(px(140.))
                                            .gap_1()
                                            .child(
                                                div()
                                                    .text_xs()
                                                    .font_weight(FontWeight::MEDIUM)
                                                    .text_color(fg)
                                                    .child(i18n::tr(
                                                        lang,
                                                        "超时秒数",
                                                        "Timeout (seconds)",
                                                    )),
                                            )
                                            .child(Input::new(&timeout_c)),
                                    )
                                    .child(
                                        h_flex()
                                            .id("hook-enabled-toggle")
                                            .pb_1p5()
                                            .gap_2()
                                            .items_center()
                                            .cursor_pointer()
                                            .on_click(move |_, window, cx| {
                                                enabled_toggle.update(cx, |v, cx| {
                                                    *v = !*v;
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
                                                    .border_color(if enabled {
                                                        primary
                                                    } else {
                                                        border
                                                    })
                                                    .bg(if enabled {
                                                        primary
                                                    } else {
                                                        Hsla::transparent_black()
                                                    })
                                                    .flex()
                                                    .items_center()
                                                    .justify_center()
                                                    .text_xs()
                                                    .text_color(primary_fg)
                                                    .child(if enabled { "✓" } else { "" }),
                                            )
                                            .child(
                                                div().text_xs().text_color(muted_fg).child(
                                                    i18n::tr(lang, "启用此 Hook", "Enable Hook"),
                                                ),
                                            ),
                                    ),
                            )
                            .when_some(err_msg, |v, msg| {
                                v.child(div().text_xs().text_color(danger).child(msg))
                            }),
                    )
                })
                .footer(
                    h_flex()
                        .w_full()
                        .justify_end()
                        .gap_2()
                        .child(
                            Button::new("hook-add-cancel")
                                .outline()
                                .label(i18n::t(lang, "common.cancel"))
                                .on_click(move |_, window, cx| {
                                    let sh = shell_cancel.clone();
                                    window.close_dialog(cx);
                                    window.defer(cx, move |window, cx| {
                                        sh.update(cx, |shell, cx| {
                                            shell.open_settings_dialog_at(
                                                SettingsCategory::Automation,
                                                window,
                                                cx,
                                            );
                                        });
                                    });
                                }),
                        )
                        .child(
                            Button::new("hook-add-create")
                                .primary()
                                .label(i18n::t(lang, "common.create"))
                                .on_click(move |_, window, cx| {
                                    let name = name_ok.read(cx).value().trim().to_string();
                                    let command = cmd_ok.read(cx).value().trim().to_string();
                                    let args_raw = args_ok.read(cx).value().trim().to_string();
                                    let timeout_raw =
                                        timeout_ok.read(cx).value().trim().to_string();
                                    let enabled = *enabled_ok.read(cx);

                                    if name.is_empty() || command.is_empty() {
                                        err_ok.update(cx, |e, cx| {
                                            *e = Some(
                                                i18n::tr(
                                                    lang,
                                                    "请填写“名称”和“命令或脚本路径”。",
                                                    "Please fill in both Name and Command/Script Path.",
                                                )
                                                .to_string(),
                                            );
                                            cx.notify();
                                        });
                                        window.refresh();
                                        return;
                                    }
                                    let timeout_secs = if timeout_raw.is_empty() {
                                        10
                                    } else {
                                        match timeout_raw.parse::<u64>() {
                                            Ok(n) if n >= 1 => n,
                                            _ => {
                                                err_ok.update(cx, |e, cx| {
                                                    *e = Some(
                                                        i18n::tr(
                                                            lang,
                                                            "超时秒数必须是大于等于 1 的整数。",
                                                            "Timeout must be an integer >= 1.",
                                                        )
                                                        .to_string(),
                                                    );
                                                    cx.notify();
                                                });
                                                window.refresh();
                                                return;
                                            }
                                        }
                                    };
                                    let args = if args_raw.is_empty() {
                                        Vec::new()
                                    } else {
                                        args_raw
                                            .split_whitespace()
                                            .map(str::to_string)
                                            .collect()
                                    };
                                    let hook = PreCommitHook {
                                        id: uuid::Uuid::new_v4().simple().to_string()[..8]
                                            .to_string(),
                                        name,
                                        command,
                                        args,
                                        timeout_secs,
                                        enabled,
                                    };
                                    let state = cx.global_mut::<AppState>();
                                    state.config.config_mut().pre_commit_hooks.push(hook);
                                    let _ = state.config.save();

                                    let sh = shell_ok.clone();
                                    window.close_dialog(cx);
                                    window.defer(cx, move |window, cx| {
                                        sh.update(cx, |shell, cx| {
                                            shell.open_settings_dialog_at(
                                                SettingsCategory::Automation,
                                                window,
                                                cx,
                                            );
                                            cx.notify();
                                        });
                                    });
                                }),
                        )
                        .into_any_element(),
                )
        });
    }
}

#[cfg(test)]
mod tests {
    use std::collections::HashSet;

    use super::SettingsCategory;
    use corallum_workspace::AppLanguage;

    #[::core::prelude::v1::test]
    fn settings_categories_have_unique_ids_and_localized_labels() {
        let mut ids = HashSet::new();
        for cat in SettingsCategory::ALL {
            assert!(ids.insert(cat.id()), "duplicate category id: {}", cat.id());
            assert!(cat.icon().ends_with(".svg"));
            assert!(!cat.label(AppLanguage::ZhCn).is_empty());
            assert!(!cat.label(AppLanguage::EnUs).is_empty());
        }
        assert_eq!(ids.len(), SettingsCategory::ALL.len());
    }
}
