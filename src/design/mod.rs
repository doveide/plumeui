//! Designs exported from FigCraft, laid out and drawn the way FigCraft does.
//!
//! `figgen` (the `figgen` feature's binary) turns a FigCraft layer tree, saved as the JSON
//! FigCraft's `get_node` returns, into Rust: a `static` [`Node`] tree with every number of
//! the design (auto layout, sizing, fills, strokes, radii, effects, text). [`layout()`] places
//! that tree in a rect with FigCraft's auto layout rules (fixed / hug / fill, gap, padding,
//! alignment, absolute layers and constraints) and [`draw()`] paints it. The app changes what
//! the design leaves open through a [`Bind`]: texts, visibility, and which layers it reacts
//! to, found by name in the [`Placed`] layout.

mod draw;
mod layout;
#[cfg(test)]
mod tests;
mod tween;

pub use draw::{draw, draw_except, draw_layer, text_lines, TextLine};
pub use layout::{layout, measure_at, Placed, PlacedNode};
pub use tween::tween;

use crate::assets::{IconId, ImageId};
use crate::geom::{Color, Vec2};
use crate::text::FontId;

/// How a layer sizes itself along one axis.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Sizing {
    /// Its design size.
    Fixed,
    /// Wraps its content (auto layout frames and text).
    Hug,
    /// Takes the room its auto layout parent has left.
    Fill,
}

/// The direction an auto layout stacks its children in.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Axis {
    /// Left to right (a row).
    Horizontal,
    /// Top to bottom (a column).
    Vertical,
}

/// Where an auto layout puts its children along its axis.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MainAlign {
    /// Packed at the start (left / top).
    Min,
    /// Packed in the middle.
    Center,
    /// Packed at the end (right / bottom).
    Max,
    /// The gap grows so the first and last child touch the padding.
    SpaceBetween,
}

/// Where an auto layout puts each child across its axis.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CrossAlign {
    /// At the start (top of a row, left of a column).
    Min,
    /// Centered.
    Center,
    /// At the end (bottom of a row, right of a column).
    Max,
    /// A row's children with their first text's baselines in line (others at the top).
    Baseline,
}

/// A frame's auto layout.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct AutoLayout {
    /// Row or column.
    pub axis: Axis,
    /// Space between consecutive children.
    pub gap: f32,
    /// Top, right, bottom, left.
    pub padding: [f32; 4],
    /// Placement along the axis.
    pub main: MainAlign,
    /// Placement across the axis.
    pub cross: CrossAlign,
    /// The frame's inside stroke takes up room, as if it were more padding.
    pub strokes_included: bool,
    /// A horizontal layout's children wrap onto lines this far apart when they run out of
    /// room (`None`: one line).
    pub wrap: Option<f32>,
}

/// Where a layer outside auto layout goes when its parent's size differs from the design.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Constraint {
    /// Keeps its distance to the left (top) edge.
    Min,
    /// Keeps its distance to the right (bottom) edge.
    Max,
    /// Keeps its offset from the center.
    Center,
    /// Keeps both distances: it stretches.
    Stretch,
    /// Moves and sizes in proportion.
    Scale,
}

/// One fill of a layer.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Paint {
    /// A flat color.
    Solid(Color),
    /// From `from` to `to`, both in the layer's unit box (0..1).
    Linear {
        /// Where the gradient starts.
        from: Vec2,
        /// Where it ends.
        to: Vec2,
        /// Color at `from`.
        start: Color,
        /// Color at `to`.
        end: Color,
    },
    /// An image filling the layer, by its name in the [`Library`].
    Image(&'static str),
}

/// Where a stroke sits relative to the layer's edge.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum StrokeAlign {
    /// Entirely inside the edge.
    Inside,
    /// Straddling the edge.
    Center,
    /// Entirely outside the edge.
    Outside,
}

/// A layer's border.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Stroke {
    /// Stroke color.
    pub color: Color,
    /// Thickness in px.
    pub weight: f32,
    /// Inside, centered on or outside the edge.
    pub align: StrokeAlign,
    /// The sides it's drawn on: top, right, bottom, left (a rule above a row: only the top).
    pub sides: [bool; 4],
}

impl Stroke {
    /// Drawn on every side.
    pub fn all_sides(&self) -> bool {
        self.sides == [true; 4]
    }
}

/// A shadow or blur on a layer.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Effect {
    /// A shadow cast outside the layer's shape.
    DropShadow {
        /// Shadow color.
        color: Color,
        /// Offset from the layer.
        offset: Vec2,
        /// Blur radius.
        radius: f32,
        /// Grows (or shrinks, negative) the shape before blurring.
        spread: f32,
    },
    /// A shadow inside the layer's shape, along its edges.
    InnerShadow {
        /// Shadow color.
        color: Color,
        /// Offset of the shadow.
        offset: Vec2,
        /// Blur radius.
        radius: f32,
        /// Grows the shadow inward.
        spread: f32,
    },
    /// Blurs what's behind the layer (glass).
    BackgroundBlur {
        /// Blur radius.
        radius: f32,
    },
}

/// Horizontal alignment of a text layer's lines.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TextAlign {
    /// Lines start at the left edge.
    Left,
    /// Lines are centered.
    Center,
    /// Lines end at the right edge.
    Right,
}

/// How a text layer sizes itself.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TextResize {
    /// One line as wide as the text.
    WidthAndHeight,
    /// A fixed width; lines wrap and the height follows.
    Height,
    /// A fixed box.
    Fixed,
    /// A fixed box; text that doesn't fit ends in "…".
    Truncate,
}

/// What a text layer shows and how.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Text {
    /// The designed text (a [`Bind`] may replace it).
    pub content: &'static str,
    /// Font family, looked up in the [`Library`].
    pub family: &'static str,
    /// Font style as FigCraft names it ("Regular", "Semi Bold"…).
    pub style: &'static str,
    /// Font size in px.
    pub size: f32,
    /// Px; `None`: the font's own line height.
    pub line_height: Option<f32>,
    /// Px added after every character.
    pub letter_spacing: f32,
    /// Line alignment.
    pub align: TextAlign,
    /// How the layer sizes itself to its text.
    pub resize: TextResize,
}

/// What a layer is.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Kind {
    /// A frame: a box that may lay out its children.
    Frame,
    /// A rectangle.
    Rectangle,
    /// An ellipse filling the layer's box.
    Ellipse,
    /// A text layer.
    Text(Text),
    /// A vector icon, by its name in the [`Library`], drawn in `color`.
    Icon {
        /// The icon's name in the [`Library`].
        name: &'static str,
        /// Icon color.
        color: Color,
    },
}

/// One layer of a design.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Node {
    /// Layer name, as in FigCraft: what [`Bind`] paths and [`Placed::get`] look up.
    pub name: &'static str,
    /// Frame, shape, text or icon.
    pub kind: Kind,
    /// Position in the parent and size, as designed.
    pub x: f32,
    /// See `x`.
    pub y: f32,
    /// See `x`.
    pub width: f32,
    /// See `x`.
    pub height: f32,
    /// Horizontal, vertical.
    pub sizing: [Sizing; 2],
    /// The widest it hugs to: hugging text wraps there (a chat bubble).
    pub max_width: Option<f32>,
    /// Horizontal, vertical: how it follows its parent's size outside auto layout.
    pub constraints: [Constraint; 2],
    /// The frame's auto layout, if it has one.
    pub layout: Option<AutoLayout>,
    /// Placed by its position and constraints although its parent has auto layout.
    pub absolute: bool,
    /// Shown; hidden layers take no room and aren't drawn.
    pub visible: bool,
    /// Opacity of the layer and its subtree, 0 to 1.
    pub opacity: f32,
    /// Clips its children to its bounds.
    pub clip: bool,
    /// Top-left, top-right, bottom-right, bottom-left.
    pub radius: [f32; 4],
    /// Bottom first, as FigCraft lists them.
    pub fills: &'static [Paint],
    /// Its border, if any.
    pub stroke: Option<Stroke>,
    /// Shadows and blurs.
    pub effects: &'static [Effect],
    /// Child layers, bottom first.
    pub children: &'static [Node],
}

impl Node {
    /// A frame with nothing set, for `..Node::FRAME` in generated code.
    pub const FRAME: Node = Node {
        name: "",
        kind: Kind::Frame,
        x: 0.0,
        y: 0.0,
        width: 0.0,
        height: 0.0,
        sizing: [Sizing::Fixed, Sizing::Fixed],
        max_width: None,
        constraints: [Constraint::Min, Constraint::Min],
        layout: None,
        absolute: false,
        visible: true,
        opacity: 1.0,
        clip: false,
        radius: [0.0; 4],
        fills: &[],
        stroke: None,
        effects: &[],
        children: &[],
    };

    /// The first layer named `name` in this tree, this one included.
    pub fn find(&self, name: &str) -> Option<&Node> {
        if self.name == name {
            return Some(self);
        }
        self.children.iter().find_map(|child| child.find(name))
    }
}

/// An interaction state a layer can be in.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum State {
    /// Under the pointer.
    Hover,
    /// Held down.
    Pressed,
    /// The chosen one of a set (a swatch, an option).
    Selected,
    /// Can't be used right now.
    Disabled,
    /// A toggle that's off (the block of a hidden column).
    Off,
}

/// How layers look in a [`State`], from an example designed in FigCraft: a frame named
/// `<layer name pattern> :hover`, `:pressed`, `:selected`, `:disabled` or `:off` (`*`
/// matches anything: `win/* :hover`). It applies to every layer whose name matches.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct StateLook {
    /// Layer names it applies to (`*` matches any run of characters).
    pub pattern: &'static str,
    /// The state it's the look of.
    pub state: State,
    /// Replace the layer's fills when not empty.
    pub fills: &'static [Paint],
    /// Replaces the layer's stroke when set.
    pub stroke: Option<Stroke>,
    /// Color of the layer's icons.
    pub icon: Option<Color>,
    /// Color of the layer's text.
    pub text: Option<Color>,
}

impl StateLook {
    /// Whether this look is for `state` of a layer named `name`.
    pub fn applies(&self, name: &str, state: State) -> bool {
        self.state == state && glob(self.pattern, name)
    }
}

/// `pattern` matches `name`, `*` standing for any run of characters.
fn glob(pattern: &str, name: &str) -> bool {
    match pattern.split_once('*') {
        None => pattern == name,
        Some((head, rest)) => {
            let Some(tail) = name.strip_prefix(head) else { return false };
            if rest.is_empty() {
                return true;
            }
            (0..=tail.len()).filter(|&i| tail.is_char_boundary(i)).any(|i| glob(rest, &tail[i..]))
        }
    }
}

/// What a design needs from the app: fonts by family and style, icons and images by name.
#[derive(Default)]
pub struct Library {
    fonts: Vec<(&'static str, &'static str, FontId)>,
    icons: Vec<(&'static str, IconId)>,
    images: Vec<(&'static str, ImageId)>,
    looks: Vec<&'static [StateLook]>,
}

impl Library {
    /// Nothing registered: every text in [`FontId::UI`], no icons or images.
    pub fn new() -> Library {
        Library::default()
    }

    /// `style` as FigCraft names it: "Regular", "Medium", "Semi Bold", "Bold"…
    pub fn add_font(&mut self, family: &'static str, style: &'static str, font: FontId) {
        self.fonts.push((family, style, font));
    }

    /// Registers the icon [`Kind::Icon`] layers name `name`.
    pub fn add_icon(&mut self, name: &'static str, icon: IconId) {
        self.icons.push((name, icon));
    }

    /// Registers the image [`Paint::Image`] fills name `name`.
    pub fn add_image(&mut self, name: &'static str, image: ImageId) {
        self.images.push((name, image));
    }

    /// Looks for interaction states (generated from a FigCraft states sheet); earlier
    /// looks win when several match a layer.
    pub fn add_looks(&mut self, looks: &'static [StateLook]) {
        self.looks.push(looks);
    }

    /// The look of a layer named `name` in `state`, if one was designed.
    pub fn look(&self, name: &str, state: State) -> Option<&'static StateLook> {
        self.looks.iter().flat_map(|looks| looks.iter()).find(|look| look.applies(name, state))
    }

    /// The font for `family` and `style`; the family's first font, then [`FontId::UI`],
    /// when there is none.
    pub fn font(&self, family: &str, style: &str) -> FontId {
        self.fonts
            .iter()
            .find(|(f, s, _)| *f == family && *s == style)
            .or_else(|| self.fonts.iter().find(|(f, _, _)| *f == family))
            .map_or(FontId::UI, |&(_, _, id)| id)
    }

    /// The icon registered as `name`.
    pub fn icon(&self, name: &str) -> Option<IconId> {
        self.icons.iter().find(|(n, _)| *n == name).map(|&(_, id)| id)
    }

    /// The image registered as `name`.
    pub fn image(&self, name: &str) -> Option<ImageId> {
        self.images.iter().find(|(n, _)| *n == name).map(|&(_, id)| id)
    }
}

/// What the app decides about a design while it's laid out and drawn. Layers are named by
/// their path of names from the root, `"Top strip/br/feat/gutter-debounce"`; every method
/// has a default that keeps the design as it is.
pub trait Bind {
    /// The text a text layer shows instead of the designed one.
    fn text(&mut self, path: &str) -> Option<String> {
        let _ = path;
        None
    }
    /// Shows or hides a layer.
    fn visible(&mut self, path: &str) -> Option<bool> {
        let _ = path;
        None
    }
    /// Another design to lay out and draw in a layer's place (a variant: another state of
    /// the same piece). Its layers keep the replaced layer's path.
    fn replace(&mut self, path: &str) -> Option<&'static Node> {
        let _ = path;
        None
    }
    /// Whether a layer paints its own effects, fills and stroke (its children draw either
    /// way): off for the window's own frame, which the platform draws.
    fn own_paint(&mut self, path: &str) -> bool {
        let _ = path;
        true
    }
    /// The interaction state a layer is in, drawn with the [`StateLook`] designed for it.
    fn state(&mut self, path: &str) -> Option<State> {
        let _ = path;
        None
    }
    /// Lays a layer in auto layout out `count` times in a row, as a template for a list.
    /// Instance `i` is named `<path>[i]` (its layers `<path>[i]/<name>`), so each can be
    /// bound on its own.
    fn repeat(&mut self, path: &str) -> Option<usize> {
        let _ = path;
        None
    }
    /// Other fills for a layer (a text layer's are its color), e.g. another layer's.
    fn fills(&mut self, path: &str) -> Option<&'static [Paint]> {
        let _ = path;
        None
    }
    /// Draws a layer and its subtree scaled around its center (a pop, a press), without
    /// moving anything around it.
    fn scale(&mut self, path: &str) -> Option<f32> {
        let _ = path;
        None
    }
    /// Lays a layer out this tall instead of its designed or content height (a list the
    /// app draws into); its auto layout parent makes room for it.
    fn height(&mut self, path: &str) -> Option<f32> {
        let _ = path;
        None
    }
    /// Lays a layer out this wide instead of its designed or content width (a meter's fill,
    /// a bar's share).
    fn width(&mut self, path: &str) -> Option<f32> {
        let _ = path;
        None
    }
    /// Draws a layer and its subtree this opaque (on top of the design's own opacity): an
    /// idle agent fading back.
    fn opacity(&mut self, path: &str) -> Option<f32> {
        let _ = path;
        None
    }
}

/// Keeps the design as it is.
pub struct AsDesigned;

impl Bind for AsDesigned {}
