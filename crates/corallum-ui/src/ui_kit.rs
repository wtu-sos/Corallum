//! Thin adapter over GPUI Kit (`gpui` + `gpui-component`).
//!
//! Keeping component imports, theme mode switching, and font configuration here
//! isolates the rest of the UI layer from upstream `gpui` / `gpui-component`
//! API changes.

use std::path::PathBuf;
use std::time::Duration;

use corallum_plugin::PluginThemeStyle;
use gpui_kit::component::scroll::ScrollbarMode;
use gpui_kit::component::tooltip::TooltipDefaults;
use gpui_kit::component::{Theme, ThemeMode};
use gpui_kit::*;

/// Global hover delay before button tooltips appear (10 seconds).
pub const TOOLTIP_SHOW_DELAY: Duration = Duration::from_secs(10);

/// Preferred UI font stack (CJK + Latin) on Windows 11.
pub const UI_FONT_FAMILY: &str = "Microsoft YaHei UI";
/// Preferred monospace font for SHAs and command output.
pub const MONO_FONT_FAMILY: &str = "Cascadia Mono";

/// Tracks built-in preset and optional active plugin UI style override.
#[derive(Default)]
struct ThemePresetGlobal {
    swiss_coral: bool,
    plugin_style: Option<PluginThemeStyle>,
}

impl Global for ThemePresetGlobal {}

/// Initialize the GPUI Kit layers (`gpui-component` themes, inputs, overlays,
/// notifications, ...) and apply Corallum's font preferences.
pub fn init(cx: &mut App) {
    gpui_kit::init(cx);
    cx.set_global(ThemePresetGlobal::default());
    configure_fonts(cx);
    // Keep thin scrollbars visibly rendered on Windows instead of auto-hiding.
    Theme::set_scrollbar_mode(ScrollbarMode::Always, cx);
    // Require a 10-second hover before showing button tooltips (with zero grace
    // period so every button waits the full 10 seconds independently).
    cx.set_global(
        TooltipDefaults::new()
            .with_show_delay(TOOLTIP_SHOW_DELAY)
            .with_grace_period(Duration::ZERO),
    );
}

/// Apply either the default neutral `gpui-component` palette or the Swiss Coral
/// accent preset, clearing any active plugin theme override.
pub fn apply_theme_preset(cx: &mut App, swiss_coral: bool) {
    let mode = if is_dark(cx) {
        ThemeMode::Dark
    } else {
        ThemeMode::Light
    };
    cx.set_global(ThemePresetGlobal {
        swiss_coral,
        plugin_style: None,
    });
    Theme::change(mode, None, cx);
    configure_fonts(cx);
    if swiss_coral {
        apply_swiss_theme(cx);
    }
}

/// Returns `true` when the Swiss Coral accent preset is currently enabled.
pub fn is_swiss_coral(cx: &App) -> bool {
    cx.try_global::<ThemePresetGlobal>()
        .is_some_and(|state| state.swiss_coral && state.plugin_style.is_none())
}

/// Name of the currently active plugin theme style, if any.
pub fn active_plugin_style_name(cx: &App) -> Option<String> {
    cx.try_global::<ThemePresetGlobal>()
        .and_then(|state| state.plugin_style.as_ref())
        .map(|s| {
            s.name
                .clone()
                .unwrap_or_else(|| "自定义插件样式".to_string())
        })
}

/// Active plugin background wallpaper path and clamped opacity, if any valid
/// local image file is configured.
pub fn active_background_image(cx: &App) -> Option<(PathBuf, f32)> {
    let style = cx
        .try_global::<ThemePresetGlobal>()?
        .plugin_style
        .as_ref()?;
    let raw = style.background_image.as_deref()?.trim();
    if raw.is_empty() {
        return None;
    }
    let path = PathBuf::from(raw);
    if !path.is_file() {
        return None;
    }
    let opacity = style.background_opacity.unwrap_or(0.22).clamp(0.05, 0.50);
    Some((path, opacity))
}

/// Parse a `#RRGGBB` (or `RRGGBB`) hex color string into `Hsla`.
pub fn parse_hex_color(raw: &str) -> Option<Hsla> {
    let hex = raw.trim().trim_start_matches('#');
    if hex.len() != 6 {
        return None;
    }
    let val = u32::from_str_radix(hex, 16).ok()?;
    Some(rgb(val).into())
}

/// Apply a declarative [`PluginThemeStyle`] live on top of the active theme.
pub fn apply_plugin_theme(cx: &mut App, style: PluginThemeStyle) {
    let mode = match style
        .mode
        .as_deref()
        .map(str::trim)
        .map(str::to_ascii_lowercase)
        .as_deref()
    {
        Some("dark") => ThemeMode::Dark,
        Some("light") => ThemeMode::Light,
        _ => {
            if is_dark(cx) {
                ThemeMode::Dark
            } else {
                ThemeMode::Light
            }
        }
    };
    Theme::change(mode, None, cx);
    configure_fonts(cx);

    Theme::update(cx, |theme| {
        if let Some(radius) = style.radius_px {
            let r = radius.clamp(0.0, 24.0);
            theme.radius = px(r);
            theme.radius_lg = px((r + 2.0).min(26.0));
        }
        if let Some(shadow) = style.shadow {
            theme.shadow = shadow;
        }

        let c = &mut theme.colors;
        if let Some(bg) = style.background_color.as_deref().and_then(parse_hex_color) {
            c.background = bg;
            c.list = bg;
            c.list_even = bg;
        }
        if let Some(fg) = style.foreground_color.as_deref().and_then(parse_hex_color) {
            c.foreground = fg;
            c.secondary_foreground = fg;
            c.accent_foreground = fg;
            c.sidebar_foreground = fg;
        }
        if let Some(border) = style.border_color.as_deref().and_then(parse_hex_color) {
            c.border = border;
            c.input = border;
            c.sidebar_border = border;
        }
        if let Some(sidebar) = style.sidebar_color.as_deref().and_then(parse_hex_color) {
            c.sidebar = sidebar;
        }
        if let Some(primary) = style.primary_color.as_deref().and_then(parse_hex_color) {
            let hover = primary.opacity(0.88);
            let active = primary.opacity(0.76);
            let white = hsla(0.0, 0.0, 1.0, 1.0);
            c.primary = primary;
            c.primary_hover = hover;
            c.primary_active = active;
            c.primary_foreground = white;
            c.button_primary = primary;
            c.button_primary_hover = hover;
            c.button_primary_active = active;
            c.button_primary_foreground = white;
            c.sidebar_primary = primary;
            c.sidebar_primary_foreground = white;
            c.ring = primary;
            c.caret = primary;
            c.link = primary;
            c.link_hover = hover;
            c.link_active = active;
            c.list_active = primary.opacity(0.14);
            c.list_active_border = primary;
        }
    });

    let prev_coral = cx
        .try_global::<ThemePresetGlobal>()
        .is_some_and(|s| s.swiss_coral);
    cx.set_global(ThemePresetGlobal {
        swiss_coral: prev_coral,
        plugin_style: Some(style),
    });
}

/// Remove any active plugin theme override and restore the user's configured
/// built-in preset (`default` or `swiss_coral`).
pub fn reset_plugin_theme(cx: &mut App, swiss_coral: bool) {
    apply_theme_preset(cx, swiss_coral);
}

/// Apply the Minimalism & Swiss Style ("Swiss Coral") design tokens to the
/// active light or dark theme: razor-sharp geometry, high-contrast ink on
/// architectural paper/obsidian, crisp hairline rules, and a single iconic
/// Signal Coral accent (`#E03E2D` light / `#F05242` dark).
pub fn apply_swiss_theme(cx: &mut App) {
    Theme::update(cx, |theme| {
        theme.radius = px(1.);
        theme.radius_lg = px(2.);
        theme.shadow = false;
        theme.focus_ring = false;

        let dark = theme.is_dark();
        let c = &mut theme.colors;
        if dark {
            let coral = hsla(0.015, 0.85, 0.60, 1.0); // #F05242
            let coral_hover = hsla(0.015, 0.86, 0.66, 1.0);
            let coral_active = hsla(0.015, 0.75, 0.51, 1.0);
            let white = hsla(0.0, 0.0, 1.0, 1.0);

            c.background = hsla(0.667, 0.07, 0.055, 1.0); // #0E0E10
            c.foreground = hsla(0.16, 0.14, 0.955, 1.0); // #F4F4F1
            c.muted = hsla(0.667, 0.06, 0.115, 1.0); // #1C1C1F
            c.muted_foreground = hsla(0.16, 0.03, 0.60, 1.0); // #9B9B96
            c.border = hsla(0.667, 0.05, 0.195, 1.0); // #2F2F34
            c.input = hsla(0.667, 0.05, 0.22, 1.0);
            c.secondary = hsla(0.667, 0.05, 0.14, 1.0);
            c.secondary_foreground = c.foreground;
            c.secondary_hover = hsla(0.667, 0.05, 0.19, 1.0);
            c.secondary_active = hsla(0.667, 0.05, 0.24, 1.0);
            c.accent = hsla(0.667, 0.05, 0.15, 1.0);
            c.accent_foreground = c.foreground;

            c.primary = coral;
            c.primary_hover = coral_hover;
            c.primary_active = coral_active;
            c.primary_foreground = white;
            c.button_primary = coral;
            c.button_primary_hover = coral_hover;
            c.button_primary_active = coral_active;
            c.button_primary_foreground = white;
            c.ring = coral;
            c.caret = coral;
            c.link = coral;
            c.link_hover = coral_hover;
            c.link_active = coral_active;

            c.sidebar = hsla(0.667, 0.06, 0.075, 1.0); // #121215
            c.sidebar_foreground = c.foreground;
            c.sidebar_border = c.border;
            c.sidebar_accent = hsla(0.667, 0.05, 0.14, 1.0);
            c.sidebar_accent_foreground = c.foreground;
            c.sidebar_primary = coral;
            c.sidebar_primary_foreground = white;

            c.list = c.background;
            c.list_hover = hsla(0.667, 0.05, 0.13, 1.0);
            c.list_active = coral.opacity(0.14);
            c.list_active_border = coral;
            c.list_even = c.background;
            c.list_head = c.muted;

            c.success = hsla(0.40, 0.65, 0.48, 1.0);
            c.warning = hsla(0.09, 0.90, 0.56, 1.0);
            c.danger = hsla(0.0, 0.84, 0.60, 1.0);
        } else {
            let coral = hsla(0.015, 0.75, 0.53, 1.0); // #E03E2D
            let coral_hover = hsla(0.015, 0.70, 0.46, 1.0); // #C83324
            let coral_active = hsla(0.015, 0.72, 0.38, 1.0); // #A8281B
            let white = hsla(0.0, 0.0, 1.0, 1.0);

            c.background = white; // pure architectural paper
            c.foreground = hsla(0.667, 0.06, 0.06, 1.0); // #0E0E10 carbon ink
            c.muted = hsla(0.16, 0.11, 0.945, 1.0); // #F2F2EF warm stone
            c.muted_foreground = hsla(0.16, 0.02, 0.35, 1.0); // #5B5B57 crisp gray ink
            c.border = hsla(0.16, 0.08, 0.81, 1.0); // #D2D2CC architectural hairline
            c.input = hsla(0.16, 0.07, 0.76, 1.0);
            c.secondary = hsla(0.16, 0.09, 0.92, 1.0);
            c.secondary_foreground = c.foreground;
            c.secondary_hover = hsla(0.16, 0.08, 0.88, 1.0);
            c.secondary_active = hsla(0.16, 0.08, 0.84, 1.0);
            c.accent = hsla(0.16, 0.09, 0.915, 1.0);
            c.accent_foreground = c.foreground;

            c.primary = coral;
            c.primary_hover = coral_hover;
            c.primary_active = coral_active;
            c.primary_foreground = white;
            c.button_primary = coral;
            c.button_primary_hover = coral_hover;
            c.button_primary_active = coral_active;
            c.button_primary_foreground = white;
            c.ring = coral;
            c.caret = coral;
            c.link = coral;
            c.link_hover = coral_hover;
            c.link_active = coral_active;

            c.sidebar = hsla(0.16, 0.14, 0.962, 1.0); // #F6F6F3
            c.sidebar_foreground = c.foreground;
            c.sidebar_border = c.border;
            c.sidebar_accent = hsla(0.16, 0.10, 0.90, 1.0);
            c.sidebar_accent_foreground = c.foreground;
            c.sidebar_primary = coral;
            c.sidebar_primary_foreground = white;

            c.list = c.background;
            c.list_hover = hsla(0.16, 0.10, 0.925, 1.0);
            c.list_active = coral.opacity(0.09);
            c.list_active_border = coral;
            c.list_even = c.background;
            c.list_head = c.muted;

            c.success = hsla(0.42, 0.78, 0.27, 1.0); // #0F7A47 deep Swiss emerald
            c.warning = hsla(0.08, 0.90, 0.37, 1.0); // #B45309 architectural ochre
            c.danger = hsla(0.0, 0.74, 0.45, 1.0); // #C81E1E
        }
    });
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
    configure_fonts(cx);
    if is_swiss_coral(cx) {
        apply_swiss_theme(cx);
    }
    next
}
