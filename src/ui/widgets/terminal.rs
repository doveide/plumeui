//! Terminal / log output that follows new lines.

use super::code_view::{scroll_view, visible_rows, wheel, LineSink, ScrollBar, TextLines};
use crate::geom::{vec2, Rect};
use crate::text::FontId;
use crate::ui::{Id, Response, Sense, Ui};

/// Left and right padding of the output.
const PAD_X: f32 = 14.0;
/// Space above the first and below the last line.
const PAD_Y: f32 = 8.0;

/// Result of [`TerminalView::show`].
#[derive(Clone, Copy, Debug)]
pub struct TerminalResponse {
    /// The whole view (hover, rect).
    pub response: Response,
    /// The view sticks to the bottom (false after the user scrolled up, e.g. to show a
    /// "jump to latest" button).
    pub following: bool,
}

/// Monospace output (a build log, a shell) from [`TextLines`]: colored spans per line,
/// stays at the bottom while lines arrive unless the user scrolled up, and follows again
/// once scrolled back down. Fills the rest of the available space; only the lines in view
/// are painted, long lines are clipped.
pub struct TerminalView<'l, L: TextLines + ?Sized> {
    lines: &'l L,
    id: Option<Id>,
    font_size: Option<f32>,
    row_height: Option<f32>,
}

impl<'l, L: TextLines + ?Sized> TerminalView<'l, L> {
    /// A view of `lines`, following the last one.
    pub fn new(lines: &'l L) -> Self {
        TerminalView { lines, id: None, font_size: None, row_height: None }
    }
    /// Explicit id (keeps the scroll position when surrounding widgets change).
    pub fn id(mut self, id: Id) -> Self {
        self.id = Some(id);
        self
    }
    /// Text size (default `Style::mono_size`).
    pub fn font_size(mut self, size: f32) -> Self {
        self.font_size = Some(size);
        self
    }
    /// Height of a line (default 1.6 × the text size, rounded).
    pub fn row_height(mut self, h: f32) -> Self {
        self.row_height = Some(h);
        self
    }

    /// Fills the available space with the output (scrolls with the wheel).
    pub fn show(self, ui: &mut Ui) -> TerminalResponse {
        let st = ui.style().clone();
        let id = self.id.unwrap_or_else(|| ui.next_auto_id());
        let rect = ui.available_rect();
        ui.allocate_rect(rect);
        let response = ui.interact(rect, id, Sense::SCROLL);

        let size = self.font_size.unwrap_or(st.mono_size);
        let row_h = self.row_height.unwrap_or((size * 1.6).round());
        let text_h = ui.fonts().line_height(FontId::MONO, size);
        let n = self.lines.line_count();
        let vh = rect.height();
        let content_h = n as f32 * row_h + 2.0 * PAD_Y;
        let max = (content_h - vh).max(0.0);

        // State: the target offset and, in `content_height`, last frame's max offset. The
        // view follows while it was at the bottom then (a resize doesn't unstick it).
        let sid = id.with("y");
        let mut s = ui.ctx.scroll.get(&sid).copied().unwrap_or_default();
        if s.offset >= s.content_height - 0.5 {
            s.offset = max;
        }
        s.offset = (s.offset - wheel(ui, id).y).clamp(0.0, max);

        let bw = st.scrollbar_width;
        let track = Rect::from_min_max(vec2(rect.max.x - bw - 2.0, rect.min.y), vec2(rect.max.x - 2.0, rect.max.y));
        let mut bar = ScrollBar::new(id.with("bar"), track, true, vh, content_h);
        let view = scroll_view(ui, id.with("view"), &mut bar, &mut s.offset, max);

        let clip = rect.intersect(&ui.clip_rect());
        let text_clip = Rect::from_min_max(vec2(rect.min.x + PAD_X, clip.min.y), vec2(rect.max.x - PAD_X, clip.max.y)).intersect(&clip);
        let top = rect.min.y + PAD_Y - view;
        ui.painter().push_clip(clip);
        ui.painter().push_clip(text_clip);
        for i in visible_rows(top, row_h, n, clip.min.y, clip.max.y) {
            let row_y = top + i as f32 * row_h;
            if let Some(tint) = self.lines.tint(i) {
                let row = Rect::from_min_size(vec2(rect.min.x, row_y), vec2(rect.width(), row_h));
                ui.painter().pop_clip();
                ui.painter().rect(row, 0.0, tint);
                ui.painter().push_clip(text_clip);
            }
            let pos = vec2(rect.min.x + PAD_X, row_y + (row_h - text_h) * 0.5);
            let mut sink = LineSink::new(ui, pos, size, st.text, (text_clip.min.x, text_clip.max.x));
            self.lines.spans(i, &mut sink);
        }
        ui.painter().pop_clip();
        if let Some(bar) = &bar {
            bar.paint(ui, view);
        }
        ui.painter().pop_clip();

        s.content_height = max;
        ui.ctx.scroll.insert(sid, s);
        TerminalResponse { response, following: s.offset >= max - 0.5 }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::anim::Pace;
    use crate::input::{Event, FrameOutput};
    use crate::ui::tests::{mv, text_runs, Harness};

    fn frame(h: &mut Harness, lines: &[String], events: Vec<Event>, following: &mut bool) -> FrameOutput {
        h.frame(events, |ui| {
            ui.child(Rect::from_xywh(0.0, 0.0, 400.0, 200.0), |ui| {
                *following = TerminalView::new(lines).show(ui).following;
            });
        })
    }

    fn shows(out: &FrameOutput, text: &str) -> bool {
        text_runs(out).iter().any(|(t, _)| t == text)
    }

    #[test]
    fn follows_new_lines_until_scrolled_up() {
        let mut h = Harness::new();
        h.ctx.style_mut().pace = Pace::Fast;
        let mut lines: Vec<String> = (0..100).map(|i| format!("line {i}")).collect();
        let mut following = false;

        let out = frame(&mut h, &lines, vec![], &mut following);
        assert!(following);
        assert!(shows(&out, "line 99") && !shows(&out, "line 0"));

        lines.push("line 100".into());
        let out = frame(&mut h, &lines, vec![mv(200.0, 100.0)], &mut following);
        assert!(shows(&out, "line 100"), "sticks to the bottom");

        // Scrolling up stops following: new lines arrive below the view.
        let out = frame(&mut h, &lines, vec![Event::Scroll(vec2(0.0, 200.0))], &mut following);
        assert!(!following);
        assert!(!shows(&out, "line 100"));
        lines.push("line 101".into());
        let out = frame(&mut h, &lines, vec![], &mut following);
        assert!(!following);
        assert!(!shows(&out, "line 101") && shows(&out, "line 85"));

        // Back at the bottom it follows again.
        frame(&mut h, &lines, vec![Event::Scroll(vec2(0.0, -10_000.0))], &mut following);
        assert!(following);
        lines.push("line 102".into());
        let out = frame(&mut h, &lines, vec![], &mut following);
        assert!(shows(&out, "line 102"));
    }
}
