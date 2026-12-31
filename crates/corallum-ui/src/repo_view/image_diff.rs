//! Visual Image Diff viewer supporting Side-by-Side and draggable Swipe/Curtain
//! comparison for raster images and SVGs.

use std::sync::Arc;

use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::{ActiveTheme as _, h_flex, v_flex};
use gpui_kit::prelude::*;
use gpui_kit::*;

use corallum_core::tree::{ImageDiffPair, ImageVersion};

use super::RepoView;
use crate::widgets;

/// Presentation mode for comparing two image revisions.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum ImageDiffMode {
    /// Display `before` and `after` images side-by-side.
    #[default]
    SideBySide,
    /// Overlay `after` on top of `before` with a draggable vertical curtain.
    Swipe,
}

/// Loaded state for the currently selected image diff.
pub struct ImageDiffState {
    pub pair: ImageDiffPair,
    pub before_img: Option<Arc<Image>>,
    pub after_img: Option<Arc<Image>>,
    pub mode: ImageDiffMode,
    /// Curtain split fraction in `[0.0, 1.0]` for [`ImageDiffMode::Swipe`].
    pub swipe_ratio: f32,
    pub dragging: bool,
    pub last_swipe_bounds: Option<Bounds<Pixels>>,
}

impl ImageDiffState {
    /// Build a view state from a loaded [`ImageDiffPair`].
    pub fn from_pair(pair: ImageDiffPair) -> Self {
        let format = image_format_for_path(&pair.path);
        let before_img = pair
            .before
            .as_ref()
            .zip(format)
            .map(|(v, fmt)| Arc::new(Image::from_bytes(fmt, v.bytes.clone())));
        let after_img = pair
            .after
            .as_ref()
            .zip(format)
            .map(|(v, fmt)| Arc::new(Image::from_bytes(fmt, v.bytes.clone())));
        Self {
            pair,
            before_img,
            after_img,
            mode: ImageDiffMode::SideBySide,
            swipe_ratio: 0.5,
            dragging: false,
            last_swipe_bounds: None,
        }
    }
}

fn image_format_for_path(path: &str) -> Option<ImageFormat> {
    let lower = path.to_ascii_lowercase();
    if lower.ends_with(".png") {
        Some(ImageFormat::Png)
    } else if lower.ends_with(".jpg") || lower.ends_with(".jpeg") {
        Some(ImageFormat::Jpeg)
    } else if lower.ends_with(".gif") {
        Some(ImageFormat::Gif)
    } else if lower.ends_with(".webp") {
        Some(ImageFormat::Webp)
    } else if lower.ends_with(".bmp") {
        Some(ImageFormat::Bmp)
    } else if lower.ends_with(".ico") {
        Some(ImageFormat::Ico)
    } else if lower.ends_with(".svg") {
        Some(ImageFormat::Svg)
    } else {
        None
    }
}

fn format_version_meta(label: &str, version: &ImageVersion) -> String {
    let dims = version
        .dimensions
        .map(|(w, h)| format!("{w}×{h} · "))
        .unwrap_or_default();
    let kb = version.byte_len as f64 / 1024.0;
    let size = if kb >= 1024.0 {
        format!("{:.2} MiB", kb / 1024.0)
    } else if kb >= 1.0 {
        format!("{kb:.1} KiB")
    } else {
        format!("{} B", version.byte_len)
    };
    format!("{label}  {dims}{size}")
}

/// Subtle Swiss checkerboard background behind transparent images.
fn checkerboard_bg(dark: bool) -> Hsla {
    if dark {
        hsla(0.0, 0.0, 0.14, 1.0)
    } else {
        hsla(0.16, 0.08, 0.92, 1.0)
    }
}

impl RepoView {
    pub(super) fn render_image_diff(&mut self, cx: &mut Context<Self>) -> AnyElement {
        let lang = crate::app_state::AppState::language(cx);
        let theme = cx.theme();
        let border = theme.border;
        let muted = theme.muted;
        let muted_fg = theme.muted_foreground;
        let primary = theme.primary;
        let success = theme.success;
        let danger = theme.danger;
        let dark = theme.is_dark();

        if self.image_diff_loading {
            return v_flex()
                .size_full()
                .items_center()
                .justify_center()
                .child(div().text_sm().text_color(muted_fg).child(crate::i18n::tr(
                    lang,
                    "正在加载图片对比…",
                    "Loading image diff…",
                )))
                .into_any_element();
        }
        if let Some(err) = self.image_diff_error.clone() {
            return v_flex()
                .size_full()
                .items_center()
                .justify_center()
                .p_4()
                .child(widgets::error_line(
                    format!(
                        "{}: {err}",
                        crate::i18n::tr(lang, "加载图片对比失败", "Failed to load image diff")
                    ),
                    danger,
                ))
                .into_any_element();
        }
        let Some(state) = self.image_diff.as_ref() else {
            return v_flex()
                .size_full()
                .items_center()
                .justify_center()
                .child(div().text_sm().text_color(muted_fg).child(crate::i18n::tr(
                    lang,
                    "未找到可预览的图片版本。",
                    "No previewable image version found.",
                )))
                .into_any_element();
        };

        let mode = state.mode;
        let has_both = state.before_img.is_some() && state.after_img.is_some();
        let before_meta = state
            .pair
            .before
            .as_ref()
            .map(|v| format_version_meta("BEFORE", v));
        let after_meta = state
            .pair
            .after
            .as_ref()
            .map(|v| format_version_meta("AFTER", v));
        let before_img = state.before_img.clone();
        let after_img = state.after_img.clone();
        let swipe_ratio = state.swipe_ratio.clamp(0.0, 1.0);
        let checker = checkerboard_bg(dark);

        let mut toolbar = h_flex()
            .w_full()
            .px_3()
            .py_1p5()
            .gap_2()
            .items_center()
            .border_b_1()
            .border_color(border)
            .bg(muted.opacity(0.35))
            .child(widgets::outline_chip("IMAGE", border, muted_fg));

        if has_both {
            toolbar = toolbar
                .child(
                    if mode == ImageDiffMode::SideBySide {
                        Button::new(format!("img-mode-sbs:{}", self.id)).primary()
                    } else {
                        Button::new(format!("img-mode-sbs:{}", self.id)).outline()
                    }
                    .compact()
                    .label(crate::i18n::tr(lang, "并排", "Side by Side"))
                    .tooltip(crate::i18n::tr(
                        lang,
                        "左右并排对比修改前后的图片",
                        "Compare before and after images side by side",
                    ))
                    .on_click(cx.listener(|this, _, _window, cx| {
                        if let Some(st) = this.image_diff.as_mut() {
                            st.mode = ImageDiffMode::SideBySide;
                            cx.notify();
                        }
                    })),
                )
                .child(
                    if mode == ImageDiffMode::Swipe {
                        Button::new(format!("img-mode-swipe:{}", self.id)).primary()
                    } else {
                        Button::new(format!("img-mode-swipe:{}", self.id)).outline()
                    }
                    .compact()
                    .label(crate::i18n::tr(lang, "卷帘", "Swipe"))
                    .tooltip(crate::i18n::tr(
                        lang,
                        "拖动珊瑚红竖线卷帘对比前后图片",
                        "Drag the vertical divider to wipe between before and after images",
                    ))
                    .on_click(cx.listener(|this, _, _window, cx| {
                        if let Some(st) = this.image_diff.as_mut() {
                            st.mode = ImageDiffMode::Swipe;
                            cx.notify();
                        }
                    })),
                );
        } else if after_img.is_some() {
            toolbar = toolbar.child(widgets::chip("新增图片", success.opacity(0.18), success));
        } else if before_img.is_some() {
            toolbar = toolbar.child(widgets::chip("已删除图片", danger.opacity(0.18), danger));
        }

        toolbar = toolbar.child(div().flex_1());
        if let Some(bm) = &before_meta {
            toolbar = toolbar.child(div().text_xs().text_color(muted_fg).child(bm.clone()));
        }
        if before_meta.is_some() && after_meta.is_some() {
            toolbar = toolbar.child(div().text_xs().text_color(muted_fg).child("→"));
        }
        if let Some(am) = &after_meta {
            toolbar = toolbar.child(div().text_xs().text_color(muted_fg).child(am.clone()));
        }

        let body: AnyElement = if has_both && mode == ImageDiffMode::Swipe {
            let before = before_img.unwrap();
            let after = after_img.unwrap();
            let entity = cx.entity();
            let swipe_stage = div()
                .id(ElementId::from(format!("img-swipe-stage:{}", self.id)))
                .relative()
                .size_full()
                .min_h(px(220.))
                .overflow_hidden()
                .bg(checker)
                .border_1()
                .border_color(border)
                .cursor_col_resize()
                .child(
                    canvas(
                        move |bounds, _window, cx| {
                            entity.update(cx, |this, _| {
                                if let Some(st) = this.image_diff.as_mut() {
                                    st.last_swipe_bounds = Some(bounds);
                                }
                            });
                        },
                        |_, _, _, _| {},
                    )
                    .absolute()
                    .inset_0(),
                )
                .on_mouse_down(
                    MouseButton::Left,
                    cx.listener(|this, ev: &MouseDownEvent, _window, cx| {
                        if let Some(st) = this.image_diff.as_mut() {
                            st.dragging = true;
                            if let Some(bounds) = st.last_swipe_bounds
                                && bounds.size.width > px(1.)
                            {
                                let r = (ev.position.x - bounds.origin.x) / bounds.size.width;
                                st.swipe_ratio = r.clamp(0.0, 1.0);
                            }
                            cx.notify();
                        }
                    }),
                )
                .on_mouse_move(cx.listener(|this, ev: &MouseMoveEvent, _window, cx| {
                    if let Some(st) = this.image_diff.as_mut()
                        && st.dragging
                        && let Some(bounds) = st.last_swipe_bounds
                        && bounds.size.width > px(1.)
                    {
                        let r = (ev.position.x - bounds.origin.x) / bounds.size.width;
                        st.swipe_ratio = r.clamp(0.0, 1.0);
                        cx.notify();
                    }
                }))
                .on_mouse_up(
                    MouseButton::Left,
                    cx.listener(|this, _, _window, cx| {
                        if let Some(st) = this.image_diff.as_mut() {
                            st.dragging = false;
                            cx.notify();
                        }
                    }),
                )
                .on_mouse_up_out(
                    MouseButton::Left,
                    cx.listener(|this, _, _window, cx| {
                        if let Some(st) = this.image_diff.as_mut() {
                            st.dragging = false;
                            cx.notify();
                        }
                    }),
                )
                // Base layer: BEFORE (full width)
                .child(
                    div()
                        .absolute()
                        .inset_0()
                        .flex()
                        .items_center()
                        .justify_center()
                        .p_3()
                        .child(
                            img(before)
                                .max_w_full()
                                .max_h_full()
                                .object_fit(ObjectFit::Contain),
                        ),
                )
                // Clipped overlay: AFTER (left portion up to swipe_ratio)
                .child(
                    div()
                        .absolute()
                        .left_0()
                        .top_0()
                        .bottom_0()
                        .w(relative(swipe_ratio))
                        .overflow_hidden()
                        .child(
                            div()
                                .absolute()
                                .left_0()
                                .top_0()
                                .bottom_0()
                                .w(if swipe_ratio > 0.001 {
                                    relative(1.0 / swipe_ratio)
                                } else {
                                    relative(1.0)
                                })
                                .flex()
                                .items_center()
                                .justify_center()
                                .p_3()
                                .child(
                                    img(after)
                                        .max_w_full()
                                        .max_h_full()
                                        .object_fit(ObjectFit::Contain),
                                ),
                        ),
                )
                // Crisp 2px Coral Red curtain divider line
                .child(
                    div()
                        .absolute()
                        .top_0()
                        .bottom_0()
                        .left(relative(swipe_ratio))
                        .w(px(2.))
                        .bg(primary),
                )
                // Corner labels
                .child(div().absolute().top_2().left_2().child(widgets::chip(
                    "AFTER",
                    primary,
                    theme.primary_foreground,
                )))
                .child(
                    div()
                        .absolute()
                        .top_2()
                        .right_2()
                        .child(widgets::outline_chip("BEFORE", border, theme.foreground)),
                );

            v_flex()
                .flex_1()
                .min_h_0()
                .p_3()
                .gap_2()
                .child(swipe_stage)
                .child(div().text_xs().text_color(muted_fg).child(format!(
                    "拖动竖线切换对比区域（当前 {:.0}% AFTER / {:.0}% BEFORE）",
                    swipe_ratio * 100.0,
                    (1.0 - swipe_ratio) * 100.0
                )))
                .into_any_element()
        } else {
            // Side-by-side or single-image fallback.
            let card = |title: &'static str,
                        accent: Hsla,
                        image: Option<Arc<Image>>,
                        meta: Option<String>| {
                v_flex()
                    .flex_1()
                    .min_w_0()
                    .min_h_0()
                    .border_1()
                    .border_color(border)
                    .child(
                        h_flex()
                            .px_2()
                            .py_1()
                            .gap_2()
                            .items_center()
                            .border_b_1()
                            .border_color(border)
                            .bg(muted.opacity(0.35))
                            .child(widgets::outline_chip(title, accent, accent))
                            .when_some(meta, |row, m| {
                                row.child(
                                    div()
                                        .flex_1()
                                        .min_w_0()
                                        .truncate()
                                        .text_xs()
                                        .text_color(muted_fg)
                                        .child(m),
                                )
                            }),
                    )
                    .child(
                        div()
                            .flex_1()
                            .min_h(px(180.))
                            .p_3()
                            .bg(checker)
                            .flex()
                            .items_center()
                            .justify_center()
                            .child(match image {
                                Some(im) => img(im)
                                    .max_w_full()
                                    .max_h_full()
                                    .object_fit(ObjectFit::Contain)
                                    .into_any_element(),
                                None => div()
                                    .text_xs()
                                    .text_color(muted_fg)
                                    .child("(无此版本)")
                                    .into_any_element(),
                            }),
                    )
            };

            let mut row = h_flex().flex_1().min_h_0().w_full().p_3().gap_3();
            if before_img.is_some() {
                row = row.child(card("BEFORE", danger, before_img, before_meta));
            }
            if after_img.is_some() {
                row = row.child(card("AFTER", success, after_img, after_meta));
            }
            row.into_any_element()
        };

        v_flex()
            .size_full()
            .min_h_0()
            .child(toolbar)
            .child(body)
            .into_any_element()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[::core::prelude::v1::test]
    fn image_format_and_meta_formatting_cover_all_extensions_and_units() {
        assert_eq!(image_format_for_path("a.PNG"), Some(ImageFormat::Png));
        assert_eq!(image_format_for_path("a.jpg"), Some(ImageFormat::Jpeg));
        assert_eq!(image_format_for_path("a.jpeg"), Some(ImageFormat::Jpeg));
        assert_eq!(image_format_for_path("a.gif"), Some(ImageFormat::Gif));
        assert_eq!(image_format_for_path("a.webp"), Some(ImageFormat::Webp));
        assert_eq!(image_format_for_path("a.bmp"), Some(ImageFormat::Bmp));
        assert_eq!(image_format_for_path("a.ico"), Some(ImageFormat::Ico));
        assert_eq!(image_format_for_path("a.svg"), Some(ImageFormat::Svg));
        assert_eq!(image_format_for_path("notes.txt"), None);

        let small = ImageVersion {
            bytes: vec![],
            byte_len: 512,
            dimensions: Some((16, 16)),
        };
        assert_eq!(
            format_version_meta("BEFORE", &small),
            "BEFORE  16×16 · 512 B"
        );

        let kb = ImageVersion {
            bytes: vec![],
            byte_len: 2048,
            dimensions: None,
        };
        assert_eq!(format_version_meta("AFTER", &kb), "AFTER  2.0 KiB");

        let mb = ImageVersion {
            bytes: vec![],
            byte_len: 2 * 1024 * 1024,
            dimensions: Some((1920, 1080)),
        };
        assert_eq!(
            format_version_meta("AFTER", &mb),
            "AFTER  1920×1080 · 2.00 MiB"
        );
        let dark_bg = checkerboard_bg(true);
        let light_bg = checkerboard_bg(false);
        assert_ne!(dark_bg, light_bg);
        assert!(dark_bg.l < light_bg.l);
    }
}
