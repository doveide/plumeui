//! Badges: count bubbles ("2"), status pills with a colored dot ("● passed") and small tags ("rs", "new").

use crate::geom::{vec2, Color, Rect};
use crate::text::FontId;
use crate::ui::{Align, Response, Ui};

impl<'a> Ui<'a> {
    /// Accent count bubble on a dock item or tab ("2", "+1", "99+"): a circle for one
    /// character, a pill for more.
    pub fn count_badge(&mut self, text: &str) -> Response {
        let st = self.style().clone();
        let size = st.small_size - 2.0;
        let h = 16.0;
        let w = (self.text_width(text, FontId::UI_SEMIBOLD, size) + 10.0).max(h);
        let rect = self.allocate(vec2(w, h));
        self.painter().rect(rect, h * 0.5, st.accent);
        self.paint_text(rect, Align::Center, text, FontId::UI_SEMIBOLD, size, st.on_accent);
        Response { id: self.id(), rect, ..Response::default() }
    }

    /// Status pill: a dot and a label in `color` on a faint wash of it ("● passed" in
    /// green, "● failed" in red).
    pub fn status_pill(&mut self, text: &str, color: Color) -> Response {
        let st = self.style().clone();
        let size = st.small_size;
        let (h, pad, dot, gap) = (18.0, 8.0, 6.0, 5.0);
        let tw = self.text_width(text, FontId::UI, size);
        let rect = self.allocate(vec2(pad + dot + gap + tw + pad, h));
        // Translucent washes blend brighter in linear light than in the design, so keep it light.
        self.painter().rect(rect, h * 0.5, color.with_alpha(0.1));
        let dot_rect = Rect::from_center_size(vec2(rect.min.x + pad + dot * 0.5, rect.center().y), vec2(dot, dot));
        self.painter().rect(dot_rect, dot * 0.5, color);
        let tr = Rect::from_min_max(vec2(dot_rect.max.x + gap, rect.min.y), rect.max);
        self.paint_text(tr, Align::Left, text, FontId::UI, size, color);
        Response { id: self.id(), rect, ..Response::default() }
    }

    /// Small neutral tag (file kinds like "rs", labels like "beta").
    pub fn tag(&mut self, text: &str) -> Response {
        let st = self.style().clone();
        self.tag_impl(text, st.raised_hover, st.text_muted)
    }

    /// Small tag tinted with `color` ("new" in green).
    pub fn tag_colored(&mut self, text: &str, color: Color) -> Response {
        self.tag_impl(text, color.with_alpha(0.12), color)
    }

    fn tag_impl(&mut self, text: &str, fill: Color, text_color: Color) -> Response {
        let st = self.style().clone();
        let size = st.small_size - 1.0;
        let h = 16.0;
        let w = (self.text_width(text, FontId::UI, size) + 10.0).max(h);
        let rect = self.allocate(vec2(w, h));
        self.painter().rect(rect, st.rounding - 2.0, fill);
        self.paint_text(rect, Align::Center, text, FontId::UI, size, text_color);
        Response { id: self.id(), rect, ..Response::default() }
    }
}
