//! Dropdown pill: a compact trigger showing the current choice ("Ⓐ opus-5-5 high ⌄"),
//! e.g. the model picker in a composer bar. The app opens its own popover on click.

use crate::assets::IconId;
use crate::geom::{vec2, Rect};
use crate::input::CursorIcon;
use crate::paint::Transform;
use crate::text::FontId;
use crate::ui::{Align, Response, Sense, Ui};

/// Gap between the pill's icon, label, value and chevron.
const GAP: f32 = 7.0;
/// Horizontal padding inside the pill.
const PAD: f32 = 8.0;

/// Dropdown pill builder: `DropdownPill::new("opus-5-5").value("high").icon(logo).open(open).show(ui)`.
#[derive(Clone, Copy, Debug)]
pub struct DropdownPill<'a> {
    label: &'a str,
    value: &'a str,
    icon: Option<IconId>,
    open: bool,
}

impl<'a> DropdownPill<'a> {
    /// `label` is shown in the monospaced font (model names, branches, ids).
    pub fn new(label: &'a str) -> DropdownPill<'a> {
        DropdownPill { label, value: "", icon: None, open: false }
    }
    /// Muted secondary value after the label ("high").
    pub fn value(mut self, value: &'a str) -> Self {
        self.value = value;
        self
    }
    /// Leading icon (a provider logo).
    pub fn icon(mut self, icon: IconId) -> Self {
        self.icon = Some(icon);
        self
    }
    /// The menu it opens is showing: the pill stays highlighted and its chevron points up.
    pub fn open(mut self, open: bool) -> Self {
        self.open = open;
        self
    }
    /// Lays out and paints the pill; `clicked` toggles the app's menu.
    pub fn show(self, ui: &mut Ui) -> Response {
        ui.dropdown_pill_impl(self)
    }
}

impl<'a> Ui<'a> {
    /// [`DropdownPill`] with a label and a muted value; `clicked` toggles the app's menu.
    pub fn dropdown_pill(&mut self, label: &str, value: &str) -> Response {
        DropdownPill::new(label).value(value).show(self)
    }

    fn dropdown_pill_impl(&mut self, p: DropdownPill) -> Response {
        let st = self.style().clone();
        let height = st.interact_height - 2.0;
        let label_size = st.mono_size - 0.5;
        let value_size = st.small_size;
        let icon_size = 13.0;
        let chevron = 11.0;
        let lw = self.text_width(p.label, FontId::MONO, label_size);
        let vw = if p.value.is_empty() { 0.0 } else { self.text_width(p.value, FontId::UI, value_size) + GAP };
        let iw = if p.icon.is_some() { icon_size + GAP } else { 0.0 };
        let rect = self.allocate(vec2(PAD + iw + lw + vw + GAP + chevron + PAD, height));
        let id = self.next_auto_id();
        let resp = self.interact(rect, id, Sense::CLICK);
        let hover = self.anim_bool(id.with("hover"), resp.hovered || p.open);
        let down = self.anim_bool(id.with("down"), self.is_active(id) && resp.hovered);
        let flip = self.animate_id(id.with("chevron"), if p.open { 1.0 } else { 0.0 }, st.motion);
        if resp.hovered {
            self.set_cursor(CursorIcon::Pointer);
        }

        let pressed = down > 0.0;
        if pressed {
            self.painter().push_transform(Transform::scale_around(rect.center(), 1.0 - 0.03 * down));
        }
        if hover > 0.0 {
            self.painter().rect(rect, st.rounding + 2.0, st.raised_hover.with_alpha(hover * (1.0 - 0.4 * down)));
        }
        let secondary = st.text_secondary;
        let cy = rect.center().y;
        let mut x = rect.min.x + PAD;
        if let Some(icon) = p.icon {
            self.paint_icon(vec2(x + icon_size * 0.5, cy), icon_size, icon, secondary.lerp(st.text, hover * 0.5));
            x += iw;
        }
        let label_rect = Rect::from_min_max(vec2(x, rect.min.y), vec2(x + lw, rect.max.y));
        self.paint_text(label_rect, Align::Left, p.label, FontId::MONO, label_size, secondary.lerp(st.text, hover * 0.5));
        x += lw + GAP;
        if !p.value.is_empty() {
            let value_rect = Rect::from_min_max(vec2(x, rect.min.y), vec2(x + vw, rect.max.y));
            self.paint_text(value_rect, Align::Left, p.value, FontId::UI, value_size, st.text_muted);
            x += vw;
        }
        // Chevron-down that flips to point up while the menu is open.
        let c = vec2(x + chevron * 0.5, cy);
        let k = chevron / 24.0;
        let dy = 3.0 * k * (1.0 - 2.0 * flip);
        let points = [c + vec2(-6.0 * k, -dy), c + vec2(0.0, dy), c + vec2(6.0 * k, -dy)];
        self.painter().polyline(&points, (2.0 * k).max(1.0), st.text_muted);
        if pressed {
            self.painter().pop_transform();
        }
        resp
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ui::tests::{mv, press, release, Harness};

    #[test]
    fn dropdown_pill_reports_clicks() {
        let mut h = Harness::new();
        let mut open = false;
        let mut build = |ui: &mut Ui| {
            ui.horizontal(|ui| {
                if DropdownPill::new("opus-5-5").value("high").icon(IconId(1)).open(open).show(ui).clicked {
                    open = !open;
                }
            });
        };
        h.frame(vec![], |ui| build(ui));
        for ev in [mv(20.0, 14.0), press(20.0, 14.0), release(20.0, 14.0)] {
            h.frame(vec![ev], |ui| build(ui));
        }
        // A click beside the pill doesn't count.
        for ev in [mv(600.0, 14.0), press(600.0, 14.0), release(600.0, 14.0)] {
            h.frame(vec![ev], |ui| build(ui));
        }
        drop(build);
        assert!(open);
    }
}
