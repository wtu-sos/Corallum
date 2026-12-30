//! Inspector secondary tabs: cross-rename File History (`--follow -M`),
//! drillable Blame (`--porcelain`), and `gix`-backed Commit File Tree browser.

use std::path::PathBuf;
use std::time::Duration;

use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::input::Input;
use gpui_kit::component::scroll::ScrollableElement as _;
use gpui_kit::component::{ActiveTheme as _, h_flex, v_flex};
use gpui_kit::prelude::*;
use gpui_kit::*;

use corallum_core::blame;
use corallum_core::tree::{
    self, DEFAULT_MAX_BLOB_BYTES, DEFAULT_MAX_SEARCH_ENTRIES, DEFAULT_MAX_SEARCH_RESULTS,
    TreeEntry, TreeEntryKind,
};

use super::{DiffSelection, InspectorMode, RepoView, format_timestamp};
use crate::app_state::AppState;
use crate::dialogs;
use crate::widgets;

impl RepoView {
    /// Open and load File History for `rel_path`.
    pub fn open_file_history(&mut self, rel_path: String, cx: &mut Context<Self>) {
        self.inspector_mode = InspectorMode::FileHistory;
        self.history_path = Some(rel_path.clone());
        self.history_loading = true;
        self.history_entries.clear();
        let runner = AppState::runner(cx);
        let root = self.repo.read(cx).root.clone();
        cx.spawn(async move |this, cx| {
            let result = cx
                .background_executor()
                .spawn(async move {
                    blame::file_history(&runner, &root, &rel_path, 100)
                        .map_err(|err| err.to_string())
                })
                .await;
            let _ = this.update(cx, |this, cx| {
                this.history_loading = false;
                match result {
                    Ok(entries) => this.history_entries = entries,
                    Err(err) => this.notice = Some((format!("读取文件历史失败：{err}"), true)),
                }
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    /// Open and load Blame for `rel_path` at optional `rev`.
    pub fn open_blame(
        &mut self,
        rel_path: String,
        rev: Option<String>,
        push_stack: bool,
        cx: &mut Context<Self>,
    ) {
        if push_stack && let Some(prev_path) = self.blame_path.clone() {
            self.blame_stack.push((prev_path, self.blame_rev.clone()));
        } else if !push_stack {
            self.blame_stack.clear();
        }
        self.inspector_mode = InspectorMode::Blame;
        self.blame_path = Some(rel_path.clone());
        self.blame_rev = rev.clone();
        self.blame_loading = true;
        self.blame_lines.clear();

        let runner = AppState::runner(cx);
        let root = self.repo.read(cx).root.clone();
        cx.spawn(async move |this, cx| {
            let result = cx
                .background_executor()
                .spawn(async move {
                    blame::file_blame(&runner, &root, &rel_path, rev.as_deref())
                        .map_err(|err| err.to_string())
                })
                .await;
            let _ = this.update(cx, |this, cx| {
                this.blame_loading = false;
                match result {
                    Ok(lines) => this.blame_lines = lines,
                    Err(err) => this.notice = Some((format!("读取 Blame 失败：{err}"), true)),
                }
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    /// Browse directory `dir_path` inside `commit_oid` using `gix`.
    pub fn load_tree_dir(&mut self, commit_oid: String, dir_path: String, cx: &mut Context<Self>) {
        self.inspector_mode = InspectorMode::Tree;
        self.tree_dir = dir_path.clone();
        self.tree_loading = true;
        self.tree_preview = None;
        self.tree_preview_text = None;
        self.tree_search_timer = None;
        self.tree_search_seq = self.tree_search_seq.wrapping_add(1);
        self.tree_search_results = None;
        self.tree_search_truncated = false;
        self.tree_search_loading = false;
        let gix_cache = AppState::gix_cache(cx);
        let key = self.repo.read(cx).repo_key.clone();
        let root = self.repo.read(cx).root.clone();
        let active_query = self.tree_search_query.clone();
        let commit_oid_bg = commit_oid.clone();
        let dir_path_bg = dir_path.clone();
        cx.spawn(async move |this, cx| {
            let result = cx
                .background_executor()
                .spawn(async move {
                    let gix = gix_cache
                        .get_or_open(&key, &root)
                        .map_err(|err| err.to_string())?;
                    tree::list_tree_entries(&gix, &commit_oid_bg, &dir_path_bg)
                        .map_err(|err| err.to_string())
                })
                .await;
            let _ = this.update(cx, |this, cx| {
                this.tree_loading = false;
                match result {
                    Ok(entries) => this.tree_entries = entries,
                    Err(err) => this.notice = Some((format!("读取文件树失败：{err}"), true)),
                }
                cx.notify();
            });
        })
        .detach();
        if !active_query.is_empty() {
            self.schedule_tree_search(commit_oid, dir_path, active_query, cx);
        }
        cx.notify();
    }

    pub(super) fn on_tree_filter_changed(&mut self, cx: &mut Context<Self>) {
        let query = self.tree_filter_input.read(cx).value().trim().to_string();
        if query == self.tree_search_query {
            return;
        }
        self.tree_search_query = query.clone();
        self.tree_search_timer = None;
        self.tree_search_seq = self.tree_search_seq.wrapping_add(1);
        self.tree_search_results = None;
        self.tree_search_truncated = false;
        if query.is_empty() {
            self.tree_search_loading = false;
            cx.notify();
            return;
        }
        if let Some(commit_oid) = self.selected_commit.clone() {
            let dir_path = self.tree_dir.clone();
            self.schedule_tree_search(commit_oid, dir_path, query, cx);
        } else {
            self.tree_search_loading = false;
        }
        cx.notify();
    }

    pub(super) fn clear_tree_filter(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.tree_search_query.clear();
        self.tree_search_timer = None;
        self.tree_search_seq = self.tree_search_seq.wrapping_add(1);
        self.tree_search_results = None;
        self.tree_search_truncated = false;
        self.tree_search_loading = false;
        self.tree_filter_input
            .update(cx, |input, cx| input.set_value("", window, cx));
        cx.notify();
    }

    fn schedule_tree_search(
        &mut self,
        commit_oid: String,
        dir_path: String,
        query: String,
        cx: &mut Context<Self>,
    ) {
        self.tree_search_seq = self.tree_search_seq.wrapping_add(1);
        let seq = self.tree_search_seq;
        self.tree_search_loading = true;
        let gix_cache = AppState::gix_cache(cx);
        let key = self.repo.read(cx).repo_key.clone();
        let root = self.repo.read(cx).root.clone();
        self.tree_search_timer = Some(cx.spawn(async move |this, cx| {
            cx.background_executor()
                .timer(Duration::from_millis(120))
                .await;
            let result = cx
                .background_executor()
                .spawn(async move {
                    let gix = gix_cache
                        .get_or_open(&key, &root)
                        .map_err(|err| err.to_string())?;
                    tree::search_tree_entries(
                        &gix,
                        &commit_oid,
                        &dir_path,
                        &query,
                        DEFAULT_MAX_SEARCH_RESULTS,
                        DEFAULT_MAX_SEARCH_ENTRIES,
                    )
                    .map_err(|err| err.to_string())
                })
                .await;
            let _ = this.update(cx, |this, cx| {
                if this.tree_search_seq != seq {
                    return;
                }
                this.tree_search_loading = false;
                this.tree_search_timer = None;
                match result {
                    Ok(res) => {
                        this.tree_search_results = Some(res.entries);
                        this.tree_search_truncated = res.truncated;
                    }
                    Err(err) => {
                        this.tree_search_results = Some(Vec::new());
                        this.tree_search_truncated = false;
                        this.notice = Some((format!("搜索文件树失败：{err}"), true));
                    }
                }
                cx.notify();
            });
        }));
    }

    /// Preview a blob at `file_path` inside `commit_oid` using `gix`.
    pub fn load_tree_blob(
        &mut self,
        commit_oid: String,
        file_path: String,
        cx: &mut Context<Self>,
    ) {
        self.tree_loading = true;
        let gix_cache = AppState::gix_cache(cx);
        let key = self.repo.read(cx).repo_key.clone();
        let root = self.repo.read(cx).root.clone();
        cx.spawn(async move |this, cx| {
            let result = cx
                .background_executor()
                .spawn(async move {
                    let gix = gix_cache
                        .get_or_open(&key, &root)
                        .map_err(|err| err.to_string())?;
                    let preview =
                        tree::read_blob(&gix, &commit_oid, &file_path, DEFAULT_MAX_BLOB_BYTES)
                            .map_err(|err| err.to_string())?;
                    let snippet =
                        (!preview.is_binary).then(|| preview_snippet(&preview.bytes, 400));
                    Ok::<_, String>((std::sync::Arc::new(preview), snippet))
                })
                .await;
            let _ = this.update(cx, |this, cx| {
                this.tree_loading = false;
                match result {
                    Ok((preview, snippet)) => {
                        this.tree_preview = Some(preview);
                        this.tree_preview_text = snippet;
                    }
                    Err(err) => this.notice = Some((format!("读取文件失败：{err}"), true)),
                }
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    pub(super) fn render_file_history_tab(&mut self, cx: &mut Context<Self>) -> AnyElement {
        let lang = AppState::language(cx);
        let theme = cx.theme();
        let muted = theme.muted;
        let muted_fg = theme.muted_foreground;
        let primary = theme.primary;
        let mono = theme.mono_font_family.clone();

        let title = self
            .history_path
            .clone()
            .unwrap_or_else(|| crate::i18n::tr(lang, "未选择文件", "No file selected").to_string());
        let mut col = v_flex()
            .w_full()
            .gap_1()
            .p_3()
            .child(widgets::section_title(
                format!(
                    "{} · {title}",
                    crate::i18n::tr(lang, "文件历史 (--follow)", "File History (--follow)")
                ),
                muted_fg,
            ));

        if self.history_loading {
            col = col.child(widgets::empty_hint(
                crate::i18n::tr(lang, "正在加载文件历史…", "Loading file history…"),
                muted_fg,
            ));
        } else if self.history_entries.is_empty() {
            col = col.child(widgets::empty_hint(
                crate::i18n::tr(
                    lang,
                    "在变更文件或文件树中点击“历史”查看跨重命名演进。",
                    "Click \"History\" on a changed file or tree item to inspect rename-aware history.",
                ),
                muted_fg,
            ));
        } else {
            let entries = self.history_entries.clone();
            for (idx, entry) in entries.into_iter().enumerate() {
                let cid = entry.commit_id.clone();
                let path = entry.path_at_commit.clone();
                let status_text = entry.status.clone();
                col = col.child(
                    h_flex()
                        .id(ElementId::from(format!("fhist:{}:{idx}", self.id)))
                        .w_full()
                        .px_2()
                        .py_1()
                        .gap_2()
                        .rounded_md()
                        .bg(muted.opacity(0.24))
                        .items_center()
                        .cursor_pointer()
                        .on_click(cx.listener(move |this, _, _window, cx| {
                            this.inspector_mode = InspectorMode::Changes;
                            this.select_commit(cid.clone(), cx);
                            this.load_diff(
                                DiffSelection::Commit {
                                    commit_id: cid.clone(),
                                    path: path.clone(),
                                },
                                false,
                                cx,
                            );
                        }))
                        .child(
                            div()
                                .font_family(mono.clone())
                                .text_xs()
                                .text_color(primary)
                                .child(entry.short_id),
                        )
                        .child(div().text_xs().text_color(muted_fg).child(status_text))
                        .child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .truncate()
                                .text_xs()
                                .child(entry.summary),
                        )
                        .child(
                            div()
                                .text_xs()
                                .text_color(muted_fg)
                                .child(format_timestamp(entry.author_timestamp)),
                        ),
                );
            }
        }

        div()
            .size_full()
            .overflow_y_scrollbar()
            .id(ElementId::from(format!("fhist-scroll:{}", self.id)))
            .child(col)
            .into_any_element()
    }

    pub(super) fn render_blame_tab(&mut self, cx: &mut Context<Self>) -> AnyElement {
        let lang = AppState::language(cx);
        let theme = cx.theme();
        let muted = theme.muted;
        let muted_fg = theme.muted_foreground;
        let primary = theme.primary;
        let mono = theme.mono_font_family.clone();

        let path_label = self
            .blame_path
            .clone()
            .unwrap_or_else(|| crate::i18n::tr(lang, "未选择文件", "No file selected").to_string());
        let rev_label = self
            .blame_rev
            .as_deref()
            .map(|r| &r[..r.len().min(8)])
            .unwrap_or("HEAD");

        let mut header = h_flex()
            .w_full()
            .px_3()
            .py_2()
            .gap_2()
            .items_center()
            .child(widgets::section_title(
                format!("Blame · {path_label} @ {rev_label}"),
                muted_fg,
            ))
            .child(div().flex_1());

        if let Some((prev_path, prev_rev)) = self.blame_stack.last().cloned() {
            header = header.child(
                Button::new(format!("blame-back:{}", self.id))
                    .outline()
                    .compact()
                    .label(crate::i18n::tr(lang, "← 返回上层", "← Back"))
                    .tooltip(crate::i18n::tr(
                        lang,
                        "返回上一次追溯前的 Blame 视图",
                        "Return to the previous blame view",
                    ))
                    .on_click(cx.listener(move |this, _, _window, cx| {
                        this.blame_stack.pop();
                        this.open_blame(prev_path.clone(), prev_rev.clone(), false, cx);
                    })),
            );
        }

        let mut body = v_flex().w_full().p_2().gap_0();
        if self.blame_loading {
            body = body.child(widgets::empty_hint(
                crate::i18n::tr(lang, "正在执行 git blame…", "Running git blame…"),
                muted_fg,
            ));
        } else if self.blame_lines.is_empty() {
            body = body.child(widgets::empty_hint(
                crate::i18n::tr(
                    lang,
                    "在变更文件或文件树中点击“Blame”查看逐行归属。",
                    "Click \"Blame\" on a changed file or tree item to inspect line ownership.",
                ),
                muted_fg,
            ));
        } else {
            let lines = self.blame_lines.clone();
            for line in lines.into_iter().take(1200) {
                let cid = line.commit_id.clone();
                let prev_commit = line.previous_commit.clone();
                let prev_file = line
                    .previous_filename
                    .clone()
                    .unwrap_or_else(|| line.filename.clone());
                let mut row = h_flex()
                    .id(ElementId::from(format!(
                        "blame-line:{}:{}",
                        self.id, line.final_lineno
                    )))
                    .w_full()
                    .px_1()
                    .gap_2()
                    .font_family(mono.clone())
                    .text_xs()
                    .items_center()
                    .bg(if line.final_lineno % 2 == 0 {
                        muted.opacity(0.16)
                    } else {
                        Hsla::transparent_black()
                    })
                    .child(
                        Button::new(format!("blame-jmp:{}:{}", self.id, line.final_lineno))
                            .ghost()
                            .compact()
                            .label(line.short_id.clone())
                            .tooltip(crate::i18n::tr(
                                lang,
                                "在提交图与详情视图中跳转到该提交",
                                "Jump to this commit in the graph and details view",
                            ))
                            .on_click(cx.listener(move |this, _, _window, cx| {
                                this.select_commit(cid.clone(), cx);
                            })),
                    )
                    .child(
                        div()
                            .w(px(72.))
                            .truncate()
                            .text_color(muted_fg)
                            .child(line.author),
                    )
                    .child(
                        div()
                            .w(px(34.))
                            .text_color(muted_fg)
                            .child(format!("{:>4}", line.final_lineno)),
                    )
                    .child(div().flex_1().min_w_0().truncate().child(line.content));
                if let Some(prev) = prev_commit {
                    row = row.child(
                        Button::new(format!("blame-drill:{}:{}", self.id, line.final_lineno))
                            .ghost()
                            .compact()
                            .label(crate::i18n::tr(lang, "↑追溯", "↑Prev"))
                            .tooltip(crate::i18n::tr(
                                lang,
                                "继续追溯该行在父提交中的更早修改来源",
                                "Drill into the parent commit for this line",
                            ))
                            .on_click(cx.listener(move |this, _, _window, cx| {
                                this.open_blame(prev_file.clone(), Some(prev.clone()), true, cx);
                            })),
                    );
                }
                let _ = primary;
                body = body.child(row);
            }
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
                    .id(ElementId::from(format!("blame-scroll:{}", self.id)))
                    .child(body),
            )
            .into_any_element()
    }

    pub(super) fn render_tree_tab(&mut self, cx: &mut Context<Self>) -> AnyElement {
        let lang = AppState::language(cx);
        let theme = cx.theme();
        let muted = theme.muted;
        let muted_fg = theme.muted_foreground;
        let fg = theme.foreground;
        let mono = theme.mono_font_family.clone();

        let Some(commit_oid) = self.selected_commit.clone() else {
            return widgets::empty_hint(
                crate::i18n::tr(
                    lang,
                    "请先在提交图中选择一个提交。",
                    "Select a commit in the graph first.",
                ),
                muted_fg,
            );
        };

        let mut header = h_flex()
            .w_full()
            .px_3()
            .py_2()
            .gap_2()
            .items_center()
            .child(widgets::section_title(
                format!(
                    "{} · /{}",
                    crate::i18n::tr(lang, "文件树", "File Tree"),
                    self.tree_dir
                ),
                muted_fg,
            ))
            .child(div().flex_1());

        if !self.tree_dir.is_empty() {
            let parent_dir = self
                .tree_dir
                .rsplit_once('/')
                .map(|(p, _)| p.to_string())
                .unwrap_or_default();
            let oid = commit_oid.clone();
            header = header.child(
                Button::new(format!("tree-up:{}", self.id))
                    .outline()
                    .compact()
                    .label(crate::i18n::tr(lang, "↑ 上级", "↑ Up"))
                    .tooltip(crate::i18n::tr(
                        lang,
                        "返回当前目录的上一级目录",
                        "Navigate to parent directory",
                    ))
                    .on_click(cx.listener(move |this, _, _window, cx| {
                        this.load_tree_dir(oid.clone(), parent_dir.clone(), cx);
                    })),
            );
        }

        let query = self.tree_search_query.clone();
        let is_searching = !query.is_empty();
        let (entries, show_full_path): (Vec<TreeEntry>, bool) = if is_searching {
            if let Some(ref results) = self.tree_search_results {
                (results.clone(), true)
            } else {
                let needle = query.to_lowercase();
                let local = self
                    .tree_entries
                    .iter()
                    .filter(|e| {
                        e.name.to_lowercase().contains(&needle)
                            || e.path.to_lowercase().contains(&needle)
                    })
                    .cloned()
                    .collect();
                (local, false)
            }
        } else {
            (self.tree_entries.clone(), false)
        };

        let mut filter_bar = h_flex()
            .w_full()
            .px_2()
            .pb_1p5()
            .gap_1p5()
            .items_center()
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .child(Input::new(&self.tree_filter_input)),
            );
        if is_searching {
            let count_label = if self.tree_search_loading {
                crate::i18n::tr(lang, "搜索中…", "Searching…").to_string()
            } else if self.tree_search_truncated {
                format!("{}+", entries.len())
            } else {
                format!("{}", entries.len())
            };
            filter_bar = filter_bar
                .child(widgets::chip(count_label, muted.opacity(0.65), muted_fg))
                .child(
                    Button::new(format!("tree-filter-clear:{}", self.id))
                        .ghost()
                        .compact()
                        .label("×")
                        .tooltip(crate::i18n::tr(
                            lang,
                            "清空文件树搜索过滤条件",
                            "Clear file tree search filter",
                        ))
                        .on_click(cx.listener(|this, _, window, cx| {
                            this.clear_tree_filter(window, cx);
                        })),
                );
        }

        let mut col = v_flex().w_full().gap_1().p_2();
        if self.tree_loading && !is_searching {
            col = col.child(widgets::empty_hint(
                crate::i18n::tr(lang, "正在读取树对象…", "Loading tree…"),
                muted_fg,
            ));
        } else {
            if is_searching && self.tree_search_loading && entries.is_empty() {
                col = col.child(widgets::empty_hint(
                    crate::i18n::tr(lang, "正在递归搜索…", "Searching recursively…"),
                    muted_fg,
                ));
            } else if is_searching && entries.is_empty() {
                col = col.child(widgets::empty_hint(
                    match lang {
                        corallum_workspace::AppLanguage::ZhCn => {
                            format!("未找到匹配 “{query}” 的文件或目录。")
                        }
                        corallum_workspace::AppLanguage::EnUs => {
                            format!("No files or folders matching \"{query}\".")
                        }
                    },
                    muted_fg,
                ));
            }
            let dir_prefix = if self.tree_dir.is_empty() {
                None
            } else {
                Some(format!("{}/", self.tree_dir))
            };
            for (idx, entry) in entries.into_iter().enumerate() {
                let oid = commit_oid.clone();
                let path = entry.path.clone();
                let is_dir = entry.kind == TreeEntryKind::Directory;
                let icon = if is_dir { "📁" } else { "📄" };
                let size_text = entry.size.map(|s| format!("{s} B")).unwrap_or_default();
                let label_text = if show_full_path {
                    dir_prefix
                        .as_deref()
                        .and_then(|prefix| entry.path.strip_prefix(prefix))
                        .unwrap_or(entry.path.as_str())
                        .to_string()
                } else {
                    entry.name
                };
                let hist_path = path.clone();
                let blame_path = path.clone();
                let mut row = h_flex()
                    .id(ElementId::from(format!("tree-entry:{}:{idx}", self.id)))
                    .w_full()
                    .px_2()
                    .py_1()
                    .gap_2()
                    .rounded_md()
                    .bg(muted.opacity(0.22))
                    .items_center()
                    .cursor_pointer()
                    .on_click(cx.listener(move |this, _, window, cx| {
                        if is_dir {
                            if !this.tree_search_query.is_empty() {
                                this.clear_tree_filter(window, cx);
                            }
                            this.load_tree_dir(oid.clone(), path.clone(), cx);
                        } else {
                            this.load_tree_blob(oid.clone(), path.clone(), cx);
                        }
                    }))
                    .child(div().text_xs().child(icon))
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .truncate()
                            .text_xs()
                            .font_weight(if is_dir {
                                FontWeight::MEDIUM
                            } else {
                                FontWeight::NORMAL
                            })
                            .child(label_text),
                    )
                    .child(div().text_xs().text_color(muted_fg).child(size_text));
                if !is_dir {
                    row = row
                        .child(
                            Button::new(format!("tree-hist:{}:{idx}", self.id))
                                .ghost()
                                .compact()
                                .label(crate::i18n::tr(lang, "历史", "History"))
                                .tooltip(crate::i18n::tr(
                                    lang,
                                    "查看该文件的跨重命名提交历史",
                                    "View rename-aware commit history for this file",
                                ))
                                .on_click(cx.listener(move |this, _, _window, cx| {
                                    this.open_file_history(hist_path.clone(), cx);
                                })),
                        )
                        .child(
                            Button::new(format!("tree-blame:{}:{idx}", self.id))
                                .ghost()
                                .compact()
                                .label("Blame")
                                .tooltip(crate::i18n::tr(
                                    lang,
                                    "查看该文件的逐行 Blame 归属",
                                    "View line-by-line blame for this file",
                                ))
                                .on_click(cx.listener(move |this, _, _window, cx| {
                                    this.open_blame(blame_path.clone(), None, false, cx);
                                })),
                        );
                }
                col = col.child(row);
            }
            if is_searching && self.tree_search_truncated {
                col = col.child(widgets::empty_hint(
                    format!(
                        "仅显示前 {} 条匹配结果，请输入更精确的关键词。",
                        DEFAULT_MAX_SEARCH_RESULTS
                    ),
                    muted_fg,
                ));
            }
        }

        let preview_area = if let Some(preview) = self.tree_preview.clone() {
            let save_preview = std::sync::Arc::clone(&preview);
            let save_name = preview.path.clone();
            let preview_body: AnyElement = if preview.is_binary {
                widgets::empty_hint(
                    format!(
                        "二进制文件（{} 字节），不支持文本预览。",
                        preview.total_size
                    ),
                    muted_fg,
                )
            } else {
                let text = self.tree_preview_text.as_deref().unwrap_or("");
                widgets::mono_lines(text, 400, &mono, fg)
            };
            v_flex()
                .w_full()
                .gap_2()
                .p_2()
                .child(
                    h_flex()
                        .w_full()
                        .gap_2()
                        .items_center()
                        .child(widgets::section_title(preview.path.clone(), muted_fg))
                        .when(preview.is_truncated, |r| {
                            r.child(widgets::chip(
                                "已截断",
                                theme.warning.opacity(0.25),
                                theme.warning,
                            ))
                        })
                        .child(div().flex_1())
                        .child(
                            Button::new(format!("tree-save:{}", self.id))
                                .outline()
                                .compact()
                                .label(crate::i18n::tr(lang, "另存为", "Save As"))
                                .tooltip(crate::i18n::tr(
                                    lang,
                                    "将该历史版本的文件内容导出到本地磁盘",
                                    "Export this historical file snapshot to disk",
                                ))
                                .on_click(cx.listener(move |_this, _, window, cx| {
                                    let save_preview = std::sync::Arc::clone(&save_preview);
                                    let suggested = save_name
                                        .rsplit('/')
                                        .next()
                                        .unwrap_or("snapshot.txt")
                                        .to_string();
                                    dialogs::prompt_input_dialog(
                                        window,
                                        cx,
                                        "另存文件快照",
                                        "输入导出目标文件路径：",
                                        r"例如：D:\temp\snapshot.txt",
                                        Some(&suggested),
                                        "保存",
                                        false,
                                        move |dest, _window, _cx| {
                                            if !dest.is_empty() {
                                                let _ = std::fs::write(
                                                    PathBuf::from(dest),
                                                    &save_preview.bytes,
                                                );
                                            }
                                        },
                                    );
                                })),
                        ),
                )
                .child(preview_body)
                .into_any_element()
        } else {
            div().into_any_element()
        };

        v_flex()
            .size_full()
            .min_h_0()
            .child(header)
            .child(filter_bar)
            .child(
                div()
                    .flex_1()
                    .min_h_0()
                    .overflow_y_scrollbar()
                    .id(ElementId::from(format!("tree-scroll:{}", self.id)))
                    .child(col)
                    .child(preview_area),
            )
            .into_any_element()
    }
}

/// Extract up to `max_lines` lines (plus one sentinel line so `mono_lines`
/// still renders the trailing `…` ellipsis) without decoding the whole blob.
fn preview_snippet(bytes: &[u8], max_lines: usize) -> String {
    let mut newlines = 0usize;
    let mut end = bytes.len();
    for (idx, &b) in bytes.iter().enumerate() {
        if b == b'\n' {
            newlines += 1;
            if newlines > max_lines {
                end = idx + 1;
                break;
            }
        }
    }
    String::from_utf8_lossy(&bytes[..end]).into_owned()
}
