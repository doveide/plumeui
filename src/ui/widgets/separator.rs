//! Separator lines.

use crate::geom::{vec2, Rect};
use crate::ui::Ui;

impl<'a> Ui<'a> {
    /// Thin line across the layout direction.
    pub fn separator(&mut self) {
        let color = self.style().border;
        if self.is_vertical() {
            let w = self.available_width();
            let rect = self.allocate(vec2(w, 5.0));
            let y = rect.center().y.floor();
            self.painter().rect(Rect::from_xywh(rect.min.x, y, w, 1.0), 0.0, color);
        } else {
            let h = self.style().interact_height - 8.0;
            let rect = self.allocate(vec2(5.0, h));
            let x = rect.center().x.floor();
            self.painter().rect(Rect::from_xywh(x, rect.min.y, 1.0, h), 0.0, color);
        }
    }
}
