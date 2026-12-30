//! Cross-repository parallel streaming code search (`rg` / `git grep`) and
//! commit message search view with configurable per-repository match limits.

use std::sync::mpsc;
use std::time::Duration;

use corallum_workspace::{
    DEFAULT_PER_REPO_MATCH_CAP, DEFAULT_SEARCH_CONCURRENCY, RepoCommitMatches, RepoGrepMatches,
    cross_repo_commit_search_streaming, cross_repo_grep_streaming, grep_backend_name,
};
use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::input::Input;
use gpui_kit::component::scroll::ScrollableElement as _;
use gpui_kit::component::{ActiveTheme as _, h_flex, v_flex};
use gpui_kit::prelude::*;
use gpui_kit::*;

use super::MainShell;
use crate::app_state::AppState;
use crate::widgets;

enum StreamItem {
    Grep(RepoGrepMatches),
    Commit(RepoCommitMatches),
}

fn parse_and_clamp_cap(raw: &str) -> usize {
    raw.trim()
        .parse::<usize>()
        .map(|n| n.clamp(10, 5000))
        .unwrap_or(DEFAULT_PER_REPO_MATCH_CAP)
}

impl MainShell {
    pub(super) fn run_cross_repo_search(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let query = self.cross_search_input.read(cx).value().trim().to_string();
        if query.is_empty() {
            return;
        }
        let targets = self.workspace_batch_targets(cx);
        if targets.is_empty() {
            return;
        }
        if let Some(prev) = self.cross_search_token.take() {
            prev.cancel();
        }
        self.cross_search_seq = self.cross_search_seq.wrapping_add(1);
        let seq = self.cross_search_seq;
        let token = corallum_core::cli::CancellationToken::new();
        self.cross_search_token = Some(token.clone());
        self.cross_search_loading = true;
        self.cross_grep_results.clear();
        self.cross_commit_results.clear();

        let mode_commits = self.cross_search_commits_mode;
        let raw_cap = self.cross_search_cap_input.read(cx).value().to_string();
        let per_repo_cap = parse_and_clamp_cap(&raw_cap);
        let cap_text = per_repo_cap.to_string();
        if raw_cap.trim() != cap_text {
            self.cross_search_cap_input
                .update(cx, |s, cx| s.set_value(&cap_text, window, cx));
        }
        {
            let state = cx.global_mut::<AppState>();
            if state.config.config().cross_search_per_repo_cap != per_repo_cap {
                state.config.config_mut().cross_search_per_repo_cap = per_repo_cap;
                let _ = state.config.save();
            }
        }
        let runner = AppState::runner(cx);

        let (tx, rx) = mpsc::channel::<StreamItem>();
        std::thread::spawn(move || {
            if mode_commits {
                cross_repo_commit_search_streaming(
                    runner,
                    &targets,
                    &query,
                    DEFAULT_SEARCH_CONCURRENCY,
                    per_repo_cap,
                    Some(token),
                    move |group| {
                        let _ = tx.send(StreamItem::Commit(group));
                    },
                );
            } else {
                cross_repo_grep_streaming(
                    runner,
                    &targets,
                    &query,
                    DEFAULT_SEARCH_CONCURRENCY,
                    per_repo_cap,
                    Some(token),
                    move |group| {
                        let _ = tx.send(StreamItem::Grep(group));
                    },
                );
            }
            // Dropping `tx` signals completion to the UI drainer loop.
        });

        cx.spawn(async move |this, cx| {
            let mut disconnected = false;
            while !disconnected {
                let mut batch = Vec::new();
                loop {
                    match rx.try_recv() {
                        Ok(item) => batch.push(item),
                        Err(mpsc::TryRecvError::Empty) => break,
                        Err(mpsc::TryRecvError::Disconnected) => {
                            disconnected = true;
                            break;
                        }
                    }
                }
                if !batch.is_empty() || disconnected {
                    let keep_going = this
                        .update(cx, |shell, cx| {
                            if shell.cross_search_seq != seq {
                                return false;
                            }
                            for item in batch {
                                match item {
                                    StreamItem::Grep(group) => {
                                        shell.cross_grep_results.push(group);
                                        shell
                                            .cross_grep_results
                                            .sort_by_key(|r| r.display_name.to_lowercase());
                                    }
                                    StreamItem::Commit(group) => {
                                        shell.cross_commit_results.push(group);
                                        shell
                                            .cross_commit_results
                                            .sort_by_key(|r| r.display_name.to_lowercase());
                                    }
                                }
                            }
                            if disconnected {
                                shell.cross_search_token = None;
                                shell.cross_search_loading = false;
                            }
                            cx.notify();
                            true
                        })
                        .unwrap_or(false);
                    if !keep_going {
                        break;
                    }
                }
                if !disconnected {
                    cx.background_executor()
                        .timer(Duration::from_millis(40))
                        .await;
                }
            }
        })
        .detach();
        cx.notify();
    }

    pub(super) fn render_cross_search_view(&mut self, cx: &mut Context<Self>) -> AnyElement {
        let lang = AppState::language(cx);
        let theme = cx.theme();
        let border = theme.border;
        let muted = theme.muted;
        let muted_fg = theme.muted_foreground;
        let primary = theme.primary;
        let warning = theme.warning;
        let mono = theme.mono_font_family.clone();
        let backend = grep_backend_name();

        let bar = h_flex()
            .w_full()
            .px_4()
            .py_3()
            .gap_2()
            .items_center()
            .border_b_1()
            .border_color(border)
            .child(div().flex_1().child(Input::new(&self.cross_search_input)))
            .when(!self.cross_search_commits_mode, |row| {
                row.child(widgets::outline_chip(backend, border, muted_fg))
            })
            .child(
                h_flex()
                    .gap_1()
                    .items_center()
                    .child(
                        div()
                            .text_xs()
                            .text_color(muted_fg)
                            .child(crate::i18n::tr(lang, "每仓上限", "Per-repo cap")),
                    )
                    .child(
                        div()
                            .w(px(72.))
                            .child(Input::new(&self.cross_search_cap_input)),
                    ),
            )
            .child(
                Button::new("xs-mode-toggle")
                    .outline()
                    .compact()
                    .label(if self.cross_search_commits_mode {
                        crate::i18n::tr(lang, "模式：提交信息", "Mode: Commits")
                    } else {
                        crate::i18n::tr(lang, "模式：代码", "Mode: Code")
                    })
                    .tooltip(crate::i18n::tr(
                        lang,
                        "在跨仓库代码搜索（优先 rg / 回退 git grep）与提交信息搜索之间切换",
                        "Toggle between cross-repo code search (rg / git grep) and commit message search",
                    ))
                    .on_click(cx.listener(|this, _, _window, cx| {
                        this.cross_search_commits_mode = !this.cross_search_commits_mode;
                        cx.notify();
                    })),
            )
            .child(
                Button::new("xs-run")
                    .primary()
                    .compact()
                    .loading(self.cross_search_loading)
                    .label(crate::i18n::tr(lang, "跨仓库搜索", "Search All"))
                    .tooltip(crate::i18n::tr(
                        lang,
                        "在当前工作区的所有仓库中并行流式检索",
                        "Stream search results across all workspace repositories in parallel",
                    ))
                    .on_click(cx.listener(|this, _, window, cx| {
                        this.run_cross_repo_search(window, cx)
                    })),
            );

        let mut list = v_flex().w_full().gap_3().p_4();
        if self.cross_search_loading {
            list = list.child(div().text_xs().text_color(muted_fg).child(crate::i18n::tr(
                lang,
                "正在并行检索全部工作区仓库（已完成仓库会实时显示）…",
                "Searching all workspace repositories in parallel (streaming results)…",
            )));
        }
        if self.cross_search_commits_mode {
            if !self.cross_search_loading && self.cross_commit_results.is_empty() {
                list = list.child(widgets::empty_hint(
                    crate::i18n::tr(lang, "无匹配的跨仓库提交。", "No matching commits found."),
                    muted_fg,
                ));
            }
            for group in &self.cross_commit_results {
                let mut g = v_flex()
                    .gap_1()
                    .p_2()
                    .rounded_none()
                    .border_1()
                    .border_color(border)
                    .child(widgets::section_title(
                        format!("{} ({})", group.display_name, group.commits.len()),
                        primary,
                    ));
                for c in &group.commits {
                    let path = group.repo_path.clone();
                    let oid = c.id.clone();
                    g = g.child(
                        h_flex()
                            .id(ElementId::from(format!(
                                "xs-c:{}:{}",
                                group.display_name, c.id
                            )))
                            .px_2()
                            .py_1()
                            .gap_2()
                            .rounded_none()
                            .bg(muted.opacity(0.22))
                            .cursor_pointer()
                            .on_click(cx.listener(move |this, _, window, cx| {
                                this.open_repo_tab(path.clone(), window, cx);
                                if let Some(tab) = this.active_tab.and_then(|i| this.tabs.get(i)) {
                                    tab.view
                                        .update(cx, |v, cx| v.select_commit(oid.clone(), cx));
                                }
                            }))
                            .child(
                                div()
                                    .font_family(mono.clone())
                                    .text_xs()
                                    .text_color(primary)
                                    .child(c.short_id.clone()),
                            )
                            .child(div().flex_1().truncate().text_sm().child(c.summary.clone())),
                    );
                }
                list = list.child(g);
            }
        } else {
            if !self.cross_search_loading && self.cross_grep_results.is_empty() {
                list = list.child(widgets::empty_hint(
                    crate::i18n::tr(
                        lang,
                        "输入关键字后点击“跨仓库搜索”。",
                        "Enter a query and click \"Search All\".",
                    ),
                    muted_fg,
                ));
            }
            for group in &self.cross_grep_results {
                let mut g_header =
                    h_flex()
                        .w_full()
                        .gap_2()
                        .items_center()
                        .child(widgets::section_title(
                            format!("{} ({})", group.display_name, group.matches.len()),
                            primary,
                        ));
                if group.truncated {
                    g_header = g_header.child(widgets::chip(
                        crate::i18n::tr(lang, "已截断", "Truncated"),
                        warning.opacity(0.22),
                        warning,
                    ));
                }
                let mut g = v_flex()
                    .gap_1()
                    .p_2()
                    .rounded_none()
                    .border_1()
                    .border_color(border)
                    .child(g_header);
                for (i, m) in group.matches.iter().enumerate() {
                    let path = group.repo_path.clone();
                    g = g.child(
                        h_flex()
                            .id(ElementId::from(format!("xs-g:{}:{i}", group.display_name)))
                            .px_2()
                            .py_1()
                            .gap_2()
                            .rounded_none()
                            .bg(muted.opacity(0.2))
                            .cursor_pointer()
                            .on_click(cx.listener(move |this, _, window, cx| {
                                this.open_repo_tab(path.clone(), window, cx);
                            }))
                            .child(
                                div()
                                    .font_family(mono.clone())
                                    .text_xs()
                                    .text_color(muted_fg)
                                    .child(format!("{}:{}", m.file_path, m.line_number)),
                            )
                            .child(
                                div()
                                    .flex_1()
                                    .min_w_0()
                                    .truncate()
                                    .font_family(mono.clone())
                                    .text_xs()
                                    .child(m.line_text.clone()),
                            ),
                    );
                }
                list = list.child(g);
            }
        }

        v_flex()
            .size_full()
            .min_h_0()
            .child(bar)
            .child(
                div()
                    .flex_1()
                    .min_h_0()
                    .overflow_y_scrollbar()
                    .id("cross-search-scroll")
                    .child(list),
            )
            .into_any_element()
    }
}
