//! Painting a laid out design: effects, fills, strokes, text and icons, layer by layer.

use std::cell::Cell;

use super::layout::{wrap, PlacedNode};
use super::{Effect, Kind, Library, Node, Paint, Placed, StrokeAlign, TextAlign, TextResize};
use crate::geom::{vec2, Color, Rect, Vec2};
use crate::paint::{Corners, Fill, Transform};
use crate::ui::{TextMeasure, Ui};

/// Paints `placed` (see [`layout`](fn@super::layout)) into `ui`'s layer.
pub fn draw(ui: &mut Ui, placed: &Placed, lib: &Library) {
    let mut i = 0;
    while i < placed.nodes.len() {
        i = draw_node(ui, placed, i, lib, Tint::default(), None);
    }
}

/// Paints `placed` but its layer `later` (found as [`Placed::rect`] finds it) and what's in
/// it, for [`draw_layer`] to paint over what's drawn in between (a toast over the content
/// that goes in the design's window).
pub fn draw_except(ui: &mut Ui, placed: &Placed, lib: &Library, later: &str) {
    let skip = placed.index(later);
    let mut i = 0;
    while i < placed.nodes.len() {
        i = if Some(i) == skip { placed.nodes[i].end } else { draw_node(ui, placed, i, lib, Tint::default(), skip) };
    }
}

/// Paints `placed`'s layer `name` and what's in it, on its own (without the opacity, scale
/// or clip of the layers around it).
pub fn draw_layer(ui: &mut Ui, placed: &Placed, lib: &Library, name: &str) {
    if let Some(i) = placed.index(name) {
        draw_node(ui, placed, i, lib, Tint::default(), None);
    }
}

/// Colors a layer in an interaction state gives what's inside it: every icon, and its
/// first text (its label: a count or a shortcut beside it keeps its own color).
#[derive(Clone, Copy, Default)]
struct Tint<'a> {
    icon: Option<Color>,
    /// The label's color, and whether the label has been drawn.
    text: Option<(Color, &'a Cell<bool>)>,
}

/// Corner radii that fit `rect`, as FigCraft clamps them.
fn corners(node: &Node, rect: Rect) -> Corners {
    let max = rect.width().min(rect.height()) * 0.5;
    if matches!(node.kind, Kind::Ellipse) {
        return Corners::all(max);
    }
    Corners(node.radius.map(|r| r.min(max)))
}

fn grow(c: Corners, by: f32) -> Corners {
    Corners(c.0.map(|r| if r > 0.0 { (r + by).max(0.0) } else { 0.0 }))
}

/// Draws layer `i` and its subtree, but layer `skip`'s; returns the index after it.
fn draw_node(ui: &mut Ui, placed: &Placed, i: usize, lib: &Library, tint: Tint, skip: Option<usize>) -> usize {
    let p = &placed.nodes[i];
    let node = p.node;
    let rect = p.rect;
    let radii = corners(node, rect);
    // A layer in a state takes that state's designed look.
    let look = p.state.and_then(|state| lib.look(node.name, state));
    let label = Cell::new(false);
    let tint = Tint {
        icon: look.and_then(|l| l.icon).or(tint.icon),
        text: look.and_then(|l| l.text).map(|c| (c, &label)).or(tint.text),
    };
    let fills = look.filter(|l| !l.fills.is_empty()).map_or(p.fills, |l| l.fills);
    let stroke = look.and_then(|l| l.stroke).or(node.stroke);
    let scaled = p.scale != 1.0;
    if scaled {
        ui.painter().push_transform(Transform::scale_around(rect.center(), p.scale));
    }
    let opacity = node.opacity * p.alpha;
    let faded = opacity < 1.0;
    if faded {
        ui.painter().push_opacity(opacity);
    }

    // Text and icons always draw; a layer's own effects, fills and stroke only when it paints.
    let effects: &[Effect] = if p.paint { node.effects } else { &[] };
    for effect in effects {
        match *effect {
            Effect::DropShadow { color, offset, radius, spread } => {
                ui.painter().shadow(rect, radii, color, radius, spread, offset);
            }
            Effect::BackgroundBlur { radius } => {
                ui.painter().backdrop_blur(rect, radii, radius, Color::TRANSPARENT);
            }
            Effect::InnerShadow { .. } => {}
        }
    }

    match node.kind {
        Kind::Text(_) => {
            // The first text inside a tinted layer is its label.
            let color = tint.text.filter(|(_, drawn)| !drawn.replace(true)).map(|(color, _)| color);
            draw_text(ui, p, lib, color);
        }
        Kind::Icon { name, color } => {
            if let Some(icon) = lib.icon(name) {
                ui.painter().icon(rect, icon, tint.icon.unwrap_or(color));
            }
        }
        Kind::Frame | Kind::Rectangle | Kind::Ellipse if p.paint => {
            match p.was {
                // Turning from other fills: the old fade out as the new fade in.
                Some((old, left)) => {
                    for (paints, weight) in [(old, left), (fills, 1.0 - left)] {
                        ui.painter().push_opacity(weight);
                        paint_fills(ui, lib, paints, rect, radii);
                        ui.painter().pop_opacity();
                    }
                }
                None => paint_fills(ui, lib, fills, rect, radii),
            }
            if let Some(stroke) = stroke {
                // The border is drawn inside the rect it's given.
                let (r, c) = match stroke.align {
                    StrokeAlign::Inside => (rect, radii),
                    StrokeAlign::Center => (rect.expand(stroke.weight * 0.5), grow(radii, stroke.weight * 0.5)),
                    StrokeAlign::Outside => (rect.expand(stroke.weight), grow(radii, stroke.weight)),
                };
                if stroke.all_sides() {
                    ui.painter().rect_bordered(r, c, Color::TRANSPARENT, stroke.weight, stroke.color);
                } else {
                    // Some sides only (a rule above a row): each a line along its edge.
                    let w = stroke.weight;
                    let edges = [
                        Rect::from_min_max(r.min, vec2(r.max.x, r.min.y + w)),
                        Rect::from_min_max(vec2(r.max.x - w, r.min.y), r.max),
                        Rect::from_min_max(vec2(r.min.x, r.max.y - w), r.max),
                        Rect::from_min_max(r.min, vec2(r.min.x + w, r.max.y)),
                    ];
                    for (edge, drawn) in edges.into_iter().zip(stroke.sides) {
                        if drawn {
                            ui.painter().rect(edge, 0.0, stroke.color);
                        }
                    }
                }
            }
        }
        Kind::Frame | Kind::Rectangle | Kind::Ellipse => {}
    }

    for effect in effects {
        if let Effect::InnerShadow { color, offset, radius, spread } = *effect {
            ui.painter().inner_shadow(rect, radii, color, radius, spread, offset);
        }
    }

    if node.clip {
        ui.painter().push_clip(rect);
    }
    let mut child = i + 1;
    while child < p.end {
        child = if Some(child) == skip { placed.nodes[child].end } else { draw_node(ui, placed, child, lib, tint, skip) };
    }
    if node.clip {
        ui.painter().pop_clip();
    }
    if faded {
        ui.painter().pop_opacity();
    }
    if scaled {
        ui.painter().pop_transform();
    }
    p.end
}

fn paint_fills(ui: &mut Ui, lib: &Library, fills: &[Paint], rect: Rect, radii: Corners) {
    for paint in fills {
        match *paint {
            Paint::Solid(color) => ui.painter().rect(rect, radii, color),
            Paint::Linear { from, to, start, end } => {
                let at = |v: crate::geom::Vec2| rect.min + vec2(v.x * rect.width(), v.y * rect.height());
                ui.painter().rect(rect, radii, Fill::linear(at(from), at(to), start, end));
            }
            Paint::Image(name) => {
                if let Some(image) = lib.image(name) {
                    ui.painter().image(rect, image, radii, Color::WHITE);
                }
            }
        }
    }
}

/// One line of a text layer as it's drawn.
#[derive(Clone, Debug, PartialEq)]
pub struct TextLine {
    /// The line's text.
    pub text: String,
    /// The top left of its line box.
    pub min: Vec2,
    /// Height of its line box.
    pub height: f32,
    /// The x offset (from `min.x`) of every char boundary, letter spacing included:
    /// `text.chars().count() + 1` entries, the first 0.
    pub carets: Vec<f32>,
}

impl TextLine {
    /// The char boundary nearest `x`.
    pub fn caret_at(&self, x: f32) -> usize {
        let x = x - self.min.x;
        let mut best = 0;
        for (i, at) in self.carets.iter().enumerate() {
            if (at - x).abs() < (self.carets[best] - x).abs() {
                best = i;
            }
        }
        best
    }

    /// The rect the chars `from..to` cover.
    pub fn span(&self, from: usize, to: usize) -> Rect {
        let last = self.carets.len() - 1;
        let x = |i: usize| self.min.x + self.carets[i.min(last)];
        Rect::from_min_max(vec2(x(from), self.min.y), vec2(x(to), self.min.y + self.height))
    }
}

/// A text layer's lines as [`draw`] draws them: wrapped, aligned, each with its caret
/// offsets, for hit testing and selection. Empty for a layer that isn't text.
pub fn text_lines(fonts: &mut dyn TextMeasure, p: &PlacedNode, lib: &Library) -> Vec<TextLine> {
    let (Kind::Text(text), Some(content)) = (&p.node.kind, p.text.as_deref()) else { return Vec::new() };
    let font = lib.font(text.family, text.style);
    let lh = text.line_height.unwrap_or_else(|| fonts.line_height(font, text.size));
    let lines: Vec<String> = match text.resize {
        // Text that hugs its width wraps only where it reached its max width.
        TextResize::WidthAndHeight if p.node.max_width.is_some() => wrap(content, p.rect.width() + 0.5, font, text.size, fonts),
        TextResize::WidthAndHeight => content.split('\n').map(str::to_string).collect(),
        // Cut to nothing but the "…": no room for any of it, so none shows.
        TextResize::Truncate => {
            let line = fonts.truncate(content, font, text.size, p.rect.width());
            if line == "…" && content != "…" { Vec::new() } else { vec![line] }
        }
        TextResize::Height | TextResize::Fixed => wrap(content, p.rect.width(), font, text.size, fonts),
    };
    lines
        .into_iter()
        .enumerate()
        .map(|(n, line)| {
            let carets: Vec<f32> =
                fonts.caret_offsets(&line, font, text.size).into_iter().enumerate().map(|(i, at)| at + text.letter_spacing * i as f32).collect();
            let width = carets.last().copied().unwrap_or(0.0);
            let x = match text.align {
                TextAlign::Left => p.rect.min.x,
                TextAlign::Center => p.rect.center().x - width * 0.5,
                TextAlign::Right => p.rect.max.x - width,
            };
            TextLine { text: line, min: vec2(x, p.rect.min.y + lh * n as f32), height: lh, carets }
        })
        .collect()
}

fn draw_text(ui: &mut Ui, p: &PlacedNode, lib: &Library, tint: Option<Color>) {
    let Kind::Text(text) = p.node.kind else { return };
    let designed = p.fills.iter().find_map(|f| match f {
        Paint::Solid(c) => Some(*c),
        _ => None,
    });
    let color = tint.or(designed).unwrap_or(Color::WHITE);
    let font = lib.font(text.family, text.style);
    let natural = ui.fonts().line_height(font, text.size);
    for line in text_lines(ui.fonts(), p, lib) {
        // The font's line box sits centered in the layer's line height.
        let y = line.min.y + (line.height - natural) * 0.5;
        if text.letter_spacing == 0.0 {
            ui.painter().text(vec2(line.min.x, y), &line.text, font, text.size, color);
            continue;
        }
        // Spaced out: each char at its pen position.
        let mut buf = [0u8; 4];
        for (c, at) in line.text.chars().zip(&line.carets) {
            ui.painter().text(vec2(line.min.x + at, y), c.encode_utf8(&mut buf), font, text.size, color);
        }
    }
}
