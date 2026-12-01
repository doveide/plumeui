//! Sliders (a value along a track, dragged or clicked) and spinners (work going on).

use std::ops::RangeInclusive;

use crate::anim::{Motion, Pace};
use crate::geom::{vec2, Color, Rect, Vec2};
use crate::input::CursorIcon;
use crate::ui::{Response, Sense, Ui};

/// Height of a slider's track.
const TRACK: f32 = 4.0;
/// Diameter of its knob (resting, and hovered or dragged).
const KNOB: f32 = 14.0;
const KNOB_HOT: f32 = 16.0;

/// A value picked along a track: drag the knob, or press anywhere on the track (the knob
/// springs there and follows the pointer from then on).
///
/// ```no_run
/// # use plumeui::ui::{Slider, Ui};
/// # fn f(ui: &mut Ui, temperature: &mut f32) {
/// if Slider::new(temperature, 0.0..=2.0).step(0.1).width(200.0).show(ui).changed {
///     // ...
/// }
/// # }
/// ```
pub struct Slider<'v> {
    value: &'v mut f32,
    range: RangeInclusive<f32>,
    step: f32,
    width: Option<f32>,
}

impl<'v> Slider<'v> {
    /// A slider editing `value` within `range`, any value (no step).
    pub fn new(value: &'v mut f32, range: RangeInclusive<f32>) -> Slider<'v> {
        Slider { value, range, step: 0.0, width: None }
    }
    /// Values are multiples of `step` from the range's start (0: any value).
    pub fn step(mut self, step: f32) -> Self {
        self.step = step.max(0.0);
        self
    }
    /// Width of the track. Default: the rest of the row in vertical layouts, 160 in rows.
    pub fn width(mut self, width: f32) -> Self {
        self.width = Some(width);
        self
    }

    /// Lays out and paints the slider; `changed` when the value moved.
    pub fn show(self, ui: &mut Ui) -> Response {
        let Slider { value, range, step, width } = self;
        let (lo, hi) = (*range.start(), *range.end());
        let st = ui.style();
        let (h, accent, track_color, knob_color, motion) = (st.interact_height, st.accent, st.border_strong, st.text, st.motion_spring);
        let w = width.unwrap_or_else(|| if ui.is_vertical() { ui.available_width() } else { 160.0 }).max(KNOB_HOT);
        let rect = ui.allocate(vec2(w, h));
        let id = ui.next_auto_id();
        let mut resp = ui.interact(rect, id, Sense::CLICK_AND_DRAG);
        // The knob's center travels between the track's ends, inset by its radius.
        let (x0, x1) = (rect.min.x + KNOB_HOT * 0.5, rect.max.x - KNOB_HOT * 0.5);
        // (A NaN value or an unbounded range sits at the start: a NaN knob would never settle.)
        let to_t = |v: f32| {
            let t = if hi > lo { (v - lo) / (hi - lo) } else { 0.0 };
            if t.is_nan() { 0.0 } else { t.clamp(0.0, 1.0) }
        };
        let held = ui.is_active(id);
        if held {
            if let Some(p) = ui.pointer_pos() {
                let t = ((p.x - x0) / (x1 - x0).max(1.0)).clamp(0.0, 1.0);
                let mut v = lo + t * (hi - lo);
                if step > 0.0 {
                    v = (lo + ((v - lo) / step).round() * step).clamp(lo.min(hi), hi.max(lo));
                }
                if v != *value {
                    *value = v;
                    resp.changed = true;
                }
            }
            ui.set_cursor(CursorIcon::Grabbing);
        } else if resp.hovered {
            ui.set_cursor(CursorIcon::Pointer);
        }
        // Following the pointer exactly while dragged; a press on the track springs there.
        let t = to_t(*value);
        let knob_motion = if resp.dragged { Motion::INSTANT } else { motion };
        let shown = ui.animate_id(id.with("t"), t, knob_motion).clamp(0.0, 1.0);
        let hot = ui.anim_bool(id.with("hot"), resp.hovered || held);
        let cx = x0 + (x1 - x0) * shown;
        let cy = rect.center().y;

        let p = ui.painter();
        let track = Rect::from_min_max(vec2(x0, cy - TRACK * 0.5), vec2(x1, cy + TRACK * 0.5));
        p.rect(track, TRACK * 0.5, track_color);
        p.rect(Rect::from_min_max(track.min, vec2(cx, track.max.y)), TRACK * 0.5, accent);
        let d = KNOB + (KNOB_HOT - KNOB) * hot;
        let knob = Rect::from_center_size(vec2(cx, cy), vec2(d, d));
        p.shadow(knob, d * 0.5, Color::rgba(0.0, 0.0, 0.0, 0.3 + 0.1 * hot), 4.0, 0.0, vec2(0.0, 1.0));
        p.rect(knob, d * 0.5, knob_color);
        // A ring of the accent while it's held.
        if hot > 0.0 {
            p.rect_bordered(knob.expand(3.0 * hot), d * 0.5 + 3.0 * hot, Color::TRANSPARENT, 1.5, accent.with_alpha(0.35 * hot));
        }
        resp
    }
}

impl<'a> Ui<'a> {
    /// A [`Slider`] over `range` (any value in it).
    pub fn slider(&mut self, value: &mut f32, range: RangeInclusive<f32>) -> Response {
        Slider::new(value, range).show(self)
    }

    /// A spinner `size` across: an arc going round, for work of unknown length. It turns
    /// at its own tempo whatever the [`Pace`]; with [`Pace::Fast`] (no animation) it rests.
    pub fn spinner(&mut self, size: f32) -> Response {
        let rect = self.allocate(vec2(size, size));
        let id = self.next_auto_id();
        let resp = self.interact(rect, id, Sense::HOVER);
        let st = self.style();
        let (color, still) = (st.text_muted, st.pace == Pace::Fast);
        let turn = if still {
            0.0
        } else {
            self.request_repaint();
            (self.input().time * 1.15).fract() as f32
        };
        // Three quarters of a circle, as a polyline of short segments (no allocation).
        const SEGMENTS: usize = 24;
        let r = size * 0.5 - size / 12.0;
        let c = rect.center();
        let start = turn * std::f32::consts::TAU;
        let mut points = [Vec2::ZERO; SEGMENTS + 1];
        for (i, p) in points.iter_mut().enumerate() {
            let a = start + i as f32 / SEGMENTS as f32 * std::f32::consts::TAU * 0.75;
            *p = c + vec2(a.cos(), a.sin()) * r;
        }
        self.painter().polyline(&points, size / 12.0, color);
        resp
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ui::tests::{drag, mv, press, release, Harness};

    #[test]
    fn dragging_and_clicking_set_the_value_in_steps() {
        let mut h = Harness::new();
        let mut v = 0.5f32;
        let mut build = |ui: &mut Ui| {
            Slider::new(&mut v, 0.0..=1.0).step(0.25).width(208.0).show(ui);
        };
        h.frame(vec![], |ui| build(ui));
        // The knob travels from x 8 to x 200; dragging it to x 170 lands nearest 0.75.
        drag(&mut h, vec2(104.0, 14.0), vec2(170.0, 14.0), &mut build);
        drop(build);
        assert_eq!(v, 0.75);
        let mut build = |ui: &mut Ui| {
            Slider::new(&mut v, 0.0..=1.0).step(0.25).width(208.0).show(ui);
        };
        // A press near the start jumps there.
        for ev in [mv(10.0, 14.0), press(10.0, 14.0), release(10.0, 14.0)] {
            h.frame(vec![ev], |ui| build(ui));
        }
        drop(build);
        assert_eq!(v, 0.0);
    }

    #[test]
    fn a_nan_value_lets_the_app_idle() {
        let mut h = Harness::new();
        let mut v = f32::NAN;
        let mut repaint = true;
        for _ in 0..30 {
            repaint = h
                .frame(vec![], |ui| {
                    Slider::new(&mut v, 0.0..=1.0).show(ui);
                })
                .repaint;
        }
        assert!(!repaint, "the knob settles (at the start)");
    }
}
