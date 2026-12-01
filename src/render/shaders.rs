//! The shaders plume's pipelines are made from: WGSL, compiled by wgpu as each pipeline is
//! made, or on DX12 bytecode compiled before there's a device (see [`prepare`]).

#[cfg(windows)]
mod dx12;

/// The ui shader's module label (rounded rects, shadows, strokes, glyphs, icons, images).
pub(crate) const UI_LABEL: &str = "plume ui";
/// The blur and effect composite shader's module label.
pub(crate) const BLUR_LABEL: &str = "plume blur";

pub(crate) fn ui_source() -> String {
    format!("{}\n{}", include_str!("shaders/common.wgsl"), include_str!("shaders/ui.wgsl"))
}

pub(crate) fn blur_source() -> String {
    format!("{}\n{}", include_str!("shaders/common.wgsl"), include_str!("shaders/blur.wgsl"))
}

/// Plume's render pipelines: each a vertex and a fragment entry point of one shader.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Pipeline {
    Ui,
    Clear,
    BlurDown,
    BlurUp,
    Backdrop,
    Effect,
}

impl Pipeline {
    #[cfg(windows)]
    const ALL: [Pipeline; 6] =
        [Pipeline::Ui, Pipeline::Clear, Pipeline::BlurDown, Pipeline::BlurUp, Pipeline::Backdrop, Pipeline::Effect];

    /// Its vertex and fragment entry points.
    fn entry_points(self) -> (&'static str, &'static str) {
        match self {
            Pipeline::Ui => ("vs_main", "fs_main"),
            Pipeline::Clear => ("vs_main", "fs_clear"),
            Pipeline::BlurDown => ("vs_pass", "fs_down"),
            Pipeline::BlurUp => ("vs_pass", "fs_up"),
            Pipeline::Backdrop => ("vs_pass", "fs_backdrop"),
            Pipeline::Effect => ("vs_effect", "fs_effect"),
        }
    }
}

/// One stage of a pipeline: a module and its entry point.
pub(crate) struct Stage {
    pub module: wgpu::ShaderModule,
    pub entry: &'static str,
}

/// Where one shader's pipelines take their stages from.
pub(crate) struct Shaders<'a> {
    #[cfg_attr(not(windows), allow(dead_code))]
    device: &'a wgpu::Device,
    /// The WGSL module, when there's no bytecode for the device.
    wgsl: Option<wgpu::ShaderModule>,
    #[cfg(windows)]
    compiled: Option<&'static dx12::Compiled>,
}

impl<'a> Shaders<'a> {
    /// The shader `label` (its WGSL from `source`) for `device`.
    pub fn new(device: &'a wgpu::Device, label: &'static str, source: fn() -> String) -> Shaders<'a> {
        #[cfg(windows)]
        if let Some(compiled) = dx12::compiled(device) {
            return Shaders { device, wgsl: None, compiled: Some(compiled) };
        }
        let wgsl = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some(label),
            source: wgpu::ShaderSource::Wgsl(source().into()),
        });
        Shaders {
            device,
            wgsl: Some(wgsl),
            #[cfg(windows)]
            compiled: None,
        }
    }

    /// The vertex and fragment stages of `pipeline` (one of this shader's).
    pub fn stages(&self, pipeline: Pipeline) -> [Stage; 2] {
        let (vertex, fragment) = pipeline.entry_points();
        #[cfg(windows)]
        if let Some(compiled) = self.compiled {
            let [vertex_code, fragment_code] = compiled.bytecode(pipeline);
            return [dx12::stage(self.device, vertex_code, vertex), dx12::stage(self.device, fragment_code, fragment)];
        }
        let module = self.wgsl.clone().expect("a WGSL module without bytecode");
        [Stage { module: module.clone(), entry: vertex }, Stage { module, entry: fragment }]
    }
}

/// Starts compiling plume's shaders for DX12 on a thread, so that what FXC (DX12's shader
/// compiler) takes over them, ~0.1 s, passes while a GPU is picked and its device made rather
/// than after. Renderers made afterwards on a DX12 device asked for with
/// [`Renderer::device_descriptor`](super::Renderer::device_descriptor) use them; others compile
/// as usual. Call it before picking an adapter, as the app shell and headless rendering do.
/// Does nothing on other platforms, or when called again.
pub fn prepare() {
    #[cfg(windows)]
    dx12::prepare();
}
