//! UI-side benchmark: what building a dense frame with `plumeui::ui` costs on the CPU (ids,
//! layout, hit testing, animation, text measuring, draw list), with no GPU involved; with
//! `--gpu`, also what painting it costs: each frame is built, painted by plume's renderer
//! into an offscreen target (2400×1500) and waited for.
//!
//! The frame: a dock area with 3 tab groups (40 tabs) and a floating dock window, the active
//! tab a list of 1500 rows (a label, a button, a toggle, a chip and a muted label each), a
//! floating window of widgets, and the pointer sweeping over all of it (hover changes every
//! frame). Run twice: the list in a plain scroll area (every row built), and in
//! `scroll_area_rows` (only the rows in view built). With `--gpu` each runs twice more: painting
//! only what changed (as an app does), and repainting everything every frame.
//!
//! `cargo run --release --example ui_bench` (`-- --frames N`, `-- --gpu`).

use std::alloc::{GlobalAlloc, Layout, System};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, Instant};

use plumeui::input::{Event, FrameInput};
use plumeui::paint::DrawList;
use plumeui::render::Renderer;
use plumeui::ui::{Context, DockState, Side, Ui, Window};
use plumeui::{vec2, Assets, Color, Rect};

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

struct State {
    dock: DockState<String>,
    toggles: Vec<bool>,
    chips: Vec<bool>,
    text: String,
    seg: usize,
    /// Rows in `scroll_area_rows` rather than all in a `scroll_area`.
    virtual_rows: bool,
}

fn row(ui: &mut Ui, s: &mut State, i: usize) {
    ui.horizontal(|ui| {
        ui.label("src/ui/widgets/dock/view.rs");
        if ui.button("Open").clicked {
            s.seg = i % 3;
        }
        ui.toggle(&mut s.toggles[i]);
        ui.chip(&mut s.chips[i], "staged");
        ui.label_muted("+12 −3");
    });
}

fn rows(ui: &mut Ui, s: &mut State) {
    if s.virtual_rows {
        let h = ui.style().interact_height + ui.style().spacing.y;
        ui.scroll_area_rows("rows", h, ROWS, |ui, i| row(ui, s, i));
    } else {
        ui.scroll_area("rows", |ui| {
            for i in 0..ROWS {
                ui.push_id(i, |ui| row(ui, s, i));
            }
        });
    }
}

fn frame(ui: &mut Ui, s: &mut State) {
    let screen = ui.screen_rect();
    // The tabs' content needs the rest of the state: take the dock out for the closure.
    let mut dock = std::mem::replace(&mut s.dock, DockState::new(Vec::new()));
    ui.dock_area(&mut dock, screen, |ui, tab| {
        if tab == "rows" {
            rows(ui, s);
        } else {
            ui.heading(tab);
            ui.segmented(&mut s.seg, &["Alpha", "Beta", "Gamma"]);
            ui.text_edit(&mut s.text);
        }
    });
    s.dock = dock;
    Window::new("Inspector").default_rect(Rect::from_xywh(900.0, 120.0, 320.0, 420.0)).show(ui, |ui| {
        for i in 0..24 {
            ui.push_id(i, |ui| {
                ui.horizontal(|ui| {
                    ui.label("property");
                    ui.toggle(&mut s.toggles[i]);
                });
            });
        }
    });
}

/// Paints each frame for `--gpu`: plume's renderer into an offscreen target, waited for.
struct Gpu {
    device: wgpu::Device,
    queue: wgpu::Queue,
    renderer: Renderer,
    target: wgpu::Texture,
    /// Repaint the whole frame every frame instead of only what changed.
    full: bool,
}

impl Gpu {
    const FORMAT: wgpu::TextureFormat = wgpu::TextureFormat::Bgra8UnormSrgb;

    fn new(size: (u32, u32), full: bool) -> Gpu {
        // As the app shell picks: shaders compiled while the GPU is picked, DX12 on Windows, the
        // integrated GPU, no GPU checks of indirect draws (plume draws nothing indirectly).
        plumeui::render::prepare_shaders();
        let mut desc = wgpu::InstanceDescriptor::new_without_display_handle();
        if cfg!(windows) {
            desc.backends = wgpu::Backends::DX12;
        }
        desc.flags.remove(wgpu::InstanceFlags::VALIDATION_INDIRECT_CALL);
        let instance = wgpu::Instance::new(desc.with_env());
        let options = wgpu::RequestAdapterOptions { power_preference: wgpu::PowerPreference::LowPower, ..Default::default() };
        let adapter = pollster::block_on(instance.request_adapter(&options)).expect("no GPU adapter");
        let (device, queue) = pollster::block_on(adapter.request_device(&Renderer::device_descriptor(&adapter))).expect("no device");
        let renderer = Renderer::new(&device, &queue, Self::FORMAT);
        let target = device.create_texture(&wgpu::TextureDescriptor {
            label: Some("ui_bench target"),
            size: wgpu::Extent3d { width: size.0, height: size.1, depth_or_array_layers: 1 },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: Self::FORMAT,
            // As the app shell configures its surface.
            usage: Renderer::TARGET_USAGE | wgpu::TextureUsages::COPY_SRC,
            view_formats: &[],
        });
        Gpu { device, queue, renderer, target, full }
    }

    /// As a window does each frame (minus the swapchain): paint, present, and here wait for
    /// the GPU to finish.
    fn draw(&mut self, list: &DrawList, assets: &mut Assets) {
        if self.full {
            self.renderer.invalidate();
        }
        let size = (self.target.width(), self.target.height());
        if self.renderer.update(&self.device, &self.queue, list, assets, size, 1.5, Color::hex(0x1b1918)) {
            self.renderer.present(&self.device, &self.queue, &self.target);
        }
        self.device.poll(wgpu::PollType::wait_indefinitely()).expect("poll");
    }
}

fn run(frames: usize, virtual_rows: bool, mut gpu: Option<&mut Gpu>) {
    let mut tabs: Vec<String> = vec!["rows".into()];
    tabs.extend((1..24).map(|i| format!("file_{i:02}.rs")));
    let mut dock = DockState::new(tabs);
    let right = dock.split(dock.root_id(), Side::Right, 0.35, (0..10).map(|i| format!("panel {i}")).collect()).unwrap();
    dock.split(right, Side::Bottom, 0.4, (0..6).map(|i| format!("log {i}")).collect());
    dock.add_floating(vec!["console".into(), "notes".into()], Rect::from_xywh(300.0, 500.0, 420.0, 260.0));
    let mut s = State { dock, toggles: vec![false; ROWS], chips: vec![true; ROWS], text: "hello".into(), seg: 0, virtual_rows };

    let mut ctx = Context::new();
    let mut assets = Assets::new();
    let size = vec2(1600.0, 1000.0);
    let mut times = Vec::with_capacity(frames);
    let mut allocs = 0;
    let mut commands = 0;
    let warmup = 120;
    for f in 0..warmup + frames {
        // The pointer sweeps across the frame: hover moves from widget to widget.
        let t = f as f32 / 90.0;
        let p = vec2(800.0 + 700.0 * (t * 1.3).sin(), 500.0 + 450.0 * (t * 0.7).cos());
        let mut events = ctx.recycle_events();
        events.push(Event::PointerMoved(p));
        let input = FrameInput { screen_size: size, scale_factor: 1.5, time: f as f64 / 60.0, dt: 1.0 / 60.0, events, ..FrameInput::default() };
        let a0 = ALLOCS.load(Ordering::Relaxed);
        let t0 = Instant::now();
        let out = ctx.run(input, &mut assets.fonts, |ui| frame(ui, &mut s));
        if let Some(g) = gpu.as_deref_mut() {
            g.draw(&out.draw_list, &mut assets);
        }
        let dt = t0.elapsed();
        let a1 = ALLOCS.load(Ordering::Relaxed);
        commands = out.draw_list.commands.len();
        ctx.recycle(out.draw_list);
        if f >= warmup {
            times.push(dt);
            allocs += a1 - a0;
        }
    }
    times.sort();
    let at = |q: f64| times[((times.len() - 1) as f64 * q).round() as usize];
    let us = |d: Duration| d.as_secs_f64() * 1e6;
    let how = if virtual_rows { "scroll_area_rows (rows in view)" } else { "scroll_area (every row)" };
    let what = match gpu {
        None => "build frame",
        Some(g) if g.full => "build + repaint everything + wait for GPU",
        Some(_) => "build + paint what changed + wait for GPU",
    };
    println!("{ROWS} rows in {how}: {frames} frames, {commands} draw commands each");
    println!("  {what}: median {:.1} µs, p95 {:.1} µs, max {:.1} µs", us(at(0.5)), us(at(0.95)), us(at(1.0)));
    println!("  heap allocations per frame: {:.2}", allocs as f64 / frames as f64);
}

fn main() {
    let mut frames = 600;
    let mut gpu = false;
    let mut args = std::env::args().skip(1);
    while let Some(a) = args.next() {
        match a.as_str() {
            "--frames" => frames = args.next().and_then(|n| n.parse().ok()).expect("--frames N"),
            "--gpu" => gpu = true,
            other => panic!("unknown argument {other:?} (expected --frames N, --gpu)"),
        }
    }
    if !gpu {
        run(frames, false, None);
        run(frames, true, None);
        return;
    }
    for full in [false, true] {
        let mut g = Gpu::new((2400, 1500), full);
        run(frames, false, Some(&mut g));
        run(frames, true, Some(&mut g));
    }
}
