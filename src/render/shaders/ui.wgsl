// The single instanced "ui" pipeline: rounded rects (solid / gradient fills, borders),
// shadows, inner shadows, stroke segments, glyphs, icons and images.
// One instance = one quad (4-vertex triangle strip). Colors arrive linear and premultiplied;
// output is premultiplied (blend: One, OneMinusSrcAlpha).

struct Globals {
    // Physical-px rect of the current render target: global coordinates of its top-left
    // texel and its (viewport) size. The main target has origin 0; effect layers don't.
    origin: vec2f,
    size: vec2f,
    // 1.0 when the target is not an sRGB format and the shader must encode itself.
    encode_srgb: f32,
}

struct Gradient {
    colors: array<vec4f, 4>,
    offsets: vec4f,
}

@group(0) @binding(0) var<uniform> globals: Globals;
@group(0) @binding(1) var glyph_atlas: texture_2d<f32>;
@group(0) @binding(2) var icon_atlas: texture_2d<f32>;
@group(0) @binding(3) var linear_sampler: sampler;
@group(0) @binding(4) var<storage, read> gradients: array<Gradient>;
@group(0) @binding(5) var image_sampler: sampler;
@group(1) @binding(0) var image: texture_2d<f32>;

const KIND_RECT: u32 = 0u;
const KIND_SHADOW: u32 = 1u;
const KIND_INNER_SHADOW: u32 = 2u;
const KIND_STROKE: u32 = 3u;
const KIND_GLYPH: u32 = 4u;
const KIND_ICON: u32 = 5u;
const KIND_IMAGE: u32 = 6u;

const FILL_SOLID: u32 = 0u;
const FILL_LINEAR: u32 = 1u;
const FILL_RADIAL: u32 = 2u;
const FILL_CONIC: u32 = 3u;

// Field meaning per kind (global physical px; see build.rs):
//   bounds  quad min.xy max.zw                         STROKE: segment start.xy end.zw
//   shape   RECT/SHADOW/INNER/IMAGE: shape min.xy max.zw
//           STROKE: join cut normals at start.xy / end.zw   GLYPH/ICON: atlas uv min.xy max.zw
//   radii   corner radii tl,tr,br,bl                   STROKE: half width, glow, dash, gap
//   color   fill / shadow / stroke / text / icon color, image tint
//   color2  RECT: border color
//   params  RECT linear: from.xy to.zw; radial: center.xy radius.z; conic: center.xy angle.z
//           SHADOW: x = sigma          INNER: hole offset.xy, spread.z, sigma.w
//           STROKE: x = distance along the polyline at start, y = quad extent around the segment
//           IMAGE: uv rect min.xy max.zw
//   clip    clip rect min.xy max.zw
//   kind    low byte: kind; bits 8..16: RECT fill mode
//   gradient  RECT gradients: index into `gradients`
struct Instance {
    @location(0) bounds: vec4f,
    @location(1) shape: vec4f,
    @location(2) radii: vec4f,
    @location(3) color: vec4f,
    @location(4) color2: vec4f,
    @location(5) params: vec4f,
    @location(6) clip: vec4f,
    @location(7) kind: u32,
    @location(8) border: f32,
    @location(9) gradient: u32,
}

struct VertexOut {
    @builtin(position) position: vec4f,
    @location(0) uv: vec2f,
    @location(1) @interpolate(flat, either) bounds: vec4f,
    @location(2) @interpolate(flat, either) shape: vec4f,
    @location(3) @interpolate(flat, either) radii: vec4f,
    @location(4) @interpolate(flat, either) color: vec4f,
    @location(5) @interpolate(flat, either) color2: vec4f,
    @location(6) @interpolate(flat, either) params: vec4f,
    @location(7) @interpolate(flat, either) clip: vec4f,
    @location(8) @interpolate(flat, either) kind: u32,
    @location(9) @interpolate(flat, either) border: f32,
    @location(10) @interpolate(flat, either) gradient: u32,
}

@vertex
fn vs_main(@builtin(vertex_index) vi: u32, inst: Instance) -> VertexOut {
    // Strip order: (0,0) (1,0) (0,1) (1,1).
    let c = vec2f(f32(vi & 1u), f32(vi >> 1u));
    var p: vec2f;
    if (inst.kind & 0xffu) == KIND_STROKE {
        // Oriented box around the segment, grown by the extent on every side.
        let a = inst.bounds.xy;
        let ab = inst.bounds.zw - a;
        let len = length(ab);
        var dir = vec2f(1.0, 0.0);
        if len > 1e-4 {
            dir = ab / len;
        }
        let normal = vec2f(-dir.y, dir.x);
        let e = inst.params.y;
        p = a + dir * mix(-e, len + e, c.x) + normal * mix(-e, e, c.y);
    } else {
        p = mix(inst.bounds.xy, inst.bounds.zw, c);
    }

    var out: VertexOut;
    let ndc = (p - globals.origin) / globals.size;
    out.position = vec4f(ndc.x * 2.0 - 1.0, 1.0 - ndc.y * 2.0, 0.0, 1.0);
    out.uv = mix(inst.shape.xy, inst.shape.zw, c);
    out.bounds = inst.bounds;
    out.shape = inst.shape;
    out.radii = inst.radii;
    out.color = inst.color;
    out.color2 = inst.color2;
    out.params = inst.params;
    out.clip = inst.clip;
    out.kind = inst.kind;
    out.border = inst.border;
    out.gradient = inst.gradient;
    return out;
}

// ---- shadows: Evan Wallace's analytic gaussian-blurred rounded rect ----
// The blur is separable for a plain box; for the rounded corners the y integral is
// approximated with 4 samples and each sample integrates the x extent of the curved row exactly.

fn gaussian(x: f32, sigma: f32) -> f32 {
    return exp(-(x * x) / (2.0 * sigma * sigma)) / (2.5066283 * sigma);
}

// Abramowitz-Stegun style approximation of erf, accurate to ~5e-4.
fn erf2(x: vec2f) -> vec2f {
    let s = sign(x);
    let a = abs(x);
    var r = 1.0 + (0.278393 + (0.230389 + 0.078108 * (a * a)) * a) * a;
    r = r * r;
    return s - s / (r * r);
}

fn shadow_row(x: f32, y: f32, sigma: f32, corner: f32, half_size: vec2f) -> f32 {
    let delta = min(half_size.y - corner - abs(y), 0.0);
    let curved = half_size.x - corner + sqrt(max(0.0, corner * corner - delta * delta));
    let integral = 0.5 + 0.5 * erf2((x + vec2f(-curved, curved)) * (0.70710678 / sigma));
    return integral.y - integral.x;
}

// Coverage of a gaussian-blurred rounded rect (min.xy, max.zw) at `p`.
fn shadow_alpha(p: vec2f, rect: vec4f, radii: vec4f, sigma: f32) -> f32 {
    let center = (rect.xy + rect.zw) * 0.5;
    let half_size = max((rect.zw - rect.xy) * 0.5, vec2f(0.0));
    let q = p - center;
    // The approximation supports one radius; use the radius of the nearest corner.
    var corner: f32;
    if q.y < 0.0 {
        corner = select(radii.x, radii.y, q.x > 0.0);
    } else {
        corner = select(radii.w, radii.z, q.x > 0.0);
    }
    corner = min(corner, min(half_size.x, half_size.y));
    let low = q.y - half_size.y;
    let high = q.y + half_size.y;
    let start = clamp(-3.0 * sigma, low, high);
    let end = clamp(3.0 * sigma, low, high);
    let step = (end - start) / 4.0;
    var y = start + step * 0.5;
    var value = 0.0;
    for (var i = 0; i < 4; i++) {
        value += shadow_row(q.x, q.y - y, sigma, corner, half_size) * gaussian(y, sigma) * step;
        y += step;
    }
    return value;
}

// ---- gradients ----

fn gradient_color(in: VertexOut, p: vec2f, mode: u32) -> vec4f {
    var t: f32;
    if mode == FILL_LINEAR {
        let d = in.params.zw - in.params.xy;
        t = dot(p - in.params.xy, d) / max(dot(d, d), 1e-6);
    } else if mode == FILL_RADIAL {
        t = length(p - in.params.xy) / in.params.z;
    } else {
        // Conic: angle from the start direction, clockwise on screen (y points down).
        let d = p - in.params.xy;
        t = fract((atan2(d.y, d.x) - in.params.z) * 0.15915494);
    }
    t = clamp(t, 0.0, 1.0);
    // A function-scope copy so the stop arrays can be indexed with the loop counter.
    var g = gradients[in.gradient];
    // Walk the (ascending) stops; padding stops repeat the last one so all four are safe.
    var c = g.colors[0];
    for (var i = 1; i < 4; i++) {
        let span = g.offsets[i] - g.offsets[i - 1];
        let w = select(step(g.offsets[i], t), clamp((t - g.offsets[i - 1]) / span, 0.0, 1.0), span > 1e-5);
        c = mix(c, g.colors[i], w);
    }
    // Dither by about +-0.5 of an 8-bit sRGB step to hide banding on dark gradients. sRGB is
    // close to sqrt(linear), so one encoded step is ~2*sqrt(l)/255 in linear (plus a floor
    // for the linear toe of the curve).
    let n = interleaved_gradient_noise(p) - 0.5;
    c = vec4f(max(c.rgb + n * (2.0 * sqrt(max(c.rgb, vec3f(0.0))) + 0.08) / 255.0, vec3f(0.0)), c.a);
    return c;
}

// ---- strokes ----

fn stroke_alpha(in: VertexOut, p: vec2f) -> f32 {
    let a = in.bounds.xy;
    let b = in.bounds.zw;
    // Interior joins: each segment owns one side of the bisector through the join, so
    // neighbors never overlap (no double blending of translucent wires and halos).
    let n0 = in.shape.xy;
    let n1 = in.shape.zw;
    if (any(n0 != vec2f(0.0)) && dot(p - a, n0) < 0.0) || (any(n1 != vec2f(0.0)) && dot(p - b, n1) >= 0.0) {
        return 0.0;
    }

    let half_width = in.radii.x;
    let glow = in.radii.y;
    let dash = in.radii.z;
    let gap = in.radii.w;

    let ab = b - a;
    let len2 = dot(ab, ab);
    var h = 0.0;
    if len2 > 1e-8 {
        h = clamp(dot(p - a, ab) / len2, 0.0, 1.0);
    }
    // Distance to the segment: capsule SDF (round caps and round joins).
    let d = length(p - a - ab * h);
    var sd = d - half_width;

    if dash > 0.0 {
        // Distance along the whole polyline, folded into one dash period.
        let s = in.params.x + h * sqrt(len2);
        let period = dash + gap;
        let ph = s - floor(s / period) * period;
        // Signed distance along the line to the dash interval [0, dash].
        var sa: f32;
        if ph <= dash {
            sa = -min(ph, dash - ph);
        } else {
            sa = min(ph - dash, period - ph);
        }
        // Each dash is a capsule: shrink it by the half width so the round caps fit in `dash`.
        sd = length(vec2f(max(sa + half_width, 0.0), d)) - half_width;
    }

    var alpha = clamp(0.5 - sd, 0.0, 1.0);
    if glow > 0.0 {
        // Soft halo with a cubic falloff that reaches zero at `glow` px from the edge.
        let x = clamp(max(sd, 0.0) / glow, 0.0, 1.0);
        let g = (1.0 - x) * (1.0 - x) * (1.0 - x);
        alpha = max(alpha, 0.55 * g);
    }
    return alpha;
}

fn rect_sd(in: VertexOut, p: vec2f) -> f32 {
    let center = (in.shape.xy + in.shape.zw) * 0.5;
    let half_size = (in.shape.zw - in.shape.xy) * 0.5;
    return sd_round_box(p - center, half_size, in.radii);
}

@fragment
fn fs_main(in: VertexOut) -> @location(0) vec4f {
    // Fragment positions are target-local; instances are in global physical px.
    let p = in.position.xy + globals.origin;
    let kind = in.kind & 0xffu;
    var color: vec4f;
    switch kind {
        case KIND_RECT: {
            let d = rect_sd(in, p);
            let mode = (in.kind >> 8u) & 0xffu;
            var fill = in.color;
            if mode != FILL_SOLID {
                fill = gradient_color(in, p, mode);
            }
            if in.border > 0.0 {
                // The border is the band -border < d <= 0; inside it the fill shows.
                let inner = clamp(0.5 - (d + in.border), 0.0, 1.0);
                fill = mix(in.color2, fill, inner);
            }
            color = fill * clamp(0.5 - d, 0.0, 1.0);
        }
        case KIND_SHADOW: {
            color = dither_alpha(in.color * shadow_alpha(p, in.shape, in.radii, in.params.x), p);
        }
        case KIND_INNER_SHADOW: {
            // Inside the rect, everything not covered by the blurred, offset and shrunk hole.
            let spread = in.params.z;
            let hole = vec4f(in.shape.xy + in.params.xy + spread, in.shape.zw + in.params.xy - spread);
            let hole_radii = max(in.radii - spread, vec4f(0.0));
            let shade = 1.0 - shadow_alpha(p, hole, hole_radii, in.params.w);
            color = dither_alpha(in.color * (shade * clamp(0.5 - rect_sd(in, p), 0.0, 1.0)), p);
        }
        case KIND_STROKE: {
            color = in.color * stroke_alpha(in, p);
        }
        case KIND_GLYPH: {
            color = in.color * textureSampleLevel(glyph_atlas, linear_sampler, in.uv, 0.0).r;
        }
        case KIND_ICON: {
            color = in.color * textureSampleLevel(icon_atlas, linear_sampler, in.uv, 0.0).r;
        }
        default: {
            // KIND_IMAGE: the uv rect is stretched over the shape; its screen-space derivatives
            // are constant, so they're computed exactly for mip selection (no fwidth needed).
            let size = in.shape.zw - in.shape.xy;
            let duv = (in.params.zw - in.params.xy) / size;
            let uv = in.params.xy + (p - in.shape.xy) * duv;
            let texel = textureSampleGrad(image, image_sampler, uv, vec2f(duv.x, 0.0), vec2f(0.0, duv.y));
            // Images are stored non-premultiplied (sRGB texture: sampling returns linear).
            let c = vec4f(texel.rgb * texel.a, texel.a);
            color = c * in.color * clamp(0.5 - rect_sd(in, p), 0.0, 1.0);
        }
    }
    color *= clip_coverage(p, in.clip);
    if globals.encode_srgb > 0.5 {
        color = encode_premultiplied(color);
    }
    return color;
}

// Resets damaged pixels (blending off, scissored to the damage) to the clear color, which
// arrives already in the target's stored form.
@fragment
fn fs_clear(in: VertexOut) -> @location(0) vec4f {
    return in.color;
}
