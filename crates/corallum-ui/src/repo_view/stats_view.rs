//! Repository Statistics view backed directly by `GixRepo`.

use gpui_kit::component::button::Button;
use gpui_kit::component::scroll::ScrollableElement as _;
use gpui_kit::component::{ActiveTheme as _, h_flex, v_flex};
use gpui_kit::prelude::*;
use gpui_kit::*;

use corallum_core::stats::{DEFAULT_STATS_MAX_COMMITS, compute_repo_stats};

use super::RepoView;
use crate::app_state::AppState;
use crate::widgets;

impl RepoView {
    /// Compute repository statistics off the UI thread.
    pub fn load_stats(&mut self, cx: &mut Context<Self>) {
        self.stats_loading = true;
        let gix_cache = AppState::gix_cache(cx);
        let (key, root) = {
            let repo = self.repo.read(cx);
            (repo.repo_key.clone(), repo.root.clone())
        };
        cx.spawn(async move |this, cx| {
            let result = cx
                .background_executor()
                .spawn(async move {
                    let gix = gix_cache
                        .get_or_open(&key, &root)
                        .map_err(|err| err.to_string())?;
                    compute_repo_stats(&gix, DEFAULT_STATS_MAX_COMMITS)
                        .map_err(|err| err.to_string())
                })
                .await;
            let _ = this.update(cx, |this, cx| {
                this.stats_loading = false;
                match result {
                    Ok(stats) => this.repo_stats = Some(stats),
                    Err(err) => this.notice = Some((format!("统计计算失败：{err}"), true)),
                }
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    pub(super) fn render_stats_view(&mut self, cx: &mut Context<Self>) -> AnyElement {
        let lang = AppState::language(cx);
        let theme = cx.theme();
        let muted = theme.muted;
        let muted_fg = theme.muted_foreground;
        let primary = theme.primary;
        let success = theme.success;

        let header = h_flex()
            .w_full()
            .px_3()
            .py_2()
            .gap_2()
            .items_center()
            .child(widgets::section_title(
                crate::i18n::tr(lang, "仓库统计 (Gix 直读)", "Repository Stats (Gix)"),
                theme.foreground,
            ))
            .child(div().flex_1())
            .child(
                Button::new("stats-refresh")
                    .outline()
                    .compact()
                    .label(crate::i18n::tr(lang, "重新统计", "Refresh Stats"))
                    .tooltip(crate::i18n::tr(
                        lang,
                        "重新遍历 HEAD 历史并更新贡献者与提交趋势统计",
                        "Re-scan HEAD history to update contributor and commit stats",
                    ))
                    .on_click(cx.listener(|this, _, _window, cx| this.load_stats(cx))),
            );

        let mut body = v_flex().w_full().gap_4().p_3();
        if self.stats_loading {
            body = body.child(widgets::empty_hint(
                crate::i18n::tr(
                    lang,
                    "正在统计提交历史…",
                    "Computing repository statistics…",
                ),
                muted_fg,
            ));
        } else if let Some(stats) = &self.repo_stats {
            body = body.child(div().text_sm().child(format!(
                "{} {} ({} {})",
                crate::i18n::tr(lang, "已采样提交总数：", "Sampled commits:"),
                stats.total_commits_sampled,
                crate::i18n::tr(lang, "最多", "max"),
                DEFAULT_STATS_MAX_COMMITS
            )));

            // Contributors bar chart
            let max_c = stats
                .contributors
                .iter()
                .map(|c| c.commits)
                .max()
                .unwrap_or(1)
                .max(1) as f32;
            let mut contrib_col = v_flex().gap_1().child(widgets::section_title(
                crate::i18n::tr(lang, "贡献者排行", "Top Contributors"),
                muted_fg,
            ));
            for c in stats.contributors.iter().take(15) {
                let ratio = (c.commits as f32 / max_c).clamp(0.02, 1.0);
                contrib_col = contrib_col.child(
                    h_flex()
                        .w_full()
                        .gap_2()
                        .items_center()
                        .child(div().w(px(140.)).truncate().text_xs().child(c.name.clone()))
                        .child(
                            div()
                                .flex_1()
                                .h(px(14.))
                                .rounded_sm()
                                .bg(muted.opacity(0.3))
                                .child(div().w(relative(ratio)).h_full().rounded_sm().bg(primary)),
                        )
                        .child(
                            div()
                                .w(px(48.))
                                .text_xs()
                                .text_color(muted_fg)
                                .child(c.commits.to_string()),
                        ),
                );
            }
            body = body.child(contrib_col);

            // Monthly trend
            let max_m = stats
                .commits_by_month
                .iter()
                .map(|(_, n)| *n)
                .max()
                .unwrap_or(1)
                .max(1) as f32;
            let mut month_col = v_flex().gap_1().child(widgets::section_title(
                crate::i18n::tr(lang, "按月提交趋势", "Monthly Commits"),
                muted_fg,
            ));
            for (ym, count) in stats.commits_by_month.iter().rev().take(12).rev() {
                let ratio = (*count as f32 / max_m).clamp(0.02, 1.0);
                month_col = month_col.child(
                    h_flex()
                        .w_full()
                        .gap_2()
                        .items_center()
                        .child(
                            div()
                                .w(px(72.))
                                .text_xs()
                                .text_color(muted_fg)
                                .child(ym.clone()),
                        )
                        .child(
                            div()
                                .flex_1()
                                .h(px(12.))
                                .rounded_sm()
                                .bg(muted.opacity(0.3))
                                .child(div().w(relative(ratio)).h_full().rounded_sm().bg(success)),
                        )
                        .child(
                            div()
                                .w(px(40.))
                                .text_xs()
                                .text_color(muted_fg)
                                .child(count.to_string()),
                        ),
                );
            }
            body = body.child(month_col);

            // 24-hour distribution
            let max_h = stats
                .commits_by_hour
                .iter()
                .copied()
                .max()
                .unwrap_or(1)
                .max(1) as f32;
            let mut hours_row = h_flex().w_full().h(px(64.)).gap_1().items_end();
            for (h, count) in stats.commits_by_hour.iter().enumerate() {
                let ratio = (*count as f32 / max_h).clamp(0.04, 1.0);
                hours_row = hours_row.child(
                    v_flex()
                        .flex_1()
                        .h_full()
                        .justify_end()
                        .items_center()
                        .child(
                            div()
                                .w_full()
                                .h(relative(ratio))
                                .rounded_sm()
                                .bg(primary.opacity(0.75)),
                        )
                        .child(
                            div()
                                .text_xs()
                                .text_color(muted_fg)
                                .child(format!("{h:02}")),
                        ),
                );
            }
            body = body.child(
                v_flex()
                    .gap_1()
                    .child(widgets::section_title(
                        crate::i18n::tr(lang, "24 小时活跃分布 (UTC)", "24-Hour Activity (UTC)"),
                        muted_fg,
                    ))
                    .child(hours_row),
            );
        } else {
            body = body.child(widgets::empty_hint(
                crate::i18n::tr(
                    lang,
                    "点击“重新统计”生成仓库报告。",
                    "Click \"Refresh Stats\" to generate the report.",
                ),
                muted_fg,
            ));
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
                    .id(ElementId::from(format!("stats-scroll:{}", self.id)))
                    .child(body),
            )
            .into_any_element()
    }
}
