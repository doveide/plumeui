//! Chips: pill-shaped toggles, with optional leading icons.

use super::ICON_GAP;
use crate::assets::IconId;
use crate::geom::vec2;
use crate::text::FontId;
use crate::ui::{Response, Sense, Ui};

impl<'a> Ui<'a> {
    /// Pill toggle ("Terminal", "Web" tool chips).
    pub fn chip(&mut self, selected: &mut bool, text: &str) -> Response {
        self.chip_impl(selected, None, text)
    }
    /// [`Ui::chip`] with a leading icon.
    pub fn chip_icon(&mut self, selected: &mut bool, icon: IconId, text: &str) -> Response {
        self.chip_impl(selected, Some(icon), text)
    }

    fn chip_impl(&mut self, selected: &mut bool, icon: Option<IconId>, text: &str) -> Response {
        let st = self.style().clone();
        let tw = self.text_width(text, FontId::UI, st.font_size);
        let iw = if icon.is_some() { self.icon_size() + ICON_GAP } else { 0.0 };
        let rect = self.allocate(vec2(tw + iw + 24.0, 26.0));
        let id = self.next_auto_id();
        let mut resp = self.interact(rect, id, Sense::CLICK);
        if resp.clicked {
            *selected = !*selected;
            resp.changed = true;
        }
        let t = self.animate_id(id.with("on"), if *selected { 1.0 } else { 0.0 }, st.motion);
        let hover = self.anim_bool(id.with("hover"), resp.hovered);
        let fill = st.raised.with_alpha(hover * 0.8 * (1.0 - t)).lerp(st.accent.with_alpha(0.16), t);
        let border = st.border_strong.lerp(st.accent.with_alpha(0.75), t);
        let text_color = st.text_muted.lerp(st.text, hover * 0.6).lerp(st.accent_text, t);
        self.painter().rect_bordered(rect, rect.height() * 0.5, fill, 1.0, border);
        self.paint_icon_label(rect, icon, text, Some(tw), FontId::UI, st.font_size, text_color, false);
        resp
    }
}
