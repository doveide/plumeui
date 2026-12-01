//! The code editor: a [`CodeDocument`] shown as [`CodeView`](super::code_view::CodeView)
//! shows code (line numbers, diff marks and tints, notes beside the lines, thin scrollbars)
//! and edited with the pointer and the keys as a code editor is:
//!
//! - Click to put the caret, drag (or Shift+click) to select, double click a word, triple
//!   click a line, press in the line numbers to take whole lines.
//! - Type; brackets and quotes close themselves, Enter keeps the indentation (one level
//!   more after an opener), Tab and Shift+Tab indent and outdent, Backspace in leading spaces
//!   takes a level.
//! - Arrows (Ctrl: by word), Home (first non-blank, then the line's start), End, Page Up
//!   and Down, Ctrl+Home and Ctrl+End; Shift extends.
//! - Ctrl+A, C, X (a whole line without a selection), V; Ctrl+Z, Ctrl+Y and Ctrl+Shift+Z.
//! - Ctrl+/ comments lines out and in, Alt+Up/Down moves them, Shift+Alt+Up/Down copies them,
//!   Ctrl+Shift+K deletes them, Ctrl+Enter opens a line below (Shift: above), Ctrl+L takes a
//!   line, Ctrl+D a word and then its next match, Ctrl+] and Ctrl+[ indent and outdent.
//!
//! The app colors the lines in view each frame ([`Decor`]), so what's typed is colored at
//! once.

use std::ops::Range;

use super::code_doc::{CodeDocument, Pos};
use super::code_view::{
    fmt_number, scroll_view, visible_rows, wheel, LineMark, LineSink, ScrollBar, CODE_GAP, CODE_RIGHT, MARKER_COLUMN, MARKER_WIDTH,
    NUMBER_LEFT, NUMBER_RIGHT, PAD_Y,
};
use super::text_edit::{compose_at, paint_caret};
use crate::geom::{vec2, Color, Rect, Vec2};
use crate::input::{CursorIcon, Event, Key, PointerButton};
use crate::text::FontId;
use crate::ui::{Align, Id, Response, Sense, Ui};

/// How long after a click the next one counts toward a double (or triple) click.
const MULTI_CLICK: f64 = 0.4;
/// Lines kept between the caret and the view's edge when it's kept in view.
const MARGIN_ROWS: f32 = 2.0;
/// How long the caret shows, and then hides, as it blinks (seconds).
const BLINK: f64 = 0.53;

/// What the app says about the lines in view: their colors, diff marks and tints.
pub trait Decor {
    /// Colored byte ranges of line `index` (its `text`), sorted and not overlapping.
    fn colors(&self, _index: usize, _text: &str) -> Vec<(Range<usize>, Color)> {
        Vec::new()
    }
    /// Gutter mark (and default tint) of line `index`.
    fn mark(&self, _index: usize) -> LineMark {
        LineMark::None
    }
    /// Background of line `index`, replacing its mark's tint.
    fn tint(&self, _index: usize) -> Option<Color> {
        None
    }
    /// Wavy underlines on line `index` (its `text`): the problems a language server found.
    fn squiggles(&self, _index: usize, _text: &str) -> Vec<(Range<usize>, Color)> {
        Vec::new()
    }
    /// Where the problems are in the whole text, by line, for the scrollbar.
    fn overview(&self) -> Vec<(usize, Color)> {
        Vec::new()
    }
}

/// Plain text: no colors or marks.
impl Decor for () {}

/// The rows a completion list shows at once (more scroll).
const MAX_COMPLETIONS: usize = 10;

/// A completion offered at the caret (a language server's, say).
#[derive(Clone, Debug, Default)]
pub struct Completion {
    /// What its row says.
    pub label: String,
    /// What it is (a type, a signature), faint at the row's end.
    pub detail: String,
    /// What it puts in place of the word before the caret.
    pub insert: String,
    /// Its kind: a letter, in a color (`f` for a function).
    pub kind: (char, Color),
    /// Where in `insert` the caret goes (a call's parentheses); at its end when `None`.
    pub caret: Option<usize>,
}

/// The completions shown under the caret: open while it has items. Up and Down pick one,
/// Enter or Tab (or a click) puts it in, Esc closes it.
#[derive(Clone, Debug, Default)]
pub struct CompletionList {
    /// The completions offered, in order; the list is open while there are any.
    pub items: Vec<Completion>,
    /// Index into `items` of the picked one (Up and Down move it).
    pub selected: usize,
    /// Where the word it completes starts: from there to the caret is replaced.
    pub from: Pos,
    /// The first row shown.
    top: usize,
    /// Where it was drawn last (a press there keeps it, though the editor lost the keys).
    panel: Rect,
}

impl CompletionList {
    /// Whether it has items (and so shows).
    pub fn is_open(&self) -> bool {
        !self.items.is_empty()
    }

    /// Empties the list, closing it.
    pub fn close(&mut self) {
        self.items.clear();
        self.selected = 0;
        self.top = 0;
    }

    /// The picked one in place of the word it completes; the list closes.
    fn accept(&mut self, doc: &mut CodeDocument) {
        let Some(item) = self.items.get(self.selected).cloned() else { return };
        let head = doc.selection.head;
        if self.from.line == head.line && self.from <= head {
            doc.select(self.from, head);
        }
        let start = doc.selection.range().0;
        doc.insert(&item.insert);
        if let Some(at) = item.caret.filter(|at| item.insert.is_char_boundary(*at)) {
            let before = &item.insert[..at];
            let caret = match before.rfind('\n') {
                Some(i) => Pos::new(start.line + before.matches('\n').count(), at - i - 1),
                None => Pos::new(start.line, start.col + at),
            };
            doc.set_caret(caret, false);
        }
        self.close();
    }
}

/// What happened in the editor this frame.
pub struct EditorResponse {
    /// The whole editor (hover, clicks, rect).
    pub response: Response,
    /// The line under the pointer, with its row.
    pub hovered: Option<(usize, Rect)>,
    /// The text changed.
    pub changed: bool,
    /// The editor has the keys.
    pub focused: bool,
    /// Right-clicked here (the caret moved under it, unless it was in the selection): where
    /// the app's menu opens.
    pub context: Option<Vec2>,
    /// The place in the text under the pointer (the char it's over: a problem's tooltip).
    pub pointer_at: Option<Pos>,
    /// Asked to go to the definition of what's here (F12, Ctrl+click).
    pub go_to: Option<Pos>,
    /// What was typed this frame (the last of it): what may open completions.
    pub typed: Option<String>,
    /// Ctrl+Space: completions asked for.
    pub ask_completions: bool,
    /// A completion went in (the list closed).
    pub completed: bool,
}

/// A code editor over a [`CodeDocument`] (see the module docs), configured with a builder:
/// `CodeEditor::new(&mut doc).decor(&colors).line_comment("//").show(ui)`.
pub struct CodeEditor<'d> {
    doc: &'d mut CodeDocument,
    decor: &'d dyn Decor,
    id: Option<Id>,
    font_size: Option<f32>,
    row_height: Option<f32>,
    notes: Option<(f32, &'d [(String, Color)])>,
    comment: Option<&'d str>,
    read_only: bool,
    reveal: bool,
    highlights: &'d [(Pos, Pos)],
    current: Option<usize>,
    active: bool,
    completions: Option<&'d mut CompletionList>,
}

impl<'d> CodeEditor<'d> {
    /// An editor of `doc`: plain text, editable, the style's mono size.
    pub fn new(doc: &'d mut CodeDocument) -> Self {
        CodeEditor {
            doc,
            decor: &(),
            id: None,
            font_size: None,
            row_height: None,
            notes: None,
            comment: None,
            read_only: false,
            reveal: false,
            highlights: &[],
            current: None,
            active: false,
            completions: None,
        }
    }
    /// Explicit id (keeps the scroll position and focus when surrounding widgets change).
    pub fn id(mut self, id: Id) -> Self {
        self.id = Some(id);
        self
    }
    /// Colors, marks and tints of the lines (see [`Decor`]).
    pub fn decor(mut self, decor: &'d dyn Decor) -> Self {
        self.decor = decor;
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
    /// A column `width` wide before the line numbers, saying `notes[i]` beside line `i`.
    pub fn notes(mut self, width: f32, notes: &'d [(String, Color)]) -> Self {
        self.notes = Some((width, notes));
        self
    }
    /// What starts a line comment (`//`, `#`), for Ctrl+/.
    pub fn line_comment(mut self, prefix: &'d str) -> Self {
        self.comment = Some(prefix);
        self
    }
    /// Shown and selectable, not changed.
    pub fn read_only(mut self, read_only: bool) -> Self {
        self.read_only = read_only;
        self
    }
    /// Scrolls the caret into view this frame (after the app moved it: a line gone to).
    pub fn reveal(mut self, reveal: bool) -> Self {
        self.reveal = reveal;
        self
    }
    /// Ranges lit under the text (what a find found: sorted, each on one line), `current`
    /// the one lit more.
    pub fn highlights(mut self, ranges: &'d [(Pos, Pos)], current: Option<usize>) -> Self {
        self.highlights = ranges;
        self.current = current;
        self
    }
    /// Draws the caret and its line as when it has the keys (a bar over it has them, going
    /// to a line).
    pub fn active(mut self, active: bool) -> Self {
        self.active = active;
        self
    }
    /// The completions offered at the caret (see [`CompletionList`]).
    pub fn completions(mut self, list: &'d mut CompletionList) -> Self {
        self.completions = Some(list);
        self
    }

    /// Fills the available space with the editor and handles this frame's input.
    pub fn show(self, ui: &mut Ui) -> EditorResponse {
        let CodeEditor { doc, decor, id, font_size, row_height, notes, comment, read_only, reveal, highlights, current: lit, active, mut completions } = self;
        let st = ui.style().clone();
        let id = id.unwrap_or_else(|| ui.next_auto_id());
        let rect = ui.available_rect();
        ui.allocate_rect(rect);
        let resp = ui.interact(rect, id, Sense::CLICK_AND_DRAG.union(Sense::SCROLL));

        let size = font_size.unwrap_or(st.mono_size);
        let row_h = row_height.unwrap_or((size * 1.75).round());
        let text_h = ui.fonts().line_height(FontId::MONO, size);
        let n = doc.line_count();

        // Columns: notes | numbers | marker | code.
        let note_w = notes.map_or(0.0, |(w, _)| w);
        let digits = n.checked_ilog10().map_or(1, |d| d as usize + 1).max(2);
        let num_w = NUMBER_LEFT + digits as f32 * ui.text_width("0", FontId::MONO, size) + NUMBER_RIGHT;
        let marker_x = rect.min.x + note_w + num_w;
        let code_x = marker_x + MARKER_COLUMN + CODE_GAP;
        let code_w = (rect.max.x - code_x).max(0.0);
        let vh = rect.height();
        let x_of = |ui: &mut Ui, text: &str, col: usize| ui.fonts().measure(&text[..col.min(text.len())], FontId::MONO, size).x;

        // Scroll state: y = (target offset, content height), x = (target offset, widest line).
        let (yid, xid) = (id.with("y"), id.with("x"));
        let mut sy = ui.ctx.scroll.get(&yid).copied().unwrap_or_default();
        let mut sx = ui.ctx.scroll.get(&xid).copied().unwrap_or_default();
        let content_h = n as f32 * row_h + 2.0 * PAD_Y;
        sy.content_height = content_h;
        // Where the text was last shown: what the pointer points at.
        let (view_top_now, view_x_now) = doc.view;
        let top_now = rect.min.y + PAD_Y - view_top_now;

        // The pointer: where in the text it is (line, then the char nearest it).
        let pos_at = |ui: &mut Ui, doc: &CodeDocument, p: Vec2| -> Pos {
            let line = (((p.y - top_now) / row_h).floor().max(0.0) as usize).min(doc.line_count() - 1);
            let text = doc.line(line);
            let x = p.x - (code_x - view_x_now);
            Pos::new(line, col_at_x(ui, text, x, size))
        };
        let mut focused = ui.ctx.focus == Some(id);
        let mut moved = reveal;
        let mut changed = false;
        let mut go_to = None;
        let (mut typed, mut ask_completions, mut completed) = (None, false, false);
        if resp.hovered || resp.dragged {
            let in_code = ui.ctx.input.pointer.is_some_and(|p| p.x >= code_x);
            // Ctrl held over the code: a click goes to a definition.
            let icon = match (in_code, ui.modifiers().ctrl) {
                (true, true) => CursorIcon::Pointer,
                (true, false) => CursorIcon::Text,
                _ => CursorIcon::Default,
            };
            ui.set_cursor(icon);
        }
        if let Some(p) = ui.ctx.input.pointer.filter(|_| resp.pressed) {
            ui.ctx.focus = Some(id);
            focused = true;
            let at = pos_at(ui, doc, p);
            let now = ui.input().time;
            let (at_time, at_line, count) = doc.clicks;
            let count = if now - at_time < MULTI_CLICK && at_line == at.line { (count % 3) + 1 } else { 1 };
            doc.clicks = (now, at.line, count);
            let clicks = count;
            let shift = ui.modifiers().shift;
            if ui.modifiers().ctrl && p.x >= code_x && clicks == 1 {
                go_to = Some(at);
            }
            let unit = if p.x < code_x { 3 } else { clicks };
            if shift && unit == 3 {
                // Shift in the gutter: the selection runs to the end of that line.
                doc.set_caret(unit_range(doc, at, 3).1, true);
            } else if unit == 1 {
                doc.set_caret(at, shift);
            } else {
                let (a, b) = unit_range(doc, at, unit);
                doc.select(a, b);
            }
            let (a, b) = unit_range(doc, at, unit);
            doc.drag_unit = (unit, a, b);
            moved = true;
        }
        if let Some(p) = ui.ctx.input.pointer.filter(|_| resp.dragged) {
            let at = pos_at(ui, doc, p);
            match doc.drag_unit {
                // By words or lines: the one it began on stays whole.
                (unit @ (2 | 3), from_a, from_b) => {
                    let (a, b) = unit_range(doc, at, unit);
                    if at < from_a {
                        doc.select(from_b, a);
                    } else {
                        doc.select(from_a, b);
                    }
                }
                _ if doc.selection.head != at => doc.set_caret(at, true),
                _ => {}
            }
            // Past the edges: the view follows.
            if p.y < rect.min.y {
                sy.offset -= (rect.min.y - p.y).min(row_h * 3.0);
            } else if p.y > rect.max.y {
                sy.offset += (p.y - rect.max.y).min(row_h * 3.0);
            }
            ui.request_repaint();
        }
        // A right click: the keys here, the caret under it unless it's in the selection.
        let context = ui.ctx.input.pointer.filter(|p| resp.secondary_clicked && p.x >= code_x);
        if let Some(p) = context {
            ui.ctx.focus = Some(id);
            focused = true;
            let at = pos_at(ui, doc, p);
            let (a, b) = doc.selection.range();
            if a == b || at < a || at > b {
                doc.set_caret(at, false);
                moved = true;
            }
        }

        // The keys.
        if focused {
            let m = ui.modifiers();
            let rows = ((vh - 2.0 * PAD_Y) / row_h).floor().max(1.0) as usize;
            let events = std::mem::take(&mut ui.ctx.input.events);
            for e in &events {
                let before = doc.version();
                match e {
                    Event::Text(s) if !read_only && !s.is_empty() => {
                        doc.type_text(s);
                        typed = Some(s.clone());
                    }
                    Event::Paste(s) if !read_only => doc.insert(s),
                    &Event::Key { key, pressed: true } => {
                        // The completions open: they take the keys that pick and put in.
                        if let Some(list) = completions.as_deref_mut().filter(|l| l.is_open()) {
                            let n = list.items.len();
                            match key {
                                Key::Up => list.selected = (list.selected + n - 1) % n,
                                Key::Down => list.selected = (list.selected + 1) % n,
                                Key::PageUp => list.selected = list.selected.saturating_sub(MAX_COMPLETIONS),
                                Key::PageDown => list.selected = (list.selected + MAX_COMPLETIONS).min(n - 1),
                                Key::Enter | Key::Tab if !m.ctrl && !m.shift && !m.alt && !read_only => {
                                    list.accept(doc);
                                    completed = true;
                                    moved = true;
                                    changed |= doc.version() != before;
                                }
                                Key::Escape => list.close(),
                                // Leaving the word: they go.
                                Key::Left | Key::Right | Key::Home | Key::End => {
                                    list.close();
                                    // (and the caret moves, below)
                                }
                                _ => {}
                            }
                            if !matches!(key, Key::Left | Key::Right | Key::Home | Key::End | Key::Backspace | Key::Delete) && !(m.ctrl || m.alt) {
                                continue;
                            }
                        }
                        if key == Key::Space && m.ctrl {
                            ask_completions = true;
                            continue;
                        }
                        let goal = doc.goal_x;
                        let head = doc.selection.head;
                        let (a, b) = doc.selection.range();
                        let collapse = !m.shift && !doc.selection.is_empty();
                        let mut keep_goal = false;
                        match key {
                            Key::Left if collapse && !m.ctrl => doc.set_caret(a, false),
                            Key::Right if collapse && !m.ctrl => doc.set_caret(b, false),
                            Key::Left => doc.set_caret(if m.ctrl { doc.word_left(head) } else { doc.prev(head) }, m.shift),
                            Key::Right => doc.set_caret(if m.ctrl { doc.word_right(head) } else { doc.next(head) }, m.shift),
                            Key::Up | Key::Down if m.alt && !read_only => {
                                if m.shift {
                                    doc.duplicate_lines(key == Key::Up);
                                } else {
                                    doc.move_lines(key == Key::Up);
                                }
                            }
                            Key::Up | Key::Down if m.ctrl && !m.shift => {
                                // The view a line up or down; the caret stays where it is.
                                sy.offset += if key == Key::Up { -row_h } else { row_h };
                                continue;
                            }
                            Key::Up | Key::Down | Key::PageUp | Key::PageDown => {
                                let step = if matches!(key, Key::PageUp | Key::PageDown) { rows } else { 1 };
                                let up = matches!(key, Key::Up | Key::PageUp);
                                let x = goal.unwrap_or_else(|| x_of(ui, doc.line(head.line), head.col));
                                let target = if up {
                                    if head.line == 0 { Pos::new(0, 0) } else { Pos::new(head.line.saturating_sub(step), 0) }
                                } else if head.line + 1 >= doc.line_count() {
                                    Pos::new(head.line, doc.line(head.line).len())
                                } else {
                                    Pos::new((head.line + step).min(doc.line_count() - 1), 0)
                                };
                                let col = if (up && head.line == 0) || (!up && head.line + 1 >= doc.line_count()) { target.col } else { col_at_x(ui, doc.line(target.line), x, size) };
                                doc.set_caret(Pos::new(target.line, col), m.shift);
                                doc.goal_x = Some(x);
                                keep_goal = true;
                            }
                            Key::Home if m.ctrl => doc.set_caret(Pos::default(), m.shift),
                            Key::End if m.ctrl => doc.set_caret(doc.end(), m.shift),
                            Key::Home => doc.set_caret(doc.home(head), m.shift),
                            Key::End => doc.set_caret(Pos::new(head.line, doc.line(head.line).len()), m.shift),
                            Key::Escape => doc.set_caret(head, false),
                            Key::F12 => {
                                go_to = Some(head);
                                continue;
                            }
                            // (Ctrl+Shift+A is the app's.)
                            Key::A if m.ctrl && !m.shift => doc.select_all(),
                            Key::C if m.ctrl => ui.ctx.copied_text = Some(doc.copy()),
                            Key::L if m.ctrl => {
                                let (first, last) = (a.line, b.line);
                                let end = if last + 1 < doc.line_count() { Pos::new(last + 1, 0) } else { Pos::new(last, doc.line(last).len()) };
                                doc.select(Pos::new(first, 0), end);
                            }
                            Key::D if m.ctrl => {
                                if doc.selection.is_empty() {
                                    let (a, b) = doc.word_at(head);
                                    doc.select(a, b);
                                } else if let Some((a, b)) = doc.find(&doc.selected_text(), b, true, true) {
                                    doc.select(a, b);
                                }
                            }
                            _ if read_only => {}
                            Key::X if m.ctrl => ui.ctx.copied_text = Some(doc.cut()),
                            Key::Z if m.ctrl && m.shift => {
                                doc.redo();
                            }
                            Key::Z if m.ctrl => {
                                doc.undo();
                            }
                            Key::Y if m.ctrl => {
                                doc.redo();
                            }
                            Key::Slash if m.ctrl => {
                                if let Some(prefix) = comment {
                                    doc.toggle_comment(prefix);
                                }
                            }
                            Key::K if m.ctrl && m.shift => doc.delete_lines(),
                            Key::BracketRight if m.ctrl => doc.indent(),
                            Key::BracketLeft if m.ctrl => doc.outdent(),
                            Key::Enter if m.ctrl => doc.open_line(m.shift),
                            Key::Enter => doc.newline(),
                            Key::Backspace => doc.backspace(m.ctrl),
                            Key::Delete => doc.delete_forward(m.ctrl),
                            Key::Tab if m.shift => doc.outdent(),
                            Key::Tab => doc.indent(),
                            _ => continue,
                        }
                        if !keep_goal {
                            doc.goal_x = None;
                        }
                    }
                    _ => continue,
                }
                moved = true;
                changed |= doc.version() != before;
            }
            ui.ctx.input.events = events;
        }

        // The caret kept in view after it moved (and showing, its blink starting over).
        let head = doc.selection.head;
        let caret_x = x_of(ui, doc.line(head.line), head.col);
        if moved || changed {
            doc.blink = ui.input().time;
        }
        if (moved && focused) || reveal {
            let y = head.line as f32 * row_h;
            let margin = (MARGIN_ROWS * row_h).min((vh - row_h) * 0.5).max(0.0);
            if y - margin < sy.offset {
                sy.offset = y - margin;
            } else if y + row_h + margin + 2.0 * PAD_Y > sy.offset + vh {
                sy.offset = y + row_h + margin + 2.0 * PAD_Y - vh;
            }
            let room = (code_w - 24.0).max(0.0);
            if caret_x < sx.offset {
                sx.offset = (caret_x - 24.0).max(0.0);
            } else if caret_x > sx.offset + room {
                sx.offset = caret_x - room;
            }
            sx.content_height = sx.content_height.max(caret_x);
        }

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
        let view_y = scroll_view(ui, id.with("view_y"), &mut vbar, &mut sy.offset, max_y);
        let view_x = scroll_view(ui, id.with("view_x"), &mut hbar, &mut sx.offset, max_x);

        let clip = rect.intersect(&ui.clip_rect());
        let top = rect.min.y + PAD_Y - view_y;
        let rows = visible_rows(top, row_h, n, clip.min.y, clip.max.y);
        let row_rect = |i: usize| Rect::from_min_size(vec2(rect.min.x, top + i as f32 * row_h), vec2(rect.width(), row_h));
        let added = st.panel.lerp(st.green, 0.08);
        let deleted = st.panel.lerp(st.danger, 0.08);
        let current = st.panel.lerp(st.text, 0.04);
        let (sel_a, sel_b) = doc.selection.range();

        ui.painter().push_clip(clip);
        let mut buf = [0u8; 20];
        for i in rows.clone() {
            let row = row_rect(i);
            let mark = decor.mark(i);
            let is_current = (focused || active) && i == head.line && doc.selection.is_empty();
            if is_current {
                ui.painter().rect(row, 0.0, current);
            }
            let tint = decor.tint(i).or(match mark {
                LineMark::Added => Some(added),
                LineMark::Deleted => Some(deleted),
                _ => None,
            });
            if let Some(tint) = tint {
                ui.painter().rect(row, 0.0, tint);
            }
            let note = notes.and_then(|(w, notes)| notes.get(i).map(|note| (w, note))).filter(|(_, (t, _))| !t.is_empty());
            if let Some((width, (text, color))) = note {
                let r = Rect::from_min_max(vec2(row.min.x + NUMBER_LEFT, row.min.y), vec2(row.min.x + width - NUMBER_RIGHT, row.max.y));
                ui.paint_text_truncated(r, Align::Left, text, FontId::UI, size - 1.0, *color);
            }
            let nr = Rect::from_min_max(vec2(row.min.x + note_w, row.min.y), vec2(marker_x - NUMBER_RIGHT, row.max.y));
            let on_caret = (focused || active) && i == head.line;
            let color = if on_caret { st.text_muted } else { st.text_faint };
            ui.paint_text(nr, Align::Right, fmt_number(i + 1, &mut buf), FontId::MONO, size, color);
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

        // Code (selection and bracket boxes under it), clipped to its column.
        let code_clip = Rect::from_min_max(vec2(code_x, clip.min.y), clip.max).intersect(&clip);
        ui.painter().push_clip(code_clip);
        let x0 = code_x - view_x;
        let space = ui.text_width(" ", FontId::MONO, size);
        // Indent guides: a faint line at each level a line is indented past.
        let unit = if doc.indent_unit() == "\t" { 4 } else { doc.indent_unit().len().max(1) };
        let guide = st.text.with_alpha(0.07);
        for i in rows.clone() {
            let levels = indent_levels(doc, i, unit);
            let y = row_rect(i).min.y;
            for k in 0..levels {
                let x = (x0 + (k * unit) as f32 * space).round() + 0.5;
                ui.painter().rect(Rect::from_min_max(vec2(x, y), vec2(x + 1.0, y + row_h)), 0.0, guide);
            }
        }
        let selection = if focused { st.selection } else { st.selection.with_alpha(st.selection.a * 0.6) };
        if sel_a != sel_b {
            for i in rows.clone().filter(|i| *i >= sel_a.line && *i <= sel_b.line) {
                let text = doc.line(i);
                let from = if i == sel_a.line { x_of(ui, text, sel_a.col) } else { 0.0 };
                let to = if i == sel_b.line { x_of(ui, text, sel_b.col) } else { x_of(ui, text, text.len()) + space };
                let y = row_rect(i).min.y;
                ui.painter().rect(Rect::from_min_max(vec2(x0 + from, y), vec2(x0 + to.max(from + 1.0), y + row_h)), 2.0, selection);
            }
        }
        // What a find found, the current one bordered.
        let first = highlights.partition_point(|(a, _)| a.line < rows.start);
        for (k, (a, b)) in highlights.iter().enumerate().skip(first).take_while(|(_, (a, _))| a.line < rows.end) {
            let text = doc.line(a.line);
            let (from, to) = (x_of(ui, text, a.col), x_of(ui, text, b.col));
            let y = row_rect(a.line).min.y + 1.0;
            let r = Rect::from_min_max(vec2(x0 + from - 1.0, y), vec2(x0 + to + 1.0, y + row_h - 2.0));
            if Some(k) == lit {
                ui.painter().rect_bordered(r, 3.0, st.warning.with_alpha(0.32), 1.0, st.warning.with_alpha(0.8));
            } else {
                ui.painter().rect(r, 3.0, st.warning.with_alpha(0.16));
            }
        }
        // The word selected: its other places in view, lit faintly (a find's lights win).
        if focused && highlights.is_empty() && sel_a.line == sel_b.line && sel_a != sel_b {
            let word = doc.line(sel_a.line)[sel_a.col..sel_b.col].to_string();
            let is_word = |c: char| c.is_alphanumeric() || c == '_';
            if word.chars().all(is_word) {
                for i in rows.clone() {
                    let text = doc.line(i);
                    for (c, _) in text.match_indices(word.as_str()) {
                        let whole = !text[..c].chars().next_back().is_some_and(is_word) && !text[c + word.len()..].chars().next().is_some_and(is_word);
                        if !whole || (i == sel_a.line && c == sel_a.col) {
                            continue;
                        }
                        let (from, to) = (x_of(ui, text, c), x_of(ui, text, c + word.len()));
                        let y = row_rect(i).min.y + 1.0;
                        let r = Rect::from_min_max(vec2(x0 + from - 1.0, y), vec2(x0 + to + 1.0, y + row_h - 2.0));
                        ui.painter().rect_bordered(r, 3.0, st.selection.with_alpha(st.selection.a * 0.5), 1.0, st.selection);
                    }
                }
            }
        }
        let brackets = if focused && doc.selection.is_empty() { matching_brackets(doc, head) } else { None };
        if let Some((open, close)) = brackets {
            for p in [open, close].into_iter().filter(|p| rows.contains(&p.line)) {
                let text = doc.line(p.line);
                let (xa, xb) = (x_of(ui, text, p.col), x_of(ui, text, p.col + 1));
                let y = row_rect(p.line).min.y + (row_h - text_h) * 0.5;
                ui.painter().rect_bordered(Rect::from_min_max(vec2(x0 + xa - 0.5, y), vec2(x0 + xb + 0.5, y + text_h)), 2.0, Color::TRANSPARENT, 1.0, st.text_faint);
            }
        }
        let mut widest = sx.content_height;
        for i in rows {
            let text = doc.line(i);
            let colors = decor.colors(i, text);
            let pos = vec2(x0, row_rect(i).min.y + (row_h - text_h) * 0.5);
            let mut sink = LineSink::new(ui, pos, size, st.text, (code_clip.min.x, code_clip.max.x));
            sink.ranges(text, &colors);
            widest = widest.max(sink.x() - x0);
            // Problems, underlined with a wave (one char wide at a line's end).
            for (range, color) in decor.squiggles(i, text) {
                let from = x0 + x_of(ui, text, range.start);
                let to = (x0 + x_of(ui, text, range.end)).max(from + space);
                let y = row_rect(i).min.y + (row_h + text_h) * 0.5;
                let mut wave = Vec::with_capacity(((to - from) / 2.0) as usize + 2);
                let mut x = from;
                let mut up = false;
                while x < to {
                    wave.push(vec2(x, if up { y - 1.5 } else { y }));
                    x += 2.0;
                    up = !up;
                }
                wave.push(vec2(to, if up { y - 1.5 } else { y }));
                ui.painter().polyline(&wave, 1.0, color);
            }
        }
        if focused || active {
            let local = vec2(caret_x, head.line as f32 * row_h + (row_h - text_h) * 0.5);
            // An input method's composition shows at the caret instead of it (not in a
            // read-only editor: nothing would take what it commits).
            let composing = focused && !read_only && compose_at(ui, vec2(x0, top) + local, text_h, FontId::MONO, size, code_clip);
            let since = (ui.input().time - doc.blink).max(0.0);
            if !composing && ((since / BLINK) as u64).is_multiple_of(2) {
                paint_caret(ui, id, vec2(x0, top), local, text_h);
            } else {
                // Hidden: its glide goes on, unseen.
                let motion = ui.style().motion_caret;
                ui.animate_id(id.with("caret"), local, motion);
            }
            ui.request_repaint_after(BLINK - since % BLINK);
        }
        ui.painter().pop_clip();

        if let Some(bar) = &vbar {
            bar.paint(ui, view_y);
            // Over it, where things are in the whole text: changed lines on its left half,
            // what a find found on its right, the caret's line across.
            let at = |line: usize| vtrack.min.y + line as f32 / n as f32 * vtrack.height();
            let tall = (vtrack.height() / n as f32).max(2.0);
            let half = vtrack.width() * 0.5;
            if n <= 50_000 {
                let mut run: Option<(usize, usize, Color)> = None;
                for i in 0..=n {
                    let color = (i < n).then(|| decor.mark(i)).and_then(|mark| match mark {
                        LineMark::None => None,
                        LineMark::Added => Some(st.green),
                        LineMark::Deleted => Some(st.danger),
                        LineMark::Modified => Some(st.warning),
                    });
                    match (run, color) {
                        (Some((from, _, c)), Some(color)) if c == color => run = Some((from, i, c)),
                        _ => {
                            if let Some((from, to, c)) = run {
                                let r = Rect::from_min_max(vec2(vtrack.min.x, at(from)), vec2(vtrack.min.x + half, at(to) + tall));
                                ui.painter().rect(r, 0.0, c.with_alpha(0.7));
                            }
                            run = color.map(|c| (i, i, c));
                        }
                    }
                }
            }
            let mut last = f32::NEG_INFINITY;
            for (a, _) in highlights {
                let y = at(a.line);
                if y - last >= 1.0 {
                    ui.painter().rect(Rect::from_min_size(vec2(vtrack.min.x + half, y), vec2(half, tall)), 0.0, st.warning.with_alpha(0.8));
                    last = y;
                }
            }
            for (line, color) in decor.overview() {
                ui.painter().rect(Rect::from_min_size(vec2(vtrack.min.x + half, at(line)), vec2(half, tall.max(3.0))), 0.0, color);
            }
            if focused || active {
                ui.painter().rect(Rect::from_min_size(vec2(vtrack.min.x, at(head.line)), vec2(vtrack.width(), 2.0)), 0.0, st.text_muted);
            }
        }
        if let Some(bar) = &hbar {
            bar.paint(ui, view_x);
        }
        ui.painter().pop_clip();

        sx.content_height = widest;
        doc.view = (view_y, view_x);
        ui.ctx.scroll.insert(yid, sy);
        ui.ctx.scroll.insert(xid, sx);
        let hovered = resp
            .hovered
            .then_some(ui.ctx.input.pointer)
            .flatten()
            .filter(|p| clip.contains(*p) && p.x < rect.max.x - bw - 4.0 && p.y < rect.max.y - bw - 4.0)
            .and_then(|p| {
                let i = ((p.y - top) / row_h).floor();
                (i >= 0.0 && (i as usize) < n).then(|| (i as usize, row_rect(i as usize)))
            });
        let pointer_at = hovered.and(ui.ctx.input.pointer).filter(|p| p.x >= code_x).map(|p| {
            let line = (((p.y - top) / row_h).floor().max(0.0) as usize).min(n - 1);
            let text = doc.line(line);
            // The char it's over, not the boundary nearest.
            let col = col_at_x(ui, text, p.x - x0 - space * 0.5, size);
            Pos::new(line, col)
        });
        // The completions, under the caret's word (over it with no room below).
        let mut picked = None;
        // (A press on it takes the keys from the editor: it shows that frame, to be picked.)
        let pressed_on = |list: &CompletionList, ui: &Ui| ui.input().button_pressed(PointerButton::Primary).is_some_and(|p| list.panel.contains(p));
        if let Some(list) = completions.as_deref_mut().filter(|l| l.is_open() && (focused || pressed_on(l, ui))) {
            let shown = list.items.len().min(MAX_COMPLETIONS);
            list.selected = list.selected.min(list.items.len() - 1);
            if list.selected < list.top {
                list.top = list.selected;
            } else if list.selected >= list.top + shown {
                list.top = list.selected + 1 - shown;
            }
            list.top = list.top.min(list.items.len() - shown);
            let (top_row, selected) = (list.top, list.selected);
            let rows = &list.items[top_row..top_row + shown];
            let badge = (size + 3.0).round();
            let label_w = rows.iter().map(|c| ui.fonts().measure(&c.label, FontId::MONO, size).x).fold(0.0, f32::max);
            let detail_w = rows.iter().map(|c| ui.fonts().measure(&c.detail, FontId::UI, size - 1.0).x).fold(0.0, f32::max).min(220.0);
            let width = (8.0 + badge + 8.0 + label_w + 20.0 + detail_w + 12.0).clamp(220.0, 600.0);
            let height = shown as f32 * row_h + 8.0;
            let from_text = doc.line(list.from.line);
            let x = (x0 + x_of(ui, from_text, list.from.col) - badge - 16.0).max(rect.min.x);
            let line_rect = row_rect(list.from.line);
            let y = if line_rect.max.y + 2.0 + height <= ui.screen_rect().max.y - 4.0 { line_rect.max.y + 2.0 } else { line_rect.min.y - 2.0 - height };
            let panel = Rect::from_min_size(vec2(x, y), vec2(width, height));
            list.panel = panel;
            picked = ui.overlay(("completions", id), |ui| {
                ui.interact(panel, id.with("completions"), Sense::CLICK);
                let p = ui.painter();
                p.shadow(panel, st.rounding, st.shadow, 12.0, 0.0, vec2(0.0, 4.0));
                p.rect_bordered(panel, st.rounding, st.raised, 1.0, st.border_strong);
                let mut picked = None;
                for (k, item) in rows.iter().enumerate() {
                    let i = top_row + k;
                    let r = Rect::from_min_size(vec2(panel.min.x + 4.0, panel.min.y + 4.0 + k as f32 * row_h), vec2(width - 8.0, row_h));
                    let row = ui.interact(r, id.with(("completion", i)), Sense::CLICK);
                    if i == selected {
                        ui.painter().rect(r, st.rounding - 2.0, st.selection);
                    } else if row.hovered {
                        ui.painter().rect(r, st.rounding - 2.0, st.text.with_alpha(0.05));
                    }
                    if row.hovered {
                        ui.set_cursor(CursorIcon::Pointer);
                    }
                    let (letter, color) = item.kind;
                    let b = Rect::from_min_size(vec2(r.min.x + 4.0, r.center().y - badge * 0.5), vec2(badge, badge));
                    ui.painter().rect(b, 4.0, color.with_alpha(0.16));
                    ui.paint_text(b, Align::Center, letter.encode_utf8(&mut [0; 4]), FontId::MONO, size - 1.0, color);
                    let label = Rect::from_min_max(vec2(b.max.x + 8.0, r.min.y), vec2(r.max.x - detail_w - 16.0, r.max.y));
                    ui.paint_text_truncated(label, Align::Left, &item.label, FontId::MONO, size, st.text);
                    let detail = Rect::from_min_max(vec2(r.max.x - detail_w - 8.0, r.min.y), vec2(r.max.x - 8.0, r.max.y));
                    ui.paint_text_truncated(detail, Align::Right, &item.detail, FontId::UI, size - 1.0, st.text_faint);
                    if row.pressed {
                        picked = Some(i);
                    }
                }
                picked
            });
        }
        if let (Some(i), Some(list)) = (picked, completions) {
            list.selected = i;
            let before = doc.version();
            list.accept(doc);
            completed = true;
            changed |= doc.version() != before;
            ui.ctx.focus = Some(id);
        }
        EditorResponse { response: resp, hovered, changed, focused: ui.ctx.focus == Some(id), context, pointer_at, go_to, typed, ask_completions, completed }
    }
}

/// What a press `unit`s at `at` selects: the word (2), the line with its break (3), or
/// nothing but `at` (1).
fn unit_range(doc: &CodeDocument, at: Pos, unit: u8) -> (Pos, Pos) {
    match unit {
        2 => doc.word_at(at),
        3 => {
            let end = if at.line + 1 < doc.line_count() { Pos::new(at.line + 1, 0) } else { Pos::new(at.line, doc.line(at.line).len()) };
            (Pos::new(at.line, 0), end)
        }
        _ => (at, at),
    }
}

/// The char boundary of `text` nearest `x` px from its start.
fn col_at_x(ui: &mut Ui, text: &str, x: f32, size: f32) -> usize {
    if x <= 0.0 || text.is_empty() {
        return 0;
    }
    let bounds: Vec<usize> = text.char_indices().map(|(i, _)| i).chain(std::iter::once(text.len())).collect();
    // The last boundary at or before `x`, then whichever of it and the next is nearer.
    let (mut lo, mut hi) = (0, bounds.len() - 1);
    while lo < hi {
        let mid = (lo + hi).div_ceil(2);
        if ui.fonts().measure(&text[..bounds[mid]], FontId::MONO, size).x <= x {
            lo = mid;
        } else {
            hi = mid - 1;
        }
    }
    if lo + 1 < bounds.len() {
        let (a, b) = (ui.fonts().measure(&text[..bounds[lo]], FontId::MONO, size).x, ui.fonts().measure(&text[..bounds[lo + 1]], FontId::MONO, size).x);
        if x - a > b - x {
            return bounds[lo + 1];
        }
    }
    bounds[lo]
}

/// The bracket at (or just before) `p` and the one that matches it, looked for within a
/// few thousand lines.
fn matching_brackets(doc: &CodeDocument, p: Pos) -> Option<(Pos, Pos)> {
    const PAIRS: [(char, char); 3] = [('(', ')'), ('[', ']'), ('{', '}')];
    let text = doc.line(p.line);
    let at = text[p.col..].chars().next().filter(|c| PAIRS.iter().any(|(o, cl)| o == c || cl == c)).map(|c| (p.col, c));
    let before = text[..p.col].chars().next_back().filter(|c| PAIRS.iter().any(|(o, cl)| o == c || cl == c)).map(|c| (p.col - c.len_utf8(), c));
    let (col, c) = at.or(before)?;
    let (open, close, forward) = PAIRS.iter().find_map(|&(o, cl)| if c == o { Some((o, cl, true)) } else if c == cl { Some((o, cl, false)) } else { None })?;
    let start = Pos::new(p.line, col);
    let mut depth = 0i32;
    let last = (p.line + 3000).min(doc.line_count() - 1);
    let first = p.line.saturating_sub(3000);
    if forward {
        for line in p.line..=last {
            let text = doc.line(line);
            let from = if line == p.line { col } else { 0 };
            for (i, ch) in text[from..].char_indices() {
                if ch == open {
                    depth += 1;
                } else if ch == close {
                    depth -= 1;
                    if depth == 0 {
                        return Some((start, Pos::new(line, from + i)));
                    }
                }
            }
        }
    } else {
        for line in (first..=p.line).rev() {
            let text = doc.line(line);
            let to = if line == p.line { col + close.len_utf8() } else { text.len() };
            for (i, ch) in text[..to].char_indices().rev() {
                if ch == close {
                    depth += 1;
                } else if ch == open {
                    depth -= 1;
                    if depth == 0 {
                        return Some((Pos::new(line, i), start));
                    }
                }
            }
        }
    }
    None
}

/// How many levels (`unit` columns, a tab one) line `i` is indented. A blank line is as deep
/// as the lines around it with words (the shallower, or the next after an opener).
fn indent_levels(doc: &CodeDocument, i: usize, unit: usize) -> usize {
    let levels = |text: &str| -> Option<usize> {
        if text.trim().is_empty() {
            return None;
        }
        let cols: usize = text.chars().take_while(|c| *c == ' ' || *c == '\t').map(|c| if c == '\t' { unit } else { 1 }).sum();
        Some(cols / unit)
    };
    if let Some(n) = levels(doc.line(i)) {
        return n;
    }
    let near = |lines: &mut dyn Iterator<Item = usize>| lines.take(200).find_map(|l| levels(doc.line(l)).map(|n| (l, n)));
    let next = near(&mut (i + 1..doc.line_count()));
    let prev = near(&mut (0..i).rev());
    match (prev, next) {
        (Some((p, a)), Some((_, b))) => {
            let opens = doc.line(p).trim_end().ends_with(['{', '(', '[', ':']);
            if opens { b } else { a.min(b) }
        }
        _ => 0,
    }
}
