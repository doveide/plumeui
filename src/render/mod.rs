//! wgpu renderer for draw lists.
//!
//! Almost everything (rounded rects, borders, gradients, shadows, inner shadows, glow, strokes,
//! glyphs, icons and images) is one instanced pipeline: each primitive is a quad whose fragment
//! shader evaluates an SDF, so anti-aliasing needs no MSAA and interleaved shapes, text and
//! icons share a single draw call. Clips, transforms and opacity are resolved per instance on
//! the CPU (quads are trimmed and culled there too), so they never split batches. Batches
//! break only where they must: a backdrop blur (it reads what was painted before it), an
//! effect layer boundary, or a change of the sampled image.
//!
//! Frames are painted into a persistent canvas texture and only where they differ from the
//! previous frame (see the `damage` module): the draw calls are scissored to a few damage rects, and
//! effect layers and backdrop blurs outside them are skipped. A frame identical to the last
//! one does no GPU work at all. [`Renderer::present`] copies the canvas into the target (a
//! plain texture copy: swapchain contents don't survive presentation, so the canvas is what
//! keeps the unchanged pixels). A run of frames that each change everywhere (a scroll or an
//! animation of the whole window) needs no kept pixels: from its second frame on, frames are
//! painted straight into the target instead, which saves the copy.
//!
//! On frames that repaint much of the target, instances hidden under later opaque rects are
//! dropped or trimmed on the CPU before upload (see the `occlusion` module), which removes most of the
//! overdraw of stacked panels.
//!
//! GPU objects are created up front or cached; per frame the buffers are written through one
//! staging allocation and copied with the frame's commands (buffers grow geometrically; the
//! small ones skip writes of unchanged bytes; blur pass and ui instances share one vertex
//! buffer), atlas uploads only when an atlas changed, image uploads only when an image
//! changed, and one submit for the update and one for the present. Effect layers and blur
//! scratch textures are pooled. Objects made every frame (encoders, passes) carry labels only
//! in debug builds: wgpu copies labels into fresh strings.

mod blur;
mod build;
mod damage;
mod images;
mod layers;
mod occlusion;
mod shaders;
mod timing;

pub use shaders::prepare as prepare_shaders;

use std::num::NonZeroU64;
use std::time::{Duration, Instant};

use crate::assets::{Assets, ImageId};
use crate::geom::Color;
use crate::paint::DrawList;
use crate::text::Atlas;

use build::{Frame, GradientData, Instance, Op, KIND_RECT, MAIN_TARGET};
use damage::{Damage, PxRect};
use shaders::{Pipeline, Shaders};
use timing::{GpuTimer, PassKind};

/// What the last frame did: [`Renderer::render`], or [`Renderer::update`] and the
/// [`Renderer::present`] after it.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct FrameStats {
    /// Draw calls, including every blur and composite pass.
    pub draw_calls: u32,
    /// Ui instances (quads) in the frame.
    pub instances: u32,
    /// Of those, instances dropped because later opaque rects hide them, and instances drawn
    /// as smaller pieces around such rects (see [`Renderer::set_occlusion_culling`]).
    pub occluded: u32,
    pub trimmed: u32,
    /// Backdrop blurs in the frame.
    pub blurs: u32,
    /// Effect layers in the frame.
    pub layers: u32,
    /// Physical px repainted (the damage); 0 when the frame was unchanged.
    pub repainted: u64,
    /// Physical px of the whole target.
    pub target_pixels: u64,
    /// The frame was painted straight into the target rather than into the canvas and copied
    /// there (see [`Renderer::update`]).
    pub direct: bool,
    /// CPU time spent turning the draw list into instances (culling, transforms, text
    /// layout, icon rasterization).
    pub build_time: Duration,
    /// CPU time of painting the frame: build, damage, uploads, encoding and submit (part of it
    /// in `present` for a frame painted straight into the target).
    pub cpu_time: Duration,
    /// GPU execution time of the latest finished frame (usually one or two frames behind).
    /// `None` unless enabled with [`Renderer::set_gpu_timing`].
    pub gpu_time: Option<Duration>,
    /// Per-pass breakdown of `gpu_time`.
    pub gpu_passes: Option<GpuPasses>,
}

/// GPU time of one frame by kind of pass (see [`Renderer::set_gpu_timing`]).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct GpuPasses {
    /// Painting plus the present copy (the time between their two submits is not counted).
    pub total: Duration,
    /// Passes painting ui instances and composites into the canvas (or target).
    pub main: Duration,
    /// Backdrop blur down/upsample passes.
    pub backdrop: Duration,
    /// Effect layers: content passes and their blur passes.
    pub layers: Duration,
    /// [`Renderer::present`]'s copy of the canvas into the target.
    pub present: Duration,
    /// Number of timed passes.
    pub passes: u32,
}

impl GpuPasses {
    /// Painting time outside the timed passes: backdrop source copies, clears and pipeline
    /// bubbles between passes.
    pub fn other(&self) -> Duration {
        self.total.saturating_sub(self.main + self.backdrop + self.layers + self.present)
    }
}

#[repr(C)]
#[derive(Clone, Copy, PartialEq, bytemuck::Pod, bytemuck::Zeroable)]
struct Globals {
    origin: [f32; 2],
    size: [f32; 2],
    encode_srgb: f32,
    _pad: [f32; 3],
}

/// A GPU buffer that is reused across frames and grows (to a power of two) when needed. Each
/// buffer has a single usage: wgpu records a barrier whenever a buffer's usage differs from
/// the previous pass's. Its data goes up through [`upload`].
pub(crate) struct GrowBuffer {
    buffer: wgpu::Buffer,
    label: &'static str,
    usage: wgpu::BufferUsages,
    /// What the buffer holds, kept by [`GrowBuffer::cached`] buffers to skip identical writes.
    contents: Option<Vec<u8>>,
}

impl GrowBuffer {
    fn new(device: &wgpu::Device, label: &'static str, usage: wgpu::BufferUsages) -> GrowBuffer {
        let usage = usage | wgpu::BufferUsages::COPY_DST;
        let buffer = device.create_buffer(&wgpu::BufferDescriptor { label: Some(label), size: 16 * 1024, usage, mapped_at_creation: false });
        GrowBuffer { buffer, label, usage, contents: None }
    }

    /// A buffer that skips writes of the bytes it already holds; for small data that often
    /// stays the same between frames.
    fn cached(device: &wgpu::Device, label: &'static str, usage: wgpu::BufferUsages) -> GrowBuffer {
        GrowBuffer { contents: Some(Vec::new()), ..GrowBuffer::new(device, label, usage) }
    }

    /// Makes room for `size` bytes; returns true when the buffer was replaced by a larger one.
    fn reserve(&mut self, device: &wgpu::Device, size: u64) -> bool {
        if size <= self.buffer.size() {
            return false;
        }
        self.buffer = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some(self.label),
            size: size.next_power_of_two(),
            usage: self.usage,
            mapped_at_creation: false,
        });
        // The new buffer holds nothing yet.
        if let Some(contents) = &mut self.contents {
            contents.clear();
        }
        true
    }

    /// Whether a cached buffer holds `data` already; if not, `data` is what it will hold.
    fn holds(&mut self, data: &[u8]) -> bool {
        let Some(contents) = &mut self.contents else {
            return false;
        };
        if contents.as_slice() == data {
            return true;
        }
        contents.clear();
        contents.extend_from_slice(data);
        false
    }
}

/// Staging memory comes in chunks of this size; a frame that uploads more gets a chunk of its
/// own, a power of two so that later frames can reuse it.
const STAGING_CHUNK: u64 = 256 * 1024;

/// Writes each buffer's `parts` (back to back from offset 0) through one staging allocation
/// and records copying them into `encoder`: a `Queue::write_buffer` per buffer would have wgpu
/// create, and later destroy, a staging buffer for each. Buffers too small are replaced, and
/// cached ones that hold the bytes already are skipped. Returns which buffers were replaced.
fn upload<const N: usize>(
    device: &wgpu::Device,
    belt: &mut wgpu::util::StagingBelt,
    encoder: &mut wgpu::CommandEncoder,
    mut jobs: [(&mut GrowBuffer, &[&[u8]]); N],
) -> [bool; N] {
    let mut replaced = [false; N];
    let mut sizes = [0u64; N];
    for (i, (buffer, parts)) in jobs.iter_mut().enumerate() {
        let size: u64 = parts.iter().map(|p| p.len() as u64).sum();
        if size == 0 {
            continue;
        }
        // All 32-bit values, as buffer copies need.
        debug_assert!(size.is_multiple_of(wgpu::COPY_BUFFER_ALIGNMENT));
        replaced[i] = buffer.reserve(device, size);
        // A cached buffer takes one part (its comparison doesn't see part bounds).
        debug_assert!(buffer.contents.is_none() || parts.len() == 1);
        if !buffer.holds(parts[0]) {
            sizes[i] = size;
        }
    }
    let total: u64 = sizes.iter().sum();
    let Some(total) = NonZeroU64::new(total) else {
        return replaced;
    };
    let alignment = NonZeroU64::new(wgpu::COPY_BUFFER_ALIGNMENT).unwrap();
    let slice = belt.allocate(total.checked_next_power_of_two().unwrap(), alignment);
    let (staging, base) = (slice.buffer(), slice.offset());
    let mut view = slice.get_mapped_range_mut().expect("plume: staging memory not mapped");
    let mut at = 0;
    for ((buffer, parts), size) in jobs.iter().zip(sizes) {
        if size == 0 {
            continue;
        }
        encoder.copy_buffer_to_buffer(staging, base + at as u64, &buffer.buffer, 0, size);
        for part in parts.iter() {
            view.slice(at..at + part.len()).copy_from_slice(part);
            at += part.len();
        }
    }
    replaced
}

fn frame_encoder(device: &wgpu::Device) -> wgpu::CommandEncoder {
    device.create_command_encoder(&wgpu::CommandEncoderDescriptor { label: frame_label("plume frame") })
}

/// Label of an object made every frame: only in debug builds (wgpu copies each label into
/// new strings, heap allocations per pass and encoder).
pub(crate) fn frame_label(label: &'static str) -> Option<&'static str> {
    cfg!(debug_assertions).then_some(label)
}

/// What a scoped thread returned; its panic (a wgpu validation error, say) goes on here.
pub(crate) fn joined<T>(thread: std::thread::ScopedJoinHandle<'_, T>) -> T {
    thread.join().unwrap_or_else(|panic| std::panic::resume_unwind(panic))
}

/// A filterable 2D float texture read by fragment shaders.
pub(crate) const fn texture_entry(binding: u32) -> wgpu::BindGroupLayoutEntry {
    wgpu::BindGroupLayoutEntry {
        binding,
        visibility: wgpu::ShaderStages::FRAGMENT,
        ty: wgpu::BindingType::Texture {
            sample_type: wgpu::TextureSampleType::Float { filterable: true },
            view_dimension: wgpu::TextureViewDimension::D2,
            multisampled: false,
        },
        count: None,
    }
}

/// A filtering sampler for fragment shaders.
pub(crate) const fn sampler_entry(binding: u32) -> wgpu::BindGroupLayoutEntry {
    wgpu::BindGroupLayoutEntry {
        binding,
        visibility: wgpu::ShaderStages::FRAGMENT,
        ty: wgpu::BindingType::Sampler(wgpu::SamplerBindingType::Filtering),
        count: None,
    }
}

/// The ui pipeline's bind group 0: globals, the glyph and icon atlases, their sampler, the
/// gradient stops and the image sampler (ui.wgsl).
pub(crate) const UI_LAYOUT: [wgpu::BindGroupLayoutEntry; 6] = [
    wgpu::BindGroupLayoutEntry {
        binding: 0,
        visibility: wgpu::ShaderStages::VERTEX_FRAGMENT,
        ty: wgpu::BindingType::Buffer {
            ty: wgpu::BufferBindingType::Uniform,
            has_dynamic_offset: false,
            min_binding_size: NonZeroU64::new(std::mem::size_of::<Globals>() as u64),
        },
        count: None,
    },
    texture_entry(1),
    texture_entry(2),
    sampler_entry(3),
    wgpu::BindGroupLayoutEntry {
        binding: 4,
        visibility: wgpu::ShaderStages::FRAGMENT,
        ty: wgpu::BindingType::Buffer {
            ty: wgpu::BufferBindingType::Storage { read_only: true },
            has_dynamic_offset: false,
            // One element: wgpu then checks the size when binding, not per pass.
            min_binding_size: NonZeroU64::new(std::mem::size_of::<GradientData>() as u64),
        },
        count: None,
    },
    sampler_entry(5),
];

/// An R8 coverage atlas mirrored on the GPU (glyphs or icons).
struct AtlasTexture {
    texture: wgpu::Texture,
    view: wgpu::TextureView,
    size: (u32, u32),
    generation: u64,
}

impl AtlasTexture {
    fn new(device: &wgpu::Device, label: &str, width: u32, height: u32) -> AtlasTexture {
        let texture = device.create_texture(&wgpu::TextureDescriptor {
            label: Some(label),
            size: wgpu::Extent3d { width, height, depth_or_array_layers: 1 },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: wgpu::TextureFormat::R8Unorm,
            usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST,
            view_formats: &[],
        });
        let view = texture.create_view(&wgpu::TextureViewDescriptor::default());
        AtlasTexture { texture, view, size: (width, height), generation: 0 }
    }

    /// Uploads `atlas` if its generation changed; returns true when the texture was recreated.
    fn upload(&mut self, device: &wgpu::Device, queue: &wgpu::Queue, label: &str, atlas: &Atlas) -> bool {
        if atlas.generation == self.generation || atlas.width == 0 || atlas.height == 0 {
            return false;
        }
        let recreated = (atlas.width, atlas.height) != self.size;
        if recreated {
            *self = AtlasTexture::new(device, label, atlas.width, atlas.height);
        }
        queue.write_texture(
            self.texture.as_image_copy(),
            &atlas.pixels,
            wgpu::TexelCopyBufferLayout { offset: 0, bytes_per_row: Some(atlas.width), rows_per_image: Some(atlas.height) },
            wgpu::Extent3d { width: atlas.width, height: atlas.height, depth_or_array_layers: 1 },
        );
        self.generation = atlas.generation;
        recreated
    }
}

/// The persistent frame: painted incrementally, then copied into the target.
struct Canvas {
    texture: wgpu::Texture,
    view: wgpu::TextureView,
}

/// Everything besides the draw list that decides the canvas' pixels; when it changes, the
/// whole canvas is repainted.
#[derive(Clone, Copy, PartialEq)]
struct FrameKey {
    size: (u32, u32),
    format: wgpu::TextureFormat,
    scale: u32,
    clear: [u32; 4],
    /// Glyph and icon atlas epochs: uvs handed out before an epoch change may now point at
    /// other glyphs.
    epochs: (u64, u64),
}

/// What [`Renderer::update`] knows of the target its frame will be presented to: that of the
/// last [`Renderer::present`].
#[derive(Clone, Copy)]
struct TargetInfo {
    format: wgpu::TextureFormat,
    size: (u32, u32),
    usage: wgpu::TextureUsages,
}

impl TargetInfo {
    fn of(target: &wgpu::Texture) -> TargetInfo {
        TargetInfo { format: target.format(), size: (target.width(), target.height()), usage: target.usage() }
    }

    /// Whether a frame of `size` built for `format` can be painted straight into the target;
    /// with backdrop `blurs`, which copy from it, it needs `COPY_SRC`.
    fn takes(&self, format: wgpu::TextureFormat, size: (u32, u32), blurs: bool) -> bool {
        self.format == format
            && self.size == size
            && self.usage.contains(wgpu::TextureUsages::RENDER_ATTACHMENT)
            && (!blurs || self.usage.contains(wgpu::TextureUsages::COPY_SRC))
    }
}

/// A frame whose data is uploaded, its passes not recorded yet.
struct Prepared {
    /// Holds the frame's buffer copies; the passes go after them.
    encoder: wgpu::CommandEncoder,
    /// Index of the clear quad among the ui instances.
    clear_instance: u32,
    clear: Color,
}

/// Where the frame of the last update is.
enum Shown {
    /// In the canvas (unless `canvas_key` is `None`): present copies it.
    Canvas,
    /// Not painted yet: present paints it, straight into the target when it can.
    Pending(Prepared),
    /// Painted straight into a target, not into the canvas. Its data is still uploaded, so
    /// another present paints it again.
    Drawn { clear_instance: u32, clear: Color },
}

/// The space translucent colors mix in.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Blending {
    /// Linear light: what light does (translucent white over a dark color reads brighter).
    #[default]
    Linear,
    /// The sRGB values themselves, as browsers, Figma and FigCraft mix them: a design's
    /// translucent layers look as designed. Needs a target format without the sRGB suffix.
    Srgb,
}

pub struct Renderer {
    format: wgpu::TextureFormat,
    blending: Blending,
    pipeline: wgpu::RenderPipeline,
    /// Same shader, blending off: resets damaged pixels to the clear color.
    clear_pipeline: wgpu::RenderPipeline,
    /// Drops or trims what later opaque rects hide (see [`occlusion`]).
    culler: occlusion::Culler,
    bind_layout: wgpu::BindGroupLayout,
    /// Ui bind group of each target (`MAIN_TARGET`, then layer i + 1): they differ in the
    /// globals they bind. Made on demand, dropped when a bound resource is replaced.
    bind_groups: Vec<wgpu::BindGroup>,
    linear_sampler: wgpu::Sampler,
    image_sampler: wgpu::Sampler,
    globals_buffer: GrowBuffer,
    /// Byte stride between per-target globals (the uniform offset alignment).
    globals_stride: u64,
    globals: Vec<u8>,
    glyph_atlas: AtlasTexture,
    icon_atlas: AtlasTexture,
    gradient_buffer: GrowBuffer,
    /// Vertex data of the frame: the blur pass instances, then the ui instances.
    vertex_buffer: GrowBuffer,
    /// Where the ui instances start in `vertex_buffer`.
    instances_offset: u64,
    /// Staging memory of the uploads (see [`upload`]).
    belt: wgpu::util::StagingBelt,
    images: images::ImageCache,
    effects: blur::Effects,
    frame: Frame,
    targets: Vec<usize>,
    canvas: Option<Canvas>,
    /// What the canvas was painted with, while it holds the last frame (`None`: it holds an
    /// older frame or nothing).
    canvas_key: Option<FrameKey>,
    /// What the last frame was built with (any change repaints everything).
    last_key: Option<FrameKey>,
    /// The last frame changed everywhere.
    everywhere: bool,
    shown: Shown,
    /// The target of the last present: where the next frames likely go.
    present_target: Option<TargetInfo>,
    damage: Damage,
    stats: FrameStats,
    timer: Option<GpuTimer>,
    /// See [`Renderer::set_occlusion_culling`].
    occlusion: bool,
}

impl Renderer {
    /// Usages a target texture must have: the canvas is copied into it. A target without
    /// `COPY_DST` is painted directly instead (every frame in full; backdrop blur then needs
    /// `COPY_SRC` on the target and degrades to its tint without it). With `COPY_SRC` as well,
    /// frames that change everywhere are painted straight into the target even when they have
    /// backdrop blurs (see [`Renderer::update`]).
    pub const TARGET_USAGE: wgpu::TextureUsages =
        wgpu::TextureUsages::RENDER_ATTACHMENT.union(wgpu::TextureUsages::COPY_DST);

    /// What to ask of a device made to draw with plume: the adapter's own limits, with D3D12's
    /// descriptor heap sized for a UI (65,536 live bindings rather than 1,000,000), GPU memory
    /// taken in small blocks, and on DX12 passthrough shaders (for [`prepare_shaders`]). wgpu's
    /// defaults suit games: the heap and the 128 + 64 MB first memory blocks they set up cost
    /// ~250 MB of memory and ~40 ms as the device is made. Add the features you need to
    /// `required_features`.
    pub fn device_descriptor(adapter: &wgpu::Adapter) -> wgpu::DeviceDescriptor<'static> {
        let limits = adapter.limits();
        let passthrough = adapter.get_info().backend == wgpu::Backend::Dx12
            && adapter.features().contains(wgpu::Features::PASSTHROUGH_SHADERS);
        wgpu::DeviceDescriptor {
            label: Some("plume device"),
            required_features: if passthrough { wgpu::Features::PASSTHROUGH_SHADERS } else { wgpu::Features::empty() },
            required_limits: wgpu::Limits { max_non_sampler_bindings: limits.max_non_sampler_bindings.min(65_536), ..limits },
            memory_hints: wgpu::MemoryHints::MemoryUsage,
            ..Default::default()
        }
    }

    /// `format` is the target format (normally an sRGB surface format). Colors blend in
    /// linear light; see [`Renderer::with_blending`].
    pub fn new(device: &wgpu::Device, queue: &wgpu::Queue, format: wgpu::TextureFormat) -> Renderer {
        Renderer::with_blending(device, queue, format, Blending::Linear)
    }

    /// A renderer whose colors blend in `blending`. [`Blending::Srgb`] needs a `format`
    /// without the sRGB suffix (the values written are the sRGB values).
    pub fn with_blending(device: &wgpu::Device, queue: &wgpu::Queue, format: wgpu::TextureFormat, blending: Blending) -> Renderer {
        assert!(
            blending == Blending::Linear || !format.is_srgb(),
            "plume: sRGB blending needs a target format without the sRGB suffix, not {format:?}"
        );
        let shaders = Shaders::new(device, shaders::UI_LABEL, shaders::ui_source);
        let bind_layout =
            device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor { label: Some("plume ui"), entries: &UI_LAYOUT });
        let images = images::ImageCache::new(device, queue, blending);
        let pipeline_layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("plume ui"),
            bind_group_layouts: &[Some(&bind_layout), Some(images.layout())],
            immediate_size: 0,
        });
        let attributes = wgpu::vertex_attr_array![
            0 => Float32x4, 1 => Float32x4, 2 => Float32x4, 3 => Float32x4,
            4 => Float32x4, 5 => Float32x4, 6 => Float32x4,
            7 => Uint32, 8 => Float32, 9 => Uint32,
        ];
        let ui_pipeline = |pipeline: Pipeline, label: &str, blend: Option<wgpu::BlendState>| {
            let [vertex, fragment] = shaders.stages(pipeline);
            device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
                label: Some(label),
                layout: Some(&pipeline_layout),
                vertex: wgpu::VertexState {
                    module: &vertex.module,
                    entry_point: Some(vertex.entry),
                    compilation_options: Default::default(),
                    buffers: &[Some(wgpu::VertexBufferLayout {
                        array_stride: std::mem::size_of::<Instance>() as u64,
                        step_mode: wgpu::VertexStepMode::Instance,
                        attributes: &attributes,
                    })],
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
        let linear_sampler = device.create_sampler(&wgpu::SamplerDescriptor {
            label: Some("plume linear clamp"),
            mag_filter: wgpu::FilterMode::Linear,
            min_filter: wgpu::FilterMode::Linear,
            ..Default::default()
        });
        let image_sampler = device.create_sampler(&wgpu::SamplerDescriptor {
            label: Some("plume image"),
            mag_filter: wgpu::FilterMode::Linear,
            min_filter: wgpu::FilterMode::Linear,
            mipmap_filter: wgpu::MipmapFilterMode::Linear,
            ..Default::default()
        });
        let globals_stride = (std::mem::size_of::<Globals>() as u64)
            .next_multiple_of(device.limits().min_uniform_buffer_offset_alignment as u64);
        let globals_buffer = GrowBuffer::cached(device, "plume globals", wgpu::BufferUsages::UNIFORM);
        // 1x1 placeholders until the first atlas uploads.
        let glyph_atlas = AtlasTexture::new(device, "plume glyph atlas", 1, 1);
        let icon_atlas = AtlasTexture::new(device, "plume icon atlas", 1, 1);
        let gradient_buffer = GrowBuffer::cached(device, "plume gradients", wgpu::BufferUsages::STORAGE);
        let vertex_buffer = GrowBuffer::new(device, "plume instances", wgpu::BufferUsages::VERTEX);
        // Compiling the pipelines is most of what making a renderer costs (FXC, DX12's shader
        // compiler, takes ~0.1 s over the ui shader alone, unless `prepare_shaders` compiled them
        // already): each compiles on a thread of its own.
        let (pipeline, clear_pipeline, effects) = std::thread::scope(|s| {
            let clear = s.spawn(|| ui_pipeline(Pipeline::Clear, "plume clear", None));
            let effects =
                s.spawn(|| blur::Effects::new(device, format, blending, linear_sampler.clone(), &vertex_buffer.buffer));
            let pipeline = ui_pipeline(Pipeline::Ui, "plume ui", Some(wgpu::BlendState::PREMULTIPLIED_ALPHA_BLENDING));
            (pipeline, joined(clear), joined(effects))
        });

        Renderer {
            format,
            blending,
            pipeline,
            clear_pipeline,
            culler: occlusion::Culler::default(),
            bind_layout,
            bind_groups: Vec::new(),
            effects,
            linear_sampler,
            image_sampler,
            globals_buffer,
            globals_stride,
            globals: Vec::new(),
            glyph_atlas,
            icon_atlas,
            gradient_buffer,
            vertex_buffer,
            instances_offset: 0,
            images,
            frame: Frame::default(),
            targets: Vec::new(),
            belt: wgpu::util::StagingBelt::new(device.clone(), STAGING_CHUNK),
            canvas: None,
            canvas_key: None,
            last_key: None,
            everywhere: false,
            shown: Shown::Canvas,
            present_target: None,
            damage: Damage::default(),
            stats: FrameStats::default(),
            timer: None,
            occlusion: true,
        }
    }

    /// Turns GPU timing ([`FrameStats::gpu_time`], [`FrameStats::gpu_passes`]) on or off.
    /// Needs a device created with `wgpu::Features::TIMESTAMP_QUERY`; returns whether timing
    /// is active. Costs two timestamps per pass, two empty passes and a small readback per frame.
    pub fn set_gpu_timing(&mut self, device: &wgpu::Device, queue: &wgpu::Queue, enabled: bool) -> bool {
        if !enabled {
            self.timer = None;
        } else if self.timer.is_none() {
            self.timer = GpuTimer::new(device, queue);
        }
        self.timer.is_some()
    }

    /// Turns occlusion culling on (the default) or off: on the CPU, instances that later
    /// opaque rects hide entirely are dropped and big partly hidden ones are drawn as smaller
    /// pieces (the `occlusion` module). It only runs when at least a quarter of the target is
    /// repainted; below that the damage scissor already bounds the overdraw. The output is
    /// the same either way; this exists to measure and verify it.
    pub fn set_occlusion_culling(&mut self, enabled: bool) {
        self.occlusion = enabled;
    }

    /// Forgets the canvas content: the next frame is repainted in full (e.g. to measure
    /// full-frame cost). Resizes, scale and clear color changes and atlas resets do this by
    /// themselves.
    pub fn invalidate(&mut self) {
        self.canvas_key = None;
    }

    /// Clears `target` to `clear` and paints `list` onto it, then submits.
    ///
    /// With `COPY_DST` on the target (see [`Renderer::TARGET_USAGE`]) this is
    /// [`update`](Renderer::update) followed by [`present`](Renderer::present): only what
    /// changed since the previous frame is repainted. Otherwise the target is painted in full.
    #[allow(clippy::too_many_arguments)]
    pub fn render(
        &mut self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        target: &wgpu::Texture,
        list: &DrawList,
        assets: &mut Assets,
        scale_factor: f32,
        clear: Color,
    ) {
        let size = (target.width(), target.height());
        if self.can_present_to(target) {
            self.update(device, queue, list, assets, size, scale_factor, clear);
            self.present(device, queue, target);
        } else {
            self.paint_into(device, queue, target, list, assets, size, scale_factor, clear);
        }
    }

    /// Whether [`present`](Renderer::present) can copy into `target`: it has `COPY_DST` and
    /// the renderer's format (up to sRGB-ness).
    pub fn can_present_to(&self, target: &wgpu::Texture) -> bool {
        target.usage().contains(wgpu::TextureUsages::COPY_DST)
            && target.format().remove_srgb_suffix() == self.format.remove_srgb_suffix()
    }

    /// Paints `list` into the renderer's canvas of `size` physical px, repainting only what
    /// differs from the previous frame, and submits. Returns false when the frame is identical
    /// to the previous one (no GPU work was done; the canvas still holds it).
    ///
    /// The GPU work is submitted right away, so a shell can call this before acquiring its
    /// swapchain image and then [`present`](Renderer::present) into it. Except in a run of
    /// frames that each change everywhere (a scroll or an animation of the whole window): from
    /// the second on, when the target of the last `present` can take the frame (the
    /// renderer's format, the frame's size, and `COPY_SRC` for backdrop blurs), the frame is
    /// left to `present`, which paints it straight into its target and so saves the copy.
    #[allow(clippy::too_many_arguments)]
    pub fn update(
        &mut self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        list: &DrawList,
        assets: &mut Assets,
        size: (u32, u32),
        scale_factor: f32,
        clear: Color,
    ) -> bool {
        let start = Instant::now();
        self.flush_pending(queue);
        let build_time = self.build(list, assets, size, scale_factor, true);
        let key = FrameKey {
            size,
            format: self.format,
            scale: scale_factor.to_bits(),
            clear: [clear.r.to_bits(), clear.g.to_bits(), clear.b.to_bits(), clear.a.to_bits()],
            epochs: (assets.fonts.atlas_epoch(), assets.icons.atlas_epoch()),
        };
        let recreated = self.ensure_canvas(device, size);
        // What changed since the last frame: everything, when what it's built with changed.
        let forced = recreated || self.last_key != Some(key);
        self.last_key = Some(key);
        self.damage.compute(&self.frame, &assets.images, size, forced);
        // Straight into the target only after a frame that changed everywhere too: the canvas
        // misses both, so the next frame that changes less repaints all of it, which a single
        // change of everything shouldn't cost.
        let everywhere = self.damage.full;
        let after_everywhere = std::mem::replace(&mut self.everywhere, everywhere);
        let blurs = !self.frame.backdrops.is_empty();
        let defer = everywhere && after_everywhere && self.present_target.is_some_and(|t| t.takes(self.format, size, blurs));
        if !defer && self.canvas_key != Some(key) {
            // The canvas doesn't hold the previous frame: repaint all of it.
            self.damage.widen_to_full(size);
        }
        let mut stats = self.frame_stats(size, build_time);
        if self.damage.rects.is_empty() {
            stats.gpu_time = self.stats.gpu_time;
            stats.gpu_passes = self.stats.gpu_passes;
            stats.cpu_time = start.elapsed();
            self.stats = stats;
            return false;
        }
        let prepared = self.prepare(device, queue, assets, size, self.format, clear, &mut stats);
        stats.cpu_time = start.elapsed();
        self.stats = stats;
        if defer {
            self.canvas_key = None;
            self.shown = Shown::Pending(prepared);
        } else {
            self.draw(device, queue, prepared, None, self.format);
            self.canvas_key = Some(key);
            self.shown = Shown::Canvas;
        }
        true
    }

    /// Shows the frame of the last [`update`](Renderer::update) in `target`, which must satisfy
    /// [`can_present_to`](Renderer::can_present_to), and submits. That copies the canvas into
    /// `target`, unless `update` left the frame to `present`: then it's painted straight into
    /// `target` when that can take it (else into the canvas, then copied). A target larger than
    /// the canvas (a surface kept bigger than its window while it resizes) is cleared to
    /// transparent first, so its spare area never shows an older frame.
    pub fn present(&mut self, device: &wgpu::Device, queue: &wgpu::Queue, target: &wgpu::Texture) {
        self.present_target = Some(TargetInfo::of(target));
        let prepared = match std::mem::replace(&mut self.shown, Shown::Canvas) {
            Shown::Canvas => {
                self.copy_canvas(device, queue, target);
                return;
            }
            Shown::Pending(prepared) => prepared,
            Shown::Drawn { clear_instance, clear } => Prepared { encoder: frame_encoder(device), clear_instance, clear },
        };
        let (clear_instance, clear) = (prepared.clear_instance, prepared.clear);
        let size = self.last_key.map_or((0, 0), |k| k.size);
        if TargetInfo::of(target).takes(self.format, size, !self.frame.backdrops.is_empty()) {
            self.draw(device, queue, prepared, Some(target), self.format);
            self.shown = Shown::Drawn { clear_instance, clear };
        } else {
            self.draw(device, queue, prepared, None, self.format);
            self.canvas_key = self.last_key;
            self.copy_canvas(device, queue, target);
        }
    }

    /// Copies the canvas into `target` and submits (see [`Renderer::present`]).
    fn copy_canvas(&mut self, device: &wgpu::Device, queue: &wgpu::Queue, target: &wgpu::Texture) {
        let Some(canvas) = &self.canvas else { return };
        let mut encoder = device.create_command_encoder(&wgpu::CommandEncoderDescriptor { label: frame_label("plume present") });
        let width = canvas.texture.width().min(target.width());
        let height = canvas.texture.height().min(target.height());
        if let Some(timer) = &mut self.timer {
            timer.resume(&mut encoder);
        }
        if (target.width(), target.height()) != (width, height) {
            let view = target.create_view(&wgpu::TextureViewDescriptor::default());
            encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: frame_label("plume present clear"),
                color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                    view: &view,
                    depth_slice: None,
                    resolve_target: None,
                    ops: wgpu::Operations { load: wgpu::LoadOp::Clear(wgpu::Color::TRANSPARENT), store: wgpu::StoreOp::Store },
                })],
                ..Default::default()
            });
        }
        encoder.copy_texture_to_texture(
            canvas.texture.as_image_copy(),
            target.as_image_copy(),
            wgpu::Extent3d { width, height, depth_or_array_layers: 1 },
        );
        if let Some(timer) = &mut self.timer {
            timer.end_frame(&mut encoder);
        }
        queue.submit([encoder.finish()]);
        if let Some(timer) = &mut self.timer {
            timer.after_submit();
        }
    }

    /// Paints `list` in full straight into `target` (one without `COPY_DST`) and submits.
    #[allow(clippy::too_many_arguments)]
    fn paint_into(
        &mut self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        target: &wgpu::Texture,
        list: &DrawList,
        assets: &mut Assets,
        size: (u32, u32),
        scale_factor: f32,
        clear: Color,
    ) {
        let start = Instant::now();
        self.flush_pending(queue);
        // Backdrop blurs copy from the target.
        let build_time = self.build(list, assets, size, scale_factor, target.usage().contains(wgpu::TextureUsages::COPY_SRC));
        // The canvas misses this frame: an update after this repaints all of it.
        self.canvas_key = None;
        self.last_key = None;
        self.everywhere = false;
        self.damage.set_full(size);
        let mut stats = self.frame_stats(size, build_time);
        let format = target.format();
        let prepared = self.prepare(device, queue, assets, size, format, clear, &mut stats);
        stats.cpu_time = start.elapsed();
        self.stats = stats;
        self.draw(device, queue, prepared, Some(target), format);
    }

    /// Builds the frame's instances from `list`; returns the time that took.
    fn build(&mut self, list: &DrawList, assets: &mut Assets, size: (u32, u32), scale_factor: f32, allow_blur: bool) -> Duration {
        let start = Instant::now();
        let params = build::BuildParams { scale: scale_factor, target_size: size, allow_blur, blending: self.blending };
        let epochs = (assets.fonts.atlas_epoch(), assets.icons.atlas_epoch());
        self.frame.build(list, assets, &params);
        if (assets.fonts.atlas_epoch(), assets.icons.atlas_epoch()) != epochs {
            // An atlas grew or was cleared mid-frame: earlier uvs are stale. Everything is
            // rasterized by now, so a second build is cheap and consistent.
            self.frame.build(list, assets, &params);
        }
        start.elapsed()
    }

    /// Statistics of the built frame, before it's painted.
    fn frame_stats(&self, size: (u32, u32), build_time: Duration) -> FrameStats {
        FrameStats {
            instances: self.frame.instances.len() as u32,
            blurs: self.frame.backdrops.len() as u32,
            layers: self.frame.layers.len() as u32,
            repainted: self.damage.area(),
            target_pixels: size.0 as u64 * size.1 as u64,
            build_time,
            ..FrameStats::default()
        }
    }

    /// Uploads what painting the built frame (its damage worked out) needs: the atlases and
    /// images that changed, and the buffers through one staging allocation. Returns the encoder
    /// holding the buffer copies, for the frame's passes.
    #[allow(clippy::too_many_arguments)]
    fn prepare(
        &mut self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        assets: &Assets,
        size: (u32, u32),
        format: wgpu::TextureFormat,
        clear: Color,
        stats: &mut FrameStats,
    ) -> Prepared {
        let mut rebind = self.glyph_atlas.upload(device, queue, "plume glyph atlas", assets.fonts.atlas());
        rebind |= self.icon_atlas.upload(device, queue, "plume icon atlas", assets.icons.atlas());
        for op in &self.frame.ops {
            if let Op::Draw { image: Some(id), .. } = op {
                self.images.prepare(device, queue, &assets.images, *id);
            }
        }

        // Globals of every target: the frame's target, then each layer's region.
        // Linear colors go through the shaders' sRGB encode when the target doesn't encode.
        let encode_srgb = if self.blending == Blending::Linear && !format.is_srgb() { 1.0 } else { 0.0 };
        self.globals.clear();
        let stride = self.globals_stride as usize;
        let mut push_globals = |origin: [f32; 2], size: [f32; 2]| {
            let start = self.globals.len();
            self.globals.extend_from_slice(bytemuck::bytes_of(&Globals { origin, size, encode_srgb, _pad: [0.0; 3] }));
            self.globals.resize(start + stride, 0);
        };
        push_globals([0.0, 0.0], [size.0 as f32, size.1 as f32]);
        for layer in &self.frame.layers {
            let [x, y, w, h] = layer.region;
            push_globals([x as f32, y as f32], [w as f32, h as f32]);
        }
        // After the damage, which hashes the instances as built. When little is repainted the
        // scissor already bounds the overdraw, so it isn't worth the CPU time.
        if self.occlusion && stats.repainted * 4 >= stats.target_pixels {
            (stats.occluded, stats.trimmed) = self.culler.cull(&mut self.frame, size);
        }
        self.effects.prepare(device, &self.frame.backdrops, &self.frame.layers, &self.frame.ops, format, size);
        // The clear quad (drawn per damage rect with blending off) goes after the frame's instances.
        let clear_instance = self.frame.instances.len() as u32;
        let screen = [0.0, 0.0, size.0 as f32, size.1 as f32];
        let clear_quad = Instance {
            bounds: screen,
            shape: screen,
            color: clear_color(clear, format, self.blending),
            clip: screen,
            kind: KIND_RECT,
            ..Default::default()
        };

        let mut encoder = frame_encoder(device);
        let (params_buffer, params, passes) = self.effects.uploads();
        self.instances_offset = passes.len() as u64;
        let [globals_grew, gradients_grew, params_grew, _] = upload(
            device,
            &mut self.belt,
            &mut encoder,
            [
                (&mut self.globals_buffer, &[self.globals.as_slice()]),
                (&mut self.gradient_buffer, &[bytemuck::cast_slice::<GradientData, u8>(&self.frame.gradients)]),
                (params_buffer, &[params]),
                (
                    &mut self.vertex_buffer,
                    &[passes, bytemuck::cast_slice::<Instance, u8>(&self.frame.instances), bytemuck::bytes_of(&clear_quad)],
                ),
            ],
        );
        rebind |= globals_grew | gradients_grew;
        if params_grew {
            self.effects.rebind_params(device);
        }
        self.effects.set_vertices(&self.vertex_buffer.buffer);
        if rebind {
            self.bind_groups.clear();
        }
        while self.bind_groups.len() <= self.frame.layers.len() {
            let group = self.ui_bind_group(device, self.bind_groups.len());
            self.bind_groups.push(group);
        }
        Prepared { encoder, clear_instance, clear }
    }

    /// Records the passes of a prepared frame into `target`, or the canvas (`None`), and
    /// submits.
    fn draw(&mut self, device: &wgpu::Device, queue: &wgpu::Queue, prepared: Prepared, target: Option<&wgpu::Texture>, format: wgpu::TextureFormat) {
        let start = Instant::now();
        let Prepared { mut encoder, clear_instance, clear } = prepared;
        if let Some(timer) = &mut self.timer {
            timer.begin_frame(device);
        }
        let draws = match target {
            Some(target) => {
                let view = target.create_view(&wgpu::TextureViewDescriptor::default());
                let draws = self.encode(&mut encoder, target, &view, clear, format, clear_instance);
                if let Some(timer) = &mut self.timer {
                    timer.end_frame(&mut encoder);
                }
                draws
            }
            None => {
                let canvas = self.canvas.as_ref().unwrap();
                let (texture, view) = (canvas.texture.clone(), canvas.view.clone());
                let draws = self.encode(&mut encoder, &texture, &view, clear, format, clear_instance);
                if let Some(timer) = &mut self.timer {
                    timer.pause(&mut encoder);
                }
                draws
            }
        };
        self.submit(queue, encoder);
        if let Some(timer) = &mut self.timer {
            if target.is_some() {
                timer.after_submit();
            }
            self.stats.gpu_passes = timer.last;
            self.stats.gpu_time = timer.last.map(|p| p.total);
        }
        self.stats.draw_calls = draws + self.effects.draw_calls;
        self.stats.direct = target.is_some();
        self.stats.cpu_time += start.elapsed();
    }

    /// Submits `encoder` after closing the staging memory its uploads were written to.
    fn submit(&mut self, queue: &wgpu::Queue, encoder: wgpu::CommandEncoder) {
        self.belt.finish();
        queue.submit([encoder.finish()]);
        self.belt.recall();
    }

    /// Submits the uploads of a frame left to a [`present`](Renderer::present) that didn't
    /// come, so the buffers hold what their caches say (the canvas doesn't hold that frame).
    fn flush_pending(&mut self, queue: &wgpu::Queue) {
        if let Shown::Pending(prepared) = std::mem::replace(&mut self.shown, Shown::Canvas) {
            self.submit(queue, prepared.encoder);
        }
    }

    /// Makes sure the canvas exists at `size`; returns true when it was (re)created.
    fn ensure_canvas(&mut self, device: &wgpu::Device, size: (u32, u32)) -> bool {
        if self.canvas.as_ref().is_some_and(|c| (c.texture.width(), c.texture.height()) == size) {
            return false;
        }
        let texture = device.create_texture(&wgpu::TextureDescriptor {
            label: Some("plume canvas"),
            size: wgpu::Extent3d { width: size.0.max(1), height: size.1.max(1), depth_or_array_layers: 1 },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: self.format,
            // COPY_SRC: copied into the target and read by backdrop blurs.
            usage: wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::COPY_SRC,
            view_formats: &[],
        });
        let view = texture.create_view(&wgpu::TextureViewDescriptor::default());
        self.canvas = Some(Canvas { texture, view });
        true
    }

    /// The ui bind group of target `t`: its globals, the atlases, the gradients and samplers.
    fn ui_bind_group(&self, device: &wgpu::Device, t: usize) -> wgpu::BindGroup {
        device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("plume ui"),
            layout: &self.bind_layout,
            entries: &[
                wgpu::BindGroupEntry {
                    binding: 0,
                    resource: wgpu::BindingResource::Buffer(wgpu::BufferBinding {
                        buffer: &self.globals_buffer.buffer,
                        offset: t as u64 * self.globals_stride,
                        size: NonZeroU64::new(std::mem::size_of::<Globals>() as u64),
                    }),
                },
                wgpu::BindGroupEntry { binding: 1, resource: wgpu::BindingResource::TextureView(&self.glyph_atlas.view) },
                wgpu::BindGroupEntry { binding: 2, resource: wgpu::BindingResource::TextureView(&self.icon_atlas.view) },
                wgpu::BindGroupEntry { binding: 3, resource: wgpu::BindingResource::Sampler(&self.linear_sampler) },
                wgpu::BindGroupEntry { binding: 4, resource: self.gradient_buffer.buffer.as_entire_binding() },
                wgpu::BindGroupEntry { binding: 5, resource: wgpu::BindingResource::Sampler(&self.image_sampler) },
            ],
        })
    }

    /// Records the frame's passes into `encoder`, painting only the damage rects of `target`
    /// (and skipping effect layers and backdrop blurs outside them). Returns the ui draw calls.
    ///
    /// The first effect layer on the target is painted before the target's pass opens (its
    /// content doesn't depend on the target), so its composite doesn't split that pass in two:
    /// two passes fewer. Later layers may share its texture and blur outputs, so they stay in place.
    fn encode(
        &mut self,
        encoder: &mut wgpu::CommandEncoder,
        target: &wgpu::Texture,
        view: &wgpu::TextureView,
        clear: Color,
        format: wgpu::TextureFormat,
        clear_instance: u32,
    ) -> u32 {
        let blending = self.blending;
        let Renderer {
            pipeline,
            clear_pipeline,
            bind_groups,
            vertex_buffer,
            instances_offset,
            images,
            effects,
            frame,
            targets,
            damage,
            timer,
            ..
        } = self;
        let rects = &damage.rects;
        let partial = !damage.full;
        let touches = |r: &PxRect| !partial || rects.iter().any(|d| d.intersects(r));

        targets.clear();
        targets.push(MAIN_TARGET);
        // Ops of the hoisted layer, `BeginLayer` to `EndLayer`.
        let hoisted = frame
            .ops
            .iter()
            .position(|op| {
                matches!(op, Op::BeginLayer(l) if frame.layers[*l].parent == MAIN_TARGET
                    && touches(&damage::layer_extent(&frame.layers[*l])))
            })
            .and_then(|b| {
                let Op::BeginLayer(l) = frame.ops[b] else { unreachable!() };
                frame.ops[b..].iter().position(|op| *op == Op::EndLayer(l)).map(|n| b..b + n + 1)
            })
            .unwrap_or(0..0);
        let mut pass = None;
        // State bound in the open pass, to skip redundant calls.
        let mut ui_bound = false;
        let mut bound_image: Option<Option<ImageId>> = None;
        let mut draws = 0;
        // Effect layer being skipped (its composite misses the damage), with everything nested.
        let mut skip: Option<usize> = None;
        // The hoisted layer's ops, then all ops (at least one step: the target's pass clears).
        for step in 0..hoisted.len() + frame.ops.len().max(1) {
            if step == hoisted.len() {
                // The target's own pass.
                pass = Some(if partial {
                    // Damaged pixels start over from the clear color; the rest is kept.
                    let mut p = open_pass(encoder, frame, effects, view, timer, MAIN_TARGET, wgpu::LoadOp::Load);
                    p.set_pipeline(clear_pipeline);
                    p.set_bind_group(0, &bind_groups[MAIN_TARGET], &[]);
                    p.set_bind_group(1, images.bind_group(None), &[]);
                    p.set_vertex_buffer(0, vertex_buffer.buffer.slice(*instances_offset..));
                    for r in rects {
                        set_scissor(&mut p, r);
                        p.draw(0..4, clear_instance..clear_instance + 1);
                    }
                    p
                } else {
                    let c = clear_color(clear, format, blending);
                    let c = wgpu::Color { r: c[0] as f64, g: c[1] as f64, b: c[2] as f64, a: c[3] as f64 };
                    open_pass(encoder, frame, effects, view, timer, MAIN_TARGET, wgpu::LoadOp::Clear(c))
                });
                (ui_bound, bound_image) = (false, None);
            }
            let hoisting = step < hoisted.len();
            let i = if hoisting { hoisted.start + step } else { step - hoisted.len() };
            let Some(op) = frame.ops.get(i) else { continue };
            if !hoisting && hoisted.contains(&i) {
                // Painted already; only its composite is left.
                if let Op::EndLayer(index) = *op {
                    let p = pass.get_or_insert_with(|| open_pass(encoder, frame, effects, view, timer, MAIN_TARGET, wgpu::LoadOp::Load));
                    draw_layer_composite(p, effects, frame, rects, partial, index);
                    (ui_bound, bound_image) = (false, None);
                }
                continue;
            }
            if let Some(s) = skip {
                if *op == Op::EndLayer(s) {
                    skip = None;
                }
                continue;
            }
            let current = *targets.last().unwrap();
            let on_main = current == MAIN_TARGET;
            match op {
                Op::Draw { range, image } => {
                    let bounds = if partial && on_main { Some(damage.op_bounds[i]) } else { None };
                    // Empty: everything in it was occluded.
                    if range.is_empty() || bounds.is_some_and(|b| !touches(&b)) {
                        continue;
                    }
                    let p = pass.get_or_insert_with(|| open_pass(encoder, frame, effects, view, timer, current, wgpu::LoadOp::Load));
                    if !ui_bound {
                        p.set_pipeline(pipeline);
                        p.set_bind_group(0, &bind_groups[current], &[]);
                        p.set_vertex_buffer(0, vertex_buffer.buffer.slice(*instances_offset..));
                        ui_bound = true;
                    }
                    if bound_image != Some(*image) {
                        p.set_bind_group(1, images.bind_group(*image), &[]);
                        bound_image = Some(*image);
                    }
                    match bounds {
                        Some(b) => {
                            for r in rects.iter().filter(|r| r.intersects(&b)) {
                                set_scissor(p, r);
                                p.draw(0..4, range.clone());
                                draws += 1;
                            }
                        }
                        None => {
                            p.draw(0..4, range.clone());
                            draws += 1;
                        }
                    }
                }
                Op::Backdrop(index) => {
                    let job = &frame.backdrops[*index];
                    let extent = damage::backdrop_extent(job);
                    if on_main && !touches(&extent) {
                        continue;
                    }
                    // The blur reads the target: end the pass so its contents land first.
                    drop(pass.take());
                    if on_main {
                        effects.encode_backdrop(encoder, target, (0, 0), *index, job, timer);
                    } else {
                        let [x, y, ..] = frame.layers[current - 1].region;
                        effects.encode_backdrop(encoder, effects.layer_target(current - 1).0, (x, y), *index, job, timer);
                    }
                    let mut p = open_pass(encoder, frame, effects, view, timer, current, wgpu::LoadOp::Load);
                    if on_main && partial {
                        for r in rects.iter().filter(|r| r.intersects(&extent)) {
                            set_scissor(&mut p, r);
                            effects.draw_backdrop(&mut p, *index);
                        }
                    } else {
                        effects.draw_backdrop(&mut p, *index);
                    }
                    pass = Some(p);
                    (ui_bound, bound_image) = (false, None);
                }
                Op::BeginLayer(index) => {
                    if on_main && !touches(&damage::layer_extent(&frame.layers[*index])) {
                        skip = Some(*index);
                        continue;
                    }
                    drop(pass.take());
                    targets.push(index + 1);
                    pass = Some(open_pass(encoder, frame, effects, view, timer, index + 1, wgpu::LoadOp::Clear(wgpu::Color::TRANSPARENT)));
                    (ui_bound, bound_image) = (false, None);
                }
                Op::EndLayer(index) => {
                    drop(pass.take());
                    targets.pop();
                    effects.encode_layer(encoder, *index, timer);
                    let parent = *targets.last().unwrap();
                    if hoisting && parent == MAIN_TARGET {
                        // Composited once the target's pass is open.
                        continue;
                    }
                    let mut p = open_pass(encoder, frame, effects, view, timer, parent, wgpu::LoadOp::Load);
                    draw_layer_composite(&mut p, effects, frame, rects, partial && parent == MAIN_TARGET, *index);
                    pass = Some(p);
                    (ui_bound, bound_image) = (false, None);
                }
            }
        }
        drop(pass);
        draws
    }

    /// Statistics of the last frame.
    pub fn stats(&self) -> FrameStats {
        self.stats
    }
}

/// Composites layer `index` into the open pass of its parent, scissored to the damage `rects`
/// it touches when `partial`.
fn draw_layer_composite(pass: &mut wgpu::RenderPass<'_>, effects: &blur::Effects, frame: &Frame, rects: &[PxRect], partial: bool, index: usize) {
    if partial {
        let extent = damage::layer_extent(&frame.layers[index]);
        for r in rects.iter().filter(|r| r.intersects(&extent)) {
            set_scissor(pass, r);
            effects.draw_layer(pass, index);
        }
    } else {
        effects.draw_layer(pass, index);
    }
}

/// The clear color as stored in the target: premultiplied, linear for sRGB formats (the
/// hardware encodes) and encoded otherwise (the shaders encode, or colors blend in sRGB).
fn clear_color(clear: Color, format: wgpu::TextureFormat, blending: Blending) -> [f32; 4] {
    if blending == Blending::Linear && format.is_srgb() {
        build::premultiplied(clear, Blending::Linear)
    } else {
        build::premultiplied(clear, Blending::Srgb)
    }
}

fn set_scissor(pass: &mut wgpu::RenderPass<'_>, r: &PxRect) {
    pass.set_scissor_rect(r.x0, r.y0, r.width(), r.height());
}

/// Opens a pass on target `t` of the frame (`MAIN_TARGET` = `view`, i + 1 = layer i).
fn open_pass(
    encoder: &mut wgpu::CommandEncoder,
    frame: &Frame,
    effects: &blur::Effects,
    view: &wgpu::TextureView,
    timer: &mut Option<GpuTimer>,
    t: usize,
    load: wgpu::LoadOp<wgpu::Color>,
) -> wgpu::RenderPass<'static> {
    if t == MAIN_TARGET {
        let writes = timer.as_mut().and_then(|t| t.pass(PassKind::Main));
        begin_pass(encoder, view, load, writes)
    } else {
        let [_, _, w, h] = frame.layers[t - 1].region;
        let writes = timer.as_mut().and_then(|t| t.pass(PassKind::Layer));
        let mut pass = begin_pass(encoder, effects.layer_target(t - 1).1, load, writes);
        pass.set_viewport(0.0, 0.0, w as f32, h as f32, 0.0, 1.0);
        pass
    }
}

fn begin_pass(
    encoder: &mut wgpu::CommandEncoder,
    view: &wgpu::TextureView,
    load: wgpu::LoadOp<wgpu::Color>,
    timestamp_writes: Option<wgpu::RenderPassTimestampWrites<'_>>,
) -> wgpu::RenderPass<'static> {
    encoder
        .begin_render_pass(&wgpu::RenderPassDescriptor {
            label: frame_label("plume target pass"),
            color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                view,
                depth_slice: None,
                resolve_target: None,
                ops: wgpu::Operations { load, store: wgpu::StoreOp::Store },
            })],
            timestamp_writes,
            ..Default::default()
        })
        .forget_lifetime()
}
