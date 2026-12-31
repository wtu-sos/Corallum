//! Workspace Health Overview Dashboard tab and bounded-concurrency batch
//! Fetch All / Pull All with per-repository report and Retry Failed.

use corallum_workspace::{
    BatchReport, BatchTarget, DEFAULT_BATCH_CONCURRENCY, RepoEntry, batch_fetch_all, batch_pull_all,
};
use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::scroll::ScrollableElement as _;
use gpui_kit::component::{ActiveTheme as _, h_flex, v_flex};
use gpui_kit::prelude::*;
use gpui_kit::*;

use super::MainShell;
use crate::app_state::AppState;
use crate::widgets;

impl MainShell {
    pub(super) fn run_batch_remote(&mut self, is_pull: bool, cx: &mut Context<Self>) {
        if self.batch_running {
            return;
        }
        let targets = self.workspace_batch_targets(cx);
        if targets.is_empty() {
            return;
        }
        self.start_batch_for(targets, is_pull, cx);
    }

    pub(super) fn retry_failed_batch(&mut self, cx: &mut Context<Self>) {
        let Some(report) = &self.batch_report else {
            return;
        };
        let failed = report.failed_targets();
        if failed.is_empty() {
            return;
        }
        self.start_batch_for(failed, self.batch_last_was_pull, cx);
    }

    fn start_batch_for(
        &mut self,
        targets: Vec<BatchTarget>,
        is_pull: bool,
        cx: &mut Context<Self>,
    ) {
        self.batch_running = true;
        self.batch_last_was_pull = is_pull;
        let runner = AppState::runner(cx);
        let ff_only = self.batch_ff_only;
        let pull_autostash = AppState::get(cx).config.config().pull_autostash;
        cx.spawn(async move |this, cx| {
            let report: BatchReport = cx
                .background_executor()
                .spawn(async move {
                    if is_pull {
                        batch_pull_all(
                            runner,
                            &targets,
                            ff_only,
                            pull_autostash,
                            DEFAULT_BATCH_CONCURRENCY,
                            None,
                            None,
                        )
                    } else {
                        batch_fetch_all(runner, &targets, DEFAULT_BATCH_CONCURRENCY, None, None)
                    }
                })
                .await;
            let _ = this.update(cx, |shell, cx| {
                shell.batch_running = false;
                shell.batch_report = Some(report);
                if let Some(poller) = &shell.poller {
                    poller.trigger_now();
                }
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    pub(super) fn workspace_batch_targets(&self, cx: &App) -> Vec<BatchTarget> {
        let state = AppState::get(cx);
        if let Some(ws) = state
            .active_workspace_id
            .and_then(|id| state.workspaces.get(id))
        {
            ws.repos
                .iter()
                .filter(|r| r.path.is_dir())
                .map(|r| BatchTarget {
                    repo_path: r.path.clone(),
                    display_name: r.display_name(),
                })
                .collect()
        } else {
            state
                .recent
                .state()
                .recent_repos
                .iter()
                .filter(|r| r.path.is_dir())
                .map(|r| BatchTarget {
                    repo_path: r.path.clone(),
                    display_name: r.display_name(),
                })
                .collect()
        }
    }

    pub(super) fn render_dashboard(&mut self, cx: &mut Context<Self>) -> AnyElement {
        let lang = AppState::language(cx);
        let theme = cx.theme();
        let border = theme.border;
        let muted = theme.muted;
        let muted_fg = theme.muted_foreground;
        let primary = theme.primary;
        let primary_fg = theme.primary_foreground;
        let success = theme.success;
        let warning = theme.warning;
        let danger = theme.danger;

        let platform = AppState::platform(cx);
        let (title, entries, badges) = {
            let state = AppState::get(cx);
            let (title, entries): (String, Vec<RepoEntry>) = if let Some(ws) = state
                .active_workspace_id
                .and_then(|id| state.workspaces.get(id))
            {
                (
                    format!(
                        "{} · {}",
                        crate::i18n::tr(lang, "工作区仪表盘", "Workspace Dashboard"),
                        ws.name
                    ),
                    ws.repos.clone(),
                )
            } else {
                let recents = state
                    .recent
                    .state()
                    .recent_repos
                    .iter()
                    .map(|r| RepoEntry {
                        path: r.path.clone(),
                        alias: r.alias.clone(),
                        pinned: r.pinned,
                        group_id: None,
                        remote_url_hint: None,
                        last_opened: r.last_opened,
                    })
                    .collect();
                (
                    crate::i18n::tr(
                        lang,
                        "工作区仪表盘 · 最近仓库",
                        "Workspace Dashboard · Recent",
                    )
                    .to_string(),
                    recents,
                )
            };
            (title, entries, state.badge_cache.clone())
        };

        let mut header = h_flex()
            .w_full()
            .px_4()
            .py_3()
            .gap_2()
            .items_center()
            .border_b_1()
            .border_color(border)
            .child(div().text_lg().font_weight(FontWeight::BOLD).child(title))
            .child(div().flex_1())
            .child(
                Button::new("dash-ff-toggle")
                    .outline()
                    .compact()
                    .label(if self.batch_ff_only {
                        "Pull: --ff-only"
                    } else {
                        crate::i18n::tr(lang, "Pull: 默认", "Pull: Default")
                    })
                    .tooltip(crate::i18n::tr(
                        lang,
                        "切换批量 Pull 是否仅允许快进合并（--ff-only）",
                        "Toggle --ff-only mode for batch Pull",
                    ))
                    .on_click(cx.listener(|this, _, _window, cx| {
                        this.batch_ff_only = !this.batch_ff_only;
                        cx.notify();
                    })),
            )
            .child(
                Button::new("dash-fetch-all")
                    .primary()
                    .compact()
                    .loading(self.batch_running)
                    .label(crate::i18n::tr(lang, "全部 Fetch", "Fetch All"))
                    .tooltip(crate::i18n::tr(
                        lang,
                        "并行对当前工作区中的所有仓库执行 git fetch",
                        "Run git fetch across all workspace repositories in parallel",
                    ))
                    .on_click(cx.listener(|this, _, _window, cx| this.run_batch_remote(false, cx))),
            )
            .child(
                Button::new("dash-pull-all")
                    .outline()
                    .compact()
                    .loading(self.batch_running)
                    .label(crate::i18n::tr(lang, "全部 Pull", "Pull All"))
                    .tooltip(crate::i18n::tr(
                        lang,
                        "并行对当前工作区中的所有仓库执行 git pull",
                        "Run git pull across all workspace repositories in parallel",
                    ))
                    .on_click(cx.listener(|this, _, _window, cx| this.run_batch_remote(true, cx))),
            );

        if let Some(report) = &self.batch_report
            && report.failed_count() > 0
        {
            header = header.child(
                Button::new("dash-retry-failed")
                    .outline()
                    .compact()
                    .label(format!(
                        "{} ({})",
                        crate::i18n::tr(lang, "重试失败", "Retry Failed"),
                        report.failed_count()
                    ))
                    .tooltip(crate::i18n::tr(
                        lang,
                        "仅重新执行上次批量操作失败的仓库",
                        "Re-run only repositories that failed in the last batch",
                    ))
                    .on_click(cx.listener(|this, _, _window, cx| this.retry_failed_batch(cx))),
            );
        }

        let mut col = v_flex().w_full().gap_2().p_4();
        if let Some(report) = &self.batch_report {
            let mut box_el = v_flex()
                .w_full()
                .p_3()
                .gap_1()
                .rounded_md()
                .border_1()
                .border_color(border)
                .bg(muted.opacity(0.2))
                .child(widgets::section_title(
                    format!(
                        "{} {} · {} {}",
                        crate::i18n::tr(lang, "批量操作报告：成功", "Batch report: ok"),
                        report.succeeded_count(),
                        crate::i18n::tr(lang, "失败", "failed"),
                        report.failed_count()
                    ),
                    muted_fg,
                ));
            for r in &report.results {
                box_el = box_el.child(
                    h_flex()
                        .gap_2()
                        .items_center()
                        .child(widgets::chip(
                            if r.ok { "OK" } else { "FAIL" },
                            if r.ok { success } else { danger },
                            primary_fg,
                        ))
                        .child(
                            div()
                                .text_xs()
                                .font_weight(FontWeight::SEMIBOLD)
                                .child(r.display_name.clone()),
                        )
                        .child(
                            div()
                                .text_xs()
                                .text_color(muted_fg)
                                .child(format!("{} ms", r.duration_ms)),
                        )
                        .when_some(r.error.clone(), |row, err| {
                            row.child(
                                div()
                                    .flex_1()
                                    .truncate()
                                    .text_xs()
                                    .text_color(danger)
                                    .child(err),
                            )
                        }),
                );
            }
            col = col.child(box_el);
        }

        for entry in entries {
            let key = platform.repo_path_key(&entry.path);
            let badge = badges.get(&key);
            let open_path = entry.path.clone();
            let missing = !entry.path.is_dir();

            let mut row = h_flex()
                .id(ElementId::from(format!(
                    "dash-repo:{}",
                    entry.path.display()
                )))
                .w_full()
                .px_3()
                .py_2()
                .gap_2()
                .rounded_md()
                .border_1()
                .border_color(border)
                .bg(muted.opacity(0.18))
                .items_center()
                .cursor_pointer()
                .on_click(cx.listener(move |this, _, window, cx| {
                    if open_path.is_dir() {
                        this.open_repo_tab(open_path.clone(), window, cx);
                    }
                }))
                .child(
                    div()
                        .w(px(160.))
                        .truncate()
                        .text_sm()
                        .font_weight(FontWeight::SEMIBOLD)
                        .child(entry.display_name()),
                );

            if missing {
                row = row.child(widgets::chip(
                    crate::i18n::tr(lang, "目录缺失", "Missing"),
                    danger,
                    primary_fg,
                ));
            } else if let Some(b) = badge {
                if let Some(branch) = &b.branch {
                    row = row.child(widgets::chip(branch.clone(), muted, muted_fg));
                }
                if b.dirty_count + b.staged_count > 0 {
                    row = row.child(widgets::chip(
                        format!(
                            "● {} {}",
                            b.dirty_count + b.staged_count,
                            crate::i18n::tr(lang, "变更", "changes")
                        ),
                        warning.opacity(0.25),
                        warning,
                    ));
                }
                if b.ahead > 0 {
                    row = row.child(widgets::chip(
                        format!("⇡{}", b.ahead),
                        primary.opacity(0.22),
                        primary,
                    ));
                }
                if b.behind > 0 {
                    row = row.child(widgets::chip(
                        format!("⇣{} {}", b.behind, crate::i18n::tr(lang, "落后", "behind")),
                        warning.opacity(0.28),
                        warning,
                    ));
                }
                if b.has_conflicts {
                    row = row.child(widgets::chip(
                        crate::i18n::tr(lang, "冲突警告", "Conflicts"),
                        danger,
                        primary_fg,
                    ));
                } else if let Some(op) = b.in_progress {
                    row = row.child(widgets::chip(op.badge_label(), danger, primary_fg));
                }
                if b.stash_count >= 3 {
                    row = row.child(widgets::chip(
                        format!(
                            "{} {}",
                            b.stash_count,
                            crate::i18n::tr(lang, "Stash 堆积", "stashes")
                        ),
                        warning.opacity(0.22),
                        warning,
                    ));
                }
            } else {
                row = row.child(div().text_xs().text_color(muted_fg).child(crate::i18n::tr(
                    lang,
                    "等待探测…",
                    "Pending…",
                )));
            }

            row = row.child(
                div()
                    .flex_1()
                    .min_w_0()
                    .truncate()
                    .text_xs()
                    .text_color(muted_fg)
                    .child(entry.path.display().to_string()),
            );
            col = col.child(row);
        }

        v_flex()
            .size_full()
            .min_h_0()
            .child(header)
            .child(
                div()
                    .flex_1()
                    .min_h_0()
                    .overflow_y_scrollbar()
                    .id("dashboard-scroll")
                    .child(col),
            )
            .into_any_element()
    }
}
