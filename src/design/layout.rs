//! FigCraft's auto layout: fixed / hug / fill sizing, gap and padding, main and cross
//! alignment, wrapping lines, and constraints for layers outside auto layout.

use std::ops::Range;

use super::{
    AutoLayout, Axis, Bind, Constraint, CrossAlign, Kind, Library, MainAlign, Node, Paint, Sizing, State, StrokeAlign,
    Text, TextResize,
};
use crate::geom::{vec2, Rect, Vec2};
use crate::text::FontId;
use crate::ui::TextMeasure;

/// One laid out layer.
#[derive(Clone, Debug)]
pub struct PlacedNode {
    /// The design layer.
    pub node: &'static Node,
    /// Names from the root, joined with "/".
    pub path: String,
    /// Where it's drawn.
    pub rect: Rect,
    /// The text a text layer shows (the design's or the one [`Bind::text`] gave).
    pub text: Option<String>,
    /// Whether the layer paints its own effects, fills and stroke ([`Bind::own_paint`]).
    pub paint: bool,
    /// The interaction state it's drawn in ([`Bind::state`]).
    pub state: Option<State>,
    /// Its fills: the design's, or the ones [`Bind::fills`] gave.
    pub fills: &'static [Paint],
    /// Drawn scaled around its center by this ([`Bind::scale`]); 1 as designed.
    pub scale: f32,
    /// Drawn this opaque, with its subtree (a layer fading in or out: [`tween`](fn@super::tween)).
    pub alpha: f32,
    /// Fills it's turning from, and how much of them still shows ([`tween`](fn@super::tween)).
    pub was: Option<(&'static [Paint], f32)>,
    /// Index after this layer's last descendant.
    pub(super) end: usize,
}

/// A laid out design: every visible layer with its rect, parents before children.
#[derive(Clone, Debug, Default)]
pub struct Placed {
    /// The layers, in draw order.
    pub nodes: Vec<PlacedNode>,
}

impl Placed {
    /// The rect of the first layer whose path ends in `name` (a name, or the end of a
    /// path such as `"br/feat/gutter-debounce"`).
    pub fn rect(&self, name: &str) -> Option<Rect> {
        self.get(name).map(|p| p.rect)
    }

    /// The first layer whose path ends in `name` (see [`rect`](Self::rect)).
    pub fn get(&self, name: &str) -> Option<&PlacedNode> {
        self.index(name).map(|i| &self.nodes[i])
    }

    /// Where the layer [`get`](Self::get) finds is in `nodes`.
    pub fn index(&self, name: &str) -> Option<usize> {
        self.nodes.iter().position(|p| p.path == name || p.path.ends_with(&format!("/{name}")))
    }

    /// Layers whose place differs from the design by more than `tolerance` px (position
    /// in their parent, or size). Lay the design out at its own size first: then every
    /// layer should be where it was designed, so this lists what the layout gets wrong.
    pub fn mismatches(&self, tolerance: f32) -> Vec<String> {
        let mut out = Vec::new();
        let mut parents: Vec<usize> = Vec::new();
        for (i, p) in self.nodes.iter().enumerate() {
            while parents.last().is_some_and(|&parent| self.nodes[parent].end <= i) {
                parents.pop();
            }
            let origin = parents.last().map_or(p.rect.min, |&parent| self.nodes[parent].rect.min);
            let at = p.rect.min - origin;
            let node = p.node;
            let off = |a: f32, b: f32| (a - b).abs() > tolerance;
            if !parents.is_empty() && (off(at.x, node.x) || off(at.y, node.y)) {
                out.push(format!("{}: at {:.1},{:.1}, designed {:.1},{:.1}", p.path, at.x, at.y, node.x, node.y));
            }
            if off(p.rect.width(), node.width) || off(p.rect.height(), node.height) {
                out.push(format!(
                    "{}: {:.1}x{:.1}, designed {:.1}x{:.1}",
                    p.path,
                    p.rect.width(),
                    p.rect.height(),
                    node.width,
                    node.height
                ));
            }
            parents.push(i);
        }
        out
    }
}

struct Cx<'a> {
    lib: &'a Library,
    fonts: &'a mut dyn TextMeasure,
    bind: &'a mut dyn Bind,
    /// Variants sized as the layers they stand in for (their paths).
    slots: Vec<(String, [Sizing; 2])>,
    /// The most width the layer being measured may take where it goes (its parent's room),
    /// when that's known: text with a widest width wraps at this when it's less.
    room: Option<f32>,
}

/// Runs `f` with the room [`Cx::room`] says set to `room`.
fn with_room<R>(cx: &mut Cx, room: Option<f32>, f: impl FnOnce(&mut Cx) -> R) -> R {
    let was = std::mem::replace(&mut cx.room, room);
    let out = f(cx);
    cx.room = was;
    out
}

/// Lays `root` out in `rect`: the root takes `rect` whatever its sizing.
pub fn layout(
    root: &'static Node,
    rect: Rect,
    lib: &Library,
    fonts: &mut dyn TextMeasure,
    bind: &mut dyn Bind,
) -> Placed {
    let mut out = Placed::default();
    let mut cx = Cx { lib, fonts, bind, slots: Vec::new(), room: None };
    place(root, root.name.to_string(), rect, &mut cx, &mut out);
    out
}

fn child_path(parent: &str, child: &Node) -> String {
    format!("{parent}/{}", child.name)
}

fn visible(node: &Node, path: &str, cx: &mut Cx) -> bool {
    cx.bind.visible(path).unwrap_or(node.visible)
}

/// The design drawn for `child`: a variant [`Bind::replace`] gave, or `child` itself. A
/// variant takes `child`'s sizing (a pane designed at 720×772 that stands in for one
/// filling its column fills it too).
fn resolve(child: &'static Node, path: &str, cx: &mut Cx) -> &'static Node {
    let Some(variant) = cx.bind.replace(path) else { return child };
    if variant.sizing != child.sizing {
        cx.slots.push((path.to_string(), child.sizing));
    }
    variant
}

/// How `node` at `path` sizes: as the layer it stands in for does, else as designed.
fn sizing(node: &Node, path: &str, cx: &Cx) -> [Sizing; 2] {
    cx.slots.iter().find(|(p, _)| p == path).map_or(node.sizing, |(_, s)| *s)
}

/// The layers in `node`'s auto layout flow, in order: absolute and hidden ones skipped,
/// repeated ones ([`Bind::repeat`]) once per instance, as `<path>[i]`.
fn flow_children(node: &'static Node, path: &str, cx: &mut Cx) -> Vec<(&'static Node, String)> {
    let mut out = Vec::new();
    for child in node.children {
        if child.absolute {
            continue;
        }
        let base = child_path(path, child);
        let paths = match cx.bind.repeat(&base) {
            Some(count) => (0..count).map(|i| format!("{base}[{i}]")).collect(),
            None => vec![base],
        };
        for path in paths {
            let child = resolve(child, &path, cx);
            if !child.absolute && visible(child, &path, cx) {
                out.push((child, path));
            }
        }
    }
    out
}

fn text_of(text: &Text, path: &str, cx: &mut Cx) -> String {
    cx.bind.text(path).unwrap_or_else(|| text.content.to_string())
}

fn font_of(text: &Text, lib: &Library) -> FontId {
    lib.font(text.family, text.style)
}

fn line_height(text: &Text, font: FontId, fonts: &mut dyn TextMeasure) -> f32 {
    text.line_height.unwrap_or_else(|| fonts.line_height(font, text.size))
}

/// `content` broken into lines no wider than `width` (at spaces; a word wider than the
/// line stays whole). Newlines always break.
pub(super) fn wrap(content: &str, width: f32, font: FontId, size: f32, fonts: &mut dyn TextMeasure) -> Vec<String> {
    let mut lines = Vec::new();
    for paragraph in content.split('\n') {
        let mut line = String::new();
        for word in paragraph.split(' ') {
            let candidate = if line.is_empty() { word.to_string() } else { format!("{line} {word}") };
            if !line.is_empty() && fonts.measure(&candidate, font, size).x > width {
                lines.push(std::mem::take(&mut line));
                line = word.to_string();
            } else {
                line = candidate;
            }
        }
        lines.push(line);
    }
    lines
}

/// The size a text layer needs: its lines' width (or its fixed width) and their height,
/// wrapping at `width` (what it's given; its design width when unknown) when it hugs its
/// height. Text the design already holds, at its designed width, keeps its designed size:
/// FigCraft measured it with its own shaping, and measuring again here would move
/// everything after it.
fn text_size(node: &Node, text: &Text, content: &str, width: Option<f32>, cx: &mut Cx) -> Vec2 {
    let width = width.unwrap_or(node.width);
    let roomy = cx.room.is_none_or(|room| room + 0.5 >= node.width);
    if content == text.content && (width - node.width).abs() < 0.5 && roomy {
        return vec2(node.width, node.height);
    }
    let font = font_of(text, cx.lib);
    let lh = line_height(text, font, cx.fonts);
    match text.resize {
        TextResize::WidthAndHeight => {
            let spaced = |l: &str, fonts: &mut dyn TextMeasure| fonts.measure(l, font, text.size).x + text.letter_spacing * l.chars().count() as f32;
            let widest = content.split('\n').map(|l| spaced(l, cx.fonts)).fold(0.0, f32::max);
            // As wide as it may grow, or as its parent has room for when that's less.
            let most = node.max_width.map(|max| cx.room.map_or(max, |room| max.min(room)));
            match most.filter(|most| widest > *most) {
                // Wider than it may grow: it wraps there.
                Some(max) => {
                    let lines = wrap(content, max, font, text.size, cx.fonts);
                    let widest = lines.iter().map(|l| spaced(l, cx.fonts)).fold(0.0, f32::max);
                    vec2(widest.min(max), lh * lines.len() as f32)
                }
                None => vec2(widest, lh * content.split('\n').count() as f32),
            }
        }
        TextResize::Height => {
            let lines = wrap(content, width, font, text.size, cx.fonts);
            vec2(width, lh * lines.len() as f32)
        }
        TextResize::Fixed | TextResize::Truncate => vec2(node.width, node.height),
    }
}

/// The padding of `node`'s auto layout, with its inside stroke when that takes up room.
fn padding(node: &Node, al: &AutoLayout) -> [f32; 4] {
    match node.stroke {
        Some(stroke) if al.strokes_included && stroke.align == StrokeAlign::Inside => {
            let mut padding = al.padding;
            for (side, drawn) in padding.iter_mut().zip(stroke.sides) {
                if drawn {
                    *side += stroke.weight;
                }
            }
            padding
        }
        _ => al.padding,
    }
}

fn main_of(v: Vec2, axis: Axis) -> f32 {
    match axis {
        Axis::Horizontal => v.x,
        Axis::Vertical => v.y,
    }
}

fn cross_of(v: Vec2, axis: Axis) -> f32 {
    match axis {
        Axis::Horizontal => v.y,
        Axis::Vertical => v.x,
    }
}

fn along(axis: Axis, main: f32, cross: f32) -> Vec2 {
    match axis {
        Axis::Horizontal => vec2(main, cross),
        Axis::Vertical => vec2(cross, main),
    }
}

/// From `node`'s top to its first text's baseline (a frame's: as designed inside it), when
/// it has text.
fn baseline(node: &'static Node, cx: &mut Cx) -> Option<f32> {
    match &node.kind {
        Kind::Text(text) => {
            let font = font_of(text, cx.lib);
            let natural = cx.fonts.line_height(font, text.size);
            let lh = text.line_height.unwrap_or(natural);
            Some((lh - natural) * 0.5 + cx.fonts.ascent(font, text.size))
        }
        _ => node.children.iter().filter(|c| c.visible).find_map(|c| baseline(c, cx).map(|b| b + c.y)),
    }
}

/// How far down each child of a row on baselines sits, so their baselines line up (none for
/// any other layout, and for a child without text).
fn baseline_shifts(al: &AutoLayout, children: impl Iterator<Item = &'static Node>, cx: &mut Cx) -> Vec<f32> {
    if al.cross != CrossAlign::Baseline || al.axis != Axis::Horizontal {
        return vec![0.0; children.count()];
    }
    let bases: Vec<Option<f32>> = children.map(|c| baseline(c, cx)).collect();
    let lowest = bases.iter().flatten().fold(0.0, |a: f32, b| a.max(*b));
    bases.into_iter().map(|b| b.map_or(0.0, |b| lowest - b)).collect()
}

/// The size a layer takes when it hugs its content (and its design size along fixed axes),
/// given `width` when its width is known (fixed, or filling its parent): text wraps at it.
fn measure(node: &'static Node, path: &str, width: Option<f32>, cx: &mut Cx) -> Vec2 {
    let design = vec2(node.width, node.height);
    let sized = sizing(node, path, cx);
    let width = if sized[0] == Sizing::Fixed { Some(design.x) } else { width };
    let content = match (&node.kind, node.layout) {
        (Kind::Text(text), _) => {
            let content = text_of(text, path, cx);
            text_size(node, text, &content, width, cx)
        }
        (_, Some(al)) => {
            let [top, right, bottom, left] = padding(node, &al);
            let inner = width.map(|w| (w - left - right).max(0.0));
            // Hugging: as much as its parent has room for.
            let room = inner.or_else(|| cx.room.map(|r| (r - left - right).max(0.0)));
            let children = flow_children(node, path, cx);
            // Wrapped lines, at a known width: as wide as that, as tall as its lines.
            if let (Some(wrap), Some(inner)) = (al.wrap, inner) {
                let lines = wrapped(&children, &al, inner, cx);
                let heights: f32 = lines.iter().map(|(_, sizes)| sizes.iter().map(|s| s.y).fold(0.0, f32::max)).sum();
                let between = wrap * lines.len().saturating_sub(1) as f32;
                return vec2(width.unwrap_or(inner + left + right), cx.bind.height(path).unwrap_or(match sized[1] {
                    Sizing::Fixed => design.y,
                    _ => heights + between + top + bottom,
                }));
            }
            let gaps = if children.len() > 1 && al.main != MainAlign::SpaceBetween { al.gap * (children.len() - 1) as f32 } else { 0.0 };
            let sizes = flow_sizes(&children, al.axis, inner, room, gaps, cx);
            let main: f32 = sizes.iter().map(|s| main_of(*s, al.axis)).sum();
            // On baselines, a child lower down takes the row's height further.
            let shifts = baseline_shifts(&al, children.iter().map(|(c, _)| *c), cx);
            let cross = sizes.iter().zip(&shifts).map(|(s, shift)| shift + cross_of(*s, al.axis)).fold(0.0, f32::max);
            let (pad_main, pad_cross) = match al.axis {
                Axis::Horizontal => (left + right, top + bottom),
                Axis::Vertical => (top + bottom, left + right),
            };
            along(al.axis, main + gaps + pad_main, cross + pad_cross)
        }
        _ => design,
    };
    vec2(
        cx.bind.width(path).unwrap_or(match (sized[0], width) {
            (Sizing::Fixed, _) => design.x,
            (Sizing::Fill, Some(w)) => w,
            _ => node.max_width.map_or(content.x, |max| content.x.min(max)),
        }),
        cx.bind.height(path).unwrap_or(if sized[1] == Sizing::Fixed { design.y } else { content.y }),
    )
}

/// The sizes of an auto layout's flow children before fill takes the room left along the
/// main axis, with the width each gets when the layout's inner width (`inner`) is known:
/// across a vertical layout a filling child gets all of it; along a horizontal one, filling
/// children share what the others and the gaps leave. Within `room` (the inner width it can
/// have at most), a text with a widest width wraps sooner when the row would overflow.
fn flow_sizes(children: &[(&'static Node, String)], axis: Axis, inner: Option<f32>, room: Option<f32>, gaps: f32, cx: &mut Cx) -> Vec<Vec2> {
    match axis {
        Axis::Vertical => children
            .iter()
            .map(|(child, path)| {
                let width = if sizing(child, path, cx)[0] == Sizing::Fill { inner } else { None };
                with_room(cx, room, |cx| child_size(child, path, width, cx))
            })
            .collect(),
        Axis::Horizontal => {
            let mut sizes: Vec<Option<Vec2>> = children
                .iter()
                .map(|(child, path)| (sizing(child, path, cx)[0] != Sizing::Fill).then(|| with_room(cx, room, |cx| child_size(child, path, None, cx))))
                .collect();
            // Wider than the room: texts that may wrap give up what's over, in turn.
            if let Some(room) = room {
                let mut over = sizes.iter().flatten().map(|s| s.x).sum::<f32>() + gaps - room;
                for ((child, path), size) in children.iter().zip(&mut sizes) {
                    let Some(was) = size.filter(|_| over > 0.5 && child.max_width.is_some() && matches!(child.kind, Kind::Text(_))) else { continue };
                    let now = with_room(cx, Some((was.x - over).max(0.0)), |cx| child_size(child, path, None, cx));
                    over -= was.x - now.x;
                    *size = Some(now);
                }
            }
            let taken: f32 = sizes.iter().flatten().map(|s| s.x).sum();
            let fills = sizes.iter().filter(|s| s.is_none()).count();
            let share = inner.map(|w| ((w - taken - gaps) / fills.max(1) as f32).max(0.0));
            for ((child, path), size) in children.iter().zip(&mut sizes) {
                if size.is_none() {
                    *size = Some(child_size(child, path, share, cx));
                }
            }
            sizes.into_iter().map(|s| s.unwrap_or(Vec2::ZERO)).collect()
        }
    }
}

/// A wrapping layout `inner` wide: its children, line by line (their indices), with their
/// sizes. Children go on a line in order while they fit, a filling one as wide as its
/// content (its designed width without auto layout); then filling ones share what the line
/// leaves.
fn wrapped(children: &[(&'static Node, String)], al: &AutoLayout, inner: f32, cx: &mut Cx) -> Vec<(Range<usize>, Vec<Vec2>)> {
    let filling: Vec<bool> = children.iter().map(|(child, path)| sizing(child, path, cx)[0] == Sizing::Fill).collect();
    let fills = |i: usize| filling[i];
    let bases: Vec<f32> = (0..children.len()).map(|i| child_size(children[i].0, &children[i].1, None, cx).x).collect();
    let mut lines = Vec::new();
    let (mut start, mut used) = (0, 0.0);
    for (i, base) in bases.iter().enumerate() {
        if i > start && used + al.gap + base > inner + 0.5 {
            lines.push(start..i);
            (start, used) = (i, *base);
        } else {
            used += if i == start { *base } else { al.gap + base };
        }
    }
    if start < bases.len() {
        lines.push(start..bases.len());
    }
    lines
        .into_iter()
        .map(|line| {
            let fixed: f32 = line.clone().filter(|i| !fills(*i)).map(|i| bases[i]).sum();
            let filling = line.clone().filter(|i| fills(*i)).count().max(1);
            let share = ((inner - fixed - al.gap * (line.len() - 1) as f32) / filling as f32).max(0.0);
            let sizes = line
                .clone()
                .map(|i| {
                    let (child, path) = &children[i];
                    child_size(child, path, fills(i).then_some(share), cx)
                })
                .collect();
            (line, sizes)
        })
        .collect()
}

/// A child's size before fill takes the room left: fixed axes keep the design size, hug
/// and fill axes their content's (wrapping at `width` when that's known).
fn child_size(node: &'static Node, path: &str, width: Option<f32>, cx: &mut Cx) -> Vec2 {
    let hugs = node.sizing.iter().any(|s| *s != Sizing::Fixed);
    if hugs {
        measure(node, path, width, cx)
    } else {
        vec2(cx.bind.width(path).unwrap_or(node.width), cx.bind.height(path).unwrap_or(node.height))
    }
}

/// Where a layer outside auto layout goes in `parent` (laid out at `parent_size`, designed
/// at `design_parent`), from its design position, size and constraints.
fn constrained(node: &Node, size: Vec2, parent: Rect, design_parent: Vec2) -> Rect {
    let axis = |pos: f32, len: f32, parent_len: f32, design_len: f32, c: Constraint| -> (f32, f32) {
        let delta = parent_len - design_len;
        match c {
            Constraint::Min => (pos, len),
            Constraint::Max => (pos + delta, len),
            Constraint::Center => (pos + delta * 0.5, len),
            Constraint::Stretch => (pos, len + delta),
            Constraint::Scale => {
                let k = if design_len > 0.0 { parent_len / design_len } else { 1.0 };
                (pos * k, len * k)
            }
        }
    };
    let (x, w) = axis(node.x, size.x, parent.width(), design_parent.x, node.constraints[0]);
    let (y, h) = axis(node.y, size.y, parent.height(), design_parent.y, node.constraints[1]);
    Rect::from_min_size(parent.min + vec2(x, y), vec2(w, h))
}

fn place(node: &'static Node, path: String, rect: Rect, cx: &mut Cx, out: &mut Placed) {
    let text = match &node.kind {
        Kind::Text(text) => Some(text_of(text, &path, cx)),
        _ => None,
    };
    let index = out.nodes.len();
    let paint = cx.bind.own_paint(&path);
    let state = cx.bind.state(&path);
    let fills = cx.bind.fills(&path).unwrap_or(node.fills);
    let scale = cx.bind.scale(&path).unwrap_or(1.0);
    let alpha = cx.bind.opacity(&path).unwrap_or(1.0);
    out.nodes.push(PlacedNode { node, path: path.clone(), rect, text, paint, state, fills, scale, alpha, was: None, end: 0 });

    let design_size = vec2(node.width, node.height);
    match node.layout {
        Some(al) => {
            let [top, right, bottom, left] = padding(node, &al);
            let inner = Rect::from_min_max(rect.min + vec2(left, top), rect.max - vec2(right, bottom));
            let inner_main = main_of(inner.size(), al.axis);
            let inner_cross = cross_of(inner.size(), al.axis);

            // Sizes along the main axis; fill children get theirs from what is left. Text
            // wraps at the width each child gets.
            let children = flow_children(node, &path, cx);
            if let Some(wrap) = al.wrap {
                place_wrapped(children, &al, inner, wrap, cx, out);
                place_absolute(node, &path, rect, cx, out);
                out.nodes[index].end = out.nodes.len();
                return;
            }
            let n = children.len();
            let base_gaps = if n > 1 { al.gap * (n - 1) as f32 } else { 0.0 };
            let sizes = flow_sizes(&children, al.axis, Some(inner.width()), Some(inner.width()), base_gaps, cx);
            let mut flow: Vec<(&'static Node, String, Option<f32>, Vec2)> = Vec::new();
            for ((child, child_path), size) in children.into_iter().zip(sizes) {
                let main_sizing = match al.axis {
                    Axis::Horizontal => sizing(child, &child_path, cx)[0],
                    Axis::Vertical => sizing(child, &child_path, cx)[1],
                };
                let main = (main_sizing != Sizing::Fill).then(|| main_of(size, al.axis));
                flow.push((child, child_path, main, size));
            }
            // Along a row, a filling text that's cut short (a pane's title) takes no more than
            // its words while another filling layer is there to take the rest, and is cut
            // short once they don't fit; a lone one takes it all (a right-aligned hint).
            if al.axis == Axis::Horizontal {
                let words = |f: &(&'static Node, String, Option<f32>, Vec2)| matches!(&f.0.kind, Kind::Text(t) if t.resize == TextResize::Truncate) && f.2.is_none();
                if flow.iter().any(|f| f.2.is_none() && !words(f)) {
                    let mut room = inner_main - base_gaps - flow.iter().filter_map(|f| f.2).sum::<f32>();
                    for f in flow.iter_mut() {
                        let Kind::Text(text) = &f.0.kind else { continue };
                        if !words(f) {
                            continue;
                        }
                        let content = text_of(text, &f.1, cx);
                        let line = content.lines().next().unwrap_or_default();
                        let wide = cx.fonts.measure(line, font_of(text, cx.lib), text.size).x + text.letter_spacing * line.chars().count() as f32;
                        let main = wide.ceil().min(room.max(0.0));
                        room -= main;
                        f.2 = Some(main);
                    }
                }
            }
            let fixed: f32 = flow.iter().filter_map(|f| f.2).sum();
            let fills = flow.iter().filter(|f| f.2.is_none()).count();
            let fill_each = if fills > 0 { ((inner_main - fixed - base_gaps) / fills as f32).max(0.0) } else { 0.0 };
            let used = fixed + fill_each * fills as f32;
            let (gap, mut cursor) = match al.main {
                MainAlign::SpaceBetween if n > 1 => (((inner_main - used) / (n - 1) as f32).max(0.0), 0.0),
                _ => {
                    let free = (inner_main - used - base_gaps).max(0.0);
                    let start = match al.main {
                        MainAlign::Min | MainAlign::SpaceBetween => 0.0,
                        MainAlign::Center => free * 0.5,
                        MainAlign::Max => free,
                    };
                    (al.gap, start)
                }
            };
            let shifts = baseline_shifts(&al, flow.iter().map(|f| f.0), cx);
            for ((child, child_path, main, size), shift) in flow.into_iter().zip(shifts) {
                let main = main.unwrap_or(fill_each);
                let cross_sizing = match al.axis {
                    Axis::Horizontal => sizing(child, &child_path, cx)[1],
                    Axis::Vertical => sizing(child, &child_path, cx)[0],
                };
                let cross = if cross_sizing == Sizing::Fill { inner_cross } else { cross_of(size, al.axis) };
                let cross_pos = match al.cross {
                    CrossAlign::Min => 0.0,
                    CrossAlign::Center => (inner_cross - cross) * 0.5,
                    CrossAlign::Max => inner_cross - cross,
                    CrossAlign::Baseline => shift,
                };
                let min = inner.min + along(al.axis, cursor, cross_pos);
                place(child, child_path, Rect::from_min_size(min, along(al.axis, main, cross)), cx, out);
                cursor += main + gap;
            }
            place_absolute(node, &path, rect, cx, out);
        }
        None => {
            for at in node.children {
                let child_path = child_path(&path, at);
                if !visible(at, &child_path, cx) {
                    continue;
                }
                let child = resolve(at, &child_path, cx);
                let size = child_size(child, &child_path, None, cx);
                let r = constrained(at, size, rect, design_size);
                place(child, child_path, r, cx, out);
            }
        }
    }
    out.nodes[index].end = out.nodes.len();
}

/// A layout's absolute children, where their constraints put them in `rect`.
fn place_absolute(node: &'static Node, path: &str, rect: Rect, cx: &mut Cx, out: &mut Placed) {
    let design_size = vec2(node.width, node.height);
    for at in node.children.iter().filter(|c| c.absolute) {
        let child_path = child_path(path, at);
        if !visible(at, &child_path, cx) {
            continue;
        }
        let child = resolve(at, &child_path, cx);
        let size = child_size(child, &child_path, None, cx);
        // A variant goes where the layer it stands in for was designed.
        let r = constrained(at, size, rect, design_size);
        place(child, child_path, r, cx, out);
    }
}

/// A wrapping layout's children in `inner`, line under line `wrap` apart, each line placed
/// along it as the layout aligns (from the start, centered or to the end), its children
/// lined up across it as the layout says.
fn place_wrapped(children: Vec<(&'static Node, String)>, al: &AutoLayout, inner: Rect, wrap: f32, cx: &mut Cx, out: &mut Placed) {
    let mut y = inner.min.y;
    for (line, sizes) in wrapped(&children, al, inner.width(), cx) {
        let height = sizes.iter().map(|s| s.y).fold(0.0, f32::max);
        let used = sizes.iter().map(|s| s.x).sum::<f32>() + al.gap * sizes.len().saturating_sub(1) as f32;
        let free = (inner.width() - used).max(0.0);
        let mut x = inner.min.x
            + match al.main {
                MainAlign::Center => free * 0.5,
                MainAlign::Max => free,
                MainAlign::Min | MainAlign::SpaceBetween => 0.0,
            };
        for (i, size) in line.zip(sizes) {
            let (child, child_path) = &children[i];
            let h = if sizing(child, child_path, cx)[1] == Sizing::Fill { height } else { size.y };
            let dy = match al.cross {
                CrossAlign::Center => (height - h) * 0.5,
                CrossAlign::Max => height - h,
                CrossAlign::Min | CrossAlign::Baseline => 0.0,
            };
            place(child, child_path.clone(), Rect::from_min_size(vec2(x, y + dy), vec2(size.x, h)), cx, out);
            x += size.x + al.gap;
        }
        y += height + wrap;
    }
}

/// The size `root` takes laid out `width` wide: its height when it hugs its content (a
/// chat message, a list row), with text wrapped at that width.
pub fn measure_at(root: &'static Node, width: f32, lib: &Library, fonts: &mut dyn TextMeasure, bind: &mut dyn Bind) -> Vec2 {
    let mut cx = Cx { lib, fonts, bind, slots: Vec::new(), room: None };
    measure(root, root.name, Some(width), &mut cx)
}
