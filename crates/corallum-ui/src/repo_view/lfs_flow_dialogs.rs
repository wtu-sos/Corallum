//! Git Flow & Git LFS modal dialogs inside `RepoView`.

use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::{ActiveTheme as _, WindowExt as _, h_flex, v_flex};
use gpui_kit::prelude::*;
use gpui_kit::*;

use corallum_core::git_flow::{self, GitFlowConfig};
use corallum_core::lfs;

use super::RepoView;
use crate::app_state::AppState;
use crate::dialogs;

impl RepoView {
    /// Open the built-in Git Flow workflow dialog.
    pub(super) fn open_git_flow_dialog(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let entity = cx.entity();
        let lang = AppState::language(cx);
        window.open_dialog(cx, move |dialog, _, _| {
            let entity = entity.clone();
            dialog
                .title(crate::i18n::tr(lang, "Git Flow 工作流", "Git Flow Workflow"))
                .width(px(460.))
                .content(move |content, _, _| {
                    let e_init = entity.clone();
                    let e_fs = entity.clone();
                    let e_ff = entity.clone();
                    let e_rs = entity.clone();
                    let e_rf = entity.clone();
                    let e_hs = entity.clone();
                    let e_hf = entity.clone();
                    content.child(
                        v_flex()
                            .gap_2()
                            .w_full()
                            .child(div().text_xs().child("默认分支前缀：main / develop · feature/ · release/ · hotfix/"))
                            .child(
                                Button::new("gf-init")
                                    .primary()
                                    .label(crate::i18n::tr(lang, "初始化 Git Flow", "Init Git Flow"))
                                    .tooltip(crate::i18n::tr(
                                        lang,
                                        "按默认分支规范在当前仓库初始化 Git Flow",
                                        "Initialize Git Flow with default branch conventions",
                                    ))
                                    .on_click(move |_, window, cx| {
                                        window.close_dialog(cx);
                                        e_init.update(cx, |view, cx| {
                                            view.run_simple_op("Git Flow Init", cx, |runner, root| {
                                                git_flow::git_flow_init(&runner, &root, &GitFlowConfig::default())
                                                    .map_err(|e| e.to_string())
                                            });
                                        });
                                    }),
                            )
                            .child(
                                h_flex()
                                    .gap_2()
                                    .child(Button::new("gf-feat-s").outline().label("Start Feature").tooltip("基于 develop 创建并切换到新的 Feature 分支").on_click(move |_, window, cx| {
                                        window.close_dialog(cx);
                                        let e = e_fs.clone();
                                        dialogs::prompt_input_dialog(window, cx, "Start Feature", "输入 Feature 名称：", "login", None, "创建", false, move |name, _, cx| {
                                            if name.is_empty() { return; }
                                            e.update(cx, |v, cx| v.run_simple_op("Start Feature", cx, move |r, root| {
                                                let cfg = git_flow::read_git_flow_config(&r, &root);
                                                git_flow::feature_start(&r, &root, &cfg, &name).map(|_| ()).map_err(|e| e.to_string())
                                            }));
                                        });
                                    }))
                                    .child(Button::new("gf-feat-f").outline().label("Finish Feature").tooltip("将当前 Feature 分支合并回 develop 并清理").on_click(move |_, window, cx| {
                                        window.close_dialog(cx);
                                        let e = e_ff.clone();
                                        dialogs::prompt_input_dialog(window, cx, "Finish Feature", "输入要完成的 Feature 名称：", "login", None, "完成并合并", false, move |name, _, cx| {
                                            if name.is_empty() { return; }
                                            e.update(cx, |v, cx| v.run_simple_op("Finish Feature", cx, move |r, root| {
                                                let cfg = git_flow::read_git_flow_config(&r, &root);
                                                git_flow::feature_finish(&r, &root, &cfg, &name).map_err(|e| e.to_string())
                                            }));
                                        });
                                    })),
                            )
                            .child(
                                h_flex()
                                    .gap_2()
                                    .child(Button::new("gf-rel-s").outline().label("Start Release").tooltip("基于 develop 创建新的 Release 发布分支").on_click(move |_, window, cx| {
                                        window.close_dialog(cx);
                                        let e = e_rs.clone();
                                        dialogs::prompt_input_dialog(window, cx, "Start Release", "输入版本号：", "1.0.0", None, "创建", false, move |ver, _, cx| {
                                            if ver.is_empty() { return; }
                                            e.update(cx, |v, cx| v.run_simple_op("Start Release", cx, move |r, root| {
                                                let cfg = git_flow::read_git_flow_config(&r, &root);
                                                git_flow::release_start(&r, &root, &cfg, &ver).map(|_| ()).map_err(|e| e.to_string())
                                            }));
                                        });
                                    }))
                                    .child(Button::new("gf-rel-f").outline().label("Finish Release").tooltip("完成 Release 并合并到主分支与 develop").on_click(move |_, window, cx| {
                                        window.close_dialog(cx);
                                        let e = e_rf.clone();
                                        dialogs::prompt_input_dialog(window, cx, "Finish Release", "输入要发布的版本号：", "1.0.0", None, "发布并打标签", false, move |ver, _, cx| {
                                            if ver.is_empty() { return; }
                                            e.update(cx, |v, cx| v.run_simple_op("Finish Release", cx, move |r, root| {
                                                let cfg = git_flow::read_git_flow_config(&r, &root);
                                                git_flow::release_finish(&r, &root, &cfg, &ver).map_err(|e| e.to_string())
                                            }));
                                        });
                                    })),
                            )
                            .child(
                                h_flex()
                                    .gap_2()
                                    .child(Button::new("gf-hot-s").outline().label("Start Hotfix").tooltip("基于主分支创建紧急修复 Hotfix 分支").on_click(move |_, window, cx| {
                                        window.close_dialog(cx);
                                        let e = e_hs.clone();
                                        dialogs::prompt_input_dialog(window, cx, "Start Hotfix", "输入热修复版本号：", "1.0.1", None, "创建", false, move |ver, _, cx| {
                                            if ver.is_empty() { return; }
                                            e.update(cx, |v, cx| v.run_simple_op("Start Hotfix", cx, move |r, root| {
                                                let cfg = git_flow::read_git_flow_config(&r, &root);
                                                git_flow::hotfix_start(&r, &root, &cfg, &ver).map(|_| ()).map_err(|e| e.to_string())
                                            }));
                                        });
                                    }))
                                    .child(Button::new("gf-hot-f").outline().label("Finish Hotfix").tooltip("完成 Hotfix 并合并回主分支与 develop").on_click(move |_, window, cx| {
                                        window.close_dialog(cx);
                                        let e = e_hf.clone();
                                        dialogs::prompt_input_dialog(window, cx, "Finish Hotfix", "输入要完成的热修复版本号：", "1.0.1", None, "完成并打标签", false, move |ver, _, cx| {
                                            if ver.is_empty() { return; }
                                            e.update(cx, |v, cx| v.run_simple_op("Finish Hotfix", cx, move |r, root| {
                                                let cfg = git_flow::read_git_flow_config(&r, &root);
                                                git_flow::hotfix_finish(&r, &root, &cfg, &ver).map_err(|e| e.to_string())
                                            }));
                                        });
                                    })),
                            ),
                    )
                })
                .footer(
                    h_flex()
                        .w_full()
                        .justify_end()
                        .child(Button::new("gf-close").outline().label(crate::i18n::t(lang, "common.close")).tooltip(crate::i18n::tr(lang, "关闭 Git Flow 对话框", "Close Git Flow dialog")).on_click(|_, w, cx| w.close_dialog(cx)))
                        .into_any_element(),
                )
        });
    }

    /// Open the Git LFS status & operations dialog.
    pub(super) fn open_lfs_dialog(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let runner = AppState::runner(cx);
        let root = self.repo.read(cx).root.clone();
        let status = lfs::detect_lfs(&runner, &root);
        let entity = cx.entity();

        window.open_dialog(cx, move |dialog, _, _| {
            let status = status.clone();
            let entity = entity.clone();
            dialog
                .title("Git LFS 管理")
                .width(px(480.))
                .content(move |content, _, cx| {
                    let muted_fg = cx.theme().muted_foreground;
                    let danger = cx.theme().danger;
                    let e_pull = entity.clone();
                    let e_fetch = entity.clone();
                    let e_prune = entity.clone();
                    let e_track = entity.clone();
                    let mut col = v_flex().gap_2().w_full();
                    col = col.child(div().text_sm().child(if status.installed {
                        format!("已安装：{}", status.version.as_deref().unwrap_or("git-lfs"))
                    } else {
                        "未检测到 git-lfs 可执行文件。".to_string()
                    }));
                    if !status.installed && status.uses_lfs_in_attributes {
                        col = col.child(div().text_xs().text_color(danger).child(
                            "警告：仓库 .gitattributes 使用了 filter=lfs，但本机未安装 git-lfs！",
                        ));
                    }
                    col = col.child(div().text_xs().text_color(muted_fg).child(
                        if status.tracked_patterns.is_empty() {
                            "追踪规则：（无）".to_string()
                        } else {
                            format!("追踪规则：{}", status.tracked_patterns.join(", "))
                        },
                    ));
                    col = col.child(
                        h_flex()
                            .gap_2()
                            .flex_wrap()
                            .child(
                                Button::new("lfs-pull")
                                    .primary()
                                    .compact()
                                    .label("LFS Pull")
                                    .tooltip("下载当前签出版本所需的全部 Git LFS 大文件")
                                    .on_click(move |_, w, cx| {
                                        w.close_dialog(cx);
                                        e_pull.update(cx, |v, cx| {
                                            v.run_simple_op("LFS Pull", cx, |r, root| {
                                                lfs::lfs_pull(&r, &root).map_err(|e| e.to_string())
                                            })
                                        });
                                    }),
                            )
                            .child(
                                Button::new("lfs-fetch")
                                    .outline()
                                    .compact()
                                    .label("LFS Fetch")
                                    .tooltip("预拉取 Git LFS 对象到本地缓存")
                                    .on_click(move |_, w, cx| {
                                        w.close_dialog(cx);
                                        e_fetch.update(cx, |v, cx| {
                                            v.run_simple_op("LFS Fetch", cx, |r, root| {
                                                lfs::lfs_fetch(&r, &root).map_err(|e| e.to_string())
                                            })
                                        });
                                    }),
                            )
                            .child(
                                Button::new("lfs-prune")
                                    .outline()
                                    .compact()
                                    .label("LFS Prune")
                                    .tooltip("清理本地不再被引用的过期 Git LFS 缓存文件")
                                    .on_click(move |_, w, cx| {
                                        w.close_dialog(cx);
                                        e_prune.update(cx, |v, cx| {
                                            v.run_simple_op("LFS Prune", cx, |r, root| {
                                                lfs::lfs_prune(&r, &root).map_err(|e| e.to_string())
                                            })
                                        });
                                    }),
                            )
                            .child(
                                Button::new("lfs-track")
                                    .outline()
                                    .compact()
                                    .label("+ Track 规则")
                                    .tooltip(
                                        "新增一条 Git LFS 文件追踪模式规则（写入 .gitattributes）",
                                    )
                                    .on_click(move |_, w, cx| {
                                        w.close_dialog(cx);
                                        let e = e_track.clone();
                                        dialogs::prompt_input_dialog(
                                            w,
                                            cx,
                                            "LFS Track",
                                            "输入文件通配符：",
                                            "*.psd",
                                            None,
                                            "添加追踪",
                                            false,
                                            move |pat, _, cx| {
                                                if pat.is_empty() {
                                                    return;
                                                }
                                                e.update(cx, |v, cx| {
                                                    v.run_simple_op(
                                                        "LFS Track",
                                                        cx,
                                                        move |r, root| {
                                                            lfs::lfs_track(&r, &root, &pat)
                                                                .map_err(|e| e.to_string())
                                                        },
                                                    )
                                                });
                                            },
                                        );
                                    }),
                            ),
                    );
                    content.child(col)
                })
                .footer(
                    h_flex()
                        .w_full()
                        .justify_end()
                        .child(
                            Button::new("lfs-close")
                                .outline()
                                .label("关闭")
                                .tooltip("关闭 Git LFS 管理对话框")
                                .on_click(|_, w, cx| w.close_dialog(cx)),
                        )
                        .into_any_element(),
                )
        });
    }
}
