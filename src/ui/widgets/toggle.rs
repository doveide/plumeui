//! On/off toggle switch, in a regular and a small size.

use crate::geom::{vec2, Color, Rect, Vec2};
use crate::input::CursorIcon;
use crate::ui::{Response, Sense, Ui};

impl<'a> Ui<'a> {
    /// On/off switch. The knob springs between the ends.
    pub fn toggle(&mut self, on: &mut bool) -> Response {
        self.toggle_impl(on, vec2(36.0, 20.0))
    }

    /// Smaller [`Ui::toggle`] for dense rows (settings lists, inline "watch" switches).
    pub fn toggle_small(&mut self, on: &mut bool) -> Response {
        self.toggle_impl(on, vec2(26.0, 15.0))
    }

    fn toggle_impl(&mut self, on: &mut bool, size: Vec2) -> Response {
        let st = self.style().clone();
        let rect = self.allocate(size);
        let id = self.next_auto_id();
        let mut resp = self.interact(rect, id, Sense::CLICK);
        if resp.clicked {
            *on = !*on;
            resp.changed = true;
        }
        let target = if *on { 1.0 } else { 0.0 };
        let t = self.animate_id(id.with("on"), target, st.motion);
        let knob_t = self.animate_id(id.with("knob"), target, crate::anim::Motion::BOUNCY);
        let hover = self.anim_bool(id.with("hover"), resp.hovered);
        let press = self.anim_bool(id.with("down"), self.is_active(id));
        let track = st.border_strong.lerp(st.raised_hover, hover * 0.5).lerp(st.accent, t);
        let r = rect.height() * 0.5;
        self.painter().rect(rect, r, track);
        // The knob stretches a little while pressed.
        let inset = (rect.height() * 0.1).round();
        let knob_d = rect.height() - 2.0 * inset;
        let knob_w = knob_d + knob_d * 0.25 * press;
        let travel = rect.width() - 2.0 * inset - knob_w;
        let x = rect.min.x + inset + travel * knob_t.clamp(-0.08, 1.08);
        let knob = Rect::from_min_size(vec2(x, rect.min.y + inset), vec2(knob_w, knob_d));
        self.painter().shadow(knob, knob_d * 0.5, Color::rgba(0.0, 0.0, 0.0, 0.3), 3.0, 0.0, vec2(0.0, 1.0));
        // On a light accent track a light knob would vanish: it darkens as the switch turns on.
        let knob_color = if st.accent.r + st.accent.g + st.accent.b > 2.1 { st.text.lerp(st.on_accent, t) } else { st.text };
        self.painter().rect(knob, knob_d * 0.5, knob_color);
        if resp.hovered {
            self.set_cursor(CursorIcon::Pointer);
        }
        resp
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ui::tests::{mv, press, release, Harness};

    #[test]
    fn small_toggle_flips_on_click() {
        let mut h = Harness::new();
        let mut on = false;
        let mut build = |ui: &mut Ui| {
            ui.toggle_small(&mut on);
        };
        h.frame(vec![], |ui| build(ui));
        for ev in [mv(8.0, 7.0), press(8.0, 7.0), release(8.0, 7.0)] {
            h.frame(vec![ev], |ui| build(ui));
        }
        drop(build);
        assert!(on);
    }
}
