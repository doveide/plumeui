//! The draw list: the only contract between the UI layer and the renderer.
//!
//! Commands are painted strictly in submission order (painter's algorithm).
//! All coordinates are logical pixels; the renderer applies the DPI scale and
//! the active [`Transform`] stack.
//!
//! Variable-size payloads (text, stroke points) live in per-list arenas and
//! commands refer to them by range, so building a frame does no per-command
//! heap allocation once the list's buffers have warmed up (call [`DrawList::clear`]
//! and reuse the list every frame).

use std::ops::Range;

use crate::assets::{IconId, ImageId};
use crate::geom::{Color, Rect, Vec2};
use crate::text::FontId;

/// Per-corner radii: top-left, top-right, bottom-right, bottom-left.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Corners(pub [f32; 4]);

impl Corners {
    /// Square corners.
    pub const ZERO: Corners = Corners([0.0; 4]);
    /// Every corner `r`.
    pub const fn all(r: f32) -> Corners {
        Corners([r; 4])
    }
    /// Top corners `r`, bottom ones square.
    pub const fn top(r: f32) -> Corners {
        Corners([r, r, 0.0, 0.0])
    }
    /// Bottom corners `r`, top ones square.
    pub const fn bottom(r: f32) -> Corners {
        Corners([0.0, 0.0, r, r])
    }
}

impl From<f32> for Corners {
    fn from(r: f32) -> Corners {
        Corners::all(r)
    }
}

/// Up to 4 gradient stops, `offset` in 0..=1 ascending. Fixed size: no allocation.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Stops {
    /// `(offset, color)` pairs; entries past `len` repeat the last stop.
    pub stops: [(f32, Color); 4],
    /// Number of stops used (1 to 4).
    pub len: u8,
}

impl Stops {
    /// `start` at 0, `end` at 1.
    pub fn two(start: Color, end: Color) -> Stops {
        Stops { stops: [(0.0, start), (1.0, end), (1.0, end), (1.0, end)], len: 2 }
    }
    /// Panics if `stops` is empty or longer than 4.
    pub fn new(stops: &[(f32, Color)]) -> Stops {
        assert!(!stops.is_empty() && stops.len() <= 4, "1..=4 gradient stops supported");
        let last = *stops.last().unwrap();
        let mut out = [last; 4];
        out[..stops.len()].copy_from_slice(stops);
        Stops { stops: out, len: stops.len() as u8 }
    }
    /// The stops used.
    pub fn as_slice(&self) -> &[(f32, Color)] {
        &self.stops[..self.len as usize]
    }
}

/// How a shape's interior is painted. Gradients are interpolated in linear
/// space and dithered by the renderer to avoid banding.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Fill {
    /// One color.
    Solid(Color),
    /// Linear gradient between two points in logical pixels.
    Linear {
        /// Where offset 0 is.
        from: Vec2,
        /// Where offset 1 is.
        to: Vec2,
        /// The gradient.
        stops: Stops,
    },
    /// Radial gradient: offset 0 at `center`, 1 at `radius`.
    Radial {
        /// Where offset 0 is.
        center: Vec2,
        /// Distance of offset 1 from `center`.
        radius: f32,
        /// The gradient.
        stops: Stops,
    },
    /// Conic (angular) gradient around `center` starting at `angle` radians (0 = +x, clockwise).
    Conic {
        /// The point it turns around.
        center: Vec2,
        /// Where offset 0 is, in radians.
        angle: f32,
        /// The gradient.
        stops: Stops,
    },
}

impl Fill {
    /// Two-color linear gradient from `start` at `from` to `end` at `to`.
    pub fn linear(from: Vec2, to: Vec2, start: Color, end: Color) -> Fill {
        Fill::Linear { from, to, stops: Stops::two(start, end) }
    }
    /// Two-color radial gradient from `inner` at `center` to `outer` at `radius`.
    pub fn radial(center: Vec2, radius: f32, inner: Color, outer: Color) -> Fill {
        Fill::Radial { center, radius, stops: Stops::two(inner, outer) }
    }
    /// A shimmer's light band over `rect` at `t` (0 to 1) of its sweep: diagonal, from
    /// before the top-left to past the bottom-right, fading a little as it goes (paint it
    /// over what shimmers, in its shape).
    pub fn shimmer(rect: Rect, t: f32) -> Fill {
        const HALF_WIDTH: f32 = 7.0;
        let dir = Vec2 { x: std::f32::consts::FRAC_1_SQRT_2, y: std::f32::consts::FRAC_1_SQRT_2 };
        let diagonal = rect.width().max(rect.height()) * std::f32::consts::SQRT_2;
        // Fully before the rect at 0 and past it at 1, so the band enters and leaves.
        let center = rect.min + dir * ((-0.4 + 1.8 * t) * diagonal);
        let half = dir * HALF_WIDTH;
        let peak = Color::WHITE.with_alpha(0.55 * (1.0 - 0.5 * t));
        let clear = Color::WHITE.with_alpha(0.0);
        Fill::Linear { from: center - half, to: center + half, stops: Stops::new(&[(0.0, clear), (0.5, peak), (1.0, clear)]) }
    }
}

impl From<Color> for Fill {
    fn from(c: Color) -> Fill {
        Fill::Solid(c)
    }
}

/// Rounded rectangle with optional inner border (border is drawn inside `rect`).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct RectShape {
    /// The rectangle (logical px).
    pub rect: Rect,
    /// Corner radii.
    pub corners: Corners,
    /// Interior paint.
    pub fill: Fill,
    /// Border thickness, inside `rect` (0 = none).
    pub border_width: f32,
    /// Border color.
    pub border_color: Color,
}

/// Analytic gaussian shadow of a rounded rect. Cheap (no offscreen pass), so prefer it
/// over [`Effect`] shadows/glows when the shape is a rounded rect.
/// Drop shadow: offset + dark color. Rect glow: no offset + bright color.
/// As `Command::InnerShadow` it is painted inside the rect instead (inset shadow).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ShadowShape {
    /// The rect casting the shadow.
    pub rect: Rect,
    /// Its corner radii.
    pub corners: Corners,
    /// Shadow color.
    pub color: Color,
    /// Gaussian blur radius (≈ 2 sigma) in logical px.
    pub blur: f32,
    /// Grows the shape before blurring (shrinks the hole for inner shadows).
    pub spread: f32,
    /// Shadow offset from `rect` (logical px).
    pub offset: Vec2,
}

/// Frosted glass: blurs what has already been painted under `rect`, clipped to the
/// rounded rect, then applies saturation/brightness, grain and the tint.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct BackdropBlur {
    /// The area blurred.
    pub rect: Rect,
    /// Its corner radii.
    pub corners: Corners,
    /// Blur radius in logical px (0 disables the blur).
    pub radius: f32,
    /// Painted over the blurred backdrop.
    pub tint: Color,
    /// 1 = unchanged, 0 = grayscale, >1 = more vivid ("acrylic" uses ~1.4).
    pub saturation: f32,
    /// Multiplier on the blurred backdrop before the tint (1 = unchanged).
    pub brightness: f32,
    /// Film-grain noise amount 0..=1 (≈0.02-0.05 looks like acrylic); hides banding.
    pub noise: f32,
}

impl BackdropBlur {
    /// Blur with `tint` over it; saturation and brightness unchanged, no noise.
    pub fn new(rect: Rect, corners: impl Into<Corners>, radius: f32, tint: Color) -> BackdropBlur {
        BackdropBlur { rect, corners: corners.into(), radius, tint, saturation: 1.0, brightness: 1.0, noise: 0.0 }
    }
}

/// Stroke appearance; the points live in the draw list's arena.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct StrokeStyle {
    /// Line width in logical px.
    pub width: f32,
    /// Line color.
    pub color: Color,
    /// `(dash, gap)` lengths in logical px for dashed lines.
    pub dash: Option<(f32, f32)>,
    /// Cheap analytic soft halo around the line, in logical px (0 = none).
    pub glow: f32,
}

impl StrokeStyle {
    /// A solid line of `width` and `color`.
    pub fn new(width: f32, color: Color) -> StrokeStyle {
        StrokeStyle { width, color, dash: None, glow: 0.0 }
    }
    /// Dashes `dash` long with `gap` between them.
    pub fn dashed(mut self, dash: f32, gap: f32) -> StrokeStyle {
        self.dash = Some((dash, gap));
        self
    }
    /// A soft halo `glow` px wide around the line.
    pub fn glow(mut self, glow: f32) -> StrokeStyle {
        self.glow = glow;
        self
    }
}

/// Anti-aliased polyline with round joins and caps; `points` indexes [`DrawList::points`].
#[derive(Clone, Debug, PartialEq)]
pub struct StrokeShape {
    /// Range of the line's points in [`DrawList::points`].
    pub points: Range<u32>,
    /// Width, color, dashes, glow.
    pub style: StrokeStyle,
}

/// A single line of text; `text` indexes [`DrawList::text`]. `pos` is the top-left of
/// the line box (height = `Fonts::line_height(font, size)`).
#[derive(Clone, Debug, PartialEq)]
pub struct TextShape {
    /// Top-left of the line box.
    pub pos: Vec2,
    /// Range of the text in [`DrawList::text`].
    pub text: Range<u32>,
    /// The font.
    pub font: FontId,
    /// Font size in logical px.
    pub size: f32,
    /// Text color.
    pub color: Color,
}

/// A monochrome vector icon (e.g. Lucide SVG) tinted with `color`, fitted into `rect`.
/// Rasterized and cached by the renderer at the exact physical size.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct IconShape {
    /// The box the icon is fitted into.
    pub rect: Rect,
    /// Which icon.
    pub icon: IconId,
    /// Its color.
    pub color: Color,
}

/// A full-color image stretched over `rect`, clipped to the rounded corners and
/// multiplied by `tint`. `uv` selects a sub-rectangle (0..1) of the image.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ImageShape {
    /// Where the image is drawn.
    pub rect: Rect,
    /// Which image.
    pub image: ImageId,
    /// Corner radii it's clipped to.
    pub corners: Corners,
    /// Multiplies the image's colors (white = unchanged).
    pub tint: Color,
    /// The part of the image drawn, 0..1 (the whole image: 0,0 to 1,1).
    pub uv: Rect,
}

/// Uniform scale + translation: `p' = p * scale + translate` (in the parent's space).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Transform {
    /// Added after scaling.
    pub translate: Vec2,
    /// Uniform scale factor.
    pub scale: f32,
}

impl Transform {
    /// No change.
    pub const IDENTITY: Transform = Transform { translate: Vec2::ZERO, scale: 1.0 };
    /// Scale by `scale` around `center` (e.g. a window popping in from its center).
    pub fn scale_around(center: Vec2, scale: f32) -> Transform {
        Transform { translate: center - center * scale, scale }
    }
    /// Moves by `by`, no scaling.
    pub fn translate(by: Vec2) -> Transform {
        Transform { translate: by, scale: 1.0 }
    }
    /// Transforms a point.
    pub fn apply(&self, p: Vec2) -> Vec2 {
        p * self.scale + self.translate
    }
    /// Transforms a rect's corners.
    pub fn apply_rect(&self, r: Rect) -> Rect {
        Rect { min: self.apply(r.min), max: self.apply(r.max) }
    }
    /// `self` applied after `inner` (inner is the child transform).
    pub fn then(&self, inner: &Transform) -> Transform {
        Transform { translate: self.apply(inner.translate), scale: self.scale * inner.scale }
    }
}

/// Blur-based glow of a layer's content (bloom), painted behind or over it.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Glow {
    /// `None` keeps the content's own colors; `Some` recolors the glow from the content's alpha.
    pub color: Option<Color>,
    /// Blur radius in logical px.
    pub radius: f32,
    /// Brightness multiplier of the glow (1 = same energy as the content).
    pub intensity: f32,
    /// Paint the glow additively over the content (neon) instead of behind it.
    pub over: bool,
}

/// Blur-based drop shadow from a layer's alpha (works for any shape, text, icons).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct DropShadow {
    /// Shadow color (its alpha from the content's).
    pub color: Color,
    /// Blur radius in logical px.
    pub radius: f32,
    /// Shadow offset in logical px.
    pub offset: Vec2,
}

/// Per-pixel color adjustment of a layer. `Default` is the identity.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ColorAdjust {
    /// Multiplier on the colors (1 = unchanged).
    pub brightness: f32,
    /// Contrast around mid gray (1 = unchanged).
    pub contrast: f32,
    /// 0 = grayscale, 1 = unchanged.
    pub saturation: f32,
    /// Hue rotation in radians.
    pub hue: f32,
}

impl Default for ColorAdjust {
    fn default() -> ColorAdjust {
        ColorAdjust { brightness: 1.0, contrast: 1.0, saturation: 1.0, hue: 0.0 }
    }
}

/// An offscreen layer: everything between `PushEffect` and `PopEffect` is painted into a
/// layer covering `bounds` (plus room for blur/glow/shadow), filtered, then composited.
/// Costs an offscreen pass, so use it for things that need it (glowing icons/text,
/// shadows of non-rect content, fading a complex group with correct overlap).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Effect {
    /// Area of the content in logical px; content outside is cut off.
    pub bounds: Rect,
    /// Group opacity applied to the composited result.
    pub opacity: f32,
    /// Blurs the content itself (logical px, 0 = none).
    pub blur: f32,
    /// Bloom around the content.
    pub glow: Option<Glow>,
    /// Drop shadow under the content.
    pub shadow: Option<DropShadow>,
    /// Color adjustment of the content.
    pub color: ColorAdjust,
}

impl Effect {
    /// An effect over `bounds` that changes nothing until its fields are set.
    pub fn new(bounds: Rect) -> Effect {
        Effect { bounds, opacity: 1.0, blur: 0.0, glow: None, shadow: None, color: ColorAdjust::default() }
    }
}

/// One draw list entry; [`DrawList`]'s methods push these.
#[derive(Clone, Debug, PartialEq)]
pub enum Command {
    /// A rounded rect.
    Rect(RectShape),
    /// A shadow around a rounded rect.
    Shadow(ShadowShape),
    /// A shadow inside a rounded rect.
    InnerShadow(ShadowShape),
    /// Frosted glass over what's painted so far.
    Blur(BackdropBlur),
    /// A polyline.
    Stroke(StrokeShape),
    /// A line of text.
    Text(TextShape),
    /// A vector icon.
    Icon(IconShape),
    /// A full-color image.
    Image(ImageShape),
    /// Intersects the current clip with `rect` (in current transformed space); balanced with `PopClip`.
    PushClip(Rect),
    /// Ends the last `PushClip`.
    PopClip,
    /// Composes with the current transform; balanced with `PopTransform`.
    PushTransform(Transform),
    /// Ends the last `PushTransform`.
    PopTransform,
    /// Multiplies the alpha of everything until `PopOpacity` (cheap, no offscreen pass;
    /// overlapping children show through each other — use an [`Effect`] when that matters).
    PushOpacity(f32),
    /// Ends the last `PushOpacity`.
    PopOpacity,
    /// Starts an offscreen [`Effect`] layer; balanced with `PopEffect`.
    PushEffect(Effect),
    /// Ends the last `PushEffect`: filters and composites its layer.
    PopEffect,
}

/// What to paint this frame, in order: commands plus the text and point arenas they index.
#[derive(Clone, Debug, Default)]
pub struct DrawList {
    /// The commands, painted first to last.
    pub commands: Vec<Command>,
    /// Arena for `TextShape::text`.
    pub text: String,
    /// Arena for `StrokeShape::points`.
    pub points: Vec<Vec2>,
}

impl DrawList {
    /// An empty list.
    pub fn new() -> DrawList {
        DrawList::default()
    }
    /// Empties the list but keeps its allocations for the next frame.
    pub fn clear(&mut self) {
        self.commands.clear();
        self.text.clear();
        self.points.clear();
    }
    /// No commands.
    pub fn is_empty(&self) -> bool {
        self.commands.is_empty()
    }
    /// Appends a command (its arena ranges must point into this list).
    pub fn push(&mut self, c: Command) {
        self.commands.push(c);
    }
    /// The text a [`TextShape`] of this list draws.
    pub fn text_of(&self, t: &TextShape) -> &str {
        &self.text[t.text.start as usize..t.text.end as usize]
    }
    /// The points a [`StrokeShape`] of this list draws.
    pub fn points_of(&self, s: &StrokeShape) -> &[Vec2] {
        &self.points[s.points.start as usize..s.points.end as usize]
    }

    /// Moves all of `other`'s commands to the end of `self` (for z-ordered layers),
    /// rebasing arena ranges. `other` is left empty with its allocations kept.
    pub fn append(&mut self, other: &mut DrawList) {
        let (text_base, point_base) = self.take_arenas(other);
        self.commands.extend(other.commands.drain(..).map(|c| rebased(c, text_base, point_base)));
        other.clear();
    }

    /// Copies `other`'s commands to the end of `self` as [`DrawList::append`] moves them;
    /// `other` keeps them (an overlay's last picture, to fade out once it's gone).
    pub fn append_copy(&mut self, other: &DrawList) {
        let (text_base, point_base) = self.take_arenas(other);
        self.commands.extend(other.commands.iter().map(|c| rebased(c.clone(), text_base, point_base)));
    }

    /// Adds `other`'s text and points to the arenas; where they start.
    fn take_arenas(&mut self, other: &DrawList) -> (u32, u32) {
        let text_base = self.text.len() as u32;
        let point_base = self.points.len() as u32;
        self.text.push_str(&other.text);
        self.points.extend_from_slice(&other.points);
        (text_base, point_base)
    }

    /// The box around the list's rectangles (a panel and what's on it), untransformed.
    pub fn panel_bounds(&self) -> Option<Rect> {
        self.commands
            .iter()
            .filter_map(|c| match c {
                Command::Rect(r) => Some(r.rect),
                _ => None,
            })
            .reduce(|a, b| a.union(&b))
    }

    /// A filled rounded rect.
    pub fn rect(&mut self, rect: Rect, corners: impl Into<Corners>, fill: impl Into<Fill>) {
        self.push(Command::Rect(RectShape {
            rect,
            corners: corners.into(),
            fill: fill.into(),
            border_width: 0.0,
            border_color: Color::TRANSPARENT,
        }));
    }
    /// A filled rounded rect with a border of `border_width` drawn inside it.
    pub fn rect_bordered(
        &mut self,
        rect: Rect,
        corners: impl Into<Corners>,
        fill: impl Into<Fill>,
        border_width: f32,
        border_color: Color,
    ) {
        self.push(Command::Rect(RectShape {
            rect,
            corners: corners.into(),
            fill: fill.into(),
            border_width,
            border_color,
        }));
    }
    /// Analytic shadow of a rounded rect (see [`ShadowShape`]).
    pub fn shadow(&mut self, rect: Rect, corners: impl Into<Corners>, color: Color, blur: f32, spread: f32, offset: Vec2) {
        self.push(Command::Shadow(ShadowShape { rect, corners: corners.into(), color, blur, spread, offset }));
    }
    /// Cheap analytic outer glow of a rounded rect (a shadow with no offset).
    pub fn glow(&mut self, rect: Rect, corners: impl Into<Corners>, color: Color, radius: f32) {
        self.shadow(rect, corners, color, radius, 0.0, Vec2::ZERO);
    }
    /// Analytic inset shadow, painted inside a rounded rect (see [`ShadowShape`]).
    pub fn inner_shadow(&mut self, rect: Rect, corners: impl Into<Corners>, color: Color, blur: f32, spread: f32, offset: Vec2) {
        self.push(Command::InnerShadow(ShadowShape { rect, corners: corners.into(), color, blur, spread, offset }));
    }
    /// Frosted glass over `rect`: what's painted so far blurred by `radius`, `tint` over it.
    pub fn backdrop_blur(&mut self, rect: Rect, corners: impl Into<Corners>, radius: f32, tint: Color) {
        self.push(Command::Blur(BackdropBlur::new(rect, corners, radius, tint)));
    }
    /// Frosted glass with every [`BackdropBlur`] setting.
    pub fn backdrop(&mut self, b: BackdropBlur) {
        self.push(Command::Blur(b));
    }
    /// A straight line from `a` to `b` with round caps.
    pub fn line(&mut self, a: Vec2, b: Vec2, width: f32, color: Color) {
        self.stroke(&[a, b], StrokeStyle::new(width, color));
    }
    /// A solid polyline through `points`.
    pub fn polyline(&mut self, points: &[Vec2], width: f32, color: Color) {
        self.stroke(points, StrokeStyle::new(width, color));
    }
    /// A polyline through `points`, dashed or glowing as `style` says.
    pub fn stroke(&mut self, points: &[Vec2], style: StrokeStyle) {
        let start = self.points.len() as u32;
        self.points.extend_from_slice(points);
        self.push(Command::Stroke(StrokeShape { points: start..self.points.len() as u32, style }));
    }
    /// Cubic bezier, flattened straight into the arena (no temporary allocation).
    pub fn cubic(&mut self, p0: Vec2, p1: Vec2, p2: Vec2, p3: Vec2, style: StrokeStyle) {
        let start = self.points.len() as u32;
        flatten_cubic_into(p0, p1, p2, p3, &mut self.points);
        self.push(Command::Stroke(StrokeShape { points: start..self.points.len() as u32, style }));
    }
    /// One line of text, `pos` the top-left of its line box.
    pub fn text(&mut self, pos: Vec2, text: &str, font: FontId, size: f32, color: Color) {
        let start = self.text.len() as u32;
        self.text.push_str(text);
        self.push(Command::Text(TextShape { pos, text: start..self.text.len() as u32, font, size, color }));
    }
    /// A vector icon fitted into `rect`, in `color`.
    pub fn icon(&mut self, rect: Rect, icon: IconId, color: Color) {
        self.push(Command::Icon(IconShape { rect, icon, color }));
    }
    /// A whole image stretched over `rect`, clipped to `corners`, multiplied by `tint`.
    pub fn image(&mut self, rect: Rect, image: ImageId, corners: impl Into<Corners>, tint: Color) {
        let uv = Rect::from_xywh(0.0, 0.0, 1.0, 1.0);
        self.push(Command::Image(ImageShape { rect, image, corners: corners.into(), tint, uv }));
    }
    /// Clips what follows to `rect` (within the current clip) until [`pop_clip`](Self::pop_clip).
    pub fn push_clip(&mut self, rect: Rect) {
        self.push(Command::PushClip(rect));
    }
    /// Ends the last [`push_clip`](Self::push_clip).
    pub fn pop_clip(&mut self) {
        self.push(Command::PopClip);
    }
    /// Transforms what follows by `t` (composed with the current transform) until
    /// [`pop_transform`](Self::pop_transform).
    pub fn push_transform(&mut self, t: Transform) {
        self.push(Command::PushTransform(t));
    }
    /// Ends the last [`push_transform`](Self::push_transform).
    pub fn pop_transform(&mut self) {
        self.push(Command::PopTransform);
    }
    /// Multiplies the alpha of what follows until [`pop_opacity`](Self::pop_opacity) (see
    /// [`Command::PushOpacity`]).
    pub fn push_opacity(&mut self, opacity: f32) {
        self.push(Command::PushOpacity(opacity));
    }
    /// Ends the last [`push_opacity`](Self::push_opacity).
    pub fn pop_opacity(&mut self) {
        self.push(Command::PopOpacity);
    }
    /// Paints what follows into an offscreen [`Effect`] layer until [`pop_effect`](Self::pop_effect).
    pub fn push_effect(&mut self, e: Effect) {
        self.push(Command::PushEffect(e));
    }
    /// Ends the last [`push_effect`](Self::push_effect): the layer is filtered and composited.
    pub fn pop_effect(&mut self) {
        self.push(Command::PopEffect);
    }
}

/// `c` with its arena ranges moved to start at `text_base` and `point_base`.
fn rebased(mut c: Command, text_base: u32, point_base: u32) -> Command {
    match &mut c {
        Command::Text(t) => t.text = t.text.start + text_base..t.text.end + text_base,
        Command::Stroke(s) => s.points = s.points.start + point_base..s.points.end + point_base,
        _ => {}
    }
    c
}

/// Flattens a cubic bezier into points (including both ends), adaptive to its length.
pub fn flatten_cubic(p0: Vec2, p1: Vec2, p2: Vec2, p3: Vec2) -> Vec<Vec2> {
    let mut out = Vec::new();
    flatten_cubic_into(p0, p1, p2, p3, &mut out);
    out
}

/// Like [`flatten_cubic`] but appends to `out`.
pub fn flatten_cubic_into(p0: Vec2, p1: Vec2, p2: Vec2, p3: Vec2, out: &mut Vec<Vec2>) {
    let approx_len = (p1 - p0).length() + (p2 - p1).length() + (p3 - p2).length();
    let n = ((approx_len / 6.0).ceil() as usize).clamp(4, 128);
    out.extend((0..=n).map(|i| {
        let t = i as f32 / n as f32;
        let u = 1.0 - t;
        p0 * (u * u * u) + p1 * (3.0 * u * u * t) + p2 * (3.0 * u * t * t) + p3 * (t * t * t)
    }));
}
