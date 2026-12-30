//! Collapsible left Workspace Repositories panel showing grouped repositories,
//! search filter, live `RepoBadgeSummary` status badges, pin/new-window actions,
//! and one-click Clone for missing `.gitworkspace` repositories.

use std::path::PathBuf;

use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::input::Input;
use gpui_kit::component::scroll::ScrollableElement as _;
use gpui_kit::component::{ActiveTheme as _, h_flex, v_flex};
use gpui_kit::prelude::*;
use gpui_kit::*;

use corallum_core::ops;
use corallum_workspace::{RecentSortOrder, RepoBadgeSummary, RepoEntry};

use super::MainShell;
use crate::app_state::AppState;
use crate::i18n;
use crate::widgets;

impl MainShell {
    pub(super) fn render_workspace_panel(
        &mut self,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let _wp_span = corallum_core::perf_log::PerfSpan::start_threshold(
            "render",
            "render_workspace_panel",
            4.0,
        );
        let lang = AppState::language(cx);
        let theme = cx.theme();
        let border = theme.border;
        let muted = theme.muted;
        let muted_fg = theme.muted_foreground;
        let primary = theme.primary;
        let primary_fg = theme.primary_foreground;
        let warning = theme.warning;
        let danger = theme.danger;

        let query = self.ws_search_input.read(cx).value().trim().to_lowercase();
        let platform = AppState::platform(cx);

        let (active_ws, badge_cache, active_repo_key) = {
            let state = AppState::get(cx);
            let ws = state
                .active_workspace_id
                .and_then(|id| state.workspaces.get(id))
                .cloned();
            let active_key = if self.manager_open {
                None
            } else {
                self.active_tab
                    .and_then(|idx| self.tabs.get(idx))
                    .map(|tab| tab.repo.read(cx).repo_key.clone())
            };
            (ws, state.badge_cache.clone(), active_key)
        };

        let mut header = h_flex()
            .w_full()
            .px_2()
            .py_2()
            .gap_1()
            .items_center()
            .border_b_1()
            .border_color(border)
            .child(widgets::section_title(
                active_ws
                    .as_ref()
                    .map(|ws| ws.name.clone())
                    .unwrap_or_else(|| i18n::t(lang, "ws.panel_title").to_string()),
                muted_fg,
            ))
            .child(div().flex_1());

        if active_ws.is_some() {
            header = header
                .child(
                    Button::new("ws-panel-add-group")
                        .ghost()
                        .compact()
                        .label(crate::i18n::tr(lang, "+组", "+Grp"))
                        .tooltip(crate::i18n::tr(
                            lang,
                            "在当前工作区中新建仓库分组",
                            "Create a new repository group in this workspace",
                        ))
                        .on_click(cx.listener(|this, _, window, cx| {
                            this.open_create_group_dialog(window, cx);
                        })),
                )
                .child(
                    Button::new("ws-panel-add-repo")
                        .ghost()
                        .compact()
                        .label(crate::i18n::tr(lang, "+库", "+Repo"))
                        .tooltip(crate::i18n::tr(
                            lang,
                            "向当前工作区添加一个本地 Git 仓库",
                            "Add a local Git repository to this workspace",
                        ))
                        .on_click(cx.listener(|this, _, window, cx| {
                            this.open_add_repo_to_workspace_dialog(window, cx);
                        })),
                );
        }

        let mut list = v_flex().w_full().gap_1().p_2();

        if let Some(ws) = active_ws {
            let ws_id = ws.id;
            let matches = |entry: &RepoEntry| -> bool {
                if query.is_empty() {
                    return true;
                }
                entry.display_name().to_lowercase().contains(&query)
                    || entry.path.to_string_lossy().to_lowercase().contains(&query)
            };

            let mut rendered_any = false;
            // Groups in declared order.
            for group in &ws.groups {
                let mut members: Vec<&RepoEntry> = ws
                    .repos
                    .iter()
                    .filter(|r| r.group_id.as_deref() == Some(group.id.as_str()) && matches(r))
                    .collect();
                if members.is_empty() && !query.is_empty() {
                    continue;
                }
                members.sort_by_key(|r| !r.pinned);
                rendered_any = true;
                let gid = group.id.clone();
                let arrow = if group.collapsed { "▸" } else { "▾" };
                list = list.child(
                    h_flex().w_full().gap_1().items_center().child(
                        Button::new(format!("ws-grp-{gid}"))
                            .ghost()
                            .compact()
                            .label(format!("{arrow} {} ({})", group.name, members.len()))
                            .tooltip(crate::i18n::tr(
                                lang,
                                "折叠或展开该仓库分组",
                                "Expand or collapse this repository group",
                            ))
                            .on_click(cx.listener(move |_this, _, _window, cx| {
                                let _ = cx
                                    .global_mut::<AppState>()
                                    .workspaces
                                    .toggle_group_collapsed(ws_id, &gid);
                                cx.notify();
                            })),
                    ),
                );
                if !group.collapsed {
                    for entry in members {
                        let key = platform.repo_path_key(&entry.path);
                        let badge = badge_cache.get(&key);
                        let is_active = active_repo_key.as_deref() == Some(key.as_str());
                        list = list.child(self.render_ws_repo_row(
                            entry,
                            Some(ws_id),
                            badge,
                            is_active,
                            lang,
                            muted,
                            muted_fg,
                            primary,
                            primary_fg,
                            warning,
                            danger,
                            cx,
                        ));
                    }
                }
            }

            // Ungrouped entries.
            let mut ungrouped: Vec<&RepoEntry> = ws
                .repos
                .iter()
                .filter(|r| {
                    let has_valid_group = r
                        .group_id
                        .as_deref()
                        .is_some_and(|gid| ws.groups.iter().any(|g| g.id == gid));
                    !has_valid_group && matches(r)
                })
                .collect();
            if !ungrouped.is_empty() {
                ungrouped.sort_by_key(|r| !r.pinned);
                rendered_any = true;
                if !ws.groups.is_empty() {
                    list = list.child(div().px_1().pt_1().text_xs().text_color(muted_fg).child(
                        format!("{} ({})", i18n::t(lang, "ws.ungrouped"), ungrouped.len()),
                    ));
                }
                for entry in ungrouped {
                    let key = platform.repo_path_key(&entry.path);
                    let badge = badge_cache.get(&key);
                    let is_active = active_repo_key.as_deref() == Some(key.as_str());
                    list = list.child(self.render_ws_repo_row(
                        entry,
                        Some(ws_id),
                        badge,
                        is_active,
                        lang,
                        muted,
                        muted_fg,
                        primary,
                        primary_fg,
                        warning,
                        danger,
                        cx,
                    ));
                }
            }

            if !rendered_any {
                list = list.child(widgets::empty_hint(i18n::t(lang, "ws.empty"), muted_fg));
            }
        } else {
            // Fallback: Recent Repositories when no Workspace is active.
            let recents = AppState::get(cx)
                .recent
                .search(&query, RecentSortOrder::LastOpenedDesc);
            if recents.is_empty() {
                list = list.child(widgets::empty_hint(i18n::t(lang, "ws.empty"), muted_fg));
            } else {
                for recent in recents {
                    let entry = RepoEntry {
                        path: recent.path,
                        alias: recent.alias,
                        pinned: recent.pinned,
                        group_id: None,
                        remote_url_hint: None,
                        last_opened: recent.last_opened,
                    };
                    let key = platform.repo_path_key(&entry.path);
                    let badge = badge_cache.get(&key);
                    let is_active = active_repo_key.as_deref() == Some(key.as_str());
                    list = list.child(self.render_ws_repo_row(
                        &entry, None, badge, is_active, lang, muted, muted_fg, primary, primary_fg,
                        warning, danger, cx,
                    ));
                }
            }
        }

        v_flex()
            .w(px(238.))
            .flex_shrink_0()
            .h_full()
            .min_h_0()
            .border_r_1()
            .border_color(border)
            .bg(muted.opacity(0.12))
            .child(header)
            .child(div().px_2().py_1().child(Input::new(&self.ws_search_input)))
            .child(
                div()
                    .flex_1()
                    .min_h_0()
                    .overflow_y_scrollbar()
                    .id("workspace-panel-scroll")
                    .child(list),
            )
            .into_any_element()
    }

    #[allow(clippy::too_many_arguments)]
    fn render_ws_repo_row(
        &self,
        entry: &RepoEntry,
        ws_id: Option<uuid::Uuid>,
        badge: Option<&RepoBadgeSummary>,
        is_active: bool,
        lang: corallum_workspace::AppLanguage,
        muted: Hsla,
        muted_fg: Hsla,
        primary: Hsla,
        primary_fg: Hsla,
        warning: Hsla,
        danger: Hsla,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let missing = !entry.path.is_dir();
        let name = entry.display_name();
        let open_path = entry.path.clone();
        let win_path = entry.path.clone();
        let pin_path = entry.path.clone();
        let row_id = format!("ws-repo:{}", entry.path.display());

        let mut top = h_flex().w_full().gap_1().items_center();
        if entry.pinned {
            top = top.child(div().text_xs().text_color(warning).child("★"));
        }
        top = top.child(
            div()
                .flex_1()
                .min_w_0()
                .truncate()
                .text_sm()
                .font_weight(if is_active {
                    FontWeight::SEMIBOLD
                } else {
                    FontWeight::NORMAL
                })
                .child(name),
        );
        top = top.child(
            Button::new(format!("{row_id}:pin"))
                .ghost()
                .compact()
                .label(if entry.pinned { "★" } else { "☆" })
                .tooltip(crate::i18n::tr(
                    lang,
                    "固定或取消固定该仓库（固定后保留实时文件监听）",
                    "Pin or unpin this repository for priority file watching",
                ))
                .on_click(cx.listener(move |this, _, _window, cx| {
                    if let Some(id) = ws_id {
                        let _ = cx
                            .global_mut::<AppState>()
                            .workspaces
                            .toggle_repo_pin(id, &pin_path);
                    } else {
                        let state = cx.global_mut::<AppState>();
                        state.recent.toggle_pin(&pin_path);
                        let _ = state.recent.save();
                    }
                    this.reconcile_watchers_and_poller(cx);
                    cx.notify();
                })),
        );
        if !missing {
            top = top.child(
                Button::new(format!("{row_id}:win"))
                    .ghost()
                    .compact()
                    .label(i18n::t(lang, "ws.new_win"))
                    .tooltip(crate::i18n::tr(
                        lang,
                        "在独立的新窗口中打开该仓库",
                        "Open this repository in a new window",
                    ))
                    .on_click(move |_, _window, cx| {
                        super::open_secondary_window_for(cx, Some(win_path.clone()));
                    }),
            );
        }

        let mut bottom = h_flex().w_full().gap_1().items_center().flex_wrap();
        if missing {
            bottom = bottom.child(widgets::chip(
                i18n::t(lang, "ws.missing"),
                danger,
                primary_fg,
            ));
            if let Some(url) = entry.remote_url_hint.clone() {
                let clone_target = entry.path.clone();
                bottom = bottom.child(
                    Button::new(format!("{row_id}:clone"))
                        .outline()
                        .compact()
                        .label(i18n::t(lang, "ws.clone"))
                        .tooltip(crate::i18n::tr(
                            lang,
                            "根据工作区记录的远端地址一键克隆缺失仓库",
                            "Clone missing repository from workspace remote URL hint",
                        ))
                        .on_click(cx.listener(move |this, _, window, cx| {
                            this.start_clone_missing_repo(
                                url.clone(),
                                clone_target.clone(),
                                window,
                                cx,
                            );
                        })),
                );
            }
        } else if let Some(b) = badge {
            if let Some(branch) = &b.branch {
                bottom = bottom.child(
                    div()
                        .text_xs()
                        .text_color(muted_fg)
                        .truncate()
                        .max_w(px(105.))
                        .child(branch.clone()),
                );
            }
            if b.dirty_count + b.staged_count > 0 {
                bottom = bottom.child(
                    div()
                        .text_xs()
                        .text_color(warning)
                        .child(format!("●{}", b.dirty_count + b.staged_count)),
                );
            }
            if b.ahead > 0 {
                bottom = bottom.child(
                    div()
                        .text_xs()
                        .text_color(primary)
                        .child(format!("⇡{}", b.ahead)),
                );
            }
            if b.behind > 0 {
                bottom = bottom.child(
                    div()
                        .text_xs()
                        .text_color(warning)
                        .child(format!("⇣{}", b.behind)),
                );
            }
            if b.has_conflicts {
                bottom = bottom.child(widgets::chip("冲突", danger, primary_fg));
            } else if let Some(op) = b.in_progress {
                bottom = bottom.child(widgets::chip(op.badge_label(), danger, primary_fg));
            }
        } else {
            bottom = bottom.child(div().text_xs().text_color(muted_fg).child("…"));
        }

        let card = v_flex()
            .id(ElementId::from(row_id))
            .w_full()
            .px_2()
            .py_1()
            .gap_1()
            .rounded_md()
            .bg(if is_active {
                primary.opacity(0.16)
            } else {
                muted.opacity(0.28)
            })
            .child(top)
            .child(bottom);

        if missing {
            card.into_any_element()
        } else {
            card.cursor_pointer()
                .on_click(cx.listener(move |this, _, window, cx| {
                    this.open_repo_tab(open_path.clone(), window, cx);
                }))
                .into_any_element()
        }
    }

    pub(super) fn start_clone_missing_repo(
        &mut self,
        url: String,
        target: PathBuf,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.clone_in_progress {
            return;
        }
        let runner = AppState::runner(cx);
        let token = corallum_core::cli::CancellationToken::new();
        self.clone_in_progress = true;
        self.clone_progress = Some(format!("正在克隆 {}…", target.display()));
        self.clone_token = Some(token.clone());
        cx.notify();

        let (tx, rx) = std::sync::mpsc::channel::<String>();
        let tx = std::sync::Arc::new(std::sync::Mutex::new(tx));
        cx.spawn_in(window, async move |this, cx| {
            let poll_this = this.clone();
            let poll_task = cx.spawn(async move |cx| {
                loop {
                    while let Ok(msg) = rx.try_recv() {
                        let _ = poll_this.update(cx, |shell, cx| {
                            shell.clone_progress = Some(msg);
                            cx.notify();
                        });
                    }
                    cx.background_executor()
                        .timer(std::time::Duration::from_millis(40))
                        .await;
                    if poll_this.upgrade().is_none() {
                        return;
                    }
                }
            });

            let result = cx
                .background_executor()
                .spawn(async move {
                    ops::clone_repo(&runner, &url, &target, Some(&token), move |progress| {
                        if let Ok(sender) = tx.lock() {
                            let _ = sender.send(progress.raw);
                        }
                    })
                    .map(|()| target)
                    .map_err(|err| err.to_string())
                })
                .await;
            drop(poll_task);

            let _ = this.update_in(cx, |shell, window, cx| {
                shell.clone_in_progress = false;
                shell.clone_progress = None;
                shell.clone_token = None;
                match result {
                    Ok(path) => {
                        shell.open_repo_tab(path, window, cx);
                        shell.reconcile_watchers_and_poller(cx);
                    }
                    Err(err) => {
                        shell.manager_error = Some(format!("克隆失败：{err}"));
                    }
                }
                cx.notify();
            });
        })
        .detach();
    }
}
