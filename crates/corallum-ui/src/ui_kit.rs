//! Thin adapter over GPUI Kit (`gpui` + `gpui-component`).
//!
//! Keeping component imports, theme mode switching, and font configuration here
//! isolates the rest of the UI layer from upstream `gpui` / `gpui-component`
//! API changes.

use gpui_kit::component::scroll::ScrollbarMode;
use gpui_kit::component::{Theme, ThemeMode};
use gpui_kit::*;

/// Preferred UI font stack (CJK + Latin) on Windows 11.
pub const UI_FONT_FAMILY: &str = "Microsoft YaHei UI";
/// Preferred monospace font for SHAs and command output.
pub const MONO_FONT_FAMILY: &str = "Cascadia Mono";

/// Initialize the GPUI Kit layers (`gpui-component` themes, inputs, overlays,
/// notifications, ...) and apply Corallum's font preferences.
pub fn init(cx: &mut App) {
    gpui_kit::init(cx);
    configure_fonts(cx);
    // Keep thin scrollbars visibly rendered on Windows instead of auto-hiding.
    Theme::set_scrollbar_mode(ScrollbarMode::Always, cx);
}

/// Apply the Corallum UI and monospace font families to the global theme.
pub fn configure_fonts(cx: &mut App) {
    Theme::update(cx, |theme| {
        theme.font_family = UI_FONT_FAMILY.into();
        theme.mono_font_family = MONO_FONT_FAMILY.into();
    });
}

/// Returns `true` when the dark theme is currently active.
pub fn is_dark(cx: &App) -> bool {
    Theme::global(cx).is_dark()
}

/// Toggle between the light and dark themes at runtime and return the new mode.
pub fn toggle_theme(cx: &mut App) -> ThemeMode {
    let next = if is_dark(cx) {
        ThemeMode::Light
    } else {
        ThemeMode::Dark
    };
    Theme::change(next, None, cx);
    next
}
