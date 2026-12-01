// Dual-Kawase down/upsample passes, the backdrop composite (frosted glass / acrylic) and
// the effect-layer composite (content, blur-based glow and drop shadow, color matrix,
// group opacity).

@group(0) @binding(0) var src: texture_2d<f32>;
@group(0) @binding(1) var src_sampler: sampler;

const FLAG_DECODE_SRGB: u32 = 1u; // source holds sRGB-encoded values (non-sRGB target)
const FLAG_ENCODE_SRGB: u32 = 2u; // composite into a non-sRGB target: encode the output
const FLAG_SHARP: u32 = 4u;       // backdrop without blur: read the copy 1:1

// ---------------------------------------------------------------- blur passes / backdrop

struct PassInstance {
    // Destination quad in NDC: x0, y0, x1, y1.
    @location(0) dst: vec4f,
    // Source uv for a fragment: uv = (frag_pos + origin - uv_map.xy) * uv_map.zw.
    @location(1) uv_map: vec4f,
    // Valid source uv range (min.xy, max.zw), inset by half a texel so bilinear taps stay inside.
    @location(2) uv_clamp: vec4f,
    // Source texel size in uv (xy) and the Kawase sample offset in texels (z).
    @location(3) texel: vec4f,
    // Backdrop composite only (global physical px): rounded rect, its corner radii, the clip.
    @location(4) rect: vec4f,
    @location(5) radii: vec4f,
    @location(6) clip: vec4f,
    // Backdrop composite: target origin (xy), saturation (z), brightness (w).
    @location(7) adjust: vec4f,
    @location(8) noise: f32,
    @location(9) flags: u32,
    // Backdrop composite: how much of the blurred backdrop replaces what's there.
    @location(10) opacity: f32,
}

struct PassOut {
    @builtin(position) position: vec4f,
    @location(0) @interpolate(flat, either) uv_map: vec4f,
    @location(1) @interpolate(flat, either) uv_clamp: vec4f,
    @location(2) @interpolate(flat, either) texel: vec4f,
    @location(3) @interpolate(flat, either) rect: vec4f,
    @location(4) @interpolate(flat, either) radii: vec4f,
    @location(5) @interpolate(flat, either) clip: vec4f,
    @location(6) @interpolate(flat, either) adjust: vec4f,
    @location(7) @interpolate(flat, either) noise: f32,
    @location(8) @interpolate(flat, either) flags: u32,
    @location(9) @interpolate(flat, either) opacity: f32,
}

@vertex
fn vs_pass(@builtin(vertex_index) vi: u32, inst: PassInstance) -> PassOut {
    let c = vec2f(f32(vi & 1u), f32(vi >> 1u));
    var out: PassOut;
    out.position = vec4f(mix(inst.dst.xy, inst.dst.zw, c), 0.0, 1.0);
    out.uv_map = inst.uv_map;
    out.uv_clamp = inst.uv_clamp;
    out.texel = inst.texel;
    out.rect = inst.rect;
    out.radii = inst.radii;
    out.clip = inst.clip;
    out.adjust = inst.adjust;
    out.noise = inst.noise;
    out.flags = inst.flags;
    out.opacity = inst.opacity;
    return out;
}

fn tap(in: PassOut, uv: vec2f) -> vec4f {
    let c = textureSampleLevel(src, src_sampler, clamp(uv, in.uv_clamp.xy, in.uv_clamp.zw), 0.0);
    if (in.flags & FLAG_DECODE_SRGB) != 0u {
        return vec4f(srgb_to_linear(c.rgb), c.a);
    }
    return c;
}

// Global position of the fragment (passes: origin 0, so it's the target-local position).
fn global_pos(in: PassOut) -> vec2f {
    return in.position.xy + in.adjust.xy;
}

fn source_uv(in: PassOut) -> vec2f {
    return (global_pos(in) - in.uv_map.xy) * in.uv_map.zw;
}

// Downsample to half resolution: the bilinear center tap (the 2x2 block under the
// destination pixel) weighted 4, plus four diagonal taps one source texel away.
@fragment
fn fs_down(in: PassOut) -> @location(0) vec4f {
    let uv = source_uv(in);
    let o = in.texel.xy * in.texel.z;
    var sum = tap(in, uv) * 4.0;
    sum += tap(in, uv + vec2f(-o.x, -o.y));
    sum += tap(in, uv + vec2f(o.x, -o.y));
    sum += tap(in, uv + vec2f(-o.x, o.y));
    sum += tap(in, uv + vec2f(o.x, o.y));
    return sum / 8.0;
}

// Upsample to double resolution: tent-like ring of 8 taps (axis taps one texel away
// weighted 1, diagonal taps half a texel away weighted 2).
fn upsample(in: PassOut, uv: vec2f) -> vec4f {
    let o = in.texel.xy * in.texel.z;
    var sum = tap(in, uv + vec2f(-o.x, 0.0));
    sum += tap(in, uv + vec2f(o.x, 0.0));
    sum += tap(in, uv + vec2f(0.0, -o.y));
    sum += tap(in, uv + vec2f(0.0, o.y));
    sum += tap(in, uv + vec2f(-o.x, -o.y) * 0.5) * 2.0;
    sum += tap(in, uv + vec2f(o.x, -o.y) * 0.5) * 2.0;
    sum += tap(in, uv + vec2f(-o.x, o.y) * 0.5) * 2.0;
    sum += tap(in, uv + vec2f(o.x, o.y) * 0.5) * 2.0;
    return sum / 12.0;
}

@fragment
fn fs_up(in: PassOut) -> @location(0) vec4f {
    return upsample(in, source_uv(in));
}

// Backdrop: last upsample (or the sharp copy) straight into the target, then brightness,
// saturation and grain, masked by the anti-aliased rounded rect and clip. The tint is a
// separate rect drawn right after.
@fragment
fn fs_backdrop(in: PassOut) -> @location(0) vec4f {
    let p = global_pos(in);
    let center = (in.rect.xy + in.rect.zw) * 0.5;
    let half_size = (in.rect.zw - in.rect.xy) * 0.5;
    let d = sd_round_box(p - center, half_size, in.radii);
    // A faded group (e.g. a menu closing) lets its backdrop fade back to the sharp original.
    let mask = clamp(0.5 - d, 0.0, 1.0) * clip_coverage(p, in.clip) * in.opacity;
    let uv = source_uv(in);
    var color: vec4f;
    if (in.flags & FLAG_SHARP) != 0u {
        color = tap(in, uv);
    } else {
        color = upsample(in, uv);
    }
    var rgb = color.rgb * in.adjust.w;
    let luma = dot(rgb, vec3f(0.2126, 0.7152, 0.0722));
    rgb = max(mix(vec3f(luma), rgb, in.adjust.z), vec3f(0.0));
    if in.noise > 0.0 {
        // Grain in a roughly perceptual space (sqrt ~ sRGB encode) so it shows on dark glass.
        let g = (hash_noise(p) - 0.5) * in.noise;
        let s = max(sqrt(rgb) + g, vec3f(0.0));
        rgb = s * s;
    }
    color = vec4f(rgb, color.a) * mask;
    if (in.flags & FLAG_ENCODE_SRGB) != 0u {
        color = encode_premultiplied(color);
    }
    return color;
}

// ---------------------------------------------------------------- effect composite

struct EffectParams {
    dst: vec4f,
    // Parent target origin (xy) and layer origin (zw), global physical px.
    origins: vec4f,
    // (global px - layer origin) * xy = output uv; output uv clamp max (zw).
    out_map: vec4f,
    clip: vec4f,
    shadow_color: vec4f,
    // Offset (xy), output index (z, -1 = none).
    shadow: vec4f,
    glow_color: vec4f,
    // Intensity (x), output index (y, -1 = none), recolor from alpha (z), additive over (w).
    glow: vec4f,
    // Output index of the blurred content (x, -1 = sharp layer), opacity (y), matrix on (z),
    // flags (w: 1 = decode sRGB layer, 2 = encode output).
    content: vec4f,
    matrix: array<vec4f, 3>,
}

@group(1) @binding(0) var out0: texture_2d<f32>;
@group(1) @binding(1) var out1: texture_2d<f32>;
@group(1) @binding(2) var out2: texture_2d<f32>;
@group(1) @binding(3) var out_sampler: sampler;
@group(2) @binding(0) var<storage, read> effects: array<EffectParams>;

struct EffectOut {
    @builtin(position) position: vec4f,
    @location(0) @interpolate(flat, either) index: u32,
}

@vertex
fn vs_effect(@builtin(vertex_index) vi: u32, @builtin(instance_index) ii: u32) -> EffectOut {
    let c = vec2f(f32(vi & 1u), f32(vi >> 1u));
    let e = effects[ii];
    var out: EffectOut;
    out.position = vec4f(mix(e.dst.xy, e.dst.zw, c), 0.0, 1.0);
    out.index = ii;
    return out;
}

// Bilinear sample of a blurred output at a global position (zero outside the layer region).
fn sample_output(index: f32, e: EffectParams, p: vec2f) -> vec4f {
    let uv = (p - e.origins.zw) * e.out_map.xy;
    if any(uv < vec2f(0.0)) || any(uv > e.out_map.zw + e.out_map.xy * 0.5) {
        return vec4f(0.0);
    }
    let c = clamp(uv, vec2f(0.0), e.out_map.zw);
    if index < 0.5 {
        return textureSampleLevel(out0, out_sampler, c, 0.0);
    } else if index < 1.5 {
        return textureSampleLevel(out1, out_sampler, c, 0.0);
    }
    return textureSampleLevel(out2, out_sampler, c, 0.0);
}

@fragment
fn fs_effect(in: EffectOut) -> @location(0) vec4f {
    let e = effects[in.index];
    let p = in.position.xy + e.origins.xy;
    let flags = u32(e.content.w);

    // The content: sharp layer texels (1:1) or its blurred version.
    var content: vec4f;
    if e.content.x < 0.0 {
        let texel = vec2i(floor(p - e.origins.zw));
        content = textureLoad(src, texel, 0);
        if (flags & 1u) != 0u {
            content = vec4f(srgb_to_linear(content.rgb), content.a);
        }
    } else {
        content = sample_output(e.content.x, e, p);
    }
    if e.content.z > 0.5 && content.a > 0.0 {
        // Color matrix on unpremultiplied rgb.
        let rgb = content.rgb / content.a;
        let m = e.matrix;
        let adjusted = vec3f(
            dot(m[0].xyz, rgb) + m[0].w,
            dot(m[1].xyz, rgb) + m[1].w,
            dot(m[2].xyz, rgb) + m[2].w,
        );
        content = vec4f(clamp(adjusted, vec3f(0.0), vec3f(1.0)) * content.a, content.a);
    }

    var result = content;
    var additive = vec3f(0.0);
    if e.glow.y >= 0.0 {
        let blurred = sample_output(e.glow.y, e, p);
        var glow: vec4f;
        if e.glow.z > 0.5 {
            glow = e.glow_color * blurred.a;
        } else {
            glow = blurred;
        }
        glow *= e.glow.x;
        if e.glow.w > 0.5 {
            // Neon: light added over the content and its surroundings.
            additive = glow.rgb;
        } else {
            result += vec4f(glow.rgb, min(glow.a, 1.0)) * (1.0 - result.a);
        }
    }
    if e.shadow.z >= 0.0 {
        let shadow = e.shadow_color * sample_output(e.shadow.z, e, p - e.shadow.xy).a;
        result += shadow * (1.0 - result.a);
    }
    // Additive light keeps the alpha unchanged: with premultiplied blending it adds to the parent.
    let k = e.content.y * clip_coverage(p, e.clip);
    result = vec4f(result.rgb, min(result.a, 1.0)) * k;
    additive *= k;
    if (flags & 2u) != 0u {
        // Non-sRGB target: encode the light on its own (exact over black, slightly brighter over
        // lit pixels); folding it into `result` would lose it wherever the content is transparent.
        let base = encode_premultiplied(result);
        return vec4f(base.rgb + linear_to_srgb(additive), base.a);
    }
    return vec4f(result.rgb + additive, result.a);
}
