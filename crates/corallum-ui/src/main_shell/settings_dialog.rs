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

                    // Windows Explorer context menu integration (HKCU, zero elevation)
                    #[cfg(windows)]
                    {
                        let installed = AppState::platform(cx).explorer_context_menu_installed();
                        let e_exp = entity.clone();
                        col = col.child(
                            v_flex()
                                .gap_1()
                                .child(div().text_sm().font_weight(FontWeight::SEMIBOLD).child("Windows 资源管理器右键菜单"))
                                .child(
                                    h_flex()
                                        .gap_2()
                                        .items_center()
                                        .child(
                                            if installed {
                                                Button::new("set-explorer-toggle").outline().label("卸载右键菜单 (HKCU)")
                                            } else {
                                                Button::new("set-explorer-toggle").primary().label("安装右键菜单 (免提权 HKCU)")
                                            }
                                            .compact()
                                            .on_click(move |_, _window, cx| {
                                                let platform = AppState::platform(cx);
                                                if installed {
                                                    let _ = platform.uninstall_explorer_context_menu();
                                                } else if let Ok(exe) = std::env::current_exe() {
                                                    let _ = platform.install_explorer_context_menu(&exe);
                                                }
                                                e_exp.update(cx, |_, cx| cx.notify());
                                            }),
                                        )
                                        .child(div().text_xs().text_color(muted_fg).child(if installed {
                                            "已安装：在文件夹空白处右键可一键打开 Corallum"
                                        } else {
                                            "未安装"
                                        })),
                                ),
                        );
                    }

                    // Plugin Manager section (use `try_lock` so UI rendering never blocks).
                    {
                        let plugins_snapshot = AppState::plugin_host(cx)
                            .try_lock()
                            .map(|h| (h.plugins().to_vec(), h.plugins_dir().to_path_buf()))
                            .unwrap_or_default();
                        let e_reload = entity.clone();
                        let pdir_open = plugins_snapshot.1.clone();
                        let mut p_col = v_flex().gap_1();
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
                                        .label("重载插件")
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
                                            window.close_dialog(cx);
                                        }),
                                )
                                .child(
                                    Button::new("set-plugins-open-dir")
                                        .ghost()
                                        .compact()
                                        .label("打开目录")
                                        .on_click(move |_, _window, cx| {
                                            let _ = std::fs::create_dir_all(&pdir_open);
                                            let _ = AppState::platform(cx)
                                                .reveal_in_file_manager(&pdir_open);
                                        }),
                                ),
                        );
                        if plugins_snapshot.0.is_empty() {
                            p_col = p_col.child(
                                div().text_xs().text_color(muted_fg).child(format!(
                                    "未发现插件（将 plugin.toml 放入 {}）",
                                    plugins_snapshot.1.display()
                                )),
                            );
                        } else {
                            for p in plugins_snapshot.0 {
                                let pid = p.manifest.id.clone();
                                let is_disabled = matches!(
                                    p.status,
                                    corallum_plugin::PluginStatus::Disabled
                                );
                                let e_tog = entity.clone();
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
                                                .child(format!("{} v{}", p.manifest.name, p.manifest.version)),
                                        )
                                        .child(div().text_xs().text_color(muted_fg).child(format!(
                                            "[{} · {} · {}]",
                                            p.manifest.runtime.label(),
                                            p.status.label(),
                                            perms.join(",")
                                        )))
                                        .child(div().flex_1())
                                        .child(
                                            Button::new(format!("set-plug-tog-{pid}"))
                                                .outline()
                                                .compact()
                                                .label(if is_disabled { "启用" } else { "禁用" })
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
                                                    window.close_dialog(cx);
                                                }),
                                        ),
                                );
                            }
                        }
                        col = col.child(p_col);
                    }

                    // Update Channel & Manual Check
                    {
                        let ch = cfg.update_channel;
                        let status_msg = AppState::get(cx).update_status_msg.clone();
                        let e_s = entity.clone();
                        let e_b = entity.clone();
                        let e_d = entity.clone();
                        let e_chk = entity.clone();
                        let mut u_row = h_flex().gap_1().items_center().flex_wrap();
                        for (val, label, id_sfx, ent) in [
                            (corallum_workspace::UpdateChannel::Stable, "Stable", "stable", e_s),
                            (corallum_workspace::UpdateChannel::Beta, "Beta", "beta", e_b),
                            (corallum_workspace::UpdateChannel::Disabled, "Disabled", "off", e_d),
                        ] {
                            u_row = u_row.child(
                                if ch == val {
                                    Button::new(format!("set-upd-{id_sfx}")).primary()
                                } else {
                                    Button::new(format!("set-upd-{id_sfx}")).outline()
                                }
                                .compact()
                                .label(label)
                                .on_click(move |_, _window, cx| {
                                    let state = cx.global_mut::<AppState>();
                                    state.config.config_mut().update_channel = val;
                                    let _ = state.config.save();
                                    ent.update(cx, |_, cx| cx.notify());
                                }),
                            );
                        }
                        u_row = u_row.child(
                            Button::new("set-upd-check")
                                .outline()
                                .compact()
                                .label("检查更新")
                                .on_click(move |_, _window, cx| {
                                    e_chk.update(cx, |shell, cx| {
                                        shell.check_for_updates(true, cx);
                                    });
                                }),
                        );
                        col = col.child(
                            v_flex()
                                .gap_1()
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
                                .when_some(status_msg, |v, msg| {
                                    v.child(div().text_xs().text_color(muted_fg).child(msg))
                                }),
                        );
                    }

                    // Pre-Commit Hooks section
                    {
                        let hooks = cfg.pre_commit_hooks.clone();
                        let conc = cfg.pre_commit_max_concurrency.max(1);
                        let e_add_h = entity.clone();
                        let mut h_col = v_flex().gap_1();
                        let mut h_header = h_flex()
                            .w_full()
                            .items_center()
                            .gap_1()
                            .child(
                                div()
                                    .text_sm()
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .child(format!("提交前 Hooks ({})", hooks.len())),
                            )
                            .child(div().flex_1())
                            .child(div().text_xs().text_color(muted_fg).child("并发:"));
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
                                .on_click(move |_, _window, cx| {
                                    let state = cx.global_mut::<AppState>();
                                    state.config.config_mut().pre_commit_max_concurrency = n;
                                    let _ = state.config.save();
                                    e_c.update(cx, |_, cx| cx.notify());
                                }),
                            );
                        }
                        h_header = h_header.child(
                            Button::new("set-hook-add")
                                .outline()
                                .compact()
                                .label("+ 添加 Hook")
                                .on_click(move |_, window, cx| {
                                    window.close_dialog(cx);
                                    let e_in = e_add_h.clone();
                                    dialogs::prompt_input_dialog(
                                        window,
                                        cx,
                                        "添加提交前 Hook",
                                        "格式：名称 | 命令或 .py 路径 | 参数（可选）| 超时秒数（默认 10）",
                                        "示例：检查提交 | scripts/check.py | | 10",
                                        None,
                                        i18n::t(lang, "common.create"),
                                        false,
                                        move |raw, _window, cx| {
                                            let parts: Vec<&str> =
                                                raw.splitn(4, '|').map(str::trim).collect();
                                            if parts.len() < 2
                                                || parts[0].is_empty()
                                                || parts[1].is_empty()
                                            {
                                                return;
                                            }
                                            let args = parts
                                                .get(2)
                                                .map(|s| {
                                                    s.split_whitespace()
                                                        .map(str::to_string)
                                                        .collect()
                                                })
                                                .unwrap_or_default();
                                            let timeout_secs = parts
                                                .get(3)
                                                .and_then(|s| s.parse::<u64>().ok())
                                                .unwrap_or(10)
                                                .max(1);
                                            let hook = corallum_workspace::PreCommitHook {
                                                id: uuid::Uuid::new_v4().simple().to_string()[..8]
                                                    .to_string(),
                                                name: parts[0].to_string(),
                                                command: parts[1].to_string(),
                                                args,
                                                timeout_secs,
                                                enabled: true,
                                            };
                                            let state = cx.global_mut::<AppState>();
                                            state.config.config_mut().pre_commit_hooks.push(hook);
                                            let _ = state.config.save();
                                            e_in.update(cx, |_, cx| cx.notify());
                                        },
                                    );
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
                                                window.close_dialog(cx);
                                            }),
                                    )
                                    .child(
                                        Button::new(format!("set-hk-del-{}", hook.id))
                                            .ghost()
                                            .compact()
                                            .label(i18n::t(lang, "common.delete"))
                                            .on_click(move |_, window, cx| {
                                                let state = cx.global_mut::<AppState>();
                                                state
                                                    .config
                                                    .config_mut()
                                                    .pre_commit_hooks
                                                    .retain(|h| h.id != hid_d);
                                                let _ = state.config.save();
                                                e_d.update(cx, |_, cx| cx.notify());
                                                window.close_dialog(cx);
                                            }),
                                    ),
                            );
                        }
                        col = col.child(h_col);
                    }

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
