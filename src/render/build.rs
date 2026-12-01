//! Turns a [`DrawList`] into GPU instances (physical px, linear premultiplied colors)
//! and a short list of operations: draw a range of instances, blur a backdrop, open or close
//! an effect layer.
//!
//! Transforms, opacity and clips are resolved here on the CPU, so they never split batches.
//! Every buffer is reused across frames: after warm-up a build does no heap allocation.

use std::cell::Cell;
use std::ops::Range;

use crate::assets::{Assets, ImageId};
use crate::geom::{vec2, Color, Rect, Vec2};
use crate::paint::{
    BackdropBlur, ColorAdjust, Command, Corners, DrawList, Effect, Fill, IconShape, ImageShape, RectShape, ShadowShape,
    Stops, StrokeShape, TextShape, Transform,
};
use crate::text::GlyphQuad;

use super::Blending;

pub(crate) const KIND_RECT: u32 = 0;
pub(crate) const KIND_SHADOW: u32 = 1;
pub(crate) const KIND_INNER_SHADOW: u32 = 2;
pub(crate) const KIND_STROKE: u32 = 3;
pub(crate) const KIND_GLYPH: u32 = 4;
pub(crate) const KIND_ICON: u32 = 5;
pub(crate) const KIND_IMAGE: u32 = 6;

/// Fill modes of `KIND_RECT`, stored in bits 8..16 of `Instance::kind`.
const FILL_LINEAR: u32 = 1 << 8;
const FILL_RADIAL: u32 = 2 << 8;
const FILL_CONIC: u32 = 3 << 8;

/// Target index of the frame's own target; effect layer `i` is target `i + 1`.
pub(crate) const MAIN_TARGET: usize = 0;

/// One quad of the ui pipeline (128 bytes). The meaning of each field per kind is
/// documented in shaders/ui.wgsl.
#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq, bytemuck::Pod, bytemuck::Zeroable)]
pub(crate) struct Instance {
    pub bounds: [f32; 4],
    pub shape: [f32; 4],
    pub radii: [f32; 4],
    pub color: [f32; 4],
    pub color2: [f32; 4],
    pub params: [f32; 4],
    pub clip: [f32; 4],
    pub kind: u32,
    pub border: f32,
    pub gradient: u32,
    pub _pad: u32,
}

/// Gradient stops (linear premultiplied colors), read by the shader from a storage buffer.
#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq, bytemuck::Pod, bytemuck::Zeroable)]
pub(crate) struct GradientData {
    pub colors: [[f32; 4]; 4],
    pub offsets: [f32; 4],
}

/// A backdrop blur, in physical px.
#[derive(Clone, Copy, Debug)]
pub(crate) struct BackdropJob {
    pub rect: Rect,
    pub radii: [f32; 4],
    pub clip: Rect,
    /// Blur radius in physical px.
    pub radius: f32,
    pub saturation: f32,
    pub brightness: f32,
    pub noise: f32,
    /// Group opacity it was drawn with: how much the blur replaces what's below.
    pub opacity: f32,
    /// Target that is read and painted: `MAIN_TARGET` or layer index + 1.
    pub target: usize,
    /// Integer region (global physical px) that is copied and blurred: x, y, width, height.
    pub region: [u32; 4],
}

#[derive(Clone, Copy, Debug)]
pub(crate) struct GlowJob {
    /// Linear premultiplied recolor, or `None` for the content's own colors.
    pub color: Option<[f32; 4]>,
    pub radius: f32,
    pub intensity: f32,
    pub over: bool,
}

#[derive(Clone, Copy, Debug)]
pub(crate) struct ShadowJob {
    pub color: [f32; 4],
    pub radius: f32,
    pub offset: Vec2,
}

/// An effect layer: its content is painted into an offscreen texture covering `region`.
#[derive(Clone, Copy, Debug)]
pub(crate) struct LayerJob {
    /// Global physical px: x, y, width, height.
    pub region: [u32; 4],
    /// Target the result is composited into.
    pub parent: usize,
    /// Clip of the composite (the parent's clip when the effect was pushed).
    pub clip: Rect,
    pub opacity: f32,
    /// Content blur radius (physical px), 0 = none.
    pub blur: f32,
    pub glow: Option<GlowJob>,
    pub shadow: Option<ShadowJob>,
    /// Rows of a 3x4 color matrix applied to unpremultiplied linear rgb; `None` = identity.
    pub matrix: Option<[[f32; 4]; 3]>,
}

#[derive(Clone, Debug, PartialEq)]
pub(crate) enum Op {
    /// Draw this range of ui instances into the current target, with `image` bound.
    Draw { range: Range<u32>, image: Option<ImageId> },
    /// Blur the backdrop of `backdrops[i]` and composite it.
    Backdrop(usize),
    /// Start painting into layer `i`.
    BeginLayer(usize),
    /// Finish layer `i`: run its effect passes and composite it into its parent.
    EndLayer(usize),
}

/// Physical transform: `p_physical = p_logical * k + t` (DPI scale and the transform stack).
#[derive(Clone, Copy, Debug)]
struct Xf {
    k: f32,
    t: Vec2,
}

impl Xf {
    fn p(&self, p: Vec2) -> Vec2 {
        p * self.k + self.t
    }
    fn rect(&self, r: Rect) -> Rect {
        Rect::from_min_max(self.p(r.min), self.p(r.max))
    }
    fn then(&self, inner: &Transform) -> Xf {
        Xf { k: self.k * inner.scale, t: self.p(inner.translate) }
    }
}

/// Saved state of a `PushEffect`, restored by its `PopEffect`.
#[derive(Clone, Copy, Debug)]
struct EffectScope {
    /// Layer opened for this effect (`None`: pass-through or culled).
    layer: Option<usize>,
    clip_depth: usize,
    opacity: f32,
    culled: bool,
}

/// Per-frame CPU data, kept across frames to reuse allocations.
#[derive(Default)]
pub(crate) struct Frame {
    pub instances: Vec<Instance>,
    pub gradients: Vec<GradientData>,
    pub ops: Vec<Op>,
    pub backdrops: Vec<BackdropJob>,
    pub layers: Vec<LayerJob>,
    clips: Vec<Rect>,
    transforms: Vec<Xf>,
    opacities: Vec<f32>,
    effects: Vec<EffectScope>,
    /// Physical rect of each open target (screen, then nested layers).
    targets: Vec<(usize, Rect)>,
    glyphs: Vec<GlyphQuad>,
    points: Vec<Vec2>,
    batch_start: u32,
    batch_image: Option<ImageId>,
    opacity: f32,
    xf: Xf,
    culled: bool,
    blending: Blending,
    /// Recently converted colors, direct-mapped by their rgb bits: linear rgb costs three
    /// `powf` and ui colors repeat a lot.
    linear_rgb: [Cell<Option<LinearRgb>>; 32],
}

/// A color's rgb bits and its rgb in linear light.
type LinearRgb = ([u32; 3], [f32; 3]);

pub(crate) struct BuildParams {
    pub scale: f32,
    pub target_size: (u32, u32),
    /// False when the target can't be copied from: blurs then only paint their tint.
    pub allow_blur: bool,
    pub blending: Blending,
}

impl Default for Xf {
    fn default() -> Xf {
        Xf { k: 1.0, t: Vec2::ZERO }
    }
}

impl Frame {
    pub fn build(&mut self, list: &DrawList, assets: &mut Assets, params: &BuildParams) {
        self.instances.clear();
        self.gradients.clear();
        self.ops.clear();
        self.backdrops.clear();
        self.layers.clear();
        self.clips.clear();
        self.transforms.clear();
        self.opacities.clear();
        self.effects.clear();
        self.targets.clear();
        self.batch_start = 0;
        self.batch_image = None;
        self.opacity = 1.0;
        self.culled = false;
        self.xf = Xf { k: params.scale, t: Vec2::ZERO };
        self.blending = params.blending;
        let screen = Rect::from_min_max(Vec2::ZERO, vec2(params.target_size.0 as f32, params.target_size.1 as f32));
        self.clips.push(screen);
        self.targets.push((MAIN_TARGET, screen));

        for command in &list.commands {
            let clip = *self.clips.last().unwrap();
            match command {
                Command::PushClip(r) => {
                    let r = self.xf.rect(*r).intersect(&clip);
                    self.clips.push(r);
                }
                Command::PopClip => {
                    if self.clips.len() > 1 {
                        self.clips.pop();
                    }
                }
                Command::PushTransform(t) => {
                    self.transforms.push(self.xf);
                    self.xf = self.xf.then(t);
                }
                Command::PopTransform => {
                    if let Some(xf) = self.transforms.pop() {
                        self.xf = xf;
                    }
                }
                Command::PushOpacity(o) => {
                    self.opacities.push(self.opacity);
                    self.opacity *= o.clamp(0.0, 1.0);
                }
                Command::PopOpacity => {
                    if let Some(o) = self.opacities.pop() {
                        self.opacity = o;
                    }
                }
                Command::PushEffect(e) => self.push_effect(e, clip),
                Command::PopEffect => self.pop_effect(),
                _ if self.culled || clip.is_empty() || self.opacity <= 0.0 => {}
                Command::Rect(r) => self.rect(r, clip),
                Command::Shadow(sh) => self.shadow(sh, clip),
                Command::InnerShadow(sh) => self.inner_shadow(sh, clip),
                Command::Stroke(st) => self.stroke(st, list.points_of(st), clip),
                Command::Text(t) => self.text(t, list.text_of(t), assets, params.scale, clip),
                Command::Icon(i) => self.icon(i, assets, clip),
                Command::Image(i) => self.image(i, assets, clip),
                Command::Blur(b) => self.backdrop(b, params, clip),
            }
        }
        // Close effects left open by an unbalanced list.
        while !self.effects.is_empty() {
            self.pop_effect();
        }
        self.flush();
    }

    /// Closes the current batch of ui instances.
    fn flush(&mut self) {
        let end = self.instances.len() as u32;
        if end > self.batch_start {
            self.ops.push(Op::Draw { range: self.batch_start..end, image: self.batch_image });
        }
        self.batch_start = end;
        self.batch_image = None;
    }

    /// Premultiplied color in the blending space, with the current opacity applied.
    fn color(&self, c: Color) -> [f32; 4] {
        let rgb = match self.blending {
            Blending::Linear => {
                let key = [c.r.to_bits(), c.g.to_bits(), c.b.to_bits()];
                let slot = &self.linear_rgb[((key[0] ^ key[1].rotate_left(11) ^ key[2].rotate_left(22)).wrapping_mul(0x9e37_79b9) >> 27) as usize];
                match slot.get() {
                    Some((k, rgb)) if k == key => rgb,
                    _ => {
                        let rgb = blend_space(c, Blending::Linear);
                        slot.set(Some((key, rgb)));
                        rgb
                    }
                }
            }
            Blending::Srgb => blend_space(c, Blending::Srgb),
        };
        let mut l = premultiply(rgb, c.a);
        for v in &mut l {
            *v *= self.opacity;
        }
        l
    }

    fn current_target(&self) -> (usize, Rect) {
        *self.targets.last().unwrap()
    }

    fn rect(&mut self, r: &RectShape, clip: Rect) {
        let rect = self.xf.rect(r.rect);
        let border = (r.border_width * self.xf.k).max(0.0);
        let has_border = border > 0.0 && r.border_color.a > 0.0;
        let fill_visible = match r.fill {
            Fill::Solid(c) => c.a > 0.0,
            Fill::Linear { stops, .. } | Fill::Radial { stops, .. } | Fill::Conic { stops, .. } => {
                stops.as_slice().iter().any(|(_, c)| c.a > 0.0)
            }
        };
        if rect.is_empty() || !(fill_visible || has_border) {
            return;
        }
        let quad = rect.expand(1.0).intersect(&clip.expand(1.0));
        if quad.is_empty() || !rect.intersects(&clip) {
            return;
        }
        let (mode, color, params, gradient) = match r.fill {
            Fill::Solid(c) => (0, self.color(c), [0.0; 4], 0),
            Fill::Linear { from, to, stops } => {
                let (a, b) = (self.xf.p(from), self.xf.p(to));
                (FILL_LINEAR, [0.0; 4], [a.x, a.y, b.x, b.y], self.push_gradient(&stops))
            }
            Fill::Radial { center, radius, stops } => {
                let c = self.xf.p(center);
                (FILL_RADIAL, [0.0; 4], [c.x, c.y, (radius * self.xf.k).max(1e-3), 0.0], self.push_gradient(&stops))
            }
            Fill::Conic { center, angle, stops } => {
                let c = self.xf.p(center);
                (FILL_CONIC, [0.0; 4], [c.x, c.y, angle, 0.0], self.push_gradient(&stops))
            }
        };
        let border_color = if has_border { self.color(r.border_color) } else { [0.0; 4] };
        self.push(Instance {
            bounds: rect_array(quad),
            shape: rect_array(rect),
            radii: radii(r.corners, self.xf.k, rect),
            color,
            color2: border_color,
            params,
            clip: rect_array(clip),
            kind: KIND_RECT | mode,
            border: if has_border { border } else { 0.0 },
            gradient,
            _pad: 0,
        });
    }

    fn push_gradient(&mut self, stops: &Stops) -> u32 {
        let mut g = GradientData::default();
        for (i, (offset, c)) in stops.stops.iter().enumerate() {
            g.colors[i] = self.color(*c);
            g.offsets[i] = *offset;
        }
        // Stops past `len` repeat the last one so the shader can always walk all four.
        let len = (stops.len as usize).clamp(1, 4);
        for i in len..4 {
            g.colors[i] = g.colors[len - 1];
            g.offsets[i] = g.offsets[len - 1];
        }
        self.gradients.push(g);
        self.gradients.len() as u32 - 1
    }

    fn push(&mut self, instance: Instance) {
        self.instances.push(instance);
    }

    fn shadow(&mut self, sh: &ShadowShape, clip: Rect) {
        if sh.color.a <= 0.0 {
            return;
        }
        let k = self.xf.k;
        let spread = sh.spread * k;
        let rect = self.xf.rect(sh.rect.translate(sh.offset)).expand(spread);
        if rect.is_empty() {
            return;
        }
        let mut r = sh.corners.0;
        for c in &mut r {
            *c = *c * k + spread;
        }
        let radii = clamp_radii(r, rect);
        // `blur` is about two standard deviations; keep a minimum so the edge stays smooth.
        let sigma = (sh.blur * k * 0.5).max(0.5);
        // The gaussian is negligible beyond three sigmas.
        let quad = rect.expand(3.0 * sigma + 1.0).intersect(&clip.expand(1.0));
        if quad.is_empty() || !quad.intersects(&clip) {
            return;
        }
        self.push(Instance {
            bounds: rect_array(quad),
            shape: rect_array(rect),
            radii,
            color: self.color(sh.color),
            params: [sigma, 0.0, 0.0, 0.0],
            clip: rect_array(clip),
            kind: KIND_SHADOW,
            ..Default::default()
        });
    }

    /// Inset shadow: the rect minus a blurred "hole" (the rect moved by `offset` and shrunk
    /// by `spread`), painted inside the rect's rounded shape.
    fn inner_shadow(&mut self, sh: &ShadowShape, clip: Rect) {
        if sh.color.a <= 0.0 {
            return;
        }
        let k = self.xf.k;
        let rect = self.xf.rect(sh.rect);
        let quad = rect.expand(1.0).intersect(&clip.expand(1.0));
        if rect.is_empty() || quad.is_empty() || !rect.intersects(&clip) {
            return;
        }
        let sigma = (sh.blur * k * 0.5).max(0.5);
        self.push(Instance {
            bounds: rect_array(quad),
            shape: rect_array(rect),
            radii: radii(sh.corners, k, rect),
            color: self.color(sh.color),
            params: [sh.offset.x * k, sh.offset.y * k, sh.spread * k, sigma],
            clip: rect_array(clip),
            kind: KIND_INNER_SHADOW,
            ..Default::default()
        });
    }

    fn stroke(&mut self, st: &StrokeShape, points: &[Vec2], clip: Rect) {
        let st = &st.style;
        let k = self.xf.k;
        let mut width = st.width * k;
        if width <= 0.0 || st.color.a <= 0.0 || points.is_empty() {
            return;
        }
        let mut color = st.color;
        // Lines thinner than a pixel are drawn one pixel wide and faded instead.
        if width < 1.0 {
            color.a *= width;
            width = 1.0;
        }
        let color = self.color(color);
        let half_width = width * 0.5;
        let glow = (st.glow * k).max(0.0);
        let (dash, gap) = match st.dash {
            Some((d, g)) if d > 0.0 && g > 0.0 => (d * k, g * k),
            _ => (0.0, 0.0),
        };
        let extent = half_width + glow + 1.0;

        // Physical points without zero-length segments.
        self.points.clear();
        let mut aabb = Rect { min: vec2(f32::MAX, f32::MAX), max: vec2(f32::MIN, f32::MIN) };
        for p in points {
            let p = self.xf.p(*p);
            if self.points.last().is_none_or(|q| (p - *q).length() > 1e-3) {
                self.points.push(p);
                aabb.min = aabb.min.min(p);
                aabb.max = aabb.max.max(p);
            }
        }
        // Whole-stroke rejection before looking at segments.
        if !aabb.expand(extent).intersects(&clip) {
            return;
        }
        let pts = &self.points;
        let clip_array = rect_array(clip);
        let instance = |a: Vec2, b: Vec2, cuts: [f32; 4], distance: f32| Instance {
            bounds: [a.x, a.y, b.x, b.y],
            shape: cuts,
            radii: [half_width, glow, dash, gap],
            color,
            params: [distance, extent, 0.0, 0.0],
            clip: clip_array,
            kind: KIND_STROKE,
            ..Default::default()
        };
        if pts.len() == 1 {
            // A single point: a round dot.
            self.instances.push(instance(pts[0], pts[0], [0.0; 4], 0.0));
            return;
        }

        let dir = |i: usize| -> Vec2 {
            let d = pts[i + 1] - pts[i];
            d * (1.0 / d.length())
        };
        let segment_count = pts.len() - 1;
        let mut distance = 0.0;
        let mut cut_start = Vec2::ZERO;
        for i in 0..segment_count {
            let (a, b) = (pts[i], pts[i + 1]);
            let len = (b - a).length();
            let cut_end = if i + 1 < segment_count {
                join_cut(dir(i), dir(i + 1), len, (pts[i + 2] - b).length(), extent)
            } else {
                Vec2::ZERO
            };
            let seg = Rect::from_min_max(a.min(b), a.max(b)).expand(extent);
            if seg.intersects(&clip) {
                self.instances.push(instance(a, b, [cut_start.x, cut_start.y, cut_end.x, cut_end.y], distance));
            }
            cut_start = cut_end;
            distance += len;
        }
    }

    fn text(&mut self, t: &TextShape, text: &str, assets: &mut Assets, dpi: f32, clip: Rect) {
        if t.color.a <= 0.0 || text.is_empty() {
            return;
        }
        let origin = self.xf.p(t.pos);
        let phys_size = t.size * self.xf.k;
        // Cheap rejection before layout: text grows right and down from `pos`, and a
        // line box is never taller than three times the font size.
        if phys_size < 0.5 || origin.x >= clip.max.x || origin.y >= clip.max.y || origin.y + phys_size * 3.0 <= clip.min.y {
            return;
        }
        // Under a transform scale the glyphs are rasterized at the scaled size so they stay
        // crisp. The size is quantized to quarter pixels (so animated scales don't flood the
        // atlas with sizes); glyph positions are then stretched by the leftover ratio while
        // each quad keeps its pixel-exact size.
        let (size, ratio) = if (self.xf.k - dpi).abs() < 1e-4 {
            (t.size, 1.0)
        } else {
            let quantized = (phys_size * 4.0).round().max(1.0) / 4.0;
            (quantized / dpi, phys_size / quantized)
        };
        self.glyphs.clear();
        assets.fonts.layout_glyphs(origin * (1.0 / dpi), text, t.font, size, dpi, &mut self.glyphs);
        let color = self.color(t.color);
        let clip_array = rect_array(clip);
        for g in &self.glyphs {
            let mut rect = g.rect;
            if ratio != 1.0 {
                let dx = ((rect[0] - origin.x) * (ratio - 1.0)).round();
                let dy = ((rect[1] - origin.y) * (ratio - 1.0)).round();
                rect = [rect[0] + dx, rect[1] + dy, rect[2] + dx, rect[3] + dy];
            }
            if rect[0] >= clip.max.x || rect[2] <= clip.min.x || rect[1] >= clip.max.y || rect[3] <= clip.min.y {
                continue;
            }
            self.instances.push(Instance {
                bounds: rect,
                shape: g.uv,
                color,
                clip: clip_array,
                kind: KIND_GLYPH,
                ..Default::default()
            });
        }
    }

    fn icon(&mut self, i: &IconShape, assets: &mut Assets, clip: Rect) {
        if i.color.a <= 0.0 {
            return;
        }
        let r = self.xf.rect(i.rect);
        let w = r.width().round().max(1.0);
        let h = r.height().round().max(1.0);
        // Pixel-snapped quad of exactly the rasterized size, centered on the requested rect.
        let x0 = (r.center().x - w * 0.5).round();
        let y0 = (r.center().y - h * 0.5).round();
        let quad = Rect::from_min_max(vec2(x0, y0), vec2(x0 + w, y0 + h));
        if r.is_empty() || !quad.intersects(&clip) {
            return;
        }
        let Some(uv) = assets.icons.rasterize(i.icon, w as u32, h as u32) else {
            return;
        };
        self.push(Instance {
            bounds: rect_array(quad),
            shape: uv,
            color: self.color(i.color),
            clip: rect_array(clip),
            kind: KIND_ICON,
            ..Default::default()
        });
    }

    fn image(&mut self, i: &ImageShape, assets: &Assets, clip: Rect) {
        if i.tint.a <= 0.0 || assets.images.get(i.image).is_none() {
            return;
        }
        let rect = self.xf.rect(i.rect);
        let quad = rect.expand(1.0).intersect(&clip.expand(1.0));
        if rect.is_empty() || quad.is_empty() || !rect.intersects(&clip) {
            return;
        }
        // Instances that sample an image must be drawn with that image bound.
        if self.batch_image.is_some_and(|b| b != i.image) {
            self.flush();
        }
        self.batch_image = Some(i.image);
        self.push(Instance {
            bounds: rect_array(quad),
            shape: rect_array(rect),
            radii: radii(i.corners, self.xf.k, rect),
            color: self.color(i.tint),
            params: rect_array(i.uv),
            clip: rect_array(clip),
            kind: KIND_IMAGE,
            ..Default::default()
        });
    }

    fn backdrop(&mut self, b: &BackdropBlur, params: &BuildParams, clip: Rect) {
        let rect = self.xf.rect(b.rect);
        let visible = rect.intersect(&clip);
        if visible.is_empty() {
            return;
        }
        let radii = radii(b.corners, self.xf.k, rect);
        let radius = b.radius * self.xf.k;
        let (target, target_rect) = self.current_target();
        // The main target needs COPY_SRC; layers always have it.
        let can_copy = target != MAIN_TARGET || params.allow_blur;
        let adjusts = b.saturation != 1.0 || b.brightness != 1.0 || b.noise > 0.0;
        if can_copy && (radius >= 0.5 || adjusts) {
            // Blurring samples up to `radius` away, so copy a margin around the visible part.
            if let Some(region) = int_region(visible.expand(radius.max(0.0)), target_rect) {
                self.flush();
                self.backdrops.push(BackdropJob {
                    rect,
                    radii,
                    clip,
                    radius,
                    saturation: b.saturation.max(0.0),
                    brightness: b.brightness.max(0.0),
                    noise: b.noise.clamp(0.0, 1.0),
                    opacity: self.opacity,
                    target,
                    region,
                });
                self.ops.push(Op::Backdrop(self.backdrops.len() - 1));
            }
        }
        if b.tint.a > 0.0 {
            let tint = self.color(b.tint);
            let quad = rect.expand(1.0).intersect(&clip.expand(1.0));
            self.push(Instance {
                bounds: rect_array(quad),
                shape: rect_array(rect),
                radii,
                color: tint,
                clip: rect_array(clip),
                kind: KIND_RECT,
                ..Default::default()
            });
        }
    }

    fn push_effect(&mut self, e: &Effect, clip: Rect) {
        let scope = EffectScope { layer: None, clip_depth: self.clips.len(), opacity: self.opacity, culled: self.culled };
        let k = self.xf.k;
        let blending = self.blending;
        let bounds = self.xf.rect(e.bounds);
        let opacity = self.opacity * e.opacity.clamp(0.0, 1.0);

        let blur = (e.blur * k).max(0.0);
        let glow = e.glow.filter(|g| g.radius > 0.0 && g.intensity > 0.0 && g.color.is_none_or(|c| c.a > 0.0));
        let shadow = e.shadow.filter(|s| s.color.a > 0.0);
        let matrix = color_matrix(&e.color);
        // How far blurred results reach beyond the content (gaussian tails ~1.5 radius).
        let mut margin: f32 = 0.0;
        if blur >= 0.5 {
            margin = margin.max(1.5 * blur);
        }
        if let Some(g) = glow {
            margin = margin.max(1.5 * g.radius * k);
        }
        if let Some(s) = shadow {
            margin = margin.max(1.5 * s.radius * k + s.offset.length() * k);
        }
        let margin = margin.ceil() + 1.0;

        let (_, target_rect) = self.current_target();
        let region = int_region(bounds.expand(margin).intersect(&clip.expand(margin)), target_rect);
        let culled = self.culled || opacity <= 0.0 || bounds.is_empty() || region.is_none();
        let identity = blur < 0.5 && glow.is_none() && shadow.is_none() && matrix.is_none() && opacity >= 1.0;

        self.effects.push(scope);
        self.opacity = 1.0;
        if culled {
            self.culled = true;
            self.opacity = scope.opacity;
            return;
        }
        if identity {
            // Nothing to filter: the effect is just a clip to its bounds.
            self.opacity = scope.opacity;
            self.clips.push(bounds.intersect(&clip));
            return;
        }
        let region = region.unwrap();
        let region_rect = Rect::from_xywh(region[0] as f32, region[1] as f32, region[2] as f32, region[3] as f32);
        let (parent, _) = self.current_target();
        self.flush();
        self.layers.push(LayerJob {
            region,
            parent,
            clip,
            opacity,
            blur: if blur >= 0.5 { blur } else { 0.0 },
            glow: glow.map(|g| GlowJob {
                color: g.color.map(|c| premultiplied(c, blending)),
                radius: (g.radius * k).max(0.5),
                intensity: g.intensity,
                over: g.over,
            }),
            shadow: shadow.map(|s| ShadowJob {
                color: premultiplied(s.color, blending),
                radius: (s.radius * k).max(0.5),
                offset: s.offset * k,
            }),
            matrix,
        });
        let index = self.layers.len() - 1;
        self.effects.last_mut().unwrap().layer = Some(index);
        self.ops.push(Op::BeginLayer(index));
        self.targets.push((index + 1, region_rect));
        // Content is cut to the bounds; the composite applies the parent clip.
        self.clips.push(bounds.intersect(&region_rect));
    }

    fn pop_effect(&mut self) {
        let Some(scope) = self.effects.pop() else {
            return;
        };
        self.clips.truncate(scope.clip_depth.max(1));
        self.opacity = scope.opacity;
        self.culled = scope.culled;
        if let Some(index) = scope.layer {
            self.flush();
            self.ops.push(Op::EndLayer(index));
            self.targets.pop();
        }
    }
}

/// Rounds `r` out to whole pixels inside `bounds`; `None` when nothing is left.
fn int_region(r: Rect, bounds: Rect) -> Option<[u32; 4]> {
    let r = r.intersect(&bounds);
    let x0 = r.min.x.floor().max(bounds.min.x).max(0.0);
    let y0 = r.min.y.floor().max(bounds.min.y).max(0.0);
    let x1 = r.max.x.ceil().min(bounds.max.x);
    let y1 = r.max.y.ceil().min(bounds.max.y);
    (x1 > x0 && y1 > y0).then_some([x0 as u32, y0 as u32, (x1 - x0) as u32, (y1 - y0) as u32])
}

/// Brightness, contrast, saturation and hue rotation as one affine color matrix
/// (rows: r, g, b; column 3 is the offset), or `None` for the identity.
fn color_matrix(c: &ColorAdjust) -> Option<[[f32; 4]; 3]> {
    if c.brightness == 1.0 && c.contrast == 1.0 && c.saturation == 1.0 && c.hue == 0.0 {
        return None;
    }
    // Luma weights of linear Rec.709 primaries.
    let (lr, lg, lb) = (0.2126, 0.7152, 0.0722);
    // Hue rotation around the gray axis, in the same form as the CSS hue-rotate() filter.
    let (cos, sin) = (c.hue.cos(), c.hue.sin());
    let hue = [
        [lr + cos * (1.0 - lr) - sin * lr, lg - cos * lg - sin * lg, lb - cos * lb + sin * (1.0 - lb)],
        [lr - cos * lr + sin * 0.143, lg + cos * (1.0 - lg) + sin * 0.140, lb - cos * lb - sin * 0.283],
        [lr - cos * lr - sin * (1.0 - lr), lg - cos * lg + sin * lg, lb + cos * (1.0 - lb) + sin * lb],
    ];
    // Saturation: mix between the luma (gray) and the color.
    let s = c.saturation;
    let sat = [
        [lr * (1.0 - s) + s, lg * (1.0 - s), lb * (1.0 - s)],
        [lr * (1.0 - s), lg * (1.0 - s) + s, lb * (1.0 - s)],
        [lr * (1.0 - s), lg * (1.0 - s), lb * (1.0 - s) + s],
    ];
    // sat * hue, then brightness and contrast: out = (m * rgb * b - 0.5) * c + 0.5.
    let mut out = [[0.0f32; 4]; 3];
    for (i, row) in out.iter_mut().enumerate() {
        for j in 0..3 {
            let v: f32 = (0..3).map(|n| sat[i][n] * hue[n][j]).sum();
            row[j] = v * c.brightness * c.contrast;
        }
        row[3] = 0.5 * (1.0 - c.contrast);
    }
    Some(out)
}

/// Normal of the line that splits the join between two segments (directions `d0`, `d1`),
/// or zero when the join must not be split.
///
/// The split line is the angle bisector at the join, so each side is closer to its own
/// segment and the two capsules meet seamlessly without overlapping. It only works when the
/// turn is gentle enough that the split line stays within both segments' reach: the line
/// crosses a segment's band (`extent` wide) at `extent * tan(turn / 2)` from the join.
/// Sharp turns fall back to overlapping round joins.
fn join_cut(d0: Vec2, d1: Vec2, len0: f32, len1: f32, extent: f32) -> Vec2 {
    let cos = d0.x * d1.x + d0.y * d1.y;
    if cos < 0.0 {
        return Vec2::ZERO;
    }
    let sin = (d0.x * d1.y - d0.y * d1.x).abs();
    let reach = extent * sin / (1.0 + cos); // extent * tan(turn / 2)
    if reach > len0.min(len1) {
        return Vec2::ZERO;
    }
    let n = d0 + d1;
    n * (1.0 / n.length())
}

pub(crate) fn rect_array(r: Rect) -> [f32; 4] {
    [r.min.x, r.min.y, r.max.x, r.max.y]
}

fn radii(c: Corners, k: f32, rect: Rect) -> [f32; 4] {
    let mut r = c.0;
    for v in &mut r {
        *v *= k;
    }
    clamp_radii(r, rect)
}

/// Keeps radii non-negative and no larger than half the shorter side.
fn clamp_radii(mut r: [f32; 4], rect: Rect) -> [f32; 4] {
    let max = 0.5 * rect.width().min(rect.height()).max(0.0);
    for v in &mut r {
        *v = v.clamp(0.0, max);
    }
    r
}

fn srgb_to_linear(c: f32) -> f32 {
    if c <= 0.04045 {
        c / 12.92
    } else {
        ((c + 0.055) / 1.055).powf(2.4)
    }
}

/// Non-premultiplied sRGB -> premultiplied, in the space colors blend in: linear light, or
/// the sRGB values themselves.
pub(crate) fn premultiplied(c: Color, blending: Blending) -> [f32; 4] {
    premultiply(blend_space(c, blending), c.a)
}

/// The rgb of `c` in the space colors blend in.
fn blend_space(c: Color, blending: Blending) -> [f32; 3] {
    [c.r, c.g, c.b].map(|v| {
        let v = v.clamp(0.0, 1.0);
        match blending {
            Blending::Linear => srgb_to_linear(v),
            Blending::Srgb => v,
        }
    })
}

fn premultiply(rgb: [f32; 3], alpha: f32) -> [f32; 4] {
    let a = alpha.clamp(0.0, 1.0);
    [rgb[0] * a, rgb[1] * a, rgb[2] * a, a]
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::paint::StrokeStyle;
    use crate::test_alloc::allocations;

    /// A list using every command kind, nested scopes included.
    fn every_command(assets: &mut Assets) -> DrawList {
        let image = assets.images.add_rgba(2, 2, vec![255; 16]);
        let icon = assets.icons.get("search").unwrap();
        let mut d = DrawList::new();
        let r = Rect::from_xywh(10.0, 10.0, 200.0, 100.0);
        d.rect(r, 6.0, Color::WHITE);
        d.rect_bordered(r, 6.0, Fill::linear(r.min, r.max, Color::BLACK, Color::WHITE), 1.0, Color::WHITE);
        let stops = Stops::new(&[(0.0, Color::BLACK), (0.5, Color::WHITE), (1.0, Color::BLACK)]);
        d.rect(r, 6.0, Fill::Radial { center: r.center(), radius: 50.0, stops });
        d.rect(r, 6.0, Fill::Conic { center: r.center(), angle: 0.5, stops });
        d.shadow(r, 6.0, Color::BLACK, 10.0, 2.0, vec2(0.0, 3.0));
        d.inner_shadow(r, 6.0, Color::BLACK, 10.0, 2.0, vec2(0.0, 3.0));
        d.push_clip(Rect::from_xywh(0.0, 0.0, 300.0, 300.0));
        d.push_transform(Transform::scale_around(r.center(), 1.3));
        d.push_opacity(0.5);
        d.cubic(r.min, r.max, r.min, r.max, StrokeStyle::new(2.0, Color::WHITE).dashed(4.0, 2.0).glow(3.0));
        d.text(r.min, "Hello, plume", crate::text::FontId::UI, 14.0, Color::WHITE);
        d.icon(Rect::from_xywh(20.0, 20.0, 16.0, 16.0), icon, Color::WHITE);
        d.image(r, image, 8.0, Color::WHITE);
        d.pop_opacity();
        d.pop_transform();
        d.push_effect(Effect {
            blur: 2.0,
            glow: Some(crate::paint::Glow { color: None, radius: 8.0, intensity: 1.0, over: true }),
            shadow: Some(crate::paint::DropShadow { color: Color::BLACK, radius: 4.0, offset: vec2(1.0, 2.0) }),
            color: ColorAdjust { saturation: 0.5, ..ColorAdjust::default() },
            ..Effect::new(r)
        });
        d.backdrop(BackdropBlur { saturation: 1.4, noise: 0.03, ..BackdropBlur::new(r, 8.0, 12.0, Color::WHITE.with_alpha(0.2)) });
        d.push_effect(Effect { opacity: 0.5, ..Effect::new(r.expand(-10.0)) });
        d.text(r.min, "nested", crate::text::FontId::MONO, 12.0, Color::WHITE);
        d.pop_effect();
        d.pop_effect();
        d.pop_clip();
        d
    }

    #[test]
    fn build_does_not_allocate_after_warm_up() {
        let mut assets = Assets::new();
        let list = every_command(&mut assets);
        let params = BuildParams { scale: 1.5, target_size: (800, 600), allow_blur: true, blending: Blending::Linear };
        let mut frame = Frame::default();
        frame.build(&list, &mut assets, &params);
        frame.build(&list, &mut assets, &params);
        assert!(frame.layers.len() == 2 && frame.backdrops.len() == 1 && !frame.gradients.is_empty());
        let before = allocations();
        frame.build(&list, &mut assets, &params);
        assert_eq!(allocations() - before, 0, "steady-state build allocated");
    }

    #[test]
    fn transforms_and_opacity_do_not_split_batches() {
        let mut assets = Assets::new();
        let mut d = DrawList::new();
        let icon = assets.icons.get("x").unwrap();
        for i in 0..10 {
            d.push_transform(Transform::translate(vec2(i as f32 * 20.0, 0.0)));
            d.push_opacity(0.5);
            d.rect(Rect::from_xywh(0.0, 0.0, 10.0, 10.0), 2.0, Color::WHITE);
            d.icon(Rect::from_xywh(0.0, 20.0, 16.0, 16.0), icon, Color::WHITE);
            d.text(vec2(0.0, 40.0), "a", crate::text::FontId::UI, 12.0, Color::WHITE);
            d.pop_opacity();
            d.pop_transform();
        }
        let mut frame = Frame::default();
        frame.build(&d, &mut assets, &BuildParams { scale: 1.0, target_size: (400, 100), allow_blur: true, blending: Blending::Linear });
        assert_eq!(frame.ops.len(), 1, "{:?}", frame.ops);
        assert_eq!(frame.instances.len(), 30);
        // Opacity is folded into the premultiplied color.
        assert!((frame.instances[0].color[3] - 0.5).abs() < 1e-6);
        assert_eq!(frame.instances[3].bounds[0], 19.0);
    }

    #[test]
    fn offscreen_content_is_culled() {
        let mut assets = Assets::new();
        let mut d = DrawList::new();
        d.rect(Rect::from_xywh(-100.0, 0.0, 50.0, 50.0), 0.0, Color::WHITE);
        d.text(vec2(0.0, 500.0), "below", crate::text::FontId::UI, 12.0, Color::WHITE);
        d.push_effect(Effect { opacity: 0.5, ..Effect::new(Rect::from_xywh(0.0, 900.0, 50.0, 50.0)) });
        d.rect(Rect::from_xywh(0.0, 900.0, 50.0, 50.0), 0.0, Color::WHITE);
        d.pop_effect();
        let mut frame = Frame::default();
        frame.build(&d, &mut assets, &BuildParams { scale: 1.0, target_size: (400, 100), allow_blur: true, blending: Blending::Linear });
        assert!(frame.instances.is_empty() && frame.layers.is_empty() && frame.ops.is_empty());
    }

    #[test]
    fn identity_color_adjust_is_skipped() {
        assert!(color_matrix(&ColorAdjust::default()).is_none());
    }

    #[test]
    fn hue_rotation_keeps_gray() {
        let m = color_matrix(&ColorAdjust { hue: 1.3, ..ColorAdjust::default() }).unwrap();
        for row in m {
            let sum: f32 = row[..3].iter().sum();
            assert!((sum - 1.0).abs() < 1e-3, "{row:?}");
        }
    }

    #[test]
    fn int_region_clamps() {
        let b = Rect::from_xywh(0.0, 0.0, 100.0, 50.0);
        assert_eq!(int_region(Rect::from_xywh(-5.5, 10.2, 20.0, 100.0), b), Some([0, 10, 15, 40]));
        assert_eq!(int_region(Rect::from_xywh(200.0, 0.0, 10.0, 10.0), b), None);
    }
}
