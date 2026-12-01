//! Everything built on the dual-Kawase blur chain: backdrop blur (frosted glass / acrylic)
//! and effect layers (content blur, blur-based glow and drop shadow, color adjust, group
//! opacity).
//!
//! A chain downsamples a source region `n` times into half-resolution float textures and
//! upsamples back to level 1 (half the source resolution). For a backdrop, the region under
//! the panel is first copied out of the target into `level0`, and the final upsample is drawn
//! straight into the target, masked by the rounded rect. For an effect layer the layer
//! texture itself is the source and each needed blur (content, glow, shadow; equal radii
//! share one chain) ends in one of three output textures, which a single composite draw then
//! combines with the sharp content.
//!
//! Scratch textures, outputs and their bind groups are created once and only recreated when
//! a larger region (or another target format) needs them; layer textures come from
//! [`LayerPool`]. The effect parameters (when they differ from the previous frame's) and the
//! pass instances (ahead of the ui instances, in their buffer) go up with the frame's other
//! buffer data ([`Effects::uploads`]).

use super::build::{rect_array, BackdropJob, LayerJob, Op, MAIN_TARGET};
use super::layers::LayerPool;
use super::timing::{GpuTimer, PassKind};
use super::shaders::{self, Pipeline, Shaders};
use super::{frame_label, joined, sampler_entry, texture_entry, Blending, GrowBuffer};

/// Most downsample levels used (blur radius up to ~2^(MAX_LEVELS + 1) physical px).
const MAX_LEVELS: usize = 6;
const LEVEL_FORMAT: wgpu::TextureFormat = wgpu::TextureFormat::Rgba16Float;
/// Blurred outputs available to one effect composite (content blur, glow, shadow).
const OUTPUTS: usize = 3;

const FLAG_DECODE_SRGB: u32 = 1;
const FLAG_ENCODE_SRGB: u32 = 2;

/// Vendors of tile-based GPUs, which clear a render target for free but pay to load it:
/// Apple, ARM (Mali), Qualcomm (Adreno), Imagination (PowerVR), Broadcom (VideoCore).
const TILED_VENDORS: [u32; 5] = [0x106B, 0x13B5, 0x5143, 0x1010, 0x14E4];

/// One down/up pass or backdrop composite (vertex instance data).
#[repr(C)]
#[derive(Clone, Copy, Debug, Default, bytemuck::Pod, bytemuck::Zeroable)]
struct PassInstance {
    /// Destination quad in NDC: x0, y0, x1, y1.
    dst: [f32; 4],
    /// Source uv for a fragment: uv = (frag_pos + origin - uv_map.xy) * uv_map.zw.
    uv_map: [f32; 4],
    /// Valid source uv range (min.xy, max.zw), inset by half a texel.
    uv_clamp: [f32; 4],
    /// Source texel size (xy) and Kawase tap offset in texels (z).
    texel: [f32; 4],
    /// Backdrop composite: rounded rect, radii, clip (global physical px).
    rect: [f32; 4],
    radii: [f32; 4],
    clip: [f32; 4],
    /// Backdrop composite: target origin (xy), saturation (z), brightness (w).
    adjust: [f32; 4],
    /// Backdrop composite: grain amount (x).
    noise: f32,
    flags: u32,
    /// Backdrop composite: how much of the blurred backdrop replaces what's there (the
    /// group opacity it was drawn with).
    opacity: f32,
    _pad: u32,
}

/// Parameters of one effect composite, read from a storage buffer by instance index.
#[repr(C)]
#[derive(Clone, Copy, Debug, Default, bytemuck::Pod, bytemuck::Zeroable)]
struct EffectParams {
    /// Quad in the parent target's NDC.
    dst: [f32; 4],
    /// Parent target origin (xy) and layer origin (zw), global physical px.
    origins: [f32; 4],
    /// Global px -> output uv: (p - layer origin) * xy; uv clamp max (zw).
    out_map: [f32; 4],
    clip: [f32; 4],
    shadow_color: [f32; 4],
    /// Offset (xy), output index (z, -1 = none).
    shadow: [f32; 4],
    glow_color: [f32; 4],
    /// Intensity (x), output index (y, -1 = none), recolor (z), additive over the content (w).
    glow: [f32; 4],
    /// Output index of blurred content (x, -1 = sharp layer), opacity (y), matrix on (z),
    /// decode sRGB (w).
    content: [f32; 4],
    matrix: [[f32; 4]; 3],
}

/// Shared textures: `levels[0]` receives backdrop copies (sRGB variant of the target
/// format); `levels[k]` is blur level k; `outputs` hold an effect's finished blurs.
struct Scratch {
    format: wgpu::TextureFormat,
    /// Allocated size of each level (`outputs` have the size of level 1).
    sizes: Vec<(u32, u32)>,
    views: Vec<wgpu::TextureView>,
    level0: wgpu::Texture,
    /// `bind_groups[k]` samples `levels[k]`.
    bind_groups: Vec<wgpu::BindGroup>,
    output_views: Vec<wgpu::TextureView>,
    outputs_bind_group: wgpu::BindGroup,
}

/// Where the output of a chain goes.
#[derive(Clone, Copy, Debug, PartialEq)]
enum ChainOutput {
    /// Scratch level 1 (backdrops: read right away by the composite).
    Level1,
    /// Effect output texture `k`.
    Output(usize),
}

/// One blur chain's passes in the pass instance buffer.
#[derive(Clone, Copy, Debug)]
struct Chain {
    first_instance: u32,
    levels: usize,
    /// Used size of each level, `[0]` being the source region.
    sizes: [(u32, u32); MAX_LEVELS + 1],
    output: ChainOutput,
    /// Kawase tap offset in texels.
    offset: f32,
}

struct BackdropPlan {
    chain: Option<Chain>,
    composite_instance: u32,
}

struct LayerPlan {
    /// Index into the layer pool.
    slot: usize,
    chains: [Option<Chain>; OUTPUTS],
}

pub(crate) struct Effects {
    down_pipeline: wgpu::RenderPipeline,
    up_pipeline: wgpu::RenderPipeline,
    backdrop_pipeline: wgpu::RenderPipeline,
    effect_pipeline: wgpu::RenderPipeline,
    texture_layout: wgpu::BindGroupLayout,
    outputs_layout: wgpu::BindGroupLayout,
    params_layout: wgpu::BindGroupLayout,
    sampler: wgpu::Sampler,
    target_format: wgpu::TextureFormat,
    blending: Blending,
    scratch: Option<Scratch>,
    pub layers: LayerPool,
    passes: Vec<PassInstance>,
    params: Vec<EffectParams>,
    params_buffer: GrowBuffer,
    params_bind_group: wgpu::BindGroup,
    /// The frame's vertex buffer, which starts with the pass instances.
    vertices: wgpu::Buffer,
    backdrop_plans: Vec<BackdropPlan>,
    layer_plans: Vec<LayerPlan>,
    /// Draw calls the prepared frame will issue for blurs and composites.
    pub draw_calls: u32,
    /// How a blur pass starts on its level (see [`Effects::new`]).
    level_load: wgpu::LoadOp<wgpu::Color>,
}

/// A blur pass's (and an effect composite's first) bind group: the source and its sampler.
pub(crate) const PASS_LAYOUT: [wgpu::BindGroupLayoutEntry; 2] = [texture_entry(0), sampler_entry(1)];
/// An effect composite's outputs: the layer, its blur and its glow, and their sampler.
pub(crate) const OUTPUTS_LAYOUT: [wgpu::BindGroupLayoutEntry; 4] =
    [texture_entry(0), texture_entry(1), texture_entry(2), sampler_entry(3)];
/// The effect parameters.
pub(crate) const PARAMS_LAYOUT: [wgpu::BindGroupLayoutEntry; 1] = [wgpu::BindGroupLayoutEntry {
    binding: 0,
    visibility: wgpu::ShaderStages::VERTEX_FRAGMENT,
    ty: wgpu::BindingType::Buffer {
        ty: wgpu::BufferBindingType::Storage { read_only: true },
        has_dynamic_offset: false,
        // One element: wgpu then checks the size when binding, not per pass.
        min_binding_size: wgpu::BufferSize::new(std::mem::size_of::<EffectParams>() as u64),
    },
    count: None,
}];

impl Effects {
    pub fn new(device: &wgpu::Device, target_format: wgpu::TextureFormat, blending: Blending, sampler: wgpu::Sampler, vertices: &wgpu::Buffer) -> Effects {
        let shaders = Shaders::new(device, shaders::BLUR_LABEL, shaders::blur_source);
        let texture_layout =
            device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor { label: Some("plume blur source"), entries: &PASS_LAYOUT });
        let outputs_layout = device
            .create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor { label: Some("plume effect outputs"), entries: &OUTPUTS_LAYOUT });
        let params_layout = device
            .create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor { label: Some("plume effect params"), entries: &PARAMS_LAYOUT });

        let pass_layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("plume blur"),
            bind_group_layouts: &[Some(&texture_layout)],
            immediate_size: 0,
        });
        let effect_layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("plume effect composite"),
            bind_group_layouts: &[Some(&texture_layout), Some(&outputs_layout), Some(&params_layout)],
            immediate_size: 0,
        });
        let attributes = wgpu::vertex_attr_array![
            0 => Float32x4, 1 => Float32x4, 2 => Float32x4, 3 => Float32x4,
            4 => Float32x4, 5 => Float32x4, 6 => Float32x4, 7 => Float32x4,
            8 => Float32, 9 => Uint32, 10 => Float32,
        ];
        let instance_buffers = [Some(wgpu::VertexBufferLayout {
            array_stride: std::mem::size_of::<PassInstance>() as u64,
            step_mode: wgpu::VertexStepMode::Instance,
            attributes: &attributes,
        })];
        let blend = Some(wgpu::BlendState::PREMULTIPLIED_ALPHA_BLENDING);
        let pipeline = |pipeline: Pipeline,
                        label: &str,
                        layout: &wgpu::PipelineLayout,
                        buffers: &[Option<wgpu::VertexBufferLayout>],
                        format: wgpu::TextureFormat,
                        blend: Option<wgpu::BlendState>| {
            let [vertex, fragment] = shaders.stages(pipeline);
            device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
                label: Some(label),
                layout: Some(layout),
                vertex: wgpu::VertexState {
                    module: &vertex.module,
                    entry_point: Some(vertex.entry),
                    compilation_options: Default::default(),
                    buffers,
                },
                primitive: wgpu::PrimitiveState { topology: wgpu::PrimitiveTopology::TriangleStrip, ..Default::default() },
                depth_stencil: None,
                multisample: wgpu::MultisampleState::default(),
                fragment: Some(wgpu::FragmentState {
                    module: &fragment.module,
                    entry_point: Some(fragment.entry),
                    compilation_options: Default::default(),
                    targets: &[Some(wgpu::ColorTargetState { format, blend, write_mask: wgpu::ColorWrites::ALL })],
                }),
                multiview_mask: None,
                cache: None,
            })
        };
        // Each compiles on a thread of its own (see `Renderer::with_blending`).
        let (down_pipeline, up_pipeline, backdrop_pipeline, effect_pipeline) = std::thread::scope(|s| {
            let down =
                s.spawn(|| pipeline(Pipeline::BlurDown, "plume blur down", &pass_layout, &instance_buffers, LEVEL_FORMAT, None));
            let up = s.spawn(|| pipeline(Pipeline::BlurUp, "plume blur up", &pass_layout, &instance_buffers, LEVEL_FORMAT, None));
            let backdrop = s.spawn(|| {
                pipeline(Pipeline::Backdrop, "plume backdrop composite", &pass_layout, &instance_buffers, target_format, blend)
            });
            let effect = pipeline(Pipeline::Effect, "plume effect composite", &effect_layout, &[], target_format, blend);
            (joined(down), joined(up), joined(backdrop), effect)
        });

        let params_buffer = GrowBuffer::cached(device, "plume effect params", wgpu::BufferUsages::STORAGE);
        let params_bind_group = create_params_bind_group(device, &params_layout, &params_buffer.buffer);
        // A blur pass overwrites every texel that later passes read (its quad covers the used
        // part of the level and reads are clamped to it), so what a level held before doesn't
        // matter. Desktop GPUs keep it for free, where clearing writes the whole texture (on
        // Intel UHD a fifth of a blur's GPU time); tile-based GPUs clear for free and pay to load.
        let info = device.adapter_info();
        let tiled = info.backend == wgpu::Backend::Metal || TILED_VENDORS.contains(&info.vendor);
        let level_load = if tiled { wgpu::LoadOp::Clear(wgpu::Color::TRANSPARENT) } else { wgpu::LoadOp::Load };
        Effects {
            down_pipeline,
            up_pipeline,
            backdrop_pipeline,
            effect_pipeline,
            texture_layout,
            outputs_layout,
            params_layout,
            sampler,
            target_format,
            blending,
            scratch: None,
            layers: LayerPool::default(),
            passes: Vec::new(),
            params: Vec::new(),
            params_buffer,
            params_bind_group,
            vertices: vertices.clone(),
            backdrop_plans: Vec::new(),
            layer_plans: Vec::new(),
            draw_calls: 0,
            level_load,
        }
    }

    /// Plans every blur and composite of the frame, makes sure scratch and layer textures
    /// exist, and fills in the pass instances and effect parameters ([`Effects::uploads`]).
    pub fn prepare(
        &mut self,
        device: &wgpu::Device,
        backdrops: &[BackdropJob],
        layers: &[LayerJob],
        ops: &[Op],
        target_format: wgpu::TextureFormat,
        target_size: (u32, u32),
    ) {
        self.passes.clear();
        self.params.clear();
        self.backdrop_plans.clear();
        self.layer_plans.clear();
        self.draw_calls = 0;
        if backdrops.is_empty() && layers.is_empty() {
            return;
        }

        // Layer textures: acquired when a layer opens and released when it closes, so
        // sequential layers share textures and only nesting needs more of them.
        for op in ops {
            match *op {
                Op::BeginLayer(i) => {
                    let [_, _, w, h] = layers[i].region;
                    let slot = self.layers.acquire(device, &self.texture_layout, &self.sampler, self.target_format, w, h);
                    self.layer_plans.push(LayerPlan { slot, chains: [None; OUTPUTS] });
                }
                Op::EndLayer(i) => self.layers.release(self.layer_plans[i].slot),
                _ => {}
            }
        }

        let max_w = backdrops.iter().map(|b| b.region[2]).chain(layers.iter().map(|l| l.region[2])).max().unwrap_or(1);
        let max_h = backdrops.iter().map(|b| b.region[3]).chain(layers.iter().map(|l| l.region[3])).max().unwrap_or(1);
        self.ensure_scratch(device, target_format, max_w, max_h);

        // Origin and size of every target, for NDC conversions.
        let target_rect = |t: usize| -> [f32; 4] {
            if t == MAIN_TARGET {
                [0.0, 0.0, target_size.0 as f32, target_size.1 as f32]
            } else {
                let [x, y, w, h] = layers[t - 1].region;
                [x as f32, y as f32, w as f32, h as f32]
            }
        };
        // With sRGB blending everything stays in sRGB values: nothing to decode or encode.
        let linear = self.blending == Blending::Linear;
        let decode = if !linear || level0_format(target_format, self.blending).is_srgb() { 0 } else { FLAG_DECODE_SRGB };
        let encode = if !linear || target_format.is_srgb() { 0 } else { FLAG_ENCODE_SRGB };
        let decode_layers = if linear { decode_layer(target_format) } else { 0 };

        for job in backdrops {
            let size = (job.region[2], job.region[3]);
            let level0_cap = self.scratch.as_ref().unwrap().sizes[0];
            let chain = (job.radius >= 0.5).then(|| self.plan_chain(size, level0_cap, job.radius, decode, ChainOutput::Level1));
            let scratch = self.scratch.as_ref().unwrap();
            let target = target_rect(job.target);
            let visible = job.rect.intersect(&job.clip);
            // Without a blur the composite reads level0 directly (saturation / grain only).
            let (src_size, src_cap, mode_flags) = match &chain {
                Some(c) => (c.sizes[1], scratch.sizes[1], 0),
                None => (size, scratch.sizes[0], decode | FLAG_SHARP),
            };
            let composite_instance = self.passes.len() as u32;
            self.passes.push(PassInstance {
                dst: ndc_rect(visible, target),
                // Global px -> source px (scale src/region) -> uv (divide by allocated size).
                uv_map: [
                    job.region[0] as f32,
                    job.region[1] as f32,
                    src_size.0 as f32 / size.0 as f32 / src_cap.0 as f32,
                    src_size.1 as f32 / size.1 as f32 / src_cap.1 as f32,
                ],
                uv_clamp: clamp_rect(src_size, src_cap),
                // The composite's upsample uses the same tap spacing as the chain's passes.
                texel: [1.0 / src_cap.0 as f32, 1.0 / src_cap.1 as f32, chain.map_or(1.0, |c| c.offset), 0.0],
                rect: rect_array(job.rect),
                radii: job.radii,
                clip: rect_array(job.clip),
                adjust: [target[0], target[1], job.saturation, job.brightness],
                noise: job.noise,
                flags: encode | mode_flags,
                opacity: job.opacity,
                _pad: 0,
            });
            self.draw_calls += 1 + chain.map_or(0, |c| 2 * c.levels as u32 - 1);
            self.backdrop_plans.push(BackdropPlan { chain, composite_instance });
        }

        for (i, job) in layers.iter().enumerate() {
            let size = (job.region[2], job.region[3]);
            let layer_cap = self.layers.size(self.layer_plans[i].slot);
            // Distinct blur radii share one chain each: [content, glow, shadow] -> output index.
            let mut radii = [0.0f32; OUTPUTS];
            let mut used = 0;
            let mut output_for = |r: f32| -> i32 {
                if let Some(k) = radii[..used].iter().position(|&x| (x - r).abs() < 0.25) {
                    return k as i32;
                }
                radii[used] = r;
                used += 1;
                used as i32 - 1
            };
            let content_out = if job.blur > 0.0 { output_for(job.blur) } else { -1 };
            let glow_out = job.glow.map_or(-1, |g| output_for(g.radius));
            let shadow_out = job.shadow.map_or(-1, |s| output_for(s.radius));
            for (k, &radius) in radii[..used].iter().enumerate() {
                let chain = self.plan_chain(size, layer_cap, radius, decode_layers, ChainOutput::Output(k));
                self.layer_plans[i].chains[k] = Some(chain);
                self.draw_calls += 2 * chain.levels as u32;
            }
            self.draw_calls += 1;

            let scratch = self.scratch.as_ref().unwrap();
            let parent = target_rect(job.parent);
            let level1 = ((size.0.div_ceil(2)) as f32, (size.1.div_ceil(2)) as f32);
            let cap1 = (scratch.sizes[1].0 as f32, scratch.sizes[1].1 as f32);
            let region = rect_from_xywh(job.region);
            let glow = job.glow;
            let shadow = job.shadow;
            self.params.push(EffectParams {
                dst: ndc_rect(region.intersect(&job.clip), parent),
                origins: [parent[0], parent[1], region.min.x, region.min.y],
                out_map: [
                    level1.0 / size.0 as f32 / cap1.0,
                    level1.1 / size.1 as f32 / cap1.1,
                    (level1.0 - 0.5) / cap1.0,
                    (level1.1 - 0.5) / cap1.1,
                ],
                clip: rect_array(job.clip),
                shadow_color: shadow.map_or([0.0; 4], |s| s.color),
                shadow: shadow.map_or([0.0, 0.0, -1.0, 0.0], |s| [s.offset.x, s.offset.y, shadow_out as f32, 0.0]),
                glow_color: glow.and_then(|g| g.color).unwrap_or([0.0; 4]),
                glow: glow.map_or([0.0, -1.0, 0.0, 0.0], |g| {
                    [g.intensity, glow_out as f32, g.color.is_some() as u32 as f32, g.over as u32 as f32]
                }),
                content: [
                    content_out as f32,
                    job.opacity,
                    job.matrix.is_some() as u32 as f32,
                    (decode_layers != 0) as u32 as f32 + 2.0 * (encode != 0) as u32 as f32,
                ],
                matrix: job.matrix.unwrap_or([[1.0, 0.0, 0.0, 0.0], [0.0, 1.0, 0.0, 0.0], [0.0, 0.0, 1.0, 0.0]]),
            });
        }
    }

    /// The effect parameters' buffer with the bytes it should hold, and the pass instances,
    /// which go at the start of the frame's vertex buffer.
    pub fn uploads(&mut self) -> (&mut GrowBuffer, &[u8], &[u8]) {
        (&mut self.params_buffer, bytemuck::cast_slice(&self.params), bytemuck::cast_slice(&self.passes))
    }

    /// Binds the effect parameters' buffer again after it was replaced by a larger one.
    pub fn rebind_params(&mut self, device: &wgpu::Device) {
        self.params_bind_group = create_params_bind_group(device, &self.params_layout, &self.params_buffer.buffer);
    }

    /// The frame's vertex buffer (it may have been replaced by a larger one).
    pub fn set_vertices(&mut self, vertices: &wgpu::Buffer) {
        self.vertices.clone_from(vertices);
    }

    /// Adds the down/up pass instances of a chain over a `size` region of a source texture
    /// allocated as `source_cap`.
    fn plan_chain(&mut self, size: (u32, u32), source_cap: (u32, u32), radius: f32, flags: u32, output: ChainOutput) -> Chain {
        let scratch = self.scratch.as_ref().unwrap();
        let (levels, offset) = iterations(radius);
        let mut sizes = [(1, 1); MAX_LEVELS + 1];
        sizes[0] = size;
        for k in 1..=levels {
            sizes[k] = (sizes[k - 1].0.div_ceil(2), sizes[k - 1].1.div_ceil(2));
        }
        let first_instance = self.passes.len() as u32;
        // Downsamples: level k-1 -> level k; the viewport is level k's used area, so the
        // quad covers all of NDC.
        for k in 1..=levels {
            let cap = if k == 1 { source_cap } else { scratch.sizes[k - 1] };
            let mut pass = pass_instance(sizes[k - 1], cap, sizes[k], scratch.sizes[k], offset);
            pass.flags = if k == 1 { flags } else { 0 };
            self.passes.push(pass);
        }
        // Upsamples: level k -> level k-1, down to level 1.
        for k in (2..=levels).rev() {
            self.passes.push(pass_instance(sizes[k], scratch.sizes[k], sizes[k - 1], scratch.sizes[k - 1], offset));
        }
        Chain { first_instance, levels, offset, sizes, output }
    }

    /// Copies a backdrop's region out of `source` (the texture of the target it's painted
    /// on) and runs its blur passes. Must be called outside any render pass.
    #[allow(clippy::too_many_arguments)]
    pub fn encode_backdrop(
        &self,
        encoder: &mut wgpu::CommandEncoder,
        source: &wgpu::Texture,
        source_origin: (u32, u32),
        index: usize,
        job: &BackdropJob,
        timer: &mut Option<GpuTimer>,
    ) {
        let scratch = self.scratch.as_ref().unwrap();
        let [x, y, w, h] = job.region;
        encoder.copy_texture_to_texture(
            wgpu::TexelCopyTextureInfo {
                texture: source,
                mip_level: 0,
                origin: wgpu::Origin3d { x: x - source_origin.0, y: y - source_origin.1, z: 0 },
                aspect: wgpu::TextureAspect::All,
            },
            wgpu::TexelCopyTextureInfo {
                texture: &scratch.level0,
                mip_level: 0,
                origin: wgpu::Origin3d::ZERO,
                aspect: wgpu::TextureAspect::All,
            },
            wgpu::Extent3d { width: w, height: h, depth_or_array_layers: 1 },
        );
        if let Some(chain) = &self.backdrop_plans[index].chain {
            self.encode_chain(encoder, chain, &scratch.bind_groups[0], timer, PassKind::Backdrop);
        }
    }

    /// Draws a backdrop's final masked upsample into the open pass of its target.
    pub fn draw_backdrop(&self, pass: &mut wgpu::RenderPass<'_>, index: usize) {
        let scratch = self.scratch.as_ref().unwrap();
        let plan = &self.backdrop_plans[index];
        let source = if plan.chain.is_some() { &scratch.bind_groups[1] } else { &scratch.bind_groups[0] };
        pass.set_pipeline(&self.backdrop_pipeline);
        pass.set_bind_group(0, source, &[]);
        pass.set_vertex_buffer(0, self.vertices.slice(..));
        pass.draw(0..4, plan.composite_instance..plan.composite_instance + 1);
    }

    /// Runs the blur chains of layer `index`. Must be called outside any render pass.
    pub fn encode_layer(&self, encoder: &mut wgpu::CommandEncoder, index: usize, timer: &mut Option<GpuTimer>) {
        let plan = &self.layer_plans[index];
        for chain in plan.chains.iter().flatten() {
            self.encode_chain(encoder, chain, self.layers.bind_group(plan.slot), timer, PassKind::Layer);
        }
    }

    /// Composites layer `index` into the open pass of its parent target.
    pub fn draw_layer(&self, pass: &mut wgpu::RenderPass<'_>, index: usize) {
        let scratch = self.scratch.as_ref().unwrap();
        pass.set_pipeline(&self.effect_pipeline);
        pass.set_bind_group(0, self.layers.bind_group(self.layer_plans[index].slot), &[]);
        pass.set_bind_group(1, &scratch.outputs_bind_group, &[]);
        pass.set_bind_group(2, &self.params_bind_group, &[]);
        pass.draw(0..4, index as u32..index as u32 + 1);
    }

    /// The texture view of a layer's pool slot (for opening its render pass).
    pub fn layer_target(&self, index: usize) -> (&wgpu::Texture, &wgpu::TextureView) {
        self.layers.target(self.layer_plans[index].slot)
    }

    fn encode_chain(
        &self,
        encoder: &mut wgpu::CommandEncoder,
        chain: &Chain,
        source: &wgpu::BindGroup,
        timer: &mut Option<GpuTimer>,
        kind: PassKind,
    ) {
        let scratch = self.scratch.as_ref().unwrap();
        let output_view = match chain.output {
            ChainOutput::Level1 => &scratch.views[1],
            ChainOutput::Output(k) => &scratch.output_views[k],
        };
        let mut instance = chain.first_instance;
        let load = self.level_load;
        let mut run = |pipeline: &wgpu::RenderPipeline, src: &wgpu::BindGroup, dst: &wgpu::TextureView| {
            let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: frame_label("plume blur pass"),
                color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                    view: dst,
                    depth_slice: None,
                    resolve_target: None,
                    ops: wgpu::Operations { load, store: wgpu::StoreOp::Store },
                })],
                timestamp_writes: timer.as_mut().and_then(|t| t.pass(kind)),
                ..Default::default()
            });
            pass.set_pipeline(pipeline);
            pass.set_bind_group(0, src, &[]);
            pass.set_vertex_buffer(0, self.vertices.slice(..));
            pass.draw(0..4, instance..instance + 1);
            instance += 1;
        };
        let levels = chain.levels;
        for k in 1..=levels {
            let src = if k == 1 { source } else { &scratch.bind_groups[k - 1] };
            let dst = if k == 1 && levels == 1 { output_view } else { &scratch.views[k] };
            run(&self.down_pipeline, src, dst);
        }
        for k in (2..=levels).rev() {
            let dst = if k == 2 { output_view } else { &scratch.views[k - 1] };
            run(&self.up_pipeline, &scratch.bind_groups[k], dst);
        }
    }

    fn ensure_scratch(&mut self, device: &wgpu::Device, format: wgpu::TextureFormat, w: u32, h: u32) {
        if let Some(s) = &self.scratch {
            if s.format == format && s.sizes[0].0 >= w && s.sizes[0].1 >= h {
                return;
            }
        }
        // Grow geometrically (and never shrink) so resizing windows doesn't reallocate every frame.
        let (old_w, old_h) = self.scratch.as_ref().map_or((0, 0), |s| s.sizes[0]);
        let w = grow(w, old_w);
        let h = grow(h, old_h);

        let create = |label: &str, size: (u32, u32), format: wgpu::TextureFormat, usage: wgpu::TextureUsages| {
            let texture = device.create_texture(&wgpu::TextureDescriptor {
                label: Some(label),
                size: wgpu::Extent3d { width: size.0, height: size.1, depth_or_array_layers: 1 },
                mip_level_count: 1,
                sample_count: 1,
                dimension: wgpu::TextureDimension::D2,
                format,
                usage,
                view_formats: &[],
            });
            let view = texture.create_view(&wgpu::TextureViewDescriptor::default());
            (texture, view)
        };
        let level_usage = wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::TEXTURE_BINDING;

        let mut sizes = Vec::with_capacity(MAX_LEVELS + 1);
        let mut views = Vec::with_capacity(MAX_LEVELS + 1);
        let mut bind_groups = Vec::with_capacity(MAX_LEVELS + 1);
        let (level0, view0) = create(
            "plume blur level0",
            (w, h),
            level0_format(format, self.blending),
            wgpu::TextureUsages::COPY_DST | wgpu::TextureUsages::TEXTURE_BINDING,
        );
        sizes.push((w, h));
        bind_groups.push(texture_bind_group(device, &self.texture_layout, &view0, &self.sampler));
        views.push(view0);
        let mut size = (w, h);
        for _ in 1..=MAX_LEVELS {
            size = (size.0.div_ceil(2), size.1.div_ceil(2));
            // Views keep their textures alive.
            let (_, view) = create("plume blur level", size, LEVEL_FORMAT, level_usage);
            bind_groups.push(texture_bind_group(device, &self.texture_layout, &view, &self.sampler));
            sizes.push(size);
            views.push(view);
        }
        let output_views: Vec<wgpu::TextureView> =
            (0..OUTPUTS).map(|_| create("plume effect output", sizes[1], LEVEL_FORMAT, level_usage).1).collect();
        let outputs_bind_group = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("plume effect outputs"),
            layout: &self.outputs_layout,
            entries: &[
                wgpu::BindGroupEntry { binding: 0, resource: wgpu::BindingResource::TextureView(&output_views[0]) },
                wgpu::BindGroupEntry { binding: 1, resource: wgpu::BindingResource::TextureView(&output_views[1]) },
                wgpu::BindGroupEntry { binding: 2, resource: wgpu::BindingResource::TextureView(&output_views[2]) },
                wgpu::BindGroupEntry { binding: 3, resource: wgpu::BindingResource::Sampler(&self.sampler) },
            ],
        });
        self.scratch = Some(Scratch { format, sizes, views, level0, bind_groups, output_views, outputs_bind_group });
    }
}

/// Backdrop composite reads level0 at full resolution (no blur: saturation / grain only).
const FLAG_SHARP: u32 = 4;

pub(crate) fn texture_bind_group(
    device: &wgpu::Device,
    layout: &wgpu::BindGroupLayout,
    view: &wgpu::TextureView,
    sampler: &wgpu::Sampler,
) -> wgpu::BindGroup {
    device.create_bind_group(&wgpu::BindGroupDescriptor {
        label: Some("plume blur source"),
        layout,
        entries: &[
            wgpu::BindGroupEntry { binding: 0, resource: wgpu::BindingResource::TextureView(view) },
            wgpu::BindGroupEntry { binding: 1, resource: wgpu::BindingResource::Sampler(sampler) },
        ],
    })
}

fn create_params_bind_group(device: &wgpu::Device, layout: &wgpu::BindGroupLayout, buffer: &wgpu::Buffer) -> wgpu::BindGroup {
    device.create_bind_group(&wgpu::BindGroupDescriptor {
        label: Some("plume effect params"),
        layout,
        entries: &[wgpu::BindGroupEntry { binding: 0, resource: buffer.as_entire_binding() }],
    })
}

/// A non-sRGB target's layers hold sRGB-encoded values that the shaders must decode.
fn decode_layer(target_format: wgpu::TextureFormat) -> u32 {
    if target_format.is_srgb() {
        0
    } else {
        FLAG_DECODE_SRGB
    }
}

/// Number of dual-Kawase levels and the tap offset (in texels) for a blur radius in physical px.
/// Each level roughly doubles the blur reach; the offset fine-tunes between powers of two.
/// Measured with a line impulse, the result is close to a gaussian with sigma ≈ radius / 2
/// (within about ±25%), matching the "blur ≈ 2 sigma" convention of shadows.
fn iterations(radius: f32) -> (usize, f32) {
    let levels = ((radius * 0.5).log2().round() as i32).clamp(1, MAX_LEVELS as i32) as usize;
    let offset = (radius / (1u32 << (levels + 1)) as f32).clamp(0.5, 1.5);
    (levels, offset)
}

/// Format of the copy of the target. Blending in linear light: its sRGB variant when it has
/// one (copies may differ in sRGB-ness only), so sampling decodes before filtering.
fn level0_format(target: wgpu::TextureFormat, blending: Blending) -> wgpu::TextureFormat {
    match blending {
        Blending::Linear => target.add_srgb_suffix(),
        Blending::Srgb => target,
    }
}

/// Instance for a pass that reads `src_used` texels of a texture allocated as `src_cap`
/// and fills `dst_used` texels of a destination allocated as `dst_cap`. The quad covers just
/// those texels (with the default viewport: a viewport per pass costs wgpu more work).
fn pass_instance(src_used: (u32, u32), src_cap: (u32, u32), dst_used: (u32, u32), dst_cap: (u32, u32), offset: f32) -> PassInstance {
    PassInstance {
        dst: [
            -1.0,
            1.0,
            dst_used.0 as f32 / dst_cap.0 as f32 * 2.0 - 1.0,
            1.0 - dst_used.1 as f32 / dst_cap.1 as f32 * 2.0,
        ],
        // Destination px -> source px (scale src/dst) -> uv (divide by allocated size).
        uv_map: [
            0.0,
            0.0,
            src_used.0 as f32 / dst_used.0 as f32 / src_cap.0 as f32,
            src_used.1 as f32 / dst_used.1 as f32 / src_cap.1 as f32,
        ],
        uv_clamp: clamp_rect(src_used, src_cap),
        texel: [1.0 / src_cap.0 as f32, 1.0 / src_cap.1 as f32, offset, 0.0],
        ..Default::default()
    }
}

/// NDC quad of a global physical rect inside a target `[x, y, w, h]`.
fn ndc_rect(r: crate::geom::Rect, target: [f32; 4]) -> [f32; 4] {
    let x0 = (r.min.x - target[0]).floor().max(0.0);
    let y0 = (r.min.y - target[1]).floor().max(0.0);
    let x1 = (r.max.x - target[0]).ceil().min(target[2]);
    let y1 = (r.max.y - target[1]).ceil().min(target[3]);
    let (x1, y1) = (x1.max(x0), y1.max(y0));
    [x0 / target[2] * 2.0 - 1.0, 1.0 - y0 / target[3] * 2.0, x1 / target[2] * 2.0 - 1.0, 1.0 - y1 / target[3] * 2.0]
}

fn rect_from_xywh(r: [u32; 4]) -> crate::geom::Rect {
    crate::geom::Rect::from_xywh(r[0] as f32, r[1] as f32, r[2] as f32, r[3] as f32)
}

/// Uv range of the used part of a texture, inset by half a texel so bilinear taps never
/// read the unused (stale) part.
fn clamp_rect(used: (u32, u32), cap: (u32, u32)) -> [f32; 4] {
    let (cw, ch) = (cap.0 as f32, cap.1 as f32);
    [0.5 / cw, 0.5 / ch, (used.0 as f32 - 0.5) / cw, (used.1 as f32 - 0.5) / ch]
}

fn grow(needed: u32, current: u32) -> u32 {
    if needed <= current {
        current
    } else {
        needed.max(current + current / 2).next_multiple_of(64)
    }
}
