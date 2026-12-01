//! The text a [`CodeEditor`](super::code_editor::CodeEditor) edits: its lines, the
//! selection, and undo. Columns are byte offsets on a line (always on a char boundary);
//! the file's line breaks (`\n` or `\r\n`) are kept for [`CodeDocument::text`].
//!
//! Every change is a replacement of a range by some text, recorded with what it replaced,
//! so undo puts back exactly what was there. Typing runs (and runs of Backspace) gather
//! into one undo step until the caret moves elsewhere, a space or line break is typed, or
//! another kind of change comes.

/// A place in the text: a line, and a byte offset on it.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct Pos {
    /// The line, from 0.
    pub line: usize,
    /// Byte offset on the line (on a char boundary).
    pub col: usize,
}

impl Pos {
    /// The place at byte `col` of line `line`.
    pub const fn new(line: usize, col: usize) -> Pos {
        Pos { line, col }
    }
}

/// The selection: from `anchor` to `head` (the caret); empty when they're one place.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Selection {
    /// Where the selection began (stays put while it's extended).
    pub anchor: Pos,
    /// The caret: the end that moves.
    pub head: Pos,
}

impl Selection {
    /// An empty selection: the caret at `at`.
    pub const fn caret(at: Pos) -> Selection {
        Selection { anchor: at, head: at }
    }

    /// Its start and end, in order.
    pub fn range(&self) -> (Pos, Pos) {
        if self.anchor <= self.head { (self.anchor, self.head) } else { (self.head, self.anchor) }
    }

    /// Whether nothing is selected (just a caret).
    pub fn is_empty(&self) -> bool {
        self.anchor == self.head
    }
}

/// One replacement: at `at`, `removed` gave way to `inserted`.
#[derive(Clone, Debug)]
struct Edit {
    at: Pos,
    removed: String,
    inserted: String,
}

/// What kind of change a step is, for gathering runs of them into one.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Kind {
    Typing,
    Deleting,
    Other,
}

/// An undo step: its edits in the order they were made, the selection before and after.
#[derive(Clone, Debug)]
struct Step {
    edits: Vec<Edit>,
    before: Selection,
    after: Selection,
    kind: Kind,
    /// Names the text it leaves (see [`CodeDocument::checkpoint`]).
    id: u64,
}

/// The pairs typing an opener closes.
const PAIRS: [(char, char); 6] = [('(', ')'), ('[', ']'), ('{', '}'), ('"', '"'), ('\'', '\''), ('`', '`')];

/// A text being edited: its lines, the selection, and undo (see the module docs).
pub struct CodeDocument {
    lines: Vec<String>,
    crlf: bool,
    /// The selection (the caret when empty).
    pub selection: Selection,
    version: u64,
    undo: Vec<Step>,
    redo: Vec<Step>,
    /// The next change starts a new undo step.
    sealed: bool,
    /// The last id given (to a step, or to the text as read); the text as read's.
    ids: u64,
    base: u64,
    /// One level of indentation: a tab, or some spaces (as the text has it).
    indent: String,
    /// The x (px) Up and Down keep while moving through shorter lines.
    pub(super) goal_x: Option<f32>,
    /// The view's scroll offsets as last shown (y, x), for where the pointer is in the text.
    pub(super) view: (f32, f32),
    /// The last click: when, on which line, and how many in a row.
    pub(super) clicks: (f64, usize, u8),
    /// When the caret last moved (it shows steadily a moment, then blinks).
    pub(super) blink: f64,
    /// What a drag selects by (1 chars, 2 words, 3 lines: as the press that began it
    /// clicked), and the word or line it began on.
    pub(super) drag_unit: (u8, Pos, Pos),
}

impl Default for CodeDocument {
    fn default() -> CodeDocument {
        CodeDocument::new("")
    }
}

impl CodeDocument {
    /// A document holding `text`, the caret at its start, nothing to undo.
    pub fn new(text: &str) -> CodeDocument {
        let mut doc = CodeDocument {
            lines: Vec::new(),
            crlf: false,
            selection: Selection::default(),
            version: 0,
            undo: Vec::new(),
            redo: Vec::new(),
            sealed: true,
            ids: 0,
            base: 0,
            indent: "    ".into(),
            goal_x: None,
            view: (0.0, 0.0),
            clicks: (f64::NEG_INFINITY, 0, 0),
            blink: 0.0,
            drag_unit: (1, Pos::new(0, 0), Pos::new(0, 0)),
        };
        doc.reset(text);
        doc
    }

    /// Replaces the whole text, forgetting undo (a file read again); the caret stays where
    /// it was, as far as the text still goes.
    pub fn reset(&mut self, text: &str) {
        self.crlf = text.contains("\r\n");
        self.lines = split_lines(text);
        self.indent = detect_indent(&self.lines);
        self.undo.clear();
        self.redo.clear();
        self.sealed = true;
        self.version += 1;
        self.ids += 1;
        self.base = self.ids;
        self.selection = Selection { anchor: self.clamp(self.selection.anchor), head: self.clamp(self.selection.head) };
    }

    /// Replaces the whole text as one change that undo takes back (a file changed on disk
    /// while open), the caret kept where it was as far as the text still goes.
    pub fn replace_all(&mut self, text: &str) {
        let end = self.end();
        let after = Selection { anchor: self.selection.anchor, head: self.selection.head };
        self.change(vec![(Pos::default(), end, normalize(text))], after, Kind::Other);
        self.selection = Selection { anchor: self.clamp(after.anchor), head: self.clamp(after.head) };
    }

    /// The whole text, with the file's line breaks.
    pub fn text(&self) -> String {
        self.lines.join(if self.crlf { "\r\n" } else { "\n" })
    }

    /// Line `i` without its break; empty past the end.
    pub fn line(&self, i: usize) -> &str {
        self.lines.get(i).map_or("", String::as_str)
    }

    /// How many lines the text has (at least 1).
    pub fn line_count(&self) -> usize {
        self.lines.len()
    }

    /// Goes up with every change (and undo): what's derived from the text is stale when
    /// it moved.
    pub fn version(&self) -> u64 {
        self.version
    }

    /// One level of indentation as this text has it.
    pub fn indent_unit(&self) -> &str {
        &self.indent
    }

    /// Whether there's a change to undo.
    pub fn can_undo(&self) -> bool {
        !self.undo.is_empty()
    }

    /// Names the text as it is now: the name comes back when undo (or redo) does, so a file
    /// saved and then changed is told apart from one changed back. The next change starts a
    /// new undo step (typing doesn't run on into the step the name is of).
    pub fn checkpoint(&mut self) -> u64 {
        self.sealed = true;
        self.undo.last().map_or(self.base, |s| s.id)
    }

    /// The name of the text as it is now (see [`CodeDocument::checkpoint`]).
    pub fn state(&self) -> u64 {
        self.undo.last().map_or(self.base, |s| s.id)
    }

    /// Whether there's an undone change to redo.
    pub fn can_redo(&self) -> bool {
        !self.redo.is_empty()
    }

    /// The end of the text.
    pub fn end(&self) -> Pos {
        let last = self.lines.len() - 1;
        Pos::new(last, self.lines[last].len())
    }

    /// `p` moved onto the text: an existing line, a char boundary on it.
    pub fn clamp(&self, p: Pos) -> Pos {
        let line = p.line.min(self.lines.len() - 1);
        let text = &self.lines[line];
        let mut col = p.col.min(text.len());
        while !text.is_char_boundary(col) {
            col -= 1;
        }
        Pos::new(line, col)
    }

    /// The text from `a` to `b`.
    pub fn slice(&self, a: Pos, b: Pos) -> String {
        let (a, b) = if a <= b { (a, b) } else { (b, a) };
        if a.line == b.line {
            return self.lines[a.line][a.col..b.col].to_string();
        }
        let mut out = self.lines[a.line][a.col..].to_string();
        for line in &self.lines[a.line + 1..b.line] {
            out.push('\n');
            out.push_str(line);
        }
        out.push('\n');
        out.push_str(&self.lines[b.line][..b.col]);
        out
    }

    /// The text the selection covers.
    pub fn selected_text(&self) -> String {
        let (a, b) = self.selection.range();
        self.slice(a, b)
    }

    // --- Moving -------------------------------------------------------------------------

    /// Puts the caret at `p`, extending the selection when `extend`. A new run of typing
    /// starts after.
    pub fn set_caret(&mut self, p: Pos, extend: bool) {
        let p = self.clamp(p);
        self.selection = if extend { Selection { anchor: self.selection.anchor, head: p } } else { Selection::caret(p) };
        self.sealed = true;
    }

    /// Selects from `anchor` to `head` (both moved onto the text). A new run of typing starts after.
    pub fn select(&mut self, anchor: Pos, head: Pos) {
        self.selection = Selection { anchor: self.clamp(anchor), head: self.clamp(head) };
        self.sealed = true;
    }

    /// Selects the whole text.
    pub fn select_all(&mut self) {
        self.select(Pos::default(), self.end());
    }

    /// The char before `p` (the previous line's end at a line's start).
    pub fn prev(&self, p: Pos) -> Pos {
        if p.col == 0 {
            return if p.line == 0 { p } else { Pos::new(p.line - 1, self.lines[p.line - 1].len()) };
        }
        let text = &self.lines[p.line];
        Pos::new(p.line, text[..p.col].char_indices().next_back().map_or(0, |(i, _)| i))
    }

    /// The char after `p` (the next line's start at a line's end).
    pub fn next(&self, p: Pos) -> Pos {
        let text = &self.lines[p.line];
        if p.col >= text.len() {
            return if p.line + 1 >= self.lines.len() { p } else { Pos::new(p.line + 1, 0) };
        }
        Pos::new(p.line, p.col + text[p.col..].chars().next().map_or(0, char::len_utf8))
    }

    /// The start of the word before `p` (over the spaces before it), or the line before.
    pub fn word_left(&self, p: Pos) -> Pos {
        if p.col == 0 {
            return self.prev(p);
        }
        let text = &self.lines[p.line][..p.col];
        let chars: Vec<(usize, char)> = text.char_indices().collect();
        let mut i = chars.len();
        while i > 0 && chars[i - 1].1.is_whitespace() {
            i -= 1;
        }
        if i > 0 {
            let class = char_class(chars[i - 1].1);
            while i > 0 && char_class(chars[i - 1].1) == class && !chars[i - 1].1.is_whitespace() {
                i -= 1;
            }
        }
        Pos::new(p.line, chars.get(i).map_or(text.len(), |(b, _)| *b))
    }

    /// The end of the word after `p` (over the spaces before it), or the next line.
    pub fn word_right(&self, p: Pos) -> Pos {
        let text = &self.lines[p.line];
        if p.col >= text.len() {
            return self.next(p);
        }
        let rest: Vec<(usize, char)> = text[p.col..].char_indices().collect();
        let mut i = 0;
        while i < rest.len() && rest[i].1.is_whitespace() {
            i += 1;
        }
        if i < rest.len() {
            let class = char_class(rest[i].1);
            while i < rest.len() && char_class(rest[i].1) == class && !rest[i].1.is_whitespace() {
                i += 1;
            }
        }
        Pos::new(p.line, p.col + rest.get(i).map_or(text.len() - p.col, |(b, _)| *b))
    }

    /// Home: the line's first non-blank, or its very start when already there.
    pub fn home(&self, p: Pos) -> Pos {
        let text = &self.lines[p.line];
        let first = text.len() - text.trim_start().len();
        Pos::new(p.line, if p.col == first { 0 } else { first })
    }

    /// The word (or run of one kind of char) around `p`.
    pub fn word_at(&self, p: Pos) -> (Pos, Pos) {
        let text = &self.lines[p.line];
        let chars: Vec<(usize, char)> = text.char_indices().collect();
        let i = chars.iter().position(|(b, _)| *b >= p.col).unwrap_or(chars.len());
        // On a word's end, the word before it.
        let i = if i == chars.len() || (i > 0 && char_class(chars[i].1) != 0 && char_class(chars[i - 1].1) == 0) { i.saturating_sub(1) } else { i };
        let Some(&(_, c)) = chars.get(i) else { return (p, p) };
        let class = char_class(c);
        let (mut a, mut b) = (i, i + 1);
        while a > 0 && char_class(chars[a - 1].1) == class {
            a -= 1;
        }
        while b < chars.len() && char_class(chars[b].1) == class {
            b += 1;
        }
        (Pos::new(p.line, chars[a].0), Pos::new(p.line, chars.get(b).map_or(text.len(), |(o, _)| *o)))
    }

    /// The next place `query` is found after `from` (before it, going back), round the
    /// end; `None` when it's nowhere. Case matters when `case`.
    pub fn find(&self, query: &str, from: Pos, forward: bool, case: bool) -> Option<(Pos, Pos)> {
        if query.is_empty() || query.contains('\n') {
            return None;
        }
        let fold = |s: &str| if case { s.to_string() } else { s.to_lowercase() };
        let q = fold(query);
        let found = |line: usize| -> Vec<usize> {
            let text = fold(&self.lines[line]);
            // Lowercasing can change byte lengths: only same-length texts map back.
            if text.len() != self.lines[line].len() {
                return Vec::new();
            }
            text.match_indices(&q).map(|(i, _)| i).collect()
        };
        let n = self.lines.len();
        for step in 0..=n {
            let line = if forward { (from.line + step) % n } else { (from.line + n - step % n) % n };
            let hits = found(line);
            let hit = if forward {
                hits.into_iter().find(|c| step > 0 || *c >= from.col)
            } else {
                hits.into_iter().rev().find(|c| step > 0 || *c + query.len() <= from.col)
            };
            if let Some(col) = hit {
                return Some((Pos::new(line, col), Pos::new(line, col + query.len())));
            }
        }
        None
    }

    /// Every place `query` is found, in order (case matters when `case`).
    pub fn find_all(&self, query: &str, case: bool) -> Vec<(Pos, Pos)> {
        if query.is_empty() || query.contains('\n') {
            return Vec::new();
        }
        let q = if case { query.to_string() } else { query.to_lowercase() };
        let mut out = Vec::new();
        for (i, line) in self.lines.iter().enumerate() {
            let folded;
            let text = if case {
                line.as_str()
            } else {
                folded = line.to_lowercase();
                // Lowercasing can change byte lengths: only same-length texts map back.
                if folded.len() != line.len() {
                    continue;
                }
                folded.as_str()
            };
            out.extend(text.match_indices(q.as_str()).map(|(c, _)| (Pos::new(i, c), Pos::new(i, c + q.len()))));
        }
        out
    }

    // --- Changing -----------------------------------------------------------------------

    /// Makes `edits` (each a range and what replaces it, in order from the end of the text
    /// to its start so earlier places stay where they are), then sets `after`.
    fn change(&mut self, edits: Vec<(Pos, Pos, String)>, after: Selection, kind: Kind) {
        let before = self.selection;
        let mut made = Vec::with_capacity(edits.len());
        for (a, b, text) in edits {
            let removed = self.raw_replace(a, b, &text);
            made.push(Edit { at: a, removed, inserted: text });
        }
        self.redo.clear();
        let joins = !self.sealed && kind != Kind::Other && self.undo.last().is_some_and(|s| s.kind == kind && s.after == before);
        match self.undo.last_mut() {
            Some(step) if joins => {
                step.edits.extend(made);
                step.after = after;
            }
            _ => {
                self.ids += 1;
                self.undo.push(Step { edits: made, before, after, kind, id: self.ids });
            }
        }
        self.sealed = kind == Kind::Other;
        self.selection = after;
        self.goal_x = None;
    }

    /// Replaces `a..b` by `text` (no undo); returns what was there.
    fn raw_replace(&mut self, a: Pos, b: Pos, text: &str) -> String {
        let removed = self.slice(a, b);
        let head = self.lines[a.line][..a.col].to_string();
        let tail = self.lines[b.line][b.col..].to_string();
        let mut parts: Vec<String> = text.split('\n').map(str::to_string).collect();
        parts[0].insert_str(0, &head);
        parts.last_mut().expect("split yields one part at least").push_str(&tail);
        self.lines.splice(a.line..=b.line, parts);
        self.version += 1;
        removed
    }

    /// Replaces the selection by `text` (a paste: line breaks as they come).
    pub fn insert(&mut self, text: &str) {
        let text = normalize(text);
        let (a, b) = self.selection.range();
        let end = end_of(a, &text);
        self.change(vec![(a, b, text)], Selection::caret(end), Kind::Other);
    }

    /// Typed text: replaces the selection, closing brackets and quotes as they open,
    /// stepping over a closer that's already there, wrapping a selection in a pair.
    pub fn type_text(&mut self, text: &str) {
        let mut chars = text.chars();
        let (Some(c), None) = (chars.next(), chars.next()) else {
            let (a, b) = self.selection.range();
            let text = normalize(text);
            let end = end_of(a, &text);
            return self.change(vec![(a, b, text)], Selection::caret(end), Kind::Typing);
        };
        let (a, b) = self.selection.range();
        let before = self.lines[a.line][..a.col].chars().next_back();
        let after = self.lines[b.line][b.col..].chars().next();
        let pair = PAIRS.iter().find(|(open, _)| *open == c).map(|(_, close)| *close);
        let quote = matches!(c, '"' | '\'' | '`');
        // Wrapping a selection.
        if let Some(close) = pair.filter(|_| !self.selection.is_empty()) {
            let inner = self.slice(a, b);
            let start = Pos::new(a.line, a.col + c.len_utf8());
            let end = end_of(start, &inner);
            let wrapped = format!("{c}{inner}{close}");
            return self.change(vec![(a, b, wrapped)], Selection { anchor: start, head: end }, Kind::Other);
        }
        // Over a closer that's there.
        if self.selection.is_empty() && after == Some(c) && (quote || PAIRS.iter().any(|(_, close)| *close == c)) && !matches!(c, '(' | '[' | '{') {
            let next = self.next(a);
            self.selection = Selection::caret(next);
            self.sealed = true;
            return;
        }
        // A closer on a blank line goes one level out (back under its opener's line).
        let blank = self.lines[a.line][..a.col].chars().all(|ch| ch == ' ' || ch == '\t');
        if matches!(c, ')' | ']' | '}') && self.selection.is_empty() && a.col > 0 && blank {
            let lead = &self.lines[a.line][..a.col];
            let cut = if lead.ends_with('\t') { 1 } else { (a.col - 1) % self.indent.len().max(1) + 1 };
            let start = Pos::new(a.line, a.col - cut.min(a.col));
            let caret = Pos::new(a.line, start.col + 1);
            return self.change(vec![(start, a, c.to_string())], Selection::caret(caret), Kind::Typing);
        }
        let closes_here = after.is_none_or(|n| n.is_whitespace() || matches!(n, ')' | ']' | '}' | ',' | ';' | ':'));
        let quote_ok = !before.is_some_and(|p| p.is_alphanumeric() || p == '_' || p == '&' || p == '<' || p == c);
        let typed = match pair {
            Some(close) if closes_here && (!quote || quote_ok) => format!("{c}{close}"),
            _ => c.to_string(),
        };
        let caret = Pos::new(a.line, a.col + c.len_utf8());
        self.change(vec![(a, b, typed)], Selection::caret(caret), Kind::Typing);
        if c.is_whitespace() {
            self.sealed = true;
        }
    }

    /// Enter: a new line indented as this one, one level more after an opener (and the
    /// closer on its own line after, when it's right there).
    pub fn newline(&mut self) {
        let (a, b) = self.selection.range();
        let line = &self.lines[a.line];
        // Its leading blanks (as far as the caret, when the caret is in them).
        let lead = line.len() - line.trim_start_matches([' ', '\t']).len();
        let indent = line[..lead.min(a.col)].to_string();
        let before = line[..a.col].trim_end().chars().next_back();
        let after = self.lines[b.line][b.col..].chars().next();
        let opens = matches!(before, Some('(' | '[' | '{')) || (before == Some(':') && self.indent != "\t" && line.split_whitespace().next().is_some_and(|w| matches!(w, "def" | "class" | "if" | "elif" | "else:" | "for" | "while" | "with" | "try:" | "except" | "finally:")));
        let closes = matches!((before, after), (Some('('), Some(')')) | (Some('['), Some(']')) | (Some('{'), Some('}')));
        let deeper = if opens { format!("{indent}{}", self.indent) } else { indent.clone() };
        let (text, caret) = if closes {
            (format!("\n{deeper}\n{indent}"), Pos::new(a.line + 1, deeper.len()))
        } else {
            (format!("\n{deeper}"), Pos::new(a.line + 1, deeper.len()))
        };
        // On a line of blanks only, they go: the line left behind is empty.
        let from = if a.col > 0 && self.lines[a.line][..a.col].trim().is_empty() && self.lines[b.line][b.col..].trim().is_empty() { Pos::new(a.line, 0) } else { a };
        let b = if from.col == 0 && a.col > 0 { Pos::new(b.line, self.lines[b.line].len()) } else { b };
        self.change(vec![(from, b, text)], Selection::caret(caret), Kind::Other);
    }

    /// Backspace: the selection, else the char before (a whole pair just opened, an
    /// indentation level in leading blanks), or the word before when `word`.
    pub fn backspace(&mut self, word: bool) {
        if !self.selection.is_empty() {
            return self.delete_selection();
        }
        let p = self.selection.head;
        if p == Pos::default() {
            return;
        }
        let text = &self.lines[p.line];
        let start = if word {
            self.word_left(p)
        } else if p.col > 0 && text[..p.col].chars().all(|c| c == ' ') && self.indent != "\t" {
            // In leading spaces: back to the previous indentation stop.
            let unit = self.indent.len();
            Pos::new(p.line, (p.col - 1) / unit * unit)
        } else {
            self.prev(p)
        };
        let mut end = p;
        let before = text[start.col.min(p.col)..p.col].chars().next_back();
        if !word && start.line == p.line && PAIRS.iter().any(|(o, c)| Some(*o) == before && text[p.col..].starts_with(*c)) {
            end = self.next(p);
        }
        self.change(vec![(start, end, String::new())], Selection::caret(start), Kind::Deleting);
    }

    /// Delete: the selection, else the char after, or the word after when `word`.
    pub fn delete_forward(&mut self, word: bool) {
        if !self.selection.is_empty() {
            return self.delete_selection();
        }
        let p = self.selection.head;
        let end = if word { self.word_right(p) } else { self.next(p) };
        if end == p {
            return;
        }
        self.change(vec![(p, end, String::new())], Selection::caret(p), Kind::Deleting);
    }

    fn delete_selection(&mut self) {
        let (a, b) = self.selection.range();
        self.change(vec![(a, b, String::new())], Selection::caret(a), Kind::Other);
    }

    /// The lines the selection touches (not the last one when it ends at that line's start).
    fn selected_lines(&self) -> (usize, usize) {
        let (a, b) = self.selection.range();
        let last = if b.line > a.line && b.col == 0 { b.line - 1 } else { b.line };
        (a.line, last)
    }

    /// Tab: indentation in place of the selection on one line (to the next stop), or one
    /// level more on every line it touches.
    pub fn indent(&mut self) {
        let (a, b) = self.selection.range();
        if a.line == b.line {
            let text = if self.indent == "\t" {
                "\t".to_string()
            } else {
                let unit = self.indent.len();
                let col = self.lines[a.line][..a.col].chars().count();
                " ".repeat(unit - col % unit)
            };
            let end = Pos::new(a.line, a.col + text.len());
            return self.change(vec![(a, b, text)], Selection::caret(end), Kind::Typing);
        }
        let (first, last) = self.selected_lines();
        let unit = self.indent.clone();
        let edits = (first..=last).rev().filter(|l| !self.lines[*l].is_empty()).map(|l| (Pos::new(l, 0), Pos::new(l, 0), unit.clone())).collect();
        let moved = |p: Pos, lines: &Vec<String>| if p.line >= first && p.line <= last && !lines[p.line].is_empty() { Pos::new(p.line, p.col + unit.len()) } else { p };
        let after = Selection { anchor: moved(self.selection.anchor, &self.lines), head: moved(self.selection.head, &self.lines) };
        self.change(edits, after, Kind::Other);
    }

    /// Shift+Tab: one level less on every line the selection touches.
    pub fn outdent(&mut self) {
        let (first, last) = self.selected_lines();
        let unit = self.indent.len().max(1);
        let mut removed = vec![0; last - first + 1];
        let mut edits = Vec::new();
        for l in (first..=last).rev() {
            let text = &self.lines[l];
            let n = if text.starts_with('\t') { 1 } else { text.chars().take(unit).take_while(|c| *c == ' ').count() };
            if n > 0 {
                removed[l - first] = n;
                edits.push((Pos::new(l, 0), Pos::new(l, n), String::new()));
            }
        }
        if edits.is_empty() {
            return;
        }
        let moved = |p: Pos| if p.line >= first && p.line <= last { Pos::new(p.line, p.col.saturating_sub(removed[p.line - first])) } else { p };
        let after = Selection { anchor: moved(self.selection.anchor), head: moved(self.selection.head) };
        self.change(edits, after, Kind::Other);
    }

    /// Ctrl+/: comments the lines the selection touches out with `prefix` (at their common
    /// indentation), or back in when they all are.
    pub fn toggle_comment(&mut self, prefix: &str) {
        let (first, last) = self.selected_lines();
        let filled: Vec<usize> = (first..=last).filter(|l| !self.lines[*l].trim().is_empty()).collect();
        if filled.is_empty() {
            return;
        }
        let commented = filled.iter().all(|l| self.lines[*l].trim_start().starts_with(prefix));
        let mut shift = vec![0isize; last - first + 1];
        let mut edits = Vec::new();
        if commented {
            for &l in filled.iter().rev() {
                let text = &self.lines[l];
                let at = text.len() - text.trim_start().len();
                let n = prefix.len() + usize::from(text[at + prefix.len()..].starts_with(' '));
                shift[l - first] = -(n as isize);
                edits.push((Pos::new(l, at), Pos::new(l, at + n), String::new()));
            }
        } else {
            let at = filled.iter().map(|l| self.lines[*l].len() - self.lines[*l].trim_start().len()).min().unwrap_or(0);
            let text = format!("{prefix} ");
            for &l in filled.iter().rev() {
                shift[l - first] = text.len() as isize;
                edits.push((Pos::new(l, at), Pos::new(l, at), text.clone()));
            }
        }
        let moved = |p: Pos| {
            if p.line < first || p.line > last {
                return p;
            }
            Pos::new(p.line, (p.col as isize + shift[p.line - first]).max(0) as usize)
        };
        let after = Selection { anchor: moved(self.selection.anchor), head: moved(self.selection.head) };
        self.change(edits, after, Kind::Other);
        self.selection = Selection { anchor: self.clamp(self.selection.anchor), head: self.clamp(self.selection.head) };
    }

    /// Alt+Up/Down: the lines the selection touches swap places with the line above or below.
    pub fn move_lines(&mut self, up: bool) {
        let (first, last) = self.selected_lines();
        if (up && first == 0) || (!up && last + 1 >= self.lines.len()) {
            return;
        }
        let block = self.lines[first..=last].join("\n");
        let (from, to, text, shift) = if up {
            let above = self.lines[first - 1].clone();
            (Pos::new(first - 1, 0), Pos::new(last, self.lines[last].len()), format!("{block}\n{above}"), -1isize)
        } else {
            let below = self.lines[last + 1].clone();
            (Pos::new(first, 0), Pos::new(last + 1, self.lines[last + 1].len()), format!("{below}\n{block}"), 1)
        };
        let moved = |p: Pos| Pos::new((p.line as isize + shift) as usize, p.col);
        let after = Selection { anchor: moved(self.selection.anchor), head: moved(self.selection.head) };
        self.change(vec![(from, to, text)], after, Kind::Other);
    }

    /// Shift+Alt+Up/Down: a copy of the lines the selection touches, above (the selection
    /// staying on the upper copy) or below them.
    pub fn duplicate_lines(&mut self, up: bool) {
        let (first, last) = self.selected_lines();
        let block = self.lines[first..=last].join("\n");
        let end = Pos::new(last, self.lines[last].len());
        let n = (last - first + 1) as isize;
        let after = if up {
            self.selection
        } else {
            let moved = |p: Pos| Pos::new((p.line as isize + n) as usize, p.col);
            Selection { anchor: moved(self.selection.anchor), head: moved(self.selection.head) }
        };
        self.change(vec![(end, end, format!("\n{block}"))], after, Kind::Other);
    }

    /// Ctrl+Shift+K: the lines the selection touches go.
    pub fn delete_lines(&mut self) {
        let (first, last) = self.selected_lines();
        let (from, to) = if last + 1 < self.lines.len() {
            (Pos::new(first, 0), Pos::new(last + 1, 0))
        } else if first > 0 {
            (Pos::new(first - 1, self.lines[first - 1].len()), Pos::new(last, self.lines[last].len()))
        } else {
            (Pos::new(first, 0), Pos::new(last, self.lines[last].len()))
        };
        let col = self.selection.head.col;
        self.change(vec![(from, to, String::new())], Selection::caret(Pos::default()), Kind::Other);
        let line = first.min(self.lines.len() - 1);
        self.selection = Selection::caret(self.clamp(Pos::new(line, col)));
    }

    /// Ctrl+Enter (Ctrl+Shift+Enter): a new line below (above) this one, indented as it.
    pub fn open_line(&mut self, above: bool) {
        let line = self.selection.head.line;
        let text = &self.lines[line];
        let indent = text[..text.len() - text.trim_start().len()].to_string();
        if above {
            let at = Pos::new(line, 0);
            let caret = Pos::new(line, indent.len());
            self.change(vec![(at, at, format!("{indent}\n"))], Selection::caret(caret), Kind::Other);
        } else {
            let at = Pos::new(line, text.len());
            let caret = Pos::new(line + 1, indent.len());
            self.change(vec![(at, at, format!("\n{indent}"))], Selection::caret(caret), Kind::Other);
        }
    }

    /// Ctrl+X: the selection (else its whole line, break and all) goes; returns it.
    pub fn cut(&mut self) -> String {
        if self.selection.is_empty() {
            let line = self.selection.head.line;
            let text = format!("{}\n", self.lines[line]);
            self.delete_lines();
            return text;
        }
        let text = self.selected_text();
        self.delete_selection();
        text
    }

    /// Ctrl+C: the selection, else its whole line with its break.
    pub fn copy(&self) -> String {
        if self.selection.is_empty() { format!("{}\n", self.lines[self.selection.head.line]) } else { self.selected_text() }
    }

    /// Takes back the last undo step, restoring the selection from before it; false when there's none.
    pub fn undo(&mut self) -> bool {
        let Some(step) = self.undo.pop() else { return false };
        for edit in step.edits.iter().rev() {
            let end = end_of(edit.at, &edit.inserted);
            self.raw_replace(edit.at, end, &edit.removed);
        }
        self.selection = step.before;
        self.redo.push(step);
        self.sealed = true;
        true
    }

    /// Makes the last undone step again, restoring the selection from after it; false when there's none.
    pub fn redo(&mut self) -> bool {
        let Some(step) = self.redo.pop() else { return false };
        for edit in &step.edits {
            let end = end_of(edit.at, &edit.removed);
            self.raw_replace(edit.at, end, &edit.inserted);
        }
        self.selection = step.after;
        self.undo.push(step);
        self.sealed = true;
        true
    }
}

/// `text`'s lines, without their breaks (`\r\n` or `\n`); one empty line for no text.
fn split_lines(text: &str) -> Vec<String> {
    text.split('\n').map(|l| l.strip_suffix('\r').unwrap_or(l).to_string()).collect()
}

/// Line breaks as the document keeps them (`\n`).
fn normalize(text: &str) -> String {
    text.replace("\r\n", "\n").replace('\r', "\n")
}

/// Where `text` ends when it's put at `at`.
fn end_of(at: Pos, text: &str) -> Pos {
    match text.rfind('\n') {
        Some(i) => Pos::new(at.line + text.matches('\n').count(), text.len() - i - 1),
        None => Pos::new(at.line, at.col + text.len()),
    }
}

/// One level of indentation as `lines` have it: a tab when most indented lines start with
/// one, else the fewest leading spaces there are (2, 4 or 8; 4 when nothing's indented).
fn detect_indent(lines: &[String]) -> String {
    let (mut tabs, mut spaces, mut least) = (0, 0, usize::MAX);
    for line in lines.iter().take(2000) {
        if line.starts_with('\t') {
            tabs += 1;
        } else if line.starts_with(' ') && !line.trim().is_empty() {
            spaces += 1;
            let n = line.len() - line.trim_start_matches(' ').len();
            // An odd one out (a doc comment's continuation) says nothing.
            if n >= 2 {
                least = least.min(n);
            }
        }
    }
    if tabs > spaces {
        return "\t".into();
    }
    " ".repeat(if matches!(least, 2 | 3) { 2 } else { 4 })
}

/// Words, blanks and the rest: what a double click or Ctrl+Left takes in one go.
fn char_class(c: char) -> u8 {
    if c.is_alphanumeric() || c == '_' {
        0
    } else if c.is_whitespace() {
        1
    } else {
        2
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn doc_at(text: &str, line: usize, col: usize) -> CodeDocument {
        let mut doc = CodeDocument::new(text);
        doc.set_caret(Pos::new(line, col), false);
        doc
    }

    #[test]
    fn line_breaks_come_back_as_the_file_had_them() {
        let doc = CodeDocument::new("a\r\nb\r\n");
        assert_eq!((doc.line_count(), doc.line(1), doc.line(2)), (3, "b", ""));
        assert_eq!(doc.text(), "a\r\nb\r\n");
        assert_eq!(CodeDocument::new("x\ny").text(), "x\ny");
    }

    #[test]
    fn typing_gathers_into_one_undo_step_until_a_space() {
        let mut doc = doc_at("", 0, 0);
        for c in ["l", "e", "t", " ", "x"] {
            doc.type_text(c);
        }
        assert_eq!(doc.text(), "let x");
        doc.undo();
        assert_eq!(doc.text(), "let ");
        doc.undo();
        assert_eq!(doc.text(), "");
        doc.redo();
        doc.redo();
        assert_eq!((doc.text(), doc.selection.head), ("let x".to_string(), Pos::new(0, 5)));
    }

    #[test]
    fn a_closer_on_a_blank_line_goes_a_level_out() {
        let mut doc = doc_at("    if x {\n        ", 1, 8);
        doc.type_text("}");
        assert_eq!((doc.line(1), doc.selection.head), ("    }", Pos::new(1, 5)));
        // Not after words.
        let mut doc = doc_at("    a", 0, 5);
        doc.type_text(")");
        assert_eq!(doc.line(0), "    a)");
    }

    #[test]
    fn brackets_and_quotes_close_and_are_stepped_over() {
        let mut doc = doc_at("", 0, 0);
        doc.type_text("f");
        doc.type_text("(");
        assert_eq!((doc.text(), doc.selection.head.col), ("f()".to_string(), 2));
        doc.type_text("\"");
        assert_eq!(doc.text(), "f(\"\")");
        doc.type_text("\"");
        doc.type_text(")");
        assert_eq!((doc.text(), doc.selection.head.col), ("f(\"\")".to_string(), 5));
        // A lifetime's quote stays alone; a word's apostrophe too.
        let mut doc = doc_at("&", 0, 1);
        doc.type_text("'");
        assert_eq!(doc.text(), "&'");
        // Backspace in a fresh pair takes both.
        let mut doc = doc_at("x", 0, 1);
        doc.type_text("[");
        doc.backspace(false);
        assert_eq!(doc.text(), "x");
    }

    #[test]
    fn a_selection_is_wrapped_in_the_pair_typed() {
        let mut doc = CodeDocument::new("value");
        doc.select(Pos::new(0, 0), Pos::new(0, 5));
        doc.type_text("(");
        assert_eq!(doc.text(), "(value)");
        assert_eq!(doc.selection.range(), (Pos::new(0, 1), Pos::new(0, 6)));
    }

    #[test]
    fn enter_on_a_line_of_blanks_empties_it() {
        let mut doc = doc_at("    ", 0, 4);
        doc.newline();
        assert_eq!((doc.line(0), doc.line(1), doc.selection.head), ("", "    ", Pos::new(1, 4)));
    }

    #[test]
    fn enter_keeps_the_indentation_and_opens_a_block() {
        let mut doc = doc_at("    if x {}", 0, 10);
        doc.newline();
        assert_eq!(doc.text(), "    if x {\n        \n    }");
        assert_eq!(doc.selection.head, Pos::new(1, 8));
        let mut doc = doc_at("  a", 0, 3);
        doc.newline();
        assert_eq!((doc.text(), doc.selection.head), ("  a\n  ".to_string(), Pos::new(1, 2)));
    }

    #[test]
    fn tab_and_shift_tab_indent_the_lines_selected() {
        let mut doc = CodeDocument::new("a\n\nb\n");
        doc.select(Pos::new(0, 0), Pos::new(2, 1));
        doc.indent();
        assert_eq!(doc.text(), "    a\n\n    b\n");
        doc.outdent();
        assert_eq!(doc.text(), "a\n\nb\n");
        // One line: spaces to the next stop.
        let mut doc = doc_at("ab", 0, 1);
        doc.indent();
        assert_eq!(doc.text(), "a   b");
    }

    #[test]
    fn backspace_in_leading_spaces_takes_a_level() {
        let mut doc = doc_at("fn a() {\n        x\n}", 1, 8);
        doc.backspace(false);
        assert_eq!(doc.line(1), "    x");
    }

    #[test]
    fn comments_go_on_at_the_common_indentation_and_come_off() {
        let mut doc = CodeDocument::new("  a\n    b\n");
        doc.select(Pos::new(0, 0), Pos::new(1, 2));
        doc.toggle_comment("//");
        assert_eq!(doc.text(), "  // a\n  //   b\n");
        doc.toggle_comment("//");
        assert_eq!(doc.text(), "  a\n    b\n");
    }

    #[test]
    fn lines_move_duplicate_and_go() {
        let mut doc = doc_at("a\nb\nc", 1, 0);
        doc.move_lines(true);
        assert_eq!((doc.text(), doc.selection.head.line), ("b\na\nc".to_string(), 0));
        doc.duplicate_lines(false);
        assert_eq!((doc.text(), doc.selection.head.line), ("b\nb\na\nc".to_string(), 1));
        doc.delete_lines();
        assert_eq!(doc.text(), "b\na\nc");
        doc.undo();
        doc.undo();
        doc.undo();
        assert_eq!(doc.text(), "a\nb\nc");
    }

    #[test]
    fn words_and_home_move_as_an_editor_does() {
        let doc = CodeDocument::new("    let foo_bar = x.y;");
        assert_eq!(doc.word_right(Pos::new(0, 4)), Pos::new(0, 7));
        assert_eq!(doc.word_right(Pos::new(0, 7)), Pos::new(0, 15));
        assert_eq!(doc.word_left(Pos::new(0, 15)), Pos::new(0, 8));
        assert_eq!(doc.word_at(Pos::new(0, 10)), (Pos::new(0, 8), Pos::new(0, 15)));
        assert_eq!(doc.home(Pos::new(0, 10)), Pos::new(0, 4));
        assert_eq!(doc.home(Pos::new(0, 4)), Pos::new(0, 0));
    }

    #[test]
    fn find_goes_round_the_end() {
        let doc = CodeDocument::new("foo\nbar foo\nbaz");
        assert_eq!(doc.find("foo", Pos::new(0, 1), true, true), Some((Pos::new(1, 4), Pos::new(1, 7))));
        assert_eq!(doc.find("foo", Pos::new(2, 0), true, true), Some((Pos::new(0, 0), Pos::new(0, 3))));
        assert_eq!(doc.find("FOO", Pos::new(0, 0), true, false), Some((Pos::new(0, 0), Pos::new(0, 3))));
        assert_eq!(doc.find("foo", Pos::new(1, 4), false, true), Some((Pos::new(0, 0), Pos::new(0, 3))));
        assert_eq!(doc.find("nope", Pos::new(0, 0), true, true), None);
    }

    #[test]
    fn cut_and_copy_take_the_whole_line_without_a_selection() {
        let mut doc = doc_at("a\nb", 0, 1);
        assert_eq!(doc.copy(), "a\n");
        assert_eq!(doc.cut(), "a\n");
        assert_eq!(doc.text(), "b");
    }

    #[test]
    fn undo_back_to_a_checkpoint_is_the_text_it_named() {
        let mut doc = doc_at("", 0, 0);
        doc.type_text("a");
        let saved = doc.checkpoint();
        // Typing on doesn't run into the step saved.
        doc.type_text("b");
        assert_ne!(doc.state(), saved);
        doc.undo();
        assert_eq!((doc.text(), doc.state()), ("a".to_string(), saved));
        doc.undo();
        assert_ne!(doc.state(), saved);
        doc.redo();
        assert_eq!(doc.state(), saved);
    }

    #[test]
    fn indentation_follows_the_file() {
        assert_eq!(CodeDocument::new("a\n\tb").indent_unit(), "\t");
        assert_eq!(CodeDocument::new("a\n  b\n    c").indent_unit(), "  ");
        assert_eq!(CodeDocument::new("a").indent_unit(), "    ");
    }
}
