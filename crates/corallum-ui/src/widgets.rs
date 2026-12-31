//! Small reusable widgets shared across Corallum views.

use gpui_kit::component::{Icon, h_flex, v_flex};
use gpui_kit::prelude::*;
use gpui_kit::*;

/// Razor-sharp Swiss status chip (0px corners, crisp compact typography).
pub fn chip(label: impl Into<String>, bg: Hsla, fg: Hsla) -> AnyElement {
    div()
        .flex_shrink_0()
        .whitespace_nowrap()
        .px_1p5()
        .py_0p5()
        .rounded_none()
        .bg(bg)
        .text_color(fg)
        .text_xs()
        .line_height(px(14.))
        .font_weight(FontWeight::MEDIUM)
        .child(label.into())
        .into_any_element()
}

/// Outlined Swiss hairline badge (transparent or subtle fill with 1px border).
pub fn outline_chip(label: impl Into<String>, border: Hsla, fg: Hsla) -> AnyElement {
    div()
        .flex_shrink_0()
        .whitespace_nowrap()
        .px_1p5()
        .py_0p5()
        .rounded_none()
        .border_1()
        .border_color(border)
        .text_color(fg)
        .text_xs()
        .line_height(px(14.))
        .font_weight(FontWeight::MEDIUM)
        .child(label.into())
        .into_any_element()
}

/// Calm, razor-sharp underline tab item with a 2px signal accent rule.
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
        .py_2()
        .cursor_pointer()
        .text_xs()
        .font_weight(if active {
            FontWeight::BOLD
        } else {
            FontWeight::MEDIUM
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

/// Editorial Swiss section / panel title.
pub fn section_title(title: impl Into<String>, fg: Hsla) -> AnyElement {
    div()
        .text_xs()
        .font_weight(FontWeight::BOLD)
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

/// Render a crisp 1px vertical structural hairline divider.
pub fn toolbar_divider(border: Hsla) -> AnyElement {
    div()
        .w(px(1.))
        .h(px(14.))
        .bg(border)
        .mx_1p5()
        .into_any_element()
}

/// Small monochrome SVG icon sized for compact toolbar buttons.
pub fn btn_icon(path: &'static str) -> Icon {
    Icon::default().path(path).size(px(13.))
}

/// A structured Swiss ledger key/value row used in the inspector.
pub fn info_row(label: &str, value: impl Into<String>, muted_fg: Hsla) -> AnyElement {
    h_flex()
        .gap_3()
        .items_start()
        .py_0p5()
        .child(
            div()
                .w(px(72.))
                .flex_shrink_0()
                .text_xs()
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(muted_fg)
                .child(label.to_string()),
        )
        .child(div().flex_1().min_w_0().text_xs().child(value.into()))
        .into_any_element()
}
