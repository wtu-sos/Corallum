//! Visual Interactive Rebase editor driven by zero-`unsafe` loopback IPC
//! (`corallum.exe --git-editor-ipc`).

use std::sync::mpsc::{self, Receiver, Sender};
use std::sync::{Arc, Mutex};

use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::scroll::ScrollableElement as _;
use gpui_kit::component::{ActiveTheme as _, h_flex, v_flex};
use gpui_kit::prelude::*;
use gpui_kit::*;

use corallum_core::ipc::{IpcDecision, IpcEditorKind, IpcRequest, IpcServer};
use corallum_core::rebase_todo::{
    RebaseAction, RebaseTodo, RebaseTodoItem, start_interactive_rebase,
};
use corallum_workspace::RefreshScope;

use super::{CenterMode, RepoView};
use crate::app_state::AppState;
use crate::dialogs;
use crate::widgets;

/// Pending IPC editor request waiting for user action.
pub struct PendingIpcCallback {
    pub kind: IpcEditorKind,
    pub file_path: String,
    pub reply_tx: Sender<IpcDecision>,
}

/// Active interactive rebase state held by `RepoView`.
pub struct InteractiveRebaseState {
    pub base_oid: String,
    pub todo: RebaseTodo,
    pub todo_file_path: String,
    pub reply_tx: Option<Sender<IpcDecision>>,
    pub _server: Option<IpcServer>,
}

impl Drop for InteractiveRebaseState {
    fn drop(&mut self) {
        if let Some(tx) = self.reply_tx.take() {
            let _ = tx.send(IpcDecision::Abort);
        }
    }
}

impl RepoView {
    /// Start a visual interactive rebase onto `base_oid` wired to a fresh
    /// loopback `IpcServer`.
    pub fn begin_interactive_rebase(
        &mut self,
        base_oid: String,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let exe_path = match std::env::current_exe() {
            Ok(p) => p,
            Err(err) => {
                self.notice = Some((format!("无法定位当前可执行文件：{err}"), true));
                cx.notify();
                return;
            }
        };

        let (cb_tx, cb_rx): (Sender<PendingIpcCallback>, Receiver<PendingIpcCallback>) =
            mpsc::channel();
        let cb_tx = Arc::new(Mutex::new(cb_tx));
        let server = match IpcServer::start(move |req: IpcRequest| {
            let (reply_tx, reply_rx) = mpsc::channel::<IpcDecision>();
            if let Ok(sender) = cb_tx.lock() {
                let _ = sender.send(PendingIpcCallback {
                    kind: req.kind,
                    file_path: req.file_path,
                    reply_tx,
                });
            } else {
                return IpcDecision::Abort;
            }
            reply_rx.recv().unwrap_or(IpcDecision::Abort)
        }) {
            Ok(s) => s,
            Err(err) => {
                self.notice = Some((format!("启动本地 IPC 服务失败：{err}"), true));
                cx.notify();
                return;
            }
        };

        let endpoint = server.endpoint().to_string();
        let token = server.token().to_string();
        let runner = AppState::runner(cx);
        let (root, git_dir) = {
            let repo = self.repo.read(cx);
            (repo.root.clone(), repo.git_dir.clone())
        };

        self.rebase_state = Some(InteractiveRebaseState {
            base_oid: base_oid.clone(),
            todo: RebaseTodo::default(),
            todo_file_path: String::new(),
            reply_tx: None,
            _server: Some(server),
        });
        self.set_busy(Some("正在启动交互式 Rebase…"), cx);

        // Background thread runs `git rebase -i`.
        let base_bg = base_oid.clone();
        cx.spawn_in(window, async move |this, cx| {
            let poll_this = this.clone();
            let poll_task = cx.spawn(async move |cx| {
                loop {
                    while let Ok(cb) = cb_rx.try_recv() {
                        let _ = poll_this.update(cx, |view, cx| {
                            match cb.kind {
                                IpcEditorKind::Sequence => {
                                    let raw =
                                        std::fs::read_to_string(&cb.file_path).unwrap_or_default();
                                    let todo = RebaseTodo::parse(&raw);
                                    if let Some(st) = &mut view.rebase_state {
                                        st.todo = todo;
                                        st.todo_file_path = cb.file_path;
                                        st.reply_tx = Some(cb.reply_tx);
                                    }
                                    view.busy_label = None;
                                    view.center_mode = CenterMode::InteractiveRebase;
                                }
                                IpcEditorKind::CommitMsg => {
                                    let initial =
                                        std::fs::read_to_string(&cb.file_path).unwrap_or_default();
                                    view.pending_commit_msg_cb =
                                        Some((cb.file_path, cb.reply_tx, initial));
                                }
                            }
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
                    start_interactive_rebase(
                        &runner, &root, &git_dir, &base_bg, false, &exe_path, &endpoint, &token,
                    )
                    .map_err(|err| err.to_string())
                })
                .await;
            drop(poll_task);

            let _ = this.update(cx, |view, cx| {
                view.busy_label = None;
                view.rebase_state = None;
                match result {
                    Ok(out) if out.completed => {
                        view.notice = Some(("交互式 Rebase 完成".to_string(), false));
                        view.center_mode = CenterMode::Graph;
                    }
                    Ok(_) => {
                        view.notice = Some((
                            "交互式 Rebase 在冲突处暂停，请在顶部横幅继续解决或中止。".to_string(),
                            true,
                        ));
                        view.center_mode = CenterMode::Changes;
                    }
                    Err(err) => {
                        view.notice = Some((format!("交互式 Rebase 已中止/失败：{err}"), true));
                        view.center_mode = CenterMode::Graph;
                    }
                }
                view.repo
                    .update(cx, |repo, cx| repo.refresh(RefreshScope::ALL, cx));
                cx.notify();
            });
        })
        .detach();
    }

    pub(super) fn render_interactive_rebase(&mut self, cx: &mut Context<Self>) -> AnyElement {
        let lang = AppState::language(cx);
        let theme = cx.theme();
        let border = theme.border;
        let muted = theme.muted;
        let muted_fg = theme.muted_foreground;
        let primary = theme.primary;
        let mono = theme.mono_font_family.clone();

        // Check pending `reword`/`squash` commit message callback prompt.
        if let Some((file_path, _tx, initial)) = &self.pending_commit_msg_cb {
            let file_path_owned = file_path.clone();
            let initial_owned = initial.clone();
            return v_flex()
                .size_full()
                .items_center()
                .justify_center()
                .gap_3()
                .p_6()
                .child(
                    div()
                        .text_sm()
                        .child("Rebase 正在等待编辑提交信息（reword / squash）："),
                )
                .child(
                    h_flex()
                        .gap_2()
                        .child(
                            Button::new("irb-edit-msg-btn")
                                .primary()
                                .label("编辑提交信息并继续")
                                .tooltip("打开提交信息编辑框，保存后继续 Rebase 流程")
                                .on_click(cx.listener(move |_this, _, window, cx| {
                                    let entity = cx.entity();
                                    let fp = file_path_owned.clone();
                                    let init = initial_owned.clone();
                                    dialogs::prompt_input_dialog(
                                        window,
                                        cx,
                                        "编辑提交信息",
                                        "输入新的提交信息标题：",
                                        "提交信息",
                                        Some(init.lines().next().unwrap_or("")),
                                        "保存并继续",
                                        false,
                                        move |msg, _window, cx| {
                                            let _ = std::fs::write(&fp, format!("{msg}\n"));
                                            entity.update(cx, |view, cx| {
                                                if let Some((_, tx, _)) =
                                                    view.pending_commit_msg_cb.take()
                                                {
                                                    let _ = tx.send(IpcDecision::Ok);
                                                }
                                                cx.notify();
                                            });
                                        },
                                    );
                                })),
                        )
                        .child(
                            Button::new("irb-edit-msg-cancel")
                                .outline()
                                .label("中止")
                                .tooltip("中止当前交互式 Rebase 操作")
                                .on_click(cx.listener(|this, _, _window, cx| {
                                    if let Some((_, tx, _)) = this.pending_commit_msg_cb.take() {
                                        let _ = tx.send(IpcDecision::Abort);
                                    }
                                    cx.notify();
                                })),
                        ),
                )
                .into_any_element();
        }

        let Some(state) = self.rebase_state.as_ref() else {
            return widgets::empty_hint(
                crate::i18n::tr(
                    lang,
                    "暂无进行中的交互式 Rebase。",
                    "No interactive rebase in progress.",
                ),
                muted_fg,
            );
        };
        let base_short = state.base_oid[..state.base_oid.len().min(7)].to_string();
        let items = state.todo.items.clone();

        let header = h_flex()
            .w_full()
            .px_3()
            .py_2()
            .gap_2()
            .items_center()
            .border_b_1()
            .border_color(border)
            .child(widgets::section_title(
                format!("交互式 Rebase（基准 {base_short}）"),
                theme.foreground,
            ))
            .child(div().flex_1())
            .child(
                Button::new("irb-add-break")
                    .outline()
                    .compact()
                    .label("+ break")
                    .tooltip("在 Todo 末尾插入 break 断点指令以便暂停检查")
                    .on_click(cx.listener(|this, _, _window, cx| {
                        if let Some(st) = &mut this.rebase_state {
                            st.todo.items.push(RebaseTodoItem {
                                action: RebaseAction::Break,
                                commit_id: String::new(),
                                rest: String::new(),
                            });
                        }
                        cx.notify();
                    })),
            )
            .child(
                Button::new("irb-cancel")
                    .outline()
                    .compact()
                    .label(crate::i18n::tr(lang, "取消 Rebase", "Cancel Rebase"))
                    .tooltip(crate::i18n::tr(
                        lang,
                        "放弃编辑并中止本次交互式 Rebase",
                        "Discard edits and abort this interactive rebase",
                    ))
                    .on_click(cx.listener(|this, _, _window, cx| {
                        if let Some(st) = &mut this.rebase_state
                            && let Some(tx) = st.reply_tx.take()
                        {
                            let _ = tx.send(IpcDecision::Abort);
                        }
                        this.rebase_state = None;
                        this.center_mode = CenterMode::Graph;
                        cx.notify();
                    })),
            )
            .child(
                Button::new("irb-start")
                    .primary()
                    .compact()
                    .label(crate::i18n::tr(lang, "开始执行 Rebase", "Start Rebase"))
                    .tooltip(crate::i18n::tr(
                        lang,
                        "将当前 Todo 列表提交给 Git 并开始执行交互式 Rebase",
                        "Submit todo plan to Git and start interactive rebase",
                    ))
                    .on_click(cx.listener(|this, _, _window, cx| {
                        if let Some(st) = &mut this.rebase_state {
                            let content = st.todo.serialize();
                            if !st.todo_file_path.is_empty() {
                                let _ = std::fs::write(&st.todo_file_path, content);
                            }
                            if let Some(tx) = st.reply_tx.take() {
                                let _ = tx.send(IpcDecision::Ok);
                            }
                            this.set_busy(Some("正在执行交互式 Rebase…"), cx);
                        }
                        cx.notify();
                    })),
            );

        let mut list = v_flex().w_full().gap_1().p_3();
        let len = items.len();
        for (idx, item) in items.into_iter().enumerate() {
            let commit_for_diff = item.commit_id.clone();
            let mut row = h_flex()
                .w_full()
                .px_2()
                .py_1()
                .gap_1()
                .rounded_md()
                .bg(muted.opacity(0.28))
                .items_center();

            if item.action == RebaseAction::Break {
                row = row.child(widgets::chip("break", primary, theme.primary_foreground));
            } else if item.action == RebaseAction::Exec {
                row = row
                    .child(widgets::chip("exec", primary, theme.primary_foreground))
                    .child(div().flex_1().text_xs().child(item.rest));
            } else {
                for &act in RebaseAction::COMMIT_ACTIONS {
                    let selected = item.action == act;
                    row = row.child(
                        if selected {
                            Button::new(format!("irb-a-{idx}-{}", act.keyword())).primary()
                        } else {
                            Button::new(format!("irb-a-{idx}-{}", act.keyword())).ghost()
                        }
                        .compact()
                        .label(act.keyword())
                        .tooltip(format!("将该提交操作设为 {}", act.keyword()))
                        .on_click(cx.listener(
                            move |this, _, _window, cx| {
                                if let Some(st) = &mut this.rebase_state
                                    && let Some(target) = st.todo.items.get_mut(idx)
                                {
                                    target.action = act;
                                }
                                cx.notify();
                            },
                        )),
                    );
                }
                row = row
                    .child(
                        div()
                            .font_family(mono.clone())
                            .text_xs()
                            .text_color(primary)
                            .cursor_pointer()
                            .child(item.commit_id)
                            .on_mouse_down(
                                MouseButton::Left,
                                cx.listener(move |this, _, _window, cx| {
                                    this.select_commit(commit_for_diff.clone(), cx);
                                }),
                            ),
                    )
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .truncate()
                            .text_sm()
                            .child(item.rest),
                    );
            }

            if idx > 0 {
                row = row.child(
                    Button::new(format!("irb-up-{idx}"))
                        .ghost()
                        .compact()
                        .label("↑")
                        .tooltip("将该提交在 Rebase 序列中向上移动一位")
                        .on_click(cx.listener(move |this, _, _window, cx| {
                            if let Some(st) = &mut this.rebase_state {
                                st.todo.items.swap(idx, idx - 1);
                            }
                            cx.notify();
                        })),
                );
            }
            if idx + 1 < len {
                row = row.child(
                    Button::new(format!("irb-dn-{idx}"))
                        .ghost()
                        .compact()
                        .label("↓")
                        .tooltip("将该提交在 Rebase 序列中向下移动一位")
                        .on_click(cx.listener(move |this, _, _window, cx| {
                            if let Some(st) = &mut this.rebase_state {
                                st.todo.items.swap(idx, idx + 1);
                            }
                            cx.notify();
                        })),
                );
            }
            list = list.child(row);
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
                    .id(ElementId::from(format!("irb-scroll:{}", self.id)))
                    .child(list),
            )
            .into_any_element()
    }
}
