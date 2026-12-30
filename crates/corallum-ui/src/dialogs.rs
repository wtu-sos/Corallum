//! Confirmation and text-input dialog helpers built on `gpui-component`.

use std::sync::Arc;

use gpui_kit::component::button::{Button, ButtonVariant, ButtonVariants as _};
use gpui_kit::component::input::{Input, InputState};
use gpui_kit::component::{WindowExt as _, h_flex, v_flex};
use gpui_kit::prelude::*;
use gpui_kit::*;

type ConfirmHandler = Arc<dyn Fn(&ClickEvent, &mut Window, &mut App) + 'static>;
type InputSubmitHandler = Arc<dyn Fn(String, &mut Window, &mut App) + 'static>;

/// Open a modal confirmation dialog with Cancel / Confirm buttons.
///
/// `on_confirm` runs when the confirm button is clicked; the dialog closes
/// automatically afterwards.
pub fn confirm_dialog(
    window: &mut Window,
    cx: &mut App,
    title: impl Into<SharedString>,
    description: impl Into<SharedString>,
    ok_label: impl Into<SharedString>,
    danger: bool,
    on_confirm: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
) {
    let title = title.into();
    let description = description.into();
    let ok_label = ok_label.into();
    let on_confirm: ConfirmHandler = Arc::new(on_confirm);
    let on_confirm_for_ok = Arc::clone(&on_confirm);
    window.open_alert_dialog(cx, move |alert, _, _| {
        let alert = alert
            .title(title.clone())
            .description(description.clone())
            .show_cancel(true)
            .ok_text(ok_label.clone());
        let alert = if danger {
            alert.ok_variant(ButtonVariant::Danger)
        } else {
            alert.ok_variant(ButtonVariant::Primary)
        };
        let on_confirm = Arc::clone(&on_confirm_for_ok);
        alert.on_ok(move |event, window, cx| {
            on_confirm(event, window, cx);
            true
        })
    });
}

/// Open a modal dialog with a single-line text input and OK / Cancel buttons.
///
/// `on_submit` receives the trimmed input value when the user confirms.
#[allow(clippy::too_many_arguments)]
pub fn prompt_input_dialog(
    window: &mut Window,
    cx: &mut App,
    title: impl Into<SharedString>,
    description: impl Into<SharedString>,
    placeholder: &'static str,
    initial: Option<&str>,
    ok_label: impl Into<SharedString>,
    danger: bool,
    on_submit: impl Fn(String, &mut Window, &mut App) + 'static,
) {
    let title = title.into();
    let description = description.into();
    let ok_label = ok_label.into();
    let initial = initial.map(ToOwned::to_owned);
    let input = cx.new(|cx| {
        let state = InputState::new(window, cx).placeholder(placeholder);
        match initial {
            Some(value) => state.default_value(value),
            None => state,
        }
    });
    let on_submit: InputSubmitHandler = Arc::new(on_submit);
    let ok_variant = if danger {
        ButtonVariant::Danger
    } else {
        ButtonVariant::Primary
    };

    let content_input = input.clone();
    let lang = crate::app_state::AppState::language(cx);
    window.open_dialog(cx, move |dialog, _, _| {
        let content_input = content_input.clone();
        let description = description.clone();
        dialog
            .title(title.clone())
            .width(px(440.))
            .content(move |content, _, _| {
                content.child(
                    v_flex()
                        .gap_2()
                        .w_full()
                        .child(div().text_sm().child(description.clone()))
                        .child(Input::new(&content_input)),
                )
            })
            .footer(dialog_footer(
                lang,
                ok_label.clone(),
                input.clone(),
                Arc::clone(&on_submit),
                ok_variant,
            ))
    });
}

/// Open a modal dialog with a single-line directory path input, a native
/// "浏览…" folder picker button, and OK / Cancel buttons.
///
/// `on_submit` receives the trimmed input value when the user confirms.
#[allow(clippy::too_many_arguments)]
pub fn prompt_directory_dialog(
    window: &mut Window,
    cx: &mut App,
    title: impl Into<SharedString>,
    description: impl Into<SharedString>,
    placeholder: &'static str,
    initial: Option<&str>,
    picker_prompt: impl Into<SharedString>,
    ok_label: impl Into<SharedString>,
    on_submit: impl Fn(String, &mut Window, &mut App) + 'static,
) {
    let title = title.into();
    let description = description.into();
    let picker_prompt = picker_prompt.into();
    let ok_label = ok_label.into();
    let initial = initial.map(ToOwned::to_owned);
    let input = cx.new(|cx| {
        let state = InputState::new(window, cx).placeholder(placeholder);
        match initial {
            Some(value) => state.default_value(value),
            None => state,
        }
    });
    let on_submit: InputSubmitHandler = Arc::new(on_submit);

    let content_input = input.clone();
    let lang = crate::app_state::AppState::language(cx);
    window.open_dialog(cx, move |dialog, _, _| {
        let content_input = content_input.clone();
        let description = description.clone();
        let picker_prompt = picker_prompt.clone();
        dialog
            .title(title.clone())
            .width(px(500.))
            .content(move |content, _, _| {
                let browse_input = content_input.clone();
                let prompt = picker_prompt.clone();
                content.child(
                    v_flex()
                        .gap_2()
                        .w_full()
                        .child(div().text_sm().child(description.clone()))
                        .child(
                            h_flex()
                                .w_full()
                                .gap_2()
                                .items_center()
                                .child(div().flex_1().min_w_0().child(Input::new(&content_input)))
                                .child(
                                    Button::new("corallum-dialog-browse")
                                        .outline()
                                        .label(crate::i18n::tr(lang, "浏览…", "Browse…"))
                                        .tooltip(crate::i18n::tr(
                                            lang,
                                            "打开系统目录选择对话框",
                                            "Open the system folder picker",
                                        ))
                                        .on_click(move |_, window, cx| {
                                            let receiver = cx.prompt_for_paths(PathPromptOptions {
                                                files: false,
                                                directories: true,
                                                multiple: false,
                                                prompt: Some(prompt.clone()),
                                            });
                                            let input = browse_input.clone();
                                            window
                                                .spawn(cx, async move |cx| {
                                                    if let Ok(Ok(Some(paths))) = receiver.await
                                                        && let Some(path) = paths.into_iter().next()
                                                    {
                                                        let text = path.display().to_string();
                                                        let _ = cx.update(|window, cx| {
                                                            input.update(cx, |state, cx| {
                                                                state.set_value(
                                                                    text.as_str(),
                                                                    window,
                                                                    cx,
                                                                );
                                                            });
                                                        });
                                                    }
                                                })
                                                .detach();
                                        }),
                                ),
                        ),
                )
            })
            .footer(dialog_footer(
                lang,
                ok_label.clone(),
                input.clone(),
                Arc::clone(&on_submit),
                ButtonVariant::Primary,
            ))
    });
}

fn dialog_footer(
    lang: corallum_workspace::AppLanguage,
    ok_label: SharedString,
    input: Entity<InputState>,
    on_submit: InputSubmitHandler,
    ok_variant: ButtonVariant,
) -> AnyElement {
    h_flex()
        .w_full()
        .justify_end()
        .gap_2()
        .child(
            Button::new("corallum-dialog-cancel")
                .outline()
                .label(crate::i18n::t(lang, "common.cancel"))
                .tooltip(crate::i18n::tr(
                    lang,
                    "取消操作并关闭对话框",
                    "Cancel and close dialog",
                ))
                .on_click(|_, window, cx| {
                    window.close_dialog(cx);
                }),
        )
        .child(
            Button::new("corallum-dialog-ok")
                .with_variant(ok_variant)
                .label(ok_label)
                .tooltip(crate::i18n::tr(
                    lang,
                    "确认当前输入并执行操作",
                    "Confirm input and run action",
                ))
                .on_click(move |_, window, cx| {
                    let value = input.read(cx).value().trim().to_string();
                    on_submit(value, window, cx);
                    window.close_dialog(cx);
                }),
        )
        .into_any_element()
}
