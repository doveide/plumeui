//! Standalone icons (e.g. Lucide icons from the asset bundle).

use crate::assets::IconId;
use crate::geom::{vec2, Color};
use crate::ui::{Response, Ui};

impl<'a> Ui<'a> {
    /// An icon `size` px square in the text color (e.g. a Lucide icon from
    /// `assets.icons.get("search")`, resolved once at startup).
    pub fn icon(&mut self, icon: IconId, size: f32) -> Response {
        let color = self.style().text;
        self.icon_colored(icon, size, color)
    }

    /// An icon `size` px square tinted with `color`.
    pub fn icon_colored(&mut self, icon: IconId, size: f32, color: Color) -> Response {
        let rect = self.allocate(vec2(size, size));
        self.paint_icon(rect.center(), size, icon, color);
        Response { id: self.id, rect, ..Response::default() }
    }
}
