// Helpers shared by ui.wgsl and blur.wgsl (prepended to both at shader creation).
// All distances are in physical pixels; fragment positions are pixel centers.

// Signed distance to a rounded box centered at the origin.
// `r` holds the corner radii (top-left, top-right, bottom-right, bottom-left); y points down.
fn sd_round_box(p: vec2f, half_size: vec2f, r: vec4f) -> f32 {
    var rr: f32;
    if p.y < 0.0 {
        rr = select(r.x, r.y, p.x > 0.0);
    } else {
        rr = select(r.w, r.z, p.x > 0.0);
    }
    let q = abs(p) - half_size + rr;
    return min(max(q.x, q.y), 0.0) + length(max(q, vec2f(0.0))) - rr;
}

// Coverage of the pixel centered at `p` by the clip rect (min.xy, max.zw), anti-aliased
// for fractional clip edges and exactly 0/1 for pixel-aligned ones.
fn clip_coverage(p: vec2f, clip: vec4f) -> f32 {
    let d = min(min(p.x - clip.x, clip.z - p.x), min(p.y - clip.y, clip.w - p.y));
    return clamp(d + 0.5, 0.0, 1.0);
}

fn linear_to_srgb(c: vec3f) -> vec3f {
    let lo = c * 12.92;
    let hi = 1.055 * pow(max(c, vec3f(0.0)), vec3f(1.0 / 2.4)) - 0.055;
    return select(hi, lo, c <= vec3f(0.0031308));
}

fn srgb_to_linear(c: vec3f) -> vec3f {
    let lo = c / 12.92;
    let hi = pow((max(c, vec3f(0.0)) + 0.055) / 1.055, vec3f(2.4));
    return select(hi, lo, c <= vec3f(0.04045));
}

// Encodes a linear premultiplied color for a non-sRGB target (the hardware does it for sRGB targets).
fn encode_premultiplied(c: vec4f) -> vec4f {
    if c.a <= 0.0 {
        return vec4f(0.0);
    }
    return vec4f(linear_to_srgb(c.rgb / c.a) * c.a, c.a);
}

// Interleaved gradient noise (Jimenez 2014): cheap, stable per pixel, blue-noise-like,
// in 0..1. Used for dithering.
fn interleaved_gradient_noise(p: vec2f) -> f32 {
    return fract(52.9829189 * fract(dot(floor(p), vec2f(0.06711056, 0.00583715))));
}

// Dithers the alpha of a premultiplied color by about +-0.5 of an 8-bit step, keeping its
// unpremultiplied color; hides banding in soft, wide falloffs (shadows). Exactly transparent
// and opaque pixels are left alone.
fn dither_alpha(c: vec4f, p: vec2f) -> vec4f {
    if c.a <= 0.0 || c.a >= 1.0 {
        return c;
    }
    let n = interleaved_gradient_noise(p) - 0.5;
    return c * (clamp(c.a + n / 255.0, 0.0, 1.0) / c.a);
}

// White noise in 0..1 from an integer pixel position (PCG-style hash). Used for grain.
fn hash_noise(p: vec2f) -> f32 {
    var h = u32(i32(floor(p.x))) * 747796405u + u32(i32(floor(p.y))) * 2891336453u;
    h = ((h >> ((h >> 28u) + 4u)) ^ h) * 277803737u;
    h = (h >> 22u) ^ h;
    return f32(h) / 4294967295.0;
}
