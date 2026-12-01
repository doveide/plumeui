//! winit shell: opens the window, owns the GPU device, fonts, UI context and
//! renderer, translates winit events into [`crate::input::Event`]s and paints
//! only when something changed.
//!
//! The loop is event-driven (`ControlFlow::Wait`): a frame is built on
//! `RedrawRequested`, which is requested by input events, resizes, or by the UI
//! itself through [`FrameOutput::repaint`](crate::input::FrameOutput) while it
//! animates. With no input and no animation the app sleeps and does no CPU or
//! GPU work.
//!
//! The renderer repaints only the damaged part of its canvas; a frame whose pixels
//! didn't change (e.g. an animation that moved nothing visible) is neither
//! acquired nor presented, and the next one is paced to the display's refresh
//! rate with a timer instead of vsync.

use std::error::Error;
use std::sync::Arc;
use std::time::{Duration, Instant};

use winit::application::ApplicationHandler;
use winit::dpi::{LogicalPosition, LogicalSize, PhysicalPosition, PhysicalSize};
use winit::event::{ElementState, Ime, KeyEvent, MouseButton, MouseScrollDelta, StartCause, WindowEvent};
use winit::event_loop::{ActiveEventLoop, ControlFlow, EventLoop, EventLoopProxy, OwnedDisplayHandle};
use winit::keyboard::{KeyCode, NamedKey, PhysicalKey};
use winit::window::{ResizeDirection, Window, WindowAttributes, WindowId};

use crate::geom::{vec2, Color, Rect, Vec2};
use crate::input::{CursorIcon, Event, FrameInput, Key, Modifiers, PointerButton, ResizeEdge, WindowCommand, WindowState};
use crate::render::{Blending, FrameStats, GpuPasses, Renderer};
use crate::assets::Assets;
use crate::ui::{self, Ui};

/// Window settings for [`run`].
pub struct AppConfig {
    /// Window title.
    pub title: String,
    /// Initial inner size in logical px.
    pub size: (f32, f32),
    /// Window background, painted before the UI each frame.
    pub clear_color: Color,
    /// Show the platform's title bar and border. Turn it off for apps that draw their own
    /// title bar and move/resize the window with `Ui::window_command`.
    pub decorations: bool,
    /// See-through window: pixels the UI leaves transparent (a `clear_color` with alpha below
    /// 1, rounded window corners painted by the app) show what's behind the window. On
    /// Windows this presents through DirectComposition.
    pub transparent: bool,
    /// With `transparent`: the system blurs what's behind the window (Windows 11 acrylic;
    /// ignored elsewhere for now).
    pub blur_behind: bool,
    /// The parts the system draws for the window (acrylic backdrop, title bar, borders)
    /// use the dark theme. Off: follow the system theme.
    pub dark: bool,
}

impl Default for AppConfig {
    fn default() -> AppConfig {
        AppConfig {
            title: "plume".into(),
            size: (960.0, 640.0),
            clear_color: Color::hex(0x1b1918),
            decorations: true,
            transparent: false,
            blur_behind: false,
            dark: true,
        }
    }
}

/// The user's application: builds the UI every frame.
pub trait App {
    /// Called once before the first frame: register icons, images and fonts here.
    fn init(&mut self, assets: &mut Assets) {
        let _ = assets;
    }
    /// Called once before the first frame with a [`Waker`], for work on other threads
    /// (a stream, a file watcher) to have the UI built again when it has news.
    fn waker(&mut self, waker: Waker) {
        let _ = waker;
    }
    /// Called before each frame is built: add or replace images that became available
    /// since (decoded on another thread, a thumbnail), to draw this frame.
    fn prepare(&mut self, assets: &mut Assets) {
        let _ = assets;
    }
    /// Builds the UI for this frame (called again on input, animation and wake-ups).
    fn ui(&mut self, ui: &mut Ui);
    /// The space translucent colors mix in (see [`Blending`]); [`Blending::Srgb`] for apps
    /// drawing designs that must look as designed.
    fn blending(&self) -> Blending {
        Blending::Linear
    }
    /// The window's close button (or Alt+F4) was pressed: `true` closes it, `false` keeps it
    /// open (the app asks first, say about work not saved, and closes it with
    /// `WindowCommand::Close` once answered).
    fn close_requested(&mut self) -> bool {
        true
    }
}

/// Builds the UI again from any thread: the app sleeps until input or animation otherwise.
/// Cheap to clone; waking a closed app does nothing.
#[derive(Clone)]
pub struct Waker(Option<EventLoopProxy<()>>);

impl Waker {
    /// A waker that wakes nothing (headless rendering, tests).
    pub fn none() -> Waker {
        Waker(None)
    }

    /// Schedules a frame.
    pub fn wake(&self) {
        if let Some(proxy) = &self.0 {
            let _ = proxy.send_event(());
        }
    }
}

/// Logical pixels scrolled per wheel "line" (one notch on most mice).
const PIXELS_PER_LINE: f32 = 40.0;

/// Upper bound for `FrameInput::dt`, so the first frame after a long idle
/// period doesn't make animations jump.
const MAX_DT: f32 = 0.25;

/// Opens a window and runs the event loop until the window closes.
pub fn run(config: AppConfig, mut app: impl App + 'static) -> Result<(), Box<dyn Error>> {
    // DX12 shaders compile while the GPU is picked rather than after (see `prepare_shaders`).
    crate::render::prepare_shaders();
    let event_loop = EventLoop::with_user_event().build()?;
    event_loop.set_control_flow(ControlFlow::Wait);
    // The GPU gets ready on a thread while the app sets up and the window opens.
    let boot = GpuBoot::start(event_loop.owned_display_handle(), config.transparent, app.blending());

    let mut assets = Assets::new();
    app.init(&mut assets);
    app.waker(Waker(Some(event_loop.create_proxy())));
    let now = Instant::now();
    let mut shell = Shell {
        config,
        app,
        assets,
        ui: ui::Context::new(),
        window: None,
        boot,
        gpu: None,
        error: None,
        events: Vec::new(),
        modifiers: Modifiers::default(),
        pointer: vec2(0.0, 0.0),
        cursor: CursorIcon::Default,
        redraw_pending: false,
        wake_at: None,
        start: now,
        last_frame: now,
        close_requested: false,
        clipboard: None,
        ime_allowed: false,
        ime_area: None,
        window_state: WindowState::default(),
    };
    event_loop.run_app(&mut shell)?;
    match shell.error {
        Some(err) => Err(err),
        None => Ok(()),
    }
}

/// GPU state tied to the window's surface.
struct Gpu {
    instance: wgpu::Instance,
    adapter: wgpu::Adapter,
    surface: wgpu::Surface<'static>,
    device: wgpu::Device,
    queue: wgpu::Queue,
    config: wgpu::SurfaceConfiguration,
    renderer: Renderer,
    /// The surface can't be copied into: render straight into it, in full, every frame.
    direct: bool,
    /// The surface must be presented even if the frame is unchanged (resized, exposed, or
    /// the last frame couldn't be presented).
    force_present: bool,
    /// Set when the last acquired frame was suboptimal; reconfigure after presenting it.
    reconfigure: bool,
    /// Frame timing accumulators, only with PLUME_STATS set.
    stats: Option<Stats>,
    /// Window size not yet applied to the surface (see [`Gpu::resize`]).
    pending_size: Option<PhysicalSize<u32>>,
    /// The surface may be larger than the window (see `surface_extent`).
    slack: bool,
    max_dim: u32,
}

/// Per-second frame timing summary printed to stderr when PLUME_STATS is set.
#[derive(Default)]
struct Stats {
    since: Option<Instant>,
    /// Frames presented.
    frames: u32,
    /// Frames built but not presented (nothing changed).
    skipped: u32,
    /// Frames painted straight into the surface, without the canvas copy.
    direct: u32,
    ui: Duration,
    render: Duration,
    acquire: Duration,
    present: Duration,
    gpu: GpuPasses,
    gpu_frames: u32,
    repainted: u64,
    pixels: u64,
    /// Surface reconfigurations (window resizes) and the time they took.
    resizes: u32,
    resize: Duration,
}

impl Stats {
    #[allow(clippy::too_many_arguments)]
    fn record(&mut self, presented: bool, ui: Duration, render: Duration, acquire: Duration, present: Duration, frame: FrameStats) {
        let now = Instant::now();
        let since = *self.since.get_or_insert(now);
        if presented {
            self.frames += 1;
            self.direct += frame.direct as u32;
        } else {
            self.skipped += 1;
        }
        self.ui += ui;
        self.render += render;
        self.acquire += acquire;
        self.present += present;
        // Only frames with GPU work count towards the GPU average (the timings lag a frame or two).
        if let (Some(g), true) = (frame.gpu_passes, frame.repainted > 0) {
            self.gpu.total += g.total;
            self.gpu.main += g.main;
            self.gpu.backdrop += g.backdrop;
            self.gpu.layers += g.layers;
            self.gpu.present += g.present;
            self.gpu_frames += 1;
        }
        self.repainted += frame.repainted;
        self.pixels += frame.target_pixels;
        let elapsed = now - since;
        if elapsed >= Duration::from_secs(1) {
            let n = (self.frames + self.skipped) as f64;
            let ms = |d: Duration| d.as_secs_f64() * 1000.0 / n;
            let gpu = if self.gpu_frames > 0 {
                let g = |d: Duration| d.as_secs_f64() * 1000.0 / self.gpu_frames as f64;
                format!(
                    "{:.2} ms (main {:.2}, backdrop {:.2}, layers {:.2}, other {:.2}, present copy {:.2})",
                    g(self.gpu.total),
                    g(self.gpu.main),
                    g(self.gpu.backdrop),
                    g(self.gpu.layers),
                    g(self.gpu.other()),
                    g(self.gpu.present),
                )
            } else {
                "n/a".to_string()
            };
            let resize = if self.resizes > 0 {
                format!(" | {} resizes, {:.2} ms each", self.resizes, self.resize.as_secs_f64() * 1000.0 / self.resizes as f64)
            } else {
                String::new()
            };
            eprintln!(
                "plume: {:5.1} fps ({} unchanged, {} direct) | ui {:.2} ms | render {:.2} ms | acquire {:.2} ms | present {:.2} ms | damage {:.1}% | gpu {gpu}{resize}",
                self.frames as f64 / elapsed.as_secs_f64(),
                self.skipped,
                self.direct,
                ms(self.ui),
                ms(self.render),
                ms(self.acquire),
                ms(self.present),
                100.0 * self.repainted as f64 / self.pixels.max(1) as f64,
            );
            *self = Stats { since: Some(now), ..Stats::default() };
        }
    }
}

/// The shell's wgpu instance on `backends` (every backend with `None`). On Windows the shell
/// first tries DX12 alone ([`first_backends`]): Vulkan swapchains there present through an
/// extra copy on some drivers (Intel UHD: 35-48 fps at 3200x2000 with ~1.5 ms of GPU work per
/// frame, where DX12 holds 60). WGPU_BACKEND overrides the choice. A transparent window needs a
/// DirectComposition swapchain (an HWND one is always opaque).
fn gpu_instance(display: OwnedDisplayHandle, backends: Option<wgpu::Backends>, transparent: bool) -> wgpu::Instance {
    let mut desc = wgpu::InstanceDescriptor::new_with_display_handle(Box::new(display));
    if let Some(backends) = backends {
        desc.backends = backends;
    }
    // wgpu checks the arguments of indirect draws on the GPU, with compute pipelines it
    // compiles while making the device (~15 ms); plume draws nothing indirectly.
    // WGPU_VALIDATION_INDIRECT_CALL=1 turns the checks back on.
    desc.flags.remove(wgpu::InstanceFlags::VALIDATION_INDIRECT_CALL);
    let mut desc = desc.with_env();
    if transparent {
        desc.backend_options.dx12.presentation_system = wgpu::Dx12SwapchainKind::DxgiFromVisual;
    }
    wgpu::Instance::new(desc)
}

/// DX12 alone on Windows (see [`gpu_instance`]), every backend elsewhere.
pub(crate) fn first_backends() -> Option<wgpu::Backends> {
    cfg!(windows).then_some(wgpu::Backends::DX12)
}

/// The integrated / low-power GPU by default: a UI doesn't need the discrete GPU, and waking
/// it costs power and heat. PLUME_GPU=high opts in.
pub(crate) fn power_preference() -> wgpu::PowerPreference {
    match std::env::var("PLUME_GPU").as_deref() {
        Ok("high") => wgpu::PowerPreference::HighPerformance,
        _ => wgpu::PowerPreference::LowPower,
    }
}

/// The device the shell draws with ([`Renderer::device_descriptor`]), with GPU timestamps for
/// PLUME_STATS (see `Stats`) when the adapter has them.
fn request_device(adapter: &wgpu::Adapter) -> Result<(wgpu::Device, wgpu::Queue), wgpu::RequestDeviceError> {
    let mut desc = Renderer::device_descriptor(adapter);
    if std::env::var_os("PLUME_STATS").is_some() && adapter.features().contains(wgpu::Features::TIMESTAMP_QUERY) {
        desc.required_features |= wgpu::Features::TIMESTAMP_QUERY;
    }
    pollster::block_on(adapter.request_device(&desc))
}

/// Getting the GPU ready for a window, all but the surface: picking the adapter (wgpu makes a
/// device on every GPU to compare them), making the device and compiling the renderer's
/// pipelines, together most of a launch (about 0.3 s on a laptop with two GPUs). [`run`] starts it
/// on a thread before the app's `init` and the window, and [`Gpu::new`] takes it over once the
/// window is there.
struct GpuBoot {
    instance: wgpu::Instance,
    thread: std::thread::JoinHandle<Option<Booted>>,
}

/// What a [`GpuBoot`] made.
struct Booted {
    adapter: wgpu::Adapter,
    device: wgpu::Device,
    queue: wgpu::Queue,
    /// Made for `format` (the one surfaces most likely have) and `blending`.
    renderer: Renderer,
    format: wgpu::TextureFormat,
    blending: Blending,
}

impl GpuBoot {
    fn start(display: OwnedDisplayHandle, transparent: bool, blending: Blending) -> Option<GpuBoot> {
        let instance = gpu_instance(display, first_backends(), transparent);
        let boot_instance = instance.clone();
        let thread = std::thread::Builder::new()
            .name("plume gpu boot".into())
            .spawn(move || {
                let options = wgpu::RequestAdapterOptions {
                    power_preference: power_preference(),
                    force_fallback_adapter: false,
                    compatible_surface: None,
                    apply_limit_buckets: false,
                };
                let adapter = pollster::block_on(boot_instance.request_adapter(&options)).ok()?;
                let (device, queue) = request_device(&adapter).ok()?;
                // The format `Gpu::new` picks from what surfaces report: BGRA8 comes first on
                // DX12, Vulkan and Metal alike.
                let format = match blending {
                    Blending::Linear => wgpu::TextureFormat::Bgra8UnormSrgb,
                    Blending::Srgb => wgpu::TextureFormat::Bgra8Unorm,
                };
                let renderer = Renderer::with_blending(&device, &queue, format, blending);
                Some(Booted { adapter, device, queue, renderer, format, blending })
            })
            .ok()?;
        Some(GpuBoot { instance, thread })
    }

    /// The boot's instance, a surface for `window` and what the boot made, unless the boot
    /// failed or its adapter can't present to the window.
    fn finish(self, window: Arc<Window>) -> Option<(wgpu::Instance, wgpu::Surface<'static>, Booted)> {
        // Made while the thread may still be at work.
        let surface = self.instance.create_surface(window).ok();
        let booted = self.thread.join().unwrap_or_else(|panic| std::panic::resume_unwind(panic))?;
        let surface = surface?;
        booted.adapter.is_surface_supported(&surface).then_some((self.instance, surface, booted))
    }
}

impl Gpu {
    fn new(
        event_loop: &ActiveEventLoop,
        window: Arc<Window>,
        transparent: bool,
        blending: Blending,
        boot: Option<GpuBoot>,
    ) -> Result<Gpu, Box<dyn Error>> {
        let (instance, surface, adapter, device, queue, booted) = match boot.and_then(|boot| boot.finish(window.clone())) {
            Some((instance, surface, booted)) => {
                let Booted { adapter, device, queue, renderer, format, blending } = booted;
                (instance, surface, adapter, device, queue, Some((renderer, format, blending)))
            }
            // No boot, or its adapter can't present to the window: pick one for the window.
            None => {
                let display = || event_loop.owned_display_handle();
                let mut instance = gpu_instance(display(), first_backends(), transparent);
                let mut surface = instance.create_surface(window.clone())?;
                let request = |instance: &wgpu::Instance, surface: &wgpu::Surface<'static>| {
                    pollster::block_on(instance.request_adapter(&wgpu::RequestAdapterOptions {
                        power_preference: power_preference(),
                        force_fallback_adapter: false,
                        compatible_surface: Some(surface),
                        apply_limit_buckets: false,
                    }))
                };
                let adapter = match request(&instance, &surface) {
                    Ok(adapter) => adapter,
                    // No DX12 adapter: fall back to every backend.
                    Err(_) if cfg!(windows) && std::env::var_os("WGPU_BACKEND").is_none() => {
                        instance = gpu_instance(display(), None, transparent);
                        surface = instance.create_surface(window.clone())?;
                        request(&instance, &surface)?
                    }
                    Err(e) => return Err(e.into()),
                };
                let (device, queue) = request_device(&adapter)?;
                (instance, surface, adapter, device, queue, None)
            }
        };
        // PLUME_STATS=1 prints per-second frame timings (see `Stats`), with GPU time when
        // the adapter supports timestamp queries (`request_device` then asks for them).
        let stats = std::env::var_os("PLUME_STATS").is_some();
        let timestamps = device.features().contains(wgpu::Features::TIMESTAMP_QUERY);

        let caps = surface.get_capabilities(&adapter);
        // Blending in linear light, the renderer relies on the surface doing the linear ->
        // sRGB encode, so it prefers an sRGB format; blending in sRGB it writes the sRGB
        // values itself and needs a format without the encode.
        let wanted = |f: &wgpu::TextureFormat| f.is_srgb() == (blending == Blending::Linear);
        let format = caps
            .formats
            .iter()
            .copied()
            .find(wanted)
            .or_else(|| match blending {
                Blending::Linear => caps.formats.first().copied(),
                // A surface without a plain format can't show sRGB blending.
                Blending::Srgb => None,
            })
            .ok_or("surface has no format for the app's blending")?;
        let size = window.inner_size();
        // The renderer paints into its own canvas and copies it into the surface, so the
        // surface needs COPY_DST. Without it, render straight into the surface every frame.
        // Either way COPY_SRC where supported: the backdrop blurs of frames painted straight
        // into the surface (with COPY_DST: runs of frames that change everywhere) copy from it.
        let direct = !caps.usages.contains(wgpu::TextureUsages::COPY_DST);
        let copy_src = caps.usages & wgpu::TextureUsages::COPY_SRC;
        let usage = if direct { wgpu::TextureUsages::RENDER_ATTACHMENT | copy_src } else { Renderer::TARGET_USAGE | copy_src };
        // A DirectComposition swapchain isn't stretched to the window: it shows at 1:1 and the
        // window clips it. So it can be bigger than the window, and a live resize then only
        // reconfigures it now and then (each reconfiguration waits for queued frames, ~30 ms).
        // An HWND swapchain is stretched to the window and must match it exactly.
        let slack = transparent && adapter.get_info().backend == wgpu::Backend::Dx12 && !direct;
        let max_dim = device.limits().max_texture_dimension_2d;
        let (width, height) = surface_extent(size, slack, max_dim);
        let config = wgpu::SurfaceConfiguration {
            usage,
            format,
            color_space: wgpu::SurfaceColorSpace::Auto,
            width,
            height,
            // Plain vsync: never tears (FifoRelaxed tears on late frames, Mailbox would let an
            // animating UI spin as fast as it can render). Every surface supports Fifo.
            present_mode: wgpu::PresentMode::Fifo,
            desired_maximum_frame_latency: 2,
            // A transparent window composites premultiplied pixels (what the renderer writes).
            alpha_mode: caps
                .alpha_modes
                .iter()
                .copied()
                .find(|&mode| transparent && composites_premultiplied(mode))
                .unwrap_or(wgpu::CompositeAlphaMode::Auto),
            view_formats: vec![],
        };
        if size.width > 0 && size.height > 0 {
            surface.configure(&device, &config);
        }

        // The boot made its renderer for the format surfaces usually have.
        let mut renderer = match booted {
            Some((renderer, booted_format, booted_blending)) if booted_format == format && booted_blending == blending => {
                renderer
            }
            _ => Renderer::with_blending(&device, &queue, format, blending),
        };
        if stats {
            let info = adapter.get_info();
            eprintln!(
                "plume: {} ({:?}, {:?}), {:?}, {}x{}, {:?}, latency {}{}",
                info.name,
                info.backend,
                info.device_type,
                config.format,
                config.width,
                config.height,
                config.present_mode,
                config.desired_maximum_frame_latency,
                if direct { ", direct (no COPY_DST)" } else { "" },
            );
            if timestamps {
                renderer.set_gpu_timing(&device, &queue, true);
            }
        }
        Ok(Gpu {
            instance,
            adapter,
            surface,
            device,
            queue,
            config,
            renderer,
            direct,
            force_present: true,
            reconfigure: false,
            stats: stats.then(Stats::default),
            pending_size: None,
            slack,
            max_dim,
        })
    }

    /// Records a new window size; the surface is reconfigured once, before the next frame.
    /// (A live resize sends several sizes per frame, and each reconfiguration waits for the
    /// GPU to go idle.)
    fn resize(&mut self, size: PhysicalSize<u32>) {
        if size.width == 0 || size.height == 0 {
            return; // minimized: keep the old configuration, rendering is skipped
        }
        self.pending_size = Some(size);
    }

    /// Reconfigures the surface for the last size given to [`Gpu::resize`] when it changed
    /// (with `slack`: only when the window outgrew the surface or shrank well below it).
    fn apply_resize(&mut self) {
        let Some(size) = self.pending_size.take() else { return };
        let (w, h) = (self.config.width, self.config.height);
        let fits = if self.slack {
            let roomy = |have: u32, need: u32| have >= need && have <= need + need / 2 + 256;
            roomy(w, size.width) && roomy(h, size.height)
        } else {
            (w, h) == (size.width, size.height)
        };
        // The window shows a new part of the surface (or a new size): present even if the
        // canvas didn't change.
        self.force_present = true;
        if fits {
            return;
        }
        let start = Instant::now();
        (self.config.width, self.config.height) = surface_extent(size, self.slack, self.max_dim);
        self.surface.configure(&self.device, &self.config);
        if let Some(stats) = &mut self.stats {
            stats.resizes += 1;
            stats.resize += start.elapsed();
        }
    }

    /// Acquires the next frame. Outdated or lost surfaces are reconfigured
    /// (lost ones recreated) and the acquire is retried once.
    fn acquire(&mut self, window: &Arc<Window>) -> Option<wgpu::SurfaceTexture> {
        for _ in 0..2 {
            match self.surface.get_current_texture() {
                wgpu::CurrentSurfaceTexture::Success(frame) => return Some(frame),
                wgpu::CurrentSurfaceTexture::Suboptimal(frame) => {
                    self.reconfigure = true;
                    return Some(frame);
                }
                wgpu::CurrentSurfaceTexture::Outdated => {
                    self.surface.configure(&self.device, &self.config);
                    self.force_present = true;
                }
                wgpu::CurrentSurfaceTexture::Lost => match self.instance.create_surface(window.clone()) {
                    Ok(surface) => {
                        self.surface = surface;
                        // Capabilities can't change for the same window and adapter, but
                        // make sure the adapter can still present to it.
                        if self.surface.get_capabilities(&self.adapter).formats.is_empty() {
                            eprintln!("plume: recreated surface is not supported by the adapter");
                            return None;
                        }
                        self.surface.configure(&self.device, &self.config);
                        self.force_present = true;
                    }
                    Err(err) => {
                        eprintln!("plume: failed to recreate the lost surface: {err}");
                        return None;
                    }
                },
                // Skip this frame; the next event (e.g. un-occlusion, resize) redraws.
                wgpu::CurrentSurfaceTexture::Timeout | wgpu::CurrentSurfaceTexture::Occluded => return None,
                wgpu::CurrentSurfaceTexture::Validation => {
                    eprintln!("plume: validation error while acquiring the surface texture");
                    return None;
                }
            }
        }
        None
    }
}

/// The winit application handler wrapping the user's [`App`].
struct Shell<A: App> {
    config: AppConfig,
    app: A,
    assets: Assets,
    ui: ui::Context,
    window: Option<Arc<Window>>,
    /// The GPU getting ready while the window opens; [`Gpu::new`] takes it.
    boot: Option<GpuBoot>,
    gpu: Option<Gpu>,
    /// Fatal setup error, returned from [`run`] after the loop exits.
    error: Option<Box<dyn Error>>,
    /// Input accumulated since the last frame.
    events: Vec<Event>,
    modifiers: Modifiers,
    /// Last pointer position in logical px (button events carry it).
    pointer: Vec2,
    /// Cursor icon currently set on the window.
    cursor: CursorIcon,
    /// A redraw was requested and `RedrawRequested` hasn't arrived yet.
    redraw_pending: bool,
    /// The last frame changed nothing on screen but the UI wants another one: redraw at
    /// this time (about one display refresh later) instead of right away.
    wake_at: Option<Instant>,
    start: Instant,
    last_frame: Instant,
    /// The UI asked to close the window ([`WindowCommand::Close`]).
    close_requested: bool,
    /// What the platform does for the window (fixed at creation; `maximized` is read per frame).
    window_state: WindowState,
    /// The system clipboard, opened on first use.
    clipboard: Option<arboard::Clipboard>,
    /// Input methods may compose for the window (a text field has the keys).
    ime_allowed: bool,
    /// Where the platform was last told the input method's candidate list goes.
    ime_area: Option<Rect>,
}

impl<A: App> Shell<A> {
    fn request_redraw(&mut self) {
        if !self.redraw_pending {
            if let Some(window) = &self.window {
                window.request_redraw();
                self.redraw_pending = true;
            }
        }
    }

    fn push_event(&mut self, event: Event) {
        self.events.push(event);
        self.request_redraw();
    }

    fn redraw(&mut self) {
        self.redraw_pending = false;
        self.wake_at = None;
        let (Some(window), Some(gpu)) = (&self.window, &mut self.gpu) else { return };
        gpu.apply_resize();
        let size = window.inner_size();
        if size.width == 0 || size.height == 0 {
            return; // minimized; keep queued events for when the window comes back
        }

        let now = Instant::now();
        let dt = (now - self.last_frame).as_secs_f32().min(MAX_DT);
        self.last_frame = now;
        let scale_factor = window.scale_factor() as f32;
        let input = FrameInput {
            screen_size: vec2(size.width as f32 / scale_factor, size.height as f32 / scale_factor),
            scale_factor,
            time: (now - self.start).as_secs_f64(),
            dt,
            modifiers: self.modifiers,
            events: std::mem::take(&mut self.events),
            window: WindowState { maximized: window.is_maximized(), ..self.window_state },
        };

        let app = &mut self.app;
        app.prepare(&mut self.assets);
        let output = self.ui.run(input, &mut self.assets.fonts, |ui| app.ui(ui));
        let ui_time = now.elapsed();
        // Hand the (now empty) events Vec back so its capacity is reused next frame.
        self.events = self.ui.recycle_events();

        if output.cursor != self.cursor {
            self.cursor = output.cursor;
            window.set_cursor(winit_cursor(output.cursor));
        }
        // While Windows moves or resizes the window it keeps the button release to itself,
        // so the UI would think the button is still down (and ignore the next press).
        let mut swallowed_release = false;
        let mut pasted = false;
        for command in &output.window_commands {
            match command {
                // A maximized window doesn't move or resize: Windows never starts its move
                // loop, and winit (0.30) then keeps thinking a drag is under way and ignores
                // every later one. Dragging one restores it under the pointer first, as a
                // system title bar does; resizing one does nothing.
                WindowCommand::StartDrag => {
                    if window.is_maximized() {
                        restore_under_pointer(window, self.pointer);
                    }
                    match window.drag_window() {
                        Ok(()) => swallowed_release = true,
                        Err(err) => eprintln!("plume: can't drag the window: {err}"),
                    }
                }
                WindowCommand::StartResize(_) if window.is_maximized() => {}
                WindowCommand::StartResize(edge) => {
                    let direction = match edge {
                        ResizeEdge::North => ResizeDirection::North,
                        ResizeEdge::South => ResizeDirection::South,
                        ResizeEdge::East => ResizeDirection::East,
                        ResizeEdge::West => ResizeDirection::West,
                        ResizeEdge::NorthEast => ResizeDirection::NorthEast,
                        ResizeEdge::NorthWest => ResizeDirection::NorthWest,
                        ResizeEdge::SouthEast => ResizeDirection::SouthEast,
                        ResizeEdge::SouthWest => ResizeDirection::SouthWest,
                    };
                    match window.drag_resize_window(direction) {
                        Ok(()) => swallowed_release = true,
                        Err(err) => eprintln!("plume: can't resize the window: {err}"),
                    }
                }
                WindowCommand::Minimize => window.set_minimized(true),
                WindowCommand::ToggleMaximize => window.set_maximized(!window.is_maximized()),
                WindowCommand::Close => self.close_requested = true,
                WindowCommand::PasteText => {
                    if let Some(text) = open_clipboard(&mut self.clipboard).and_then(|c| c.get_text().ok()) {
                        self.events.push(Event::Paste(text));
                        pasted = true;
                    }
                }
            }
        }
        if swallowed_release {
            self.events.push(Event::PointerButton { pos: self.pointer, button: PointerButton::Primary, pressed: false });
        }
        if swallowed_release || pasted {
            self.redraw_pending = true;
            window.request_redraw();
        }
        if let Some(text) = output.copied_text {
            if let Some(Err(err)) = open_clipboard(&mut self.clipboard).map(|c| c.set_text(text)) {
                eprintln!("plume: can't copy to the clipboard: {err}");
            }
        }
        // Input methods compose for a text field with the keys, their candidate list beside
        // its caret; they're off otherwise (nothing would take what they compose).
        if output.ime.is_some() != self.ime_allowed {
            self.ime_allowed = output.ime.is_some();
            window.set_ime_allowed(self.ime_allowed);
            self.ime_area = None;
        }
        if let Some(r) = output.ime.filter(|r| Some(*r) != self.ime_area) {
            window.set_ime_cursor_area(LogicalPosition::new(r.min.x, r.min.y), LogicalSize::new(r.width().max(1.0), r.height().max(1.0)));
            self.ime_area = Some(r);
        }

        let clear = self.config.clear_color;
        let t_render = Instant::now();
        let mut presented = false;
        let (mut render, mut acquire, mut present) = (Duration::ZERO, Duration::ZERO, Duration::ZERO);
        if gpu.direct {
            if let Some(frame) = gpu.acquire(window) {
                let t = Instant::now();
                acquire = t - t_render;
                gpu.renderer.render(&gpu.device, &gpu.queue, &frame.texture, &output.draw_list, &mut self.assets, scale_factor, clear);
                render = t.elapsed();
                let t = Instant::now();
                window.pre_present_notify();
                gpu.queue.present(frame);
                present = t.elapsed();
                presented = true;
            }
        } else {
            // Paint the damage into the canvas first: the GPU works on it while we wait for
            // a swapchain image.
            let size = (size.width, size.height);
            let changed =
                gpu.renderer.update(&gpu.device, &gpu.queue, &output.draw_list, &mut self.assets, size, scale_factor, clear);
            render = t_render.elapsed();
            if changed || gpu.force_present {
                let t = Instant::now();
                if let Some(frame) = gpu.acquire(window) {
                    let t_present = Instant::now();
                    acquire = t_present - t;
                    gpu.renderer.present(&gpu.device, &gpu.queue, &frame.texture);
                    window.pre_present_notify();
                    gpu.queue.present(frame);
                    present = t_present.elapsed();
                    presented = true;
                    gpu.force_present = false;
                } else {
                    // Not shown: present the canvas with the next frame even if it's unchanged.
                    gpu.force_present = true;
                }
            }
        }
        if presented && gpu.reconfigure {
            gpu.reconfigure = false;
            gpu.surface.configure(&gpu.device, &gpu.config);
        }
        if let Some(stats) = &mut gpu.stats {
            stats.record(presented, ui_time, render, acquire, present, gpu.renderer.stats());
        }

        // Return the draw list so the next frame reuses its buffers.
        self.ui.recycle(output.draw_list);
        if output.repaint {
            if presented {
                // Presenting waited for vsync: that paces the next frame.
                self.request_redraw();
            } else {
                // Nothing to wait for: pace the next frame to the display with a timer.
                let refresh = window.current_monitor().and_then(|m| m.refresh_rate_millihertz()).filter(|&mhz| mhz > 0);
                let interval = Duration::from_secs_f64(1000.0 / refresh.unwrap_or(60_000) as f64);
                self.wake_at = Some(now + interval);
            }
        } else if let Some(after) = output.repaint_after {
            // Nothing moves until then (a caret's next blink): sleep till it's due.
            self.wake_at = Some(now + after);
        }
    }

    fn keyboard_input(&mut self, event: KeyEvent) {
        let pressed = event.state == ElementState::Pressed;
        if let Some(key) = translate_key(&event) {
            self.push_event(Event::Key { key, pressed });
            if pressed && key == Key::V && self.modifiers.ctrl {
                // Files copied in the file manager, else text, else a picture.
                if let Some(clipboard) = open_clipboard(&mut self.clipboard) {
                    if let Ok(files) = clipboard.get().file_list().map_err(drop).and_then(|f| if f.is_empty() { Err(()) } else { Ok(f) }) {
                        self.push_event(Event::PasteFiles(files));
                    } else if let Ok(text) = clipboard.get_text() {
                        self.push_event(Event::Paste(text));
                    } else if let Ok(image) = clipboard.get_image() {
                        let (width, height) = (image.width as u32, image.height as u32);
                        self.push_event(Event::PasteImage { width, height, rgba: Arc::new(image.bytes.into_owned()) });
                    }
                }
            }
        }
        // A Ctrl (Cmd) chord is a shortcut, not typing: winit still gives it the key's text
        // (Ctrl+S is "s" on Windows). Ctrl+Alt is AltGr there, which does type (@, €).
        if pressed && !(self.modifiers.ctrl && !self.modifiers.alt) {
            if let Some(text) = &event.text {
                let text: String = text.chars().filter(|c| !c.is_control()).collect();
                if !text.is_empty() {
                    self.push_event(Event::Text(text));
                }
            }
        }
    }
}

/// Restores the maximized `window` so the place `pointer` (logical, in the window) is on
/// stays under the pointer: as far across the restored window as it was across the
/// maximized one, as far below its top.
fn restore_under_pointer(window: &Window, pointer: Vec2) {
    let (Ok(at), wide) = (window.outer_position(), window.outer_size().width.max(1) as f32) else {
        window.set_maximized(false);
        return;
    };
    let px = pointer.x * window.scale_factor() as f32;
    let across = (px / wide).clamp(0.0, 1.0);
    window.set_maximized(false);
    let restored = window.outer_size().width as f32;
    let x = at.x as f32 + px - across * restored;
    window.set_outer_position(PhysicalPosition::new(x.round() as i32, at.y));
}

/// The system clipboard in `slot`, opened on first use (None if the platform has none).
fn open_clipboard(slot: &mut Option<arboard::Clipboard>) -> Option<&mut arboard::Clipboard> {
    if slot.is_none() {
        match arboard::Clipboard::new() {
            Ok(clipboard) => *slot = Some(clipboard),
            Err(err) => eprintln!("plume: no clipboard: {err}"),
        }
    }
    slot.as_mut()
}

impl<A: App> ApplicationHandler for Shell<A> {
    /// A [`Waker`] woke the app.
    fn user_event(&mut self, _event_loop: &ActiveEventLoop, _event: ()) {
        self.request_redraw();
    }

    fn resumed(&mut self, event_loop: &ActiveEventLoop) {
        if self.window.is_some() {
            return;
        }
        // Never open larger than the screen (high-DPI laptops are often under 1440 logical px
        // wide): keep the window within 90% of the primary monitor.
        let (mut width, mut height) = self.config.size;
        if let Some(monitor) = event_loop.primary_monitor() {
            let screen = monitor.size().to_logical::<f32>(monitor.scale_factor());
            width = width.min(screen.width * 0.9);
            height = height.min(screen.height * 0.9);
        }
        let attributes = Window::default_attributes()
            .with_title(self.config.title.clone())
            .with_inner_size(LogicalSize::new(width, height))
            .with_decorations(self.config.decorations)
            .with_transparent(self.config.transparent)
            .with_theme(self.config.dark.then_some(winit::window::Theme::Dark))
            // A see-through window starts hidden and is shown once it has its final size:
            // on Windows, winit creates windows at a default size and then resizes them, and
            // whatever DWM sets up for a visible window at that first size (the area its
            // transparency and backdrop cover) doesn't follow the resize.
            .with_visible(!self.config.transparent);
        let (attributes, window_state) = platform_style(attributes, &self.config);
        self.window_state = window_state;
        let window = match event_loop.create_window(attributes) {
            Ok(window) => Arc::new(window),
            Err(err) => {
                self.error = Some(err.into());
                event_loop.exit();
                return;
            }
        };
        match Gpu::new(event_loop, window.clone(), self.config.transparent, self.app.blending(), self.boot.take()) {
            Ok(gpu) => {
                // Without a premultiplied (see-through) surface the backdrop can't show: the
                // app must paint opaque.
                if composites_premultiplied(gpu.config.alpha_mode) {
                    self.window_state.transparent = true;
                } else {
                    self.window_state.blur_behind = false;
                }
                self.gpu = Some(gpu);
            }
            Err(err) => {
                self.error = Some(err);
                event_loop.exit();
                return;
            }
        }
        if self.config.transparent {
            window.set_visible(true);
        }
        self.window = Some(window);
        self.request_redraw();
    }

    fn new_events(&mut self, _event_loop: &ActiveEventLoop, cause: StartCause) {
        if let StartCause::ResumeTimeReached { .. } = cause {
            if self.wake_at.is_some_and(|t| t <= Instant::now()) {
                self.wake_at = None;
                self.request_redraw();
            }
        }
    }

    fn about_to_wait(&mut self, event_loop: &ActiveEventLoop) {
        event_loop.set_control_flow(match self.wake_at {
            Some(t) => ControlFlow::WaitUntil(t),
            None => ControlFlow::Wait,
        });
    }

    fn window_event(&mut self, event_loop: &ActiveEventLoop, _id: WindowId, event: WindowEvent) {
        let scale = self.window.as_ref().map_or(1.0, |w| w.scale_factor());
        match event {
            WindowEvent::CloseRequested => {
                if self.app.close_requested() {
                    event_loop.exit();
                } else {
                    // The app asks first: a frame to show it.
                    self.request_redraw();
                }
            }
            WindowEvent::RedrawRequested => {
                self.redraw();
                if self.close_requested {
                    event_loop.exit();
                }
            }
            WindowEvent::Resized(size) => {
                if let Some(gpu) = &mut self.gpu {
                    gpu.resize(size);
                }
                self.request_redraw();
            }
            // A `Resized` with the new physical size follows; text must be re-rasterized
            // at the new scale, so repaint even if the physical size didn't change.
            WindowEvent::ScaleFactorChanged { .. } => self.request_redraw(),
            WindowEvent::Occluded(false) => {
                if let Some(gpu) = &mut self.gpu {
                    gpu.force_present = true;
                }
                self.request_redraw();
            }
            WindowEvent::CursorMoved { position, .. } => {
                let p = position.to_logical::<f32>(scale);
                self.pointer = vec2(p.x, p.y);
                self.push_event(Event::PointerMoved(self.pointer));
            }
            WindowEvent::CursorLeft { .. } => self.push_event(Event::PointerLeft),
            WindowEvent::MouseInput { state, button, .. } => {
                let button = match button {
                    MouseButton::Left => PointerButton::Primary,
                    MouseButton::Right => PointerButton::Secondary,
                    MouseButton::Middle => PointerButton::Middle,
                    _ => return,
                };
                self.push_event(Event::PointerButton {
                    pos: self.pointer,
                    button,
                    pressed: state == ElementState::Pressed,
                });
            }
            WindowEvent::MouseWheel { delta, .. } => {
                let delta = match delta {
                    MouseScrollDelta::LineDelta(x, y) => vec2(x * PIXELS_PER_LINE, y * PIXELS_PER_LINE),
                    MouseScrollDelta::PixelDelta(p) => {
                        let p = p.to_logical::<f32>(scale);
                        vec2(p.x, p.y)
                    }
                };
                self.push_event(Event::Scroll(delta));
            }
            WindowEvent::ModifiersChanged(m) => {
                let state = m.state();
                self.modifiers = Modifiers {
                    shift: state.shift_key(),
                    // Cmd plays the role of Ctrl for shortcuts on macOS.
                    ctrl: state.control_key() || (cfg!(target_os = "macos") && state.super_key()),
                    alt: state.alt_key(),
                };
                self.request_redraw();
            }
            WindowEvent::KeyboardInput { event, .. } => self.keyboard_input(event),
            WindowEvent::DroppedFile(path) => {
                self.push_event(Event::DroppedFile(path));
                self.request_redraw();
            }
            WindowEvent::Ime(ime) => match ime {
                Ime::Preedit(text, cursor) => self.push_event(Event::Preedit { text, cursor }),
                Ime::Commit(text) => {
                    let text: String = text.chars().filter(|c| !c.is_control()).collect();
                    if !text.is_empty() {
                        self.push_event(Event::Text(text));
                    }
                }
                // Switched off mid-composition: what was composed is gone.
                Ime::Disabled => self.push_event(Event::Preedit { text: String::new(), cursor: None }),
                Ime::Enabled => {}
            },
            _ => {}
        }
    }
}

/// The surface size for a window of `size`: the same, or with `slack` a quarter more
/// (rounded up to 256 px, within `max`) so a live resize mostly fits without reconfiguring.
fn surface_extent(size: PhysicalSize<u32>, slack: bool, max: u32) -> (u32, u32) {
    let (w, h) = (size.width.max(1), size.height.max(1));
    if !slack {
        return (w, h);
    }
    let grow = |v: u32| (v + v / 4).next_multiple_of(256).min(max).max(v);
    (grow(w), grow(h))
}

/// Whether a surface in `mode` shows premultiplied pixels see-through. On macOS wgpu calls the
/// see-through mode `PostMultiplied`, but it only marks the CAMetalLayer non-opaque, and Core
/// Animation composites layer contents as premultiplied.
fn composites_premultiplied(mode: wgpu::CompositeAlphaMode) -> bool {
    mode == wgpu::CompositeAlphaMode::PreMultiplied
        || (cfg!(target_os = "macos") && mode == wgpu::CompositeAlphaMode::PostMultiplied)
}

/// Platform window styling for `config`, and what the platform will do for the window.
///
/// Windows: frameless windows keep the system shadow. Windows 11 (build 22000+) rounds
/// their corners. The acrylic backdrop (`DWMWA_SYSTEMBACKDROP_TYPE`) only exists from
/// Windows 11 22H2 (build 22621): older versions get no blur (`blur_behind` stays off) and
/// the app paints opaque, rather than a weak or laggy substitute.
fn platform_style(attributes: WindowAttributes, config: &AppConfig) -> (WindowAttributes, WindowState) {
    #[cfg(windows)]
    {
        use winit::platform::windows::{BackdropType, CornerPreference, WindowAttributesExtWindows};
        let build = windows_build();
        let rounded = build >= 22000;
        let blur = config.transparent && config.blur_behind && build >= 22621;
        let mut attributes = attributes;
        if !config.decorations {
            attributes = attributes.with_undecorated_shadow(true);
        }
        if !config.decorations && rounded {
            attributes = attributes.with_corner_preference(CornerPreference::Round);
        }
        if config.transparent {
            // The surface is a DirectComposition visual, so the window needs no GDI
            // redirection surface. With one, DWM keeps parts of it opaque: winit makes it
            // see-through only for the window's first (default) size and place.
            attributes = attributes.with_no_redirection_bitmap(true);
        }
        if blur {
            attributes = attributes.with_system_backdrop(BackdropType::TransientWindow);
        }
        // `transparent` is set once the surface turns out to support it.
        (attributes, WindowState { blur_behind: blur, system_rounded: rounded, ..WindowState::default() })
    }
    #[cfg(not(windows))]
    {
        let _ = config;
        (attributes, WindowState::default())
    }
}

/// The Windows build number (e.g. 22631 for Windows 11 23H2), or 0 if unknown.
/// `RtlGetVersion` reports the real version, unlike `GetVersionEx` without a manifest.
#[cfg(windows)]
fn windows_build() -> u32 {
    #[repr(C)]
    struct OsVersionInfo {
        size: u32,
        major: u32,
        minor: u32,
        build: u32,
        platform: u32,
        service_pack: [u16; 128],
    }
    #[link(name = "ntdll")]
    extern "system" {
        fn RtlGetVersion(info: *mut OsVersionInfo) -> i32;
    }
    let mut info = OsVersionInfo {
        size: std::mem::size_of::<OsVersionInfo>() as u32,
        major: 0,
        minor: 0,
        build: 0,
        platform: 0,
        service_pack: [0; 128],
    };
    // SAFETY: `info` is a properly sized, writable RTL_OSVERSIONINFOW with `size` set, which
    // is all RtlGetVersion requires; it returns STATUS_SUCCESS (0) and only writes into it.
    if unsafe { RtlGetVersion(&mut info) } == 0 {
        info.build
    } else {
        0
    }
}

/// Maps a winit key event to [`Key`]. Named keys use the logical key (layout
/// aware); letters use the physical key so shortcuts like Ctrl+C work on any
/// layout and regardless of what text Ctrl+letter produces.
fn translate_key(event: &KeyEvent) -> Option<Key> {
    use winit::keyboard::Key as WKey;
    if let WKey::Named(named) = &event.logical_key {
        let key = match named {
            NamedKey::Enter => Key::Enter,
            NamedKey::Escape => Key::Escape,
            NamedKey::Tab => Key::Tab,
            NamedKey::Backspace => Key::Backspace,
            NamedKey::Delete => Key::Delete,
            NamedKey::ArrowLeft => Key::Left,
            NamedKey::ArrowRight => Key::Right,
            NamedKey::ArrowUp => Key::Up,
            NamedKey::ArrowDown => Key::Down,
            NamedKey::Home => Key::Home,
            NamedKey::End => Key::End,
            NamedKey::PageUp => Key::PageUp,
            NamedKey::PageDown => Key::PageDown,
            NamedKey::Space => Key::Space,
            NamedKey::F1 => Key::F1,
            NamedKey::F2 => Key::F2,
            NamedKey::F3 => Key::F3,
            NamedKey::F4 => Key::F4,
            NamedKey::F5 => Key::F5,
            NamedKey::F6 => Key::F6,
            NamedKey::F7 => Key::F7,
            NamedKey::F8 => Key::F8,
            NamedKey::F9 => Key::F9,
            NamedKey::F10 => Key::F10,
            NamedKey::F11 => Key::F11,
            NamedKey::F12 => Key::F12,
            _ => return None,
        };
        return Some(key);
    }
    let PhysicalKey::Code(code) = event.physical_key else { return None };
    Some(match code {
        KeyCode::KeyA => Key::A,
        KeyCode::KeyB => Key::B,
        KeyCode::KeyC => Key::C,
        KeyCode::KeyD => Key::D,
        KeyCode::KeyE => Key::E,
        KeyCode::KeyF => Key::F,
        KeyCode::KeyG => Key::G,
        KeyCode::KeyH => Key::H,
        KeyCode::KeyI => Key::I,
        KeyCode::KeyJ => Key::J,
        KeyCode::KeyK => Key::K,
        KeyCode::KeyL => Key::L,
        KeyCode::KeyM => Key::M,
        KeyCode::KeyN => Key::N,
        KeyCode::KeyO => Key::O,
        KeyCode::KeyP => Key::P,
        KeyCode::KeyQ => Key::Q,
        KeyCode::KeyR => Key::R,
        KeyCode::KeyS => Key::S,
        KeyCode::KeyT => Key::T,
        KeyCode::KeyU => Key::U,
        KeyCode::KeyV => Key::V,
        KeyCode::KeyW => Key::W,
        KeyCode::KeyX => Key::X,
        KeyCode::KeyY => Key::Y,
        KeyCode::KeyZ => Key::Z,
        KeyCode::Digit0 => Key::Digit0,
        KeyCode::Digit1 => Key::Digit1,
        KeyCode::Digit2 => Key::Digit2,
        KeyCode::Digit3 => Key::Digit3,
        KeyCode::Digit4 => Key::Digit4,
        KeyCode::Digit5 => Key::Digit5,
        KeyCode::Digit6 => Key::Digit6,
        KeyCode::Digit7 => Key::Digit7,
        KeyCode::Digit8 => Key::Digit8,
        KeyCode::Digit9 => Key::Digit9,
        KeyCode::Backquote => Key::Backquote,
        KeyCode::Minus => Key::Minus,
        KeyCode::Equal => Key::Equal,
        KeyCode::BracketLeft => Key::BracketLeft,
        KeyCode::BracketRight => Key::BracketRight,
        KeyCode::Backslash => Key::Backslash,
        KeyCode::Semicolon => Key::Semicolon,
        KeyCode::Quote => Key::Quote,
        KeyCode::Comma => Key::Comma,
        KeyCode::Period => Key::Period,
        KeyCode::Slash => Key::Slash,
        KeyCode::Space => Key::Space,
        _ => return None,
    })
}

fn winit_cursor(icon: CursorIcon) -> winit::window::CursorIcon {
    use winit::window::CursorIcon as W;
    match icon {
        CursorIcon::Default => W::Default,
        CursorIcon::Pointer => W::Pointer,
        CursorIcon::Text => W::Text,
        CursorIcon::Grab => W::Grab,
        CursorIcon::Grabbing => W::Grabbing,
        CursorIcon::Move => W::Move,
        CursorIcon::ResizeHorizontal => W::EwResize,
        CursorIcon::ResizeVertical => W::NsResize,
        CursorIcon::ResizeNwSe => W::NwseResize,
        CursorIcon::ResizeNeSw => W::NeswResize,
    }
}
