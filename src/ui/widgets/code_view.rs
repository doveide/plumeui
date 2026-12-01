//! Read-only code display: line numbers, diff markers and tints, caller-colored text,
//! vertical and horizontal scrolling. Also the line plumbing shared with
//! [`TerminalView`](super::terminal::TerminalView): [`TextLines`], [`LineSink`],
//! [`StyledLine`] and the thin scrollbars.

use std::ops::Range;

use crate::anim::Motion;
use crate::geom::{vec2, Color, Rect, Vec2};
use crate::text::FontId;
use crate::ui::{Align, Id, Response, Sense, Ui};

/// Left padding of the line-number column.
pub(super) const NUMBER_LEFT: f32 = 19.0;
/// Space between the line numbers and the marker column.
pub(super) const NUMBER_RIGHT: f32 = 12.0;
/// Width of the column holding the diff marker bar.
pub(super) const MARKER_COLUMN: f32 = 14.0;
/// Width of the diff marker bar.
pub(super) const MARKER_WIDTH: f32 = 3.0;
/// Gap between the marker column and the code.
pub(super) const CODE_GAP: f32 = 4.0;
/// Empty space after the widest line when scrolled fully right.
pub(super) const CODE_RIGHT: f32 = 16.0;
/// Space above the first and below the last line.
pub(super) const PAD_Y: f32 = 6.0;

/// How a line differs from the version it is compared with: shown as a bar in the gutter;
/// added and deleted lines are also tinted.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum LineMark {
    /// Unchanged: no bar.
    #[default]
    None,
    /// Added: a green bar, tinted green.
    Added,
    /// Deleted: a bar and tint in the danger color.
    Deleted,
    /// Changed: a bar in the warning color, no tint.
    Modified,
}

/// Lines shown by [`CodeView`] and [`TerminalView`](super::terminal::TerminalView). Only the
/// lines in view are asked for, so the source can be a large file or a long log.
/// Implemented for slices of [`StyledLine`], `&str` and `String` (plain text); implement
/// it on your own storage (e.g. text plus token ranges) to avoid building lines per frame.
pub trait TextLines {
    /// How many lines there are.
    fn line_count(&self) -> usize;
    /// Emits the text of line `index` left to right into `out`.
    fn spans(&self, index: usize, out: &mut LineSink<'_, '_>);
    /// Gutter marker (and default tint) of line `index`.
    fn mark(&self, _index: usize) -> LineMark {
        LineMark::None
    }
    /// Background of line `index`, replacing the tint of its mark.
    fn tint(&self, _index: usize) -> Option<Color> {
        None
    }
}

/// Text of one line, as colored pieces or as text with colored byte ranges.
#[derive(Clone, Copy, Debug)]
pub enum Spans<'s> {
    /// The whole line in the view's text color.
    Plain(&'s str),
    /// Pieces painted one after another.
    Pieces(&'s [(&'s str, Color)]),
    /// The line's text with colored byte ranges (sorted, non-overlapping); text outside
    /// every range is in the view's text color.
    Ranges(&'s str, &'s [(Range<usize>, Color)]),
}

/// A ready-made line for [`TextLines`]: its spans plus an optional diff mark and tint.
#[derive(Clone, Copy, Debug)]
pub struct StyledLine<'s> {
    /// The line's text and colors.
    pub spans: Spans<'s>,
    /// Gutter mark (and default tint).
    pub mark: LineMark,
    /// Background, replacing the mark's tint.
    pub tint: Option<Color>,
}

impl<'s> StyledLine<'s> {
    /// A line of `text` in the view's text color.
    pub fn plain(text: &'s str) -> StyledLine<'s> {
        StyledLine { spans: Spans::Plain(text), mark: LineMark::None, tint: None }
    }
    /// A line of colored pieces painted one after another.
    pub fn pieces(pieces: &'s [(&'s str, Color)]) -> StyledLine<'s> {
        StyledLine { spans: Spans::Pieces(pieces), mark: LineMark::None, tint: None }
    }
    /// A line of `text` with colored byte ranges (sorted, non-overlapping).
    pub fn ranges(text: &'s str, ranges: &'s [(Range<usize>, Color)]) -> StyledLine<'s> {
        StyledLine { spans: Spans::Ranges(text, ranges), mark: LineMark::None, tint: None }
    }
    /// Gutter mark (and default tint). Default [`LineMark::None`].
    pub fn mark(mut self, mark: LineMark) -> Self {
        self.mark = mark;
        self
    }
    /// Background, replacing the mark's tint.
    pub fn tint(mut self, tint: Color) -> Self {
        self.tint = Some(tint);
        self
    }
}

impl TextLines for [StyledLine<'_>] {
    fn line_count(&self) -> usize {
        self.len()
    }
    fn spans(&self, index: usize, out: &mut LineSink<'_, '_>) {
        match self[index].spans {
            Spans::Plain(text) => out.text(text),
            Spans::Pieces(pieces) => {
                for &(text, color) in pieces {
                    out.span(text, color);
                }
            }
            Spans::Ranges(text, ranges) => out.ranges(text, ranges),
        }
    }
    fn mark(&self, index: usize) -> LineMark {
        self[index].mark
    }
    fn tint(&self, index: usize) -> Option<Color> {
        self[index].tint
    }
}

impl TextLines for Vec<StyledLine<'_>> {
    fn line_count(&self) -> usize {
        self.len()
    }
    fn spans(&self, index: usize, out: &mut LineSink<'_, '_>) {
        self.as_slice().spans(index, out)
    }
    fn mark(&self, index: usize) -> LineMark {
        self[index].mark
    }
    fn tint(&self, index: usize) -> Option<Color> {
        self[index].tint
    }
}

impl TextLines for [&str] {
    fn line_count(&self) -> usize {
        self.len()
    }
    fn spans(&self, index: usize, out: &mut LineSink<'_, '_>) {
        out.text(self[index]);
    }
}

impl TextLines for [String] {
    fn line_count(&self) -> usize {
        self.len()
    }
    fn spans(&self, index: usize, out: &mut LineSink<'_, '_>) {
        out.text(&self[index]);
    }
}

impl TextLines for Vec<String> {
    fn line_count(&self) -> usize {
        self.len()
    }
    fn spans(&self, index: usize, out: &mut LineSink<'_, '_>) {
        out.text(&self[index]);
    }
}

/// Receives the text of one line, left to right (see [`TextLines::spans`]): paints what is
/// in view and measures the rest (the widest line sets the horizontal scroll range).
pub struct LineSink<'u, 'a> {
    ui: &'u mut Ui<'a>,
    x: f32,
    y: f32,
    size: f32,
    color: Color,
    /// Horizontal extent that gets painted.
    visible: (f32, f32),
}

impl<'u, 'a> LineSink<'u, 'a> {
    /// A sink painting mono text at `size` with its top-left at `pos`.
    pub(super) fn new(ui: &'u mut Ui<'a>, pos: Vec2, size: f32, color: Color, visible: (f32, f32)) -> Self {
        LineSink { ui, x: pos.x, y: pos.y, size, color, visible }
    }

    /// X where the next span starts.
    pub(super) fn x(&self) -> f32 {
        self.x
    }

    /// Appends `text` in `color`.
    pub fn span(&mut self, text: &str, color: Color) {
        if text.is_empty() {
            return;
        }
        let w = self.ui.fonts().measure(text, FontId::MONO, self.size).x;
        // Whitespace (indentation) and pieces out of view cost no draw command.
        if self.x < self.visible.1 && self.x + w > self.visible.0 && !text.trim().is_empty() {
            self.ui.painter().text(vec2(self.x, self.y), text, FontId::MONO, self.size, color);
        }
        self.x += w;
    }

    /// Appends `text` in the view's text color.
    pub fn text(&mut self, text: &str) {
        self.span(text, self.color);
    }

    /// Appends `text` with colored byte ranges (sorted, non-overlapping); text outside
    /// every range is in the view's text color. Ranges off char boundaries are skipped.
    pub fn ranges(&mut self, text: &str, ranges: &[(Range<usize>, Color)]) {
        let mut pos = 0;
        for (range, color) in ranges {
            let start = range.start.clamp(pos, text.len());
            let end = range.end.clamp(start, text.len());
            let (Some(gap), Some(colored)) = (text.get(pos..start), text.get(start..end)) else { continue };
            self.text(gap);
            self.span(colored, *color);
            pos = end;
        }
        if let Some(rest) = text.get(pos..) {
            self.text(rest);
        }
    }
}

/// Thin scrollbar along one axis of a scrolling view: thumb geometry, dragging, painting.
pub(super) struct ScrollBar {
    id: Id,
    track: Rect,
    vertical: bool,
    thumb: f32,
    max_offset: f32,
    hot: bool,
}

impl ScrollBar {
    /// A bar in `track`, or `None` when `content` fits in `viewport` (lengths along the axis).
    pub(super) fn new(id: Id, track: Rect, vertical: bool, viewport: f32, content: f32) -> Option<ScrollBar> {
        if content <= viewport + 0.5 {
            return None;
        }
        let len = if vertical { track.height() } else { track.width() };
        let thumb = (len * viewport / content).max(24.0).min(len);
        Some(ScrollBar { id, track, vertical, thumb, max_offset: content - viewport, hot: false })
    }

    fn len(&self) -> f32 {
        if self.vertical {
            self.track.height()
        } else {
            self.track.width()
        }
    }

    fn thumb_rect(&self, view: f32) -> Rect {
        let t = if self.max_offset > 0.0 { (view / self.max_offset).clamp(0.0, 1.0) } else { 0.0 };
        let start = t * (self.len() - self.thumb);
        let tr = self.track;
        if self.vertical {
            Rect::from_min_size(vec2(tr.min.x, tr.min.y + start), vec2(tr.width(), self.thumb))
        } else {
            Rect::from_min_size(vec2(tr.min.x + start, tr.min.y), vec2(self.thumb, tr.height()))
        }
    }

    /// True while the thumb is being dragged (the view should follow instantly).
    pub(super) fn dragging(&self, ui: &Ui) -> bool {
        ui.is_active(self.id)
    }

    /// Registers the thumb at `view`; returns the new target offset while it is dragged.
    pub(super) fn drag(&mut self, ui: &mut Ui, view: f32, offset: f32) -> Option<f32> {
        let r = ui.interact(self.thumb_rect(view).expand(2.0), self.id, Sense::DRAG);
        self.hot = r.hovered || r.dragged;
        let room = self.len() - self.thumb;
        if !r.dragged || room <= 0.0 {
            return None;
        }
        let d = if self.vertical { r.drag_delta.y } else { r.drag_delta.x };
        Some((offset + d * self.max_offset / room).clamp(0.0, self.max_offset))
    }

    pub(super) fn paint(&self, ui: &mut Ui, view: f32) {
        let hot = ui.anim_bool(self.id.with("hot"), self.hot);
        let color = ui.style().text_muted.with_alpha(0.25 + 0.35 * hot);
        let r = self.thumb_rect(view);
        let radius = r.width().min(r.height()) * 0.5;
        ui.painter().rect(r, radius, color);
    }
}

/// Wheel movement aimed at the view `id` this frame (shift turns vertical wheels horizontal).
pub(super) fn wheel(ui: &Ui, id: Id) -> Vec2 {
    if ui.ctx.scroll_target != Some(id) {
        return Vec2::ZERO;
    }
    let d = ui.ctx.input.scroll;
    if ui.ctx.input.modifiers.shift && d.x == 0.0 {
        vec2(d.y, 0.0)
    } else {
        d
    }
}

/// Indices of the rows of height `row_h` (the first starting at `top`) that intersect `y0..y1`.
pub(super) fn visible_rows(top: f32, row_h: f32, n: usize, y0: f32, y1: f32) -> Range<usize> {
    if n == 0 || row_h <= 0.0 || y1 <= y0 {
        return 0..0;
    }
    let first = ((y0 - top) / row_h).floor().max(0.0) as usize;
    let last = (((y1 - top) / row_h).ceil().max(0.0) as usize).min(n);
    first.min(last)..last
}

/// `n` in decimal, formatted into `buf` without allocating.
pub(super) fn fmt_number(mut n: usize, buf: &mut [u8; 20]) -> &str {
    let mut i = buf.len();
    loop {
        i -= 1;
        buf[i] = b'0' + (n % 10) as u8;
        n /= 10;
        if n == 0 {
            break;
        }
    }
    std::str::from_utf8(&buf[i..]).unwrap_or("")
}

/// Read-only code display (an editor pane, a diff): mono text from [`TextLines`],
/// right-aligned line numbers, a marker bar per changed line, added/deleted tints, an
/// optional current-line highlight, and wheel/scrollbar scrolling on both axes. Fills the
/// rest of the available space (give it a bounded rect, e.g. with [`Ui::child`]); only the
/// lines in view are painted.
///
/// ```
/// # use plumeui::ui::{CodeView, LineMark, StyledLine, Ui};
/// # use plumeui::Color;
/// fn pane(ui: &mut Ui) {
///     let kw = Color::hex(0xa9b6cc);
///     let line = [("let ", kw), ("debounce = 1;", Color::hex(0xf2f2f2))];
///     let lines = [StyledLine::plain("impl Watcher {"), StyledLine::pieces(&line).mark(LineMark::Added)];
///     CodeView::new(&lines[..]).first_line_number(36).show(ui);
/// }
/// # let _ = pane;
/// ```
pub struct CodeView<'l, L: TextLines + ?Sized> {
    lines: &'l L,
    id: Option<Id>,
    first_line_number: usize,
    line_numbers: bool,
    current_line: Option<usize>,
    font_size: Option<f32>,
    row_height: Option<f32>,
    /// A column before the numbers this wide, and what it says beside each line (by index;
    /// an empty text says nothing).
    notes: Option<(f32, &'l [(String, Color)])>,
}

impl<'l, L: TextLines + ?Sized> CodeView<'l, L> {
    /// A view of `lines`, numbered from 1.
    pub fn new(lines: &'l L) -> Self {
        CodeView { lines, id: None, first_line_number: 1, line_numbers: true, current_line: None, font_size: None, row_height: None, notes: None }
    }
    /// Explicit id (keeps the scroll position when surrounding widgets change).
    pub fn id(mut self, id: Id) -> Self {
        self.id = Some(id);
        self
    }
    /// Number shown for the first line (default 1), e.g. when showing an excerpt.
    pub fn first_line_number(mut self, n: usize) -> Self {
        self.first_line_number = n;
        self
    }
    /// Shows the line-number column (default true).
    pub fn line_numbers(mut self, show: bool) -> Self {
        self.line_numbers = show;
        self
    }
    /// Highlights the line at `index` (0-based into the lines).
    pub fn current_line(mut self, index: usize) -> Self {
        self.current_line = Some(index);
        self
    }
    /// Text size (default `Style::mono_size`).
    pub fn font_size(mut self, size: f32) -> Self {
        self.font_size = Some(size);
        self
    }
    /// Height of a line (default 1.75 × the text size, rounded).
    pub fn row_height(mut self, h: f32) -> Self {
        self.row_height = Some(h);
        self
    }
    /// A column `width` wide before the line numbers, saying `notes[i]` beside line `i` in
    /// its color (who changed it and when, say), cut short to fit.
    pub fn notes(mut self, width: f32, notes: &'l [(String, Color)]) -> Self {
        self.notes = Some((width, notes));
        self
    }

    /// Fills the available space with the view (scrolls with the wheel).
    pub fn show(self, ui: &mut Ui) -> Response {
        self.show_rows(ui).response
    }

    /// [`show`](Self::show), and where the lines went: the one under the pointer, and the row
    /// of any line, to lay things over the code that scroll with it (a hunk's buttons, an
    /// inline prompt).
    pub fn show_rows(self, ui: &mut Ui) -> CodeViewResponse {
        let st = ui.style().clone();
        let id = self.id.unwrap_or_else(|| ui.next_auto_id());
        let rect = ui.available_rect();
        ui.allocate_rect(rect);
        let resp = ui.interact(rect, id, Sense::SCROLL);

        let size = self.font_size.unwrap_or(st.mono_size);
        let row_h = self.row_height.unwrap_or((size * 1.75).round());
        let text_h = ui.fonts().line_height(FontId::MONO, size);
        let n = self.lines.line_count();

        // Columns: notes | numbers | marker | code.
        let note_w = self.notes.map_or(0.0, |(w, _)| w);
        let num_w = if self.line_numbers {
            let last = self.first_line_number + n.saturating_sub(1);
            let digits = last.checked_ilog10().map_or(1, |d| d as usize + 1).max(2);
            NUMBER_LEFT + digits as f32 * ui.text_width("0", FontId::MONO, size) + NUMBER_RIGHT
        } else {
            0.0
        };
        let marker_x = rect.min.x + note_w + num_w;
        let code_x = marker_x + MARKER_COLUMN + CODE_GAP;
        let code_w = (rect.max.x - code_x).max(0.0);
        let vh = rect.height();

        // Scroll state: y = (target offset, content height), x = (target offset, widest line).
        let (yid, xid) = (id.with("y"), id.with("x"));
        let mut sy = ui.ctx.scroll.get(&yid).copied().unwrap_or_default();
        let mut sx = ui.ctx.scroll.get(&xid).copied().unwrap_or_default();
        let content_h = n as f32 * row_h + 2.0 * PAD_Y;
        if (sy.content_height - content_h).abs() > 0.5 {
            // Different text: measure the widest line afresh.
            sx.content_height = 0.0;
        }
        sy.content_height = content_h;
        let content_w = if sx.content_height > 0.0 { sx.content_height + CODE_RIGHT } else { 0.0 };
        let d = wheel(ui, id);
        let max_y = (content_h - vh).max(0.0);
        let max_x = (content_w - code_w).max(0.0);
        sy.offset = (sy.offset - d.y).clamp(0.0, max_y);
        sx.offset = (sx.offset - d.x).clamp(0.0, max_x);

        // Scrollbars over the content's right and bottom edges.
        let bw = st.scrollbar_width;
        let vtrack = Rect::from_min_max(vec2(rect.max.x - bw - 2.0, rect.min.y), vec2(rect.max.x - 2.0, rect.max.y));
        let mut vbar = ScrollBar::new(id.with("vbar"), vtrack, true, vh, content_h);
        let hright = if vbar.is_some() { vtrack.min.x - 2.0 } else { rect.max.x };
        let htrack = Rect::from_min_max(vec2(code_x, rect.max.y - bw - 2.0), vec2(hright, rect.max.y - 2.0));
        let mut hbar = ScrollBar::new(id.with("hbar"), htrack, false, code_w, content_w);

        // The view follows the target offsets smoothly (instantly while a thumb is dragged).
        let view_y = scroll_view(ui, id.with("view_y"), &mut vbar, &mut sy.offset, max_y);
        let view_x = scroll_view(ui, id.with("view_x"), &mut hbar, &mut sx.offset, max_x);

        let clip = rect.intersect(&ui.clip_rect());
        let top = rect.min.y + PAD_Y - view_y;
        let rows = visible_rows(top, row_h, n, clip.min.y, clip.max.y);
        let row_rect = |i: usize| Rect::from_min_size(vec2(rect.min.x, top + i as f32 * row_h), vec2(rect.width(), row_h));
        // Tints precomposited over the panel (blending happens in linear light).
        let added = st.panel.lerp(st.green, 0.08);
        let deleted = st.panel.lerp(st.danger, 0.08);
        let current = st.panel.lerp(st.text, 0.05);

        ui.painter().push_clip(clip);
        let mut buf = [0u8; 20];
        for i in rows.clone() {
            let row = row_rect(i);
            let mark = self.lines.mark(i);
            let is_current = self.current_line == Some(i);
            if is_current {
                ui.painter().rect(row, 0.0, current);
            }
            let tint = self.lines.tint(i).or(match mark {
                LineMark::Added => Some(added),
                LineMark::Deleted => Some(deleted),
                _ => None,
            });
            if let Some(tint) = tint {
                ui.painter().rect(row, 0.0, tint);
            }
            if let Some((width, notes)) = self.notes {
                if let Some((text, color)) = notes.get(i).filter(|(t, _)| !t.is_empty()) {
                    let r = Rect::from_min_max(vec2(row.min.x + NUMBER_LEFT, row.min.y), vec2(row.min.x + width - NUMBER_RIGHT, row.max.y));
                    ui.paint_text_truncated(r, Align::Left, text, FontId::UI, size - 1.0, *color);
                }
            }
            if self.line_numbers {
                let nr = Rect::from_min_max(row.min, vec2(marker_x - NUMBER_RIGHT, row.max.y));
                let color = if is_current { st.text_muted } else { st.text_faint };
                let num = fmt_number(self.first_line_number + i, &mut buf);
                ui.paint_text(nr, Align::Right, num, FontId::MONO, size, color);
            }
            let bar = match mark {
                LineMark::None => None,
                LineMark::Added => Some(st.green),
                LineMark::Deleted => Some(st.danger),
                LineMark::Modified => Some(st.warning),
            };
            if let Some(color) = bar {
                let r = Rect::from_min_size(vec2(marker_x, row.min.y + 2.0), vec2(MARKER_WIDTH, row_h - 4.0));
                ui.painter().rect(r, MARKER_WIDTH * 0.5, color);
            }
        }

        // Code, clipped to its column so it scrolls under nothing.
        let code_clip = Rect::from_min_max(vec2(code_x, clip.min.y), clip.max).intersect(&clip);
        ui.painter().push_clip(code_clip);
        let mut widest = sx.content_height;
        let x0 = code_x - view_x;
        for i in rows {
            let pos = vec2(x0, row_rect(i).min.y + (row_h - text_h) * 0.5);
            let mut sink = LineSink::new(ui, pos, size, st.text, (code_clip.min.x, code_clip.max.x));
            self.lines.spans(i, &mut sink);
            widest = widest.max(sink.x() - x0);
        }
        ui.painter().pop_clip();

        if let Some(bar) = &vbar {
            bar.paint(ui, view_y);
        }
        if let Some(bar) = &hbar {
            bar.paint(ui, view_x);
        }
        ui.painter().pop_clip();

        sx.content_height = widest;
        ui.ctx.scroll.insert(yid, sy);
        ui.ctx.scroll.insert(xid, sx);
        // The line under the pointer, in the code (not over a scrollbar).
        let hovered = resp
            .hovered
            .then_some(ui.ctx.input.pointer)
            .flatten()
            .filter(|p| clip.contains(*p) && p.x < rect.max.x - bw - 4.0 && p.y < rect.max.y - bw - 4.0)
            .and_then(|p| {
                let i = ((p.y - top) / row_h).floor();
                (i >= 0.0 && (i as usize) < n).then(|| (i as usize, row_rect(i as usize)))
            });
        CodeViewResponse { response: resp, hovered, clip, top, row_height: row_h, x: rect.min.x, width: rect.width() }
    }
}

/// What [`CodeView::show_rows`] did: its response, and where its lines are this frame.
#[derive(Clone, Copy, Debug)]
pub struct CodeViewResponse {
    /// The view's own response (hover, scrolling).
    pub response: Response,
    /// The line under the pointer, with its row.
    pub hovered: Option<(usize, Rect)>,
    /// The part of the view on screen: rows outside it are scrolled out of sight.
    pub clip: Rect,
    top: f32,
    row_height: f32,
    x: f32,
    width: f32,
}

impl CodeViewResponse {
    /// The row of line `index` (0-based) across the view, where it is this frame, scrolled
    /// out of [`clip`](Self::clip) or not.
    pub fn line_rect(&self, index: usize) -> Rect {
        Rect::from_min_size(vec2(self.x, self.top + index as f32 * self.row_height), vec2(self.width, self.row_height))
    }
}

/// This frame's view offset following `offset` (smooth, instant while the thumb of `bar`
/// is dragged; a thumb drag moves `offset`).
pub(super) fn scroll_view(ui: &mut Ui, view_id: Id, bar: &mut Option<ScrollBar>, offset: &mut f32, max: f32) -> f32 {
    let dragging = bar.as_ref().is_some_and(|b| b.dragging(ui));
    let motion = if dragging { Motion::INSTANT } else { Motion::SMOOTH };
    let view = ui.animate_id(view_id, *offset, motion).clamp(0.0, max);
    match bar.as_mut().and_then(|b| b.drag(ui, view, *offset)) {
        Some(o) => {
            *offset = o;
            ui.animate_id(view_id, o, Motion::INSTANT)
        }
        None => view,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::anim::Pace;
    use crate::input::Event;
    use crate::ui::tests::{mv, text_runs, Harness};

    fn numbers(runs: &[(String, f32)]) -> Vec<usize> {
        runs.iter().filter_map(|(t, _)| t.parse().ok()).collect()
    }

    #[test]
    fn paints_only_the_visible_lines_of_a_large_file() {
        let mut h = Harness::new();
        h.ctx.style_mut().pace = Pace::Fast;
        let lines: Vec<String> = (0..10_000).map(|i| format!("let x{i} = {i};")).collect();
        let build = |ui: &mut Ui| {
            ui.child(Rect::from_xywh(0.0, 0.0, 600.0, 400.0), |ui| {
                CodeView::new(&lines).show(ui);
            });
        };
        let out = h.frame(vec![], build);
        let runs = text_runs(&out);
        // ~19 rows of 22px in 400px: a number and a code run each.
        assert!(runs.len() < 60, "painted {} text runs", runs.len());
        assert_eq!(numbers(&runs).first(), Some(&1));
        assert!(runs.iter().any(|(t, _)| t == "let x0 = 0;"));

        // Scrolled to the end: still only a window of lines, now the last ones.
        h.frame(vec![mv(300.0, 200.0)], build);
        let out = h.frame(vec![Event::Scroll(vec2(0.0, -1.0e7))], build);
        let runs = text_runs(&out);
        assert!(runs.len() < 60, "painted {} text runs", runs.len());
        let nums = numbers(&runs);
        assert!(nums.contains(&10_000) && nums.iter().all(|&n| n > 9_950), "{nums:?}");
    }

    #[test]
    fn line_numbers_start_at_the_configured_first_line() {
        let mut h = Harness::new();
        let lines = [StyledLine::plain("impl GutterWatcher {"), StyledLine::plain("}").mark(LineMark::Added)];
        let out = h.frame(vec![], |ui| {
            ui.child(Rect::from_xywh(0.0, 0.0, 600.0, 400.0), |ui| {
                CodeView::new(&lines[..]).first_line_number(36).show(ui);
            });
        });
        assert_eq!(numbers(&text_runs(&out)), vec![36, 37]);
    }

    #[test]
    fn colored_ranges_split_the_line() {
        let mut h = Harness::new();
        let kw = Color::hex(0xa9b6cc);
        let ranges = [(0..3, kw), (4..9, kw)];
        let lines = [StyledLine::ranges("pub async fn", &ranges)];
        let out = h.frame(vec![], |ui| {
            ui.child(Rect::from_xywh(0.0, 0.0, 600.0, 400.0), |ui| {
                CodeView::new(&lines[..]).line_numbers(false).show(ui);
            });
        });
        let runs: Vec<String> = text_runs(&out).into_iter().map(|r| r.0).collect();
        assert_eq!(runs, ["pub", "async", " fn"]);
    }
}
