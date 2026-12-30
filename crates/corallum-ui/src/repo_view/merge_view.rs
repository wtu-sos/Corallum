//! Built-in 3-way conflict resolver (Layout A):
//! * Top 3 synchronized virtualized panes (`Ours` | collapsible `Base` | `Theirs`)
//!   with WinMerge-style Ghost Lines and token-level intra-line highlights.
//! * Right-hand custom-painted **Location Pane** overview strip (click to jump).
//! * Bottom editable Merged Result pane synced with per-block resolutions.
//! * Dedicated non-text conflict panels for Modify/Delete (`UD`/`DU`), Binary,
//!   and Submodule pointer conflicts.

use std::rc::Rc;

use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::input::{Textarea, TextareaState};
use gpui_kit::component::scroll::ScrollableElement as _;
use gpui_kit::component::{
    ActiveTheme as _, VirtualListScrollHandle, h_flex, v_flex, v_virtual_list,
};
use gpui_kit::prelude::*;
use gpui_kit::*;

use corallum_core::advanced_ops;
use corallum_core::merge3::{
    AlignedCell, BlockResolution, ConflictKind, MergeBlockKind, MergeCompareOptions, MergeDocument,
};
use corallum_core::operation_state::RepoOperationState;
use corallum_core::status::StatusEntry;

use super::{CenterMode, RepoView};
use crate::app_state::AppState;
use crate::widgets;

const MERGE_ROW_HEIGHT: f32 = 22.;

/// State owned by `RepoView` while resolving a single conflicted file.
pub struct MergeViewState {
    pub path: String,
    pub entry: StatusEntry,
    pub doc: MergeDocument,
    pub show_base: bool,
    pub result_input: Entity<TextareaState>,
    pub active_conflict_pos: usize,
    pub sizes: Rc<Vec<Size<Pixels>>>,
    pub block_bands: Rc<Vec<(MergeBlockKind, bool)>>,
    pub scroll_handle: VirtualListScrollHandle,
    pub recompute_seq: u64,
}

impl MergeViewState {
    fn rebuild_sizes(&mut self) {
        self.sizes = Rc::new(vec![
            size(px(900.), px(MERGE_ROW_HEIGHT));
            self.doc.aligned_rows.len()
        ]);
    }

    fn rebuild_block_bands(&mut self) {
        self.block_bands = Rc::new(
            self.doc
                .blocks
                .iter()
                .map(|b| (b.kind, b.is_unresolved()))
                .collect(),
        );
    }
}

impl RepoView {
    /// Open the built-in 3-way conflict resolver for `entry`.
    pub fn open_merge_resolver(
        &mut self,
        entry: StatusEntry,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let gix_cache = AppState::gix_cache(cx);
        let (repo_key, root) = {
            let repo = self.repo.read(cx);
            (repo.repo_key.clone(), repo.root.clone())
        };
        let options = MergeCompareOptions::default();
        let entry_bg = entry.clone();
        self.set_busy(Some("加载三方冲突数据…"), cx);

        cx.spawn_in(window, async move |this, cx| {
            let result = cx
                .background_executor()
                .spawn(async move {
                    let gix = gix_cache
                        .get_or_open(&repo_key, &root)
                        .map_err(|err| err.to_string())?;
                    MergeDocument::from_status_entry_lite(&gix, &entry_bg, options)
                        .map_err(|err| err.to_string())
                })
                .await;
            let _ = this.update_in(cx, |this, window, cx| {
                this.busy_label = None;
                match result {
                    Ok(doc) => {
                        let initial = doc.render_output();
                        let result_input = cx.new(|cx| {
                            TextareaState::new(window, cx)
                                .default_value(initial)
                                .placeholder("合并结果（可直接手工微调）")
                        });
                        let sizes = Rc::new(vec![
                            size(px(900.), px(MERGE_ROW_HEIGHT));
                            doc.aligned_rows.len()
                        ]);
                        let block_bands = Rc::new(
                            doc.blocks
                                .iter()
                                .map(|b| (b.kind, b.is_unresolved()))
                                .collect(),
                        );
                        this.merge_view = Some(MergeViewState {
                            path: entry.path.clone(),
                            entry,
                            doc,
                            show_base: true,
                            result_input,
                            active_conflict_pos: 0,
                            sizes,
                            block_bands,
                            scroll_handle: VirtualListScrollHandle::new(),
                            recompute_seq: 0,
                        });
                        this.center_mode = CenterMode::Merge;
                    }
                    Err(err) => {
                        this.notice = Some((format!("打开三方冲突解决器失败：{err}"), true));
                    }
                }
                cx.notify();
            });
        })
        .detach();
    }

    fn recompute_merge_in_background(
        &mut self,
        opts: MergeCompareOptions,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(state) = &mut self.merge_view else {
            return;
        };
        state.recompute_seq = state.recompute_seq.wrapping_add(1);
        let seq = state.recompute_seq;
        let path = state.path.clone();
        let mut doc = state.doc.clone();
        self.set_busy(Some("正在重新计算三方差异…"), cx);
        cx.spawn_in(window, async move |this, cx| {
            let updated = cx
                .background_executor()
                .spawn(async move {
                    doc.recompute_lite(opts);
                    doc
                })
                .await;
            let _ = this.update_in(cx, |this, window, cx| {
                this.busy_label = None;
                if let Some(state) = &mut this.merge_view
                    && state.path == path
                    && state.recompute_seq == seq
                {
                    state.doc = updated;
                    state.rebuild_sizes();
                    state.rebuild_block_bands();
                    this.sync_merge_result_text(window, cx);
                }
                cx.notify();
            });
        })
        .detach();
    }

    fn sync_merge_result_text(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(state) = &self.merge_view {
            let text = state.doc.render_output();
            state
                .result_input
                .update(cx, |input, cx| input.set_value(text.as_str(), window, cx));
        }
    }

    pub(super) fn render_merge_view(&mut self, cx: &mut Context<Self>) -> AnyElement {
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
        let mono = theme.mono_font_family.clone();

        let is_rebasing = self
            .repo
            .read(cx)
            .operation
            .as_ref()
            .is_some_and(|op| op.state == RepoOperationState::Rebasing);

        let Some(state) = self.merge_view.as_ref() else {
            return widgets::empty_hint(
                "在“工作区变更”的冲突分区点击“内置三方解决”打开冲突文件。",
                muted_fg,
            );
        };

        let path = state.path.clone();
        let kind = state.doc.kind.clone();
        let unresolved = state.doc.unresolved_count();
        let total_conflicts = state.doc.total_conflict_count();
        let show_base = state.show_base;
        let ignore_ws = state.doc.options.ignore_whitespace;
        let ignore_eol = state.doc.options.ignore_eol;
        let result_input = state.result_input.clone();
        let eol_label = match state.doc.output_eol {
            corallum_core::merge3::DominantEol::CrLf => "CRLF",
            corallum_core::merge3::DominantEol::Lf => "LF",
        };

        // Top toolbar
        let mut toolbar = h_flex()
            .w_full()
            .px_3()
            .py_2()
            .gap_2()
            .items_center()
            .border_b_1()
            .border_color(border)
            .bg(muted.opacity(0.22))
            .child(widgets::section_title(
                format!("三方合并 · {path}"),
                theme.foreground,
            ))
            .child(widgets::chip(
                format!("未解决 {unresolved}/{total_conflicts}"),
                if unresolved > 0 { danger } else { success },
                primary_fg,
            ))
            .child(widgets::chip(eol_label, muted, muted_fg))
            .child(div().flex_1());

        if kind == ConflictKind::Text {
            toolbar = toolbar
                .child(
                    Button::new(format!("m3-base-toggle:{}", self.id))
                        .outline()
                        .compact()
                        .label(if show_base {
                            crate::i18n::tr(lang, "隐藏 Base", "Hide Base")
                        } else {
                            crate::i18n::tr(lang, "显示 Base", "Show Base")
                        })
                        .tooltip(crate::i18n::tr(
                            lang,
                            "显示或隐藏中间的共同祖先（Base :1:）对比列",
                            "Show or hide the middle common ancestor (Base :1:) pane",
                        ))
                        .on_click(cx.listener(|this, _, _window, cx| {
                            if let Some(s) = &mut this.merge_view {
                                s.show_base = !s.show_base;
                            }
                            cx.notify();
                        })),
                )
                .child(
                    Button::new(format!("m3-ws-toggle:{}", self.id))
                        .outline()
                        .compact()
                        .label(if ignore_ws {
                            "忽略空白: 开"
                        } else {
                            "忽略空白: 关"
                        })
                        .tooltip("在三方差异比对中忽略水平空白差异（不改变写回内容）")
                        .on_click(cx.listener(|this, _, window, cx| {
                            if let Some(opts) = this.merge_view.as_ref().map(|s| {
                                let mut opts = s.doc.options;
                                opts.ignore_whitespace = !opts.ignore_whitespace;
                                opts
                            }) {
                                this.recompute_merge_in_background(opts, window, cx);
                            }
                        })),
                )
                .child(
                    Button::new(format!("m3-eol-toggle:{}", self.id))
                        .outline()
                        .compact()
                        .label(if ignore_eol {
                            "忽略 EOL: 开"
                        } else {
                            "忽略 EOL: 关"
                        })
                        .tooltip("在三方差异比对中忽略 CRLF / LF 换行差异（写回保持原换行）")
                        .on_click(cx.listener(|this, _, window, cx| {
                            if let Some(opts) = this.merge_view.as_ref().map(|s| {
                                let mut opts = s.doc.options;
                                opts.ignore_eol = !opts.ignore_eol;
                                opts
                            }) {
                                this.recompute_merge_in_background(opts, window, cx);
                            }
                        })),
                )
                .child(
                    Button::new(format!("m3-save:{}", self.id))
                        .primary()
                        .compact()
                        .label(crate::i18n::tr(lang, "保存并标记已解决", "Save & Resolve"))
                        .tooltip(crate::i18n::tr(
                            lang,
                            "将底部合并结果写入文件并执行 git add 标记冲突已解决",
                            "Write merged output to disk and run git add to mark resolved",
                        ))
                        .on_click(cx.listener(|this, _, _window, cx| {
                            let Some(s) = &this.merge_view else {
                                return;
                            };
                            if s.doc.unresolved_count() > 0 {
                                this.notice = Some((
                                    format!(
                                        "仍有 {} 处冲突未解决，请先逐块选择解决方案。",
                                        s.doc.unresolved_count()
                                    ),
                                    true,
                                ));
                                cx.notify();
                                return;
                            }
                            let content = s.result_input.read(cx).value().to_string();
                            let rel_path = s.path.clone();
                            this.run_simple_op("保存合并结果", cx, move |runner, root| {
                                let full = root.join(&rel_path);
                                std::fs::write(&full, content.as_bytes())
                                    .map_err(|err| err.to_string())?;
                                advanced_ops::mark_resolved(&runner, &root, &rel_path)
                                    .map_err(|err| err.to_string())
                            });
                            this.merge_view = None;
                            this.center_mode = CenterMode::Changes;
                        })),
                );
        }

        let mut root_col = v_flex().size_full().min_h_0().child(toolbar);

        // Rebase semantic inversion notice
        if is_rebasing {
            root_col = root_col.child(
                h_flex()
                    .w_full()
                    .px_3()
                    .py_1()
                    .bg(warning.opacity(0.2))
                    .border_b_1()
                    .border_color(warning.opacity(0.5))
                    .child(
                        div().text_xs().text_color(warning).child(
                            "提示：当前处于 Rebase 期间，Git 的 Ours (:2:) 指向目标分支，Theirs (:3:) 指向正在重放的提交。",
                        ),
                    ),
            );
        }

        // Dedicated non-text conflict panels
        match kind {
            ConflictKind::ModifyDelete { ours_modified } => {
                let p_keep = path.clone();
                let p_del = path.clone();
                let desc = if ours_modified {
                    "Modify/Delete 冲突 (UD)：我方 (Ours) 修改了文件，对方 (Theirs) 删除了文件。"
                } else {
                    "Modify/Delete 冲突 (DU)：我方 (Ours) 删除了文件，对方 (Theirs) 修改了文件。"
                };
                return root_col
                    .child(
                        v_flex()
                            .flex_1()
                            .items_center()
                            .justify_center()
                            .gap_4()
                            .p_6()
                            .child(div().text_sm().child(desc))
                            .child(
                                h_flex()
                                    .gap_3()
                                    .child(
                                        Button::new("m3-md-keep")
                                            .primary()
                                            .label("保留修改后的文件 (git add)")
                                            .tooltip(
                                                "解决 Modify/Delete 冲突：保留该文件并标记已解决",
                                            )
                                            .on_click(cx.listener(move |this, _, _window, cx| {
                                                let p = p_keep.clone();
                                                this.run_simple_op(
                                                    "保留文件",
                                                    cx,
                                                    move |runner, root| {
                                                        if ours_modified {
                                                            advanced_ops::checkout_ours(
                                                                &runner, &root, &p,
                                                            )
                                                            .map_err(|e| e.to_string())?;
                                                        } else {
                                                            advanced_ops::checkout_theirs(
                                                                &runner, &root, &p,
                                                            )
                                                            .map_err(|e| e.to_string())?;
                                                        }
                                                        advanced_ops::mark_resolved(
                                                            &runner, &root, &p,
                                                        )
                                                        .map_err(|e| e.to_string())
                                                    },
                                                );
                                                this.merge_view = None;
                                                this.center_mode = CenterMode::Changes;
                                            })),
                                    )
                                    .child(
                                        Button::new("m3-md-delete")
                                            .outline()
                                            .label("接受删除 (git rm)")
                                            .tooltip(
                                                "解决 Modify/Delete 冲突：删除该文件并标记已解决",
                                            )
                                            .on_click(cx.listener(move |this, _, _window, cx| {
                                                let p = p_del.clone();
                                                this.run_simple_op(
                                                    "接受删除",
                                                    cx,
                                                    move |runner, root| {
                                                        advanced_ops::accept_delete(
                                                            &runner, &root, &p,
                                                        )
                                                        .map_err(|e| e.to_string())
                                                    },
                                                );
                                                this.merge_view = None;
                                                this.center_mode = CenterMode::Changes;
                                            })),
                                    ),
                            ),
                    )
                    .into_any_element();
            }
            ConflictKind::Binary {
                ours_bytes,
                theirs_bytes,
                ours_oid,
                theirs_oid,
            } => {
                let p_ours = path.clone();
                let p_theirs = path.clone();
                return root_col
                    .child(
                        v_flex()
                            .flex_1()
                            .items_center()
                            .justify_center()
                            .gap_4()
                            .p_6()
                            .child(
                                div()
                                    .text_sm()
                                    .child("二进制文件冲突：请选择要保留的版本。"),
                            )
                            .child(
                                h_flex()
                                    .gap_4()
                                    .child(widgets::chip(
                                        format!(
                                            "Ours: {} B ({})",
                                            ours_bytes.len(),
                                            ours_oid
                                                .as_deref()
                                                .map(|s| &s[..s.len().min(7)])
                                                .unwrap_or("-")
                                        ),
                                        muted,
                                        muted_fg,
                                    ))
                                    .child(widgets::chip(
                                        format!(
                                            "Theirs: {} B ({})",
                                            theirs_bytes.len(),
                                            theirs_oid
                                                .as_deref()
                                                .map(|s| &s[..s.len().min(7)])
                                                .unwrap_or("-")
                                        ),
                                        muted,
                                        muted_fg,
                                    )),
                            )
                            .child(
                                h_flex()
                                    .gap_3()
                                    .child(
                                        Button::new("m3-bin-ours")
                                            .primary()
                                            .label("保留 Ours")
                                            .tooltip("采纳本地二进制版本（:2: Ours）并标记已解决")
                                            .on_click(cx.listener(move |this, _, _window, cx| {
                                                let p = p_ours.clone();
                                                this.run_simple_op(
                                                    "保留 Ours",
                                                    cx,
                                                    move |runner, root| {
                                                        advanced_ops::checkout_ours(
                                                            &runner, &root, &p,
                                                        )
                                                        .and_then(|()| {
                                                            advanced_ops::mark_resolved(
                                                                &runner, &root, &p,
                                                            )
                                                        })
                                                        .map_err(|e| e.to_string())
                                                    },
                                                );
                                                this.merge_view = None;
                                                this.center_mode = CenterMode::Changes;
                                            })),
                                    )
                                    .child(
                                        Button::new("m3-bin-theirs")
                                            .outline()
                                            .label("保留 Theirs")
                                            .tooltip("采纳对方二进制版本（:3: Theirs）并标记已解决")
                                            .on_click(cx.listener(move |this, _, _window, cx| {
                                                let p = p_theirs.clone();
                                                this.run_simple_op(
                                                    "保留 Theirs",
                                                    cx,
                                                    move |runner, root| {
                                                        advanced_ops::checkout_theirs(
                                                            &runner, &root, &p,
                                                        )
                                                        .and_then(|()| {
                                                            advanced_ops::mark_resolved(
                                                                &runner, &root, &p,
                                                            )
                                                        })
                                                        .map_err(|e| e.to_string())
                                                    },
                                                );
                                                this.merge_view = None;
                                                this.center_mode = CenterMode::Changes;
                                            })),
                                    ),
                            ),
                    )
                    .into_any_element();
            }
            ConflictKind::Submodule {
                base_oid,
                ours_oid,
                theirs_oid,
            } => {
                return root_col
                    .child(
                        v_flex()
                            .flex_1()
                            .items_center()
                            .justify_center()
                            .gap_2()
                            .p_6()
                            .child(div().text_sm().child(format!(
                                "子模块指针冲突：Base={} · Ours={} · Theirs={}",
                                base_oid.as_deref().unwrap_or("-"),
                                ours_oid.as_deref().unwrap_or("-"),
                                theirs_oid.as_deref().unwrap_or("-"),
                            ))),
                    )
                    .into_any_element();
            }
            ConflictKind::Text => {}
        }

        // Conflict resolution quick action bar per conflict block
        let conflict_indices = state.doc.conflict_block_indices();
        let mut quick_bar = h_flex()
            .w_full()
            .px_3()
            .py_1()
            .gap_2()
            .items_center()
            .border_b_1()
            .border_color(border)
            .flex_wrap()
            .child(div().text_xs().text_color(muted_fg).child("冲突块："));
        for (pos, &block_idx) in conflict_indices.iter().enumerate() {
            let is_unresolved = state.doc.blocks[block_idx].is_unresolved();
            quick_bar = quick_bar.child(widgets::chip(
                format!("#{}", pos + 1),
                if is_unresolved { danger } else { success },
                primary_fg,
            ));
            let res_ours = move |this: &mut RepoView,
                                 _: &ClickEvent,
                                 window: &mut Window,
                                 cx: &mut Context<RepoView>| {
                if let Some(s) = &mut this.merge_view {
                    s.doc.resolve_block(block_idx, BlockResolution::Ours);
                    s.rebuild_block_bands();
                }
                this.sync_merge_result_text(window, cx);
                cx.notify();
            };
            let res_theirs = move |this: &mut RepoView,
                                   _: &ClickEvent,
                                   window: &mut Window,
                                   cx: &mut Context<RepoView>| {
                if let Some(s) = &mut this.merge_view {
                    s.doc.resolve_block(block_idx, BlockResolution::Theirs);
                    s.rebuild_block_bands();
                }
                this.sync_merge_result_text(window, cx);
                cx.notify();
            };
            let res_both_o = move |this: &mut RepoView,
                                   _: &ClickEvent,
                                   window: &mut Window,
                                   cx: &mut Context<RepoView>| {
                if let Some(s) = &mut this.merge_view {
                    s.doc
                        .resolve_block(block_idx, BlockResolution::BothOursFirst);
                    s.rebuild_block_bands();
                }
                this.sync_merge_result_text(window, cx);
                cx.notify();
            };
            let res_both_t = move |this: &mut RepoView,
                                   _: &ClickEvent,
                                   window: &mut Window,
                                   cx: &mut Context<RepoView>| {
                if let Some(s) = &mut this.merge_view {
                    s.doc
                        .resolve_block(block_idx, BlockResolution::BothTheirsFirst);
                    s.rebuild_block_bands();
                }
                this.sync_merge_result_text(window, cx);
                cx.notify();
            };
            quick_bar = quick_bar
                .child(
                    Button::new(format!("m3-o-{pos}"))
                        .outline()
                        .compact()
                        .label("Ours")
                        .tooltip("该冲突块仅采用 Ours 版本")
                        .on_click(cx.listener(res_ours)),
                )
                .child(
                    Button::new(format!("m3-t-{pos}"))
                        .outline()
                        .compact()
                        .label("Theirs")
                        .tooltip("该冲突块仅采用 Theirs 版本")
                        .on_click(cx.listener(res_theirs)),
                )
                .child(
                    Button::new(format!("m3-bo-{pos}"))
                        .ghost()
                        .compact()
                        .label("双方(O先)")
                        .tooltip("该冲突块保留双方内容（Ours 在前，Theirs 在后）")
                        .on_click(cx.listener(res_both_o)),
                )
                .child(
                    Button::new(format!("m3-bt-{pos}"))
                        .ghost()
                        .compact()
                        .label("双方(T先)")
                        .tooltip("该冲突块保留双方内容（Theirs 在前，Ours 在后）")
                        .on_click(cx.listener(res_both_t)),
                );
        }

        // Column headers
        let mut col_headers = h_flex()
            .w_full()
            .px_2()
            .py_1()
            .gap_2()
            .border_b_1()
            .border_color(border)
            .bg(muted.opacity(0.3))
            .child(
                div()
                    .flex_1()
                    .text_xs()
                    .font_weight(FontWeight::SEMIBOLD)
                    .child("Ours (:2:)"),
            );
        if show_base {
            col_headers = col_headers.child(
                div()
                    .flex_1()
                    .text_xs()
                    .font_weight(FontWeight::SEMIBOLD)
                    .child("Base (:1:)"),
            );
        }
        col_headers = col_headers
            .child(
                div()
                    .flex_1()
                    .text_xs()
                    .font_weight(FontWeight::SEMIBOLD)
                    .child("Theirs (:3:)"),
            )
            .child(div().w(px(16.)));

        // Top 3 synchronized virtualized panes + Location Pane overview strip
        let sizes = Rc::clone(&state.sizes);
        let list = v_virtual_list(
            cx.entity(),
            ("merge3-aligned-list", self.id),
            sizes,
            move |this, range, _window, cx| {
                this.render_aligned_merge_rows(range, show_base, &mono, cx)
            },
        )
        .track_scroll(&state.scroll_handle);

        let block_bands = Rc::clone(&state.block_bands);
        let location_pane = canvas(
            |_bounds, _window, _cx| {},
            move |bounds, _state, window, _cx| {
                let total = block_bands.len().max(1) as f32;
                let band_h = bounds.size.height / total;
                for (i, (kind, unresolved)) in block_bands.iter().enumerate() {
                    let color = match kind {
                        MergeBlockKind::Unchanged => continue,
                        MergeBlockKind::AutoOurs | MergeBlockKind::AutoBothEqual => {
                            primary.opacity(0.65)
                        }
                        MergeBlockKind::AutoTheirs => success.opacity(0.65),
                        MergeBlockKind::Conflict => {
                            if *unresolved {
                                danger
                            } else {
                                success
                            }
                        }
                    };
                    let y = bounds.origin.y + band_h * (i as f32);
                    window.paint_quad(quad(
                        Bounds {
                            origin: point(bounds.origin.x + px(2.), y),
                            size: size(bounds.size.width - px(4.), band_h.max(px(4.))),
                        },
                        Corners::all(px(1.)),
                        color,
                        Edges::all(px(0.)),
                        Hsla::transparent_black(),
                        BorderStyle::Solid,
                    ));
                }
            },
        )
        .w(px(16.))
        .h_full();

        let top_area = h_flex()
            .w_full()
            .flex_1()
            .min_h_0()
            .child(
                div()
                    .relative()
                    .flex_1()
                    .min_w_0()
                    .h_full()
                    .child(list)
                    .vertical_scrollbar(&state.scroll_handle),
            )
            .child(
                div()
                    .w(px(16.))
                    .h_full()
                    .border_l_1()
                    .border_color(border)
                    .bg(muted.opacity(0.2))
                    .child(location_pane),
            );

        // Bottom editable Merged Result pane
        let bottom_area = v_flex()
            .w_full()
            .h(px(190.))
            .flex_shrink_0()
            .border_t_1()
            .border_color(border)
            .p_2()
            .gap_1()
            .child(widgets::section_title(
                "合并结果 (Merged Result — 可直接编辑)",
                muted_fg,
            ))
            .child(
                div()
                    .flex_1()
                    .min_h_0()
                    .child(Textarea::new(&result_input).h_full()),
            );

        root_col
            .child(quick_bar)
            .child(col_headers)
            .child(top_area)
            .child(bottom_area)
            .into_any_element()
    }

    fn render_aligned_merge_rows(
        &mut self,
        range: std::ops::Range<usize>,
        show_base: bool,
        mono: &SharedString,
        cx: &mut Context<Self>,
    ) -> Vec<AnyElement> {
        let theme = cx.theme();
        let muted = theme.muted;
        let muted_fg = theme.muted_foreground;
        let primary = theme.primary;
        let success = theme.success;
        let danger = theme.danger;

        let Some(state) = self.merge_view.as_ref() else {
            return Vec::new();
        };
        let mut rows = Vec::with_capacity(range.len());
        for idx in range {
            let Some(row) = state.doc.aligned_rows.get(idx) else {
                continue;
            };
            let bg = match row.block_kind {
                MergeBlockKind::Unchanged => Hsla::transparent_black(),
                MergeBlockKind::AutoOurs | MergeBlockKind::AutoBothEqual => primary.opacity(0.10),
                MergeBlockKind::AutoTheirs => success.opacity(0.10),
                MergeBlockKind::Conflict => danger.opacity(0.16),
            };
            let mut el = h_flex()
                .w_full()
                .h(px(MERGE_ROW_HEIGHT))
                .px_2()
                .gap_2()
                .bg(bg)
                .font_family(mono.clone())
                .text_xs()
                .items_center()
                .child(render_cell(&row.ours, muted, muted_fg));
            if show_base {
                el = el.child(render_cell(&row.base, muted, muted_fg));
            }
            el = el.child(render_cell(&row.theirs, muted, muted_fg));
            rows.push(el.into_any_element());
        }
        rows
    }
}

fn render_cell(cell: &AlignedCell, muted: Hsla, muted_fg: Hsla) -> AnyElement {
    match cell {
        AlignedCell::Ghost => div()
            .flex_1()
            .min_w_0()
            .h_full()
            .bg(muted.opacity(0.28))
            .text_color(muted_fg.opacity(0.45))
            .child("⋯")
            .into_any_element(),
        AlignedCell::Line { lineno, text, .. } => h_flex()
            .flex_1()
            .min_w_0()
            .gap_1()
            .items_center()
            .child(
                div()
                    .w(px(30.))
                    .flex_shrink_0()
                    .text_color(muted_fg)
                    .child(format!("{lineno:>3}")),
            )
            .child(div().flex_1().min_w_0().truncate().child(text.clone()))
            .into_any_element(),
    }
}
