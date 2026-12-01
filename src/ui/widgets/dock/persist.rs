//! Saving a dock layout as text and loading it back (the next launch, a workspace).
//!
//! The text is an s-expression, small and readable:
//!
//! ```text
//! (dock (split h 0.25 (tabs 0 "explorer") (tabs 1 max "main.rs" "lib.rs"))
//!       (float 860 380 380 320 (tabs 0 "console")))
//! ```
//!
//! `tabs` lists the active index, `max` when the group is maximized, then the tabs' keys;
//! `split` the axis (`h` side by side, `v` stacked), the first child's share and both
//! children; `float` a floating window's x, y, width and height and its tree.

use std::collections::HashSet;
use std::fmt::{self, Write as _};

use super::tree::{Axis, DockNode, DockState, FloatingDock, NodeId, TabsNode, FLOAT_MIN};
use crate::geom::Rect;

/// Why a saved layout couldn't be read ([`DockState::load_layout`]).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct LayoutError {
    /// What was wrong.
    pub message: String,
    /// Byte offset in the text where reading stopped.
    pub offset: usize,
}

impl fmt::Display for LayoutError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "dock layout: {} (at byte {})", self.message, self.offset)
    }
}

impl std::error::Error for LayoutError {}

impl<T> DockState<T> {
    /// The layout as text for [`DockState::load_layout`]: the splits and their sizes, each
    /// group's tabs (as `key` names them) and active tab, the floating windows and where they
    /// are, and the maximized group.
    pub fn save_layout(&self, mut key: impl FnMut(&T) -> String) -> String {
        let mut out = String::from("(dock ");
        write_node(&mut out, &self.root, &mut key, self.maximized);
        for f in &self.floating {
            let r = f.rect;
            let _ = write!(out, " (float {} {} {} {} ", r.min.x, r.min.y, r.width(), r.height());
            write_node(&mut out, &f.root, &mut key, None);
            out.push(')');
        }
        out.push(')');
        out
    }

    /// A layout saved with [`DockState::save_layout`]. `tab` makes each tab from its key;
    /// `None` leaves it out (a file that's gone, say), and groups left empty collapse. The
    /// active tab of a group stays active when it's still there.
    pub fn load_layout(text: &str, mut tab: impl FnMut(&str) -> Option<T>) -> Result<DockState<T>, LayoutError> {
        let mut p = Parser { src: text, pos: 0 };
        let mut next_id = 1;
        let mut maximized = None;
        // Every tab's key, so a key repeated in the text gives one tab (two would share an id).
        let mut seen = HashSet::new();
        p.open()?;
        p.keyword("dock")?;
        let root = parse_node(&mut p, &mut tab, &mut next_id, &mut maximized, &mut seen, 0)?;
        let mut floating = Vec::new();
        loop {
            let at = p.pos;
            match p.next()? {
                Token::Close => break,
                Token::Open => {
                    p.keyword("float")?;
                    let at = p.pos;
                    let (x, y, w, h) = (p.float()?, p.float()?, p.float()?, p.float()?);
                    if ![x, y, w, h].iter().all(|v| v.is_finite()) {
                        return Err(p.error_at(at, "a window's place and size are finite numbers"));
                    }
                    let root = parse_node(&mut p, &mut tab, &mut next_id, &mut None, &mut seen, 0)?;
                    p.close()?;
                    let id = NodeId(next_id);
                    next_id += 1;
                    // No smaller than a floating window can be made (its tabs stay reachable).
                    let (w, h) = (w.max(FLOAT_MIN.x), h.max(FLOAT_MIN.y));
                    floating.push(FloatingDock { id, root, rect: Rect::from_xywh(x, y, w, h) });
                }
                _ => return Err(p.error_at(at, "expected a floating window or `)`")),
            }
        }
        p.skip_space();
        if p.pos < text.len() {
            return Err(p.error_at(p.pos, "text after the layout"));
        }
        let mut state = DockState::from_root(root, next_id);
        state.floating = floating;
        state.maximized = maximized;
        // The maximized group is the one shown: it has the focus.
        state.focused = maximized;
        state.collapse_empty();
        Ok(state)
    }
}

fn write_node<T>(out: &mut String, node: &DockNode<T>, key: &mut impl FnMut(&T) -> String, maximized: Option<NodeId>) {
    match node {
        DockNode::Tabs(t) => {
            let _ = write!(out, "(tabs {}", t.active);
            if maximized == Some(t.id) {
                out.push_str(" max");
            }
            for tab in &t.tabs {
                out.push(' ');
                write_str(out, &key(tab));
            }
            out.push(')');
        }
        DockNode::Split { axis, fraction, children } => {
            let a = match axis {
                Axis::Horizontal => 'h',
                Axis::Vertical => 'v',
            };
            let _ = write!(out, "(split {a} {fraction} ");
            write_node(out, &children[0], key, maximized);
            out.push(' ');
            write_node(out, &children[1], key, maximized);
            out.push(')');
        }
    }
}

fn write_str(out: &mut String, s: &str) {
    out.push('"');
    for c in s.chars() {
        match c {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            c => out.push(c),
        }
    }
    out.push('"');
}

/// Deepest nesting of splits a layout may have: real layouts are a few levels deep, and
/// drawing one recurses once per level.
const MAX_DEPTH: usize = 64;

fn parse_node<T>(
    p: &mut Parser,
    tab: &mut impl FnMut(&str) -> Option<T>,
    next_id: &mut u64,
    maximized: &mut Option<NodeId>,
    seen: &mut HashSet<String>,
    depth: usize,
) -> Result<DockNode<T>, LayoutError> {
    let start = p.pos;
    if depth > MAX_DEPTH {
        return Err(p.error_at(start, "splits nested too deeply"));
    }
    p.open()?;
    let at = p.pos;
    match p.word()? {
        "tabs" => {
            let active: usize = p.number()?;
            let id = NodeId(*next_id);
            *next_id += 1;
            let mut tabs = Vec::new();
            // Tabs kept before the saved active one: its index once the dropped ones are out.
            let (mut seen_here, mut before_active) = (0, 0);
            loop {
                let at = p.pos;
                match p.next()? {
                    Token::Close => break,
                    Token::Atom("max") => *maximized = Some(id),
                    Token::Str(key) => {
                        if !seen.contains(&key) {
                            if let Some(t) = tab(&key) {
                                before_active += usize::from(seen_here < active);
                                tabs.push(t);
                            }
                            seen.insert(key);
                        }
                        seen_here += 1;
                    }
                    _ => return Err(p.error_at(at, "expected a tab's key in quotes")),
                }
            }
            let active = before_active.min(tabs.len().saturating_sub(1));
            Ok(DockNode::Tabs(TabsNode { id, tabs, active }))
        }
        "split" => {
            let at_axis = p.pos;
            let axis = match p.word()? {
                "h" => Axis::Horizontal,
                "v" => Axis::Vertical,
                _ => return Err(p.error_at(at_axis, "expected `h` or `v`")),
            };
            let at_fraction = p.pos;
            let fraction = p.float()?;
            if !(0.0..=1.0).contains(&fraction) {
                return Err(p.error_at(at_fraction, "a split's share is between 0 and 1"));
            }
            let a = parse_node(p, tab, next_id, maximized, seen, depth + 1)?;
            let b = parse_node(p, tab, next_id, maximized, seen, depth + 1)?;
            p.close()?;
            Ok(DockNode::Split { axis, fraction, children: Box::new([a, b]) })
        }
        _ => Err(p.error_at(at, "expected `tabs` or `split`")),
    }
}

enum Token<'s> {
    Open,
    Close,
    Atom(&'s str),
    Str(String),
}

struct Parser<'s> {
    src: &'s str,
    pos: usize,
}

impl<'s> Parser<'s> {
    fn error_at(&self, offset: usize, message: &str) -> LayoutError {
        LayoutError { message: message.to_string(), offset }
    }

    fn skip_space(&mut self) {
        let rest = &self.src[self.pos..];
        self.pos += rest.len() - rest.trim_start().len();
    }

    fn next(&mut self) -> Result<Token<'s>, LayoutError> {
        self.skip_space();
        let start = self.pos;
        let rest = &self.src[start..];
        match rest.chars().next() {
            None => Err(self.error_at(start, "the layout ends too soon")),
            Some('(') => {
                self.pos += 1;
                Ok(Token::Open)
            }
            Some(')') => {
                self.pos += 1;
                Ok(Token::Close)
            }
            Some('"') => {
                let mut s = String::new();
                let mut chars = rest[1..].char_indices();
                while let Some((i, c)) = chars.next() {
                    match c {
                        '"' => {
                            self.pos = start + 1 + i + 1;
                            return Ok(Token::Str(s));
                        }
                        '\\' => match chars.next() {
                            Some((_, 'n')) => s.push('\n'),
                            Some((_, c)) => s.push(c),
                            None => break,
                        },
                        c => s.push(c),
                    }
                }
                Err(self.error_at(start, "a key's closing quote is missing"))
            }
            Some(_) => {
                let len = rest.find(|c: char| c.is_whitespace() || c == '(' || c == ')' || c == '"').unwrap_or(rest.len());
                self.pos += len;
                Ok(Token::Atom(&rest[..len]))
            }
        }
    }

    fn open(&mut self) -> Result<(), LayoutError> {
        let at = self.pos;
        match self.next()? {
            Token::Open => Ok(()),
            _ => Err(self.error_at(at, "expected `(`")),
        }
    }

    fn close(&mut self) -> Result<(), LayoutError> {
        let at = self.pos;
        match self.next()? {
            Token::Close => Ok(()),
            _ => Err(self.error_at(at, "expected `)`")),
        }
    }

    fn word(&mut self) -> Result<&'s str, LayoutError> {
        let at = self.pos;
        match self.next()? {
            Token::Atom(w) => Ok(w),
            _ => Err(self.error_at(at, "expected a word")),
        }
    }

    fn keyword(&mut self, word: &str) -> Result<(), LayoutError> {
        let at = self.pos;
        if self.word()? == word {
            Ok(())
        } else {
            Err(self.error_at(at, &format!("expected `{word}`")))
        }
    }

    fn number<N: std::str::FromStr>(&mut self) -> Result<N, LayoutError> {
        let at = self.pos;
        let w = self.word()?;
        w.parse::<N>().map_err(|_| self.error_at(at, "expected a number"))
    }

    fn float(&mut self) -> Result<f32, LayoutError> {
        let at = self.pos;
        let v: f32 = self.number()?;
        if v.is_finite() {
            Ok(v)
        } else {
            Err(self.error_at(at, "expected a finite number"))
        }
    }
}
