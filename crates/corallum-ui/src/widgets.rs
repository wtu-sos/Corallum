//! Small reusable widgets shared across Corallum views.

use gpui_kit::component::{h_flex, v_flex};
use gpui_kit::prelude::*;
use gpui_kit::*;

/// Small rounded status chip.
pub fn chip(label: impl Into<String>, bg: Hsla, fg: Hsla) -> AnyElement {
    div()
        .px_2()
        .py_0p5()
        .rounded_md()
        .bg(bg)
        .text_color(fg)
        .text_xs()
        .child(label.into())
        .into_any_element()
}

/// Calm, sleek underline tab item (avoids heavy solid pill clutter).
pub fn underline_tab(
    id: impl Into<ElementId>,
    label: impl Into<String>,
    active: bool,
    primary: Hsla,
    fg: Hsla,
    muted_fg: Hsla,
) -> Stateful<Div> {
    div()
        .id(id)
        .px_2p5()
        .py_1p5()
        .cursor_pointer()
        .text_xs()
        .font_weight(if active {
            FontWeight::SEMIBOLD
        } else {
            FontWeight::NORMAL
        })
        .text_color(if active { fg } else { muted_fg })
        .border_b_2()
        .border_color(if active {
            primary
        } else {
            Hsla::transparent_black()
        })
        .hover(move |s| s.text_color(fg))
        .child(label.into())
}

/// Section / panel title.
pub fn section_title(title: impl Into<String>, fg: Hsla) -> AnyElement {
    div()
        .text_sm()
        .font_weight(FontWeight::SEMIBOLD)
        .text_color(fg)
        .child(title.into())
        .into_any_element()
}

/// Render up to `max_lines` lines of monospace text.
pub fn mono_lines(text: &str, max_lines: usize, mono: &SharedString, color: Hsla) -> AnyElement {
    let mut column = v_flex().gap_1();
    let mut rendered = 0usize;
    for line in text.lines() {
        if rendered >= max_lines {
            column = column.child(
                div()
                    .font_family(mono.clone())
                    .text_xs()
                    .text_color(color)
                    .child("…"),
            );
            break;
        }
        column = column.child(
            div()
                .font_family(mono.clone())
                .text_xs()
                .text_color(color)
                .child(line.to_string()),
        );
        rendered += 1;
    }
    if rendered == 0 {
        column = column.child(
            div()
                .font_family(mono.clone())
                .text_xs()
                .text_color(color)
                .child("(无输出)"),
        );
    }
    column.into_any_element()
}

/// Centered placeholder text used for empty states.
pub fn empty_hint(text: impl Into<String>, muted_fg: Hsla) -> AnyElement {
    div()
        .p_4()
        .text_sm()
        .text_color(muted_fg)
        .child(text.into())
        .into_any_element()
}

/// Error text line.
pub fn error_line(text: impl Into<String>, danger: Hsla) -> AnyElement {
    div()
        .text_sm()
        .text_color(danger)
        .child(text.into())
        .into_any_element()
}

/// Render a horizontal row of small action buttons (label, id) with ghost style.
pub fn toolbar_divider(border: Hsla) -> AnyElement {
    div()
        .w(px(1.))
        .h(px(18.))
        .bg(border)
        .mx_1()
        .into_any_element()
}

/// A compact key/value row used in the inspector.
pub fn info_row(label: &str, value: impl Into<String>, muted_fg: Hsla) -> AnyElement {
    h_flex()
        .gap_2()
        .items_start()
        .child(
            div()
                .w(px(72.))
                .text_xs()
                .text_color(muted_fg)
                .child(label.to_string()),
        )
        .child(div().flex_1().min_w_0().text_xs().child(value.into()))
        .into_any_element()
}
