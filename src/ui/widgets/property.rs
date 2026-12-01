//! Property rows: a label with right-aligned value widgets.

use crate::geom::{vec2, Rect};
use crate::text::FontId;
use crate::ui::layout::Dir;
use crate::ui::{Align, Ui};

impl<'a> Ui<'a> {
    /// Label on the left, value widget(s) right-aligned in the same row
    /// ("Budget per run ......... [$10.00]"). `f` lays out right to left.
    pub fn property<R>(&mut self, label: &str, f: impl FnOnce(&mut Ui) -> R) -> R {
        let st = self.style().clone();
        let w = self.available_width();
        let rect = self.allocate(vec2(w, st.interact_height + 4.0));
        self.paint_text(rect, Align::Left, label, FontId::UI, st.font_size, st.text);
        let label_w = self.text_width(label, FontId::UI, st.font_size);
        let value_rect = Rect::from_min_max(vec2(rect.min.x + label_w + st.spacing.x, rect.min.y), rect.max);
        let id = self.next_auto_id();
        let mut child = self.sub(id, value_rect, Dir::RightToLeft);
        // Vertically center the row content.
        child.cursor.y = rect.min.y + (rect.height() - st.interact_height) * 0.5;
        f(&mut child)
    }
}
