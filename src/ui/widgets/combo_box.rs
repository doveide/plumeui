//! Combo boxes: a dropdown choosing one of several options.

use crate::geom::{vec2, Rect};
use crate::input::{CursorIcon, Key, PointerButton};
use crate::paint::Transform;
use crate::text::FontId;
use crate::ui::{Align, LayerId, Order, Response, Sense, Ui};

impl<'a> Ui<'a> {
    /// Dropdown choosing one of `options`. The list opens in a popup layer
    /// above everything (fading and scaling in) and closes on selection, Escape
    /// or a press outside.
    pub fn combo(&mut self, selected: &mut usize, options: &[&str]) -> Response {
        let st = self.style().clone();
        let w = if self.is_vertical() {
            self.available_width()
        } else {
            let mut widest = 0.0f32;
            for o in options {
                widest = widest.max(self.text_width(o, FontId::UI, st.font_size));
            }
            widest + 2.0 * st.button_padding + 18.0
        };
        let rect = self.allocate(vec2(w, st.interact_height + 4.0));
        let id = self.next_auto_id();
        let mut resp = self.interact(rect, id, Sense::CLICK);
        let mut open = self.ctx.open_popup == Some(id);
        if resp.clicked {
            open = !open;
        }
        let popup_id = id.with("popup");
        let layer = LayerId { order: Order::Foreground, id: popup_id };
        // Outside press (not on the field itself) or Escape closes.
        if open
            && ((self.ctx.input.button_pressed(PointerButton::Primary).is_some()
                && self.ctx.pressed_layer != Some(layer)
                && !resp.pressed)
                || self.ctx.input.key_pressed(Key::Escape))
        {
            open = false;
        }

        let hover = self.anim_bool(id.with("hover"), resp.hovered || open);
        let border = st.border.lerp(st.border_strong, hover);
        self.painter().rect_bordered(rect, st.rounding, st.field, 1.0, border);
        let current = options.get(*selected).copied().unwrap_or("");
        let text_rect = Rect::from_min_max(rect.min + vec2(st.button_padding, 0.0), rect.max - vec2(28.0, 0.0));
        self.paint_text_truncated(text_rect, Align::Left, current, FontId::UI, st.font_size, st.text);
        // Chevron flips while open.
        let flip = self.animate_id(id.with("chevron"), if open { 1.0 } else { 0.0 }, st.motion);
        let c = vec2(rect.max.x - 14.0, rect.center().y);
        let dy = 2.0 - 4.0 * flip;
        let chevron = [c + vec2(-4.0, -dy), c + vec2(0.0, dy), c + vec2(4.0, -dy)];
        self.painter().polyline(&chevron, 1.5, st.text_muted);

        if let Some(v) = self.presence_id(popup_id.with("presence"), open, st.motion_fast) {
            let item_h = 28.0;
            let h = options.len() as f32 * item_h + 8.0;
            let screen = self.screen_rect();
            let mut popup = Rect::from_min_size(vec2(rect.min.x, rect.max.y + 4.0), vec2(rect.width(), h));
            let mut anchor = vec2(popup.center().x, popup.min.y);
            if popup.max.y > screen.max.y && rect.min.y - h - 4.0 >= 0.0 {
                popup = popup.translate(vec2(0.0, -(h + rect.height() + 8.0)));
                anchor.y = popup.max.y;
            }
            let mut pui = self.layer_ui(layer, popup_id);
            pui.interactive = open;
            pui.interact(popup, popup_id, Sense::HOVER);
            let p = pui.painter();
            p.push_opacity(v);
            p.push_transform(Transform::scale_around(anchor, 0.95 + 0.05 * v));
            p.shadow(popup, st.rounding, st.shadow, 18.0, 0.0, vec2(0.0, 6.0));
            p.rect_bordered(popup, st.rounding, st.raised, 1.0, st.border_strong);
            for (i, text) in options.iter().enumerate() {
                let item = Rect::from_min_size(popup.min + vec2(4.0, 4.0 + i as f32 * item_h), vec2(popup.width() - 8.0, item_h));
                let r = pui.interact(item, popup_id.with(i), Sense::CLICK);
                let ih = pui.anim_bool(popup_id.with(("hover", i)), r.hovered);
                let fill = if i == *selected { st.raised_active.lerp(st.raised_hover, ih) } else { st.raised_hover.with_alpha(ih) };
                if fill.a > 0.0 {
                    pui.painter().rect(item, st.rounding - 2.0, fill);
                }
                let tr = Rect::from_min_max(item.min + vec2(8.0, 0.0), item.max - vec2(4.0, 0.0));
                pui.paint_text_truncated(tr, Align::Left, text, FontId::UI, st.font_size, st.text);
                if r.clicked {
                    if *selected != i {
                        *selected = i;
                        resp.changed = true;
                    }
                    open = false;
                }
            }
            let p = pui.painter();
            p.pop_transform();
            p.pop_opacity();
        }
        if open {
            self.ctx.open_popup = Some(id);
        } else if self.ctx.open_popup == Some(id) {
            self.ctx.open_popup = None;
        }
        if resp.hovered {
            self.set_cursor(CursorIcon::Pointer);
        }
        resp
    }
}
