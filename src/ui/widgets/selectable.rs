//! Selectable list items (sidebars, menus).

use super::ICON_GAP;
use crate::assets::IconId;
use crate::geom::{vec2, Rect};
use crate::text::FontId;
use crate::ui::{Response, Sense, Ui};

impl<'a> Ui<'a> {
    /// Full-width list item (sidebars, menus). Highlighted when `selected`.
    pub fn selectable(&mut self, selected: bool, text: &str) -> Response {
        self.selectable_impl(selected, None, text)
    }
    /// [`Ui::selectable`] with a leading icon.
    pub fn selectable_icon(&mut self, selected: bool, icon: IconId, text: &str) -> Response {
        self.selectable_impl(selected, Some(icon), text)
    }

    fn selectable_impl(&mut self, selected: bool, icon: Option<IconId>, text: &str) -> Response {
        let st = self.style().clone();
        let w = if self.is_vertical() {
            self.available_width()
        } else {
            let iw = if icon.is_some() { self.icon_size() + ICON_GAP } else { 0.0 };
            self.text_width(text, FontId::UI, st.font_size) + iw + 2.0 * st.button_padding
        };
        let rect = self.allocate(vec2(w, st.interact_height));
        let id = self.next_auto_id();
        let resp = self.interact(rect, id, Sense::CLICK);
        let hover = self.anim_bool(id.with("hover"), resp.hovered);
        let sel = self.animate_id(id.with("sel"), if selected { 1.0 } else { 0.0 }, st.motion);
        let fill = st.raised.with_alpha((hover * 0.6).max(sel));
        if fill.a > 0.0 {
            self.painter().rect(rect, st.rounding, fill);
        }
        // Accent marker that grows in when selected.
        if sel > 0.01 {
            let h = (rect.height() - 12.0) * sel;
            let bar = Rect::from_center_size(vec2(rect.min.x + 2.5, rect.center().y), vec2(3.0, h));
            self.painter().rect(bar, 1.5, st.accent.with_alpha(sel));
        }
        let color = st.text_muted.lerp(st.text, hover.max(sel).max(0.75));
        let content = Rect::from_min_max(vec2(rect.min.x + 10.0, rect.min.y), vec2(rect.max.x - 6.0, rect.max.y));
        self.paint_icon_label(content, icon, text, None, FontId::UI, st.font_size, color, true);
        resp
    }
}
