//! Settings dialog for UI language (`zh-CN` / `en-US`), external Diff/Merge/
//! Editor tool presets, and custom scripts management (`config.toml`).

use corallum_workspace::{AppLanguage, CustomScript, ToolSetting};
use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::{ActiveTheme as _, WindowExt as _, h_flex, v_flex};
use gpui_kit::prelude::*;
use gpui_kit::*;

use super::MainShell;
use crate::app_state::AppState;
use crate::dialogs;
use crate::i18n;

impl MainShell {
    pub(super) fn open_settings_dialog(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let lang = AppState::language(cx);
        let detected = AppState::get(cx).detected_tools.clone();
        let cfg = AppState::get(cx).config.config().clone();
        let entity = cx.entity().clone();

        window.open_dialog(cx, move |dialog, _, _| {
            let detected = detected.clone();
            let cfg = cfg.clone();
            let entity = entity.clone();
            dialog
                .title(i18n::t(lang, "settings.title"))
                .width(px(560.))
                .content(move |content, _, cx| {
                    let muted = cx.theme().muted;
                    let muted_fg = cx.theme().muted_foreground;

                    let mut col = v_flex().gap_3().w_full();

                    // Language section
                    let e_zh = entity.clone();
                    let e_en = entity.clone();
                    col = col.child(
                        v_flex()
                            .gap_1()
                            .child(div().text_sm().font_weight(FontWeight::SEMIBOLD).child(i18n::t(lang, "settings.language")))
                            .child(
                                h_flex()
                                    .gap_2()
                                    .child(
                                        if cfg.language == AppLanguage::ZhCn {
                                            Button::new("set-lang-zh").primary()
                                        } else {
                                            Button::new("set-lang-zh").outline()
                                        }
                                        .label("简体中文 (zh-CN)")
                                        .on_click(move |_, _window, cx| {
                                            let state = cx.global_mut::<AppState>();
                                            state.config.config_mut().language = AppLanguage::ZhCn;
                                            let _ = state.config.save();
                                            e_zh.update(cx, |_, cx| cx.notify());
                                        }),
                                    )
                                    .child(
                                        if cfg.language == AppLanguage::EnUs {
                                            Button::new("set-lang-en").primary()
                                        } else {
                                            Button::new("set-lang-en").outline()
                                        }
                                        .label("English (en-US)")
                                        .on_click(move |_, _window, cx| {
                                            let state = cx.global_mut::<AppState>();
                                            state.config.config_mut().language = AppLanguage::EnUs;
                                            let _ = state.config.save();
                                            e_en.update(cx, |_, cx| cx.notify());
                                        }),
                                    ),
                            ),
                    );

                    // External Diff / Merge tools
                    let diff_presets: Vec<_> = detected.iter().filter(|t| t.supports_diff).collect();
                    let mut diff_row = h_flex().gap_1().flex_wrap();
                    for tool in &diff_presets {
                        let id = tool.id.clone();
                        let selected = cfg.external_diff_tool.preset_id == id;
                        let e_pick = entity.clone();
                        diff_row = diff_row.child(
                            if selected {
                                Button::new(format!("set-diff-{id}")).primary()
                            } else {
                                Button::new(format!("set-diff-{id}")).outline()
                            }
                            .compact()
                            .label(tool.name.clone())
                            .on_click(move |_, _window, cx| {
                                let state = cx.global_mut::<AppState>();
                                state.config.config_mut().external_diff_tool = ToolSetting {
                                    preset_id: id.clone(),
                                    program: String::new(),
                                    args: Vec::new(),
                                };
                                let _ = state.config.save();
                                e_pick.update(cx, |_, cx| cx.notify());
                            }),
                        );
                    }
                    if diff_presets.is_empty() {
                        diff_row = diff_row.child(div().text_xs().text_color(muted_fg).child("未自动探测到外部 Diff 工具"));
                    }

                    let merge_presets: Vec<_> = detected.iter().filter(|t| t.supports_merge).collect();
                    let mut merge_row = h_flex().gap_1().flex_wrap();
                    for tool in &merge_presets {
                        let id = tool.id.clone();
                        let selected = cfg.external_merge_tool.preset_id == id;
                        let e_pick = entity.clone();
                        merge_row = merge_row.child(
                            if selected {
                                Button::new(format!("set-merge-{id}")).primary()
                            } else {
                                Button::new(format!("set-merge-{id}")).outline()
                            }
                            .compact()
                            .label(tool.name.clone())
                            .on_click(move |_, _window, cx| {
                                let state = cx.global_mut::<AppState>();
                                state.config.config_mut().external_merge_tool = ToolSetting {
                                    preset_id: id.clone(),
                                    program: String::new(),
                                    args: Vec::new(),
                                };
                                let _ = state.config.save();
                                e_pick.update(cx, |_, cx| cx.notify());
                            }),
                        );
                    }
                    if merge_presets.is_empty() {
                        merge_row = merge_row.child(div().text_xs().text_color(muted_fg).child("未自动探测到外部 Merge 工具"));
                    }

                    col = col
                        .child(
                            v_flex()
                                .gap_1()
                                .child(div().text_sm().font_weight(FontWeight::SEMIBOLD).child(i18n::t(lang, "settings.diff_tool")))
                                .child(diff_row),
                        )
                        .child(
                            v_flex()
                                .gap_1()
                                .child(div().text_sm().font_weight(FontWeight::SEMIBOLD).child(i18n::t(lang, "settings.merge_tool")))
                                .child(merge_row),
                        );

                    // Custom scripts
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
                                .child(div().text_xs().font_weight(FontWeight::SEMIBOLD).child(script.name.clone()))
                                .child(
                                    div()
                                        .flex_1()
                                        .min_w_0()
                                        .truncate()
                                        .text_xs()
                                        .text_color(muted_fg)
                                        .child(format!("{} {}", script.command, script.args.join(" "))),
                                )
                                .child(
                                    Button::new(format!("set-script-del-{sid}"))
                                        .ghost()
                                        .compact()
                                        .label(i18n::t(lang, "common.delete"))
                                        .on_click(move |_, window, cx| {
                                            let state = cx.global_mut::<AppState>();
                                            state
                                                .config
                                                .config_mut()
                                                .custom_scripts
                                                .retain(|s| s.id != sid);
                                            let _ = state.config.save();
                                            e_del.update(cx, |_, cx| cx.notify());
                                            window.close_dialog(cx);
                                        }),
                                ),
                        );
                    }
                    let e_add = entity.clone();
                    col = col.child(
                        v_flex()
                            .gap_1()
                            .child(
                                h_flex()
                                    .w_full()
                                    .items_center()
                                    .child(div().text_sm().font_weight(FontWeight::SEMIBOLD).child(i18n::t(lang, "settings.scripts")))
                                    .child(div().flex_1())
                                    .child(
                                        Button::new("set-script-add")
                                            .outline()
                                            .compact()
                                            .label(i18n::t(lang, "settings.add_script"))
                                            .on_click(move |_, window, cx| {
                                                window.close_dialog(cx);
                                                let e_inner = e_add.clone();
                                                dialogs::prompt_input_dialog(
                                                    window,
                                                    cx,
                                                    "添加自定义脚本",
                                                    "格式：名称 | 命令 | 参数1 参数2（支持 {repo} {branch} {commit} {file}）",
                                                    "示例：打开终端检查 | pwsh.exe | -NoExit -Command \"Set-Location '{repo}'\"",
                                                    None,
                                                    i18n::t(lang, "common.create"),
                                                    false,
                                                    move |raw, _window, cx| {
                                                        let parts: Vec<&str> =
                                                            raw.splitn(3, '|').map(str::trim).collect();
                                                        if parts.len() < 2 || parts[0].is_empty() || parts[1].is_empty() {
                                                            return;
                                                        }
                                                        let args = parts
                                                            .get(2)
                                                            .map(|s| s.split_whitespace().map(str::to_string).collect())
                                                            .unwrap_or_default();
                                                        let script = CustomScript {
                                                            id: uuid::Uuid::new_v4().simple().to_string()[..8].to_string(),
                                                            name: parts[0].to_string(),
                                                            command: parts[1].to_string(),
                                                            args,
                                                            show_in_menu: true,
                                                            show_in_palette: true,
                                                        };
                                                        let state = cx.global_mut::<AppState>();
                                                        state.config.config_mut().custom_scripts.push(script);
                                                        let _ = state.config.save();
                                                        e_inner.update(cx, |_, cx| cx.notify());
                                                    },
                                                );
                                            }),
                                    ),
                            )
                            .child(scripts_col),
                    );

                    col = col.child(
                        div()
                            .text_xs()
                            .text_color(muted_fg)
                            .child(format!(
                                "配置文件：{}",
                                AppState::get(cx).config.file_path().display()
                            )),
                    );

                    content.child(col)
                })
                .footer(
                    h_flex()
                        .w_full()
                        .justify_end()
                        .child(
                            Button::new("settings-close")
                                .outline()
                                .label(i18n::t(lang, "common.close"))
                                .on_click(|_, window, cx| window.close_dialog(cx)),
                        )
                        .into_any_element(),
                )
        });
    }
}
