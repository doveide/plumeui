//! Multi-line text editing: [`TextArea`], e.g. a chat composer that grows with its text.

use super::text_edit::{
    byte_at, caret_at_x, compose_at, edit_state, end_edit, end_typing, insert, paint_caret, paint_field_box, paint_line, pointer_focus,
    shared_key,
    typing_runs, EditState, LineText, TEXT_PAD,
};
use crate::geom::{vec2, Rect};
use crate::input::{Event, Key};
use crate::text::FontId;
use crate::ui::{Align, Id, Response, Sense, TextMeasure, Ui};

/// Vertical padding inside a framed text area.
const PAD_Y: f32 = 6.0;

/// One visual line of wrapped text, without its line break.
#[derive(Clone, Copy, Debug, Default)]
struct Line {
    /// Byte range in the text.
    start: usize,
    end: usize,
    /// Char indices of `start` and `end`.
    cstart: usize,
    cend: usize,
}

/// A text area's wrapped lines, kept until its text, wrap width or font changes, and its
/// scroll offset. Lives in the context's text-field memory between frames.
#[derive(Debug, Default)]
pub(super) struct Layout {
    id: Id,
    /// Frame it was last shown in (layouts of areas no longer shown are dropped).
    frame: u64,
    /// The text the lines were wrapped from.
    text: String,
    width: f32,
    font: FontId,
    size: f32,
    lines: Vec<Line>,
    /// Target scroll offset in px from the top (the view glides toward it).
    scroll: f32,
}

impl Layout {
    /// Re-wraps when the text, wrap width or font changed since the last call.
    fn update(&mut self, fonts: &mut dyn TextMeasure, text: &str, font: FontId, size: f32, width: f32) {
        if !self.lines.is_empty() && self.width == width && self.font == font && self.size == size && self.text == text {
            return;
        }
        self.text.clear();
        self.text.push_str(text);
        (self.width, self.font, self.size) = (width, font, size);
        wrap(fonts, text, font, size, width, &mut self.lines);
    }

    /// Index of the visual line showing char `c` (see [`EditState::upstream`]).
    fn line_of(&self, c: usize, upstream: bool) -> usize {
        let i = self.lines.partition_point(|l| l.cstart <= c).saturating_sub(1);
        if upstream && i > 0 && self.lines[i].cstart == c && self.lines[i - 1].cend == c {
            i - 1
        } else {
            i
        }
    }

    /// Line `i` continues on the next one without a line break (a soft wrap).
    fn soft(&self, i: usize) -> bool {
        self.lines.get(i + 1).is_some_and(|n| n.cstart == self.lines[i].cend)
    }

    /// X of char `c` on line `i`, from the line's start.
    fn x_of(&self, fonts: &mut dyn TextMeasure, i: usize, c: usize) -> f32 {
        let l = self.lines[i];
        let s = &self.text[l.start..l.end];
        fonts.measure(&s[..byte_at(s, c.saturating_sub(l.cstart))], self.font, self.size).x
    }

    /// Char on line `i` nearest to `x` (px from the line's start).
    fn caret_in_line(&self, fonts: &mut dyn TextMeasure, i: usize, x: f32) -> usize {
        let l = self.lines[i];
        l.cstart + caret_at_x(fonts, &self.text[l.start..l.end], self.font, self.size, x)
    }

    /// Puts the caret at char `c` on line `i`; at the end of a soft-wrapped line it stays
    /// on that line rather than jumping to the start of the next.
    fn place(&self, st: &mut EditState, i: usize, c: usize, extend: bool) {
        st.move_to(c, extend);
        st.upstream = c == self.lines[i].cend && self.soft(i);
    }

    /// Home/End within the caret's visual line; Up/Down to the neighbouring line, keeping
    /// the caret's x across lines of different lengths.
    fn navigate(&self, fonts: &mut dyn TextMeasure, st: &mut EditState, key: Key, extend: bool) {
        let i = self.line_of(st.caret, st.upstream);
        let line = self.lines[i];
        match key {
            Key::Home => {
                st.move_to(line.cstart, extend);
                st.upstream = false;
                st.pref_x = None;
            }
            Key::End => {
                self.place(st, i, line.cend, extend);
                st.pref_x = None;
            }
            _ => {
                let x = st.pref_x.unwrap_or_else(|| self.x_of(fonts, i, st.caret));
                let target = if key == Key::Up { i.checked_sub(1) } else { Some(i + 1).filter(|&j| j < self.lines.len()) };
                match target {
                    Some(j) => {
                        let c = self.caret_in_line(fonts, j, x);
                        self.place(st, j, c, extend);
                    }
                    // Past the first or last line: to the start or end of the text.
                    None => {
                        let end = if key == Key::Up { 0 } else { self.lines[self.lines.len() - 1].cend };
                        st.move_to(end, extend);
                        st.upstream = false;
                    }
                }
                st.pref_x = Some(x);
            }
        }
    }
}

/// Greedy word wrap of `text` to `width` into `lines`: lines break after spaces (which
/// hang past the edge), inside a word only when it alone is wider than a line, and at
/// every '\n'. There is always at least one line.
fn wrap(fonts: &mut dyn TextMeasure, text: &str, font: FontId, size: f32, width: f32, lines: &mut Vec<Line>) {
    lines.clear();
    let (mut start, mut cstart) = (0, 0);
    loop {
        let end = text[start..].find('\n').map_or(text.len(), |i| start + i);
        let cend = wrap_paragraph(fonts, text, (start, end), cstart, font, size, width, lines);
        if end == text.len() {
            break;
        }
        (start, cstart) = (end + 1, cend + 1);
    }
}

/// Wraps the paragraph `text[range]` (no '\n' inside), which starts at char `cstart`.
/// Returns the char index of its end.
#[allow(clippy::too_many_arguments)]
fn wrap_paragraph(
    fonts: &mut dyn TextMeasure,
    text: &str,
    (start, end): (usize, usize),
    cstart: usize,
    font: FontId,
    size: f32,
    width: f32,
    lines: &mut Vec<Line>,
) -> usize {
    // Line start, and the next word (with its trailing spaces) to place.
    let (mut ls, mut lc) = (start, cstart);
    let (mut i, mut ci) = (start, cstart);
    let mut x = 0.0;
    while i < end {
        let rest = &text[i..end];
        let word_len = rest.find(' ').unwrap_or(rest.len());
        let word = &rest[..word_len];
        let ww = fonts.measure(word, font, size).x;
        if word.is_empty() || x + ww <= width {
            let spaces = &rest[word_len..];
            let spaces = &spaces[..spaces.len() - spaces.trim_start_matches(' ').len()];
            x += ww + fonts.measure(spaces, font, size).x;
            ci += word.chars().count() + spaces.len();
            i += word_len + spaces.len();
            continue;
        }
        if i == ls {
            // A word wider than the line on its own: break it where it stops fitting.
            let k = fit_chars(fonts, word, font, size, width);
            i += byte_at(word, k);
            ci += k;
        }
        lines.push(Line { start: ls, end: i, cstart: lc, cend: ci });
        (ls, lc, x) = (i, ci, 0.0);
    }
    lines.push(Line { start: ls, end, cstart: lc, cend: ci });
    ci
}

/// Number of leading chars of `word` that fit `width` (at least one).
fn fit_chars(fonts: &mut dyn TextMeasure, word: &str, font: FontId, size: f32, width: f32) -> usize {
    let (mut lo, mut hi) = (1, word.chars().count());
    while lo < hi {
        let mid = (lo + hi).div_ceil(2);
        if fonts.measure(&word[..byte_at(word, mid)], font, size).x <= width {
            lo = mid;
        } else {
            hi = mid - 1;
        }
    }
    lo
}

/// Char range of the word (or run of spaces, or of punctuation) at char `c`, within its line.
fn word_at(text: &str, c: usize) -> (usize, usize) {
    let class = |ch: char| if ch.is_alphanumeric() || ch == '_' { 1 } else if ch.is_whitespace() { 0 } else { 2 };
    let char_at = |i: usize| text[byte_at(text, i)..].chars().next();
    // The char after the caret, or before it at the end of a line.
    let probe = match char_at(c) {
        Some(ch) if ch != '\n' => c,
        _ if c > 0 && char_at(c - 1).is_some_and(|ch| ch != '\n') => c - 1,
        _ => return (c, c),
    };
    let at = byte_at(text, probe);
    let kind = text[at..].chars().next().map_or(0, class);
    let same = |ch: &char| *ch != '\n' && class(*ch) == kind;
    let a = probe - text[..at].chars().rev().take_while(same).count();
    let b = probe + text[at..].chars().take_while(same).count();
    (a, b)
}

/// The cached layout of text area `id` (or a fresh one), taken out of the context until
/// [`put_layout`]. Layouts of areas not shown last frame are dropped.
fn take_layout(ui: &mut Ui, id: Id) -> Layout {
    let frame = ui.ctx.frame;
    let layouts = &mut ui.ctx.typing.layouts;
    layouts.retain(|l| l.frame + 1 >= frame);
    match layouts.iter().position(|l| l.id == id) {
        Some(i) => layouts.swap_remove(i),
        None => Layout { id, ..Layout::default() },
    }
}

fn put_layout(ui: &mut Ui, mut layout: Layout) {
    layout.frame = ui.ctx.frame;
    ui.ctx.typing.layouts.push(layout);
}

/// Multi-line text field that word-wraps to its width and grows with its text from
/// `min_lines` to `max_lines`, then scrolls (keeping the caret in view).
///
/// By default Enter submits ([`Response::submitted`]; Ctrl+Enter too, so apps can tell
/// the two apart with [`Ui::modifiers`]) and Shift+Enter starts a new line; see
/// [`TextArea::submit_on_enter`]. Submitting keeps the focus, ready for the next message.
///
/// ```ignore
/// let r = TextArea::new(&mut self.draft).hint("Ask anything").frameless().max_lines(8).show(ui);
/// if r.submitted { send(std::mem::take(&mut self.draft)); }
/// ```
pub struct TextArea<'t> {
    text: &'t mut String,
    hint: &'t str,
    width: Option<f32>,
    font: FontId,
    size: Option<f32>,
    id: Option<Id>,
    min_lines: usize,
    max_lines: usize,
    submit_on_enter: bool,
    frameless: bool,
}

impl<'t> TextArea<'t> {
    /// An area editing `text`: 1 to 8 lines, Enter submits.
    pub fn new(text: &'t mut String) -> TextArea<'t> {
        TextArea {
            text,
            hint: "",
            width: None,
            font: FontId::UI,
            size: None,
            id: None,
            min_lines: 1,
            max_lines: 8,
            submit_on_enter: true,
            frameless: false,
        }
    }
    /// Placeholder shown while empty.
    pub fn hint(mut self, hint: &'t str) -> Self {
        self.hint = hint;
        self
    }
    /// Fixed width (default: the available width).
    pub fn width(mut self, w: f32) -> Self {
        self.width = Some(w);
        self
    }
    /// Font of the text (default [`FontId::UI`]).
    pub fn font(mut self, font: FontId) -> Self {
        self.font = font;
        self
    }
    /// Text size (default: the style's size for the font).
    pub fn size(mut self, size: f32) -> Self {
        self.size = Some(size);
        self
    }
    /// Explicit id (keeps focus stable when surrounding widgets change).
    pub fn id(mut self, id: Id) -> Self {
        self.id = Some(id);
        self
    }
    /// Height in lines while the text is shorter (default 1).
    pub fn min_lines(mut self, n: usize) -> Self {
        self.min_lines = n;
        self
    }
    /// Most lines shown before the text scrolls (default 8).
    pub fn max_lines(mut self, n: usize) -> Self {
        self.max_lines = n;
        self
    }
    /// `true` (default): Enter submits, Shift+Enter inserts a line break. `false`: Enter
    /// inserts a line break, Ctrl+Enter submits.
    pub fn submit_on_enter(mut self, on: bool) -> Self {
        self.submit_on_enter = on;
        self
    }
    /// No box or border and no padding: for areas inside a surface that frames them
    /// (a chat composer).
    pub fn frameless(mut self) -> Self {
        self.frameless = true;
        self
    }

    /// Lays out and paints the area and handles this frame's input (`changed`, `submitted`).
    pub fn show(self, ui: &mut Ui) -> Response {
        let TextArea { text, hint, font, .. } = self;
        let style = ui.style();
        let size = self.size.unwrap_or(if font == FontId::MONO { style.mono_size } else { style.font_size });
        let (bar_w, motion, text_color, muted, selection) =
            (style.scrollbar_width, style.motion_caret, style.text, style.text_muted, style.selection);
        let (pad_x, pad_y) = if self.frameless { (0.0, 0.0) } else { (TEXT_PAD, PAD_Y) };
        let w = self.width.unwrap_or_else(|| ui.available_width());
        let id = self.id.unwrap_or_else(|| ui.next_auto_id());
        let lh = ui.fonts.line_height(font, size);
        let wrap_w = (w - 2.0 * pad_x).max(1.0);

        let mut lay = take_layout(ui, id);
        let (mut st, mut focused) = edit_state(ui, id, text.chars().count());
        let mut changed = false;
        let mut submitted = false;
        // The caret moved or the text changed: scroll it into view.
        let mut moved = false;

        // Keyboard first, so this frame's size already fits the edited text.
        if focused {
            let m = ui.modifiers();
            let events = std::mem::take(&mut ui.ctx.input.events);
            for e in &events {
                match e {
                    Event::Text(s) => {
                        insert(text, &mut st, s, &mut ui.ctx.typing);
                        changed = true;
                    }
                    Event::Paste(s) => {
                        // Keep the line breaks, normalized to '\n'.
                        if s.contains('\r') {
                            insert(text, &mut st, &s.replace("\r\n", "\n").replace('\r', "\n"), &mut ui.ctx.typing);
                        } else {
                            insert(text, &mut st, s, &mut ui.ctx.typing);
                        }
                        changed = true;
                    }
                    &Event::Key { key, pressed: true } => {
                        if let Some(c) = shared_key(text, &mut st, &mut ui.ctx.typing, &mut ui.ctx.copied_text, key, m) {
                            changed |= c;
                        } else {
                            match key {
                                Key::Enter => {
                                    let newline = if self.submit_on_enter { m.shift } else { !m.ctrl };
                                    if newline {
                                        insert(text, &mut st, "\n", &mut ui.ctx.typing);
                                        changed = true;
                                    } else {
                                        submitted = true;
                                    }
                                }
                                Key::Escape => ui.ctx.focus = None,
                                Key::Home | Key::End | Key::Up | Key::Down => {
                                    lay.update(&mut *ui.fonts, text, font, size, wrap_w);
                                    lay.navigate(&mut *ui.fonts, &mut st, key, m.shift);
                                }
                                _ => continue,
                            }
                        }
                    }
                    _ => continue,
                }
                moved = true;
                if ui.ctx.focus != Some(id) {
                    break;
                }
            }
            ui.ctx.input.events = events;
        }
        lay.update(&mut *ui.fonts, text, font, size, wrap_w);
        let text: &str = text;

        // Size: grows with the wrapped lines up to `max_lines`.
        let min_lines = self.min_lines.max(1);
        let max_lines = self.max_lines.max(min_lines);
        let n = lay.lines.len();
        let rect = ui.allocate(vec2(w, n.clamp(min_lines, max_lines) as f32 * lh + 2.0 * pad_y));
        let inner = Rect::from_min_max(rect.min + vec2(pad_x, pad_y), rect.max - vec2(pad_x, pad_y));
        let content_h = n as f32 * lh;
        let max_scroll = (content_h - inner.height()).max(0.0);
        // Takes the wheel only while there is something to scroll.
        let sense = if max_scroll > 0.0 { Sense::CLICK_AND_DRAG.union(Sense::SCROLL) } else { Sense::CLICK_AND_DRAG };
        let resp = ui.interact(rect, id, sense);

        // Pointer: place the caret on press, extend the selection while dragging.
        pointer_focus(ui, id, &resp);
        if !focused && ui.ctx.focus == Some(id) {
            (st, focused) = edit_state(ui, id, text.chars().count());
        }
        if focused && (resp.pressed || resp.dragged) {
            if let Some(p) = ui.pointer_pos() {
                let i = (((p.y - inner.min.y + lay.scroll) / lh).floor().max(0.0) as usize).min(n - 1);
                let c = lay.caret_in_line(&mut *ui.fonts, i, p.x - inner.min.x);
                lay.place(&mut st, i, c, resp.dragged || ui.modifiers().shift);
                st.pref_x = None;
                moved = true;
            }
        }
        if focused && resp.double_clicked {
            (st.anchor, st.caret) = word_at(text, st.caret);
            st.upstream = false;
        }
        let focused = ui.ctx.focus == Some(id);

        // Scroll: the wheel, and following the caret.
        let caret_line = lay.line_of(st.caret, st.upstream);
        if ui.ctx.scroll_target == Some(id) {
            lay.scroll -= ui.ctx.input.scroll.y;
        }
        if focused && moved {
            let y = caret_line as f32 * lh;
            lay.scroll = lay.scroll.min(y).max(y + lh - inner.height());
        }
        lay.scroll = lay.scroll.clamp(0.0, max_scroll);
        let view = ui.animate_id(id.with("scroll"), lay.scroll, motion).clamp(0.0, max_scroll);

        // Paint.
        if !self.frameless {
            paint_field_box(ui, id, rect, resp.hovered, focused);
        }
        // Lines may scroll into the padding; the caret may sit just past the right edge.
        let clip = Rect::from_min_max(vec2(inner.min.x - 1.0, rect.min.y + 1.0), vec2(inner.max.x + 2.0, rect.max.y - 1.0)).intersect(&ui.clip);
        ui.painter().push_clip(clip);
        let top = inner.min.y - view;
        if text.is_empty() {
            if !hint.is_empty() {
                let r = Rect::from_min_size(vec2(inner.min.x, top), vec2(inner.width(), lh));
                ui.paint_text_truncated(r, Align::Left, hint, font, size, muted);
            }
        } else {
            let (a, b) = if focused { st.selection() } else { (0, 0) };
            let runs = if focused && ui.ctx.typing.fading() { typing_runs(ui, id) } else { Vec::new() };
            for (i, l) in lay.lines.iter().enumerate() {
                let y = top + i as f32 * lh;
                if y + lh <= clip.min.y || y >= clip.max.y {
                    continue;
                }
                // Selection on this line; a selected line break shows as a sliver past its end.
                let (sa, sb) = (a.max(l.cstart), b.min(l.cend));
                let selects_break = a <= l.cend && b > l.cend && !lay.soft(i);
                if sa < sb || selects_break {
                    let xa = lay.x_of(&mut *ui.fonts, i, sa);
                    let xb = lay.x_of(&mut *ui.fonts, i, sb) + if selects_break { size * 0.3 } else { 0.0 };
                    let r = Rect::from_min_max(vec2(inner.min.x + xa, y), vec2(inner.min.x + xb, y + lh));
                    ui.painter().rect(r, 2.0, selection);
                }
                let line = LineText { text, bytes: (l.start, l.end), chars_from: l.cstart };
                paint_line(ui, line, vec2(inner.min.x, y), font, size, text_color, &runs);
            }
            if focused && !runs.is_empty() {
                end_typing(ui, runs);
            }
        }
        if focused {
            let x = lay.x_of(&mut *ui.fonts, caret_line, st.caret).min(inner.width());
            // Glides in content coordinates, so scrolling doesn't make it lag behind the text;
            // an input method's composition shows there instead.
            let local = vec2(x, caret_line as f32 * lh);
            if !compose_at(ui, vec2(inner.min.x, top) + local, lh, font, size, clip) {
                paint_caret(ui, id, vec2(inner.min.x, top), local, lh);
            }
        }
        ui.painter().pop_clip();

        // A thin scroll thumb while the text overflows.
        if max_scroll > 0.0 {
            let track = Rect::from_min_max(vec2(rect.max.x - bar_w - 2.0, rect.min.y + 2.0), vec2(rect.max.x - 2.0, rect.max.y - 2.0));
            let thumb_h = (track.height() * inner.height() / content_h).max(16.0).min(track.height());
            let y = track.min.y + view / max_scroll * (track.height() - thumb_h);
            let thumb = Rect::from_min_size(vec2(track.min.x, y), vec2(bar_w, thumb_h));
            ui.painter().rect(thumb, bar_w * 0.5, muted.with_alpha(0.35));
        }

        end_edit(ui, id, st);
        put_layout(ui, lay);
        Response { changed, submitted, ..resp }
    }
}

impl<'a> Ui<'a> {
    /// Multi-line text field filling the width (see [`TextArea`] for options).
    pub fn text_area(&mut self, text: &mut String) -> Response {
        TextArea::new(text).show(self)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::input::Modifiers;
    use crate::ui::tests::{key, text_runs, Harness};

    /// Size 10 with the fake fonts: chars are 5 px wide, lines 12.5 px high.
    const SIZE: f32 = 10.0;
    const LH: f32 = 12.5;

    fn area(text: &mut String, ui: &mut Ui) -> Response {
        TextArea::new(text).id(Id::new("area")).size(SIZE).width(100.0).frameless().max_lines(3).show(ui)
    }

    fn focus(h: &mut Harness, text: &mut String) {
        h.frame(vec![], |ui| {
            ui.request_focus(Id::new("area"));
            area(text, ui);
        });
    }

    fn painted(h: &mut Harness, text: &mut String) -> Vec<String> {
        let out = h.frame(vec![], |ui| {
            area(text, ui);
        });
        text_runs(&out).into_iter().map(|(s, _)| s).collect()
    }

    #[test]
    fn wraps_words_to_the_width() {
        let mut h = Harness::new();
        let mut text = String::from("the quick brown fox jumps over the lazy dog");
        let mut rect = Rect::default();
        h.frame(vec![], |ui| rect = area(&mut text, ui).rect);
        // 20 chars per line; spaces hang at line ends.
        assert_eq!(painted(&mut h, &mut text), ["the quick brown fox ", "jumps over the lazy ", "dog"]);
        assert_eq!(rect.height(), 3.0 * LH);
        // A word longer than a line is broken inside.
        let mut long = "x".repeat(45);
        assert_eq!(painted(&mut h, &mut long), ["x".repeat(20), "x".repeat(20), "x".repeat(5)]);
    }

    #[test]
    fn up_and_down_keep_the_column() {
        let mut h = Harness::new();
        let mut text = String::from("abcdefgh\nab\nabcdefgh");
        focus(&mut h, &mut text);
        // From column 6 of the last line, up through the short line and back to column 6.
        let mut keys = vec![key(Key::Home)];
        keys.extend((0..6).map(|_| key(Key::Right)));
        keys.extend([key(Key::Up), key(Key::Up), Event::Text("X".into())]);
        h.frame(keys, |ui| {
            area(&mut text, ui);
        });
        assert_eq!(text, "abcdefXgh\nab\nabcdefgh");
        h.frame(vec![key(Key::Down), key(Key::Down), Event::Text("Y".into())], |ui| {
            area(&mut text, ui);
        });
        assert_eq!(text, "abcdefXgh\nab\nabcdefgYh");
        // Home/End work per visual line.
        h.frame(vec![key(Key::Up), key(Key::End), Event::Text("Z".into()), key(Key::Home), Event::Text("<".into())], |ui| {
            area(&mut text, ui);
        });
        assert_eq!(text, "abcdefXgh\n<abZ\nabcdefgYh");
    }

    #[test]
    fn enter_submits_and_shift_enter_breaks_the_line() {
        let mut h = Harness::new();
        let mut text = String::new();
        focus(&mut h, &mut text);
        h.frame(vec![Event::Text("hi".into())], |ui| {
            area(&mut text, ui);
        });
        let shift = Modifiers { shift: true, ..Modifiers::default() };
        let r = std::cell::Cell::new(Response::default());
        h.frame_with(shift, vec![key(Key::Enter), Event::Text("yo".into())], |ui| r.set(area(&mut text, ui)));
        assert_eq!(text, "hi\nyo");
        assert!(!r.get().submitted && r.get().changed);
        h.frame(vec![key(Key::Enter)], |ui| r.set(area(&mut text, ui)));
        assert!(r.get().submitted);
        assert_eq!(text, "hi\nyo");
        // Still focused for the next message.
        assert_eq!(h.ctx.focus, Some(Id::new("area")));
    }

    #[test]
    fn paste_keeps_line_breaks() {
        let mut h = Harness::new();
        let mut text = String::new();
        focus(&mut h, &mut text);
        h.frame(vec![Event::Paste("one\r\ntwo\nthree".into())], |ui| {
            area(&mut text, ui);
        });
        assert_eq!(text, "one\ntwo\nthree");
        for _ in 0..30 {
            painted(&mut h, &mut text);
        }
        assert_eq!(painted(&mut h, &mut text), ["one", "two", "three"]);
    }

    #[test]
    fn grows_to_max_lines_then_scrolls_to_the_caret() {
        let mut h = Harness::new();
        let mut text = String::new();
        focus(&mut h, &mut text);
        let height = |h: &mut Harness, text: &mut String, events: Vec<Event>| {
            let mut rect = Rect::default();
            h.frame(events, |ui| rect = area(text, ui).rect);
            rect.height()
        };
        assert_eq!(height(&mut h, &mut text, vec![]), LH);
        assert_eq!(height(&mut h, &mut text, vec![Event::Paste("1\n2".into())]), 2.0 * LH);
        assert_eq!(height(&mut h, &mut text, vec![Event::Paste("\n3\n4\n5".into())]), 3.0 * LH);
        // The last three lines (with the caret) are in view once the scroll settles.
        for _ in 0..60 {
            painted(&mut h, &mut text);
        }
        assert_eq!(painted(&mut h, &mut text), ["3", "4", "5"]);
    }

    #[test]
    fn double_click_selects_a_word() {
        assert_eq!(word_at("hello big world", 7), (6, 9));
        assert_eq!(word_at("hello big world", 9), (9, 10));
        assert_eq!(word_at("ab\ncd", 2), (0, 2));
        assert_eq!(word_at("a\n\nb", 2), (2, 2));
    }
}
