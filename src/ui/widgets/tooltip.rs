//! Tooltips shown after hovering a widget for a moment.

use crate::geom::{vec2, Rect};
use crate::paint::Transform;
use crate::text::FontId;
use crate::ui::{Align, Id, LayerId, Order, Response, Ui};

/// Hover time before a tooltip shows.
const TOOLTIP_DELAY: f64 = 0.45;

impl<'a> Ui<'a> {
    /// Shows `text` near the pointer after hovering `resp` for a moment; fades and
    /// scales in.
    pub fn tooltip(&mut self, resp: &Response, text: &str) {
        if !resp.hovered || self.ctx.active.is_some() {
            return;
        }
        let layer = LayerId { order: Order::Tooltip, id: Id::new("tooltip") };
        let fade_id = layer.id.with("fade");
        let now = self.ctx.input.time;
        let start = match self.ctx.tooltip {
            Some((id, t)) if id == resp.id => t,
            _ => {
                self.ctx.tooltip = Some((resp.id, now));
                // A new tooltip fades in from scratch.
                self.ctx.anim.remove(fade_id.0);
                now
            }
        };
        if now - start < TOOLTIP_DELAY {
            // Keep frames coming until the delay passed.
            self.request_repaint();
            return;
        }
        let Some(pointer) = self.pointer_pos() else { return };
        let st = self.style().clone();
        let size = self.fonts.measure(text, FontId::UI, st.small_size) + vec2(16.0, 10.0);
        let screen = self.screen_rect();
        let mut pos = pointer + vec2(12.0, 18.0);
        pos.x = pos.x.min(screen.max.x - size.x - 4.0).max(4.0);
        if pos.y + size.y > screen.max.y - 4.0 {
            pos.y = pointer.y - size.y - 8.0;
        }
        let rect = Rect::from_min_size(pos, size);
        let motion = self.motion(st.motion_fast);
        let v = self.ctx.anim.animate_from(fade_id.0, 0.0f32, 1.0, motion);
        let mut tip = self.layer_ui(layer, layer.id);
        let p = tip.painter();
        p.push_opacity(v);
        p.push_transform(Transform::scale_around(rect.min, 0.94 + 0.06 * v));
        p.shadow(rect, st.rounding, st.shadow, 12.0, 0.0, vec2(0.0, 4.0));
        p.rect_bordered(rect, st.rounding, st.raised, 1.0, st.border_strong);
        tip.paint_text(rect, Align::Center, text, FontId::UI, st.small_size, st.text);
        let p = tip.painter();
        p.pop_transform();
        p.pop_opacity();
    }
}
