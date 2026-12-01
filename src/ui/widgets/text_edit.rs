//! Single-line text editing ([`TextEdit`]), number fields, and the editing core shared
//! with the multi-line [`TextArea`](super::text_area::TextArea): caret and selection
//! state, edits, clipboard keys, typing fade-ins and the caret glide.

use std::fmt::Write;

use super::text_area::Layout;
use crate::assets::IconId;
use crate::geom::{vec2, Color, Rect, Vec2};
use crate::input::{CursorIcon, Event, Key, Modifiers};
use crate::text::FontId;
use crate::ui::{Align, Id, Response, Sense, TextMeasure, Ui};

/// Caret and selection of the focused text field, in char indices.
#[derive(Clone, Copy, Debug, Default)]
pub(in crate::ui) struct EditState {
    pub(super) caret: usize,
    /// Other end of the selection (== caret when nothing is selected).
    pub(super) anchor: usize,
    /// Horizontal scroll of the text inside a single-line field.
    pub(super) scroll: f32,
    /// The x the caret keeps while moving Up/Down through lines of different lengths.
    pub(super) pref_x: Option<f32>,
    /// At a soft line wrap the caret shows at the end of the upper line rather than at
    /// the start of the lower one (after End, or clicking past a line's end).
    pub(super) upstream: bool,
}

impl EditState {
    /// Caret at char `caret`, nothing selected.
    pub(in crate::ui) fn at(caret: usize) -> EditState {
        EditState { caret, anchor: caret, ..EditState::default() }
    }

    pub(super) fn selection(&self) -> (usize, usize) {
        (self.caret.min(self.anchor), self.caret.max(self.anchor))
    }

    /// Everything selected (the caret is clamped to the text's length when used).
    pub(in crate::ui) fn select_all() -> EditState {
        EditState { caret: usize::MAX, anchor: 0, ..EditState::default() }
    }

    /// Chars `from..to` selected, the caret at `to` (both clamped to the text when used).
    pub(in crate::ui) fn selecting(from: usize, to: usize) -> EditState {
        EditState { caret: to, anchor: from, ..EditState::default() }
    }

    /// Puts the caret at `c`, extending the selection when `extend`.
    pub(super) fn move_to(&mut self, c: usize, extend: bool) {
        self.caret = c;
        if !extend {
            self.anchor = c;
        }
    }
}

/// Byte offset of char index `ci` in `s`.
pub(super) fn byte_at(s: &str, ci: usize) -> usize {
    s.char_indices().nth(ci).map_or(s.len(), |(b, _)| b)
}

/// Char boundary of `line` nearest to `x` (px from the line's start). Allocation-free:
/// binary search over prefix widths.
pub(super) fn caret_at_x(fonts: &mut dyn TextMeasure, line: &str, font: FontId, size: f32, x: f32) -> usize {
    let n = line.chars().count();
    let mut width = |i: usize| fonts.measure(&line[..byte_at(line, i)], font, size).x;
    // Smallest boundary at or right of x.
    let (mut lo, mut hi) = (0, n);
    while lo < hi {
        let mid = (lo + hi) / 2;
        if width(mid) < x {
            lo = mid + 1;
        } else {
            hi = mid;
        }
    }
    if lo > 0 && (x - width(lo - 1)).abs() <= (width(lo) - x).abs() {
        lo - 1
    } else {
        lo
    }
}

/// Deletes the selected chars; returns the deleted char range if something was selected.
fn delete_selection(text: &mut String, st: &mut EditState) -> Option<(usize, usize)> {
    let (a, b) = st.selection();
    if a == b {
        return None;
    }
    let (ba, bb) = (byte_at(text, a), byte_at(text, b));
    text.replace_range(ba..bb, "");
    st.caret = a;
    st.anchor = a;
    Some((a, b))
}

/// Replaces the selection (if any) with `s` and puts the caret after it.
pub(super) fn insert(text: &mut String, st: &mut EditState, s: &str, typing: &mut TypingFx) {
    if let Some((a, b)) = delete_selection(text, st) {
        typing.deleted(a, b);
    }
    let at = byte_at(text, st.caret);
    text.insert_str(at, s);
    let count = s.chars().count();
    typing.inserted(st.caret, count);
    st.caret += count;
    st.anchor = st.caret;
    st.pref_x = None;
    st.upstream = false;
}

/// Applies the editing keys every text field shares: Backspace/Delete, Left/Right
/// (shift extends), Ctrl+A, Ctrl+C/X. Returns `None` for keys the field handles itself
/// (Home/End, Up/Down, Enter, Escape...), else whether the text changed.
pub(super) fn shared_key(
    text: &mut String,
    st: &mut EditState,
    typing: &mut TypingFx,
    copied: &mut Option<String>,
    key: Key,
    m: Modifiers,
) -> Option<bool> {
    let n = text.chars().count();
    let (a, b) = st.selection();
    let mut changed = false;
    match key {
        Key::Backspace | Key::Delete => {
            if let Some((a, b)) = delete_selection(text, st) {
                typing.deleted(a, b);
                changed = true;
            } else {
                let at = if key == Key::Backspace { st.caret.checked_sub(1) } else { (st.caret < n).then_some(st.caret) };
                if let Some(at) = at {
                    text.remove(byte_at(text, at));
                    typing.deleted(at, at + 1);
                    st.caret = at;
                    st.anchor = at;
                    changed = true;
                }
            }
        }
        Key::Left => st.move_to(if !m.shift && a != b { a } else { st.caret.saturating_sub(1) }, m.shift),
        Key::Right => st.move_to(if !m.shift && a != b { b } else { (st.caret + 1).min(n) }, m.shift),
        Key::A if m.ctrl => {
            st.anchor = 0;
            st.caret = n;
        }
        Key::C | Key::X if m.ctrl => {
            if a != b {
                *copied = Some(text[byte_at(text, a)..byte_at(text, b)].to_string());
                if key == Key::X {
                    delete_selection(text, st);
                    typing.deleted(a, b);
                    changed = true;
                }
            }
        }
        _ => return None,
    }
    st.pref_x = None;
    st.upstream = false;
    Some(changed)
}

/// Focus and edit state at the start of a field's frame (see [`pointer_focus`] and
/// [`edit_state`]).
pub(super) fn begin_edit(ui: &mut Ui, id: Id, resp: &Response, len: usize) -> (EditState, bool) {
    pointer_focus(ui, id, resp);
    edit_state(ui, id, len)
}

/// Text cursor over the field; a press on it gives it keyboard focus.
pub(super) fn pointer_focus(ui: &mut Ui, id: Id, resp: &Response) {
    if resp.hovered || resp.dragged {
        ui.set_cursor(CursorIcon::Text);
    }
    if resp.pressed {
        ui.ctx.focus = Some(id);
    }
}

/// The field's caret and selection (clamped to the text's `len` in chars) and whether it
/// has focus. A newly focused field takes over the typing fade-ins.
pub(super) fn edit_state(ui: &mut Ui, id: Id, len: usize) -> (EditState, bool) {
    let focused = ui.ctx.focus == Some(id);
    if focused {
        ui.ctx.typing.begin(id);
    }
    let mut st = match ui.ctx.edit {
        Some((eid, s)) if eid == id => s,
        _ => EditState::at(len),
    };
    st.caret = st.caret.min(len);
    st.anchor = st.anchor.min(len);
    (st, focused)
}

/// Keeps the edit state while the field has focus, drops it once focus moves elsewhere.
pub(super) fn end_edit(ui: &mut Ui, id: Id, st: EditState) {
    if ui.ctx.focus == Some(id) {
        ui.ctx.edit = Some((id, st));
    } else if matches!(ui.ctx.edit, Some((eid, _)) if eid == id) {
        ui.ctx.edit = None;
    }
}

/// Text typed or pasted into the focused field that is still fading in.
#[derive(Clone, Copy, Debug)]
pub(super) struct TypedRun {
    /// Char range.
    start: usize,
    end: usize,
    /// Keys its animation.
    key: u32,
    /// How far it has faded in (0..=1), as of the last paint.
    shown: f32,
}

/// Text-field memory kept by the context: the fade-ins of the focused field (kept in char
/// order as the text is edited) and the wrapped lines of recently shown text areas.
#[derive(Debug, Default)]
pub(in crate::ui) struct TypingFx {
    /// The field the runs belong to.
    field: Option<Id>,
    runs: Vec<TypedRun>,
    next_key: u32,
    /// Wrap caches of the text areas shown recently (see [`Layout`]).
    pub(super) layouts: Vec<Layout>,
}

impl TypingFx {
    /// Field `id` has focus: fade-ins of another field are dropped.
    fn begin(&mut self, id: Id) {
        if self.field != Some(id) {
            self.field = Some(id);
            self.runs.clear();
        }
    }

    /// Some typed text of the focused field is still fading in.
    pub(super) fn fading(&self) -> bool {
        !self.runs.is_empty()
    }

    /// `count` chars were inserted at char `at`: each insertion fades in as one run (a
    /// typed char, or a whole paste).
    fn inserted(&mut self, at: usize, count: usize) {
        if count == 0 {
            return;
        }
        let mut split = None;
        for r in &mut self.runs {
            if r.start >= at {
                r.start += count;
                r.end += count;
            } else if r.end > at {
                // Typed into the middle of a run that's still fading: it continues after.
                split = Some(TypedRun { start: at + count, end: r.end + count, ..*r });
                r.end = at;
            }
        }
        self.runs.extend(split);
        self.runs.push(TypedRun { start: at, end: at + count, key: self.next_key, shown: 0.0 });
        self.next_key = self.next_key.wrapping_add(1);
    }

    /// The chars `a..b` were deleted.
    fn deleted(&mut self, a: usize, b: usize) {
        let map = |x: usize| if x <= a { x } else if x >= b { x - (b - a) } else { a };
        for r in &mut self.runs {
            r.start = map(r.start);
            r.end = map(r.end);
        }
        self.runs.retain(|r| r.start < r.end);
    }
}

/// The focused field's fade-ins, advanced for this frame (by `Style::motion_typing`) and
/// sorted; hand them back with [`end_typing`] after painting.
pub(super) fn typing_runs(ui: &mut Ui, id: Id) -> Vec<TypedRun> {
    let motion = ui.motion(ui.style().motion_typing);
    let mut runs = std::mem::take(&mut ui.ctx.typing.runs);
    for r in &mut runs {
        r.shown = ui.ctx.anim.animate_from(id.with(("typed", r.key)).0, 0.0f32, 1.0, motion);
    }
    runs.sort_unstable_by_key(|r| r.start);
    runs
}

/// Gives the runs back to the context, dropping the ones that have fully faded in.
pub(super) fn end_typing(ui: &mut Ui, mut runs: Vec<TypedRun>) {
    runs.retain(|r| r.shown < 1.0);
    ui.ctx.typing.runs = runs;
}

/// One line of a field's text: the bytes `bytes` of `text`, starting at char `chars_from`.
pub(super) struct LineText<'s> {
    pub(super) text: &'s str,
    pub(super) bytes: (usize, usize),
    pub(super) chars_from: usize,
}

/// Paints one line of text at `pos`. Parts of it that are fresh `runs` fade in and rise
/// into place; the rest (or all of it, when no run touches the line) is one text run.
pub(super) fn paint_line(ui: &mut Ui, line: LineText, pos: Vec2, font: FontId, size: f32, color: Color, runs: &[TypedRun]) {
    /// How far below its place fresh text starts.
    const RISE: f32 = 3.0;
    let LineText { text, bytes: (sb, eb), chars_from: cs } = line;
    let s = &text[sb..eb];
    let ce = cs + s.chars().count();
    let touches = |r: &&TypedRun| r.end > cs && r.start < ce;
    if !runs.iter().any(|r| touches(&r)) {
        if !s.is_empty() {
            ui.painter().text(pos, s, font, size, color);
        }
        return;
    }
    let segment = |ui: &mut Ui, from: usize, to: usize, shown: f32| {
        if from < to {
            let (a, b) = (byte_at(s, from - cs), byte_at(s, to - cs));
            let x = ui.fonts.measure(&s[..a], font, size).x;
            let at = pos + vec2(x, RISE * (1.0 - shown));
            ui.painter().text(at, &s[a..b], font, size, color.with_alpha(color.a * shown));
        }
    };
    let mut done = cs;
    for r in runs.iter().filter(touches) {
        let (rs, re) = (r.start.max(cs), r.end.min(ce));
        segment(ui, done, rs, 1.0);
        segment(ui, rs, re, r.shown);
        done = re;
    }
    segment(ui, done, ce, 1.0);
}

/// Paints the caret of the focused field at `local` (px from `origin`), gliding there by
/// `Style::motion_caret`. Animated relative to the field so moving the field doesn't drag it.
pub(super) fn paint_caret(ui: &mut Ui, id: Id, origin: Vec2, local: Vec2, line_height: f32) {
    let motion = ui.style().motion_caret;
    let color = ui.style().accent;
    let c = ui.animate_id(id.with("caret"), local, motion);
    let x = (origin.x + c.x).round();
    let r = Rect::from_min_size(vec2(x, origin.y + c.y + 1.0), vec2(1.5, line_height - 2.0));
    ui.painter().rect(r, 0.0, color);
}

/// The focused field's caret is at `caret` (its top-left on screen): an input method may
/// compose text there (the shell is told, and puts the method's candidate list beside it).
/// What's being composed, if anything, is painted there over what follows the caret, on a
/// raised chip, underlined, with the composition's own caret; moved left as far as needed to
/// stay inside `bounds` (the field's visible part) when the caret is near its right edge.
/// True while composing: the field's own caret is hidden then.
pub(super) fn compose_at(ui: &mut Ui, caret: Vec2, line_height: f32, font: FontId, size: f32, bounds: Rect) -> bool {
    let Some(pre) = ui.ctx.preedit.take() else {
        ui.ctx.ime = Some(Rect::from_min_size(caret, vec2(1.0, line_height)));
        return false;
    };
    let st = ui.style();
    let (text_color, accent, chip) = (st.text, st.accent, st.raised);
    let w = ui.fonts.measure(&pre.text, font, size).x;
    let caret = vec2(caret.x.min(bounds.max.x - w - 1.0).max(bounds.min.x + 1.0), caret.y);
    let r = Rect::from_min_size(caret, vec2(w, line_height));
    let p = ui.painter();
    p.rect(r.expand(1.0), 3.0, chip);
    p.text(caret, &pre.text, font, size, text_color);
    p.rect(Rect::from_xywh(r.min.x, r.max.y - 1.0, w, 1.0), 0.0, text_color.with_alpha(0.8));
    if let Some((at, _)) = pre.cursor.filter(|&(at, _)| pre.text.is_char_boundary(at)) {
        let x = (caret.x + ui.fonts.measure(&pre.text[..at], font, size).x).round();
        ui.painter().rect(Rect::from_min_size(vec2(x, caret.y + 1.0), vec2(1.5, line_height - 2.0)), 0.0, accent);
    }
    ui.ctx.ime = Some(r);
    ui.ctx.preedit = Some(pre);
    true
}

/// Paints the box of a framed field: its border brightens on hover and turns accent on focus.
pub(super) fn paint_field_box(ui: &mut Ui, id: Id, rect: Rect, hovered: bool, focused: bool) {
    let hover = ui.anim_bool(id.with("hover"), hovered);
    let focus_t = ui.anim_bool(id.with("focus"), focused);
    let style = ui.style();
    let border = style.border.lerp(style.border_strong, hover).lerp(style.accent.with_alpha(0.7), focus_t);
    let (rounding, fill) = (style.rounding, style.field);
    ui.painter().rect_bordered(rect, rounding, fill, 1.0, border);
}

/// Single-line text field builder.
///
/// ```ignore
/// let r = TextEdit::new(&mut self.query).hint("Search models").icon(icons.search).trailing("214").show(ui);
/// if r.submitted { ... }
/// ```
pub struct TextEdit<'t> {
    text: &'t mut String,
    hint: &'t str,
    width: Option<f32>,
    font: FontId,
    /// Its text's size (`None`: the style's, for its font).
    size: Option<f32>,
    id: Option<Id>,
    padding_left: Option<f32>,
    icon: Option<IconId>,
    trailing: &'t str,
    frameless: bool,
    height: Option<f32>,
}

impl<'t> TextEdit<'t> {
    /// A field editing `text`, in the UI font.
    pub fn new(text: &'t mut String) -> TextEdit<'t> {
        TextEdit { text, hint: "", width: None, font: FontId::UI, size: None, id: None, padding_left: None, icon: None, trailing: "", frameless: false, height: None }
    }
    /// Placeholder shown while empty.
    pub fn hint(mut self, hint: &'t str) -> Self {
        self.hint = hint;
        self
    }
    /// Fixed width (default: fill in vertical layouts, 160 otherwise).
    pub fn width(mut self, w: f32) -> Self {
        self.width = Some(w);
        self
    }
    /// Fixed height (default: the style's field height), the text centered in it: a field
    /// standing in for a design's label takes the label's.
    pub fn height(mut self, h: f32) -> Self {
        self.height = Some(h);
        self
    }
    /// Font of the text (default [`FontId::UI`]).
    pub fn font(mut self, font: FontId) -> Self {
        self.font = font;
        self
    }
    /// The text's size in logical px (default: the style's font or mono size): a field in
    /// place of a smaller label stays its size.
    pub fn size(mut self, size: f32) -> Self {
        self.size = Some(size);
        self
    }
    /// Explicit id (keeps focus stable when surrounding widgets change).
    pub fn id(mut self, id: Id) -> Self {
        self.id = Some(id);
        self
    }
    /// Space between the left edge and the text (default 8, or room for the
    /// [`icon`](Self::icon)): e.g. for an icon the caller paints inside the field.
    pub fn padding_left(mut self, px: f32) -> Self {
        self.padding_left = Some(px);
        self
    }
    /// Leading icon in muted color, e.g. the magnifier of a search field.
    pub fn icon(mut self, icon: IconId) -> Self {
        self.icon = Some(icon);
        self
    }
    /// Faint right-aligned text after the input, e.g. the number of searchable items.
    pub fn trailing(mut self, text: &'t str) -> Self {
        self.trailing = text;
        self
    }
    /// No box or border and no outer padding: for fields that sit on a surface that
    /// already frames them (popover search rows, headers, composers).
    pub fn frameless(mut self) -> Self {
        self.frameless = true;
        self
    }

    /// Lays out and paints the field and handles this frame's input (`changed`, `submitted` on Enter).
    pub fn show(self, ui: &mut Ui) -> Response {
        /// Edge padding around a leading icon or trailing text.
        const SIDE_PAD: f32 = 10.0;
        /// Gap between the icon or trailing text and the input.
        const GAP: f32 = 8.0;
        let st = ui.style();
        let (field_h, font_size, mono_size, small_size, muted, faint) =
            (st.interact_height, st.font_size, st.mono_size, st.small_size, st.text_muted, st.text_faint);
        let h = self.height.unwrap_or(if self.frameless { field_h } else { field_h + 4.0 });
        let w = self.width.unwrap_or_else(|| if ui.is_vertical() { ui.available_width() } else { 160.0f32.min(ui.available_width().max(60.0)) });
        let rect = ui.allocate(vec2(w, h));
        let id = self.id.unwrap_or_else(|| ui.next_auto_id());
        let mut resp = ui.interact(rect, id, Sense::CLICK_AND_DRAG);
        let size = self.size.unwrap_or(if self.font == FontId::MONO { mono_size } else { font_size });

        let (pad, side) = if self.frameless { (0.0, 0.0) } else { (TEXT_PAD, SIDE_PAD) };
        let icon_size = (size + 1.0).round();
        let left = match (self.padding_left, self.icon) {
            (Some(px), _) => px,
            (None, Some(_)) => side + icon_size + GAP,
            (None, None) => pad,
        };
        let trailing_size = small_size - 1.0;
        let right = if self.trailing.is_empty() { pad } else { side + ui.text_width(self.trailing, FontId::MONO, trailing_size) + GAP };
        let inner = Rect::from_min_max(rect.min + vec2(left, 0.0), rect.max - vec2(right, 0.0));

        let (changed, submitted) = edit_text(ui, id, rect, inner, &resp, self.text, self.font, size, self.hint, !self.frameless);
        if let Some(icon) = self.icon {
            ui.paint_icon(vec2(rect.min.x + side + icon_size * 0.5, rect.center().y), icon_size, icon, muted);
        }
        if !self.trailing.is_empty() {
            let r = Rect::from_min_max(vec2(inner.max.x, rect.min.y), vec2(rect.max.x - side, rect.max.y));
            ui.paint_text(r, Align::Right, self.trailing, FontId::MONO, trailing_size, faint);
        }
        resp.changed = changed;
        resp.submitted = submitted;
        resp
    }
}

/// Default horizontal padding between a field's edge and its text.
pub(super) const TEXT_PAD: f32 = 8.0;

/// Single-line editing core: focus, caret placement, keyboard editing and painting of the
/// text inside `inner` (and of the box around `rect` when `framed`). Returns (changed, submitted).
#[allow(clippy::too_many_arguments)]
fn edit_text(
    ui: &mut Ui,
    id: Id,
    rect: Rect,
    inner: Rect,
    resp: &Response,
    text: &mut String,
    font: FontId,
    size: f32,
    hint: &str,
    framed: bool,
) -> (bool, bool) {
    let len = text.chars().count();
    let (mut st, focused) = begin_edit(ui, id, resp, len);
    let mut changed = false;
    let mut submitted = false;

    // Pointer: place caret on press, extend selection while dragging.
    if focused && (resp.pressed || resp.dragged) {
        if let Some(p) = ui.pointer_pos() {
            let idx = caret_at_x(&mut *ui.fonts, text, font, size, p.x - inner.min.x + st.scroll);
            st.move_to(idx, resp.dragged || ui.modifiers().shift);
        }
    }
    if focused && resp.double_clicked {
        st.anchor = 0;
        st.caret = len;
    }

    // Keyboard (the events are borrowed out of the input so typed text needn't be copied).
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
                    // Single line: line breaks become spaces.
                    let s: String = s.trim_end_matches(['\r', '\n']).replace("\r\n", " ").replace(['\r', '\n'], " ");
                    insert(text, &mut st, &s, &mut ui.ctx.typing);
                    changed = true;
                }
                &Event::Key { key, pressed: true } => {
                    if let Some(c) = shared_key(text, &mut st, &mut ui.ctx.typing, &mut ui.ctx.copied_text, key, m) {
                        changed |= c;
                        continue;
                    }
                    match key {
                        Key::Home | Key::Up => st.move_to(0, m.shift),
                        Key::End | Key::Down => st.move_to(text.chars().count(), m.shift),
                        Key::Enter => {
                            submitted = true;
                            ui.ctx.focus = None;
                        }
                        Key::Escape => ui.ctx.focus = None,
                        _ => {}
                    }
                }
                _ => {}
            }
            if ui.ctx.focus != Some(id) {
                break;
            }
        }
        ui.ctx.input.events = events;
    }
    let focused = ui.ctx.focus == Some(id);
    let text: &str = text;

    // Paint.
    if framed {
        paint_field_box(ui, id, rect, resp.hovered, focused);
    }
    let (text_color, hint_color, selection) = (ui.style().text, ui.style().text_muted, ui.style().selection);
    let lh = ui.fonts.line_height(font, size);
    let text_y = rect.center().y - lh * 0.5;
    let x_of = |ui: &mut Ui, text: &str, c: usize| ui.fonts.measure(&text[..byte_at(text, c)], font, size).x;
    if focused {
        // Keep the caret inside the visible part of the field.
        let caret_x = x_of(ui, text, st.caret);
        let total = ui.fonts.measure(text, font, size).x;
        if caret_x - st.scroll > inner.width() {
            st.scroll = caret_x - inner.width();
        }
        if caret_x - st.scroll < 0.0 {
            st.scroll = caret_x;
        }
        st.scroll = st.scroll.min((total - inner.width()).max(0.0)).max(0.0);
    } else {
        st.scroll = 0.0;
    }

    let clip = inner.expand(1.0).intersect(&ui.clip);
    ui.painter().push_clip(clip);
    let x0 = inner.min.x - st.scroll;
    if focused {
        let (a, b) = st.selection();
        if a != b {
            let (xa, xb) = (x_of(ui, text, a), x_of(ui, text, b));
            ui.painter().rect(Rect::from_min_max(vec2(x0 + xa, text_y), vec2(x0 + xb, text_y + lh)), 2.0, selection);
        }
    }
    if text.is_empty() {
        if !hint.is_empty() {
            ui.painter().text(vec2(x0, text_y), hint, font, size, hint_color);
        }
    } else if focused && ui.ctx.typing.fading() {
        let runs = typing_runs(ui, id);
        let line = LineText { text, bytes: (0, text.len()), chars_from: 0 };
        paint_line(ui, line, vec2(x0, text_y), font, size, text_color, &runs);
        end_typing(ui, runs);
    } else {
        ui.painter().text(vec2(x0, text_y), text, font, size, text_color);
    }
    if focused {
        // The caret glides to its new place (typing, arrows, clicks, scrolling); an input
        // method's composition shows there instead.
        let local = vec2(x_of(ui, text, st.caret) - st.scroll, 0.0);
        if !compose_at(ui, vec2(inner.min.x + local.x, text_y), lh, font, size, clip) {
            paint_caret(ui, id, vec2(inner.min.x, text_y), local, lh);
        }
    }
    ui.painter().pop_clip();

    end_edit(ui, id, st);
    (changed, submitted)
}

/// Numeric field: drag horizontally to change, click to type a value.
///
/// ```ignore
/// NumberField::new(&mut budget).prefix("$").decimals(2).speed(0.1).range(0.0, 1000.0).show(ui);
/// ```
pub struct NumberField<'v> {
    value: &'v mut f64,
    speed: f64,
    min: f64,
    max: f64,
    decimals: usize,
    prefix: &'v str,
    suffix: &'v str,
    width: Option<f32>,
}

impl<'v> NumberField<'v> {
    /// A field editing `value`: no limits, no decimals, 1 per dragged pixel.
    pub fn new(value: &'v mut f64) -> NumberField<'v> {
        NumberField { value, speed: 1.0, min: f64::NEG_INFINITY, max: f64::INFINITY, decimals: 0, prefix: "", suffix: "", width: None }
    }
    /// Value change per dragged logical pixel.
    pub fn speed(mut self, speed: f64) -> Self {
        self.speed = speed;
        self
    }
    /// Limits the value to `min..=max`, dragged or typed (default: no limits).
    pub fn range(mut self, min: f64, max: f64) -> Self {
        self.min = min;
        self.max = max;
        self
    }
    /// Digits shown after the point; values round to them (default 0).
    pub fn decimals(mut self, decimals: usize) -> Self {
        self.decimals = decimals;
        self
    }
    /// Text shown before the value ("$"); optional when typing.
    pub fn prefix(mut self, prefix: &'v str) -> Self {
        self.prefix = prefix;
        self
    }
    /// Text shown after the value ("ms"); optional when typing.
    pub fn suffix(mut self, suffix: &'v str) -> Self {
        self.suffix = suffix;
        self
    }
    /// Fixed width (default 120).
    pub fn width(mut self, w: f32) -> Self {
        self.width = Some(w);
        self
    }

    fn round(&self, v: f64) -> f64 {
        let m = 10f64.powi(self.decimals as i32);
        ((v * m).round() / m).clamp(self.min, self.max)
    }

    /// Lays out and paints the field and handles this frame's input (`changed` when the value changed).
    pub fn show(mut self, ui: &mut Ui) -> Response {
        let st = ui.style().clone();
        let w = self.width.unwrap_or(120.0);
        let rect = ui.allocate(vec2(w, st.interact_height + 4.0));
        let id = ui.next_auto_id();
        let mut resp = ui.interact(rect, id, Sense::CLICK_AND_DRAG);

        let mut editing = matches!(ui.ctx.number_edit, Some((eid, _)) if eid == id);
        if editing && ui.ctx.focus != Some(id) {
            // Focus left the field: commit what was typed.
            if let Some((_, buf)) = ui.ctx.number_edit.take() {
                resp.changed |= self.commit(&buf);
            }
            editing = false;
        }

        if editing {
            let mut buf = ui.ctx.number_edit.take().map(|(_, b)| b).unwrap_or_default();
            let inner = Rect::from_min_max(rect.min + vec2(TEXT_PAD, 0.0), rect.max - vec2(TEXT_PAD, 0.0));
            let (_, submitted) = edit_text(ui, id, rect, inner, &resp, &mut buf, FontId::MONO, st.mono_size, "", true);
            if submitted {
                resp.changed |= self.commit(&buf);
                resp.submitted = true;
            } else {
                ui.ctx.number_edit = Some((id, buf));
            }
            return resp;
        }

        if resp.drag_started {
            ui.ctx.drag_value = *self.value;
        }
        if resp.dragged {
            ui.ctx.drag_value += resp.drag_delta.x as f64 * self.speed;
            let v = self.round(ui.ctx.drag_value);
            if v != *self.value {
                *self.value = v;
                resp.changed = true;
            }
        }
        if resp.hovered || resp.dragged {
            ui.set_cursor(CursorIcon::ResizeHorizontal);
        }
        // Format into the context's reused buffer: "{prefix}{value}{suffix}", no allocation.
        let mut buf = std::mem::take(&mut ui.ctx.scratch);
        buf.clear();
        buf.push_str(self.prefix);
        let start = buf.len();
        let _ = write!(buf, "{:.*}", self.decimals, *self.value);
        let end = buf.len();
        buf.push_str(self.suffix);
        if resp.clicked {
            // Switch to typing, with everything selected.
            let formatted = &buf[start..end];
            let n = formatted.chars().count();
            ui.ctx.focus = Some(id);
            ui.ctx.edit = Some((id, EditState { anchor: 0, ..EditState::at(n) }));
            ui.ctx.number_edit = Some((id, formatted.to_string()));
            ui.request_repaint();
        }

        let hover = ui.anim_bool(id.with("hover"), resp.hovered || resp.dragged);
        let border = st.border.lerp(st.border_strong, hover);
        ui.painter().rect_bordered(rect, st.rounding, st.field, 1.0, border);
        ui.paint_text(rect, Align::Center, &buf, FontId::MONO, st.mono_size, st.text);
        ui.ctx.scratch = buf;
        resp
    }

    /// Parses typed text (prefix/suffix optional) into the value.
    fn commit(&mut self, buf: &str) -> bool {
        let s = buf.trim();
        let s = s.strip_prefix(self.prefix).unwrap_or(s);
        let s = s.strip_suffix(self.suffix).unwrap_or(s).trim();
        match s.parse::<f64>() {
            Ok(v) => {
                let v = self.round(v);
                let changed = v != *self.value;
                *self.value = v;
                changed
            }
            Err(_) => false,
        }
    }
}

impl<'a> Ui<'a> {
    /// Single-line text field filling the width (see [`TextEdit`] for options).
    pub fn text_edit(&mut self, text: &mut String) -> Response {
        TextEdit::new(text).show(self)
    }
    /// Integer-ish number field: drag to change by 1/px, click to type.
    pub fn number_field(&mut self, value: &mut f64) -> Response {
        NumberField::new(value).show(self)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ui::tests::{key, mv, press, release, text_runs, Harness};

    #[test]
    fn search_field_with_icon_and_trailing_edits_and_submits() {
        let mut h = Harness::new();
        let mut text = String::new();
        let mut submitted = 0;
        let build = |text: &mut String, submitted: &mut i32, ui: &mut Ui| {
            let r = TextEdit::new(text).hint("Search models").icon(IconId(0)).trailing("214").width(300.0).show(ui);
            if r.submitted {
                *submitted += 1;
            }
        };
        let idle = h.frame(vec![], |ui| build(&mut text, &mut submitted, ui));
        let runs: Vec<String> = text_runs(&idle).into_iter().map(|(s, _)| s).collect();
        assert_eq!(runs, ["Search models", "214"]);
        for ev in [mv(100.0, 16.0), press(100.0, 16.0), release(100.0, 16.0)] {
            h.frame(vec![ev], |ui| build(&mut text, &mut submitted, ui));
        }
        h.frame(vec![Event::Text("opus".into()), key(Key::Left), key(Key::Backspace)], |ui| build(&mut text, &mut submitted, ui));
        assert_eq!(text, "ops");
        h.frame(vec![key(Key::Enter)], |ui| build(&mut text, &mut submitted, ui));
        assert_eq!(submitted, 1);
        assert!(h.ctx.focus.is_none());
    }

    #[test]
    fn clicking_beside_the_icon_places_the_caret_in_the_text() {
        let mut h = Harness::new();
        let mut text = String::from("abcd");
        let id = Id::new("search");
        let build = |text: &mut String, ui: &mut Ui| {
            TextEdit::new(text).id(id).icon(IconId(0)).frameless().width(300.0).show(ui);
        };
        h.frame(vec![], |ui| build(&mut text, ui));
        // Frameless at font size 13.5: the icon is 15 wide plus an 8 gap, so the text
        // starts at x = 23 and chars are 6.75 wide. x = 37 is nearest the boundary after "ab".
        for ev in [mv(37.0, 10.0), press(37.0, 10.0), release(37.0, 10.0)] {
            h.frame(vec![ev], |ui| build(&mut text, ui));
        }
        h.frame(vec![Event::Text("X".into())], |ui| build(&mut text, ui));
        assert_eq!(text, "abXcd");
    }

    #[test]
    fn an_input_method_composes_at_the_caret_then_commits() {
        let mut h = Harness::new();
        let mut text = String::from("ab");
        let id = Id::new("ime");
        let build = |text: &mut String, ui: &mut Ui| {
            TextEdit::new(text).id(id).width(300.0).show(ui);
        };
        let out = h.frame(vec![], |ui| build(&mut text, ui));
        assert_eq!(out.ime, None, "no field has the keys: input methods are off");
        h.ctx.focus = Some(id);
        let out = h.frame(vec![], |ui| build(&mut text, ui));
        let caret = out.ime.expect("the focused field takes composed text");

        // Composing: shown at the caret, the text itself untouched.
        let compose = Event::Preedit { text: "ni".into(), cursor: Some((2, 2)) };
        let out = h.frame(vec![compose], |ui| build(&mut text, ui));
        assert_eq!(text, "ab");
        let shown = text_runs(&out);
        assert!(shown.iter().any(|(s, _)| s == "ni"), "{shown:?}");
        let area = out.ime.unwrap();
        assert_eq!((area.min, area.width()), (caret.min, 2.0 * 6.75), "the candidate list goes by what's composed");
        // It stays shown frame after frame until the input method says otherwise.
        let out = h.frame(vec![], |ui| build(&mut text, ui));
        assert!(text_runs(&out).iter().any(|(s, _)| s == "ni"));

        // Committed: typed, and the composition is gone.
        let commit = vec![Event::Preedit { text: String::new(), cursor: None }, Event::Text("你".into())];
        let out = h.frame(commit, |ui| build(&mut text, ui));
        assert_eq!(text, "ab你");
        assert!(!text_runs(&out).iter().any(|(s, _)| s == "ni"));

        // Focus gone: input methods off again, a stray composition dropped.
        h.ctx.focus = None;
        let out = h.frame(vec![Event::Preedit { text: "x".into(), cursor: None }], |ui| build(&mut text, ui));
        assert_eq!(out.ime, None);
        assert!(h.ctx.preedit.is_none());
    }

    #[test]
    fn a_composition_at_the_end_of_a_full_field_stays_inside_it() {
        let mut h = Harness::new();
        let mut text = "w".repeat(100);
        let id = Id::new("ime_full");
        let build = |text: &mut String, ui: &mut Ui| {
            TextEdit::new(text).id(id).width(200.0).show(ui);
        };
        h.frame(vec![], |ui| build(&mut text, ui));
        h.ctx.focus = Some(id);
        h.frame(vec![], |ui| build(&mut text, ui));
        let out = h.frame(vec![Event::Preedit { text: "nihao".into(), cursor: Some((5, 5)) }], |ui| build(&mut text, ui));
        let area = out.ime.unwrap();
        assert!(area.max.x <= 200.0, "the composition (and the candidate list beside it) stays in the field: {area:?}");
        let list = &out.draw_list;
        let x = list.commands.iter().find_map(|c| match c {
            crate::paint::Command::Text(t) if list.text_of(t) == "nihao" => Some(t.pos.x),
            _ => None,
        });
        assert_eq!(x, Some(area.min.x), "painted where the candidate list is told it is");
    }
}
