//! Dialog helpers for managing named Workspaces, groups, and `.gitworkspace`
//! import/export.

use std::path::PathBuf;

use corallum_workspace::{RepoEntry, export_gitworkspace, import_gitworkspace};
use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::{WindowExt as _, h_flex, v_flex};
use gpui_kit::prelude::*;
use gpui_kit::*;

use super::MainShell;
use crate::app_state::AppState;
use crate::dialogs;
use crate::i18n;

const PRESET_COLORS: &[(&str, &str)] = &[
    ("蓝", "#4F8EF7"),
    ("绿", "#2EB872"),
    ("紫", "#8B5CF6"),
    ("橙", "#F59E0B"),
    ("红", "#EF4444"),
];

impl MainShell {
    /// Open dialog to create a new named Workspace.
    pub(super) fn open_create_workspace_dialog(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let lang = AppState::language(cx);
        let entity = cx.entity().clone();
        dialogs::prompt_input_dialog(
            window,
            cx,
            i18n::t(lang, "ws.new_ws"),
            "输入新工作区名称：",
            "例如：游戏项目 / 微服务群",
            None,
            i18n::t(lang, "common.create"),
            false,
            move |name, window, cx| {
                if name.is_empty() {
                    return;
                }
                let created = cx
                    .global_mut::<AppState>()
                    .workspaces
                    .create(name, Some("#4F8EF7".to_string()));
                if let Ok(ws) = created {
                    cx.global_mut::<AppState>().active_workspace_id = Some(ws.id);
                    AppState::persist(cx);
                    entity.update(cx, |shell, cx| {
                        shell.sync_tabs_for_workspace(window, cx);
                    });
                }
            },
        );
    }

    /// Open dialog to create a new `RepoGroup` inside the active Workspace.
    pub(super) fn open_create_group_dialog(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(ws_id) = AppState::get(cx).active_workspace_id else {
            return;
        };
        let lang = AppState::language(cx);
        let entity = cx.entity().clone();
        dialogs::prompt_input_dialog(
            window,
            cx,
            i18n::t(lang, "ws.new_group"),
            "输入新分组名称：",
            "例如：核心服务 / 工具链",
            None,
            i18n::t(lang, "common.create"),
            false,
            move |name, _window, cx| {
                if name.is_empty() {
                    return;
                }
                let _ = cx
                    .global_mut::<AppState>()
                    .workspaces
                    .add_group(ws_id, name);
                entity.update(cx, |_, cx| cx.notify());
            },
        );
    }

    /// Open dialog to add a repository path to the active Workspace (defaults
    /// to the currently open tab's repository).
    pub(super) fn open_add_repo_to_workspace_dialog(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(ws_id) = AppState::get(cx).active_workspace_id else {
            return;
        };
        let current_path = self
            .active_tab
            .and_then(|idx| self.tabs.get(idx))
            .map(|tab| tab.repo.read(cx).root.display().to_string());
        let lang = AppState::language(cx);
        let entity = cx.entity().clone();
        dialogs::prompt_directory_dialog(
            window,
            cx,
            i18n::t(lang, "ws.add_repo"),
            "选择或输入本地仓库路径：",
            r"例如：D:\work\client",
            current_path.as_deref(),
            "选择 Git 仓库目录",
            i18n::t(lang, "common.ok"),
            move |raw, _window, cx| {
                if raw.is_empty() {
                    return;
                }
                let platform = AppState::platform(cx);
                let path = platform.normalize_repo_path(&PathBuf::from(raw));
                let entry = RepoEntry {
                    path,
                    alias: None,
                    pinned: false,
                    group_id: None,
                    remote_url_hint: None,
                    last_opened: None,
                };
                let _ = cx
                    .global_mut::<AppState>()
                    .workspaces
                    .upsert_repo(ws_id, entry);
                entity.update(cx, |shell, cx| {
                    shell.reconcile_watchers_and_poller(cx);
                    cx.notify();
                });
            },
        );
    }

    /// Open dialog to import a `.gitworkspace` manifest by path.
    pub(super) fn open_import_gitworkspace_dialog(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let lang = AppState::language(cx);
        let entity = cx.entity().clone();
        dialogs::prompt_input_dialog(
            window,
            cx,
            i18n::t(lang, "ws.import"),
            "输入 .gitworkspace 文件路径：",
            r"例如：D:\team\game.gitworkspace",
            None,
            i18n::t(lang, "common.ok"),
            false,
            move |raw, window, cx| {
                if raw.is_empty() {
                    return;
                }
                let path = PathBuf::from(raw);
                match import_gitworkspace(&path) {
                    Ok(report) => {
                        let missing = report.missing_repos.len();
                        let ws_id = report.workspace.id;
                        let name = report.workspace.name.clone();
                        let _ = cx
                            .global_mut::<AppState>()
                            .workspaces
                            .upsert(report.workspace);
                        cx.global_mut::<AppState>().active_workspace_id = Some(ws_id);
                        cx.global_mut::<AppState>().repositories_panel_visible = true;
                        AppState::persist(cx);
                        entity.update(cx, |shell, cx| {
                            shell.manager_notice = Some(if missing > 0 {
                                format!("已导入工作区“{name}”（{missing} 个仓库目录缺失，可在左侧面板一键克隆）")
                            } else {
                                format!("已导入工作区“{name}”")
                            });
                            shell.sync_tabs_for_workspace(window, cx);
                        });
                    }
                    Err(err) => {
                        entity.update(cx, |shell, cx| {
                            shell.manager_error = Some(format!("导入 .gitworkspace 失败：{err}"));
                            cx.notify();
                        });
                    }
                }
            },
        );
    }

    /// Open dialog to export the active Workspace to a `.gitworkspace` file.
    pub(super) fn open_export_gitworkspace_dialog(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(ws_id) = AppState::get(cx).active_workspace_id else {
            return;
        };
        let Some(ws) = AppState::get(cx).workspaces.get(ws_id).cloned() else {
            return;
        };
        let suggested = ws
            .source_file
            .as_ref()
            .map(|p| p.display().to_string())
            .unwrap_or_else(|| format!("{}.gitworkspace", ws.name));
        let lang = AppState::language(cx);
        let entity = cx.entity().clone();
        dialogs::prompt_input_dialog(
            window,
            cx,
            i18n::t(lang, "ws.export"),
            "输入导出目标 .gitworkspace 文件路径：",
            r"例如：D:\team\game.gitworkspace",
            Some(&suggested),
            i18n::t(lang, "common.save"),
            false,
            move |raw, _window, cx| {
                if raw.is_empty() {
                    return;
                }
                let target = PathBuf::from(raw);
                match export_gitworkspace(&ws, &target) {
                    Ok(()) => {
                        entity.update(cx, |shell, cx| {
                            shell.manager_notice = Some(format!("已导出到 {}", target.display()));
                            cx.notify();
                        });
                    }
                    Err(err) => {
                        entity.update(cx, |shell, cx| {
                            shell.manager_error = Some(format!("导出失败：{err}"));
                            cx.notify();
                        });
                    }
                }
            },
        );
    }

    /// Open the Workspace switcher & management modal dialog.
    pub(super) fn open_workspace_switcher_dialog(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let lang = AppState::language(cx);
        let workspaces = AppState::get(cx).workspaces.list().to_vec();
        let active_id = AppState::get(cx).active_workspace_id;
        let entity = cx.entity().clone();

        window.open_dialog(cx, move |dialog, _, _| {
            let entity = entity.clone();
            let workspaces = workspaces.clone();
            dialog
                .title("切换 / 管理工作区")
                .width(px(480.))
                .content(move |content, _, _| {
                    let mut col = v_flex().gap_2().w_full();
                    // Option: None (use Recent Repos)
                    let entity_none = entity.clone();
                    col = col.child(
                        h_flex().w_full().gap_2().items_center().child(
                            if active_id.is_none() {
                                Button::new("ws-pick-none").primary()
                            } else {
                                Button::new("ws-pick-none").outline()
                            }
                            .flex_1()
                            .label(i18n::t(lang, "header.workspace_none"))
                            .tooltip(crate::i18n::tr(
                                lang,
                                "切换到无工作区模式（显示最近仓库列表）",
                                "Switch to no-workspace mode (recent repositories)",
                            ))
                            .on_click(move |_, window, cx| {
                                cx.global_mut::<AppState>().active_workspace_id = None;
                                AppState::persist(cx);
                                entity_none.update(cx, |shell, cx| {
                                    shell.sync_tabs_for_workspace(window, cx);
                                });
                                window.close_dialog(cx);
                            }),
                        ),
                    );

                    for ws in &workspaces {
                        let ws_id = ws.id;
                        let is_active = active_id == Some(ws_id);
                        let label = format!("{} ({} 仓库)", ws.name, ws.repos.len());
                        let entity_sel = entity.clone();
                        let entity_color = entity.clone();
                        let entity_del = entity.clone();
                        let next_color = next_preset_color(ws.color.as_deref());
                        let color_name = next_color.0;
                        let color_hex = next_color.1.to_string();
                        col = col.child(
                            h_flex()
                                .w_full()
                                .gap_2()
                                .items_center()
                                .child(
                                    if is_active {
                                        Button::new(format!("ws-pick-{ws_id}")).primary()
                                    } else {
                                        Button::new(format!("ws-pick-{ws_id}")).outline()
                                    }
                                    .flex_1()
                                    .label(label)
                                    .tooltip(crate::i18n::tr(
                                        lang,
                                        "切换到该工作区并同步顶部仓库标签页",
                                        "Switch to this workspace and sync repo tabs",
                                    ))
                                    .on_click(
                                        move |_, window, cx| {
                                            cx.global_mut::<AppState>().active_workspace_id =
                                                Some(ws_id);
                                            AppState::persist(cx);
                                            entity_sel.update(cx, |shell, cx| {
                                                shell.sync_tabs_for_workspace(window, cx);
                                            });
                                            window.close_dialog(cx);
                                        },
                                    ),
                                )
                                .child(
                                    Button::new(format!("ws-color-{ws_id}"))
                                        .ghost()
                                        .compact()
                                        .label(format!("色:{color_name}"))
                                        .tooltip(crate::i18n::tr(
                                            lang,
                                            "切换该工作区的标识颜色",
                                            "Cycle workspace accent color",
                                        ))
                                        .on_click(move |_, _window, cx| {
                                            let name = cx
                                                .global::<AppState>()
                                                .workspaces
                                                .get(ws_id)
                                                .map(|w| w.name.clone())
                                                .unwrap_or_default();
                                            let _ = cx
                                                .global_mut::<AppState>()
                                                .workspaces
                                                .update_meta(ws_id, name, Some(color_hex.clone()));
                                            entity_color.update(cx, |_, cx| cx.notify());
                                        }),
                                )
                                .child(
                                    Button::new(format!("ws-del-{ws_id}"))
                                        .ghost()
                                        .compact()
                                        .label(i18n::t(lang, "common.delete"))
                                        .tooltip(crate::i18n::tr(
                                            lang,
                                            "删除该工作区配置（不会删除本地仓库文件）",
                                            "Delete workspace entry (keeps local repositories intact)",
                                        ))
                                        .on_click(move |_, window, cx| {
                                            let _ = cx
                                                .global_mut::<AppState>()
                                                .workspaces
                                                .delete(ws_id);
                                            let state = cx.global_mut::<AppState>();
                                            if state.active_workspace_id == Some(ws_id) {
                                                state.active_workspace_id =
                                                    state.workspaces.list().first().map(|w| w.id);
                                            }
                                            AppState::persist(cx);
                                            entity_del.update(cx, |shell, cx| {
                                                shell.sync_tabs_for_workspace(window, cx);
                                            });
                                            window.close_dialog(cx);
                                        }),
                                ),
                        );
                    }

                    let e_new = entity.clone();
                    let e_imp = entity.clone();
                    let e_exp = entity.clone();
                    col = col.child(
                        h_flex()
                            .w_full()
                            .pt_2()
                            .gap_2()
                            .flex_wrap()
                            .child(
                                Button::new("ws-dialog-create")
                                    .outline()
                                    .compact()
                                    .label(i18n::t(lang, "ws.new_ws"))
                                    .tooltip(crate::i18n::tr(
                                        lang,
                                        "创建一个新的命名工作区",
                                        "Create a new named workspace",
                                    ))
                                    .on_click(move |_, window, cx| {
                                        window.close_dialog(cx);
                                        e_new.update(cx, |shell, cx| {
                                            shell.open_create_workspace_dialog(window, cx);
                                        });
                                    }),
                            )
                            .child(
                                Button::new("ws-dialog-import")
                                    .outline()
                                    .compact()
                                    .label(i18n::t(lang, "ws.import"))
                                    .tooltip(crate::i18n::tr(
                                        lang,
                                        "从 .gitworkspace 文件导入团队共享工作区配置",
                                        "Import a shared workspace from a .gitworkspace file",
                                    ))
                                    .on_click(move |_, window, cx| {
                                        window.close_dialog(cx);
                                        e_imp.update(cx, |shell, cx| {
                                            shell.open_import_gitworkspace_dialog(window, cx);
                                        });
                                    }),
                            )
                            .when(active_id.is_some(), |row| {
                                row.child(
                                    Button::new("ws-dialog-export")
                                        .outline()
                                        .compact()
                                        .label(i18n::t(lang, "ws.export"))
                                        .tooltip(crate::i18n::tr(
                                            lang,
                                            "将当前工作区导出为 .gitworkspace 共享文件",
                                            "Export active workspace to a .gitworkspace file",
                                        ))
                                        .on_click(move |_, window, cx| {
                                            window.close_dialog(cx);
                                            e_exp.update(cx, |shell, cx| {
                                                shell.open_export_gitworkspace_dialog(window, cx);
                                            });
                                        }),
                                )
                            }),
                    );
                    content.child(col)
                })
                .footer(
                    h_flex()
                        .w_full()
                        .justify_end()
                        .child(
                            Button::new("ws-dialog-close")
                                .outline()
                                .label(i18n::t(lang, "common.close"))
                                .tooltip(crate::i18n::tr(
                                    lang,
                                    "关闭工作区管理对话框",
                                    "Close workspace switcher dialog",
                                ))
                                .on_click(|_, window, cx| window.close_dialog(cx)),
                        )
                        .into_any_element(),
                )
        });
    }
}

fn next_preset_color(current: Option<&str>) -> (&'static str, &'static str) {
    let idx = current
        .and_then(|c| PRESET_COLORS.iter().position(|(_, hex)| *hex == c))
        .map(|i| (i + 1) % PRESET_COLORS.len())
        .unwrap_or(0);
    PRESET_COLORS[idx]
}
