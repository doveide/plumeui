//! Basic geometry and color types. All coordinates are logical pixels,
//! origin top-left, y down.

use std::ops::{Add, AddAssign, Mul, Neg, Sub, SubAssign};

/// A point or offset in logical px.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Vec2 {
    /// Rightward.
    pub x: f32,
    /// Downward.
    pub y: f32,
}

/// Shorthand for `Vec2 { x, y }`.
pub const fn vec2(x: f32, y: f32) -> Vec2 {
    Vec2 { x, y }
}

impl Vec2 {
    /// The origin.
    pub const ZERO: Vec2 = vec2(0.0, 0.0);

    /// Euclidean length.
    pub fn length(self) -> f32 {
        (self.x * self.x + self.y * self.y).sqrt()
    }
    /// Per-component minimum.
    pub fn min(self, o: Vec2) -> Vec2 {
        vec2(self.x.min(o.x), self.y.min(o.y))
    }
    /// Per-component maximum.
    pub fn max(self, o: Vec2) -> Vec2 {
        vec2(self.x.max(o.x), self.y.max(o.y))
    }
    /// `self` at `t` = 0, `o` at `t` = 1.
    pub fn lerp(self, o: Vec2, t: f32) -> Vec2 {
        self + (o - self) * t
    }
}

impl Add for Vec2 {
    type Output = Vec2;
    fn add(self, o: Vec2) -> Vec2 {
        vec2(self.x + o.x, self.y + o.y)
    }
}
impl AddAssign for Vec2 {
    fn add_assign(&mut self, o: Vec2) {
        *self = *self + o;
    }
}
impl Sub for Vec2 {
    type Output = Vec2;
    fn sub(self, o: Vec2) -> Vec2 {
        vec2(self.x - o.x, self.y - o.y)
    }
}
impl SubAssign for Vec2 {
    fn sub_assign(&mut self, o: Vec2) {
        *self = *self - o;
    }
}
impl Mul<f32> for Vec2 {
    type Output = Vec2;
    fn mul(self, s: f32) -> Vec2 {
        vec2(self.x * s, self.y * s)
    }
}
impl Neg for Vec2 {
    type Output = Vec2;
    fn neg(self) -> Vec2 {
        vec2(-self.x, -self.y)
    }
}

/// Axis-aligned rectangle, `min` inclusive top-left, `max` bottom-right.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Rect {
    /// Top-left corner.
    pub min: Vec2,
    /// Bottom-right corner.
    pub max: Vec2,
}

impl Rect {
    /// The empty rect at the origin.
    pub const ZERO: Rect = Rect { min: Vec2::ZERO, max: Vec2::ZERO };

    /// From its top-left and bottom-right corners.
    pub fn from_min_max(min: Vec2, max: Vec2) -> Rect {
        Rect { min, max }
    }
    /// From its top-left corner and size.
    pub fn from_min_size(min: Vec2, size: Vec2) -> Rect {
        Rect { min, max: min + size }
    }
    /// From its left, top, width and height.
    pub fn from_xywh(x: f32, y: f32, w: f32, h: f32) -> Rect {
        Rect::from_min_size(vec2(x, y), vec2(w, h))
    }
    /// Centered on `center`.
    pub fn from_center_size(center: Vec2, size: Vec2) -> Rect {
        Rect { min: center - size * 0.5, max: center + size * 0.5 }
    }
    /// `max.x - min.x`.
    pub fn width(&self) -> f32 {
        self.max.x - self.min.x
    }
    /// `max.y - min.y`.
    pub fn height(&self) -> f32 {
        self.max.y - self.min.y
    }
    /// Width and height.
    pub fn size(&self) -> Vec2 {
        self.max - self.min
    }
    /// The middle point.
    pub fn center(&self) -> Vec2 {
        (self.min + self.max) * 0.5
    }
    /// Zero or negative width or height.
    pub fn is_empty(&self) -> bool {
        self.max.x <= self.min.x || self.max.y <= self.min.y
    }
    /// `p` is inside (`min` edges included, `max` edges not).
    pub fn contains(&self, p: Vec2) -> bool {
        p.x >= self.min.x && p.x < self.max.x && p.y >= self.min.y && p.y < self.max.y
    }
    /// The overlap of both (empty, possibly inverted, when they don't overlap).
    pub fn intersect(&self, o: &Rect) -> Rect {
        Rect { min: self.min.max(o.min), max: self.max.min(o.max) }
    }
    /// The two overlap by a non-empty area.
    pub fn intersects(&self, o: &Rect) -> bool {
        !self.intersect(o).is_empty()
    }
    /// The smallest rect covering both.
    pub fn union(&self, o: &Rect) -> Rect {
        Rect { min: self.min.min(o.min), max: self.max.max(o.max) }
    }
    /// Grow (positive) or shrink (negative) on every side.
    pub fn expand(&self, by: f32) -> Rect {
        Rect { min: self.min - vec2(by, by), max: self.max + vec2(by, by) }
    }
    /// Moved by `by`.
    pub fn translate(&self, by: Vec2) -> Rect {
        Rect { min: self.min + by, max: self.max + by }
    }
    /// Split off the top `h` pixels: returns (top, rest).
    pub fn split_top(&self, h: f32) -> (Rect, Rect) {
        let y = (self.min.y + h).min(self.max.y);
        (Rect::from_min_max(self.min, vec2(self.max.x, y)), Rect::from_min_max(vec2(self.min.x, y), self.max))
    }
    /// Split off the left `w` pixels: returns (left, rest).
    pub fn split_left(&self, w: f32) -> (Rect, Rect) {
        let x = (self.min.x + w).min(self.max.x);
        (Rect::from_min_max(self.min, vec2(x, self.max.y)), Rect::from_min_max(vec2(x, self.min.y), self.max))
    }
}

/// Non-premultiplied sRGB color, components in 0..=1.
/// The renderer converts to linear / premultiplied as needed.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Color {
    /// Red.
    pub r: f32,
    /// Green.
    pub g: f32,
    /// Blue.
    pub b: f32,
    /// Opacity (0 transparent, 1 opaque).
    pub a: f32,
}

impl Color {
    /// Fully transparent.
    pub const TRANSPARENT: Color = Color::rgba(0.0, 0.0, 0.0, 0.0);
    /// Opaque black.
    pub const BLACK: Color = Color::rgba(0.0, 0.0, 0.0, 1.0);
    /// Opaque white.
    pub const WHITE: Color = Color::rgba(1.0, 1.0, 1.0, 1.0);

    /// From components in 0..=1.
    pub const fn rgba(r: f32, g: f32, b: f32, a: f32) -> Color {
        Color { r, g, b, a }
    }
    /// `0xRRGGBB`, opaque.
    pub const fn hex(rgb: u32) -> Color {
        Color::rgba(
            ((rgb >> 16) & 0xff) as f32 / 255.0,
            ((rgb >> 8) & 0xff) as f32 / 255.0,
            (rgb & 0xff) as f32 / 255.0,
            1.0,
        )
    }
    /// The same color with alpha `a`.
    pub const fn with_alpha(self, a: f32) -> Color {
        Color::rgba(self.r, self.g, self.b, a)
    }
    /// `self` at `t` = 0, `o` at `t` = 1, per component (in sRGB values).
    pub fn lerp(self, o: Color, t: f32) -> Color {
        Color::rgba(
            self.r + (o.r - self.r) * t,
            self.g + (o.g - self.g) * t,
            self.b + (o.b - self.b) * t,
            self.a + (o.a - self.a) * t,
        )
    }
    /// `[r, g, b, a]`.
    pub fn to_array(self) -> [f32; 4] {
        [self.r, self.g, self.b, self.a]
    }
}
