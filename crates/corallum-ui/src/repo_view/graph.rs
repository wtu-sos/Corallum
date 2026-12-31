//! Virtualized commit graph view with custom-painted lane canvas.
//!
//! Uses `gpui-component`'s `v_virtual_list` so only visible rows are built,
//! and paints lanes, nodes and reference badges for each visible row.

use std::rc::Rc;

use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::input::Input;
use gpui_kit::component::scroll::ScrollableElement as _;
use gpui_kit::component::{ActiveTheme as _, h_flex, v_flex, v_virtual_list};
use gpui_kit::prelude::*;
use gpui_kit::*;

use corallum_core::gix_repo::{RefBadge, RefBadgeKind, WalkScope};
use corallum_core::graph::{EdgeKind, GraphRow};

use super::{CenterMode, RepoView, format_timestamp};
use crate::repo_entity::GRAPH_PREFETCH_THRESHOLD;
use crate::widgets;

/// Height of one commit row in pixels.
const ROW_HEIGHT: f32 = 34.;
/// Default horizontal spacing per lane column in pixels.
const LANE_WIDTH: f32 = 14.;
/// Minimum spacing per lane column when compressing dense histories.
const MIN_LANE_WIDTH: f32 = 6.;
/// Maximum reserved width for the lane graph column before clipping.
const MAX_GRAPH_WIDTH: f32 = 216.;

/// Compute `(lane_step, reserved_width)` for `cols` active lanes.
///
/// Up to `MAX_GRAPH_WIDTH / LANE_WIDTH` (~15) lanes render at full spacing.
/// Denser histories smoothly compress down to `MIN_LANE_WIDTH`, and anything
/// beyond `MAX_GRAPH_WIDTH` is strictly clipped by a `ContentMask` so lanes
/// can never bleed over commit metadata.
fn lane_metrics(cols: usize) -> (f32, f32) {
    let cols = cols.max(2);
    let natural = cols as f32 * LANE_WIDTH;
    if natural <= MAX_GRAPH_WIDTH {
        (LANE_WIDTH, natural)
    } else {
        let step = (MAX_GRAPH_WIDTH / cols as f32).max(MIN_LANE_WIDTH);
        (step, MAX_GRAPH_WIDTH)
    }
}

fn lane_palette() -> [Hsla; 8] {
    [
        hsla(0.015, 0.75, 0.53, 1.0), // Swiss Coral (#E03E2D)
        hsla(0.60, 0.72, 0.44, 1.0),  // Cobalt (#1E4EC2)
        hsla(0.42, 0.70, 0.30, 1.0),  // Deep Emerald (#17824D)
        hsla(0.08, 0.85, 0.42, 1.0),  // Architectural Ochre (#C76810)
        hsla(0.75, 0.48, 0.45, 1.0),  // Plum (#6C3CAA)
        hsla(0.50, 0.65, 0.32, 1.0),  // Teal (#1D877E)
        hsla(0.60, 0.14, 0.42, 1.0),  // Slate Graphite (#5C667A)
        hsla(0.95, 0.62, 0.46, 1.0),  // Crimson Rose (#BE2D59)
    ]
}

impl RepoView {
    pub(super) fn render_graph(&mut self, cx: &mut Context<Self>) -> AnyElement {
        let mut _graph_render_span =
            corallum_core::perf_log::PerfSpan::start_threshold("render", "render_graph", 4.0);
        let theme = cx.theme();
        let border = theme.border;
        let muted = theme.muted;
        let muted_fg = theme.muted_foreground;
        let primary = theme.primary;
        let mono = theme.mono_font_family.clone();

        let show_filter = self.filter_open || self.filter_results.is_some();
        let filter_bar =
            show_filter.then(|| self.render_graph_filter_bar(border, muted, muted_fg, cx));

        // Filtered mode renders a flat list (avoiding sparse orphan-lane explosion).
        if let Some(results) = self.filter_results.clone() {
            let mut list = v_flex().w_full().gap_1().p_2();
            if self.filter_loading {
                list = list.child(widgets::empty_hint("正在搜索提交…", muted_fg));
            } else if results.is_empty() {
                list = list.child(widgets::empty_hint("没有匹配的提交。", muted_fg));
            } else {
                for (idx, commit) in results.into_iter().enumerate() {
                    let oid = commit.id.clone();
                    let oid_ctx = commit.id.clone();
                    let short_ctx = commit.short_id.clone();
                    let sum_ctx = commit.summary.clone();
                    let merge_ctx = commit.parent_ids.len() > 1;
                    let is_sel = self.selected_commit.as_deref() == Some(oid.as_str());
                    list = list.child(
                        h_flex()
                            .id(ElementId::from(format!("filt-c:{}:{idx}", self.id)))
                            .w_full()
                            .h(px(ROW_HEIGHT))
                            .px_3()
                            .gap_2()
                            .rounded_none()
                            .border_b_1()
                            .border_color(border.opacity(0.45))
                            .bg(if is_sel {
                                primary.opacity(0.09)
                            } else {
                                Hsla::transparent_black()
                            })
                            .items_center()
                            .cursor_pointer()
                            .on_click(cx.listener(move |this, _, _window, cx| {
                                this.select_commit(oid.clone(), cx);
                            }))
                            .on_mouse_down(
                                MouseButton::Right,
                                cx.listener(move |this, ev: &MouseDownEvent, _window, cx| {
                                    this.open_commit_context_menu(
                                        oid_ctx.clone(),
                                        short_ctx.clone(),
                                        sum_ctx.clone(),
                                        merge_ctx,
                                        ev.position,
                                        cx,
                                    );
                                }),
                            )
                            .child(
                                div()
                                    .font_family(mono.clone())
                                    .text_xs()
                                    .text_color(primary)
                                    .child(commit.short_id),
                            )
                            .child(
                                div()
                                    .flex_1()
                                    .min_w_0()
                                    .truncate()
                                    .text_sm()
                                    .child(commit.summary),
                            )
                            .child(
                                div()
                                    .text_xs()
                                    .text_color(muted_fg)
                                    .child(commit.author_name),
                            )
                            .child(
                                div()
                                    .text_xs()
                                    .text_color(muted_fg)
                                    .child(format_timestamp(commit.author_timestamp)),
                            ),
                    );
                }
            }
            return v_flex()
                .size_full()
                .min_h_0()
                .when_some(filter_bar, |col, bar| col.child(bar))
                .child(
                    div()
                        .flex_1()
                        .min_h_0()
                        .overflow_y_scrollbar()
                        .id(ElementId::from(format!("filt-scroll:{}", self.id)))
                        .child(list),
                )
                .into_any_element();
        }

        let (
            revision,
            commits_len,
            synthetic,
            loaded,
            loading,
            head_label,
            filter_summary,
            is_default_filter,
        ) = {
            let repo = self.repo.read(cx);
            (
                repo.revision,
                repo.commits.len(),
                !repo.status.is_clean(),
                repo.loaded_once,
                repo.refreshing || repo.graph_loading,
                repo.head_label(),
                repo.graph_filter.active_summary(),
                repo.graph_filter.is_default_current_branch(),
            )
        };
        let lang = crate::app_state::AppState::language(cx);
        let scope_bar = {
            let label = match &filter_summary {
                Some(summary) => summary.clone(),
                None => format!(
                    "{}: {head_label}",
                    crate::i18n::t(lang, "graph.current_branch")
                ),
            };
            h_flex()
                .w_full()
                .px_2()
                .py_0p5()
                .gap_2()
                .items_center()
                .border_b_1()
                .border_color(border)
                .bg(muted.opacity(0.08))
                .text_xs()
                .child(
                    div()
                        .text_color(if is_default_filter { muted_fg } else { primary })
                        .font_weight(if is_default_filter {
                            FontWeight::NORMAL
                        } else {
                            FontWeight::MEDIUM
                        })
                        .child(label),
                )
                .when(!is_default_filter, |row| {
                    row.child(
                        Button::new(format!("graph-reset-filter:{}", self.id))
                            .ghost()
                            .compact()
                            .label(crate::i18n::t(lang, "graph.reset_current"))
                            .tooltip("将提交图筛选恢复为仅显示当前分支（HEAD）的历史")
                            .on_click(cx.listener(|this, _, _window, cx| {
                                this.repo.update(cx, |repo, cx| {
                                    repo.show_current_branch_graph(cx);
                                });
                            })),
                    )
                })
                .when(is_default_filter, |row| {
                    row.child(
                        Button::new(format!("graph-show-all:{}", self.id))
                            .ghost()
                            .compact()
                            .label(crate::i18n::t(lang, "graph.show_all"))
                            .tooltip("切换提交图显示全部本地分支、远端分支与标签的历史")
                            .on_click(cx.listener(|this, _, _window, cx| {
                                this.repo.update(cx, |repo, cx| {
                                    repo.show_all_commits_graph(cx);
                                });
                            })),
                    )
                })
        };
        let visible_len = commits_len + usize::from(synthetic);
        if visible_len == 0 {
            let message = if !loaded || loading {
                "正在加载提交历史…"
            } else if !is_default_filter {
                "当前分支过滤下暂无可显示的提交"
            } else {
                "仓库暂无提交（或尚未选择仓库）"
            };
            return v_flex()
                .size_full()
                .min_h_0()
                .child(scope_bar)
                .when_some(filter_bar, |col, bar| col.child(bar))
                .child(
                    v_flex()
                        .flex_1()
                        .items_center()
                        .justify_center()
                        .child(div().text_sm().text_color(muted_fg).child(message)),
                )
                .into_any_element();
        }

        let (graph_cols, sizes) = match &self.graph_layout_cache {
            Some(cache) if cache.revision == revision && cache.visible_len == visible_len => {
                (cache.cols, Rc::clone(&cache.sizes))
            }
            _ => {
                let cols = self
                    .repo
                    .read(cx)
                    .graph
                    .rows()
                    .iter()
                    .map(|row| row.max_col as usize + 1)
                    .max()
                    .unwrap_or(1)
                    .max(2);
                let new_sizes: Rc<Vec<Size<Pixels>>> =
                    Rc::new(vec![size(px(900.), px(ROW_HEIGHT)); visible_len]);
                self.graph_layout_cache = Some(super::GraphLayoutCache {
                    revision,
                    visible_len,
                    cols,
                    sizes: Rc::clone(&new_sizes),
                });
                (cols, new_sizes)
            }
        };
        let list = v_virtual_list(
            cx.entity(),
            ("commit-graph-list", self.id),
            sizes,
            move |this, range, _window, cx| this.render_graph_rows(range, graph_cols, cx),
        )
        .track_scroll(&self.graph_scroll_handle);

        v_flex()
            .size_full()
            .min_h_0()
            .child(scope_bar)
            .when_some(filter_bar, |col, bar| col.child(bar))
            .child(
                div()
                    .relative()
                    .w_full()
                    .flex_1()
                    .min_h_0()
                    .child(list)
                    .vertical_scrollbar(&self.graph_scroll_handle),
            )
            .into_any_element()
    }

    fn render_graph_filter_bar(
        &mut self,
        border: Hsla,
        muted: Hsla,
        muted_fg: Hsla,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let lang = crate::app_state::AppState::language(cx);
        let scope_label = match self.filter_scope {
            WalkScope::HeadOnly => crate::i18n::tr(lang, "仅 HEAD", "HEAD Only"),
            WalkScope::AllRefs => crate::i18n::tr(lang, "全部分支", "All Refs"),
        };
        h_flex()
            .w_full()
            .px_2()
            .py_1()
            .gap_1()
            .items_center()
            .border_b_1()
            .border_color(border)
            .bg(muted.opacity(0.14))
            .child(
                div()
                    .flex_1()
                    .min_w(px(120.))
                    .child(Input::new(&self.filter_grep_input)),
            )
            .child(
                div()
                    .w(px(130.))
                    .child(Input::new(&self.filter_author_input)),
            )
            .child(div().w(px(130.)).child(Input::new(&self.filter_path_input)))
            .child(
                Button::new(format!("filt-scope:{}", self.id))
                    .outline()
                    .compact()
                    .label(scope_label)
                    .tooltip(crate::i18n::tr(
                        lang,
                        "切换搜索范围：仅当前 HEAD 或全部分支",
                        "Toggle search scope between HEAD only and all refs",
                    ))
                    .on_click(cx.listener(|this, _, _window, cx| {
                        this.filter_scope = match this.filter_scope {
                            WalkScope::HeadOnly => WalkScope::AllRefs,
                            WalkScope::AllRefs => WalkScope::HeadOnly,
                        };
                        this.apply_graph_filter(cx);
                    })),
            )
            .child(
                Button::new(format!("filt-run:{}", self.id))
                    .primary()
                    .compact()
                    .label(crate::i18n::tr(lang, "搜索", "Search"))
                    .tooltip(crate::i18n::tr(
                        lang,
                        "按关键字、作者与路径条件筛选提交历史",
                        "Filter commit history by keyword, author, path, or jump to SHA",
                    ))
                    .on_click(cx.listener(|this, _, _window, cx| {
                        this.apply_graph_filter(cx);
                    })),
            )
            .when(self.filter_results.is_some(), |row| {
                row.child(
                    Button::new(format!("filt-clear:{}", self.id))
                        .ghost()
                        .compact()
                        .label(crate::i18n::tr(lang, "清除", "Clear"))
                        .tooltip(crate::i18n::tr(
                            lang,
                            "清空搜索条件并恢复显示完整提交图",
                            "Clear search filters and restore the full commit graph",
                        ))
                        .on_click(cx.listener(|this, _, window, cx| {
                            this.filter_grep_input
                                .update(cx, |s, cx| s.set_value("", window, cx));
                            this.filter_author_input
                                .update(cx, |s, cx| s.set_value("", window, cx));
                            this.filter_path_input
                                .update(cx, |s, cx| s.set_value("", window, cx));
                            if let Some(prev) = this.filter_token.take() {
                                prev.cancel();
                            }
                            this.filter_results = None;
                            this.filter_loading = false;
                            this.filter_seq = this.filter_seq.wrapping_add(1);
                            cx.notify();
                        })),
                )
            })
            .when(self.filter_loading, |row| {
                row.child(div().text_xs().text_color(muted_fg).child("…"))
            })
            .into_any_element()
    }

    fn render_graph_rows(
        &mut self,
        range: std::ops::Range<usize>,
        graph_cols: usize,
        cx: &mut Context<Self>,
    ) -> Vec<AnyElement> {
        let theme = cx.theme();
        let bg = theme.background;
        let fg = theme.foreground;
        let border = theme.border;
        let muted = theme.muted;
        let muted_fg = theme.muted_foreground;
        let primary = theme.primary;
        let primary_fg = theme.primary_foreground;
        let success = theme.success;
        let warning = theme.warning;
        let mono = theme.mono_font_family.clone();
        let palette = lane_palette();

        let (commits_len, synthetic, status_counts, loaded_rows) = {
            let repo = self.repo.read(cx);
            let synthetic = !repo.status.is_clean();
            let head_oid = repo.head_oid();
            let mut rows = Vec::with_capacity(range.len());
            for index in range.clone() {
                if synthetic && index == 0 {
                    rows.push(None);
                    continue;
                }
                let commit_idx = if synthetic { index - 1 } else { index };
                let item = match (
                    repo.commits.get(commit_idx).cloned(),
                    repo.graph.row(commit_idx).cloned(),
                ) {
                    (Some(commit), Some(graph_row)) => {
                        let badges = repo.badges.get(&commit.id).cloned().unwrap_or_default();
                        let is_head = head_oid == Some(commit.id.as_str());
                        Some((commit, graph_row, badges, is_head))
                    }
                    _ => None,
                };
                rows.push(item);
            }
            (
                repo.commits.len(),
                synthetic,
                (
                    repo.status.staged.len(),
                    repo.status.unstaged.len(),
                    repo.status.untracked.len(),
                ),
                rows,
            )
        };
        let visible_len = commits_len + usize::from(synthetic);

        if range.end + GRAPH_PREFETCH_THRESHOLD >= visible_len {
            let repo = self.repo.clone();
            repo.update(cx, |repo, cx| repo.load_more_commits(cx));
        }

        let (lane_step, graph_width) = lane_metrics(graph_cols);
        let graph_clipped = graph_cols as f32 * lane_step > graph_width + 0.5;
        let mut out: Vec<AnyElement> = Vec::with_capacity(range.len());
        for (index, loaded) in range.into_iter().zip(loaded_rows) {
            if synthetic && index == 0 {
                let (staged, unstaged, untracked) = status_counts;
                let row = h_flex()
                    .id(ElementId::from(format!("working-tree-row:{}", self.id)))
                    .w_full()
                    .h(px(ROW_HEIGHT))
                    .pl_2()
                    .pr_4()
                    .gap_2()
                    .items_center()
                    .cursor_pointer()
                    .bg(muted.opacity(0.55))
                    .border_b_1()
                    .border_color(border)
                    .hover(|style| style.bg(muted))
                    .on_click(cx.listener(|this, _, _window, cx| {
                        this.center_mode = CenterMode::Changes;
                        cx.notify();
                    }))
                    .child(
                        div()
                            .w(px(graph_width))
                            .flex_shrink_0()
                            .flex()
                            .justify_center()
                            .child(div().size(px(7.)).rounded_none().bg(primary)),
                    )
                    .child(widgets::chip("工作区", primary, primary_fg))
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .truncate()
                            .text_sm()
                            .font_weight(FontWeight::MEDIUM)
                            .child(format!(
                                "未提交的更改：已暂存 {staged} · 未暂存 {unstaged} · 未追踪 {untracked}"
                            )),
                    )
                    .child(
                        div()
                            .flex_shrink_0()
                            .text_xs()
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(primary)
                            .child("查看变更 →"),
                    );
                out.push(row.into_any_element());
                continue;
            }

            let Some((commit, graph_row, badges, is_head)) = loaded else {
                continue;
            };
            let selected = self.selected_commit.as_deref() == Some(commit.id.as_str());
            let oid = commit.id.clone();
            let oid_ctx = commit.id.clone();
            let short_ctx = commit.short_id.clone();
            let sum_ctx = commit.summary.clone();
            let merge_ctx = commit.parent_ids.len() > 1;

            let mut row = h_flex()
                .id(ElementId::from(format!(
                    "commit-row:{:?}:{}",
                    self.id, commit.id
                )))
                .relative()
                .w_full()
                .h(px(ROW_HEIGHT))
                .pl_2()
                .pr_4()
                .gap_2()
                .items_center()
                .overflow_hidden()
                .border_b_1()
                .border_color(border.opacity(0.45))
                .cursor_pointer()
                .hover(|style| style.bg(muted.opacity(0.55)))
                .on_click(cx.listener(move |this, _, _window, cx| {
                    this.select_commit(oid.clone(), cx);
                    cx.notify();
                }))
                .on_mouse_down(
                    MouseButton::Right,
                    cx.listener(move |this, ev: &MouseDownEvent, _window, cx| {
                        this.open_commit_context_menu(
                            oid_ctx.clone(),
                            short_ctx.clone(),
                            sum_ctx.clone(),
                            merge_ctx,
                            ev.position,
                            cx,
                        );
                    }),
                );
            if selected {
                row = row.bg(primary.opacity(0.09)).child(
                    div()
                        .absolute()
                        .left_0()
                        .top_0()
                        .bottom_0()
                        .w(px(3.))
                        .bg(primary),
                );
            }
            row = row
                .child(render_lane_canvas(
                    graph_row,
                    is_head,
                    lane_step,
                    graph_width,
                    graph_clipped,
                    border,
                    palette,
                    bg,
                    fg,
                ))
                .child(
                    div()
                        .flex_shrink_0()
                        .font_family(mono.clone())
                        .text_xs()
                        .font_weight(if selected || is_head {
                            FontWeight::SEMIBOLD
                        } else {
                            FontWeight::NORMAL
                        })
                        .text_color(if selected || is_head {
                            primary
                        } else {
                            muted_fg
                        })
                        .child(commit.short_id.clone()),
                );
            for badge in badges.iter().take(2) {
                row = row.child(render_badge(
                    badge, primary, primary_fg, border, muted_fg, success, warning,
                ));
            }
            if badges.len() > 2 {
                row = row.child(div().flex_shrink_0().child(widgets::chip(
                    format!("+{}", badges.len() - 2),
                    muted,
                    muted_fg,
                )));
            }
            row = row
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .truncate()
                        .text_sm()
                        .child(commit.summary.clone()),
                )
                .child(
                    div()
                        .flex_shrink_0()
                        .max_w(px(110.))
                        .truncate()
                        .text_xs()
                        .text_color(muted_fg)
                        .child(commit.author_name.clone()),
                )
                .child(
                    div()
                        .flex_shrink_0()
                        .text_xs()
                        .text_color(muted_fg)
                        .child(format_timestamp(commit.author_timestamp)),
                );
            out.push(row.into_any_element());
        }
        out
    }
}

fn render_badge(
    badge: &RefBadge,
    primary: Hsla,
    primary_fg: Hsla,
    border: Hsla,
    muted_fg: Hsla,
    success: Hsla,
    warning: Hsla,
) -> AnyElement {
    let (label, bg, fg, bdr) = match badge.kind {
        RefBadgeKind::Head => ("HEAD".to_string(), primary, primary_fg, primary),
        RefBadgeKind::LocalBranch => {
            if badge.is_head {
                (
                    format!("HEAD → {}", badge.name),
                    primary,
                    primary_fg,
                    primary,
                )
            } else {
                (
                    badge.name.clone(),
                    Hsla::transparent_black(),
                    success,
                    success,
                )
            }
        }
        RefBadgeKind::RemoteBranch => (
            badge.name.clone(),
            Hsla::transparent_black(),
            muted_fg,
            border,
        ),
        RefBadgeKind::Tag => (
            badge.name.clone(),
            Hsla::transparent_black(),
            warning,
            warning,
        ),
    };
    div()
        .flex_shrink_0()
        .px_1p5()
        .py_0p5()
        .rounded_none()
        .border_1()
        .border_color(bdr)
        .bg(bg)
        .text_color(fg)
        .text_xs()
        .font_weight(FontWeight::SEMIBOLD)
        .max_w(px(136.))
        .truncate()
        .child(label)
        .into_any_element()
}

#[allow(clippy::too_many_arguments)]
fn render_lane_canvas(
    row: GraphRow,
    is_head: bool,
    lane_step: f32,
    graph_width: f32,
    clipped: bool,
    border: Hsla,
    palette: [Hsla; 8],
    bg: Hsla,
    fg: Hsla,
) -> impl IntoElement {
    let width = px(graph_width);
    let stroke_w = if lane_step < 10. { 1.5 } else { 2.0 };
    let node_scale = (lane_step / LANE_WIDTH).clamp(0.65, 1.0);
    let lane_canvas = canvas(
        move |bounds, _window, _cx| (bounds, row, palette),
        move |_bounds, (bounds, row, palette), window, _cx| {
            // Strictly clip painted lanes/nodes to the reserved graph column so
            // dense histories can never draw over SHA, badges, or commit text.
            window.with_content_mask(Some(ContentMask { bounds }), |window| {
                let col_x =
                    |col: u16| bounds.origin.x + px(col as f32 * lane_step + lane_step * 0.5);
                let max_x = bounds.origin.x + bounds.size.width + px(lane_step);
                let top = bounds.origin.y;
                let mid = bounds.origin.y + bounds.size.height * 0.5;
                let bottom = bounds.origin.y + bounds.size.height;
                let color_of = |index: u8| {
                    palette
                        .get(index as usize % palette.len())
                        .copied()
                        .unwrap_or(fg)
                };

                for edge in &row.edges {
                    let xf = col_x(edge.from_col);
                    let xt = col_x(edge.to_col);
                    if xf > max_x && xt > max_x {
                        continue;
                    }
                    let color = color_of(edge.color);
                    let mut builder = PathBuilder::stroke(px(stroke_w));
                    match edge.kind {
                        EdgeKind::PassThrough => {
                            builder.move_to(point(xf, top));
                            builder.line_to(point(xf, bottom));
                        }
                        EdgeKind::Incoming => {
                            builder.move_to(point(xf, top));
                            if edge.from_col == edge.to_col {
                                builder.line_to(point(xt, mid));
                            } else {
                                let yq = top + (mid - top) * 0.5;
                                builder.cubic_bezier_to(
                                    point(xt, mid),
                                    point(xf, yq),
                                    point(xt, yq),
                                );
                            }
                        }
                        EdgeKind::Outgoing => {
                            builder.move_to(point(xf, mid));
                            if edge.from_col == edge.to_col {
                                builder.line_to(point(xt, bottom));
                            } else {
                                let yq = mid + (bottom - mid) * 0.5;
                                builder.cubic_bezier_to(
                                    point(xt, bottom),
                                    point(xf, yq),
                                    point(xt, yq),
                                );
                            }
                        }
                    }
                    if let Ok(path) = builder.build() {
                        window.paint_path(path, color);
                    }
                }

                let cx0 = col_x(row.node_col);
                if cx0 <= max_x {
                    let color = color_of(row.node_color);
                    if is_head {
                        paint_disc(window, cx0, mid, px(7.5 * node_scale), color);
                        paint_disc(window, cx0, mid, px(5.4 * node_scale), bg);
                        paint_disc(window, cx0, mid, px(3.8 * node_scale), color);
                    } else if row.is_merge {
                        paint_disc(window, cx0, mid, px(5.5 * node_scale), color);
                        paint_disc(window, cx0, mid, px(3.0 * node_scale), bg);
                    } else {
                        paint_disc(window, cx0, mid, px(4.5 * node_scale), color);
                    }
                }
            });
        },
    )
    .w(width)
    .h(px(ROW_HEIGHT));

    div()
        .w(width)
        .h(px(ROW_HEIGHT))
        .flex_shrink_0()
        .overflow_hidden()
        .when(clipped, |el| el.border_r_1().border_color(border))
        .child(lane_canvas)
}

fn paint_disc(window: &mut Window, cx: Pixels, cy: Pixels, radius: Pixels, color: Hsla) {
    let bounds = Bounds {
        origin: point(cx - radius, cy - radius),
        size: size(radius * 2., radius * 2.),
    };
    window.paint_quad(quad(
        bounds,
        Corners::all(radius),
        color,
        Edges::all(px(0.)),
        hsla(0., 0., 0., 0.),
        BorderStyle::Solid,
    ));
}

#[cfg(test)]
mod tests {
    use super::*;

    #[::core::prelude::v1::test]
    fn lane_metrics_scales_and_clamps_wide_histories() {
        let (step0, w0) = lane_metrics(0);
        assert_eq!(step0, LANE_WIDTH);
        assert_eq!(w0, 2.0 * LANE_WIDTH);

        let (step5, w5) = lane_metrics(5);
        assert_eq!(step5, LANE_WIDTH);
        assert_eq!(w5, 5.0 * LANE_WIDTH);

        let (step_huge, w_huge) = lane_metrics(100);
        assert_eq!(step_huge, MIN_LANE_WIDTH);
        assert_eq!(w_huge, MAX_GRAPH_WIDTH);
        let palette = lane_palette();
        assert_eq!(palette.len(), 8);
        for i in 0..palette.len() {
            for j in (i + 1)..palette.len() {
                assert_ne!(palette[i], palette[j], "palette colors must be distinct");
            }
        }
    }
}
