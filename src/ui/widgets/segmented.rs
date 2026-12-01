//! Segmented control with a sliding highlight, optional disabled options and a compact size.

use crate::geom::{vec2, Color, Rect};
use crate::input::CursorIcon;
use crate::text::FontId;
use crate::ui::{Align, Response, Sense, Ui};

/// A segmented control configured with a builder:
/// `Segmented::new(&mut effort, &["Min", "Low", "Med", "High"]).disabled(&[true, false, false, false]).show(ui)`.
pub struct Segmented<'a> {
    selected: &'a mut usize,
    options: &'a [&'a str],
    disabled: &'a [bool],
    compact: bool,
}

impl<'a> Segmented<'a> {
    /// A control over `options`, `*selected` being the index of the selected one.
    pub fn new(selected: &'a mut usize, options: &'a [&'a str]) -> Segmented<'a> {
        Segmented { selected, options, disabled: &[], compact: false }
    }
    /// Per-option flags: a `true` option is dimmed and can't be selected (e.g. an effort
    /// level the model doesn't support). Missing entries count as enabled.
    pub fn disabled(mut self, disabled: &'a [bool]) -> Self {
        self.disabled = disabled;
        self
    }
    /// Shorter, with smaller labels, for dense toolbars.
    pub fn compact(mut self) -> Self {
        self.compact = true;
        self
    }
    /// Lays out and paints the control; a click on an option selects it (`changed`).
    pub fn show(self, ui: &mut Ui) -> Response {
        ui.segmented_impl(self)
    }
}

impl<'a> Ui<'a> {
    /// Segmented control ("Ask | Edit | Auto", "Low Med High") with a highlight that
    /// slides to the selected segment. Fills the width (equal segments) in vertical
    /// layouts; sized to its labels otherwise.
    pub fn segmented(&mut self, selected: &mut usize, options: &[&str]) -> Response {
        Segmented::new(selected, options).show(self)
    }

    /// [`Ui::segmented`] where options flagged in `disabled` are dimmed and can't be picked.
    pub fn segmented_disabled(&mut self, selected: &mut usize, options: &[&str], disabled: &[bool]) -> Response {
        Segmented::new(selected, options).disabled(disabled).show(self)
    }

    fn segmented_impl(&mut self, s: Segmented) -> Response {
        let st = self.style().clone();
        let (height, size, pad) = if s.compact {
            (st.interact_height - 4.0, st.small_size, 8.0)
        } else {
            (st.interact_height, st.font_size, 10.0)
        };
        let inset = 2.0;
        let stretch = self.is_vertical();
        let n = s.options.len().max(1) as f32;
        let mut natural = 2.0 * inset;
        for o in s.options {
            natural += self.text_width(o, FontId::UI, size) + 2.0 * pad;
        }
        let total = if stretch { self.available_width() } else { natural };
        let rect = self.allocate(vec2(total, height));
        let id = self.next_auto_id();
        self.painter().rect_bordered(rect, st.rounding + 2.0, Color::TRANSPARENT, 1.0, st.border);

        let seg_h = rect.height() - 2.0 * inset;
        let is_disabled = |i: usize| s.disabled.get(i).copied().unwrap_or(false);
        // Segment rects: equal widths when stretched, label widths otherwise.
        let seg_rect = |ui: &mut Ui, x: f32, text: &str| {
            let w = if stretch { (rect.width() - 2.0 * inset) / n } else { ui.text_width(text, FontId::UI, size) + 2.0 * pad };
            Rect::from_min_size(vec2(x, rect.min.y + inset), vec2(w, seg_h))
        };

        let mut resp = Response { id, rect, ..Response::default() };
        let mut hovered_seg = None;
        let mut x = rect.min.x + inset;
        for (i, text) in s.options.iter().enumerate() {
            let seg = seg_rect(self, x, text);
            x = seg.max.x;
            if is_disabled(i) {
                // Still takes the pointer so what's beneath doesn't react through it.
                self.interact(seg, id.with(i), Sense::HOVER);
                continue;
            }
            let r = self.interact(seg, id.with(i), Sense::CLICK);
            if r.hovered {
                hovered_seg = Some(i);
                if i != *s.selected {
                    self.set_cursor(CursorIcon::Pointer);
                }
            }
            if r.clicked && *s.selected != i {
                *s.selected = i;
                resp.changed = true;
            }
            resp = resp.union(r);
            resp.id = id;
        }

        // Sliding highlight behind the selected segment (looked up after the clicks above).
        let mut x = rect.min.x + inset;
        let mut selected_rect = None;
        for (i, text) in s.options.iter().enumerate() {
            let seg = seg_rect(self, x, text);
            x = seg.max.x;
            if i == *s.selected {
                selected_rect = Some(seg);
            }
        }
        if let Some(seg) = selected_rect {
            let hl = self.animate_id(id.with("highlight"), seg, st.motion_spring);
            let fill = st.raised_hover.lerp(st.accent, 0.06);
            let border = st.border_strong.lerp(st.accent, 0.2);
            self.painter().rect_bordered(hl, st.rounding, fill, 1.0, border);
        }

        let mut x = rect.min.x + inset;
        for (i, text) in s.options.iter().enumerate() {
            let seg = seg_rect(self, x, text);
            x = seg.max.x;
            let color = if is_disabled(i) {
                st.text_faint.with_alpha(0.6)
            } else {
                let hover = self.anim_bool(id.with(("hover", i)), hovered_seg == Some(i));
                let sel = self.animate_id(id.with(("sel", i)), if i == *s.selected { 1.0 } else { 0.0 }, st.motion);
                st.text_muted.lerp(st.text, (hover * 0.5).max(sel))
            };
            self.paint_text_truncated(seg.expand(-4.0), Align::Center, text, FontId::UI, size, color);
        }
        resp
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ui::tests::{mv, press, release, Harness};

    fn click(h: &mut Harness, x: f32, y: f32, build: &mut dyn FnMut(&mut Ui)) {
        for ev in [mv(x, y), press(x, y), release(x, y)] {
            h.frame(vec![ev], |ui| build(ui));
        }
    }

    #[test]
    fn disabled_options_cannot_be_selected() {
        let mut h = Harness::new();
        let mut sel = 2usize;
        let mut changes = 0;
        // Stretched over 1000px: four 249px segments starting at x = 2.
        let mut build = |ui: &mut Ui| {
            if ui.segmented_disabled(&mut sel, &["Min", "Low", "Med", "High"], &[true, false, false, false]).changed {
                changes += 1;
            }
        };
        h.frame(vec![], |ui| build(ui));
        click(&mut h, 100.0, 14.0, &mut build);
        click(&mut h, 100.0, 14.0, &mut build);
        drop(build);
        assert_eq!((sel, changes), (2, 0), "a disabled option keeps the selection");

        let mut build = |ui: &mut Ui| {
            ui.segmented_disabled(&mut sel, &["Min", "Low", "Med", "High"], &[true, false, false, false]);
        };
        click(&mut h, 350.0, 14.0, &mut build);
        drop(build);
        assert_eq!(sel, 1);
    }

    #[test]
    fn compact_segmented_in_a_row_selects() {
        let mut h = Harness::new();
        let mut sel = 0usize;
        // Horizontal, sized to labels: "Ask" spans x 2..36 and "Edit" 36..76 (6px per char).
        let mut build = |ui: &mut Ui| {
            ui.horizontal(|ui| {
                Segmented::new(&mut sel, &["Ask", "Edit", "Auto"]).compact().show(ui);
            });
        };
        h.frame(vec![], |ui| build(ui));
        click(&mut h, 50.0, 14.0, &mut build);
        drop(build);
        assert_eq!(sel, 1);
    }
}
