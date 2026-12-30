//! Repository Manager: open / init / clone + recent repositories list.

use std::path::PathBuf;

use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::input::Input;
use gpui_kit::component::scroll::ScrollableElement as _;
use gpui_kit::component::{ActiveTheme as _, h_flex, v_flex};
use gpui_kit::prelude::*;
use gpui_kit::*;

use corallum_core::cli::{CancellationToken, GitProgress};
use corallum_core::ops;
use corallum_workspace::RecentSortOrder;

use super::MainShell;
use crate::app_state::AppState;
use crate::repo_view::format_progress;
use crate::widgets;

impl MainShell {
    pub(super) fn render_manager(
        &mut self,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let lang = AppState::language(cx);
        let theme = cx.theme();
        let border = theme.border;
        let muted = theme.muted;
        let muted_fg = theme.muted_foreground;
        let fg = theme.foreground;
        let primary = theme.primary;
        let success = theme.success;
        let danger = theme.danger;

        let mut col = v_flex().gap_4().p_6();
        col =
            col.child(
                v_flex()
                    .gap_1()
                    .child(
                        div()
                            .text_xl()
                            .font_weight(FontWeight::BOLD)
                            .child("Repository Manager"),
                    )
                    .child(div().text_sm().text_color(muted_fg).child(
                        "打开本地仓库、初始化新仓库或克隆远程仓库；最近打开的仓库显示在下方。",
                    )),
            );

        // ---- Open / Init / Clone card ----
        let browse = Button::new("manager-browse")
            .outline()
            .label("浏览目录…")
            .tooltip("打开系统目录选择器以填写仓库路径")
            .on_click(cx.listener(|this, _, window, cx| this.pick_directory(window, cx)));
        let open_btn = Button::new("manager-open")
            .primary()
            .label("打开仓库")
            .tooltip("打开上方路径指定的本地 Git 仓库")
            .on_click(cx.listener(|this, _, window, cx| this.open_from_path_input(window, cx)));
        let init_btn = Button::new("manager-init")
            .outline()
            .label("初始化仓库")
            .tooltip("在上方路径执行 git init 创建新仓库并打开")
            .on_click(cx.listener(|this, _, window, cx| this.init_from_path_input(window, cx)));
        let clone_btn = Button::new("manager-clone")
            .outline()
            .label(if self.clone_in_progress {
                "克隆中…"
            } else {
                "克隆到上方路径"
            })
            .tooltip("将远程仓库 URL 克隆到上方目标目录并自动打开")
            .loading(self.clone_in_progress)
            .on_click(cx.listener(|this, _, window, cx| this.start_clone(window, cx)));

        let mut actions = v_flex()
            .gap_2()
            .p_4()
            .rounded_lg()
            .border_1()
            .border_color(border)
            .bg(muted.opacity(0.2))
            .child(widgets::section_title(
                crate::i18n::tr(
                    lang,
                    "打开本地仓库 / 初始化 / 克隆",
                    "Open / Init / Clone Repository",
                ),
                fg,
            ))
            .child(
                h_flex()
                    .w_full()
                    .gap_2()
                    .items_center()
                    .child(Input::new(&self.manager_path).flex_1())
                    .child(browse)
                    .child(open_btn)
                    .child(init_btn),
            )
            .child(
                h_flex()
                    .w_full()
                    .gap_2()
                    .items_center()
                    .child(Input::new(&self.clone_url).flex_1())
                    .child(clone_btn),
            );

        if self.clone_in_progress {
            let cancel = Button::new("manager-clone-cancel")
                .outline()
                .label(crate::i18n::tr(lang, "取消克隆", "Cancel Clone"))
                .tooltip(crate::i18n::tr(
                    lang,
                    "中止当前正在执行的 git clone 进程",
                    "Abort the running git clone operation",
                ))
                .on_click(cx.listener(|this, _, _window, cx| this.cancel_clone(cx)));
            actions = actions.child(
                h_flex()
                    .w_full()
                    .gap_2()
                    .items_center()
                    .child(
                        div().flex_1().text_sm().text_color(primary).child(
                            self.clone_progress
                                .clone()
                                .unwrap_or_else(|| "正在启动 git clone…".to_string()),
                        ),
                    )
                    .child(cancel),
            );
        } else if let Some(progress) = &self.clone_progress {
            actions = actions.child(div().text_sm().text_color(primary).child(progress.clone()));
        }
        if let Some(err) = &self.manager_error {
            actions = actions.child(widgets::error_line(err.clone(), danger));
        }
        if let Some(notice) = &self.manager_notice {
            actions = actions.child(div().text_sm().text_color(success).child(notice.clone()));
        }
        col = col.child(actions);

        // ---- Recent repositories card ----
        let query = self.manager_search.read(cx).value().to_string();
        let entries = AppState::get(cx).recent.search(&query, self.manager_sort);
        let total = AppState::get(cx).recent.state().recent_repos.len();

        let sort_recent = if self.manager_sort == RecentSortOrder::LastOpenedDesc {
            Button::new("manager-sort-recent")
                .primary()
                .compact()
                .label("按最近打开")
        } else {
            Button::new("manager-sort-recent")
                .ghost()
                .compact()
                .label("按最近打开")
        }
        .tooltip("按最近打开时间倒序排列最近仓库");
        let sort_name = if self.manager_sort == RecentSortOrder::NameAsc {
            Button::new("manager-sort-name")
                .primary()
                .compact()
                .label("按名称")
        } else {
            Button::new("manager-sort-name")
                .ghost()
                .compact()
                .label("按名称")
        }
        .tooltip("按仓库名称字母顺序排列最近仓库");
        let prune_btn = Button::new("manager-prune")
            .ghost()
            .compact()
            .label("清理失效路径")
            .tooltip("移除磁盘上已不存在的最近仓库记录")
            .on_click(cx.listener(|this, _, _window, cx| {
                let removed = {
                    let state = cx.global_mut::<AppState>();
                    let removed = state.recent.prune_missing();
                    let _ = state.recent.save();
                    removed
                };
                this.manager_notice = Some(if removed.is_empty() {
                    "没有发现失效的仓库路径".to_string()
                } else {
                    format!("已清理 {} 个失效路径", removed.len())
                });
                cx.notify();
            }));

        let mut recent_card = v_flex()
            .gap_2()
            .p_4()
            .rounded_lg()
            .border_1()
            .border_color(border)
            .child(
                h_flex()
                    .w_full()
                    .gap_2()
                    .items_center()
                    .child(widgets::section_title(
                        format!(
                            "{} ({total})",
                            crate::i18n::tr(lang, "最近仓库", "Recent Repositories")
                        ),
                        fg,
                    ))
                    .child(div().w(px(240.)).child(Input::new(&self.manager_search)))
                    .child(sort_recent.on_click(cx.listener(|this, _, _window, cx| {
                        this.manager_sort = RecentSortOrder::LastOpenedDesc;
                        cx.notify();
                    })))
                    .child(sort_name.on_click(cx.listener(|this, _, _window, cx| {
                        this.manager_sort = RecentSortOrder::NameAsc;
                        cx.notify();
                    })))
                    .child(div().flex_1())
                    .child(prune_btn),
            );

        if entries.is_empty() {
            let hint = if total == 0 {
                "还没有最近打开的仓库。使用上方的“打开仓库”“初始化仓库”或“克隆”开始。"
            } else {
                "没有匹配搜索条件的仓库。"
            };
            recent_card = recent_card.child(widgets::empty_hint(hint, muted_fg));
        }
        for entry in entries {
            let path = entry.path.clone();
            let display_name = entry.display_name();
            let is_pinned = entry.pinned;
            let pin_label = if is_pinned { "取消固定" } else { "固定" };
            let star = if is_pinned { "★" } else { "☆" };
            let open_path = path.clone();
            let pin_path = path.clone();
            let row = h_flex()
                .id(ElementId::from(format!("recent-row:{}", path.display())))
                .w_full()
                .px_3()
                .py_2()
                .rounded_md()
                .gap_2()
                .items_center()
                .hover(|style| style.bg(muted.opacity(0.5)))
                .child(
                    div()
                        .text_sm()
                        .text_color(if is_pinned { primary } else { muted_fg })
                        .child(star),
                )
                .child(
                    v_flex()
                        .flex_1()
                        .min_w_0()
                        .gap_0()
                        .child(
                            div()
                                .text_sm()
                                .font_weight(FontWeight::MEDIUM)
                                .truncate()
                                .child(display_name),
                        )
                        .child(
                            div()
                                .text_xs()
                                .text_color(muted_fg)
                                .truncate()
                                .child(path.display().to_string()),
                        ),
                )
                .child(
                    Button::new(format!("recent-open:{}", path.display()))
                        .primary()
                        .compact()
                        .label(crate::i18n::tr(lang, "打开", "Open"))
                        .tooltip(crate::i18n::tr(
                            lang,
                            "在新标签页中打开该仓库",
                            "Open this repository in a new tab",
                        ))
                        .on_click(cx.listener(move |this, _, window, cx| {
                            this.open_repo_tab(open_path.clone(), window, cx);
                        })),
                )
                .child(
                    Button::new(format!("recent-pin:{}", path.display()))
                        .ghost()
                        .compact()
                        .label(pin_label)
                        .tooltip(crate::i18n::tr(
                            lang,
                            "固定或取消固定该仓库（固定后优先保留文件监听）",
                            "Pin or unpin this repository for priority file watching",
                        ))
                        .on_click(cx.listener(move |this, _, _window, cx| {
                            let pinned_now = {
                                let state = cx.global_mut::<AppState>();
                                let toggled = state.recent.toggle_pin(&pin_path).unwrap_or(false);
                                let _ = state.recent.save();
                                toggled
                            };
                            this.manager_notice = Some(format!(
                                "{} {}",
                                if pinned_now {
                                    "已固定"
                                } else {
                                    "已取消固定"
                                },
                                pin_path.display()
                            ));
                            cx.notify();
                        })),
                );
            recent_card = recent_card.child(row);
        }
        col = col.child(recent_card);

        div()
            .size_full()
            .min_h_0()
            .overflow_y_scrollbar()
            .id(ElementId::from(format!(
                "repo-manager-scroll:{}",
                self.is_primary
            )))
            .child(col)
            .into_any_element()
    }

    fn pick_directory(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let receiver = cx.prompt_for_paths(PathPromptOptions {
            files: false,
            directories: true,
            multiple: false,
            prompt: Some("选择 Git 仓库目录".into()),
        });
        cx.spawn_in(window, async move |this, cx| {
            if let Ok(Ok(Some(paths))) = receiver.await
                && let Some(path) = paths.into_iter().next()
            {
                let _ = this.update_in(cx, |this, window, cx| {
                    let text = path.display().to_string();
                    this.manager_path.update(cx, |state, cx| {
                        state.set_value(text.as_str(), window, cx);
                    });
                    this.manager_error = None;
                    cx.notify();
                });
            }
        })
        .detach();
    }

    fn open_from_path_input(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let raw = self.manager_path.read(cx).value().trim().to_string();
        if raw.is_empty() {
            self.manager_error = Some("请输入本地仓库路径。".to_string());
            cx.notify();
            return;
        }
        self.open_repo_tab(PathBuf::from(raw), window, cx);
    }

    fn init_from_path_input(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let raw = self.manager_path.read(cx).value().trim().to_string();
        if raw.is_empty() {
            self.manager_error = Some("请输入要初始化的目标目录。".to_string());
            cx.notify();
            return;
        }
        let dir = PathBuf::from(raw);
        let runner = AppState::runner(cx);
        self.manager_error = None;
        self.manager_notice = Some(format!("正在初始化 {} …", dir.display()));
        cx.spawn_in(window, async move |this, cx| {
            let dir_bg = dir.clone();
            let result = cx
                .background_executor()
                .spawn(async move {
                    ops::init_repo(&runner, &dir_bg)
                        .map(|_| ())
                        .map_err(|err| err.to_string())
                })
                .await;
            let _ = this.update_in(cx, |this, window, cx| {
                match result {
                    Ok(()) => {
                        this.manager_notice = Some(format!("已初始化仓库：{}", dir.display()));
                        this.open_repo_tab(dir.clone(), window, cx);
                    }
                    Err(err) => {
                        this.manager_notice = None;
                        this.manager_error = Some(format!("初始化仓库失败：{err}"));
                    }
                }
                cx.notify();
            });
        })
        .detach();
    }

    fn start_clone(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.clone_in_progress {
            return;
        }
        let url = self.clone_url.read(cx).value().trim().to_string();
        let target_raw = self.manager_path.read(cx).value().trim().to_string();
        if url.is_empty() {
            self.manager_error = Some("请输入远程仓库 URL。".to_string());
            cx.notify();
            return;
        }
        if target_raw.is_empty() {
            self.manager_error = Some("请在上方输入 Clone 的目标目录路径。".to_string());
            cx.notify();
            return;
        }
        let target = PathBuf::from(target_raw);
        let token = CancellationToken::new();
        self.clone_token = Some(token.clone());
        self.clone_in_progress = true;
        self.clone_progress = Some("正在启动 git clone…".to_string());
        self.manager_error = None;
        self.manager_notice = None;

        let runner = AppState::runner(cx);
        let (progress_tx, progress_rx) = std::sync::mpsc::channel::<String>();
        let progress_tx = std::sync::Arc::new(std::sync::Mutex::new(progress_tx));

        // Foreground poller drains `--progress` lines sent from the stderr
        // reader thread; it exits once the background clone drops its sender.
        cx.spawn(async move |this, cx| {
            loop {
                loop {
                    match progress_rx.try_recv() {
                        Ok(text) => {
                            let keep_going = this
                                .update(cx, |this, cx| {
                                    if !this.clone_in_progress {
                                        return false;
                                    }
                                    this.clone_progress = Some(text.clone());
                                    cx.notify();
                                    true
                                })
                                .unwrap_or(false);
                            if !keep_going {
                                return;
                            }
                        }
                        Err(std::sync::mpsc::TryRecvError::Empty) => break,
                        Err(std::sync::mpsc::TryRecvError::Disconnected) => return,
                    }
                }
                cx.background_executor()
                    .timer(std::time::Duration::from_millis(40))
                    .await;
                if this.upgrade().is_none() {
                    return;
                }
            }
        })
        .detach();

        cx.spawn_in(window, async move |this, cx| {
            let target_bg = target.clone();
            let result = cx
                .background_executor()
                .spawn(async move {
                    let tx = std::sync::Arc::clone(&progress_tx);
                    let on_progress = move |update: GitProgress| {
                        let text = format_progress(&update);
                        if let Ok(sender) = tx.lock() {
                            let _ = sender.send(text);
                        }
                    };
                    ops::clone_repo(&runner, &url, &target_bg, Some(&token), on_progress)
                        .map(|_| ())
                        .map_err(|err| err.to_string())
                })
                .await;
            let _ = this.update_in(cx, |this, window, cx| {
                this.clone_in_progress = false;
                this.clone_token = None;
                this.clone_progress = None;
                match result {
                    Ok(()) => {
                        this.manager_notice = Some(format!("克隆完成：{}", target.display()));
                        this.open_repo_tab(target.clone(), window, cx);
                    }
                    Err(err) => {
                        this.manager_error = Some(format!("克隆失败：{err}"));
                    }
                }
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    fn cancel_clone(&mut self, cx: &mut Context<Self>) {
        if let Some(token) = &self.clone_token {
            token.cancel();
            self.clone_progress = Some("正在取消克隆…".to_string());
            cx.notify();
        }
    }
}
