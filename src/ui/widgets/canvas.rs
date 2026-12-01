//! Pannable, zoomable canvas for node editors, and bezier wires.

use std::hash::Hash;

use crate::ui::{Sense, Ui};
use crate::geom::{vec2, Color, Rect, Vec2};
use crate::input::{CursorIcon, Key, PointerButton};
use crate::paint::{DrawList, StrokeStyle};

/// Background grid of a canvas.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum GridKind {
    /// No grid.
    None,
    /// 1px lines.
    Lines,
    /// A dot at each grid intersection.
    Dots,
}

/// Pan/zoom of a canvas, owned by the app.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct CanvasState {
    /// Screen offset (logical px) of canvas point (0, 0) from the canvas rect's top-left.
    pub offset: Vec2,
    /// Scale: screen px per canvas unit. Default 1.
    pub zoom: f32,
    /// Background grid. Default [`GridKind::Lines`].
    pub grid: GridKind,
    /// Grid spacing in canvas units.
    pub grid_spacing: f32,
    /// Smallest zoom the wheel reaches. Default 0.25.
    pub min_zoom: f32,
    /// Largest zoom the wheel reaches. Default 3.
    pub max_zoom: f32,
}

impl Default for CanvasState {
    fn default() -> CanvasState {
        CanvasState { offset: Vec2::ZERO, zoom: 1.0, grid: GridKind::Lines, grid_spacing: 40.0, min_zoom: 0.25, max_zoom: 3.0 }
    }
}

/// Maps canvas coordinates to screen coordinates for one frame.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct CanvasTransform {
    /// Screen rect of the canvas.
    pub rect: Rect,
    /// Screen offset of canvas point (0, 0) from `rect`'s top-left (see [`CanvasState::offset`]).
    pub offset: Vec2,
    /// Screen px per canvas unit.
    pub zoom: f32,
}

impl CanvasTransform {
    /// A canvas point in screen coordinates.
    pub fn to_screen(&self, p: Vec2) -> Vec2 {
        self.rect.min + self.offset + p * self.zoom
    }
    /// A screen point in canvas coordinates.
    pub fn to_canvas(&self, s: Vec2) -> Vec2 {
        (s - self.rect.min - self.offset) * (1.0 / self.zoom)
    }
    /// A canvas-space rect in screen coordinates.
    pub fn rect_to_screen(&self, r: Rect) -> Rect {
        Rect::from_min_max(self.to_screen(r.min), self.to_screen(r.max))
    }
    /// A canvas-space length in screen px.
    pub fn scale(&self, v: f32) -> f32 {
        v * self.zoom
    }
}

/// Paints a cubic bezier wire with horizontal tangents at both ends (node-editor style).
/// `dashed` uses dashes scaled to `width`; `glow` adds a soft halo.
pub fn paint_wire(list: &mut DrawList, from: Vec2, to: Vec2, color: Color, width: f32, dashed: bool, glow: bool) {
    // Control points pull horizontally; backwards wires (to.x < from.x) bend wider.
    let dx = (to.x - from.x).abs() * 0.5;
    let pull = if to.x >= from.x { dx.max(30.0) } else { dx.max(60.0) + (to.y - from.y).abs() * 0.25 };
    let mut style = StrokeStyle::new(width, color);
    if dashed {
        style = style.dashed(width * 3.0, width * 2.5);
    }
    if glow {
        style = style.glow(width * 3.0);
    }
    list.cubic(from, from + vec2(pull, 0.0), to - vec2(pull, 0.0), to, style);
}

impl<'a> Ui<'a> {
    /// Draws a 2px wire between two screen points (see [`paint_wire`]).
    pub fn wire(&mut self, from: Vec2, to: Vec2, color: Color, dashed: bool, glow: bool) {
        paint_wire(self.painter(), from, to, color, 2.0, dashed, glow);
    }

    /// Infinite canvas filling the available space. Pan by dragging the
    /// background, with the middle button, or Space + drag; wheel zooms around
    /// the pointer. `f` paints/interacts in screen space using the transform;
    /// widgets it registers take input before the background.
    pub fn canvas<R>(&mut self, id_source: impl Hash, state: &mut CanvasState, f: impl FnOnce(&mut Ui, CanvasTransform) -> R) -> R {
        let st = self.style().clone();
        let id = self.make_id(("canvas", id_source));
        let rect = self.available_rect();
        self.allocate_rect(rect);
        let pointer = self.pointer_pos();

        // Background drag pans.
        let bg = self.interact(rect, id, Sense::CLICK_AND_DRAG.union(Sense::SCROLL));
        if bg.dragged {
            state.offset += bg.drag_delta;
            self.set_cursor(CursorIcon::Grabbing);
        }

        // Middle-button drag pans from anywhere on the canvas (unless covered by another layer).
        if let Some(p) = self.input().button_pressed(PointerButton::Middle) {
            let on_top = self.ctx.top_hit(p).is_some_and(|w| w.layer == self.layer_id);
            if rect.contains(p) && on_top {
                self.ctx.canvas_pan = Some(id);
            }
        }
        if self.ctx.canvas_pan == Some(id) {
            if self.input().button_down(PointerButton::Middle) {
                state.offset += self.input().pointer_delta;
                self.set_cursor(CursorIcon::Grabbing);
            } else {
                self.ctx.canvas_pan = None;
            }
        }

        // Space + drag pans: while Space is held a pan surface is registered above
        // the content (it takes the press next frame).
        let space_pan = self.input().key_down(Key::Space) && !self.wants_keyboard();
        let space_id = id.with("space_pan");
        let space = self.response(space_id, rect, Sense::DRAG);
        if space.dragged {
            state.offset += space.drag_delta;
        }
        if space_pan && pointer.is_some_and(|p| rect.contains(p)) {
            self.set_cursor(if space.dragged { CursorIcon::Grabbing } else { CursorIcon::Grab });
        }

        // Wheel zoom keeps the canvas point under the pointer fixed.
        let scroll = self.input().scroll.y;
        if self.ctx.scroll_target == Some(id) && scroll != 0.0 {
            if let Some(p) = pointer {
                let before = (p - rect.min - state.offset) * (1.0 / state.zoom);
                state.zoom = (state.zoom * (scroll * 0.002).exp()).clamp(state.min_zoom, state.max_zoom);
                state.offset = p - rect.min - before * state.zoom;
            }
        }

        let t = CanvasTransform { rect, offset: state.offset, zoom: state.zoom };

        // Background and grid.
        self.painter().rect(rect, 0.0, st.bg);
        self.paint_grid(rect, state, &st);

        let r = self.child_clipped(rect, |ui| f(ui, t));

        if space_pan {
            self.register(space_id, rect, Sense::DRAG);
        }
        r
    }

    fn paint_grid(&mut self, rect: Rect, state: &CanvasState, st: &crate::ui::Style) {
        if state.grid == GridKind::None {
            return;
        }
        // Screen spacing, doubled until lines are at least 12px apart.
        let mut s = state.grid_spacing * state.zoom;
        if s <= 0.0 {
            return;
        }
        while s < 12.0 {
            s *= 2.0;
        }
        let origin = rect.min + state.offset;
        let x0 = rect.min.x + (origin.x - rect.min.x).rem_euclid(s);
        let y0 = rect.min.y + (origin.y - rect.min.y).rem_euclid(s);
        let clip = rect.intersect(&self.clip);
        let p = self.painter();
        p.push_clip(clip);
        match state.grid {
            GridKind::Lines => {
                let mut x = x0;
                while x < rect.max.x {
                    p.rect(Rect::from_xywh(x.floor(), rect.min.y, 1.0, rect.height()), 0.0, st.grid);
                    x += s;
                }
                let mut y = y0;
                while y < rect.max.y {
                    p.rect(Rect::from_xywh(rect.min.x, y.floor(), rect.width(), 1.0), 0.0, st.grid);
                    y += s;
                }
            }
            GridKind::Dots => {
                let dot = st.grid.lerp(st.text_faint, 0.5);
                let mut y = y0;
                while y < rect.max.y {
                    let mut x = x0;
                    while x < rect.max.x {
                        p.rect(Rect::from_center_size(vec2(x, y), vec2(2.0, 2.0)), 1.0, dot);
                        x += s;
                    }
                    y += s;
                }
            }
            GridKind::None => {}
        }
        p.pop_clip();
    }
}
