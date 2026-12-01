//! Theme: colors and metrics used by every widget.

use crate::anim::{Easing, Motion, Pace};
use crate::geom::{vec2, Color, Vec2};

/// Colors and metrics of the UI. `Style::default()` is the dark warm palette
/// of dove's flow editor.
#[derive(Clone, Debug)]
pub struct Style {
    /// App background (canvas, tab bars).
    pub bg: Color,
    /// Panel / window background.
    pub panel: Color,
    /// Raised surfaces: buttons, nodes, selected items.
    pub raised: Color,
    /// `raised` under the pointer.
    pub raised_hover: Color,
    /// `raised` while pressed.
    pub raised_active: Color,
    /// Background of text fields and other inputs.
    pub field: Color,
    /// Hairline separators and widget outlines.
    pub border: Color,
    /// Outlines that must stand out: buttons, checkboxes, hovered borders.
    pub border_strong: Color,
    /// Primary text.
    pub text: Color,
    /// Between `text` and `text_muted`: icons and secondary labels (key caps, pills).
    pub text_secondary: Color,
    /// Hints, captions and inactive labels.
    pub text_muted: Color,
    /// Placeholders, disabled text, idle markers.
    pub text_faint: Color,
    /// Brand color: primary buttons, checked controls, drop targets, active indicators.
    pub accent: Color,
    /// `accent` under the pointer.
    pub accent_hover: Color,
    /// Accent-colored text on dark backgrounds (selected chips).
    pub accent_text: Color,
    /// Text on accent-filled surfaces (primary buttons).
    pub on_accent: Color,
    /// Node header tints for apps (warm, green, purple); no widget uses them.
    pub header_warm: Color,
    /// See `header_warm`.
    pub header_green: Color,
    /// See `header_warm`.
    pub header_purple: Color,
    /// Palette blue for apps; no widget uses it.
    pub blue: Color,
    /// Palette purple for apps; no widget uses it.
    pub purple: Color,
    /// Success and added lines (done status, diff additions).
    pub green: Color,
    /// Needs attention: filling up, waiting on the user (amber).
    pub warning: Color,
    /// Destructive actions, errors, nearly full (red).
    pub danger: Color,
    /// Text selection highlight.
    pub selection: Color,
    /// Drop shadow under popups, floating panels and drag previews.
    pub shadow: Color,
    /// Canvas grid lines / dots.
    pub grid: Color,

    /// Body text size in logical px.
    pub font_size: f32,
    /// Small text: badges, tags, small buttons.
    pub small_size: f32,
    /// `Ui::heading` text.
    pub heading_size: f32,
    /// Monospace text: code views, editors, key caps.
    pub mono_size: f32,

    /// Gap between consecutive widgets (x in horizontal layouts, y in vertical ones).
    pub spacing: Vec2,
    /// Inner padding of windows and dock panels.
    pub padding: f32,
    /// Horizontal padding inside buttons.
    pub button_padding: f32,
    /// Height of buttons, fields and rows in horizontal layouts.
    pub interact_height: f32,
    /// Corner radius of buttons, fields and popups.
    pub rounding: f32,
    /// Corner radius of floating windows.
    pub window_rounding: f32,
    /// Height of a floating window's title bar.
    pub title_bar_height: f32,
    /// Height of tab bars (dock panels, `Tabs`).
    pub tab_bar_height: f32,
    /// Left indent of nested content (`Ui::indent`, collapsing bodies).
    pub indent: f32,
    /// Width of the value column in [`crate::ui::Ui::property`] rows.
    pub property_width: f32,
    /// Width of scrollbars.
    pub scrollbar_width: f32,
    /// How fast UI animation runs (hover fades, springs, pop-ins, smooth scrolling, and the
    /// `Ui::animate*` helpers): calm stretches every transition, fast turns them off.
    pub pace: Pace,
    /// Hover/press feedback.
    pub motion_fast: Motion,
    /// Popups, tooltips, collapsing headers, window pop-in.
    pub motion: Motion,
    /// Sliding highlights, toggle knobs, drop previews, smooth scrolling.
    pub motion_spring: Motion,
    /// The text caret moving to its new place (typing, arrows, clicks).
    pub motion_caret: Motion,
    /// Typed and pasted text fading and rising into place.
    pub motion_typing: Motion,
    /// Backdrop blur radius of floating windows (0 = opaque windows).
    pub window_blur: f32,
    /// Tint laid over the blurred backdrop of floating windows.
    pub window_tint: Color,
}

impl Default for Style {
    fn default() -> Style {
        let accent = Color::hex(0xe07a5f);
        Style {
            bg: Color::hex(0x1b1918),
            panel: Color::hex(0x201e1c),
            raised: Color::hex(0x2a2725),
            raised_hover: Color::hex(0x34302d),
            raised_active: Color::hex(0x242120),
            field: Color::hex(0x1d1b1a),
            border: Color::hex(0x2f2c29),
            border_strong: Color::hex(0x3d3935),
            text: Color::hex(0xe8e4df),
            text_secondary: Color::hex(0xbfb9b2),
            text_muted: Color::hex(0x8f8a84),
            text_faint: Color::hex(0x5e5954),
            accent,
            accent_hover: Color::hex(0xe98d74),
            accent_text: Color::hex(0xeba48f),
            on_accent: Color::hex(0x1b1918),
            header_warm: Color::hex(0x3a2f2a),
            header_green: Color::hex(0x2f3a2f),
            header_purple: Color::hex(0x34304a),
            blue: Color::hex(0x7fa7e0),
            purple: Color::hex(0xa58be0),
            green: Color::hex(0x7fb07f),
            warning: Color::hex(0xe0b45f),
            danger: Color::hex(0xe06c5f),
            selection: accent.with_alpha(0.35),
            shadow: Color::rgba(0.0, 0.0, 0.0, 0.5),
            grid: Color::hex(0x262321),

            font_size: 13.5,
            small_size: 12.0,
            heading_size: 15.0,
            mono_size: 12.5,

            spacing: vec2(8.0, 6.0),
            padding: 10.0,
            button_padding: 12.0,
            interact_height: 28.0,
            rounding: 6.0,
            window_rounding: 8.0,
            title_bar_height: 32.0,
            tab_bar_height: 32.0,
            indent: 16.0,
            property_width: 120.0,
            scrollbar_width: 6.0,
            pace: Pace::Balanced,
            motion_fast: Motion::FAST,
            motion: Motion::NORMAL,
            // Critically damped: quick, no overshoot.
            motion_caret: Motion::spring(1600.0, 80.0),
            motion_typing: Motion::tween(0.14, Easing::OutCubic),
            motion_spring: Motion::Spring { stiffness: 420.0, damping: 30.0, mass: 1.0 },
            window_blur: 16.0,
            window_tint: Color::hex(0x201e1c).with_alpha(0.82),
        }
    }
}

impl Style {
    /// dove's Graphite palette: neutral grays, a silver accent, and color only where it
    /// means something (green for success, blue for information). Metrics are the default
    /// ones, with slightly smaller text to match Inter at dove's sizes.
    pub fn graphite() -> Style {
        let accent = Color::hex(0xc7ccd4);
        Style {
            bg: Color::hex(0x151515),
            panel: Color::hex(0x1c1c1c),
            raised: Color::hex(0x262626),
            raised_hover: Color::hex(0x2c2c2c),
            raised_active: Color::hex(0x222222),
            field: Color::hex(0x191919),
            border: Color::hex(0x2a2a2a),
            border_strong: Color::hex(0x3a3a3a),
            text: Color::hex(0xf2f2f2),
            text_secondary: Color::hex(0xc8c8c8),
            text_muted: Color::hex(0x9c9c9c),
            text_faint: Color::hex(0x5e5e5e),
            accent,
            accent_hover: Color::hex(0xd6dae0),
            accent_text: accent,
            on_accent: Color::hex(0x151515),
            header_warm: Color::hex(0x2c2c2c),
            header_green: Color::hex(0x26302a),
            header_purple: Color::hex(0x2a2a33),
            blue: Color::hex(0x9db8d6),
            purple: Color::hex(0xb4a7d6),
            green: Color::hex(0x8fc29b),
            warning: Color::hex(0xe0b45f),
            danger: Color::hex(0xff6b6b),
            selection: accent.with_alpha(0.25),
            shadow: Color::rgba(0.0, 0.0, 0.0, 0.5),
            grid: Color::hex(0x202020),
            font_size: 13.0,
            small_size: 11.5,
            mono_size: 12.0,
            window_tint: Color::hex(0x202020).with_alpha(0.85),
            ..Style::default()
        }
    }
}
