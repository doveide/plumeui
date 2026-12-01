//! DX12: plume's shaders compiled before there's a device. wgpu compiles a pipeline's shaders
//! as the pipeline is made, so only once a device exists, with FXC: ~0.1 s over plume's ui
//! shader, after picking a GPU took ~0.2 s (wgpu makes a device on every GPU to compare them).
//! The same compile can run while the GPU is picked: naga writes the HLSL wgpu would write for
//! each pipeline stage, FXC compiles it as wgpu would, and the pipelines are made from that
//! bytecode (passthrough shader modules).
//!
//! The HLSL must bind resources where wgpu's root signatures put them: [`options`] follows
//! wgpu-hal's `Device::create_pipeline_layout` for the bindings plume uses (no dynamic offsets,
//! binding arrays, storage textures or immediates), and the test below checks that the HLSL is
//! the very HLSL wgpu writes. Whatever fails here (FXC missing, a stage not compiling) leaves
//! the pipelines to wgpu. (One difference: with wgpu debugging, as in debug builds, wgpu would
//! compile without optimizations and with debug info; these stages are always optimized.)

use std::borrow::Cow;
use std::ffi::{c_char, c_void, CString};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::OnceLock;

use naga::back::hlsl;

use super::super::{blur, images, joined, UI_LAYOUT};
use super::{Pipeline, Stage, BLUR_LABEL, UI_LABEL};

/// Each pipeline's vertex and fragment bytecode, in [`Pipeline::ALL`] order.
pub(crate) struct Compiled {
    stages: Vec<[Vec<u8>; 2]>,
}

impl Compiled {
    pub fn bytecode(&self, pipeline: Pipeline) -> &[Vec<u8>; 2] {
        &self.stages[pipeline as usize]
    }
}

static STARTED: AtomicBool = AtomicBool::new(false);
static COMPILED: OnceLock<Option<Compiled>> = OnceLock::new();

pub(crate) fn prepare() {
    if STARTED.swap(true, Ordering::AcqRel) {
        return;
    }
    // A panic compiling leaves the pipelines to wgpu, like any other failure (and must not
    // leave `compiled` waiting).
    let thread = std::thread::Builder::new().name("plume shaders".into()).spawn(|| {
        COMPILED.get_or_init(|| std::panic::catch_unwind(compile).ok().flatten());
    });
    if thread.is_err() {
        COMPILED.get_or_init(|| None);
    }
}

/// The bytecode for `device`'s pipelines, waiting for [`prepare`]'s compile: when that ran
/// and `device` is a DX12 device taking passthrough shaders.
pub(crate) fn compiled(device: &wgpu::Device) -> Option<&'static Compiled> {
    if !STARTED.load(Ordering::Acquire) || !device.features().contains(wgpu::Features::PASSTHROUGH_SHADERS) {
        return None;
    }
    // SAFETY: only asks whether the device is a DX12 one; the hal device isn't touched (and
    // its guard is let go of before waiting).
    unsafe { device.as_hal::<wgpu::hal::api::Dx12>() }.map(drop)?;
    COMPILED.wait().as_ref()
}

/// A pipeline stage made from `bytecode`, whose one entry point is `entry`.
pub(crate) fn stage(device: &wgpu::Device, bytecode: &[u8], entry: &'static str) -> Stage {
    // SAFETY: the bytecode is what wgpu compiles for this stage of this pipeline (see the
    // module docs), for the layout the pipeline is made with.
    let module = unsafe {
        device.create_shader_module_passthrough(wgpu::ShaderModuleDescriptorPassthrough {
            label: Some(entry),
            entry_points: Cow::Owned(vec![wgpu::PassthroughShaderEntryPoint { name: entry.into(), workgroup_size: (0, 0, 0) }]),
            dxil: Some(Cow::Borrowed(bytecode)),
            ..Default::default()
        })
    };
    Stage { module, entry }
}

/// Every pipeline's stages, compiled side by side.
fn compile() -> Option<Compiled> {
    let fxc = Fxc::load()?;
    let sources = hlsl_sources()?;
    std::thread::scope(|s| {
        let fxc = &fxc;
        let threads: Vec<[_; 2]> =
            sources.iter().map(|stages| stages.each_ref().map(|stage| s.spawn(move || fxc.compile(stage)))).collect();
        let mut stages = Vec::with_capacity(threads.len());
        for [vertex, fragment] in threads {
            stages.push([joined(vertex)?, joined(fragment)?]);
        }
        Some(Compiled { stages })
    })
}

/// One pipeline stage as wgpu-hal would hand it to FXC.
struct HlslStage {
    source: String,
    entry: String,
    /// FXC's target: the stage at shader model 5.1 (what wgpu compiles for with FXC).
    target: &'static str,
    /// The module's label, which wgpu-hal passes FXC as the source name.
    label: &'static str,
}

/// The HLSL wgpu writes for each pipeline's vertex and fragment stages, in [`Pipeline::ALL`] order.
fn hlsl_sources() -> Option<Vec<[HlslStage; 2]>> {
    let ui = Parsed::new(&super::ui_source())?;
    let blur = Parsed::new(&super::blur_source())?;
    Pipeline::ALL
        .iter()
        .map(|&pipeline| {
            let (parsed, label) = match pipeline {
                Pipeline::Ui | Pipeline::Clear => (&ui, UI_LABEL),
                _ => (&blur, BLUR_LABEL),
            };
            let options = options(groups(pipeline))?;
            let (vertex, fragment) = pipeline.entry_points();
            Some([
                parsed.write(&options, naga::ShaderStage::Vertex, vertex, Some(fragment), label)?,
                parsed.write(&options, naga::ShaderStage::Fragment, fragment, None, label)?,
            ])
        })
        .collect()
}

/// The bind group layouts `pipeline` is made with (see `Renderer::with_blending` and
/// `blur::Effects::new`).
fn groups(pipeline: Pipeline) -> &'static [&'static [wgpu::BindGroupLayoutEntry]] {
    match pipeline {
        Pipeline::Ui | Pipeline::Clear => &[&UI_LAYOUT, &images::IMAGE_LAYOUT],
        Pipeline::BlurDown | Pipeline::BlurUp | Pipeline::Backdrop => &[&blur::PASS_LAYOUT],
        Pipeline::Effect => &[&blur::PASS_LAYOUT, &blur::OUTPUTS_LAYOUT, &blur::PARAMS_LAYOUT],
    }
}

/// The options wgpu-hal writes HLSL with for a pipeline layout of `groups` with FXC (its
/// `Device::create_pipeline_layout`): registers handed out in order, per kind, across the
/// groups; samplers as indices into a per-group index buffer over one sampler heap; wgpu's
/// first vertex/instance constants after the groups. `None` for bindings plume doesn't use.
fn options(groups: &[&[wgpu::BindGroupLayoutEntry]]) -> Option<hlsl::Options> {
    let mut binding_map = hlsl::BindingMap::default();
    let mut sampler_buffer_binding_map = hlsl::SamplerIndexBufferBindingMap::default();
    let (mut cbv, mut srv, mut uav) = (hlsl::BindTarget::default(), hlsl::BindTarget::default(), hlsl::BindTarget::default());
    for (group, entries) in groups.iter().enumerate() {
        let group = group as u32;
        // wgpu keeps a layout's entries in binding order.
        let mut entries = entries.to_vec();
        entries.sort_by_key(|entry| entry.binding);
        for entry in &entries {
            if entry.count.is_some() {
                return None;
            }
            let target = match entry.ty {
                wgpu::BindingType::Buffer { has_dynamic_offset: true, .. } => return None,
                wgpu::BindingType::Buffer { ty: wgpu::BufferBindingType::Uniform, .. } => &mut cbv,
                wgpu::BindingType::Buffer { ty: wgpu::BufferBindingType::Storage { read_only: true }, .. }
                | wgpu::BindingType::Texture { .. } => &mut srv,
                wgpu::BindingType::Buffer { ty: wgpu::BufferBindingType::Storage { read_only: false }, .. } => &mut uav,
                wgpu::BindingType::Sampler(_) => continue,
                _ => return None,
            };
            binding_map.insert(naga::ResourceBinding { group, binding: entry.binding }, *target);
            target.register += 1;
        }
        let mut samplers = 0;
        for entry in &entries {
            if let wgpu::BindingType::Sampler(_) = entry.ty {
                // Naga ignores a sampler's space; its register is its index in the group's
                // sampler index buffer.
                let target = hlsl::BindTarget { space: 255, register: samplers, ..Default::default() };
                binding_map.insert(naga::ResourceBinding { group, binding: entry.binding }, target);
                samplers += 1;
            }
        }
        if samplers > 0 {
            sampler_buffer_binding_map.insert(hlsl::SamplerIndexBufferKey { group }, srv);
            srv.register += 1;
        }
    }
    let heap = |register| hlsl::BindTarget { space: 0, register, ..Default::default() };
    Some(hlsl::Options {
        shader_model: hlsl::ShaderModel::V5_1,
        binding_map,
        fake_missing_bindings: false,
        // wgpu makes every pipeline layout with these.
        special_constants_binding: Some(cbv),
        immediates_target: None,
        sampler_heap_target: hlsl::SamplerHeapBindTargets { standard_samplers: heap(0), comparison_samplers: heap(2048) },
        sampler_buffer_binding_map,
        dynamic_storage_buffer_offsets_targets: Default::default(),
        external_texture_binding_map: Default::default(),
        zero_initialize_workgroup_memory: true,
        restrict_indexing: true,
        force_loop_bounding: true,
        // Read by task shaders only.
        task_dispatch_limits: None,
        mesh_shader_primitive_indices_clamp: true,
        ray_query_initialization_tracking: true,
    })
}

/// A WGSL module parsed and validated as wgpu does (`Device::create_shader_module`).
struct Parsed {
    module: naga::Module,
    info: naga::valid::ModuleInfo,
}

impl Parsed {
    fn new(source: &str) -> Option<Parsed> {
        let module = naga::front::wgsl::parse_str(source).ok()?;
        let info = naga::valid::Validator::new(naga::valid::ValidationFlags::all(), naga::valid::Capabilities::all())
            .validate(&module)
            .ok()?;
        Some(Parsed { module, info })
    }

    /// One stage written as wgpu-hal writes it (`Device::load_shader`): a vertex stage's outputs
    /// trimmed to what its pipeline's `fragment` entry point reads.
    fn write(
        &self,
        options: &hlsl::Options,
        stage: naga::ShaderStage,
        entry: &str,
        fragment: Option<&str>,
        label: &'static str,
    ) -> Option<HlslStage> {
        let fragment = match fragment {
            Some(fragment) => Some(hlsl::FragmentEntryPoint::new(&self.module, fragment)?),
            None => None,
        };
        let (module, info) = naga::back::pipeline_constants::process_overrides(
            &self.module,
            &self.info,
            Some((stage, entry)),
            &Default::default(),
        )
        .ok()?;
        let pipeline_options = hlsl::PipelineOptions { entry_point: Some((stage, entry.to_string())) };
        let mut source = String::new();
        let mut reflection =
            hlsl::Writer::new(&mut source, options, &pipeline_options).write(&module, &info, fragment.as_ref()).ok()?;
        let entry = reflection.entry_point_names.pop()?.ok()?;
        let target = match stage {
            naga::ShaderStage::Vertex => "vs_5_1",
            naga::ShaderStage::Fragment => "ps_5_1",
            _ => return None,
        };
        Some(HlslStage { source, entry, target, label })
    }
}

/// FXC: `D3DCompile` from `d3dcompiler_47.dll` (part of Windows), loaded as wgpu-hal loads it.
struct Fxc {
    _library: libloading::Library,
    compile: D3DCompile,
}

type D3DCompile = unsafe extern "system" fn(
    source: *const c_void,
    source_len: usize,
    source_name: *const c_char,
    defines: *const c_void,
    include: *mut c_void,
    entry_point: *const c_char,
    target: *const c_char,
    flags1: u32,
    flags2: u32,
    code: *mut *mut c_void,
    errors: *mut *mut c_void,
) -> i32;

/// `D3DCOMPILE_ENABLE_STRICTNESS`: wgpu-hal's only FXC flag, unless wgpu is debugging.
const ENABLE_STRICTNESS: u32 = 1 << 11;

impl Fxc {
    fn load() -> Option<Fxc> {
        // SAFETY: the system's FXC, whose D3DCompile has the signature above.
        unsafe {
            let library = libloading::Library::new("d3dcompiler_47.dll").ok()?;
            let compile = *library.get::<D3DCompile>(b"D3DCompile\0").ok()?;
            Some(Fxc { _library: library, compile })
        }
    }

    /// The bytecode of `stage`, compiled as wgpu-hal's `compile_fxc` compiles it.
    fn compile(&self, stage: &HlslStage) -> Option<Vec<u8>> {
        let label = CString::new(stage.label).ok()?;
        let entry = CString::new(stage.entry.as_str()).ok()?;
        let target = CString::new(stage.target).ok()?;
        let (mut code, mut errors) = (std::ptr::null_mut(), std::ptr::null_mut());
        // SAFETY: the pointers are valid for the call; the blobs it returns are ours to release.
        unsafe {
            let result = (self.compile)(
                stage.source.as_ptr().cast(),
                stage.source.len(),
                label.as_ptr(),
                std::ptr::null(),
                std::ptr::null_mut(),
                entry.as_ptr(),
                target.as_ptr(),
                ENABLE_STRICTNESS,
                0,
                &mut code,
                &mut errors,
            );
            release(errors);
            let bytecode = (result >= 0 && !code.is_null()).then(|| blob_bytes(code).to_vec());
            release(code);
            bytecode
        }
    }
}

/// `ID3DBlob`'s vtable: `IUnknown`'s three methods, then `GetBufferPointer` and `GetBufferSize`.
#[repr(C)]
struct BlobVtbl {
    _query_interface: *const c_void,
    _add_ref: *const c_void,
    release: unsafe extern "system" fn(*mut c_void) -> u32,
    buffer_pointer: unsafe extern "system" fn(*mut c_void) -> *mut c_void,
    buffer_size: unsafe extern "system" fn(*mut c_void) -> usize,
}

/// SAFETY: `blob` is a live `ID3DBlob`, kept alive while the slice is used.
unsafe fn blob_bytes<'a>(blob: *mut c_void) -> &'a [u8] {
    unsafe {
        let vtbl = &**(blob as *const *const BlobVtbl);
        std::slice::from_raw_parts((vtbl.buffer_pointer)(blob) as *const u8, (vtbl.buffer_size)(blob))
    }
}

/// SAFETY: `blob` is null or an `ID3DBlob` this code holds a reference to.
unsafe fn release(blob: *mut c_void) {
    if !blob.is_null() {
        unsafe { ((**(blob as *const *const BlobVtbl)).release)(blob) };
    }
}

#[cfg(test)]
mod tests {
    use std::collections::HashSet;
    use std::sync::Mutex;

    /// The HLSL wgpu-hal writes, from its debug log.
    static WRITTEN: Mutex<Vec<String>> = Mutex::new(Vec::new());

    struct Capture;

    impl log::Log for Capture {
        fn enabled(&self, metadata: &log::Metadata) -> bool {
            metadata.level() <= log::Level::Debug
        }
        fn log(&self, record: &log::Record) {
            let message = record.args().to_string();
            if let Some((_, source)) = message.strip_prefix("Naga generated shader for ").and_then(|m| m.split_once('\n')) {
                WRITTEN.lock().unwrap().push(source.to_string());
            }
        }
        fn flush(&self) {}
    }

    /// The bytecode compiled ahead is wgpu's own: the HLSL it comes from is the HLSL wgpu
    /// writes for the same pipeline stage (and FXC compiles it with the same flags).
    #[test]
    fn hlsl_is_the_hlsl_wgpu_writes() {
        log::set_logger(&Capture).expect("no other logger in the tests");
        log::set_max_level(log::LevelFilter::Debug);
        let mut desc = wgpu::InstanceDescriptor::new_without_display_handle();
        desc.backends = wgpu::Backends::DX12;
        desc.backend_options.dx12.shader_compiler = wgpu::Dx12Compiler::Fxc;
        let instance = wgpu::Instance::new(desc);
        let options = wgpu::RequestAdapterOptions { power_preference: wgpu::PowerPreference::LowPower, ..Default::default() };
        let adapter = pollster::block_on(instance.request_adapter(&options)).expect("a DX12 adapter");
        // No passthrough shaders: wgpu writes and compiles every stage of the renderer itself.
        let (device, queue) =
            pollster::block_on(adapter.request_device(&wgpu::DeviceDescriptor::default())).expect("a DX12 device");
        let _renderer = crate::render::Renderer::new(&device, &queue, wgpu::TextureFormat::Bgra8UnormSrgb);
        log::set_max_level(log::LevelFilter::Off);

        let written: HashSet<String> = WRITTEN.lock().unwrap().iter().cloned().collect();
        let ours = super::hlsl_sources().expect("plume's HLSL");
        assert_eq!(ours.len(), super::Pipeline::ALL.len());
        for stage in ours.iter().flatten() {
            assert!(written.contains(&stage.source), "wgpu writes other HLSL for `{}` than:\n{}", stage.entry, stage.source);
        }
    }

    #[test]
    fn every_stage_compiles_with_fxc() {
        let compiled = super::compile().expect("FXC compiles every stage");
        assert!(compiled.stages.iter().flatten().all(|code| !code.is_empty()));
    }
}
