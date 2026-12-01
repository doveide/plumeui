//! Collapsing headers that animate their content open and closed.

use crate::geom::{vec2, Rect, Vec2};
use crate::text::FontId;
use crate::ui::layout::Dir;
use crate::ui::{Align, Sense, Ui};

/// Open state of a collapsing header and the height its content had when last shown.
#[derive(Clone, Copy, Debug, Default)]
pub(in crate::ui) struct CollapseState {
    open: bool,
    height: f32,
}

impl<'a> Ui<'a> {
    /// Header that shows/hides `f`'s content; open state is remembered per title.
    /// Opening and closing animate the content's height (clipped) and opacity.
    /// Returns `f`'s result while open.
    pub fn collapsing<R>(&mut self, title: &str, default_open: bool, f: impl FnOnce(&mut Ui) -> R) -> Option<R> {
        let st = self.style().clone();
        let id = self.make_id(("collapsing", title));
        let mut state = *self.ctx.collapsing.entry(id).or_insert(CollapseState { open: default_open, height: 0.0 });
        let w = self.available_width();
        let rect = self.allocate(vec2(w, 26.0));
        let resp = self.interact(rect, id, Sense::CLICK);
        if resp.clicked {
            state.open = !state.open;
        }
        let open = state.open;
        let t = self.animate_id(id.with("open"), if open { 1.0 } else { 0.0 }, st.motion);
        let hover = self.anim_bool(id.with("hover"), resp.hovered);
        if hover > 0.0 {
            self.painter().rect(rect, st.rounding, st.raised.with_alpha(0.5 * hover));
        }

        // Chevron ">" rotated by up to 90° (pointing down when open).
        let c = vec2(rect.min.x + 9.0, rect.center().y);
        let angle = t * std::f32::consts::FRAC_PI_2;
        let (s, co) = angle.sin_cos();
        let rot = |p: Vec2| c + vec2(p.x * co - p.y * s, p.x * s + p.y * co);
        let color = st.text_muted.lerp(st.text, hover);
        self.painter().polyline(&[rot(vec2(-2.0, -4.0)), rot(vec2(2.0, 0.0)), rot(vec2(-2.0, 4.0))], 1.5, color);
        let text_rect = Rect::from_min_max(vec2(rect.min.x + 20.0, rect.min.y), rect.max);
        self.paint_text_truncated(text_rect, Align::Left, title, FontId::UI_SEMIBOLD, st.font_size, st.text);

        if !open && t <= 0.0 {
            self.ctx.collapsing.insert(id, state);
            return None;
        }

        let mut body = self.available_rect();
        body.min.x += st.indent;
        let child_id = id.with("body");
        let animating = t < 1.0;
        let (r, used) = if animating {
            // Reveal the content from the top, clipped to its animated height.
            let visible_h = (state.height * t).max(0.0);
            let reveal = Rect::from_min_size(body.min, vec2(body.width(), visible_h));
            let clip = reveal.intersect(&self.clip);
            self.painter().push_clip(clip);
            self.painter().push_opacity(t.clamp(0.0, 1.0));
            let (r, used) = {
                let mut child = self.sub(child_id, body, Dir::Vertical);
                child.clip = clip;
                if !open {
                    child.interactive = false;
                }
                let r = f(&mut child);
                (r, child.used)
            };
            self.painter().pop_opacity();
            self.painter().pop_clip();
            if visible_h > 0.5 {
                self.allocate_rect(reveal);
            }
            (r, used)
        } else {
            let mut child = self.sub(child_id, body, Dir::Vertical);
            let r = f(&mut child);
            let used = child.used;
            if let Some(u) = used {
                self.allocate_rect(u);
            }
            (r, used)
        };
        state.height = used.map_or(0.0, |u| u.max.y - body.min.y);
        self.ctx.collapsing.insert(id, state);
        open.then_some(r)
    }
}
