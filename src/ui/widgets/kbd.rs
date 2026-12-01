//! Keyboard hints: bordered key caps ("Ctrl" "K") and inline shortcut text ("Ctrl+Shift+K").

use crate::geom::{vec2, Rect};
use crate::text::FontId;
use crate::ui::{Align, Response, Ui};

/// Height of a key cap.
const CAP_HEIGHT: f32 = 18.0;
/// Horizontal padding inside a key cap.
const CAP_PAD: f32 = 6.0;
/// Gap between consecutive key caps.
const CAP_GAP: f32 = 4.0;

impl<'a> Ui<'a> {
    /// Key caps for a shortcut, one per key: `ui.kbd(&["Ctrl", "K"])`. Laid out as one
    /// widget; the response covers all caps.
    pub fn kbd(&mut self, keys: &[&str]) -> Response {
        let st = self.style().clone();
        let size = st.mono_size - 1.5;
        let mut w = 0.0;
        for (i, k) in keys.iter().enumerate() {
            w += self.text_width(k, FontId::MONO, size) + 2.0 * CAP_PAD + if i > 0 { CAP_GAP } else { 0.0 };
        }
        let rect = self.allocate(vec2(w, CAP_HEIGHT));
        let fill = st.raised_hover;
        let text = st.text_secondary;
        let mut x = rect.min.x;
        for k in keys {
            let cw = self.text_width(k, FontId::MONO, size) + 2.0 * CAP_PAD;
            let cap = Rect::from_min_size(vec2(x, rect.min.y), vec2(cw, CAP_HEIGHT));
            self.painter().rect_bordered(cap, st.rounding - 1.0, fill, 1.0, st.border_strong);
            self.paint_text(cap, Align::Center, k, FontId::MONO, size, text);
            x += cw + CAP_GAP;
        }
        Response { id: self.id(), rect, ..Response::default() }
    }

    /// A shortcut as quiet monospaced text, next to the action it triggers
    /// ("Compact now  Ctrl+Shift+K").
    pub fn shortcut(&mut self, text: &str) -> Response {
        let st = self.style().clone();
        let size = st.small_size;
        let w = self.text_width(text, FontId::MONO, size);
        let h = self.fonts().line_height(FontId::MONO, size);
        let rect = self.allocate(vec2(w, h));
        self.paint_text(rect, Align::Left, text, FontId::MONO, size, st.text_muted);
        Response { id: self.id(), rect, ..Response::default() }
    }
}
