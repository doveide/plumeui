//! Text and icon painting helpers on [`Ui`].

use super::Ui;
use crate::assets::IconId;
use crate::geom::{vec2, Color, Rect, Vec2};
use crate::paint::{Command, TextShape};
use crate::text::FontId;

/// Horizontal text alignment for [`Ui::paint_text`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Align {
    /// Text starts at the rect's left edge.
    Left,
    /// Text is centered in the rect.
    Center,
    /// Text ends at the rect's right edge.
    Right,
}

/// Small built-in strokes for widget chrome (chevrons, checkmarks, close crosses), so
/// widgets don't need icons from the app's assets. Drawn like Lucide icons: round caps,
/// a stroke of `size / 12`, in a `size`×`size` box.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Glyph {
    /// `>`
    ChevronRight,
    /// `<`
    ChevronLeft,
    /// `v`, as on a dropdown.
    ChevronDown,
    /// `^`
    ChevronUp,
    /// A checkmark.
    Check,
    /// An `x` cross.
    Close,
    /// `+`
    Plus,
    /// `-`
    Minus,
}

impl<'a> Ui<'a> {
    // --- Text helpers -----------------------------------------------------

    /// Paints one line of text vertically centered in `rect`, aligned horizontally.
    pub fn paint_text(&mut self, rect: Rect, align: Align, text: &str, font: FontId, size: f32, color: Color) {
        let lh = self.fonts.line_height(font, size);
        let x = match align {
            Align::Left => rect.min.x,
            Align::Center => rect.center().x - self.fonts.measure(text, font, size).x * 0.5,
            Align::Right => rect.max.x - self.fonts.measure(text, font, size).x,
        };
        let pos = vec2(x, rect.center().y - lh * 0.5);
        self.painter().text(pos, text, font, size, color);
    }

    /// Like [`Ui::paint_text`], but cut to the width of `rect` with a trailing "…" when it
    /// doesn't fit. Allocation-free (the text goes straight into the draw list's arena).
    #[allow(clippy::too_many_arguments)]
    pub fn paint_text_truncated(&mut self, rect: Rect, align: Align, text: &str, font: FontId, size: f32, color: Color) {
        let Some(keep) = self.fonts.fit_prefix(text, font, size, rect.width()) else {
            return self.paint_text(rect, align, text, font, size, color);
        };
        let shown = &text[..keep];
        let w = self.fonts.measure(shown, font, size).x + self.fonts.measure("…", font, size).x;
        let lh = self.fonts.line_height(font, size);
        let x = match align {
            Align::Left => rect.min.x,
            Align::Center => rect.center().x - w * 0.5,
            Align::Right => rect.max.x - w,
        };
        let pos = vec2(x, rect.center().y - lh * 0.5);
        let p = self.painter();
        let start = p.text.len() as u32;
        p.text.push_str(shown);
        p.text.push('…');
        let end = p.text.len() as u32;
        p.push(Command::Text(TextShape { pos, text: start..end, font, size, color }));
    }

    /// Paints `icon` in a `size`×`size` square centered at `center`, snapped to the
    /// physical pixel grid so it rasterizes crisply.
    pub fn paint_icon(&mut self, center: Vec2, size: f32, icon: IconId, color: Color) {
        let rect = self.icon_rect(center, size);
        self.painter().icon(rect, icon, color);
    }

    /// A `size`×`size` square around `center` aligned to whole physical pixels.
    pub fn icon_rect(&self, center: Vec2, size: f32) -> Rect {
        let s = self.ctx.input.scale_factor.max(1e-3);
        let px = (size * s).round().max(1.0);
        let min = vec2(((center.x * s) - px * 0.5).round() / s, ((center.y * s) - px * 0.5).round() / s);
        Rect::from_min_size(min, vec2(px / s, px / s))
    }

    /// Width of one line of text.
    pub fn text_width(&mut self, text: &str, font: FontId, size: f32) -> f32 {
        self.fonts.measure(text, font, size).x
    }

    /// Paints `glyph` in a `size`×`size` box centered at `center`.
    pub fn paint_glyph(&mut self, glyph: Glyph, center: Vec2, size: f32, color: Color) {
        // Lucide geometry on its 24-unit grid, around the center (12, 12).
        let k = size / 24.0;
        let p = |x: f32, y: f32| center + vec2((x - 12.0) * k, (y - 12.0) * k);
        let width = 2.0 * k;
        let d = self.painter();
        match glyph {
            Glyph::ChevronRight => d.polyline(&[p(9.0, 6.0), p(15.0, 12.0), p(9.0, 18.0)], width, color),
            Glyph::ChevronLeft => d.polyline(&[p(15.0, 6.0), p(9.0, 12.0), p(15.0, 18.0)], width, color),
            Glyph::ChevronDown => d.polyline(&[p(6.0, 9.0), p(12.0, 15.0), p(18.0, 9.0)], width, color),
            Glyph::ChevronUp => d.polyline(&[p(6.0, 15.0), p(12.0, 9.0), p(18.0, 15.0)], width, color),
            Glyph::Check => d.polyline(&[p(4.0, 12.0), p(9.0, 17.0), p(20.0, 6.0)], width, color),
            Glyph::Close => {
                d.line(p(6.0, 6.0), p(18.0, 18.0), width, color);
                d.line(p(18.0, 6.0), p(6.0, 18.0), width, color);
            }
            Glyph::Plus => {
                d.line(p(5.0, 12.0), p(19.0, 12.0), width, color);
                d.line(p(12.0, 5.0), p(12.0, 19.0), width, color);
            }
            Glyph::Minus => d.line(p(5.0, 12.0), p(19.0, 12.0), width, color),
        }
    }
}
