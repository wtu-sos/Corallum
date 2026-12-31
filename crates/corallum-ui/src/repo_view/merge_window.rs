//! Standalone Fork/WinMerge-style 3-way Merge Window (Swiss Coral edition).
//!
//! Opens conflict resolution in its own wide native window instead of squeezing
//! three panes into the main shell's center tab:
//! * Refined top bar with file path, `LF`/`CRLF` chip, resolved/total progress
//!   counter, icon `<` / `>` conflict navigation, and `Base` / whitespace / EOL
//!   comparison toggles.
//! * Slim single-line conflict stepper & action bar targeting the active
//!   conflict (with clickable `#1 #2 …` pills — never wraps into clutter).
//! * Color-coded `OURS (:2:)` | collapsible `BASE (:1:)` | `THEIRS (:3:)`
//!   headers with crisp 1px vertical structural dividers, dedicated line-number
//!   gutters, calm recessed Ghost Lines, intra-line word highlights, active
//!   conflict left indicator bar, and a clickable **Location Pane** minimap.
//! * Generous editable **MERGED RESULT** bottom pane with a one-click Reset
//!   button and a clean Fork-style `Resolve` / `Cancel` footer.

use std::ops::{Range, RangeInclusive};
use std::rc::Rc;

use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::input::{Textarea, TextareaState};
use gpui_kit::component::menu::{ContextMenuExt as _, PopupMenuItem};
use gpui_kit::component::scroll::ScrollableElement as _;
use gpui_kit::component::{
    ActiveTheme as _, VirtualListScrollHandle, h_flex, v_flex, v_virtual_list,
};
use gpui_kit::prelude::*;
use gpui_kit::*;

use corallum_core::advanced_ops;
use corallum_core::merge3::{
    AlignedCell, AlignedRow, BlockResolution, ConflictKind, MergeBlockKind, MergeCompareOptions,
    MergeDocument, TwoWayDiffRow, TwoWayRowKind, build_two_way_diff_rows,
};
use corallum_core::operation_state::RepoOperationState;
use corallum_core::status::StatusEntry;
use corallum_workspace::RefreshScope;

use crate::app_state::AppState;
use crate::i18n;
use crate::repo_entity::RepoEntity;
use crate::widgets;

const MERGE_ROW_HEIGHT: f32 = 22.;
const GUTTER_WIDTH: f32 = 42.;

/// Open a dedicated standalone 3-way Merge window for `entry` / `doc`.
pub fn open_merge_window(
    repo: Entity<RepoEntity>,
    entry: StatusEntry,
    doc: MergeDocument,
    cx: &mut App,
) {
    let title = format!("Merge — {}", entry.path);
    let bounds = Bounds::centered(None, size(px(1480.0), px(920.0)), cx);
    let options = WindowOptions {
        window_bounds: Some(WindowBounds::Windowed(bounds)),
        titlebar: Some(TitlebarOptions {
            title: Some(title.into()),
            ..Default::default()
        }),
        window_min_size: Some(size(px(940.0), px(620.0))),
        app_id: Some("Corallum".to_string()),
        ..Default::default()
    };
    gpui_kit::open_window(options, cx, move |window, cx| {
        cx.new(|cx| MergeWindowView::new(repo.clone(), entry.clone(), doc.clone(), window, cx))
    })
    .detach_and_log_err(cx);
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum MergePane {
    Ours,
    Base,
    Theirs,
}

impl MergePane {
    fn label(self) -> &'static str {
        match self {
            Self::Ours => "OURS",
            Self::Base => "BASE",
            Self::Theirs => "THEIRS",
        }
    }

    fn cell(self, row: &AlignedRow) -> &AlignedCell {
        match self {
            Self::Ours => &row.ours,
            Self::Base => &row.base,
            Self::Theirs => &row.theirs,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct PaneLineSelection {
    pane: MergePane,
    anchor_row: usize,
    cursor_row: usize,
}

impl PaneLineSelection {
    fn range(self) -> RangeInclusive<usize> {
        let start = self.anchor_row.min(self.cursor_row);
        let end = self.anchor_row.max(self.cursor_row);
        start..=end
    }

    fn contains(self, pane: MergePane, row_idx: usize) -> bool {
        self.pane == pane && self.range().contains(&row_idx)
    }
}

fn extract_pane_lines(
    rows: &[AlignedRow],
    pane: MergePane,
    range: RangeInclusive<usize>,
) -> (String, usize) {
    if rows.is_empty() {
        return (String::new(), 0);
    }
    let start = (*range.start()).min(rows.len().saturating_sub(1));
    let end = (*range.end()).min(rows.len().saturating_sub(1));
    if start > end {
        return (String::new(), 0);
    }
    let mut lines = Vec::new();
    for row in &rows[start..=end] {
        if let AlignedCell::Line { text, .. } = pane.cell(row) {
            lines.push(text.as_str());
        }
    }
    let count = lines.len();
    (lines.join("\n"), count)
}

/// Standalone full-window 3-way conflict resolver view.
pub struct MergeWindowView {
    repo: Entity<RepoEntity>,
    path: String,
    entry: StatusEntry,
    doc: MergeDocument,
    show_base: bool,
    result_input: Entity<TextareaState>,
    active_conflict_pos: usize,
    sizes: Rc<Vec<Size<Pixels>>>,
    md_rows: Vec<TwoWayDiffRow>,
    md_added: usize,
    md_removed: usize,
    md_sizes: Rc<Vec<Size<Pixels>>>,
    block_bands: Rc<Vec<(MergeBlockKind, bool, usize)>>,
    minimap_bounds: Option<Bounds<Pixels>>,
    scroll_handle: VirtualListScrollHandle,
    focus_handle: FocusHandle,
    selection: Option<PaneLineSelection>,
    is_dragging_selection: bool,
    recompute_seq: u64,
    notice: Option<(String, bool)>,
    busy: bool,
}

impl MergeWindowView {
    fn new(
        repo: Entity<RepoEntity>,
        entry: StatusEntry,
        doc: MergeDocument,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let initial = doc.render_output();
        let lang = AppState::language(cx);
        let result_input = cx.new(|cx| {
            TextareaState::new(window, cx)
                .default_value(initial)
                .placeholder(i18n::tr(
                    lang,
                    "合并结果（可直接手工编辑）",
                    "Merged result (editable)",
                ))
        });
        let sizes = Self::build_sizes(&doc);
        let (md_rows, md_added, md_removed, md_sizes) = Self::build_md_cache(&doc);
        let block_bands = Self::build_block_bands(&doc);
        let scroll_handle = VirtualListScrollHandle::new();
        if let Some(&first_block) = doc.conflict_block_indices().first()
            && let Some(row_idx) = doc.first_row_of_block(first_block)
        {
            scroll_handle.scroll_to_item(row_idx, ScrollStrategy::Center);
        }
        Self {
            repo,
            path: entry.path.clone(),
            entry,
            doc,
            show_base: true,
            result_input,
            active_conflict_pos: 0,
            sizes,
            md_rows,
            md_added,
            md_removed,
            md_sizes,
            block_bands,
            minimap_bounds: None,
            scroll_handle,
            focus_handle: cx.focus_handle(),
            selection: None,
            is_dragging_selection: false,
            recompute_seq: 0,
            notice: None,
            busy: false,
        }
    }

    fn build_sizes(doc: &MergeDocument) -> Rc<Vec<Size<Pixels>>> {
        Rc::new(vec![
            size(px(1400.), px(MERGE_ROW_HEIGHT));
            doc.aligned_rows.len()
        ])
    }

    fn build_md_cache(
        doc: &MergeDocument,
    ) -> (Vec<TwoWayDiffRow>, usize, usize, Rc<Vec<Size<Pixels>>>) {
        if let ConflictKind::ModifyDelete { ours_modified } = doc.kind {
            let modified_raw = if ours_modified {
                &doc.ours_raw
            } else {
                &doc.theirs_raw
            };
            let (rows, added, removed) =
                build_two_way_diff_rows(&doc.base_raw, modified_raw, doc.options);
            let sizes = Rc::new(vec![size(px(1400.), px(MERGE_ROW_HEIGHT)); rows.len()]);
            (rows, added, removed, sizes)
        } else {
            (Vec::new(), 0, 0, Rc::new(Vec::new()))
        }
    }

    fn build_block_bands(doc: &MergeDocument) -> Rc<Vec<(MergeBlockKind, bool, usize)>> {
        Rc::new(
            doc.blocks
                .iter()
                .enumerate()
                .map(|(block_idx, b)| {
                    let first_row = doc.first_row_of_block(block_idx).unwrap_or(0);
                    (b.kind, b.is_unresolved(), first_row)
                })
                .collect(),
        )
    }

    fn rebuild_caches(&mut self) {
        self.sizes = Self::build_sizes(&self.doc);
        let (md_rows, md_added, md_removed, md_sizes) = Self::build_md_cache(&self.doc);
        self.md_rows = md_rows;
        self.md_added = md_added;
        self.md_removed = md_removed;
        self.md_sizes = md_sizes;
        self.block_bands = Self::build_block_bands(&self.doc);
    }

    fn render_modify_delete_rows(
        &mut self,
        range: Range<usize>,
        mono: &SharedString,
        cx: &mut Context<Self>,
    ) -> Vec<AnyElement> {
        let theme = cx.theme();
        let border = theme.border;
        let muted = theme.muted;
        let muted_fg = theme.muted_foreground;
        let success = theme.success;
        let danger = theme.danger;

        let mut rows = Vec::with_capacity(range.len());
        for idx in range {
            let Some(row) = self.md_rows.get(idx) else {
                continue;
            };
            let (left_bg, left_gutter, left_hl, right_bg, right_gutter, right_hl) = match row.kind {
                TwoWayRowKind::Unchanged => (
                    Hsla::transparent_black(),
                    muted.opacity(0.28),
                    Hsla::transparent_black(),
                    Hsla::transparent_black(),
                    muted.opacity(0.28),
                    Hsla::transparent_black(),
                ),
                TwoWayRowKind::Removed => (
                    danger.opacity(0.11),
                    danger.opacity(0.17),
                    danger.opacity(0.28),
                    muted.opacity(0.42),
                    muted.opacity(0.42),
                    Hsla::transparent_black(),
                ),
                TwoWayRowKind::Added => (
                    muted.opacity(0.42),
                    muted.opacity(0.42),
                    Hsla::transparent_black(),
                    success.opacity(0.11),
                    success.opacity(0.17),
                    success.opacity(0.28),
                ),
                TwoWayRowKind::Modified => (
                    danger.opacity(0.10),
                    danger.opacity(0.16),
                    danger.opacity(0.32),
                    success.opacity(0.10),
                    success.opacity(0.16),
                    success.opacity(0.32),
                ),
            };
            rows.push(
                h_flex()
                    .w_full()
                    .h(px(MERGE_ROW_HEIGHT))
                    .font_family(mono.clone())
                    .text_xs()
                    .items_center()
                    .child(render_diff_cell(
                        &row.base,
                        left_bg,
                        left_gutter,
                        muted_fg,
                        border,
                        left_hl,
                        true,
                    ))
                    .child(render_diff_cell(
                        &row.modified,
                        right_bg,
                        right_gutter,
                        muted_fg,
                        border,
                        right_hl,
                        false,
                    ))
                    .into_any_element(),
            );
        }
        rows
    }

    fn sync_result_text(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let output = self.doc.render_output();
        self.result_input.update(cx, |input, cx| {
            input.set_value(output, window, cx);
        });
    }

    fn select_conflict(&mut self, pos: usize, cx: &mut Context<Self>) {
        let conflicts = self.doc.conflict_block_indices();
        if conflicts.is_empty() {
            return;
        }
        let clamped = pos.min(conflicts.len() - 1);
        self.active_conflict_pos = clamped;
        let block_idx = conflicts[clamped];
        if let Some(row_idx) = self.doc.first_row_of_block(block_idx) {
            self.scroll_handle
                .scroll_to_item(row_idx, ScrollStrategy::Center);
        }
        cx.notify();
    }

    fn jump_to_conflict(&mut self, delta: isize, cx: &mut Context<Self>) {
        let conflicts = self.doc.conflict_block_indices();
        if conflicts.is_empty() {
            return;
        }
        let len = conflicts.len() as isize;
        let next = ((self.active_conflict_pos as isize + delta).rem_euclid(len)) as usize;
        self.select_conflict(next, cx);
    }

    fn resolve_active_conflict(
        &mut self,
        resolution: BlockResolution,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let conflicts = self.doc.conflict_block_indices();
        let Some(&block_idx) = conflicts.get(self.active_conflict_pos) else {
            return;
        };
        self.doc.resolve_block(block_idx, resolution);
        self.rebuild_caches();
        self.sync_result_text(window, cx);
        // Auto-advance to the next unresolved conflict for smooth Fork-like flow.
        if let Some(next_pos) = conflicts
            .iter()
            .enumerate()
            .skip(self.active_conflict_pos + 1)
            .chain(conflicts.iter().enumerate().take(self.active_conflict_pos))
            .find(|(_, b)| self.doc.blocks[**b].is_unresolved())
            .map(|(p, _)| p)
        {
            self.active_conflict_pos = next_pos;
            if let Some(row_idx) = self.doc.first_row_of_block(conflicts[next_pos]) {
                self.scroll_handle
                    .scroll_to_item(row_idx, ScrollStrategy::Center);
            }
        }
        cx.notify();
    }

    fn copy_pane_range(
        &mut self,
        pane: MergePane,
        range: RangeInclusive<usize>,
        cx: &mut Context<Self>,
    ) {
        let lang = AppState::language(cx);
        let (text, count) = extract_pane_lines(&self.doc.aligned_rows, pane, range);
        if count == 0 {
            self.notice = Some((
                i18n::tr(
                    lang,
                    "所选范围为空行（Ghost 占位行），无可复制内容",
                    "Selection contains only ghost rows; nothing to copy",
                )
                .to_string(),
                false,
            ));
            cx.notify();
            return;
        }
        cx.write_to_clipboard(ClipboardItem::new_string(text));
        let label = pane.label();
        self.notice = Some((
            match lang {
                corallum_workspace::AppLanguage::ZhCn => {
                    format!("已复制 {label} 的 {count} 行")
                }
                corallum_workspace::AppLanguage::EnUs => {
                    format!("Copied {count} line(s) from {label}")
                }
            },
            false,
        ));
        cx.notify();
    }

    fn copy_selection(&mut self, cx: &mut Context<Self>) {
        if let Some(sel) = self.selection {
            self.copy_pane_range(sel.pane, sel.range(), cx);
        }
    }

    fn copy_pane_all(&mut self, pane: MergePane, cx: &mut Context<Self>) {
        if self.doc.aligned_rows.is_empty() {
            return;
        }
        self.copy_pane_range(pane, 0..=self.doc.aligned_rows.len() - 1, cx);
    }

    fn recompute_options(
        &mut self,
        opts: MergeCompareOptions,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.selection = None;
        self.is_dragging_selection = false;
        self.recompute_seq = self.recompute_seq.wrapping_add(1);
        let seq = self.recompute_seq;
        let entry = self.entry.clone();
        let gix_cache = AppState::gix_cache(cx);
        let (repo_key, root) = {
            let repo = self.repo.read(cx);
            (repo.repo_key.clone(), repo.root.clone())
        };
        cx.spawn_in(window, async move |this, cx| {
            let res = cx
                .background_executor()
                .spawn(async move {
                    let gix = gix_cache
                        .get_or_open(&repo_key, &root)
                        .map_err(|e| e.to_string())?;
                    MergeDocument::from_status_entry(&gix, &entry, opts).map_err(|e| e.to_string())
                })
                .await;
            let _ = this.update_in(cx, |this, window, cx| {
                if this.recompute_seq != seq {
                    return;
                }
                match res {
                    Ok(doc) => {
                        this.doc = doc;
                        this.active_conflict_pos = 0;
                        this.rebuild_caches();
                        this.sync_result_text(window, cx);
                    }
                    Err(err) => {
                        this.notice = Some((err, true));
                    }
                }
                cx.notify();
            });
        })
        .detach();
    }

    fn run_resolve_and_close<F>(&mut self, window: &mut Window, cx: &mut Context<Self>, task: F)
    where
        F: FnOnce(
                std::sync::Arc<corallum_core::cli::CliRunner>,
                std::path::PathBuf,
            ) -> Result<(), String>
            + Send
            + 'static,
    {
        if self.busy {
            return;
        }
        self.busy = true;
        self.notice = None;
        let runner = AppState::runner(cx);
        let root = self.repo.read(cx).root.clone();
        cx.spawn_in(window, async move |this, cx| {
            let res = cx
                .background_executor()
                .spawn(async move { task(runner, root) })
                .await;
            let _ = this.update_in(cx, |this, window, cx| {
                this.busy = false;
                match res {
                    Ok(()) => {
                        this.repo
                            .update(cx, |repo, cx| repo.refresh(RefreshScope::ALL, cx));
                        window.remove_window();
                    }
                    Err(err) => {
                        this.notice = Some((err, true));
                        cx.notify();
                    }
                }
            });
        })
        .detach();
    }

    fn render_aligned_rows(
        &mut self,
        range: Range<usize>,
        show_base: bool,
        mono: &SharedString,
        cx: &mut Context<Self>,
    ) -> Vec<AnyElement> {
        let theme = cx.theme();
        let border = theme.border;
        let muted = theme.muted;
        let muted_fg = theme.muted_foreground;
        let primary = theme.primary;
        let success = theme.success;
        let danger = theme.danger;

        let active_block_idx = self
            .doc
            .conflict_block_indices()
            .get(self.active_conflict_pos)
            .copied();

        let mut rows = Vec::with_capacity(range.len());
        let total_rows = self.doc.aligned_rows.len();
        for idx in range {
            let Some(row) = self.doc.aligned_rows.get(idx) else {
                continue;
            };
            let is_active_conflict = active_block_idx == Some(row.block_index);
            let block_unresolved = self
                .doc
                .blocks
                .get(row.block_index)
                .is_some_and(|b| b.is_unresolved());
            let prev_diff_block = idx > 0
                && self
                    .doc
                    .aligned_rows
                    .get(idx - 1)
                    .is_some_and(|r| r.block_index != row.block_index);
            let next_diff_block = idx + 1 < total_rows
                && self
                    .doc
                    .aligned_rows
                    .get(idx + 1)
                    .is_some_and(|r| r.block_index != row.block_index);

            let (row_bg, gutter_bg, hl_bg, accent) = match row.block_kind {
                MergeBlockKind::Unchanged => (
                    Hsla::transparent_black(),
                    muted.opacity(0.28),
                    Hsla::transparent_black(),
                    Hsla::transparent_black(),
                ),
                MergeBlockKind::AutoOurs | MergeBlockKind::AutoBothEqual => (
                    primary.opacity(0.06),
                    primary.opacity(0.11),
                    primary.opacity(0.24),
                    primary.opacity(0.55),
                ),
                MergeBlockKind::AutoTheirs => (
                    success.opacity(0.07),
                    success.opacity(0.12),
                    success.opacity(0.24),
                    success.opacity(0.55),
                ),
                MergeBlockKind::Conflict => {
                    if block_unresolved {
                        (
                            danger.opacity(if is_active_conflict { 0.16 } else { 0.10 }),
                            danger.opacity(if is_active_conflict { 0.24 } else { 0.15 }),
                            danger.opacity(0.34),
                            danger,
                        )
                    } else {
                        (
                            success.opacity(0.08),
                            success.opacity(0.13),
                            success.opacity(0.24),
                            success,
                        )
                    }
                }
            };

            let show_sep_top = prev_diff_block && row.block_kind != MergeBlockKind::Unchanged;
            let show_sep_bot = next_diff_block && row.block_kind != MergeBlockKind::Unchanged;
            let lang = AppState::language(cx);
            let selection = self.selection;
            let entity = cx.entity();
            let focus_handle = self.focus_handle.clone();

            let mut el = h_flex()
                .relative()
                .w_full()
                .h(px(MERGE_ROW_HEIGHT))
                .bg(row_bg)
                .font_family(mono.clone())
                .text_xs()
                .items_center()
                .when(show_sep_top, |r| r.border_t_1().border_color(border))
                .when(show_sep_bot, |r| r.border_b_1().border_color(border))
                .when(is_active_conflict, |r| {
                    r.child(
                        div()
                            .absolute()
                            .left_0()
                            .top_0()
                            .bottom_0()
                            .w(px(3.))
                            .bg(accent),
                    )
                })
                .child(render_pane_cell(
                    MergePane::Ours,
                    idx,
                    &row.ours,
                    selection,
                    gutter_bg,
                    muted,
                    muted_fg,
                    border,
                    primary,
                    hl_bg,
                    true,
                    lang,
                    entity.clone(),
                    focus_handle.clone(),
                ));
            if show_base {
                el = el.child(render_pane_cell(
                    MergePane::Base,
                    idx,
                    &row.base,
                    selection,
                    gutter_bg,
                    muted,
                    muted_fg,
                    border,
                    primary,
                    hl_bg,
                    true,
                    lang,
                    entity.clone(),
                    focus_handle.clone(),
                ));
            }
            el = el.child(render_pane_cell(
                MergePane::Theirs,
                idx,
                &row.theirs,
                selection,
                gutter_bg,
                muted,
                muted_fg,
                border,
                primary,
                hl_bg,
                false,
                lang,
                entity,
                focus_handle,
            ));
            rows.push(el.into_any_element());
        }
        rows
    }
}

impl Render for MergeWindowView {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let lang = AppState::language(cx);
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
        let danger = theme.danger;
        let mono = theme.mono_font_family.clone();

        let is_rebasing = self
            .repo
            .read(cx)
            .operation
            .as_ref()
            .is_some_and(|op| op.state == RepoOperationState::Rebasing);

        let path = self.path.clone();
        let kind = self.doc.kind.clone();
        let show_base = self.show_base;
        let ignore_ws = self.doc.options.ignore_whitespace;
        let ignore_eol = self.doc.options.ignore_eol;
        let eol_label = match self.doc.output_eol {
            corallum_core::merge3::DominantEol::Lf => "LF",
            corallum_core::merge3::DominantEol::CrLf => "CRLF",
        };
        let conflict_indices = self.doc.conflict_block_indices();
        let total_conflicts = conflict_indices.len();
        let unresolved = self.doc.unresolved_count();
        let resolved = total_conflicts.saturating_sub(unresolved);

        // ---- Top Header Bar (clean, Fork-inspired) ----
        let (dir_prefix, file_name) = match path.rsplit_once('/') {
            Some((d, f)) => (format!("{d}/"), f.to_string()),
            None => (String::new(), path.clone()),
        };

        let mut header = h_flex()
            .w_full()
            .flex_shrink_0()
            .px_4()
            .py_2()
            .gap_2()
            .items_center()
            .border_b_1()
            .border_color(border)
            .bg(bg)
            .child(widgets::chip("MERGE", primary, primary_fg))
            .child(
                h_flex()
                    .flex_1()
                    .min_w_0()
                    .gap_0()
                    .items_baseline()
                    .overflow_hidden()
                    .when(!dir_prefix.is_empty(), |r| {
                        r.child(
                            div()
                                .text_xs()
                                .font_family(mono.clone())
                                .text_color(muted_fg)
                                .truncate()
                                .child(dir_prefix),
                        )
                    })
                    .child(
                        div()
                            .text_sm()
                            .font_family(mono.clone())
                            .font_weight(FontWeight::BOLD)
                            .text_color(fg)
                            .child(file_name),
                    ),
            )
            .child(widgets::outline_chip(eol_label, border, muted_fg));

        if matches!(kind, ConflictKind::Text | ConflictKind::ModifyDelete { .. }) {
            if kind == ConflictKind::Text {
                header = header
                    .child(widgets::chip(
                        format!("{resolved}/{total_conflicts}"),
                        if unresolved > 0 { danger } else { success },
                        primary_fg,
                    ))
                    .child(widgets::toolbar_divider(border))
                    .child(
                        Button::new("mw-base-toggle")
                            .ghost()
                            .compact()
                            .icon(widgets::btn_icon("icons/columns-3.svg"))
                            .label(if show_base {
                                i18n::tr(lang, "隐藏 Base", "Hide Base")
                            } else {
                                i18n::tr(lang, "显示 Base", "Show Base")
                            })
                            .tooltip(i18n::tr(
                                lang,
                                "显示或隐藏中间共同祖先 (Base :1:) 列",
                                "Show or hide the middle common ancestor (Base :1:) column",
                            ))
                            .on_click(cx.listener(|this, _, _w, cx| {
                                this.show_base = !this.show_base;
                                cx.notify();
                            })),
                    );
            } else {
                header = header.child(widgets::toolbar_divider(border));
            }
            header = header
                .child(
                    if ignore_ws {
                        Button::new("mw-ws-toggle").outline()
                    } else {
                        Button::new("mw-ws-toggle").ghost()
                    }
                    .compact()
                    .label(i18n::tr(lang, "忽略空白", "Ignore WS"))
                    .tooltip(i18n::tr(
                        lang,
                        "在对比中忽略水平空白差异",
                        "Ignore horizontal whitespace differences during comparison",
                    ))
                    .on_click(cx.listener(|this, _, window, cx| {
                        let mut opts = this.doc.options;
                        opts.ignore_whitespace = !opts.ignore_whitespace;
                        this.recompute_options(opts, window, cx);
                    })),
                )
                .child(
                    if ignore_eol {
                        Button::new("mw-eol-toggle").outline()
                    } else {
                        Button::new("mw-eol-toggle").ghost()
                    }
                    .compact()
                    .label(i18n::tr(lang, "忽略 EOL", "Ignore EOL"))
                    .tooltip(i18n::tr(
                        lang,
                        "在对比中忽略 CRLF / LF 换行差异",
                        "Ignore CRLF/LF line ending differences during comparison",
                    ))
                    .on_click(cx.listener(|this, _, window, cx| {
                        let mut opts = this.doc.options;
                        opts.ignore_eol = !opts.ignore_eol;
                        this.recompute_options(opts, window, cx);
                    })),
                );
        }

        let mut root_col = v_flex()
            .size_full()
            .bg(bg)
            .text_color(fg)
            .on_mouse_up(
                MouseButton::Left,
                cx.listener(|this, _: &MouseUpEvent, _w, _cx| {
                    this.is_dragging_selection = false;
                }),
            )
            .on_mouse_up_out(
                MouseButton::Left,
                cx.listener(|this, _: &MouseUpEvent, _w, _cx| {
                    this.is_dragging_selection = false;
                }),
            )
            .child(div().w_full().h(px(2.)).bg(primary))
            .child(header);

        if is_rebasing {
            root_col = root_col.child(
                h_flex()
                    .w_full()
                    .flex_shrink_0()
                    .px_4()
                    .py_1()
                    .bg(warning.opacity(0.14))
                    .border_b_1()
                    .border_color(warning.opacity(0.4))
                    .child(div().text_xs().text_color(warning).child(i18n::tr(
                        lang,
                        "提示：Rebase 期间 Ours (:2:) 指向目标分支，Theirs (:3:) 指向正在重放的提交。",
                        "Note: During rebase, Ours (:2:) is the target branch and Theirs (:3:) is the replayed commit.",
                    ))),
            );
        }

        // ---- Body ----
        let body: AnyElement = match kind {
            ConflictKind::ModifyDelete { ours_modified } => {
                let p_keep = path.clone();
                let p_del = path.clone();
                let code_chip = if ours_modified { "UD" } else { "DU" };
                let desc = if ours_modified {
                    i18n::tr(
                        lang,
                        "我方 (Ours) 修改了文件，对方 (Theirs) 删除了文件 — 下方对比 Base 与我方修改",
                        "Ours modified the file, Theirs deleted it — comparing Base vs Ours below",
                    )
                } else {
                    i18n::tr(
                        lang,
                        "我方 (Ours) 删除了文件，对方 (Theirs) 修改了文件 — 下方对比 Base 与对方修改",
                        "Ours deleted the file, Theirs modified it — comparing Base vs Theirs below",
                    )
                };
                let (mod_icon, mod_tag, mod_sub, mod_accent, del_badge) = if ours_modified {
                    (
                        "icons/git-branch.svg",
                        "OURS",
                        i18n::tr(lang, ":2: 本地修改", ":2: Modified"),
                        primary,
                        i18n::tr(lang, "THEIRS :3: 已删除", "THEIRS :3: DELETED"),
                    )
                } else {
                    (
                        "icons/git-merge.svg",
                        "THEIRS",
                        i18n::tr(lang, ":3: 对方修改", ":3: Modified"),
                        success,
                        i18n::tr(lang, "OURS :2: 已删除", "OURS :2: DELETED"),
                    )
                };

                let has_base = !self.doc.base_raw.is_empty();
                let added = self.md_added;
                let removed = self.md_removed;

                let action_bar = h_flex()
                    .w_full()
                    .flex_shrink_0()
                    .px_4()
                    .py_2()
                    .gap_2()
                    .items_center()
                    .border_b_1()
                    .border_color(border)
                    .bg(muted.opacity(0.32))
                    .child(widgets::chip(code_chip, warning, primary_fg))
                    .child(widgets::outline_chip(del_badge, danger, danger))
                    .child(
                        div()
                            .text_xs()
                            .text_color(fg)
                            .flex_1()
                            .min_w_0()
                            .truncate()
                            .child(desc),
                    )
                    .child(widgets::outline_chip(format!("+{added}"), success, success))
                    .child(widgets::outline_chip(format!("-{removed}"), danger, danger))
                    .child(widgets::toolbar_divider(border))
                    .child(
                        Button::new("mw-md-keep")
                            .primary()
                            .compact()
                            .icon(widgets::btn_icon("icons/check.svg"))
                            .loading(self.busy)
                            .label(i18n::tr(
                                lang,
                                "保留修改后的文件 (git add)",
                                "Keep Modified (git add)",
                            ))
                            .tooltip(i18n::tr(
                                lang,
                                "保留修改后的文件并标记冲突已解决",
                                "Keep the modified file and mark conflict resolved",
                            ))
                            .on_click(cx.listener(move |this, _, window, cx| {
                                let p = p_keep.clone();
                                this.run_resolve_and_close(window, cx, move |runner, root| {
                                    if ours_modified {
                                        advanced_ops::checkout_ours(&runner, &root, &p)
                                            .map_err(|e| e.to_string())?;
                                    } else {
                                        advanced_ops::checkout_theirs(&runner, &root, &p)
                                            .map_err(|e| e.to_string())?;
                                    }
                                    advanced_ops::mark_resolved(&runner, &root, &p)
                                        .map_err(|e| e.to_string())
                                });
                            })),
                    )
                    .child(
                        Button::new("mw-md-del")
                            .outline()
                            .compact()
                            .icon(widgets::btn_icon("icons/x.svg"))
                            .loading(self.busy)
                            .label(i18n::tr(
                                lang,
                                "接受删除 (git rm)",
                                "Accept Delete (git rm)",
                            ))
                            .tooltip(i18n::tr(
                                lang,
                                "删除文件并标记冲突已解决",
                                "Delete the file and mark conflict resolved",
                            ))
                            .on_click(cx.listener(move |this, _, window, cx| {
                                let p = p_del.clone();
                                this.run_resolve_and_close(window, cx, move |runner, root| {
                                    advanced_ops::accept_delete(&runner, &root, &p)
                                        .map_err(|e| e.to_string())
                                });
                            })),
                    );

                let md_header = |icon: Option<&'static str>,
                                 tag: &'static str,
                                 sub: &'static str,
                                 accent: Hsla,
                                 has_right_border: bool| {
                    h_flex()
                        .relative()
                        .flex_1()
                        .min_w_0()
                        .px_3()
                        .py_1p5()
                        .gap_1p5()
                        .items_center()
                        .border_b_1()
                        .border_color(border)
                        .when(has_right_border, |el| el.border_r_1())
                        .when_some(icon, |el, p| {
                            el.child(widgets::btn_icon(p).size(px(12.)).text_color(accent))
                        })
                        .child(
                            div()
                                .text_xs()
                                .font_weight(FontWeight::BOLD)
                                .text_color(accent)
                                .child(tag),
                        )
                        .child(div().text_xs().text_color(muted_fg).child(sub))
                        .child(
                            div()
                                .absolute()
                                .left_0()
                                .right_0()
                                .bottom_0()
                                .h(px(2.))
                                .bg(accent),
                        )
                };

                let col_headers = h_flex()
                    .w_full()
                    .flex_shrink_0()
                    .bg(muted.opacity(0.22))
                    .child(md_header(
                        None,
                        "BASE",
                        if has_base {
                            i18n::tr(lang, ":1: 共同祖先", ":1: Ancestor")
                        } else {
                            i18n::tr(lang, ":1: 不存在", ":1: Missing")
                        },
                        muted_fg,
                        true,
                    ))
                    .child(md_header(
                        Some(mod_icon),
                        mod_tag,
                        mod_sub,
                        mod_accent,
                        false,
                    ));

                let md_sizes = Rc::clone(&self.md_sizes);
                let md_list = v_virtual_list(
                    cx.entity(),
                    "merge-window-md-list",
                    md_sizes,
                    move |this, range, _window, cx| {
                        this.render_modify_delete_rows(range, &mono, cx)
                    },
                )
                .track_scroll(&self.scroll_handle);

                v_flex()
                    .flex_1()
                    .min_h_0()
                    .w_full()
                    .child(action_bar)
                    .child(col_headers)
                    .child(
                        div()
                            .relative()
                            .flex_1()
                            .min_h_0()
                            .w_full()
                            .child(md_list)
                            .vertical_scrollbar(&self.scroll_handle),
                    )
                    .into_any_element()
            }
            ConflictKind::Binary {
                ours_bytes,
                theirs_bytes,
                ours_oid,
                theirs_oid,
            } => {
                let p_ours = path.clone();
                let p_theirs = path.clone();
                v_flex()
                    .flex_1()
                    .items_center()
                    .justify_center()
                    .gap_4()
                    .p_6()
                    .child(div().text_sm().child(i18n::tr(
                        lang,
                        "二进制文件冲突：请选择要保留的版本。",
                        "Binary file conflict: choose which version to keep.",
                    )))
                    .child(
                        h_flex()
                            .gap_4()
                            .child(widgets::outline_chip(
                                format!(
                                    "OURS  {} B  ({})",
                                    ours_bytes.len(),
                                    ours_oid
                                        .as_deref()
                                        .map(|s| &s[..s.len().min(7)])
                                        .unwrap_or("-")
                                ),
                                primary,
                                primary,
                            ))
                            .child(widgets::outline_chip(
                                format!(
                                    "THEIRS  {} B  ({})",
                                    theirs_bytes.len(),
                                    theirs_oid
                                        .as_deref()
                                        .map(|s| &s[..s.len().min(7)])
                                        .unwrap_or("-")
                                ),
                                success,
                                success,
                            )),
                    )
                    .child(
                        h_flex()
                            .gap_3()
                            .child(
                                Button::new("mw-bin-ours")
                                    .primary()
                                    .label(i18n::tr(lang, "保留 Ours", "Keep Ours"))
                                    .tooltip(i18n::tr(
                                        lang,
                                        "采纳本地二进制版本并标记已解决",
                                        "Keep Ours binary version and mark resolved",
                                    ))
                                    .on_click(cx.listener(move |this, _, window, cx| {
                                        let p = p_ours.clone();
                                        this.run_resolve_and_close(
                                            window,
                                            cx,
                                            move |runner, root| {
                                                advanced_ops::checkout_ours(&runner, &root, &p)
                                                    .and_then(|()| {
                                                        advanced_ops::mark_resolved(
                                                            &runner, &root, &p,
                                                        )
                                                    })
                                                    .map_err(|e| e.to_string())
                                            },
                                        );
                                    })),
                            )
                            .child(
                                Button::new("mw-bin-theirs")
                                    .outline()
                                    .label(i18n::tr(lang, "保留 Theirs", "Keep Theirs"))
                                    .tooltip(i18n::tr(
                                        lang,
                                        "采纳对方二进制版本并标记已解决",
                                        "Keep Theirs binary version and mark resolved",
                                    ))
                                    .on_click(cx.listener(move |this, _, window, cx| {
                                        let p = p_theirs.clone();
                                        this.run_resolve_and_close(
                                            window,
                                            cx,
                                            move |runner, root| {
                                                advanced_ops::checkout_theirs(&runner, &root, &p)
                                                    .and_then(|()| {
                                                        advanced_ops::mark_resolved(
                                                            &runner, &root, &p,
                                                        )
                                                    })
                                                    .map_err(|e| e.to_string())
                                            },
                                        );
                                    })),
                            ),
                    )
                    .into_any_element()
            }
            ConflictKind::Submodule {
                base_oid,
                ours_oid,
                theirs_oid,
            } => v_flex()
                .flex_1()
                .items_center()
                .justify_center()
                .gap_2()
                .p_6()
                .child(div().text_sm().child(format!(
                    "Submodule conflict: Base={} · Ours={} · Theirs={}",
                    base_oid.as_deref().unwrap_or("-"),
                    ours_oid.as_deref().unwrap_or("-"),
                    theirs_oid.as_deref().unwrap_or("-"),
                )))
                .into_any_element(),
            ConflictKind::Text => {
                // ---- Slim single-row conflict stepper & active-block actions ----
                let mut action_bar = h_flex()
                    .w_full()
                    .flex_shrink_0()
                    .px_4()
                    .py_1p5()
                    .gap_2()
                    .items_center()
                    .border_b_1()
                    .border_color(border)
                    .bg(muted.opacity(0.32));

                if total_conflicts > 0 {
                    action_bar = action_bar
                        .child(
                            Button::new("mw-prev-conflict")
                                .outline()
                                .compact()
                                .icon(widgets::btn_icon("icons/chevron-left.svg"))
                                .label(i18n::tr(lang, "上一处", "Prev"))
                                .tooltip(i18n::tr(lang, "跳转到上一处冲突", "Previous conflict"))
                                .on_click(cx.listener(|this, _, _w, cx| {
                                    this.jump_to_conflict(-1, cx);
                                })),
                        )
                        .child(
                            Button::new("mw-next-conflict")
                                .outline()
                                .compact()
                                .icon(widgets::btn_icon("icons/chevron-right.svg"))
                                .label(i18n::tr(lang, "下一处", "Next"))
                                .tooltip(i18n::tr(lang, "跳转到下一处冲突", "Next conflict"))
                                .on_click(cx.listener(|this, _, _w, cx| {
                                    this.jump_to_conflict(1, cx);
                                })),
                        )
                        .child(widgets::toolbar_divider(border));

                    // Compact jump pills (#1 #2 ...).
                    for (pos, &block_idx) in conflict_indices.iter().enumerate() {
                        let is_unres = self.doc.blocks[block_idx].is_unresolved();
                        let is_active = pos == self.active_conflict_pos;
                        let pill_bg = if is_active {
                            if is_unres { danger } else { success }
                        } else {
                            Hsla::transparent_black()
                        };
                        let pill_fg = if is_active {
                            primary_fg
                        } else if is_unres {
                            danger
                        } else {
                            success
                        };
                        let pill_border = if is_unres { danger } else { success };
                        action_bar = action_bar.child(
                            div()
                                .id(ElementId::from(format!("mw-pill-{pos}")))
                                .px_1p5()
                                .py_0p5()
                                .cursor_pointer()
                                .rounded_none()
                                .border_1()
                                .border_color(pill_border)
                                .bg(pill_bg)
                                .text_xs()
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(pill_fg)
                                .child(if is_unres {
                                    format!("#{}", pos + 1)
                                } else {
                                    format!("✓{}", pos + 1)
                                })
                                .on_click(cx.listener(move |this, _, _w, cx| {
                                    this.select_conflict(pos, cx);
                                })),
                        );
                    }

                    action_bar = action_bar
                        .child(div().flex_1())
                        .when_some(self.selection, |bar, sel| {
                            let (_, count) =
                                extract_pane_lines(&self.doc.aligned_rows, sel.pane, sel.range());
                            let pane_name = sel.pane.label();
                            let label = match lang {
                                corallum_workspace::AppLanguage::ZhCn => {
                                    format!("复制已选 ({count})")
                                }
                                corallum_workspace::AppLanguage::EnUs => {
                                    format!("Copy ({count})")
                                }
                            };
                            let tip = match lang {
                                corallum_workspace::AppLanguage::ZhCn => {
                                    format!("复制 {pane_name} 列选中的 {count} 行（也可按 Ctrl+C）")
                                }
                                corallum_workspace::AppLanguage::EnUs => {
                                    format!(
                                        "Copy {count} selected line(s) from {pane_name} (Ctrl+C)"
                                    )
                                }
                            };
                            bar.child(
                                Button::new("mw-copy-selected")
                                    .ghost()
                                    .compact()
                                    .icon(widgets::btn_icon("icons/copy.svg"))
                                    .label(label)
                                    .tooltip(tip)
                                    .on_click(cx.listener(|this, _, _w, cx| {
                                        this.copy_selection(cx);
                                    })),
                            )
                            .child(widgets::toolbar_divider(border))
                        })
                        .child(
                            Button::new("mw-act-ours")
                                .outline()
                                .compact()
                                .label(i18n::tr(lang, "采用 Ours", "Accept Ours"))
                                .tooltip(i18n::tr(
                                    lang,
                                    "当前冲突块仅采用 Ours 并跳到下一处未解决冲突",
                                    "Accept Ours for the active conflict and advance",
                                ))
                                .on_click(cx.listener(|this, _, window, cx| {
                                    this.resolve_active_conflict(BlockResolution::Ours, window, cx);
                                })),
                        )
                        .child(
                            Button::new("mw-act-theirs")
                                .outline()
                                .compact()
                                .label(i18n::tr(lang, "采用 Theirs", "Accept Theirs"))
                                .tooltip(i18n::tr(
                                    lang,
                                    "当前冲突块仅采用 Theirs 并跳到下一处未解决冲突",
                                    "Accept Theirs for the active conflict and advance",
                                ))
                                .on_click(cx.listener(|this, _, window, cx| {
                                    this.resolve_active_conflict(
                                        BlockResolution::Theirs,
                                        window,
                                        cx,
                                    );
                                })),
                        )
                        .child(
                            Button::new("mw-act-both-o")
                                .ghost()
                                .compact()
                                .label(i18n::tr(lang, "双方 (O先)", "Both (O→T)"))
                                .tooltip(i18n::tr(
                                    lang,
                                    "保留双方内容（Ours 在前，Theirs 在后）",
                                    "Keep both sides (Ours first)",
                                ))
                                .on_click(cx.listener(|this, _, window, cx| {
                                    this.resolve_active_conflict(
                                        BlockResolution::BothOursFirst,
                                        window,
                                        cx,
                                    );
                                })),
                        )
                        .child(
                            Button::new("mw-act-both-t")
                                .ghost()
                                .compact()
                                .label(i18n::tr(lang, "双方 (T先)", "Both (T→O)"))
                                .tooltip(i18n::tr(
                                    lang,
                                    "保留双方内容（Theirs 在前，Ours 在后）",
                                    "Keep both sides (Theirs first)",
                                ))
                                .on_click(cx.listener(|this, _, window, cx| {
                                    this.resolve_active_conflict(
                                        BlockResolution::BothTheirsFirst,
                                        window,
                                        cx,
                                    );
                                })),
                        );
                } else {
                    action_bar =
                        action_bar.child(div().text_xs().text_color(success).child(i18n::tr(
                            lang,
                            "全部变更已自动合并（零冲突）",
                            "All changes auto-merged cleanly (zero conflicts)",
                        )));
                }

                // ---- Color-coded Column Headers ----
                let pane_header = |icon: Option<&'static str>,
                                   tag: &'static str,
                                   sub: &'static str,
                                   accent: Hsla,
                                   has_right_border: bool| {
                    h_flex()
                        .relative()
                        .flex_1()
                        .min_w_0()
                        .px_3()
                        .py_1p5()
                        .gap_1p5()
                        .items_center()
                        .border_b_1()
                        .border_color(border)
                        .when(has_right_border, |el| el.border_r_1())
                        .when_some(icon, |el, p| {
                            el.child(widgets::btn_icon(p).size(px(12.)).text_color(accent))
                        })
                        .child(
                            div()
                                .text_xs()
                                .font_weight(FontWeight::BOLD)
                                .text_color(accent)
                                .child(tag),
                        )
                        .child(div().text_xs().text_color(muted_fg).child(sub))
                        .child(
                            div()
                                .absolute()
                                .left_0()
                                .right_0()
                                .bottom_0()
                                .h(px(2.))
                                .bg(accent),
                        )
                };

                let mut col_headers = h_flex()
                    .w_full()
                    .flex_shrink_0()
                    .bg(muted.opacity(0.22))
                    .child(pane_header(
                        Some("icons/git-branch.svg"),
                        "OURS",
                        if is_rebasing {
                            ":2: Target"
                        } else {
                            ":2: Local"
                        },
                        primary,
                        true,
                    ));
                if show_base {
                    col_headers = col_headers.child(pane_header(
                        None,
                        "BASE",
                        ":1: Ancestor",
                        muted_fg,
                        true,
                    ));
                }
                col_headers = col_headers
                    .child(pane_header(
                        Some("icons/git-merge.svg"),
                        "THEIRS",
                        if is_rebasing {
                            ":3: Replayed"
                        } else {
                            ":3: Incoming"
                        },
                        success,
                        false,
                    ))
                    .child(
                        div()
                            .w(px(20.))
                            .h_full()
                            .border_l_1()
                            .border_b_1()
                            .border_color(border),
                    );

                // ---- Synchronized 3-way virtualized list + clickable Location Pane ----
                let sizes = Rc::clone(&self.sizes);
                let list = v_virtual_list(
                    cx.entity(),
                    "merge-window-aligned-list",
                    sizes,
                    move |this, range, _window, cx| {
                        this.render_aligned_rows(range, show_base, &mono, cx)
                    },
                )
                .track_scroll(&self.scroll_handle);

                let block_bands = Rc::clone(&self.block_bands);
                let entity_mm = cx.entity();
                let location_pane = div()
                    .id("merge-window-minimap")
                    .w(px(20.))
                    .h_full()
                    .cursor_pointer()
                    .border_l_1()
                    .border_color(border)
                    .bg(muted.opacity(0.25))
                    .on_mouse_down(
                        MouseButton::Left,
                        cx.listener(|this, ev: &MouseDownEvent, _w, cx| {
                            if let Some(bounds) = this.minimap_bounds
                                && bounds.size.height > px(1.)
                            {
                                let frac = ((ev.position.y - bounds.origin.y) / bounds.size.height)
                                    .clamp(0.0, 0.999);
                                let target_band = (frac * this.block_bands.len() as f32) as usize;
                                if let Some(&(_, _, first_row)) = this.block_bands.get(target_band)
                                {
                                    this.scroll_handle
                                        .scroll_to_item(first_row, ScrollStrategy::Center);
                                    cx.notify();
                                }
                            }
                        }),
                    )
                    .child(
                        canvas(
                            move |bounds, _window, cx| {
                                entity_mm.update(cx, |this, _| {
                                    this.minimap_bounds = Some(bounds);
                                });
                            },
                            move |bounds, _state, window, _cx| {
                                let total = block_bands.len().max(1) as f32;
                                let band_h = bounds.size.height / total;
                                for (i, (kind, is_unres, _)) in block_bands.iter().enumerate() {
                                    let color = match kind {
                                        MergeBlockKind::Unchanged => continue,
                                        MergeBlockKind::AutoOurs
                                        | MergeBlockKind::AutoBothEqual => primary.opacity(0.70),
                                        MergeBlockKind::AutoTheirs => success.opacity(0.70),
                                        MergeBlockKind::Conflict => {
                                            if *is_unres {
                                                danger
                                            } else {
                                                success
                                            }
                                        }
                                    };
                                    let y = bounds.origin.y + band_h * (i as f32);
                                    window.paint_quad(quad(
                                        Bounds {
                                            origin: point(bounds.origin.x + px(3.), y),
                                            size: size(
                                                bounds.size.width - px(6.),
                                                band_h.max(px(4.)),
                                            ),
                                        },
                                        Corners::all(px(0.)),
                                        color,
                                        Edges::all(px(0.)),
                                        Hsla::transparent_black(),
                                        BorderStyle::Solid,
                                    ));
                                }
                            },
                        )
                        .size_full(),
                    );

                let top_area = h_flex()
                    .w_full()
                    .flex_1()
                    .min_h_0()
                    .track_focus(&self.focus_handle)
                    .on_key_down(cx.listener(|this, ev: &KeyDownEvent, _window, cx| {
                        let key = ev.keystroke.key.as_str();
                        let mods = ev.keystroke.modifiers;
                        if (mods.control || mods.platform)
                            && !mods.alt
                            && key.eq_ignore_ascii_case("c")
                        {
                            if this.selection.is_some() {
                                this.copy_selection(cx);
                                cx.stop_propagation();
                            }
                        } else if key.eq_ignore_ascii_case("escape") && this.selection.is_some() {
                            this.selection = None;
                            this.is_dragging_selection = false;
                            cx.notify();
                            cx.stop_propagation();
                        }
                    }))
                    .child(
                        div()
                            .relative()
                            .flex_1()
                            .min_w_0()
                            .h_full()
                            .child(list)
                            .vertical_scrollbar(&self.scroll_handle),
                    )
                    .child(location_pane);

                // ---- Generous Bottom Editable Merged Result Pane ----
                let bottom_area = v_flex()
                    .w_full()
                    .h(px(270.))
                    .flex_shrink_0()
                    .border_t_1()
                    .border_color(border)
                    .child(
                        h_flex()
                            .w_full()
                            .px_3()
                            .py_1()
                            .gap_2()
                            .items_center()
                            .border_b_1()
                            .border_color(border)
                            .bg(muted.opacity(0.32))
                            .child(widgets::section_title("MERGED RESULT", fg))
                            .child(widgets::outline_chip(
                                i18n::tr(lang, "可直接编辑", "Editable"),
                                border,
                                muted_fg,
                            ))
                            .child(div().flex_1())
                            .child(
                                Button::new("mw-reset-result")
                                    .ghost()
                                    .compact()
                                    .icon(widgets::btn_icon("icons/rotate-ccw.svg"))
                                    .label(i18n::tr(lang, "重置结果", "Reset"))
                                    .tooltip(i18n::tr(
                                        lang,
                                        "放弃手工编辑，重新根据各块选择生成合并结果",
                                        "Discard manual edits and regenerate from block selections",
                                    ))
                                    .on_click(cx.listener(|this, _, window, cx| {
                                        this.sync_result_text(window, cx);
                                        cx.notify();
                                    })),
                            ),
                    )
                    .child(
                        div()
                            .flex_1()
                            .min_h_0()
                            .p_2()
                            .child(Textarea::new(&self.result_input).h_full()),
                    );

                v_flex()
                    .flex_1()
                    .min_h_0()
                    .w_full()
                    .child(action_bar)
                    .child(col_headers)
                    .child(top_area)
                    .child(bottom_area)
                    .into_any_element()
            }
        };

        // ---- Fork-style Bottom Footer ----
        let status_text = if let Some((ref msg, _)) = self.notice {
            msg.clone()
        } else if self.doc.kind == ConflictKind::Text {
            if unresolved > 0 {
                match lang {
                    corallum_workspace::AppLanguage::ZhCn => {
                        format!("仍有 {unresolved} 处冲突未解决 · 可点选上方按钮或在底部直接编辑")
                    }
                    corallum_workspace::AppLanguage::EnUs => {
                        format!("{unresolved} unresolved conflict(s) · editing allowed")
                    }
                }
            } else {
                i18n::tr(
                    lang,
                    "全部冲突已解决，点击 Resolve 保存并标记完成",
                    "All conflicts resolved · click Resolve to save",
                )
                .to_string()
            }
        } else {
            String::new()
        };
        let status_is_err = self.notice.as_ref().is_some_and(|(_, is_err)| *is_err);

        let mut footer = h_flex()
            .w_full()
            .flex_shrink_0()
            .px_4()
            .py_2()
            .gap_2()
            .items_center()
            .border_t_1()
            .border_color(border)
            .bg(muted.opacity(0.28))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .truncate()
                    .text_xs()
                    .text_color(if status_is_err { danger } else { muted_fg })
                    .child(status_text),
            );

        if self.doc.kind == ConflictKind::Text {
            footer = footer.child(
                Button::new("mw-resolve")
                    .primary()
                    .compact()
                    .icon(widgets::btn_icon("icons/check.svg"))
                    .loading(self.busy)
                    .label(i18n::tr(lang, "Resolve（保存并解决）", "Resolve"))
                    .tooltip(i18n::tr(
                        lang,
                        "写入合并结果到文件并执行 git add 标记冲突已解决",
                        "Write merged result to disk and run git add to mark resolved",
                    ))
                    .on_click(cx.listener(move |this, _, window, cx| {
                        if this.doc.unresolved_count() > 0 {
                            let count = this.doc.unresolved_count();
                            let msg = match lang {
                                corallum_workspace::AppLanguage::ZhCn => {
                                    format!("仍有 {count} 处冲突未解决，请先选择解决方案。")
                                }
                                corallum_workspace::AppLanguage::EnUs => {
                                    format!("{count} conflict(s) remain unresolved; pick a resolution first.")
                                }
                            };
                            this.notice = Some((msg, true));
                            cx.notify();
                            return;
                        }
                        let content = this.result_input.read(cx).value().to_string();
                        let rel_path = this.path.clone();
                        this.run_resolve_and_close(window, cx, move |runner, root| {
                            let full = root.join(&rel_path);
                            std::fs::write(&full, content.as_bytes()).map_err(|e| e.to_string())?;
                            advanced_ops::mark_resolved(&runner, &root, &rel_path)
                                .map_err(|e| e.to_string())
                        });
                    })),
            );
        }

        footer = footer.child(
            Button::new("mw-cancel")
                .outline()
                .compact()
                .icon(widgets::btn_icon("icons/x.svg"))
                .label(i18n::t(lang, "common.cancel"))
                .tooltip(i18n::tr(
                    lang,
                    "关闭合并窗口（不修改磁盘文件）",
                    "Close merge window without modifying disk files",
                ))
                .on_click(|_, window, _cx| {
                    window.remove_window();
                }),
        );

        root_col.child(body).child(footer)
    }
}

fn render_diff_cell(
    cell: &AlignedCell,
    row_bg: Hsla,
    gutter_bg: Hsla,
    muted_fg: Hsla,
    border: Hsla,
    hl_bg: Hsla,
    right_border: bool,
) -> AnyElement {
    let base = h_flex()
        .flex_1()
        .min_w_0()
        .h_full()
        .bg(row_bg)
        .items_center()
        .when(right_border, |el| el.border_r_1().border_color(border));

    match cell {
        AlignedCell::Ghost => base
            .child(div().w(px(GUTTER_WIDTH)).h_full().flex_shrink_0())
            .child(div().flex_1().h_full())
            .into_any_element(),
        AlignedCell::Line {
            lineno,
            text,
            highlights,
        } => {
            let len = text.len();
            let styles: Vec<(Range<usize>, HighlightStyle)> = highlights
                .iter()
                .filter(|r| {
                    r.start < r.end
                        && r.end <= len
                        && text.is_char_boundary(r.start)
                        && text.is_char_boundary(r.end)
                })
                .map(|r| {
                    (
                        r.clone(),
                        HighlightStyle {
                            background_color: Some(hl_bg),
                            ..Default::default()
                        },
                    )
                })
                .collect();
            let text_el: AnyElement = if styles.is_empty() {
                text.clone().into_any_element()
            } else {
                StyledText::new(text.clone())
                    .with_highlights(styles)
                    .into_any_element()
            };
            base.child(
                div()
                    .w(px(GUTTER_WIDTH))
                    .h_full()
                    .flex_shrink_0()
                    .px_1p5()
                    .bg(gutter_bg)
                    .border_r_1()
                    .border_color(border.opacity(0.5))
                    .flex()
                    .items_center()
                    .justify_end()
                    .text_color(muted_fg)
                    .child(format!("{lineno}")),
            )
            .child(div().flex_1().min_w_0().px_2().truncate().child(text_el))
            .into_any_element()
        }
    }
}

#[allow(clippy::too_many_arguments)]
fn render_pane_cell(
    pane: MergePane,
    row_idx: usize,
    cell: &AlignedCell,
    selection: Option<PaneLineSelection>,
    gutter_bg: Hsla,
    muted: Hsla,
    muted_fg: Hsla,
    border: Hsla,
    primary: Hsla,
    hl_bg: Hsla,
    right_border: bool,
    lang: corallum_workspace::AppLanguage,
    entity: Entity<MergeWindowView>,
    focus_handle: FocusHandle,
) -> AnyElement {
    let is_selected = selection.is_some_and(|s| s.contains(pane, row_idx));
    let has_selection = selection.is_some();
    let e_down = entity.clone();
    let e_move = entity.clone();
    let e_menu = entity;
    let fh_down = focus_handle;
    let cell_is_line = matches!(cell, AlignedCell::Line { .. });
    let single_line_text = match cell {
        AlignedCell::Line { text, .. } => Some(text.clone()),
        AlignedCell::Ghost => None,
    };

    let base = h_flex()
        .id(ElementId::from(format!(
            "mw-cell:{}:{row_idx}",
            pane.label()
        )))
        .relative()
        .flex_1()
        .min_w_0()
        .h_full()
        .items_center()
        .when(right_border, |el| el.border_r_1().border_color(border))
        .when(is_selected, |el| el.bg(primary.opacity(0.20)))
        .when(cell_is_line, |el| el.cursor_text())
        .on_mouse_down(MouseButton::Left, move |ev: &MouseDownEvent, window, cx| {
            fh_down.focus(window, cx);
            e_down.update(cx, |this, cx| {
                if ev.modifiers.shift
                    && let Some(prev) = this.selection
                    && prev.pane == pane
                {
                    this.selection = Some(PaneLineSelection {
                        pane,
                        anchor_row: prev.anchor_row,
                        cursor_row: row_idx,
                    });
                } else {
                    this.selection = Some(PaneLineSelection {
                        pane,
                        anchor_row: row_idx,
                        cursor_row: row_idx,
                    });
                }
                this.is_dragging_selection = true;
                cx.notify();
            });
            cx.stop_propagation();
        })
        .on_mouse_move(move |ev: &MouseMoveEvent, _window, cx| {
            if !ev.dragging() {
                return;
            }
            e_move.update(cx, |this, cx| {
                if !this.is_dragging_selection {
                    return;
                }
                if let Some(prev) = this.selection
                    && prev.pane == pane
                    && prev.cursor_row != row_idx
                {
                    this.selection = Some(PaneLineSelection {
                        pane,
                        anchor_row: prev.anchor_row,
                        cursor_row: row_idx,
                    });
                    cx.notify();
                }
            });
        })
        .context_menu(move |menu, _window, _cx| {
            let e_copy_sel = e_menu.clone();
            let e_copy_all = e_menu.clone();
            let e_clear = e_menu.clone();
            let line_copy = single_line_text.clone();
            let sel_for_pane = selection.filter(|s| s.contains(pane, row_idx));
            let pane_name = pane.label();

            let mut menu = menu;
            if let Some(sel) = sel_for_pane {
                menu = menu.item(
                    PopupMenuItem::new(i18n::tr(lang, "复制选中行", "Copy Selected Lines"))
                        .on_click(move |_, _, cx| {
                            e_copy_sel.update(cx, |this, cx| {
                                this.copy_pane_range(sel.pane, sel.range(), cx);
                            });
                        }),
                );
            } else if let Some(text) = line_copy {
                menu = menu.item(
                    PopupMenuItem::new(i18n::tr(lang, "复制当前行", "Copy Line")).on_click(
                        move |_, _, cx| {
                            cx.write_to_clipboard(ClipboardItem::new_string(text.clone()));
                        },
                    ),
                );
            }
            menu = menu.item(
                PopupMenuItem::new(match lang {
                    corallum_workspace::AppLanguage::ZhCn => format!("复制整列 ({pane_name})"),
                    corallum_workspace::AppLanguage::EnUs => format!("Copy Entire {pane_name}"),
                })
                .on_click(move |_, _, cx| {
                    e_copy_all.update(cx, |this, cx| {
                        this.copy_pane_all(pane, cx);
                    });
                }),
            );
            if has_selection {
                menu = menu.separator().item(
                    PopupMenuItem::new(i18n::tr(lang, "清除选择", "Clear Selection")).on_click(
                        move |_, _, cx| {
                            e_clear.update(cx, |this, cx| {
                                this.selection = None;
                                this.is_dragging_selection = false;
                                cx.notify();
                            });
                        },
                    ),
                );
            }
            menu
        });

    match cell {
        AlignedCell::Ghost => base
            .when(!is_selected, |el| el.bg(muted.opacity(0.42)))
            .child(div().w(px(GUTTER_WIDTH)).h_full().flex_shrink_0())
            .child(div().flex_1().h_full())
            .into_any_element(),
        AlignedCell::Line {
            lineno,
            text,
            highlights,
        } => {
            let len = text.len();
            let styles: Vec<(Range<usize>, HighlightStyle)> = highlights
                .iter()
                .filter(|r| {
                    r.start < r.end
                        && r.end <= len
                        && text.is_char_boundary(r.start)
                        && text.is_char_boundary(r.end)
                })
                .map(|r| {
                    (
                        r.clone(),
                        HighlightStyle {
                            background_color: Some(hl_bg),
                            ..Default::default()
                        },
                    )
                })
                .collect();
            let text_el: AnyElement = if styles.is_empty() {
                text.clone().into_any_element()
            } else {
                StyledText::new(text.clone())
                    .with_highlights(styles)
                    .into_any_element()
            };
            base.when(is_selected, |el| {
                el.child(
                    div()
                        .absolute()
                        .left_0()
                        .top_0()
                        .bottom_0()
                        .w(px(2.))
                        .bg(primary),
                )
            })
            .child(
                div()
                    .w(px(GUTTER_WIDTH))
                    .h_full()
                    .flex_shrink_0()
                    .px_1p5()
                    .bg(if is_selected {
                        primary.opacity(0.24)
                    } else {
                        gutter_bg
                    })
                    .border_r_1()
                    .border_color(border.opacity(0.5))
                    .flex()
                    .items_center()
                    .justify_end()
                    .text_color(muted_fg)
                    .child(format!("{lineno}")),
            )
            .child(div().flex_1().min_w_0().px_2().truncate().child(text_el))
            .into_any_element()
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{
        AlignedCell, AlignedRow, MergeBlockKind, MergePane, PaneLineSelection, extract_pane_lines,
    };

    fn line_cell(lineno: usize, text: &str) -> AlignedCell {
        AlignedCell::Line {
            lineno,
            text: text.to_string(),
            highlights: Vec::new(),
        }
    }

    fn make_row(ours: AlignedCell, base: AlignedCell, theirs: AlignedCell) -> AlignedRow {
        AlignedRow {
            block_index: 0,
            block_kind: MergeBlockKind::Conflict,
            ours,
            base,
            theirs,
        }
    }

    #[test]
    fn extract_pane_lines_skips_ghosts_and_handles_reversed_range() {
        let rows = vec![
            make_row(
                line_cell(1, "ours-1"),
                line_cell(1, "base-1"),
                line_cell(1, "theirs-1"),
            ),
            make_row(
                AlignedCell::Ghost,
                line_cell(2, "base-2"),
                AlignedCell::Ghost,
            ),
            make_row(
                line_cell(2, "ours-2"),
                AlignedCell::Ghost,
                line_cell(2, "theirs-2"),
            ),
        ];

        let sel = PaneLineSelection {
            pane: MergePane::Ours,
            anchor_row: 2,
            cursor_row: 0,
        };
        assert!(sel.contains(MergePane::Ours, 1));
        assert!(!sel.contains(MergePane::Base, 1));

        let (text, count) = extract_pane_lines(&rows, sel.pane, sel.range());
        assert_eq!(count, 2);
        assert_eq!(text, "ours-1\nours-2");

        let (ghost_text, ghost_count) = extract_pane_lines(&rows, MergePane::Theirs, 1..=1);
        assert_eq!(ghost_count, 0);
        assert_eq!(ghost_text, "");

        let (empty_text, empty_count) = extract_pane_lines(&[], MergePane::Ours, 0..=2);
        assert_eq!(empty_count, 0);
        assert_eq!(empty_text, "");

        let sel = PaneLineSelection {
            pane: MergePane::Ours,
            anchor_row: 2,
            cursor_row: 0,
        };
        assert_eq!(sel.range(), 0..=2);
        assert!(sel.contains(MergePane::Ours, 1));
        assert!(!sel.contains(MergePane::Theirs, 1));
        assert_eq!(MergePane::Ours.label(), "OURS");
        assert_eq!(MergePane::Base.label(), "BASE");
        assert_eq!(MergePane::Theirs.label(), "THEIRS");
    }
}
