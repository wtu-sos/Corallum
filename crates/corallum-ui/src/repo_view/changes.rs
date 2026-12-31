//! Working tree changes view: staged / unstaged / untracked file lists with
//! file-level actions and the commit / amend composer.

use std::collections::{BTreeMap, HashSet};
use std::path::Path;

use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::input::Textarea;
use gpui_kit::component::menu::{ContextMenuExt as _, PopupMenuItem};
use gpui_kit::component::scroll::ScrollableElement as _;
use gpui_kit::component::{ActiveTheme as _, h_flex, v_flex};
use gpui_kit::prelude::*;
use gpui_kit::*;

use corallum_core::advanced_ops;
use corallum_core::external_tools;
use corallum_core::ops::{self, DiscardTarget};
use corallum_core::status::{StatusEntry, WorkingTreeStatus};
use corallum_workspace::RefreshScope;

use super::{DiffSelection, RepoView};
use crate::app_state::AppState;
use crate::dialogs;
use crate::i18n;
use crate::widgets;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum ChangeKind {
    Staged,
    Unstaged,
    Untracked,
}

impl ChangeKind {
    fn slug(self) -> &'static str {
        match self {
            ChangeKind::Staged => "staged",
            ChangeKind::Unstaged => "unstaged",
            ChangeKind::Untracked => "untracked",
        }
    }

    fn title(self) -> &'static str {
        match self {
            ChangeKind::Staged => "已暂存 (Staged)",
            ChangeKind::Unstaged => "未暂存 (Unstaged)",
            ChangeKind::Untracked => "未追踪 (Untracked)",
        }
    }
}

struct ChangeTreeNode<'a> {
    folders: BTreeMap<&'a str, ChangeTreeNode<'a>>,
    leaves: Vec<(&'a str, &'a StatusEntry)>,
}

impl<'a> ChangeTreeNode<'a> {
    fn new() -> Self {
        Self {
            folders: BTreeMap::new(),
            leaves: Vec::new(),
        }
    }

    fn insert(&mut self, parts: &[&'a str], entry: &'a StatusEntry) {
        if parts.len() <= 1 {
            let leaf = parts.first().copied().unwrap_or(entry.path.as_str());
            self.leaves.push((leaf, entry));
        } else {
            self.folders
                .entry(parts[0])
                .or_insert_with(ChangeTreeNode::new)
                .insert(&parts[1..], entry);
        }
    }

    fn count(&self) -> usize {
        self.leaves.len()
            + self
                .folders
                .values()
                .map(ChangeTreeNode::count)
                .sum::<usize>()
    }

    fn collect_entries(&self, out: &mut Vec<&'a StatusEntry>) {
        for (_, entry) in &self.leaves {
            out.push(entry);
        }
        for child in self.folders.values() {
            child.collect_entries(out);
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum BatchConflictAction {
    Ours,
    Theirs,
    AcceptDeleteOnly,
    MarkResolved,
}

fn is_delete_conflict_code(code: &str) -> bool {
    matches!(code, "UD" | "DU" | "DD")
}

/// Determine `(path, code)` pairs targeted by a folder-level batch conflict action.
fn batch_conflict_targets(
    entries: &[&StatusEntry],
    action: BatchConflictAction,
) -> Vec<(String, String)> {
    entries
        .iter()
        .filter_map(|entry| {
            let code = entry.code();
            if action == BatchConflictAction::AcceptDeleteOnly && !is_delete_conflict_code(&code) {
                return None;
            }
            Some((entry.path.clone(), code))
        })
        .collect()
}

/// Execute a batch conflict resolution strategy across `(path, code)` targets.
///
/// For `Ours` / `Theirs`, delete-side conflicts (`DU`/`DD` for Ours, `UD`/`DD`
/// for Theirs) are cleanly removed with `git rm -f` instead of failing on
/// `git checkout --ours/--theirs`.
fn execute_batch_conflict_action(
    runner: &corallum_core::cli::CliRunner,
    root: &Path,
    targets: &[(String, String)],
    action: BatchConflictAction,
) -> Result<(), String> {
    let mut errors = Vec::new();
    for (path, code) in targets {
        let result = match action {
            BatchConflictAction::Ours => {
                if matches!(code.as_str(), "DU" | "DD") {
                    advanced_ops::accept_delete(runner, root, path).map_err(|e| e.to_string())
                } else {
                    advanced_ops::checkout_ours(runner, root, path)
                        .and_then(|()| advanced_ops::mark_resolved(runner, root, path))
                        .map_err(|e| e.to_string())
                }
            }
            BatchConflictAction::Theirs => {
                if matches!(code.as_str(), "UD" | "DD") {
                    advanced_ops::accept_delete(runner, root, path).map_err(|e| e.to_string())
                } else {
                    advanced_ops::checkout_theirs(runner, root, path)
                        .and_then(|()| advanced_ops::mark_resolved(runner, root, path))
                        .map_err(|e| e.to_string())
                }
            }
            BatchConflictAction::AcceptDeleteOnly => {
                advanced_ops::accept_delete(runner, root, path).map_err(|e| e.to_string())
            }
            BatchConflictAction::MarkResolved => {
                advanced_ops::mark_resolved(runner, root, path).map_err(|e| e.to_string())
            }
        };
        if let Err(err) = result {
            errors.push(format!("{path}: {err}"));
        }
    }
    if errors.is_empty() {
        Ok(())
    } else {
        Err(errors.join("\n"))
    }
}

fn build_change_tree<'a>(entries: &'a [StatusEntry]) -> ChangeTreeNode<'a> {
    let mut root = ChangeTreeNode::new();
    for entry in entries {
        let parts: Vec<&'a str> = entry.path.split('/').collect();
        root.insert(&parts, entry);
    }
    root
}

impl RepoView {
    pub(super) fn render_changes(&mut self, cx: &mut Context<Self>) -> AnyElement {
        let lang = AppState::language(cx);
        let theme = cx.theme();
        let border = theme.border;
        let muted = theme.muted;
        let muted_fg = theme.muted_foreground;
        let fg = theme.foreground;
        let primary = theme.primary;
        let primary_fg = theme.primary_foreground;
        let danger = theme.danger;

        let status = self.repo.read(cx).status.clone();
        let mono = cx.theme().mono_font_family.clone();

        let mut column = v_flex().w_full().flex_1().min_h_0().gap_2().p_3();

        let view_bar = h_flex()
            .w_full()
            .flex_shrink_0()
            .items_center()
            .gap_1()
            .child(div().text_xs().text_color(muted_fg).child(crate::i18n::tr(
                lang,
                "双击暂存/取消暂存，右键查看更多操作",
                "Double-click to stage/unstage, right-click for actions",
            )))
            .child(div().flex_1())
            .child(
                Button::new(format!("changes-mode-list:{}", self.id))
                    .compact()
                    .label(crate::i18n::tr(lang, "列表", "List"))
                    .tooltip(crate::i18n::tr(lang, "平铺列表视图", "Flat list view"))
                    .when(!self.changes_tree_view, |b| b.primary())
                    .when(self.changes_tree_view, |b| b.ghost())
                    .on_click(cx.listener(|this, _, _window, cx| {
                        this.changes_tree_view = false;
                        cx.notify();
                    })),
            )
            .child(
                Button::new(format!("changes-mode-tree:{}", self.id))
                    .compact()
                    .label(crate::i18n::tr(lang, "树形", "Tree"))
                    .tooltip(crate::i18n::tr(lang, "目录树视图", "Directory tree view"))
                    .when(self.changes_tree_view, |b| b.primary())
                    .when(!self.changes_tree_view, |b| b.ghost())
                    .on_click(cx.listener(|this, _, _window, cx| {
                        this.changes_tree_view = true;
                        cx.notify();
                    })),
            );
        column = column.child(view_bar);

        if !status.conflicted.is_empty() {
            column = column.child(self.render_conflict_section(
                &status.conflicted,
                muted,
                muted_fg,
                danger,
                primary_fg,
                cx,
            ));
        }

        column = column.child(self.render_change_section(
            ChangeKind::Staged,
            &status.staged,
            &status,
            mono.clone(),
            border,
            muted,
            muted_fg,
            fg,
            primary,
            danger,
            cx,
        ));
        column = column.child(self.render_change_section(
            ChangeKind::Unstaged,
            &status.unstaged,
            &status,
            mono.clone(),
            border,
            muted,
            muted_fg,
            fg,
            primary,
            danger,
            cx,
        ));
        column = column.child(self.render_change_section(
            ChangeKind::Untracked,
            &status.untracked,
            &status,
            mono.clone(),
            border,
            muted,
            muted_fg,
            fg,
            primary,
            danger,
            cx,
        ));

        let dirty = status.total_changes();
        if dirty == 0 {
            column = column.child(widgets::empty_hint(
                "工作区干净，没有待处理的变更。",
                muted_fg,
            ));
        }

        let composer = self.render_commit_composer(cx);
        let bg = cx.theme().background;

        v_flex()
            .size_full()
            .min_h_0()
            .child(column)
            .child(
                div()
                    .w_full()
                    .flex_shrink_0()
                    .border_t_1()
                    .border_color(border)
                    .bg(bg)
                    .px_3()
                    .py_2()
                    .child(composer),
            )
            .into_any_element()
    }

    #[allow(clippy::too_many_arguments)]
    fn render_change_section(
        &self,
        kind: ChangeKind,
        entries: &[StatusEntry],
        status: &WorkingTreeStatus,
        mono: SharedString,
        border: Hsla,
        muted: Hsla,
        muted_fg: Hsla,
        _fg: Hsla,
        primary: Hsla,
        danger: Hsla,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let unborn = status.branch.is_unborn();
        let mut header = h_flex()
            .w_full()
            .items_center()
            .gap_2()
            .child(widgets::section_title(
                format!("{} — {}", kind.title(), entries.len()),
                muted_fg,
            ))
            .child(div().flex_1());

        match kind {
            ChangeKind::Staged if !entries.is_empty() => {
                header = header.child(
                    Button::new(format!("changes-unstage-all:{}", self.id))
                        .ghost()
                        .compact()
                        .label("全部取消暂存")
                        .tooltip("将暂存区中的全部文件撤回到工作区")
                        .on_click(cx.listener(move |this, _, _window, cx| {
                            this.run_simple_op_scoped(
                                "取消暂存全部",
                                RefreshScope::STATUS,
                                cx,
                                move |runner, root| {
                                    ops::unstage_all(&runner, &root, unborn)
                                        .map_err(|err| err.to_string())
                                },
                            );
                        })),
                );
            }
            ChangeKind::Unstaged if !entries.is_empty() => {
                header = header.child(
                    Button::new(format!("changes-stage-all:{}", self.id))
                        .ghost()
                        .compact()
                        .label("全部暂存")
                        .tooltip("将工作区中的全部变更加入暂存区")
                        .on_click(cx.listener(|this, _, _window, cx| {
                            this.run_simple_op_scoped(
                                "暂存全部",
                                RefreshScope::STATUS,
                                cx,
                                move |runner, root| {
                                    ops::stage_all(&runner, &root).map_err(|err| err.to_string())
                                },
                            );
                        })),
                );
            }
            ChangeKind::Untracked if !entries.is_empty() => {
                let paths: Vec<String> = entries.iter().map(|e| e.path.clone()).collect();
                header = header.child(
                    Button::new(format!("changes-stage-untracked:{}", self.id))
                        .ghost()
                        .compact()
                        .label("全部暂存")
                        .tooltip("将全部未追踪文件加入暂存区")
                        .on_click(cx.listener(move |this, _, _window, cx| {
                            let paths = paths.clone();
                            this.run_simple_op_scoped(
                                "暂存全部未追踪文件",
                                RefreshScope::STATUS,
                                cx,
                                move |runner, root| {
                                    ops::stage_files(&runner, &root, &paths)
                                        .map_err(|err| err.to_string())
                                },
                            );
                        })),
                );
            }
            _ => {}
        }

        if entries.is_empty() {
            return v_flex()
                .flex_shrink_0()
                .gap_1()
                .p_2()
                .rounded_lg()
                .border_1()
                .border_color(border)
                .child(header)
                .child(div().text_xs().text_color(muted_fg).child("(无)"))
                .into_any_element();
        }

        let mut list = v_flex().w_full().gap_0p5();
        if self.changes_tree_view {
            let tree = build_change_tree(entries);
            let mut rows = Vec::new();
            let collapsed: &HashSet<String> = &self.collapsed_change_folders;
            self.render_change_tree(
                kind, &tree, "", 0, unborn, collapsed, &mono, muted, muted_fg, primary, danger,
                &mut rows, cx,
            );
            list = list.children(rows);
        } else {
            for entry in entries {
                list = list.child(self.render_change_row(
                    kind,
                    entry,
                    &entry.path,
                    px(8.),
                    unborn,
                    &mono,
                    muted,
                    muted_fg,
                    primary,
                    danger,
                    cx,
                ));
            }
        }

        v_flex()
            .flex_1()
            .min_h_0()
            .gap_1()
            .p_2()
            .rounded_lg()
            .border_1()
            .border_color(border)
            .child(div().w_full().flex_shrink_0().child(header))
            .child(
                div()
                    .w_full()
                    .flex_1()
                    .min_h_0()
                    .overflow_y_scrollbar()
                    .id(ElementId::from(format!(
                        "changes-scroll:{}:{}",
                        self.id,
                        kind.slug()
                    )))
                    .child(list),
            )
            .into_any_element()
    }

    #[allow(clippy::too_many_arguments)]
    fn render_change_tree(
        &self,
        kind: ChangeKind,
        node: &ChangeTreeNode<'_>,
        prefix: &str,
        depth: usize,
        unborn: bool,
        collapsed_folders: &HashSet<String>,
        mono: &SharedString,
        muted: Hsla,
        muted_fg: Hsla,
        primary: Hsla,
        danger: Hsla,
        out: &mut Vec<AnyElement>,
        cx: &mut Context<Self>,
    ) {
        let indent = px(8. + depth as f32 * 14.);
        for (folder, child) in &node.folders {
            let folder_path = if prefix.is_empty() {
                (*folder).to_string()
            } else {
                format!("{prefix}/{folder}")
            };
            let folder_key = format!("{}:{folder_path}", kind.slug());
            let collapsed = collapsed_folders.contains(&folder_key);
            let fk_click = folder_key.clone();
            let count = child.count();
            out.push(
                h_flex()
                    .id(ElementId::from(format!(
                        "change-folder:{}:{folder_key}",
                        self.id
                    )))
                    .w_full()
                    .pl(indent)
                    .pr_2()
                    .py_0p5()
                    .rounded_md()
                    .gap_1()
                    .items_center()
                    .cursor_pointer()
                    .text_xs()
                    .hover(|s| s.bg(muted.opacity(0.5)))
                    .on_click(cx.listener(move |this, _, _window, cx| {
                        if !this.collapsed_change_folders.remove(&fk_click) {
                            this.collapsed_change_folders.insert(fk_click.clone());
                        }
                        cx.notify();
                    }))
                    .child(div().w(px(12.)).text_color(muted_fg).child(if collapsed {
                        "▸"
                    } else {
                        "▾"
                    }))
                    .child(div().text_color(muted_fg).child("📁"))
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .truncate()
                            .font_weight(FontWeight::MEDIUM)
                            .child((*folder).to_string()),
                    )
                    .child(div().text_color(muted_fg).child(format!("{count}")))
                    .into_any_element(),
            );
            if !collapsed {
                self.render_change_tree(
                    kind,
                    child,
                    &folder_path,
                    depth + 1,
                    unborn,
                    collapsed_folders,
                    mono,
                    muted,
                    muted_fg,
                    primary,
                    danger,
                    out,
                    cx,
                );
            }
        }
        for (leaf, entry) in &node.leaves {
            out.push(self.render_change_row(
                kind, entry, leaf, indent, unborn, mono, muted, muted_fg, primary, danger, cx,
            ));
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn render_conflict_section(
        &self,
        entries: &[StatusEntry],
        muted: Hsla,
        muted_fg: Hsla,
        danger: Hsla,
        primary_fg: Hsla,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let lang = AppState::language(cx);
        let use_external = AppState::resolve_merge_tool(cx).is_some();
        let mut list = v_flex().w_full().gap_0p5();
        if self.changes_tree_view {
            let tree = build_change_tree(entries);
            let mut rows = Vec::new();
            let collapsed: &HashSet<String> = &self.collapsed_change_folders;
            self.render_conflict_tree(
                &tree,
                "",
                0,
                collapsed,
                use_external,
                muted,
                muted_fg,
                danger,
                primary_fg,
                &mut rows,
                cx,
            );
            list = list.children(rows);
        } else {
            for entry in entries {
                list = list.child(self.render_conflict_row(
                    entry,
                    &entry.path,
                    px(8.),
                    use_external,
                    lang,
                    muted,
                    danger,
                    primary_fg,
                    cx,
                ));
            }
        }

        v_flex()
            .flex_shrink_0()
            .gap_1()
            .p_2()
            .rounded_lg()
            .border_1()
            .border_color(danger.opacity(0.6))
            .child(div().w_full().flex_shrink_0().child(widgets::section_title(
                format!(
                    "{} — {}",
                    crate::i18n::tr(lang, "冲突 (Conflicted)", "Conflicted"),
                    entries.len()
                ),
                danger,
            )))
            .child(
                div()
                    .w_full()
                    .max_h(px(180.))
                    .overflow_y_scrollbar()
                    .id(ElementId::from(format!(
                        "changes-conflict-scroll:{}",
                        self.id
                    )))
                    .child(list),
            )
            .into_any_element()
    }

    #[allow(clippy::too_many_arguments)]
    fn render_conflict_tree(
        &self,
        node: &ChangeTreeNode<'_>,
        prefix: &str,
        depth: usize,
        collapsed_folders: &HashSet<String>,
        use_external: bool,
        muted: Hsla,
        muted_fg: Hsla,
        danger: Hsla,
        primary_fg: Hsla,
        out: &mut Vec<AnyElement>,
        cx: &mut Context<Self>,
    ) {
        let lang = AppState::language(cx);
        let indent = px(8. + depth as f32 * 14.);
        for (folder, child) in &node.folders {
            let folder_path = if prefix.is_empty() {
                (*folder).to_string()
            } else {
                format!("{prefix}/{folder}")
            };
            let folder_key = format!("conflicted:{folder_path}");
            let collapsed = collapsed_folders.contains(&folder_key);
            let fk_click = folder_key.clone();
            let count = child.count();
            let mut sub_entries = Vec::with_capacity(count);
            child.collect_entries(&mut sub_entries);
            let all_targets: Vec<(String, String)> =
                batch_conflict_targets(&sub_entries, BatchConflictAction::Ours);
            let delete_targets: Vec<(String, String)> =
                batch_conflict_targets(&sub_entries, BatchConflictAction::AcceptDeleteOnly);
            let delete_count = delete_targets.len();
            let ours_rm_count = all_targets
                .iter()
                .filter(|(_, code)| matches!(code.as_str(), "DU" | "DD"))
                .count();
            let theirs_rm_count = all_targets
                .iter()
                .filter(|(_, code)| matches!(code.as_str(), "UD" | "DD"))
                .count();
            let entity = cx.entity();
            let repo_root = self.repo.read(cx).root.clone();
            let folder_rel_ctx = folder_path.clone();
            let folder_full_ctx = repo_root.join(&folder_path);
            out.push(
                h_flex()
                    .id(ElementId::from(format!(
                        "change-folder:{}:{folder_key}",
                        self.id
                    )))
                    .w_full()
                    .pl(indent)
                    .pr_2()
                    .py_0p5()
                    .rounded_md()
                    .gap_1()
                    .items_center()
                    .cursor_pointer()
                    .text_xs()
                    .hover(|s| s.bg(muted.opacity(0.5)))
                    .on_click(cx.listener(move |this, _, _window, cx| {
                        if !this.collapsed_change_folders.remove(&fk_click) {
                            this.collapsed_change_folders.insert(fk_click.clone());
                        }
                        cx.notify();
                    }))
                    .context_menu(move |menu, _window, _cx| {
                        let e_ours = entity.clone();
                        let e_theirs = entity.clone();
                        let e_del = entity.clone();
                        let e_res = entity.clone();
                        let e_reveal = entity.clone();
                        let t_ours = all_targets.clone();
                        let t_theirs = all_targets.clone();
                        let t_del = delete_targets.clone();
                        let t_res = all_targets.clone();
                        let fp_ours = folder_rel_ctx.clone();
                        let fp_theirs = folder_rel_ctx.clone();
                        let fp_del = folder_rel_ctx.clone();
                        let fp_res = folder_rel_ctx.clone();
                        let fp_copy = folder_rel_ctx.clone();
                        let full_reveal = folder_full_ctx.clone();

                        let mut menu = menu
                            .item(
                                PopupMenuItem::new(match lang {
                                    corallum_workspace::AppLanguage::ZhCn => {
                                        format!("全部使用本地 (Ours) — {count}")
                                    }
                                    corallum_workspace::AppLanguage::EnUs => {
                                        format!("Use Ours for All ({count})")
                                    }
                                })
                                .on_click(move |_, window, cx| {
                                    let entity = e_ours.clone();
                                    let targets = t_ours.clone();
                                    let mut body = match lang {
                                        corallum_workspace::AppLanguage::ZhCn => format!(
                                            "确定将目录 `{fp_ours}` 下的 {count} 个冲突文件全部使用本地版本 (Ours) 并标记已解决吗？"
                                        ),
                                        corallum_workspace::AppLanguage::EnUs => format!(
                                            "Resolve all {count} conflicted file(s) under `{fp_ours}` using Ours?"
                                        ),
                                    };
                                    if ours_rm_count > 0 {
                                        body.push_str(&match lang {
                                            corallum_workspace::AppLanguage::ZhCn => format!(
                                                "\n（其中 {ours_rm_count} 个 DU/DD 删除冲突将执行 git rm）"
                                            ),
                                            corallum_workspace::AppLanguage::EnUs => format!(
                                                "\n({ours_rm_count} DU/DD conflict(s) will be removed via git rm)"
                                            ),
                                        });
                                    }
                                    dialogs::confirm_dialog(
                                        window,
                                        cx,
                                        crate::i18n::tr(
                                            lang,
                                            "批量使用本地 (Ours)",
                                            "Batch Use Ours",
                                        ),
                                        body,
                                        crate::i18n::tr(lang, "全部使用 Ours", "Use Ours"),
                                        false,
                                        move |_, _, cx| {
                                            let targets = targets.clone();
                                            entity.update(cx, |this, cx| {
                                                this.run_simple_op_scoped(
                                                    "批量采纳 Ours",
                                                    RefreshScope::STATUS
                                                        | RefreshScope::OPERATION_STATE,
                                                    cx,
                                                    move |runner, root| {
                                                        execute_batch_conflict_action(
                                                            &runner,
                                                            &root,
                                                            &targets,
                                                            BatchConflictAction::Ours,
                                                        )
                                                    },
                                                );
                                            });
                                        },
                                    );
                                }),
                            )
                            .item(
                                PopupMenuItem::new(match lang {
                                    corallum_workspace::AppLanguage::ZhCn => {
                                        format!("全部使用对方 (Theirs) — {count}")
                                    }
                                    corallum_workspace::AppLanguage::EnUs => {
                                        format!("Use Theirs for All ({count})")
                                    }
                                })
                                .on_click(move |_, window, cx| {
                                    let entity = e_theirs.clone();
                                    let targets = t_theirs.clone();
                                    let mut body = match lang {
                                        corallum_workspace::AppLanguage::ZhCn => format!(
                                            "确定将目录 `{fp_theirs}` 下的 {count} 个冲突文件全部使用对方版本 (Theirs) 并标记已解决吗？"
                                        ),
                                        corallum_workspace::AppLanguage::EnUs => format!(
                                            "Resolve all {count} conflicted file(s) under `{fp_theirs}` using Theirs?"
                                        ),
                                    };
                                    if theirs_rm_count > 0 {
                                        body.push_str(&match lang {
                                            corallum_workspace::AppLanguage::ZhCn => format!(
                                                "\n（其中 {theirs_rm_count} 个 UD/DD 删除冲突将执行 git rm）"
                                            ),
                                            corallum_workspace::AppLanguage::EnUs => format!(
                                                "\n({theirs_rm_count} UD/DD conflict(s) will be removed via git rm)"
                                            ),
                                        });
                                    }
                                    dialogs::confirm_dialog(
                                        window,
                                        cx,
                                        crate::i18n::tr(
                                            lang,
                                            "批量使用对方 (Theirs)",
                                            "Batch Use Theirs",
                                        ),
                                        body,
                                        crate::i18n::tr(lang, "全部使用 Theirs", "Use Theirs"),
                                        false,
                                        move |_, _, cx| {
                                            let targets = targets.clone();
                                            entity.update(cx, |this, cx| {
                                                this.run_simple_op_scoped(
                                                    "批量采纳 Theirs",
                                                    RefreshScope::STATUS
                                                        | RefreshScope::OPERATION_STATE,
                                                    cx,
                                                    move |runner, root| {
                                                        execute_batch_conflict_action(
                                                            &runner,
                                                            &root,
                                                            &targets,
                                                            BatchConflictAction::Theirs,
                                                        )
                                                    },
                                                );
                                            });
                                        },
                                    );
                                }),
                            );
                        if delete_count > 0 {
                            menu = menu.item(
                                PopupMenuItem::new(match lang {
                                    corallum_workspace::AppLanguage::ZhCn => {
                                        format!("全部接受删除 (仅 UD/DU · {delete_count})")
                                    }
                                    corallum_workspace::AppLanguage::EnUs => {
                                        format!("Accept Delete (UD/DU only · {delete_count})")
                                    }
                                })
                                .on_click(move |_, window, cx| {
                                    let entity = e_del.clone();
                                    let targets = t_del.clone();
                                    dialogs::confirm_dialog(
                                        window,
                                        cx,
                                        crate::i18n::tr(
                                            lang,
                                            "批量接受删除",
                                            "Batch Accept Delete",
                                        ),
                                        match lang {
                                            corallum_workspace::AppLanguage::ZhCn => format!(
                                                "确定对目录 `{fp_del}` 下的 {delete_count} 个删除冲突（UD/DU/DD）执行 git rm 吗？\n不会影响其他内容冲突（UU/AA）文件。"
                                            ),
                                            corallum_workspace::AppLanguage::EnUs => format!(
                                                "Remove {delete_count} delete conflict(s) (UD/DU/DD) under `{fp_del}` via git rm?\nContent conflicts (UU/AA) will not be touched."
                                            ),
                                        },
                                        crate::i18n::tr(lang, "接受删除", "Accept Delete"),
                                        true,
                                        move |_, _, cx| {
                                            let targets = targets.clone();
                                            entity.update(cx, |this, cx| {
                                                this.run_simple_op_scoped(
                                                    "批量接受删除",
                                                    RefreshScope::STATUS
                                                        | RefreshScope::OPERATION_STATE,
                                                    cx,
                                                    move |runner, root| {
                                                        execute_batch_conflict_action(
                                                            &runner,
                                                            &root,
                                                            &targets,
                                                            BatchConflictAction::AcceptDeleteOnly,
                                                        )
                                                    },
                                                );
                                            });
                                        },
                                    );
                                }),
                            );
                        }
                        menu.item(
                            PopupMenuItem::new(match lang {
                                corallum_workspace::AppLanguage::ZhCn => {
                                    format!("全部标记已解决 — {count}")
                                }
                                corallum_workspace::AppLanguage::EnUs => {
                                    format!("Mark All Resolved ({count})")
                                }
                            })
                            .on_click(move |_, window, cx| {
                                let entity = e_res.clone();
                                let targets = t_res.clone();
                                dialogs::confirm_dialog(
                                    window,
                                    cx,
                                    crate::i18n::tr(
                                        lang,
                                        "批量标记已解决",
                                        "Batch Mark Resolved",
                                    ),
                                    match lang {
                                        corallum_workspace::AppLanguage::ZhCn => format!(
                                            "确定将目录 `{fp_res}` 下的 {count} 个冲突文件全部执行 git add 标记为已解决吗？"
                                        ),
                                        corallum_workspace::AppLanguage::EnUs => format!(
                                            "Run git add on all {count} conflicted file(s) under `{fp_res}`?"
                                        ),
                                    },
                                    crate::i18n::tr(lang, "标记已解决", "Mark Resolved"),
                                    false,
                                    move |_, _, cx| {
                                        let targets = targets.clone();
                                        entity.update(cx, |this, cx| {
                                            this.run_simple_op_scoped(
                                                "批量标记已解决",
                                                RefreshScope::STATUS
                                                    | RefreshScope::OPERATION_STATE,
                                                cx,
                                                move |runner, root| {
                                                    execute_batch_conflict_action(
                                                        &runner,
                                                        &root,
                                                        &targets,
                                                        BatchConflictAction::MarkResolved,
                                                    )
                                                },
                                            );
                                        });
                                    },
                                );
                            }),
                        )
                        .separator()
                        .item(
                            PopupMenuItem::new(crate::i18n::tr(
                                lang,
                                "复制目录路径",
                                "Copy Folder Path",
                            ))
                            .on_click(move |_, _, cx| {
                                cx.write_to_clipboard(ClipboardItem::new_string(fp_copy.clone()));
                            }),
                        )
                        .item(
                            PopupMenuItem::new(crate::i18n::tr(
                                lang,
                                "在文件管理器中显示",
                                "Reveal in File Manager",
                            ))
                            .on_click(move |_, _, cx| {
                                let full_reveal = full_reveal.clone();
                                e_reveal.update(cx, |this, cx| {
                                    this.reveal_path_with_feedback(&full_reveal, cx);
                                });
                            }),
                        )
                    })
                    .child(div().w(px(12.)).text_color(muted_fg).child(if collapsed {
                        "▸"
                    } else {
                        "▾"
                    }))
                    .child(div().text_color(muted_fg).child("📁"))
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .truncate()
                            .font_weight(FontWeight::MEDIUM)
                            .child((*folder).to_string()),
                    )
                    .child(div().text_color(muted_fg).child(format!("{count}")))
                    .into_any_element(),
            );
            if !collapsed {
                self.render_conflict_tree(
                    child,
                    &folder_path,
                    depth + 1,
                    collapsed_folders,
                    use_external,
                    muted,
                    muted_fg,
                    danger,
                    primary_fg,
                    out,
                    cx,
                );
            }
        }
        for (leaf, entry) in &node.leaves {
            out.push(self.render_conflict_row(
                entry,
                leaf,
                indent,
                use_external,
                lang,
                muted,
                danger,
                primary_fg,
                cx,
            ));
        }
    }

    /// Reveal `path` in the OS file manager, falling back to its parent folder
    /// when the file itself is missing (e.g. a delete-side merge conflict), and
    /// surface failures as an inline error notice instead of silently ignoring
    /// them.
    fn reveal_path_with_feedback(&mut self, path: &Path, cx: &mut Context<Self>) {
        let platform = AppState::platform(cx);
        let mut result = platform.reveal_in_file_manager(path);
        if matches!(&result, Err(corallum_platform::PlatformError::NotFound(_)))
            && let Some(parent) = path.parent().filter(|parent| parent.exists())
        {
            result = platform.reveal_in_file_manager(parent);
        }
        if let Err(err) = result {
            self.notice = Some((format!("打开资源管理器失败：{err}"), true));
        }
        cx.notify();
    }

    #[allow(clippy::too_many_arguments)]
    fn render_conflict_row(
        &self,
        entry: &StatusEntry,
        display_name: &str,
        indent: Pixels,
        use_external: bool,
        lang: corallum_workspace::AppLanguage,
        muted: Hsla,
        danger: Hsla,
        primary_fg: Hsla,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let path = entry.path.clone();
        let code = entry.code();
        let is_delete_conflict = matches!(code.as_str(), "UD" | "DU");
        let entry_btn = entry.clone();
        let entry_dbl = entry.clone();
        let entry_ctx_auto = entry.clone();
        let entry_ctx_builtin = entry.clone();
        let p_ctx_ext = path.clone();
        let p_ctx_ours = path.clone();
        let p_ctx_theirs = path.clone();
        let p_ctx_del = path.clone();
        let p_ctx_resolve = path.clone();
        let p_cp = path.clone();
        let repo_root = self.repo.read(cx).root.clone();
        let full_path = repo_root.join(&path);
        let entity = cx.entity();
        let resolve_tip = if use_external {
            crate::i18n::tr(
                lang,
                "使用设置中配置的外部合并工具解决该冲突",
                "Resolve this conflict using the configured external merge tool",
            )
        } else {
            crate::i18n::tr(
                lang,
                "使用内置三方合并视图解决该冲突（可在设置中切换外部合并工具）",
                "Resolve this conflict with the built-in 3-way merge view (configurable in Settings)",
            )
        };

        h_flex()
            .id(ElementId::from(format!(
                "conflict-row:{}:{}",
                self.id, path
            )))
            .w_full()
            .pl(indent)
            .pr_2()
            .py_1()
            .rounded_md()
            .gap_2()
            .items_center()
            .cursor_pointer()
            .hover(|style| style.bg(muted.opacity(0.5)))
            .on_click(cx.listener(move |this, ev: &ClickEvent, window, cx| {
                if ev.click_count() >= 2 {
                    this.resolve_conflict_according_to_settings(entry_dbl.clone(), window, cx);
                }
            }))
            .context_menu(move |menu, _window, _cx| {
                let e_auto = entity.clone();
                let e_builtin = entity.clone();
                let e_ext = entity.clone();
                let e_ours = entity.clone();
                let e_theirs = entity.clone();
                let e_del = entity.clone();
                let e_res = entity.clone();
                let entry_auto = entry_ctx_auto.clone();
                let entry_builtin = entry_ctx_builtin.clone();
                let p_ext = p_ctx_ext.clone();
                let p_ours = p_ctx_ours.clone();
                let p_theirs = p_ctx_theirs.clone();
                let p_del = p_ctx_del.clone();
                let p_res = p_ctx_resolve.clone();
                let p_cp_item = p_cp.clone();
                let full_item = full_path.clone();
                let e_reveal = entity.clone();

                let mut menu = menu
                    .item(
                        PopupMenuItem::new(crate::i18n::tr(lang, "解决冲突", "Resolve Conflict"))
                            .on_click(move |_, window, cx| {
                                e_auto.update(cx, |this, cx| {
                                    this.resolve_conflict_according_to_settings(
                                        entry_auto.clone(),
                                        window,
                                        cx,
                                    );
                                });
                            }),
                    )
                    .item(
                        PopupMenuItem::new(crate::i18n::tr(
                            lang,
                            "内置三方解决",
                            "Built-in 3-Way Merge",
                        ))
                        .on_click(move |_, window, cx| {
                            e_builtin.update(cx, |this, cx| {
                                this.open_merge_resolver(entry_builtin.clone(), window, cx);
                            });
                        }),
                    )
                    .item(
                        PopupMenuItem::new(i18n::t(lang, "conflict.external_merge")).on_click(
                            move |_, _, cx| {
                                e_ext.update(cx, |this, cx| {
                                    this.launch_merge_for_path(p_ext.clone(), cx);
                                });
                            },
                        ),
                    )
                    .separator()
                    .item(PopupMenuItem::new(i18n::t(lang, "conflict.ours")).on_click(
                        move |_, _, cx| {
                            let p = p_ours.clone();
                            e_ours.update(cx, |this, cx| {
                                this.run_simple_op_scoped(
                                    "采纳 Ours",
                                    RefreshScope::STATUS | RefreshScope::OPERATION_STATE,
                                    cx,
                                    move |runner, root| {
                                        advanced_ops::checkout_ours(&runner, &root, &p)
                                            .and_then(|()| {
                                                advanced_ops::mark_resolved(&runner, &root, &p)
                                            })
                                            .map_err(|err| err.to_string())
                                    },
                                );
                            });
                        },
                    ))
                    .item(
                        PopupMenuItem::new(i18n::t(lang, "conflict.theirs")).on_click(
                            move |_, _, cx| {
                                let p = p_theirs.clone();
                                e_theirs.update(cx, |this, cx| {
                                    this.run_simple_op_scoped(
                                        "采纳 Theirs",
                                        RefreshScope::STATUS | RefreshScope::OPERATION_STATE,
                                        cx,
                                        move |runner, root| {
                                            advanced_ops::checkout_theirs(&runner, &root, &p)
                                                .and_then(|()| {
                                                    advanced_ops::mark_resolved(&runner, &root, &p)
                                                })
                                                .map_err(|err| err.to_string())
                                        },
                                    );
                                });
                            },
                        ),
                    );
                if is_delete_conflict {
                    menu = menu.item(
                        PopupMenuItem::new(crate::i18n::tr(
                            lang,
                            "接受删除 (git rm)",
                            "Accept Delete (git rm)",
                        ))
                        .on_click(move |_, _, cx| {
                            let p = p_del.clone();
                            e_del.update(cx, |this, cx| {
                                this.run_simple_op_scoped(
                                    "接受删除",
                                    RefreshScope::STATUS | RefreshScope::OPERATION_STATE,
                                    cx,
                                    move |runner, root| {
                                        advanced_ops::accept_delete(&runner, &root, &p)
                                            .map_err(|err| err.to_string())
                                    },
                                );
                            });
                        }),
                    );
                }
                menu.item(
                    PopupMenuItem::new(i18n::t(lang, "conflict.resolved")).on_click(
                        move |_, _, cx| {
                            let p = p_res.clone();
                            e_res.update(cx, |this, cx| {
                                this.run_simple_op_scoped(
                                    "标记已解决",
                                    RefreshScope::STATUS | RefreshScope::OPERATION_STATE,
                                    cx,
                                    move |runner, root| {
                                        advanced_ops::mark_resolved(&runner, &root, &p)
                                            .map_err(|err| err.to_string())
                                    },
                                );
                            });
                        },
                    ),
                )
                .separator()
                .item(
                    PopupMenuItem::new(crate::i18n::tr(lang, "复制路径", "Copy Path")).on_click(
                        move |_, _, cx| {
                            cx.write_to_clipboard(ClipboardItem::new_string(p_cp_item.clone()));
                        },
                    ),
                )
                .item(
                    PopupMenuItem::new(crate::i18n::tr(
                        lang,
                        "在文件管理器中显示",
                        "Reveal in File Manager",
                    ))
                    .on_click(move |_, _, cx| {
                        let p = full_item.clone();
                        e_reveal.update(cx, |this, cx| {
                            this.reveal_path_with_feedback(&p, cx);
                        });
                    }),
                )
            })
            .child(widgets::chip(code, danger, primary_fg))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .truncate()
                    .text_xs()
                    .child(display_name.to_string()),
            )
            .child(
                Button::new(format!("conflict-resolve:{}:{}", self.id, path))
                    .ghost()
                    .compact()
                    .icon(widgets::btn_icon("icons/git-merge.svg"))
                    .tooltip(resolve_tip)
                    .on_click(cx.listener(move |this, _, window, cx| {
                        this.resolve_conflict_according_to_settings(entry_btn.clone(), window, cx);
                    })),
            )
            .into_any_element()
    }

    fn resolve_conflict_according_to_settings(
        &mut self,
        entry: StatusEntry,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if AppState::resolve_merge_tool(cx).is_some() {
            self.launch_merge_for_path(entry.path, cx);
        } else {
            self.open_merge_resolver(entry, window, cx);
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn render_change_row(
        &self,
        kind: ChangeKind,
        entry: &StatusEntry,
        display_name: &str,
        indent: Pixels,
        unborn: bool,
        mono: &SharedString,
        muted: Hsla,
        muted_fg: Hsla,
        primary: Hsla,
        danger: Hsla,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let path = entry.path.clone();
        let selection = match kind {
            ChangeKind::Staged => DiffSelection::Staged(path.clone()),
            ChangeKind::Unstaged => DiffSelection::Unstaged(path.clone()),
            ChangeKind::Untracked => DiffSelection::Untracked(path.clone()),
        };
        let selected = self.diff_selection.as_ref() == Some(&selection)
            || self.selected_change_paths.contains(&path);
        let selection_click = selection.clone();
        let multi_path = path.clone();
        let dbl_path = path.clone();
        let ctx_path = path.clone();
        let repo_root = self.repo.read(cx).root.clone();
        let lang = AppState::language(cx);
        let entity = cx.entity();

        let mut row = h_flex()
            .id(ElementId::from(format!(
                "change-row:{:?}:{}:{}",
                self.id,
                kind.slug(),
                path
            )))
            .w_full()
            .pl(indent)
            .pr_2()
            .py_1()
            .rounded_none()
            .gap_2()
            .items_center()
            .cursor_pointer()
            .hover(|style| style.bg(muted.opacity(0.5)))
            .on_click(cx.listener(move |this, ev: &ClickEvent, _window, cx| {
                if ev.click_count() >= 2 {
                    let p = dbl_path.clone();
                    match kind {
                        ChangeKind::Staged => {
                            let undo_path = p.clone();
                            this.run_simple_op_with_undo(
                                "取消暂存",
                                Some(crate::repo_entity::UndoAction::StagePaths {
                                    paths: vec![undo_path.clone()],
                                    label: format!("取消暂存 {undo_path}"),
                                }),
                                cx,
                                move |runner, root| {
                                    ops::unstage_files(&runner, &root, &[p], unborn)
                                        .map_err(|err| err.to_string())
                                },
                            );
                        }
                        ChangeKind::Unstaged | ChangeKind::Untracked => {
                            let undo_path = p.clone();
                            this.run_simple_op_with_undo(
                                "暂存文件",
                                Some(crate::repo_entity::UndoAction::UnstagePaths {
                                    paths: vec![undo_path.clone()],
                                    label: format!("暂存 {undo_path}"),
                                }),
                                cx,
                                move |runner, root| {
                                    ops::stage_files(&runner, &root, &[p])
                                        .map_err(|err| err.to_string())
                                },
                            );
                        }
                    }
                    return;
                }
                if ev.modifiers().control || ev.modifiers().platform {
                    if !this.selected_change_paths.remove(&multi_path) {
                        this.selected_change_paths.insert(multi_path.clone());
                    }
                    cx.notify();
                    return;
                }
                this.selected_change_paths.clear();
                this.selected_change_paths.insert(multi_path.clone());
                this.inspector_mode = super::InspectorMode::Changes;
                this.load_diff(selection_click.clone(), false, cx);
                cx.notify();
            }))
            .context_menu(move |menu, _window, _cx| {
                let p_act = ctx_path.clone();
                let p_del = ctx_path.clone();
                let p_cp = ctx_path.clone();
                let full_path = repo_root.join(&ctx_path);
                let e_act = entity.clone();
                let e_del = entity.clone();
                let e_reveal = entity.clone();
                let menu = match kind {
                    ChangeKind::Staged => menu.item(
                        PopupMenuItem::new(crate::i18n::tr(
                            lang,
                            "取消暂存 (Unstage)",
                            "Unstage",
                        ))
                        .on_click(move |_, _, cx| {
                            let p = p_act.clone();
                            e_act.update(cx, |this, cx| {
                                this.run_simple_op_scoped(
                                    "取消暂存",
                                    RefreshScope::STATUS,
                                    cx,
                                    move |runner, root| {
                                        ops::unstage_files(&runner, &root, &[p], unborn)
                                            .map_err(|err| err.to_string())
                                    },
                                );
                            });
                        }),
                    ),
                    ChangeKind::Unstaged => menu
                        .item(
                            PopupMenuItem::new(crate::i18n::tr(lang, "暂存 (Stage)", "Stage"))
                                .on_click(move |_, _, cx| {
                            let p = p_act.clone();
                            e_act.update(cx, |this, cx| {
                                this.run_simple_op_scoped(
                                    "暂存文件",
                                    RefreshScope::STATUS,
                                    cx,
                                    move |runner, root| {
                                        ops::stage_files(&runner, &root, &[p])
                                            .map_err(|err| err.to_string())
                                    },
                                );
                            });
                        }))
                        .item(
                            PopupMenuItem::new("丢弃变更… (Discard)").on_click(
                                move |_, window, cx| {
                                    let entity = e_del.clone();
                                    let p = p_del.clone();
                                    dialogs::confirm_dialog(
                                        window,
                                        cx,
                                        "丢弃工作区修改",
                                        format!(
                                            "确定丢弃 `{p}` 的未暂存修改吗？此操作不可撤销。"
                                        ),
                                        "丢弃",
                                        true,
                                        move |_, _, cx| {
                                            let p = p.clone();
                                            entity.update(cx, |this, cx| {
                                                this.run_simple_op_scoped(
                                                    "丢弃修改",
                                                    RefreshScope::STATUS,
                                                    cx,
                                                    move |runner, root| {
                                                        ops::discard_files(
                                                            &runner,
                                                            &root,
                                                            &root,
                                                            &[DiscardTarget {
                                                                path: p,
                                                                untracked: false,
                                                            }],
                                                        )
                                                        .map_err(|err| err.to_string())
                                                    },
                                                );
                                            });
                                        },
                                    );
                                },
                            ),
                        ),
                    ChangeKind::Untracked => menu
                        .item(PopupMenuItem::new("暂存 (Stage)").on_click(move |_, _, cx| {
                            let p = p_act.clone();
                            e_act.update(cx, |this, cx| {
                                this.run_simple_op_scoped(
                                    "暂存文件",
                                    RefreshScope::STATUS,
                                    cx,
                                    move |runner, root| {
                                        ops::stage_files(&runner, &root, &[p])
                                            .map_err(|err| err.to_string())
                                    },
                                );
                            });
                        }))
                        .item(
                            PopupMenuItem::new("删除文件… (Delete)").on_click(
                                move |_, window, cx| {
                                    let entity = e_del.clone();
                                    let p = p_del.clone();
                                    dialogs::confirm_dialog(
                                        window,
                                        cx,
                                        "删除未追踪文件",
                                        format!(
                                            "确定删除未追踪文件 `{p}` 吗？文件将从磁盘移除，此操作不可撤销。"
                                        ),
                                        "删除",
                                        true,
                                        move |_, _, cx| {
                                            let p = p.clone();
                                            entity.update(cx, |this, cx| {
                                                this.run_simple_op_scoped(
                                                    "删除未追踪文件",
                                                    RefreshScope::STATUS,
                                                    cx,
                                                    move |runner, root| {
                                                        ops::discard_files(
                                                            &runner,
                                                            &root,
                                                            &root,
                                                            &[DiscardTarget {
                                                                path: p,
                                                                untracked: true,
                                                            }],
                                                        )
                                                        .map_err(|err| err.to_string())
                                                    },
                                                );
                                            });
                                        },
                                    );
                                },
                            ),
                        ),
                };
                let file_menu_plugins = crate::plugin_bridge::mounted_commands(
                    _cx,
                    corallum_plugin::PluginMountPoint::FileMenu,
                );
                let mut menu = menu
                    .separator()
                    .item(
                        PopupMenuItem::new(crate::i18n::tr(lang, "复制路径", "Copy Path"))
                            .on_click(move |_, _, cx| {
                                cx.write_to_clipboard(ClipboardItem::new_string(p_cp.clone()));
                            }),
                    )
                    .item(
                        PopupMenuItem::new(crate::i18n::tr(
                            lang,
                            "在文件管理器中显示",
                            "Reveal in File Manager",
                        ))
                        .on_click(move |_, _, cx| {
                            let p = full_path.clone();
                            e_reveal.update(cx, |this, cx| {
                                this.reveal_path_with_feedback(&p, cx);
                            });
                        }),
                    );
                let batch_paths: Vec<String> = {
                    let set = &entity.read(_cx).selected_change_paths;
                    if set.len() > 1 && set.contains(&ctx_path) {
                        set.iter().cloned().collect()
                    } else {
                        vec![]
                    }
                };
                if !batch_paths.is_empty() {
                    let count = batch_paths.len();
                    let bp_stage = batch_paths.clone();
                    let bp_unstage = batch_paths;
                    let e_bs = entity.clone();
                    let e_bu = entity.clone();
                    menu = menu
                        .separator()
                        .item(
                            PopupMenuItem::new(format!("批量暂存选中 ({count})")).on_click(
                                move |_, _, cx| {
                                    let paths = bp_stage.clone();
                                    e_bs.update(cx, |this, cx| {
                                        this.selected_change_paths.clear();
                                        this.run_simple_op_scoped(
                                            "批量暂存",
                                            RefreshScope::STATUS,
                                            cx,
                                            move |runner, root| {
                                                ops::stage_files(&runner, &root, &paths)
                                                    .map_err(|err| err.to_string())
                                            },
                                        );
                                    });
                                },
                            ),
                        )
                        .item(
                            PopupMenuItem::new(format!("批量取消暂存选中 ({count})")).on_click(
                                move |_, _, cx| {
                                    let paths = bp_unstage.clone();
                                    e_bu.update(cx, |this, cx| {
                                        this.selected_change_paths.clear();
                                        this.run_simple_op_scoped(
                                            "批量取消暂存",
                                            RefreshScope::STATUS,
                                            cx,
                                            move |runner, root| {
                                                ops::unstage_files(&runner, &root, &paths, unborn)
                                                    .map_err(|err| err.to_string())
                                            },
                                        );
                                    });
                                },
                            ),
                        );
                }
                if !file_menu_plugins.is_empty() {
                    menu = menu.separator();
                    for cmd in file_menu_plugins {
                        let pid = cmd.plugin_id.clone();
                        let cid = cmd.command_id.clone();
                        let fpath = ctx_path.clone();
                        let view = entity.clone();
                        menu = menu.item(PopupMenuItem::new(cmd.title).on_click(
                            move |_, window, cx| {
                                crate::plugin_bridge::invoke_from_repo_view(
                                    view.clone(),
                                    pid.clone(),
                                    cid.clone(),
                                    None,
                                    None,
                                    Some(fpath.clone()),
                                    window,
                                    cx,
                                );
                            },
                        ));
                    }
                }
                menu
            });
        if selected {
            row = row.bg(primary.opacity(0.12));
        }

        let code_color = match kind {
            ChangeKind::Staged => primary,
            ChangeKind::Unstaged => danger,
            ChangeKind::Untracked => muted_fg,
        };
        row = row.child(
            div()
                .font_family(mono.clone())
                .text_xs()
                .text_color(code_color)
                .child(entry.code()),
        );

        let mut label = v_flex().flex_1().min_w_0();
        if let Some(orig) = &entry.orig_path {
            label = label.child(
                div()
                    .text_xs()
                    .text_color(muted_fg)
                    .truncate()
                    .child(format!("{orig} →")),
            );
        }
        label = label.child(div().text_xs().truncate().child(display_name.to_string()));
        row.child(label).into_any_element()
    }

    fn render_commit_composer(&mut self, cx: &mut Context<Self>) -> AnyElement {
        let lang = AppState::language(cx);
        let theme = cx.theme();
        let border = theme.border;
        let muted = theme.muted;
        let muted_fg = theme.muted_foreground;
        let fg = theme.foreground;
        let primary = theme.primary;
        let primary_fg = theme.primary_foreground;
        let danger = theme.danger;

        let (staged_count, _unborn) = {
            let repo = self.repo.read(cx);
            (repo.status.staged.len(), repo.status.branch.is_unborn())
        };
        let amend = self.amend_mode;
        let busy = self.busy_label.is_some();
        let committing = self
            .busy_label
            .as_deref()
            .is_some_and(|label| label.starts_with("提交") || label.starts_with("Amend"));

        let amend_btn = if amend {
            Button::new("composer-amend-cancel")
                .outline()
                .label("取消 Amend")
                .tooltip("退出 Amend 模式并恢复之前输入的提交草稿")
                .on_click(cx.listener(|this, _, window, cx| {
                    this.disable_amend(window, cx);
                }))
        } else {
            Button::new("composer-amend-enable")
                .ghost()
                .label(crate::i18n::tr(lang, "Amend 上次提交", "Amend Last"))
                .tooltip(crate::i18n::tr(
                    lang,
                    "修改并追加当前暂存变更到上一次提交（git commit --amend）",
                    "Amend staged changes into the previous commit (git commit --amend)",
                ))
                .on_click(cx.listener(|this, _, window, cx| {
                    this.enable_amend(window, cx);
                }))
        };

        let mut composer = v_flex()
            .gap_2()
            .p_3()
            .rounded_lg()
            .border_1()
            .border_color(border)
            .bg(muted.opacity(0.25))
            .child(
                h_flex()
                    .w_full()
                    .items_center()
                    .gap_2()
                    .child(widgets::section_title(
                        crate::i18n::tr(lang, "提交 (Commit)", "Commit"),
                        fg,
                    ))
                    .child(div().flex_1())
                    .child(
                        if self.sign_commit {
                            Button::new("composer-sign-toggle").primary()
                        } else {
                            Button::new("composer-sign-toggle").ghost()
                        }
                        .compact()
                        .label(if self.sign_commit {
                            "签名 -S: 开"
                        } else {
                            "签名 -S"
                        })
                        .tooltip(crate::i18n::tr(
                            lang,
                            "开启或关闭 GPG / SSH 提交签名（git commit -S）",
                            "Toggle GPG/SSH commit signing (git commit -S)",
                        ))
                        .on_click(cx.listener(|this, _, _window, cx| {
                            this.sign_commit = !this.sign_commit;
                            cx.notify();
                        })),
                    )
                    .child(amend_btn),
            );

        if amend {
            composer = composer.child(
                h_flex()
                    .gap_2()
                    .items_center()
                    .child(widgets::chip("Amend 模式", primary, primary_fg))
                    .child(
                        div()
                            .text_xs()
                            .text_color(muted_fg)
                            .child("将改写最近一次提交（保持其父提交不变）"),
                    ),
            );
        }

        composer = composer.child(Textarea::new(&self.message_input).h(px(88.)));

        let history = self.message_history.clone();
        if !history.is_empty() {
            let mut row = h_flex().w_full().gap_1().items_center().flex_wrap();
            row = row.child(div().text_xs().text_color(muted_fg).child("最近提交信息："));
            for (index, msg) in history.iter().take(4).enumerate() {
                let first_line = msg.lines().next().unwrap_or("").to_string();
                let label: String = first_line.chars().take(26).collect();
                let value = msg.clone();
                row = row.child(
                    Button::new(format!("composer-history:{:?}:{}", self.id, index))
                        .ghost()
                        .compact()
                        .label(label)
                        .tooltip(crate::i18n::tr(
                            lang,
                            "点击复用该条历史提交信息",
                            "Reuse this commit message",
                        ))
                        .on_click(cx.listener(move |this, _, window, cx| {
                            let value = value.clone();
                            this.message_input.update(cx, |state, cx| {
                                state.set_value(value.as_str(), window, cx);
                            });
                            cx.notify();
                        })),
                );
            }
            composer = composer.child(row);
        }

        let commit_label = if amend { "Amend 提交" } else { "提交" };
        let commit_btn = Button::new("composer-commit")
            .primary()
            .label(commit_label)
            .tooltip(crate::i18n::tr(
                lang,
                "将当前暂存区的变更提交到本地仓库（会先执行启用的 Pre-commit Hooks）",
                "Commit staged changes locally (runs enabled pre-commit hooks first)",
            ))
            .loading(committing)
            .on_click(cx.listener(|this, _, window, cx| {
                this.do_commit(window, cx);
            }));

        let hint = if amend {
            "Amend 模式：可仅修改提交信息，或同时提交暂存的更改。".to_string()
        } else if staged_count == 0 {
            "请先暂存要提交的更改（至少一个已暂存文件）。".to_string()
        } else {
            format!("已暂存 {staged_count} 个文件")
        };

        composer
            .child(
                h_flex()
                    .w_full()
                    .items_center()
                    .gap_2()
                    .child(commit_btn)
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .text_xs()
                            .text_color(if staged_count == 0 && !amend {
                                danger
                            } else {
                                muted_fg
                            })
                            .child(hint),
                    )
                    .child(if self.hook_cancel_token.is_some() {
                        Button::new("composer-hooks-cancel")
                            .outline()
                            .compact()
                            .label("取消 Hook")
                            .tooltip("中止正在执行的 Pre-commit Hooks 检查")
                            .on_click(cx.listener(|this, _, _window, cx| {
                                if let Some(tok) = this.hook_cancel_token.take() {
                                    tok.cancel();
                                }
                                this.busy_label = None;
                                this.notice = Some(("已取消提交前 Hook".to_string(), false));
                                cx.notify();
                            }))
                            .into_any_element()
                    } else if busy && !committing {
                        div()
                            .text_xs()
                            .text_color(muted_fg)
                            .child("其他操作进行中…")
                            .into_any_element()
                    } else {
                        div().size_0().into_any_element()
                    }),
            )
            .into_any_element()
    }

    fn enable_amend(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.amend_mode {
            return;
        }
        let Some(head_oid) = self.repo.read(cx).head_oid().map(str::to_string) else {
            self.notice = Some(("仓库尚无提交，无法 Amend".to_string(), true));
            cx.notify();
            return;
        };
        let draft = self.message_input.read(cx).value().to_string();
        self.pre_amend_draft = Some(draft);
        self.amend_mode = true;
        let gix_cache = AppState::gix_cache(cx);
        let (repo_key, root) = {
            let repo = self.repo.read(cx);
            (repo.repo_key.clone(), repo.root.clone())
        };
        cx.spawn_in(window, async move |this, cx| {
            let result = cx
                .background_executor()
                .spawn(async move {
                    let gix = gix_cache
                        .get_or_open(&repo_key, &root)
                        .map_err(|err| err.to_string())?;
                    gix.get_commit(&head_oid).map_err(|err| err.to_string())
                })
                .await;
            let _ = this.update_in(cx, |this, window, cx| {
                match result {
                    Ok(detail) => {
                        let message = detail.message.trim_end().to_string();
                        this.message_input.update(cx, |state, cx| {
                            state.set_value(message.as_str(), window, cx);
                        });
                    }
                    Err(err) => {
                        this.notice = Some((format!("读取上次提交信息失败：{err}"), true));
                    }
                }
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    fn disable_amend(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if !self.amend_mode {
            return;
        }
        self.amend_mode = false;
        let draft = self.pre_amend_draft.take().unwrap_or_default();
        self.message_input.update(cx, |state, cx| {
            state.set_value(draft.as_str(), window, cx);
        });
        cx.notify();
    }

    fn launch_merge_for_path(&mut self, rel_path: String, cx: &mut Context<Self>) {
        let Some((program, args)) = AppState::resolve_merge_tool(cx) else {
            self.notice = Some(("未检测到外部合并工具，请在“设置”中配置。".to_string(), true));
            cx.notify();
            return;
        };
        let runner = AppState::runner(cx);
        let platform = AppState::platform(cx);
        let root = self.repo.read(cx).root.clone();
        self.set_busy(Some("等待外部合并工具退出…"), cx);
        cx.spawn(async move |this, cx| {
            let result = cx
                .background_executor()
                .spawn(async move {
                    external_tools::launch_external_merge(
                        &runner, &*platform, &root, &rel_path, &program, &args,
                    )
                    .map_err(|err| err.to_string())
                })
                .await;
            let _ = this.update(cx, |this, cx| {
                this.busy_label = None;
                match result {
                    Ok(res) if res.conflict_markers_cleared => {
                        this.notice = Some((
                            "外部合并完成（未检测到冲突标记），可点击“标记已解决”。".to_string(),
                            false,
                        ));
                    }
                    Ok(_) => {
                        this.notice = Some((
                            "外部合并工具已退出，但文件中仍检测到冲突标记。".to_string(),
                            true,
                        ));
                    }
                    Err(err) => {
                        this.notice = Some((format!("启动外部合并工具失败：{err}"), true));
                    }
                }
                this.repo.update(cx, |repo, cx| {
                    repo.refresh(RefreshScope::STATUS | RefreshScope::OPERATION_STATE, cx)
                });
                cx.notify();
            });
        })
        .detach();
    }

    pub(super) fn do_commit(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.busy_label.is_some() {
            return;
        }
        let message = self.message_input.read(cx).value().to_string();
        let trimmed = message.trim().to_string();
        if trimmed.is_empty() {
            self.notice = Some(("提交信息不能为空".to_string(), true));
            cx.notify();
            return;
        }
        let amend = self.amend_mode;
        let sign = self.sign_commit;

        // Gather enabled pre-commit hooks from `config.toml`.
        let (hooks, max_concurrency) = {
            let cfg = AppState::get(cx).config.config();
            let enabled: Vec<_> = cfg
                .pre_commit_hooks
                .iter()
                .filter(|h| h.enabled)
                .cloned()
                .collect();
            (enabled, cfg.pre_commit_max_concurrency)
        };

        // Zero enabled hooks → commit immediately with zero modal or extra threads.
        if hooks.is_empty() {
            self.execute_git_commit(trimmed, amend, sign, window, cx);
            return;
        }

        let (root, branch, staged_files) = {
            let repo = self.repo.read(cx);
            (
                repo.root.clone(),
                repo.status.branch.branch.clone().unwrap_or_default(),
                repo.status
                    .staged
                    .iter()
                    .map(|e| e.path.clone())
                    .collect::<Vec<_>>(),
            )
        };
        let ctx = corallum_workspace::pre_commit::PreCommitContext {
            repo_path: root,
            branch,
            message: trimmed.clone(),
            amend,
            sign,
            staged_files,
        };
        let token = corallum_core::cli::CancellationToken::new();
        self.hook_cancel_token = Some(token.clone());
        self.set_busy(
            Some(&format!("正在执行提交前 Hook ({} 个)…", hooks.len())),
            cx,
        );
        self.notice = None;

        let platform = AppState::platform(cx);
        let runner = AppState::runner(cx);
        let token_bg = token.clone();
        cx.spawn_in(window, async move |this, cx| {
            let report = cx
                .background_executor()
                .spawn(async move {
                    corallum_workspace::pre_commit::run_pre_commit_hooks(
                        platform,
                        runner,
                        &hooks,
                        &ctx,
                        max_concurrency,
                        Some(token_bg),
                    )
                })
                .await;
            let _ = this.update_in(cx, |this, window, cx| {
                this.hook_cancel_token = None;
                this.busy_label = None;
                this.progress = None;
                if token.is_cancelled() {
                    this.notice = Some(("已取消提交前 Hook".to_string(), false));
                    cx.notify();
                    return;
                }
                if report.all_passed {
                    // All hooks passed → NO confirmation modal, commit directly!
                    this.execute_git_commit(trimmed, amend, sign, window, cx);
                } else {
                    this.open_pre_commit_failure_dialog(report, trimmed, amend, sign, window, cx);
                    cx.notify();
                }
            });
        })
        .detach();
    }

    pub(super) fn execute_git_commit(
        &mut self,
        trimmed: String,
        amend: bool,
        sign: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.set_busy(
            Some(if amend {
                "Amend 提交中…"
            } else {
                "提交中…"
            }),
            cx,
        );
        self.notice = None;
        let runner = AppState::runner(cx);
        let root = self.repo.read(cx).root.clone();
        let prev_head_oid = self.repo.read(cx).head_oid().map(str::to_string);
        let platform = AppState::platform(cx);

        cx.spawn_in(window, async move |this, cx| {
            let message_bg = trimmed.clone();
            let root_bg = root.clone();
            let result = cx
                .background_executor()
                .spawn(async move {
                    let outcome =
                        ops::commit_with_options(&runner, &root_bg, &message_bg, amend, sign);
                    outcome.map(|_oid| ()).map_err(|err| err.to_string())
                })
                .await;
            let _ = this.update_in(cx, |this, window, cx| {
                this.busy_label = None;
                this.progress = None;
                match result {
                    Ok(()) => {
                        if let Some(prev_oid) = prev_head_oid {
                            let label = if amend {
                                "Amend 提交".to_string()
                            } else {
                                "提交".to_string()
                            };
                            this.repo.update(cx, |repo, _| {
                                repo.push_undo(crate::repo_entity::UndoAction::RestoreHead {
                                    prev_oid,
                                    hard: false,
                                    label,
                                });
                            });
                        }
                        this.notice = Some((
                            if amend {
                                "Amend 提交 成功".to_string()
                            } else {
                                "提交 成功".to_string()
                            },
                            false,
                        ));
                        this.message_input.update(cx, |state, cx| {
                            state.set_value("", window, cx);
                        });
                        this.amend_mode = false;
                        this.pre_amend_draft = None;
                        let branch_now = this
                            .repo
                            .read(cx)
                            .status
                            .branch
                            .branch
                            .clone()
                            .unwrap_or_default();
                        crate::plugin_bridge::dispatch_event(
                            corallum_plugin::PluginEventKind::CommitCreated,
                            root.display().to_string(),
                            branch_now,
                            String::new(),
                            String::new(),
                            Some(cx.entity()),
                            cx,
                        );
                        let key = platform.repo_path_key(&root);
                        {
                            let state = cx.global_mut::<AppState>();
                            state.recent.record_commit_message(&key, &trimmed);
                            let _ = state.recent.save();
                        }
                        this.message_history = AppState::get(cx).recent.commit_messages(&key);
                    }
                    Err(err) => {
                        this.notice = Some((format!("提交 失败：{err}"), true));
                    }
                }
                this.repo.update(cx, |repo, cx| {
                    repo.refresh(
                        RefreshScope::STATUS
                            | RefreshScope::REFS
                            | RefreshScope::GRAPH
                            | RefreshScope::OPERATION_STATE,
                        cx,
                    )
                });
                cx.notify();
            });
        })
        .detach();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn entry(path: &str) -> StatusEntry {
        StatusEntry {
            path: path.to_string(),
            orig_path: None,
            x: ' ',
            y: 'M',
            is_untracked: false,
            is_conflicted: false,
            stage1_oid: None,
            stage2_oid: None,
            stage3_oid: None,
        }
    }

    #[::core::prelude::v1::test]
    fn change_kind_metadata_and_tree_counting_work() {
        assert_eq!(ChangeKind::Staged.slug(), "staged");
        assert_eq!(ChangeKind::Unstaged.slug(), "unstaged");
        assert_eq!(ChangeKind::Untracked.slug(), "untracked");
        assert!(ChangeKind::Staged.title().contains("Staged"));
        assert!(ChangeKind::Unstaged.title().contains("Unstaged"));
        assert!(ChangeKind::Untracked.title().contains("Untracked"));

        let entries = vec![
            entry("README.md"),
            entry("crates/core/src/lib.rs"),
            entry("crates/core/src/merge3.rs"),
            entry("crates/ui/src/main.rs"),
        ];
        let tree = build_change_tree(&entries);
        assert_eq!(tree.count(), 4);
        assert_eq!(tree.leaves.len(), 1);
        assert_eq!(tree.leaves[0].0, "README.md");
        assert_eq!(tree.folders["crates"].count(), 3);
        assert_eq!(tree.folders["crates"].folders["core"].count(), 2);
        assert_eq!(tree.folders["crates"].folders["ui"].count(), 1);
    }

    fn conflict_entry(path: &str, x: char, y: char) -> StatusEntry {
        StatusEntry {
            path: path.to_string(),
            orig_path: None,
            x,
            y,
            is_untracked: false,
            is_conflicted: true,
            stage1_oid: None,
            stage2_oid: None,
            stage3_oid: None,
        }
    }

    #[::core::prelude::v1::test]
    fn collect_entries_and_batch_conflict_targets_handle_delete_conflicts() {
        let entries = vec![
            conflict_entry("dir/sub/a.txt", 'U', 'U'),
            conflict_entry("dir/b.txt", 'U', 'D'),
            conflict_entry("dir/c.txt", 'D', 'U'),
            conflict_entry("other.txt", 'U', 'U'),
        ];
        let tree = build_change_tree(&entries);
        let mut collected = Vec::new();
        tree.folders["dir"].collect_entries(&mut collected);
        assert_eq!(collected.len(), 3);

        let all = batch_conflict_targets(&collected, BatchConflictAction::Ours);
        assert_eq!(all.len(), 3);

        let del_only = batch_conflict_targets(&collected, BatchConflictAction::AcceptDeleteOnly);
        assert_eq!(
            del_only,
            vec![
                ("dir/b.txt".to_string(), "UD".to_string()),
                ("dir/c.txt".to_string(), "DU".to_string()),
            ]
        );
    }
}
