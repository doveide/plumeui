//! egui's version of plume's `examples/ui_bench.rs`: the same dense frame, timed on the CPU, and
//! with `--gpu` also painted by egui-wgpu into a 2400x1500 texture and waited for.
//!
//! The frame: a dock (egui_dock) of three tab groups (24 + 10 + 6 tabs, side by side and split)
//! and a floating dock window of 2 tabs; the first group's active tab a list of 1500 rows (a
//! label, a button, a check box for plume's toggle, a toggle button for its chip, and a weak
//! label each); a floating "Inspector" window of 24 label + check box rows; and the pointer
//! sweeping over all of it, so hover changes every frame. Like plume, egui is immediate mode:
//! the whole UI is built every frame. The list runs twice: every row built (`ScrollArea::show`)
//! and only the rows in view (`ScrollArea::show_rows`).
//!
//! A frame is `Context::run_ui` (build, layout, hit testing, shapes), then
//! `Context::tessellate` (shapes to triangles), which egui needs before its renderer can draw;
//! with `--gpu` also egui-wgpu uploading and drawing the frame, waited for. egui repaints the
//! whole frame every frame.
//!
//! `cargo run --release -- [--frames N] [--gpu]`

use std::alloc::{GlobalAlloc, Layout, System};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, Instant};

use egui::{pos2, vec2, Event, Pos2, RawInput, Rect, ViewportId};
use egui_dock::{DockArea, DockState, NodeIndex, TabViewer};

/// Counts every heap allocation, as plume's bench does.
struct Counting;
static ALLOCS: AtomicU64 = AtomicU64::new(0);

unsafe impl GlobalAlloc for Counting {
    unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
        ALLOCS.fetch_add(1, Ordering::Relaxed);
        unsafe { System.alloc(layout) }
    }
    unsafe fn alloc_zeroed(&self, layout: Layout) -> *mut u8 {
        ALLOCS.fetch_add(1, Ordering::Relaxed);
        unsafe { System.alloc_zeroed(layout) }
    }
    unsafe fn realloc(&self, ptr: *mut u8, layout: Layout, new_size: usize) -> *mut u8 {
        ALLOCS.fetch_add(1, Ordering::Relaxed);
        unsafe { System.realloc(ptr, layout, new_size) }
    }
    unsafe fn dealloc(&self, ptr: *mut u8, layout: Layout) {
        unsafe { System.dealloc(ptr, layout) }
    }
}

#[global_allocator]
static GLOBAL: Counting = Counting;

const ROWS: usize = 1500;
const SIZE: (f32, f32) = (1600.0, 1000.0);
const SCALE: f32 = 1.5;
const TARGET: (u32, u32) = (2400, 1500);

struct State {
    toggles: Vec<bool>,
    chips: Vec<bool>,
    text: String,
    seg: usize,
    virtual_rows: bool,
}

fn row(ui: &mut egui::Ui, s: &mut State, i: usize) {
    ui.horizontal(|ui| {
        ui.label("src/ui/widgets/dock/view.rs");
        if ui.button("Open").clicked() {
            s.seg = i % 3;
        }
        ui.checkbox(&mut s.toggles[i], "");
        ui.toggle_value(&mut s.chips[i], "staged");
        ui.weak("+12 −3");
    });
}

fn rows(ui: &mut egui::Ui, s: &mut State) {
    let scroll = egui::ScrollArea::vertical().id_salt("rows").auto_shrink(false);
    if s.virtual_rows {
        let h = ui.spacing().interact_size.y;
        scroll.show_rows(ui, h, ROWS, |ui, range| {
            for i in range {
                row(ui, s, i);
            }
        });
    } else {
        scroll.show(ui, |ui| {
            for i in 0..ROWS {
                ui.push_id(i, |ui| row(ui, s, i));
            }
        });
    }
}

struct Tabs<'a>(&'a mut State);

impl TabViewer for Tabs<'_> {
    type Tab = String;

    fn title(&mut self, tab: &mut String) -> egui::WidgetText {
        tab.as_str().into()
    }

    fn id(&mut self, tab: &mut String) -> egui::Id {
        egui::Id::unique(tab.as_str())
    }

    fn ui(&mut self, ui: &mut egui::Ui, tab: &mut String) {
        let s = &mut *self.0;
        if tab == "rows" {
            rows(ui, s);
        } else {
            ui.heading(tab.as_str());
            ui.horizontal(|ui| {
                for (i, name) in ["Alpha", "Beta", "Gamma"].into_iter().enumerate() {
                    ui.selectable_value(&mut s.seg, i, name);
                }
            });
            ui.text_edit_singleline(&mut s.text);
        }
    }
}

fn dock() -> DockState<String> {
    let mut tabs: Vec<String> = vec!["rows".into()];
    tabs.extend((1..24).map(|i| format!("file_{i:02}.rs")));
    let mut dock = DockState::new(tabs);
    let surface = dock.main_surface_mut();
    let [_, right] = surface.split_right(NodeIndex::root(), 0.65, (0..10).map(|i| format!("panel {i}")).collect());
    surface.split_below(right, 0.6, (0..6).map(|i| format!("log {i}")).collect());
    let window = dock.add_window(vec!["console".into(), "notes".into()]);
    if let Some(w) = dock.get_window_state_mut(window) {
        w.set_position(pos2(300.0, 500.0)).set_size(vec2(420.0, 260.0));
    }
    dock
}

fn frame(ui: &mut egui::Ui, dock: &mut DockState<String>, s: &mut State) {
    DockArea::new(dock).show_inside(ui, &mut Tabs(s));
    egui::Window::new("Inspector").default_rect(Rect::from_min_size(pos2(900.0, 120.0), vec2(320.0, 420.0))).show(ui.ctx(), |ui| {
        for i in 0..24 {
            ui.push_id(i, |ui| {
                ui.horizontal(|ui| {
                    ui.label("property");
                    ui.checkbox(&mut s.toggles[i], "");
                });
            });
        }
    });
}

/// Paints each frame for `--gpu`: egui-wgpu into an offscreen texture, waited for.
struct Gpu {
    device: wgpu::Device,
    queue: wgpu::Queue,
    renderer: egui_wgpu::Renderer,
    view: wgpu::TextureView,
}

impl Gpu {
    /// egui does its own gamma: it draws into a non-sRGB target.
    const FORMAT: wgpu::TextureFormat = wgpu::TextureFormat::Bgra8Unorm;

    /// The GPU plume's bench picks: DX12 on Windows, the integrated one.
    fn new() -> Gpu {
        let mut desc = wgpu::InstanceDescriptor::new_without_display_handle();
        if cfg!(windows) {
            desc.backends = wgpu::Backends::DX12;
        }
        let instance = wgpu::Instance::new(desc.with_env());
        let options = wgpu::RequestAdapterOptions { power_preference: wgpu::PowerPreference::LowPower, ..Default::default() };
        let adapter = pollster::block_on(instance.request_adapter(&options)).expect("no GPU adapter");
        println!("adapter: {:?} ({:?})", adapter.get_info().name, adapter.get_info().backend);
        let (device, queue) = pollster::block_on(adapter.request_device(&wgpu::DeviceDescriptor::default())).expect("no device");
        let renderer = egui_wgpu::Renderer::new(&device, Self::FORMAT, egui_wgpu::RendererOptions::default());
        let target = device.create_texture(&wgpu::TextureDescriptor {
            label: Some("egui bench target"),
            size: wgpu::Extent3d { width: TARGET.0, height: TARGET.1, depth_or_array_layers: 1 },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: Self::FORMAT,
            usage: wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::COPY_SRC,
            view_formats: &[],
        });
        let view = target.create_view(&wgpu::TextureViewDescriptor::default());
        Gpu { device, queue, renderer, view }
    }

    /// Uploads the frame's textures and meshes, draws all of it and waits for the GPU.
    fn draw(&mut self, textures: &egui::TexturesDelta, jobs: &[egui::ClippedPrimitive]) {
        for (id, deltas) in &textures.set {
            for delta in deltas {
                self.renderer.update_texture(&self.device, &self.queue, *id, delta);
            }
        }
        let screen = egui_wgpu::ScreenDescriptor { size_in_pixels: [TARGET.0, TARGET.1], pixels_per_point: SCALE };
        let mut encoder = self.device.create_command_encoder(&wgpu::CommandEncoderDescriptor::default());
        let extra = self.renderer.update_buffers(&self.device, &self.queue, &mut encoder, jobs, &screen);
        {
            let mut pass = encoder
                .begin_render_pass(&wgpu::RenderPassDescriptor {
                    label: None,
                    color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                        view: &self.view,
                        depth_slice: None,
                        resolve_target: None,
                        ops: wgpu::Operations { load: wgpu::LoadOp::Clear(wgpu::Color::BLACK), store: wgpu::StoreOp::Store },
                    })],
                    ..Default::default()
                })
                .forget_lifetime();
            self.renderer.render(&mut pass, jobs, &screen);
        }
        self.queue.submit(extra.into_iter().chain([encoder.finish()]));
        for id in &textures.free {
            self.renderer.free_texture(id);
        }
        self.device.poll(wgpu::PollType::wait_indefinitely()).expect("poll");
    }
}

fn run(frames: usize, virtual_rows: bool, mut gpu: Option<&mut Gpu>) {
    let mut s = State { toggles: vec![false; ROWS], chips: vec![true; ROWS], text: "hello".into(), seg: 0, virtual_rows };
    let mut dock = dock();
    let ctx = egui::Context::default();
    let warmup = 120;
    let (mut build, mut total) = (Vec::with_capacity(frames), Vec::with_capacity(frames));
    let (mut build_allocs, mut total_allocs) = (0, 0);
    let mut shapes = 0;
    for f in 0..warmup + frames {
        // The pointer sweeps across the frame: hover moves from widget to widget.
        let t = f as f32 / 90.0;
        let p = Pos2::new(800.0 + 700.0 * (t * 1.3).sin(), 500.0 + 450.0 * (t * 0.7).cos());
        let mut input = RawInput {
            screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(SIZE.0, SIZE.1))),
            time: Some(f as f64 / 60.0),
            predicted_dt: 1.0 / 60.0,
            events: vec![Event::PointerMoved(p)],
            ..Default::default()
        };
        input.viewports.entry(ViewportId::ROOT).or_default().native_pixels_per_point = Some(SCALE);

        let a0 = ALLOCS.load(Ordering::Relaxed);
        let t0 = Instant::now();
        let out = ctx.run_ui(input, |ui| frame(ui, &mut dock, &mut s));
        let t1 = Instant::now();
        let a1 = ALLOCS.load(Ordering::Relaxed);
        shapes = out.shapes.len();
        let jobs = ctx.tessellate(out.shapes, out.pixels_per_point);
        if let Some(g) = gpu.as_deref_mut() {
            g.draw(&out.textures_delta, &jobs);
        }
        let t2 = Instant::now();
        let a2 = ALLOCS.load(Ordering::Relaxed);
        if f >= warmup {
            build.push(t1 - t0);
            total.push(t2 - t0);
            build_allocs += a1 - a0;
            total_allocs += a2 - a0;
        }
    }
    let how = if virtual_rows { "ScrollArea::show_rows (rows in view)" } else { "ScrollArea::show (every row)" };
    println!("{ROWS} rows in {how}: {frames} frames, {shapes} shapes each");
    report("run_ui (build, layout, shapes)", &mut build, build_allocs, frames);
    let what = if gpu.is_some() { "run_ui + tessellate + paint everything + wait for GPU" } else { "run_ui + tessellate" };
    report(what, &mut total, total_allocs, frames);
}

fn report(name: &str, samples: &mut [Duration], allocs: u64, frames: usize) {
    samples.sort();
    let at = |q: f64| samples[((samples.len() - 1) as f64 * q).round() as usize];
    let us = |d: Duration| d.as_secs_f64() * 1e6;
    println!(
        "  {name}: median {:.1} µs, p95 {:.1} µs, max {:.1} µs, {:.2} heap allocations per frame",
        us(at(0.5)),
        us(at(0.95)),
        us(at(1.0)),
        allocs as f64 / frames as f64
    );
}

fn main() {
    let mut frames = 600;
    let mut use_gpu = false;
    let mut args = std::env::args().skip(1);
    while let Some(a) = args.next() {
        match a.as_str() {
            "--frames" => frames = args.next().and_then(|n| n.parse().ok()).expect("--frames N"),
            "--gpu" => use_gpu = true,
            other => panic!("unknown argument {other:?} (expected --frames N, --gpu)"),
        }
    }
    if cfg!(debug_assertions) {
        eprintln!("debug build: time a --release build");
    }
    let mut gpu = use_gpu.then(Gpu::new);
    for virtual_rows in [false, true] {
        run(frames, virtual_rows, gpu.as_mut());
    }
}
