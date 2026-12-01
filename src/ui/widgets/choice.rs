//! Check boxes and radio buttons, each with a label; the whole row takes the click.

use crate::anim::Motion;
use crate::geom::{vec2, Rect};
use crate::input::CursorIcon;
use crate::text::FontId;
use crate::ui::{Align, Glyph, Response, Sense, Ui};

/// Side of the box or circle.
const MARK: f32 = 16.0;
/// Gap between it and the label.
const GAP: f32 = 8.0;

impl<'a> Ui<'a> {
    /// A check box with `label` after it: a click on either flips `*checked`. The check
    /// springs in as the box fills.
    pub fn checkbox(&mut self, checked: &mut bool, label: &str) -> Response {
        let (rect, mark, mut resp) = self.choice_row(label);
        if resp.clicked {
            *checked = !*checked;
            resp.changed = true;
        }
        let st = self.style();
        let (accent, on_accent, raised, border, faint, rounding) = (st.accent, st.on_accent, st.field, st.border_strong, st.text_faint, st.rounding);
        let id = resp.id;
        let t = self.anim_bool(id.with("on"), *checked);
        let pop = self.animate_id(id.with("pop"), if *checked { 1.0f32 } else { 0.6 }, Motion::BOUNCY);
        let hover = self.anim_bool(id.with("hover"), resp.hovered);
        let p = self.painter();
        let edge = border.lerp(faint, 0.6 * hover).lerp(accent, t);
        p.rect_bordered(mark, (rounding - 2.0).max(3.0), raised.lerp(accent, t), 1.0, edge);
        if t > 0.0 {
            self.paint_glyph(Glyph::Check, mark.center(), (MARK - 3.0) * pop, on_accent.with_alpha(t));
        }
        self.choice_label(rect, label, resp.hovered);
        resp
    }

    /// A radio button with `label` after it, shown selected when `selected`; returns its
    /// response (clicked: the app selects it). See [`Ui::radio_value`].
    pub fn radio(&mut self, selected: bool, label: &str) -> Response {
        let (rect, mark, resp) = self.choice_row(label);
        let st = self.style();
        let (accent, field, border, faint) = (st.accent, st.field, st.border_strong, st.text_faint);
        let id = resp.id;
        let t = self.anim_bool(id.with("on"), selected);
        let dot = self.animate_id(id.with("dot"), if selected { 1.0f32 } else { 0.0 }, Motion::BOUNCY).max(0.0);
        let hover = self.anim_bool(id.with("hover"), resp.hovered);
        let p = self.painter();
        let edge = border.lerp(faint, 0.6 * hover).lerp(accent, t);
        p.rect_bordered(mark, MARK * 0.5, field, 1.0, edge);
        if dot > 0.0 {
            let d = 8.0 * dot;
            p.rect(Rect::from_center_size(mark.center(), vec2(d, d)), d * 0.5, accent);
        }
        self.choice_label(rect, label, resp.hovered);
        resp
    }

    /// A radio button selecting `value` for `*current`: shown selected while they're equal,
    /// sets it when clicked (`changed` then).
    pub fn radio_value<T: PartialEq>(&mut self, current: &mut T, value: T, label: &str) -> Response {
        let mut resp = self.radio(*current == value, label);
        if resp.clicked && *current != value {
            *current = value;
            resp.changed = true;
        }
        resp
    }

    /// Lays out a choice row: (the row, the box/circle, the response of the whole row).
    fn choice_row(&mut self, label: &str) -> (Rect, Rect, Response) {
        let (size, h) = (self.style().font_size, self.style().interact_height);
        let tw = if label.is_empty() { 0.0 } else { GAP + self.text_width(label, FontId::UI, size) };
        let rect = self.allocate(vec2(MARK + tw, h.max(MARK)));
        let mark = Rect::from_center_size(vec2(rect.min.x + MARK * 0.5, rect.center().y), vec2(MARK, MARK));
        let id = self.next_auto_id();
        let resp = self.interact(rect, id, Sense::CLICK);
        if resp.hovered {
            self.set_cursor(CursorIcon::Pointer);
        }
        (rect, mark, resp)
    }

    fn choice_label(&mut self, rect: Rect, label: &str, hovered: bool) {
        if label.is_empty() {
            return;
        }
        let st = self.style();
        let (size, color) = (st.font_size, st.text_secondary.lerp(st.text, if hovered { 1.0 } else { 0.0 }));
        let r = Rect::from_min_max(vec2(rect.min.x + MARK + GAP, rect.min.y), rect.max);
        self.paint_text(r, Align::Left, label, FontId::UI, size, color);
    }
}

#[cfg(test)]
mod tests {
    use crate::ui::tests::{mv, press, release, Harness};
    use crate::ui::Ui;

    #[test]
    fn a_click_on_the_label_checks_and_radios_pick_one() {
        let mut h = Harness::new();
        let mut checked = false;
        let mut pick = 0;
        let build = |ui: &mut Ui, checked: &mut bool, pick: &mut i32| {
            ui.checkbox(checked, "Format on save");
            ui.radio_value(pick, 0, "Tabs");
            ui.radio_value(pick, 1, "Spaces");
        };
        h.frame(vec![], |ui| build(ui, &mut checked, &mut pick));
        // Rows are 28 tall, 6 apart: the label of the first at x 24.., the third at y 68..96.
        let click = |h: &mut Harness, x: f32, y: f32, checked: &mut bool, pick: &mut i32| {
            for ev in [mv(x, y), press(x, y), release(x, y)] {
                h.frame(vec![ev], |ui| build(ui, checked, pick));
            }
        };
        click(&mut h, 60.0, 14.0, &mut checked, &mut pick);
        assert!(checked);
        click(&mut h, 40.0, 82.0, &mut checked, &mut pick);
        assert_eq!(pick, 1);
        click(&mut h, 8.0, 14.0, &mut checked, &mut pick);
        assert!(!checked, "the box itself flips it back");
    }
}
