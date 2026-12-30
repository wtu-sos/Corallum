//! Global fuzzy-searchable Command Palette (`Ctrl+P` / `Ctrl+Shift+P`).

use std::path::PathBuf;

use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::input::Input;
use gpui_kit::component::scroll::ScrollableElement as _;
use gpui_kit::component::{ActiveTheme as _, h_flex, v_flex};
use gpui_kit::prelude::*;
use gpui_kit::*;
use uuid::Uuid;

use corallum_core::ops;
use corallum_workspace::{CustomScript, RefreshScope, ScriptContext};

use super::MainShell;
use crate::app_state::AppState;
use crate::i18n;
use crate::repo_view::CenterMode;
use crate::ui_kit;
use crate::widgets;

/// Kind of item shown inside the Command Palette.
#[derive(Debug, Clone)]
pub(super) enum PaletteAction {
    OpenRepo(PathBuf),
    SwitchWorkspace(Uuid),
    CheckoutBranch(String),
    OpenManager,
    ToggleRepoPanel,
    ToggleTheme,
    NewWindow,
    CreateWorkspace,
    ImportGitWorkspace,
    ExportGitWorkspace,
    RefreshRepo,
    SwitchCenter(CenterMode),
    OpenSettings,
    ToggleCommandLog,
    ToggleLanguage,
    RunScript(CustomScript),
    RunPlugin {
        plugin_id: String,
        command_id: String,
    },
}

#[derive(Debug, Clone)]
pub(super) struct PaletteItem {
    pub category: &'static str,
    pub label: String,
    pub detail: String,
    pub action: PaletteAction,
}

/// Deterministic fuzzy/subsequence match score (higher is better).
///
/// Prefers exact prefix matches, substring matches, word-boundary hits, and
/// tight contiguous runs; handles CJK substrings case-insensitively.
pub fn fuzzy_match(query: &str, candidate: &str) -> Option<i32> {
    let q = query.trim().to_lowercase();
    if q.is_empty() {
        return Some(0);
    }
    let c = candidate.to_lowercase();
    if c.starts_with(&q) {
        return Some(1000 - c.len() as i32);
    }
    if let Some(pos) = c.find(&q) {
        return Some(700 - pos as i32 * 2 - (c.len() - q.len()) as i32);
    }

    let mut score = 0i32;
    let mut c_chars = c.char_indices().peekable();
    let mut last_match_idx: Option<usize> = None;
    let mut prev_char: Option<char> = None;

    for qc in q.chars() {
        let mut found = false;
        for (byte_idx, cc) in c_chars.by_ref() {
            if cc == qc {
                score += 10;
                if let Some(prev) = last_match_idx
                    && byte_idx == prev + prev_char.map_or(1, char::len_utf8)
                {
                    score += 15;
                }
                if prev_char.is_none_or(|p| matches!(p, '/' | '\\' | '-' | '_' | ' ' | '.')) {
                    score += 12;
                }
                last_match_idx = Some(byte_idx);
                prev_char = Some(cc);
                found = true;
                break;
            }
            prev_char = Some(cc);
        }
        if !found {
            return None;
        }
    }
    Some(score - (c.len() as i32 / 4))
}

impl MainShell {
    pub(super) fn toggle_command_palette(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.palette_open = !self.palette_open;
        if self.palette_open {
            self.palette_selected = 0;
            self.palette_input
                .update(cx, |state, cx| state.set_value("", window, cx));
            let focus = self.palette_input.read(cx).focus_handle(cx);
            window.focus(&focus, cx);
        }
        cx.notify();
    }

    pub(super) fn dismiss_command_palette(&mut self, cx: &mut Context<Self>) {
        if self.palette_open {
            self.palette_open = false;
            cx.notify();
        }
    }

    pub(super) fn palette_items(&self, cx: &App) -> Vec<PaletteItem> {
        let lang = AppState::language(cx);
        let query = self.palette_input.read(cx).value().to_string();
        let state = AppState::get(cx);
        let mut items = Vec::new();

        // 1. Repositories (active workspace + recent, deduplicated).
        let mut seen_repos = std::collections::HashSet::new();
        if let Some(ws) = state
            .active_workspace_id
            .and_then(|id| state.workspaces.get(id))
        {
            for r in &ws.repos {
                if r.path.is_dir() && seen_repos.insert(state.platform.repo_path_key(&r.path)) {
                    items.push(PaletteItem {
                        category: i18n::t(lang, "palette.cat_repo"),
                        label: r.display_name(),
                        detail: r.path.display().to_string(),
                        action: PaletteAction::OpenRepo(r.path.clone()),
                    });
                }
            }
        }
        for r in &state.recent.state().recent_repos {
            if r.path.is_dir() && seen_repos.insert(state.platform.repo_path_key(&r.path)) {
                items.push(PaletteItem {
                    category: i18n::t(lang, "palette.cat_repo"),
                    label: r.display_name(),
                    detail: r.path.display().to_string(),
                    action: PaletteAction::OpenRepo(r.path.clone()),
                });
            }
        }

        // 2. Workspaces.
        for ws in state.workspaces.list() {
            items.push(PaletteItem {
                category: i18n::t(lang, "palette.cat_ws"),
                label: ws.name.clone(),
                detail: format!("{} 仓库", ws.repos.len()),
                action: PaletteAction::SwitchWorkspace(ws.id),
            });
        }

        // 3. Active repo branches.
        if let Some(tab) = self.active_tab.and_then(|idx| self.tabs.get(idx)) {
            let repo = tab.repo.read(cx);
            for br in &repo.refs.local_branches {
                items.push(PaletteItem {
                    category: i18n::t(lang, "palette.cat_branch"),
                    label: br.name.clone(),
                    detail: "local branch".to_string(),
                    action: PaletteAction::CheckoutBranch(br.name.clone()),
                });
            }
        }

        // 4. Workbench actions.
        let cat_act = i18n::t(lang, "palette.cat_action");
        let actions = [
            (
                "打开仓库管理 / Open Repository Manager",
                PaletteAction::OpenManager,
            ),
            (
                "切换左侧仓库列表 / Toggle Repositories Panel",
                PaletteAction::ToggleRepoPanel,
            ),
            (
                "切换深浅主题 / Toggle Light/Dark Theme",
                PaletteAction::ToggleTheme,
            ),
            ("新窗口 / New Window", PaletteAction::NewWindow),
            (
                "新建工作区 / Create Workspace",
                PaletteAction::CreateWorkspace,
            ),
            (
                "导入 .gitworkspace / Import Workspace",
                PaletteAction::ImportGitWorkspace,
            ),
            (
                "导出 .gitworkspace / Export Workspace",
                PaletteAction::ExportGitWorkspace,
            ),
            ("刷新仓库 / Refresh Repository", PaletteAction::RefreshRepo),
            (
                "切换到提交图 / Switch to Commit Graph",
                PaletteAction::SwitchCenter(CenterMode::Graph),
            ),
            (
                "切换到工作区变更 / Switch to Changes",
                PaletteAction::SwitchCenter(CenterMode::Changes),
            ),
            (
                "切换到 Reflog / Switch to Reflog",
                PaletteAction::SwitchCenter(CenterMode::Reflog),
            ),
            ("打开设置 / Open Settings", PaletteAction::OpenSettings),
            (
                "切换语言 (zh-CN / en-US) / Toggle Language",
                PaletteAction::ToggleLanguage,
            ),
            (
                "折叠/展开命令日志 / Toggle Command Log",
                PaletteAction::ToggleCommandLog,
            ),
        ];
        for (label, action) in actions {
            items.push(PaletteItem {
                category: cat_act,
                label: label.to_string(),
                detail: String::new(),
                action,
            });
        }

        // 5. Custom scripts.
        let cat_script = i18n::t(lang, "palette.cat_script");
        for script in &state.config.config().custom_scripts {
            if script.show_in_palette {
                items.push(PaletteItem {
                    category: cat_script,
                    label: script.name.clone(),
                    detail: script.command.clone(),
                    action: PaletteAction::RunScript(script.clone()),
                });
            }
        }

        // 6. Active plugin commands (use `try_lock` so UI rendering never blocks).
        let cat_plugin = i18n::t(lang, "palette.cat_plugin");
        if let Ok(host) = state.plugin_host.try_lock() {
            for cmd in host.command_registry().list() {
                items.push(PaletteItem {
                    category: cat_plugin,
                    label: cmd.title.clone(),
                    detail: format!("{}:{}", cmd.plugin_id, cmd.command_id),
                    action: PaletteAction::RunPlugin {
                        plugin_id: cmd.plugin_id.clone(),
                        command_id: cmd.command_id.clone(),
                    },
                });
            }
        }

        // Keep plugin commands ahead of truncation so installed plugins are
        // always discoverable as soon as Ctrl+P opens.
        let mut scored: Vec<(i32, usize, PaletteItem)> = items
            .into_iter()
            .enumerate()
            .filter_map(|(idx, item)| {
                let haystack = if item.detail.is_empty() {
                    item.label.clone()
                } else {
                    format!("{} {}", item.label, item.detail)
                };
                let bonus =
                    if query.is_empty() && matches!(item.action, PaletteAction::RunPlugin { .. }) {
                        100
                    } else {
                        0
                    };
                fuzzy_match(&query, &haystack).map(|score| (score + bonus, idx, item))
            })
            .collect();
        scored.sort_by(|a, b| b.0.cmp(&a.0).then_with(|| a.1.cmp(&b.1)));
        scored
            .into_iter()
            .take(40)
            .map(|(_, _, item)| item)
            .collect()
    }

    pub(super) fn execute_palette_action(
        &mut self,
        action: PaletteAction,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.palette_open = false;
        match action {
            PaletteAction::OpenRepo(path) => self.open_repo_tab(path, window, cx),
            PaletteAction::SwitchWorkspace(id) => {
                cx.global_mut::<AppState>().active_workspace_id = Some(id);
                AppState::persist(cx);
                self.sync_tabs_for_workspace(window, cx);
            }
            PaletteAction::CheckoutBranch(name) => {
                if let Some(tab) = self.active_tab.and_then(|idx| self.tabs.get(idx)) {
                    let repo = tab.repo.clone();
                    let root = repo.read(cx).root.clone();
                    let runner = AppState::runner(cx);
                    cx.spawn(async move |_this, cx| {
                        let _ = cx
                            .background_executor()
                            .spawn(async move { ops::checkout_branch(&runner, &root, &name) })
                            .await;
                        repo.update(cx, |repo, cx| {
                            repo.refresh(
                                RefreshScope::STATUS
                                    | RefreshScope::REFS
                                    | RefreshScope::GRAPH
                                    | RefreshScope::OPERATION_STATE,
                                cx,
                            )
                        });
                    })
                    .detach();
                }
            }
            PaletteAction::OpenManager => self.show_manager(cx),
            PaletteAction::ToggleRepoPanel => {
                let state = cx.global_mut::<AppState>();
                state.repositories_panel_visible = !state.repositories_panel_visible;
                AppState::persist(cx);
            }
            PaletteAction::ToggleTheme => {
                ui_kit::toggle_theme(cx);
                let mode = if ui_kit::is_dark(cx) {
                    Some("dark".to_string())
                } else {
                    Some("light".to_string())
                };
                let state = cx.global_mut::<AppState>();
                state.recent.set_theme_mode(mode);
                let _ = state.recent.save();
            }
            PaletteAction::NewWindow => super::open_secondary_window(cx),
            PaletteAction::CreateWorkspace => self.open_create_workspace_dialog(window, cx),
            PaletteAction::ImportGitWorkspace => self.open_import_gitworkspace_dialog(window, cx),
            PaletteAction::ExportGitWorkspace => self.open_export_gitworkspace_dialog(window, cx),
            PaletteAction::RefreshRepo => {
                if let Some(tab) = self.active_tab.and_then(|idx| self.tabs.get(idx)) {
                    tab.repo
                        .update(cx, |repo, cx| repo.refresh(RefreshScope::ALL, cx));
                }
            }
            PaletteAction::SwitchCenter(mode) => {
                if let Some(tab) = self.active_tab.and_then(|idx| self.tabs.get(idx)) {
                    self.manager_open = false;
                    tab.view.update(cx, |view, cx| {
                        view.set_center_mode(mode, cx);
                    });
                }
            }
            PaletteAction::OpenSettings => self.open_settings_dialog(window, cx),
            PaletteAction::ToggleLanguage => {
                let state = cx.global_mut::<AppState>();
                let next = match state.config.config().language {
                    corallum_workspace::AppLanguage::ZhCn => corallum_workspace::AppLanguage::EnUs,
                    corallum_workspace::AppLanguage::EnUs => corallum_workspace::AppLanguage::ZhCn,
                };
                state.config.config_mut().language = next;
                let _ = state.config.save();
            }
            PaletteAction::ToggleCommandLog => {
                self.log_expanded = !self.log_expanded;
            }
            PaletteAction::RunScript(script) => {
                self.run_custom_script(script, cx);
            }
            PaletteAction::RunPlugin {
                plugin_id,
                command_id,
            } => {
                self.run_plugin_command(plugin_id, command_id, window, cx);
            }
        }
        cx.notify();
    }

    pub(super) fn run_custom_script(&mut self, script: CustomScript, cx: &mut Context<Self>) {
        let Some(tab) = self.active_tab.and_then(|idx| self.tabs.get(idx)) else {
            return;
        };
        let (root, branch, commit, file) = {
            let repo = tab.repo.read(cx);
            let view = tab.view.read(cx);
            (
                repo.root.clone(),
                repo.status.branch.branch.clone().unwrap_or_default(),
                view.selected_commit.clone().unwrap_or_default(),
                view.diff_selection
                    .as_ref()
                    .map(|s| s.path().to_string())
                    .unwrap_or_default(),
            )
        };
        let args = script.expand_args(&ScriptContext {
            repo: root.display().to_string(),
            branch,
            commit,
            file,
        });
        let runner = AppState::runner(cx);
        let cmd = script.command;
        cx.spawn(async move |this, cx| {
            let _ = cx
                .background_executor()
                .spawn(async move { runner.run_external(&cmd, &root, &root, &args) })
                .await;
            let _ = this.update(cx, |_, cx| cx.notify());
        })
        .detach();
    }

    pub(super) fn run_plugin_command(
        &mut self,
        plugin_id: String,
        command_id: String,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let (root, branch, selected_commit, selected_file) = self
            .active_tab
            .and_then(|idx| self.tabs.get(idx))
            .map(|tab| {
                let repo = tab.repo.read(cx);
                let view = tab.view.read(cx);
                (
                    repo.root.clone(),
                    repo.status.branch.branch.clone().unwrap_or_default(),
                    view.selected_commit.clone().unwrap_or_default(),
                    view.diff_selection
                        .as_ref()
                        .map(|s| s.path().to_string())
                        .unwrap_or_default(),
                )
            })
            .unwrap_or_default();

        let plugin_host = AppState::plugin_host(cx);
        let platform = AppState::platform(cx);
        let runner = AppState::runner(cx);
        let ctx = corallum_plugin::PluginContext {
            repo_path: root.display().to_string(),
            branch,
            selected_commit,
            selected_file,
            event: None,
            action_id: None,
            inputs: std::collections::BTreeMap::new(),
        };
        let ctx_for_ui = ctx.clone();

        cx.spawn_in(window, async move |this, cx| {
            let p_id = plugin_id.clone();
            let c_id = command_id.clone();
            let started = std::time::Instant::now();
            let result = cx
                .background_executor()
                .spawn(async move {
                    // Snapshot command metadata under the lock, then release it
                    // immediately so slow/timed-out plugins never block the UI.
                    let prepared = plugin_host
                        .lock()
                        .map_err(|_| "plugin host lock poisoned".to_string())?
                        .prepare_command(&p_id, &c_id)
                        .map_err(|err| err.to_string())?;
                    let can_notify = super::plugin_ui_dialog::can_notify_ui(&prepared);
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
            let (exit_code, stdout, stderr, notice) = match &result {
                Ok((_, res)) => (
                    Some(0),
                    res.output.clone().unwrap_or_default(),
                    String::new(),
                    res.notify
                        .clone()
                        .or_else(|| Some(format!("插件 {plugin_id}:{command_id} 执行完成"))),
                ),
                Err(err) => (
                    Some(1),
                    String::new(),
                    err.clone(),
                    Some(format!("插件执行失败：{err}")),
                ),
            };
            runner.record_external(
                format!("plugin:{plugin_id}"),
                root,
                vec![command_id.clone()],
                corallum_core::cli::CommandMode::Read,
                duration_ms,
                exit_code,
                &stdout,
                &stderr,
            );
            let _ = this.update_in(cx, |shell, window, cx| {
                match result {
                    Ok((can_notify, res)) => {
                        if let Some(msg) = res.notify
                            && can_notify
                        {
                            shell.show_plugin_notice(msg, false, cx);
                        } else if res.ui.is_none() {
                            shell.manager_notice = notice;
                        }
                        if !res.effects.is_empty() {
                            shell.execute_plugin_effects(res.effects, can_notify, window, cx);
                        }
                        if let Some(view) = res.ui {
                            shell.open_plugin_ui_dialog(
                                plugin_id, command_id, ctx_for_ui, can_notify, view, window, cx,
                            );
                        }
                    }
                    Err(_) => {
                        shell.manager_error = notice;
                    }
                }
                cx.notify();
            });
        })
        .detach();
    }

    pub(super) fn palette_move_selection(&mut self, delta: isize, cx: &mut Context<Self>) {
        let len = self.palette_items(cx).len();
        if len == 0 {
            self.palette_selected = 0;
            return;
        }
        let next = (self.palette_selected as isize + delta).rem_euclid(len as isize) as usize;
        self.palette_selected = next;
        cx.notify();
    }

    pub(super) fn palette_confirm_selection(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let items = self.palette_items(cx);
        if let Some(item) = items
            .get(self.palette_selected)
            .or_else(|| items.first())
            .cloned()
        {
            self.execute_palette_action(item.action, window, cx);
        }
    }

    pub(super) fn render_command_palette(&mut self, cx: &mut Context<Self>) -> AnyElement {
        let lang = AppState::language(cx);
        let theme = cx.theme();
        let bg = theme.background;
        let border = theme.border;
        let muted = theme.muted;
        let muted_fg = theme.muted_foreground;
        let primary = theme.primary;
        let primary_fg = theme.primary_foreground;

        let items = self.palette_items(cx);
        let selected = self.palette_selected.min(items.len().saturating_sub(1));

        let mut list = v_flex().w_full().gap_1().p_2();
        if items.is_empty() {
            list = list.child(widgets::empty_hint(
                i18n::t(lang, "palette.empty"),
                muted_fg,
            ));
        } else {
            for (idx, item) in items.into_iter().enumerate() {
                let is_sel = idx == selected;
                let action = item.action;
                list = list.child(
                    h_flex()
                        .id(ElementId::from(format!("palette-row-{idx}")))
                        .w_full()
                        .px_2()
                        .py_1()
                        .gap_2()
                        .rounded_md()
                        .cursor_pointer()
                        .bg(if is_sel {
                            primary.opacity(0.22)
                        } else {
                            muted.opacity(0.18)
                        })
                        .items_center()
                        .child(widgets::chip(item.category, muted, muted_fg))
                        .child(div().text_sm().child(item.label))
                        .child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .truncate()
                                .text_xs()
                                .text_color(muted_fg)
                                .child(item.detail),
                        )
                        .on_click(cx.listener(move |this, _, window, cx| {
                            this.execute_palette_action(action.clone(), window, cx);
                        })),
                );
            }
        }

        let modal = v_flex()
            .w(px(640.))
            .max_h(px(460.))
            .rounded_lg()
            .border_1()
            .border_color(border)
            .bg(bg)
            .shadow_lg()
            .p_2()
            .gap_2()
            .child(
                h_flex()
                    .gap_2()
                    .items_center()
                    .child(div().flex_1().child(Input::new(&self.palette_input)))
                    .child(
                        Button::new("palette-close")
                            .ghost()
                            .compact()
                            .label(i18n::t(lang, "common.close"))
                            .tooltip(crate::i18n::tr(
                                lang,
                                "关闭命令面板（Esc）",
                                "Close Command Palette (Esc)",
                            ))
                            .on_click(cx.listener(|this, _, _window, cx| {
                                this.dismiss_command_palette(cx);
                            })),
                    ),
            )
            .child(
                div()
                    .w_full()
                    .flex_1()
                    .min_h_0()
                    .max_h(px(360.))
                    .overflow_y_scrollbar()
                    .id("palette-list-scroll")
                    .child(list),
            )
            .on_mouse_down(MouseButton::Left, |_, _, cx| {
                cx.stop_propagation();
            });

        div()
            .id("command-palette-backdrop")
            .absolute()
            .inset_0()
            .bg(primary_fg.opacity(0.0))
            .bg(hsla(0.0, 0.0, 0.0, 0.42))
            .flex()
            .justify_center()
            .pt(px(72.))
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|this, _, _window, cx| {
                    this.dismiss_command_palette(cx);
                }),
            )
            .child(modal)
            .into_any_element()
    }
}

#[cfg(test)]
mod tests {
    use super::fuzzy_match;

    #[::core::prelude::v1::test]
    fn fuzzy_match_ranks_prefix_over_substring_over_subsequence() {
        let prefix = fuzzy_match("cor", "corallum-core").expect("prefix");
        let substr = fuzzy_match("cor", "my-corallum").expect("substr");
        let subseq = fuzzy_match("cor", "c-o-x-r-y").expect("subseq");
        assert!(prefix > substr);
        assert!(substr > subseq);
        assert!(fuzzy_match("xyz", "corallum").is_none());
        assert!(fuzzy_match("游戏", "D:\\work\\游戏项目").is_some());
    }
}
