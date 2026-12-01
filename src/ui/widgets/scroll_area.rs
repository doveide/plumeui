//! Scroll areas.

use crate::ui::layout::Dir;
use crate::ui::{Sense, Ui};
use crate::anim::Motion;
use crate::geom::{vec2, Rect};
use std::hash::Hash;

#[derive(Clone, Copy, Debug, Default)]
pub(in crate::ui) struct ScrollState {
    /// Target offset (wheel and thumb drags move it; the view follows smoothly).
    pub(in crate::ui) offset: f32,
    pub(in crate::ui) content_height: f32,
}

/// Where a scroll area's content goes this frame.
pub(in crate::ui) struct Content {
    /// Scope of the content's ids.
    pub(in crate::ui) id: crate::ui::Id,
    /// The content's top-left (scrolled) and width; unbounded downwards.
    pub(in crate::ui) rect: Rect,
    /// The part of it on screen (the viewport, cut to the parent's clip).
    pub(in crate::ui) clip: Rect,
}

impl Content {
    /// The rows `row_h` apart that the clip shows, one more each way: `first..last` (empty
    /// when none shows). From the clip, so a parent of unbounded height (another scroll
    /// area) or one that cuts the viewport short builds only what's visible.
    pub(in crate::ui) fn rows_in_view(&self, row_h: f32, rows: usize) -> (usize, usize) {
        let (top, bottom) = (self.clip.min.y - self.rect.min.y, self.clip.max.y - self.rect.min.y);
        let first = ((top.max(0.0) / row_h) as usize).saturating_sub(1).min(rows);
        let last = ((bottom.max(0.0) / row_h).ceil() as usize).saturating_add(1).min(rows);
        (first, last.max(first))
    }
}

impl<'a> Ui<'a> {
    /// Vertically scrolling region filling the rest of the available space.
    /// Scrolls smoothly with the mouse wheel and a thin draggable scrollbar; content is clipped.
    pub fn scroll_area<R>(&mut self, id_source: impl Hash, f: impl FnOnce(&mut Ui) -> R) -> R {
        self.scroll_area_impl(id_source, false, |ui, c| content(ui, c, f))
    }

    /// A [`Ui::scroll_area`] that starts at the bottom and stays there as the content grows,
    /// unless the user scrolled up (chats, logs). Scrolling back down follows again.
    pub fn scroll_area_to_bottom<R>(&mut self, id_source: impl Hash, f: impl FnOnce(&mut Ui) -> R) -> R {
        self.scroll_area_impl(id_source, true, |ui, c| content(ui, c, f))
    }

    /// A [`Ui::scroll_area`] over `rows` rows `row_height` apart, of which only those in view
    /// (and one more each way) are built: `row(ui, index)` draws one, in a ui of its own
    /// covering that row (its ids scoped by the index). For long lists (a file tree, a log,
    /// search results), a frame costs the same however long the list is.
    pub fn scroll_area_rows(&mut self, id_source: impl Hash, row_height: f32, rows: usize, mut row: impl FnMut(&mut Ui, usize)) {
        let row_h = row_height.max(1.0);
        self.scroll_area_impl(id_source, false, |ui, c| {
            let (first, last) = c.rows_in_view(row_h, rows);
            for i in first..last {
                let rect = Rect::from_min_size(vec2(c.rect.min.x, c.rect.min.y + i as f32 * row_h), vec2(c.rect.width(), row_h));
                let mut child = ui.sub(c.id.with(i), rect, Dir::Vertical);
                child.clip = c.clip;
                row(&mut child, i);
            }
            ((), rows as f32 * row_h)
        })
    }

    /// The scrolling: wheel, thumb, the smoothly following view; `build` lays out the
    /// content and says how tall it is.
    pub(in crate::ui) fn scroll_area_impl<R>(
        &mut self,
        id_source: impl Hash,
        follow_bottom: bool,
        build: impl FnOnce(&mut Ui, Content) -> (R, f32),
    ) -> R {
        let st = self.style().clone();
        let id = self.make_id(("scroll", id_source));
        let viewport = self.available_rect();
        self.allocate_rect(viewport);
        let first = !self.ctx.scroll.contains_key(&id);
        let mut state = self.ctx.scroll.get(&id).copied().unwrap_or_default();

        // The viewport is the wheel target; content registered later takes clicks.
        self.register(id, viewport, Sense::SCROLL);
        if self.ctx.scroll_target == Some(id) {
            state.offset -= self.ctx.input.scroll.y;
        }
        let max_offset = (state.content_height - viewport.height()).max(0.0);
        state.offset = state.offset.clamp(0.0, max_offset);
        let at_bottom = state.offset >= max_offset - 0.5;

        // The view follows the target offset smoothly (instantly while the thumb is dragged).
        let thumb_id = id.with("thumb");
        let dragging_thumb = self.is_active(thumb_id);
        let motion = if dragging_thumb { Motion::INSTANT } else { Motion::SMOOTH };
        let view = self.animate_id(id.with("offset"), state.offset, motion).clamp(0.0, max_offset);

        // Scrollbar thumb geometry (from last frame's content height).
        let vh = viewport.height();
        let bar_w = st.scrollbar_width;
        let show_bar = state.content_height > vh + 0.5;
        let thumb_h = if show_bar { (vh * vh / state.content_height).max(24.0).min(vh) } else { vh };
        let track = Rect::from_min_max(vec2(viewport.max.x - bar_w - 2.0, viewport.min.y), vec2(viewport.max.x - 2.0, viewport.max.y));
        let thumb_y = |offset: f32| {
            if max_offset > 0.0 {
                track.min.y + offset / max_offset * (vh - thumb_h)
            } else {
                track.min.y
            }
        };
        let thumb = Rect::from_min_size(vec2(track.min.x, thumb_y(view)), vec2(bar_w, thumb_h));
        let thumb_resp = self.response(thumb_id, thumb.expand(2.0), Sense::DRAG);
        let mut view = view;
        if thumb_resp.dragged && vh > thumb_h {
            // Thumb moves (vh - thumb_h) px over the full offset range.
            state.offset = (state.offset + thumb_resp.drag_delta.y * max_offset / (vh - thumb_h)).clamp(0.0, max_offset);
            view = self.animate_id(id.with("offset"), state.offset, Motion::INSTANT);
        }

        let content_w = viewport.width() - if show_bar { bar_w + 4.0 } else { 0.0 };
        let content_rect = Rect::from_min_size(viewport.min - vec2(0.0, view), vec2(content_w, f32::INFINITY));
        let clip = viewport.intersect(&self.clip);
        self.painter().push_clip(clip);
        let (r, height) = build(self, Content { id, rect: content_rect, clip });
        self.painter().pop_clip();
        state.content_height = height;
        // Following the bottom: keep it in view as the content grows (snapping there on the
        // first frame instead of scrolling down from the top).
        if follow_bottom && at_bottom {
            state.offset = (state.content_height - vh).max(0.0);
            if first {
                self.animate_id(id.with("offset"), state.offset, Motion::INSTANT);
            }
        }

        if show_bar {
            let thumb = Rect::from_min_size(vec2(track.min.x, thumb_y(view)), vec2(bar_w, thumb_h));
            self.register(thumb_id, thumb.expand(2.0), Sense::DRAG);
            let hot = self.anim_bool(thumb_id.with("hot"), thumb_resp.hovered || thumb_resp.dragged);
            let color = st.text_muted.with_alpha(0.25 + 0.35 * hot);
            self.painter().rect(thumb, bar_w * 0.5, color);
        }
        self.ctx.scroll.insert(id, state);
        r
    }
}

/// Lays out a scroll area's content top to bottom; returns how tall it came out.
fn content<R>(ui: &mut Ui, c: Content, f: impl FnOnce(&mut Ui) -> R) -> (R, f32) {
    let mut child = ui.sub(c.id, c.rect, Dir::Vertical);
    child.clip = c.clip;
    let r = f(&mut child);
    let height = child.used.map_or(0.0, |u| u.max.y - c.rect.min.y);
    (r, height)
}

#[cfg(test)]
mod tests {
    use crate::geom::{vec2, Rect};
    use crate::input::Event;
    use crate::ui::tests::{mv, Harness};
    use crate::ui::Ui;

    #[test]
    fn bottom_following_area_keeps_new_content_in_view_until_scrolled_up() {
        let mut h = Harness::new();
        let build = |ui: &mut Ui, rows: usize| {
            ui.child(Rect::from_xywh(0.0, 0.0, 300.0, 200.0), |ui| {
                ui.scroll_area_to_bottom("chat", |ui| {
                    for _ in 0..rows {
                        ui.allocate(vec2(100.0, 20.0));
                    }
                })
            });
        };
        let state = |h: &Harness| *h.ctx.scroll.values().next().expect("scroll state");
        let bottom = |h: &Harness| {
            let s = state(h);
            (s.content_height - 200.0).max(0.0)
        };
        h.frame(vec![], |ui| build(ui, 30));
        assert!(bottom(&h) > 0.0);
        assert_eq!(state(&h).offset, bottom(&h), "starts at the bottom");
        h.frame(vec![], |ui| build(ui, 35));
        assert_eq!(state(&h).offset, bottom(&h), "follows new content");
        // Scrolled up: new content doesn't pull the view down.
        h.frame(vec![mv(100.0, 100.0)], |ui| build(ui, 35));
        h.frame(vec![Event::Scroll(vec2(0.0, 120.0))], |ui| build(ui, 35));
        let up = state(&h).offset;
        assert!(up < bottom(&h));
        h.frame(vec![], |ui| build(ui, 40));
        assert_eq!(state(&h).offset, up);
    }

    #[test]
    fn only_the_rows_in_view_are_built() {
        let mut h = Harness::new();
        let mut built = Vec::new();
        let mut clicked = None;
        let frame = |h: &mut Harness, ev: Vec<Event>, built: &mut Vec<usize>, clicked: &mut Option<usize>| {
            built.clear();
            h.frame(ev, |ui| {
                ui.child(Rect::from_xywh(0.0, 0.0, 300.0, 200.0), |ui| {
                    ui.scroll_area_rows("log", 20.0, 100_000, |ui, i| {
                        built.push(i);
                        if ui.button("row").clicked {
                            *clicked = Some(i);
                        }
                    });
                });
            });
        };
        frame(&mut h, vec![], &mut built, &mut clicked);
        // 10 rows fill the 200 px viewport, plus one more below.
        assert_eq!(built, (0..11).collect::<Vec<_>>());
        let state = *h.ctx.scroll.values().next().unwrap();
        assert_eq!(state.content_height, 2_000_000.0, "scrolls the whole list");

        // Far down: only the rows around the view, at their places (a click lands on its row).
        frame(&mut h, vec![mv(50.0, 100.0)], &mut built, &mut clicked);
        frame(&mut h, vec![Event::Scroll(vec2(0.0, -1_000_000.0))], &mut built, &mut clicked);
        for _ in 0..120 {
            frame(&mut h, vec![], &mut built, &mut clicked);
        }
        assert_eq!(built, (49_999..50_011).collect::<Vec<_>>());
        // The buttons are 44 px wide (a 20 px label plus padding), at the rows' left.
        for ev in [mv(20.0, 45.0), crate::ui::tests::press(20.0, 45.0), crate::ui::tests::release(20.0, 45.0)] {
            frame(&mut h, vec![ev], &mut built, &mut clicked);
        }
        assert_eq!(clicked, Some(50_002), "y 45 is in the third row of the view");
    }

    #[test]
    fn rows_inside_a_scroll_area_build_only_what_shows() {
        let mut h = Harness::new();
        let mut built = 0;
        h.frame(vec![], |ui| {
            ui.child(Rect::from_xywh(0.0, 0.0, 300.0, 200.0), |ui| {
                // Inside another scroll area the viewport is unbounded; the clip still isn't.
                ui.scroll_area("outer", |ui| {
                    ui.scroll_area_rows("inner", 20.0, 100, |ui, _| {
                        built += 1;
                        ui.label("row");
                    })
                });
            });
        });
        assert_eq!(built, 11, "the 10 rows the outer view shows, plus one");
    }
}
