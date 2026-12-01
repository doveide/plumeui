//! Headless renderer benchmark.
//!
//! Scenes (first argument, default `ide`):
//! - `ide`: a dense IDE-like frame (thousands of rects, text runs and icons, wires, shadows,
//!   gradients, a long culled list, an acrylic panel and a few effect layers), 1920x1080 at
//!   scale 1.5, scrolling every frame: nearly the whole frame changes each time.
//! - `app`: a showcase-like UI built with `plumeui::ui` (top bar with a pulsing logo glow, a dock
//!   area with tabs and widgets, two floating frosted-glass windows), 1600x1000 at scale 2
//!   (3200x2000 px). Only the logo glow animates, like the idle showcase.
//! - `fill`: 8 overlapping full-screen opaque rects at 3200x2000, an overdraw test (occlusion
//!   culling should paint only the top one).
//!
//! Options: `--full` repaints the whole frame every frame (`Renderer::invalidate`), to measure
//! full-redraw cost; `--no-occlusion` turns occlusion culling off; `--frames N` sets the
//! measured frame count.
//!
//! The adapter follows the app shell: the low-power GPU unless `PLUME_GPU=high`; the backend
//! can be forced with `WGPU_BACKEND` (e.g. `vulkan`, `dx12`).
//!
//! Reports per frame: CPU time of building the draw list (the UI's side), the renderer's
//! build and whole CPU time (update + present), GPU time per pass kind (timestamp queries,
//! when the adapter supports them), the repainted share of the frame, how many frames were
//! painted straight into the target (runs of frames that change everywhere), and heap
//! allocations.
//!
//! Run with `cargo run --release --example bench -- app` (dev builds are much slower).

use std::alloc::{GlobalAlloc, Layout, System};
use std::fmt::Write as _;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, Instant};

use plumeui::input::FrameInput;
use plumeui::paint::{BackdropBlur, DropShadow, Effect, Glow, Stops};
use plumeui::render::Renderer;
use plumeui::text::FontId;
use plumeui::ui::{Align, Context, DockState, DockTab, Ui, Window};
use plumeui::{vec2, Assets, Color, Corners, DrawList, Fill, IconId, Rect, StrokeStyle};

/// Counts every heap allocation of the process.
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

fn allocs() -> u64 {
    ALLOCS.load(Ordering::Relaxed)
}

const FORMAT: wgpu::TextureFormat = wgpu::TextureFormat::Bgra8UnormSrgb;
const WARMUP: usize = 30;

const BG: Color = Color::hex(0x1b1918);
const PANEL: Color = Color::hex(0x201e1c);
const CELL: Color = Color::hex(0x2a2725);
const BORDER: Color = Color::hex(0x3a3633);
const TEXT: Color = Color::hex(0xe8e4df);
const MUTED: Color = Color::hex(0x8f8a84);
const ACCENT: Color = Color::hex(0xe07a5f);
const BLUE: Color = Color::hex(0x7fa7e0);
const PURPLE: Color = Color::hex(0xa58be0);

#[derive(Clone, Copy, PartialEq)]
enum SceneKind {
    Ide,
    App,
    Fill,
}

/// Builds one frame's draw list into `list`.
struct Scene {
    kind: SceneKind,
    logical: (f32, f32),
    scale: f32,
    icons: Vec<IconId>,
    label: String,
    app: Option<AppScene>,
}

fn main() {
    let mut kind = SceneKind::Ide;
    let mut full = false;
    let mut occlusion = true;
    let mut frames = 300;
    let mut args = std::env::args().skip(1);
    while let Some(a) = args.next() {
        match a.as_str() {
            "ide" => kind = SceneKind::Ide,
            "app" => kind = SceneKind::App,
            "fill" => kind = SceneKind::Fill,
            "--full" => full = true,
            "--no-occlusion" => occlusion = false,
            "--frames" => frames = args.next().and_then(|n| n.parse().ok()).expect("--frames N"),
            other => panic!("unknown argument {other:?} (expected ide | app | fill | --full | --no-occlusion | --frames N)"),
        }
    }

    let (device, queue, timestamps) = pollster::block_on(create_device());
    let mut renderer = Renderer::new(&device, &queue, FORMAT);
    renderer.set_occlusion_culling(occlusion);
    let gpu_timing = timestamps && renderer.set_gpu_timing(&device, &queue, true);
    let mut assets = Assets::new();
    let names = ["file", "folder", "code", "terminal", "git-branch", "settings", "search", "bug", "star", "cpu", "database", "zap"];
    let icons: Vec<IconId> = names.iter().map(|n| assets.icons.get(n).expect("bundled icon")).collect();
    let mut scene = match kind {
        SceneKind::Ide => Scene { kind, logical: (1920.0, 1080.0), scale: 1.5, icons, label: String::new(), app: None },
        SceneKind::Fill => Scene { kind, logical: (1600.0, 1000.0), scale: 2.0, icons, label: String::new(), app: None },
        SceneKind::App => {
            Scene { kind, logical: (1600.0, 1000.0), scale: 2.0, app: Some(AppScene::new(&icons)), icons, label: String::new() }
        }
    };
    let scale = scene.scale;

    let (w, h) = ((scene.logical.0 * scale) as u32, (scene.logical.1 * scale) as u32);
    let target = device.create_texture(&wgpu::TextureDescriptor {
        label: Some("bench target"),
        size: wgpu::Extent3d { width: w, height: h, depth_or_array_layers: 1 },
        mip_level_count: 1,
        sample_count: 1,
        dimension: wgpu::TextureDimension::D2,
        format: FORMAT,
        // As the app shell configures its surface: COPY_SRC lets frames that change
        // everywhere be painted straight in, backdrop blurs and all.
        usage: Renderer::TARGET_USAGE | wgpu::TextureUsages::COPY_SRC,
        view_formats: &[],
    });

    let mut list = DrawList::new();
    let mut ui = Vec::with_capacity(frames);
    let mut build = Vec::with_capacity(frames);
    let mut cpu = Vec::with_capacity(frames);
    let mut gpu = Vec::with_capacity(frames);
    let mut gpu_main = Vec::with_capacity(frames);
    let mut gpu_backdrop = Vec::with_capacity(frames);
    let mut gpu_layers = Vec::with_capacity(frames);
    let mut gpu_other = Vec::with_capacity(frames);
    let mut gpu_present = Vec::with_capacity(frames);
    let mut wall = Vec::with_capacity(frames);
    let mut list_allocs = 0;
    let mut render_allocs = 0;
    let mut unchanged = 0;
    let mut direct = 0;
    let mut repainted = 0u64;
    let mut instances = 0u64;
    for frame in 0..WARMUP + frames {
        let t0 = Instant::now();
        let a0 = allocs();
        scene.build(&mut list, &mut assets, frame);
        let a1 = allocs();
        let t1 = Instant::now();
        if full {
            renderer.invalidate();
        }
        // As the app shell does: paint the damage, and present only when something changed.
        let changed = renderer.update(&device, &queue, &list, &mut assets, (w, h), scale, BG);
        if changed {
            renderer.present(&device, &queue, &target);
        }
        let t2 = Instant::now();
        let a2 = allocs();
        device.poll(wgpu::PollType::wait_indefinitely()).expect("poll");
        let t3 = Instant::now();
        if frame >= WARMUP {
            let stats = renderer.stats();
            ui.push(t1 - t0);
            build.push(stats.build_time);
            cpu.push(t2 - t1);
            if !changed {
                unchanged += 1;
            }
            direct += stats.direct as u32;
            repainted += stats.repainted;
            instances += stats.instances as u64;
            // Timestamps are read back a frame or two late; they describe a recent painted frame.
            if changed {
                if let Some(p) = stats.gpu_passes {
                    gpu.push(p.total);
                    gpu_main.push(p.main);
                    gpu_backdrop.push(p.backdrop);
                    gpu_layers.push(p.layers);
                    gpu_other.push(p.other());
                    gpu_present.push(p.present);
                }
            }
            wall.push(t3 - t0);
            list_allocs += a1 - a0;
            render_allocs += a2 - a1;
        }
    }
    let stats = renderer.stats();
    println!(
        "scene {}: {}x{} px (scale {scale}), {} commands, {} glyph/text bytes -> {} instances ({} occluded, {} trimmed), {} draw calls, {} backdrop blurs, {} effect layers{}",
        match kind {
            SceneKind::Ide => "ide",
            SceneKind::App => "app",
            SceneKind::Fill => "fill",
        },
        w,
        h,
        list.commands.len(),
        list.text.len(),
        instances / frames as u64,
        stats.occluded,
        stats.trimmed,
        stats.draw_calls,
        stats.blurs,
        stats.layers,
        if full { ", full repaint every frame" } else { "" }
    );
    println!(
        "{frames} frames after {WARMUP} warm-up frames: {unchanged} unchanged, {direct} painted straight into the target, {:.1}% of the pixels repainted on average",
        100.0 * repainted as f64 / (frames as f64 * w as f64 * h as f64)
    );
    println!("(median / p95 / max)");
    report("ui: build draw list", &mut ui);
    report("renderer: build instances", &mut build);
    report("renderer: update() + present() on CPU", &mut cpu);
    if gpu_timing {
        report("GPU frame (timestamps)", &mut gpu);
        report("  main passes", &mut gpu_main);
        report("  backdrop blurs", &mut gpu_backdrop);
        report("  effect layers", &mut gpu_layers);
        report("  clears, copies, bubbles", &mut gpu_other);
        report("  present copy", &mut gpu_present);
    } else {
        println!("  GPU frame: timestamp queries unsupported on this adapter");
    }
    report("wall: list + render + wait for GPU", &mut wall);
    println!(
        "heap allocations per frame: draw list {:.1}, update() + present() {:.1} (includes wgpu's own per-submit bookkeeping)",
        list_allocs as f64 / frames as f64,
        render_allocs as f64 / frames as f64
    );

    // Idle: an unchanged frame costs the damage check only, no GPU work. The frame before is
    // shown as the shell shows it (presented when it changed).
    scene.build(&mut list, &mut assets, 0);
    if renderer.update(&device, &queue, &list, &mut assets, (w, h), scale, BG) {
        renderer.present(&device, &queue, &target);
    }
    let t = Instant::now();
    let mut idle_unchanged = 0;
    let a0 = allocs();
    for _ in 0..100 {
        idle_unchanged += !renderer.update(&device, &queue, &list, &mut assets, (w, h), scale, BG) as u32;
    }
    println!(
        "idle: {idle_unchanged}/100 identical frames skipped, {:?} and {:.1} allocations per update()",
        t.elapsed() / 100,
        (allocs() - a0) as f64 / 100.0
    );
    device.poll(wgpu::PollType::wait_indefinitely()).expect("poll");
}

fn report(name: &str, samples: &mut [Duration]) {
    if samples.is_empty() {
        println!("  {name}: no samples");
        return;
    }
    samples.sort();
    let at = |q: f64| samples[((samples.len() - 1) as f64 * q).round() as usize];
    let ms = |d: Duration| d.as_secs_f64() * 1000.0;
    println!("  {name:<40} {:7.3} ms {:7.3} ms {:7.3} ms", ms(at(0.5)), ms(at(0.95)), ms(at(1.0)));
}

impl Scene {
    fn build(&mut self, list: &mut DrawList, assets: &mut Assets, frame: usize) {
        match self.kind {
            SceneKind::Ide => {
                list.clear();
                build_ide(list, self, frame);
            }
            SceneKind::Fill => {
                // Overdraw: 8 full-screen layers of opaque rects (4 plain, 4 rounded, bordered).
                list.clear();
                let (w, h) = self.logical;
                let shade = (frame % 2) as f32 * 0.01;
                for i in 0..8 {
                    let r = Rect::from_xywh(0.0, 0.0, w, h);
                    let c = Color::rgba(0.1 + 0.02 * i as f32 + shade, 0.1, 0.12, 1.0);
                    if i % 2 == 0 {
                        list.rect(r, 0.0, c);
                    } else {
                        list.rect_bordered(r, 12.0, c, 1.0, BORDER);
                    }
                }
            }
            SceneKind::App => {
                let app = self.app.as_mut().expect("app scene");
                let out = app.run(self.logical, self.scale, assets, frame);
                // Hand the previous list back to the context for reuse (no allocation).
                app.ctx.recycle(std::mem::replace(list, out));
            }
        }
    }
}

// ---------------------------------------------------------------------------
// The `ide` scene: a raw draw list.

/// A dense grid of item cells, a long scrolling list (mostly culled), node wires, an acrylic
/// panel and a few effect layers. `frame` drives the scroll offsets.
fn build_ide(d: &mut DrawList, s: &mut Scene, frame: usize) {
    let (w, h) = s.logical;
    let t = frame as f32;

    // Title bar and side bar.
    d.rect(Rect::from_xywh(0.0, 0.0, w, 36.0), 0.0, PANEL);
    d.rect(Rect::from_xywh(0.0, 36.0, 260.0, h - 36.0), 0.0, PANEL);
    d.rect(Rect::from_xywh(260.0, 36.0, 1.0, h - 36.0), 0.0, BORDER);
    for (i, &icon) in s.icons.iter().enumerate().take(8) {
        d.icon(Rect::from_xywh(12.0 + i as f32 * 28.0, 10.0, 16.0, 16.0), icon, MUTED);
    }

    // A file tree of 5000 rows scrolling by: only ~45 are visible, the rest is culled.
    let list_area = Rect::from_xywh(0.0, 36.0, 260.0, h - 36.0);
    d.push_clip(list_area);
    let scroll = (t * 7.0) % (5000.0 * 22.0 - list_area.height());
    for i in 0..5000 {
        let y = list_area.min.y + i as f32 * 22.0 - scroll;
        let row = Rect::from_xywh(4.0, y, 252.0, 22.0);
        if i % 9 == 3 {
            d.rect(row, 4.0, Color::hex(0x2d2a27));
        }
        let depth = (i % 4) as f32 * 12.0;
        d.icon(Rect::from_xywh(12.0 + depth, y + 3.0, 16.0, 16.0), s.icons[i % 2], if i % 2 == 0 { BLUE } else { MUTED });
        s.label.clear();
        let _ = write!(s.label, "src/module_{i}/file_{}.rs", i * 7 % 13);
        d.text(vec2(34.0 + depth, y + 3.0), &s.label, FontId::UI, 13.0, TEXT);
    }
    d.pop_clip();

    // The grid: 36 x 44 = 1584 cells, each a bordered rounded rect, an icon and a label.
    let grid = Rect::from_xywh(272.0, 48.0, w - 284.0, h - 60.0);
    d.push_clip(grid);
    let shift = (t * 0.5) % 24.0;
    let (cols, rows) = (36, 44);
    let cw = grid.width() / cols as f32;
    for row in 0..rows {
        for col in 0..cols {
            let i = row * cols + col;
            let r = Rect::from_xywh(grid.min.x + col as f32 * cw, grid.min.y + row as f32 * 23.0 - shift, cw - 3.0, 20.0);
            d.rect_bordered(r, 4.0, CELL, 1.0, BORDER);
            d.icon(Rect::from_xywh(r.min.x + 3.0, r.min.y + 3.0, 14.0, 14.0), s.icons[i % s.icons.len()], if i % 5 == 0 { ACCENT } else { TEXT });
            s.label.clear();
            let _ = write!(s.label, "#{i}");
            d.text(vec2(r.min.x + 20.0, r.min.y + 3.0), &s.label, FontId::MONO, 11.0, MUTED);
        }
    }
    d.pop_clip();

    // Floating nodes with shadows, gradient headers and wires between them.
    for n in 0..12 {
        let x = 340.0 + (n % 6) as f32 * 260.0;
        let y = 140.0 + (n / 6) as f32 * 360.0 + (t * 0.05 + n as f32).sin() * 20.0;
        let r = Rect::from_xywh(x, y, 200.0, 120.0);
        d.shadow(r, 8.0, Color::BLACK.with_alpha(0.5), 20.0, 0.0, vec2(0.0, 6.0));
        d.rect_bordered(r, 8.0, Color::hex(0x2a2725), 1.0, BORDER);
        let head = Rect::from_xywh(x, y, 200.0, 28.0);
        d.rect(head, Corners::top(8.0), Fill::Linear { from: head.min, to: head.max, stops: Stops::new(&[(0.0, ACCENT), (0.5, PURPLE), (1.0, BLUE)]) });
        d.text(vec2(x + 10.0, y + 6.0), "Node with a gradient", FontId::UI_SEMIBOLD, 13.0, Color::WHITE);
        let field = Rect::from_xywh(x + 10.0, y + 40.0, 180.0, 24.0);
        d.rect(field, 5.0, PANEL);
        d.inner_shadow(field, 5.0, Color::BLACK.with_alpha(0.5), 4.0, 0.0, vec2(0.0, 1.0));
        if n + 1 < 12 {
            let a = vec2(x + 200.0, y + 60.0);
            let b = vec2(340.0 + ((n + 1) % 6) as f32 * 260.0, 140.0 + ((n + 1) / 6) as f32 * 360.0 + 60.0);
            d.cubic(a, a + vec2(60.0, 0.0), b - vec2(60.0, 0.0), b, StrokeStyle::new(2.0, BLUE).glow(6.0));
        }
    }

    // Acrylic panel over all of it.
    let panel = Rect::from_xywh(w - 520.0, 80.0, 480.0, 360.0);
    d.shadow(panel, 14.0, Color::BLACK.with_alpha(0.5), 24.0, 0.0, vec2(0.0, 8.0));
    d.backdrop(BackdropBlur {
        saturation: 1.4,
        brightness: 0.9,
        noise: 0.03,
        ..BackdropBlur::new(panel, 14.0, 20.0, PANEL.with_alpha(0.5))
    });
    d.text(vec2(panel.min.x + 20.0, panel.min.y + 16.0), "Acrylic inspector", FontId::UI_SEMIBOLD, 16.0, TEXT);

    // Effect layers: a neon title, a drop-shadowed toolbar and a faded group.
    let neon = Rect::from_xywh(w - 500.0, 140.0, 300.0, 40.0);
    d.push_effect(Effect { glow: Some(Glow { color: None, radius: 12.0, intensity: 1.4, over: true }), ..Effect::new(neon) });
    d.text(vec2(neon.min.x + 8.0, neon.min.y + 6.0), "Neon status", FontId::UI_SEMIBOLD, 22.0, Color::hex(0x7ae0ff));
    d.pop_effect();
    let bar = Rect::from_xywh(w - 500.0, 200.0, 440.0, 48.0);
    d.push_effect(Effect {
        shadow: Some(DropShadow { color: Color::BLACK.with_alpha(0.7), radius: 8.0, offset: vec2(0.0, 4.0) }),
        ..Effect::new(bar)
    });
    for (i, &icon) in s.icons.iter().enumerate() {
        d.icon(Rect::from_xywh(bar.min.x + 8.0 + i as f32 * 36.0, bar.min.y + 10.0, 28.0, 28.0), icon, TEXT);
    }
    d.pop_effect();
    let group = Rect::from_xywh(w - 500.0, 270.0, 440.0, 150.0);
    d.push_effect(Effect { opacity: 0.6, ..Effect::new(group) });
    for i in 0..6 {
        let r = Rect::from_xywh(group.min.x + i as f32 * 60.0, group.min.y + 20.0, 90.0, 90.0);
        d.rect(r, 45.0, if i % 2 == 0 { ACCENT } else { PURPLE });
    }
    d.pop_effect();
}

// ---------------------------------------------------------------------------
// The `app` scene: a showcase-like UI built with `plumeui::ui`.

#[derive(Clone, Copy, Hash, PartialEq)]
enum Tab {
    Widgets,
    Inspector,
    Console,
    Files,
}

impl DockTab for Tab {
    fn title(&self) -> &str {
        match self {
            Tab::Widgets => "Widgets",
            Tab::Inspector => "Inspector",
            Tab::Console => "Console",
            Tab::Files => "Files",
        }
    }
}

struct AppScene {
    ctx: Context,
    dock: DockState<Tab>,
    icons: Vec<IconId>,
    seg: usize,
    on: bool,
    chips: [bool; 3],
    combo: usize,
    text: String,
    number: f64,
}

impl AppScene {
    fn new(icons: &[IconId]) -> AppScene {
        let mut dock = DockState::new(vec![Tab::Widgets, Tab::Files, Tab::Inspector]);
        dock.add_floating(vec![Tab::Console], Rect::from_xywh(980.0, 560.0, 480.0, 300.0));
        AppScene {
            ctx: Context::new(),
            dock,
            icons: icons.to_vec(),
            seg: 1,
            on: true,
            chips: [true, false, true],
            combo: 0,
            text: "Some editable text".to_string(),
            number: 42.0,
        }
    }

    fn run(&mut self, logical: (f32, f32), scale: f32, assets: &mut Assets, frame: usize) -> DrawList {
        let input = FrameInput {
            screen_size: vec2(logical.0, logical.1),
            scale_factor: scale,
            time: frame as f64 / 60.0,
            dt: 1.0 / 60.0,
            modifiers: Default::default(),
            events: self.ctx.recycle_events(),
            window: Default::default(),
        };
        let mut ctx = std::mem::take(&mut self.ctx);
        let out = ctx.run(input, &mut assets.fonts, |ui| self.ui(ui, frame));
        self.ctx = ctx;
        out.draw_list
    }

    fn ui(&mut self, ui: &mut Ui, frame: usize) {
        let screen = ui.screen_rect();
        let st = ui.style().clone();
        ui.painter().rect(screen, 0.0, st.bg);
        let (bar, rest) = screen.split_top(46.0);
        ui.painter().rect(bar, 0.0, st.panel);
        ui.painter().rect(Rect::from_xywh(bar.min.x, bar.max.y - 1.0, bar.width(), 1.0), 0.0, st.border);

        // The pulsing logo: an effect layer with a glow, the only thing that animates.
        let pulse = 0.5 + 0.5 * (frame as f32 * 0.1).sin();
        let logo = Rect::from_xywh(bar.min.x + 14.0, bar.min.y, 150.0, bar.height());
        ui.painter().push_effect(Effect {
            glow: Some(Glow { color: Some(ACCENT), radius: 8.0 + 6.0 * pulse, intensity: 0.8 + 0.8 * pulse, over: false }),
            ..Effect::new(logo)
        });
        ui.paint_icon(vec2(logo.min.x + 10.0, logo.center().y), 18.0, self.icons[11], ACCENT);
        ui.paint_text(Rect::from_min_max(logo.min + vec2(28.0, 0.0), logo.max), Align::Left, "plume bench", FontId::UI_SEMIBOLD, 15.0, st.text);
        ui.painter().pop_effect();

        let row = Rect::from_min_max(vec2(logo.max.x + 12.0, bar.min.y + 7.0), vec2(bar.max.x - 12.0, bar.max.y - 7.0));
        let icons = self.icons.clone();
        ui.child(row, |ui| {
            ui.horizontal(|ui| {
                for &icon in &icons[..6] {
                    ui.toolbar_button_icon(icon, "");
                }
                ui.chip_icon(&mut self.chips[0], icons[11], "Live");
            });
        });

        let (seg, on, chips, combo, text, number) =
            (&mut self.seg, &mut self.on, &mut self.chips, &mut self.combo, &mut self.text, &mut self.number);
        ui.dock_area(&mut self.dock, rest.expand(-1.0), |ui, tab| match *tab {
            Tab::Widgets => ui.scroll_area("widgets", |ui| {
                ui.heading("Widgets");
                ui.label_muted("A showcase-like pane: buttons, toggles, chips, fields and lists.");
                ui.horizontal(|ui| {
                    ui.button("Button");
                    ui.primary_button_icon(icons[0], "Primary");
                    ui.button_icon(icons[1], "Open");
                });
                ui.segmented(seg, &["Day", "Week", "Month", "Year"]);
                ui.horizontal(|ui| {
                    ui.toggle(on);
                    ui.label(if *on { "Notifications on" } else { "Notifications off" });
                });
                ui.horizontal(|ui| {
                    ui.chip_icon(&mut chips[1], icons[8], "Starred");
                    ui.chip(&mut chips[2], "Plain chip");
                });
                ui.combo(combo, &["Claude Opus", "GPT", "DeepSeek"]);
                ui.text_edit(text);
                ui.collapsing("Properties", true, |ui| {
                    ui.property("Count", |ui| ui.number_field(number));
                    ui.property("Visible", |ui| ui.toggle(on));
                });
                for k in 0..30 {
                    ui.selectable_icon(k == 3, icons[k % icons.len()], "A list row with an icon");
                }
            }),
            Tab::Files => ui.scroll_area("files", |ui| {
                for k in 0..60 {
                    ui.selectable_icon(k == 0, icons[k % 2], "src/module/file.rs");
                }
            }),
            Tab::Inspector => {
                ui.label_strong("Selection");
                ui.property("Count", |ui| ui.number_field(number));
            }
            Tab::Console => {
                for k in 0..14 {
                    ui.label(if k % 3 == 0 { "$ cargo run --release --example bench" } else { "   Compiling plume v0.1.0" });
                }
            }
        });

        // A floating frosted-glass window over the dock (shadow + backdrop blur).
        Window::new("Inspector").default_rect(Rect::from_xywh(420.0, 160.0, 380.0, 320.0)).show(ui, |ui| {
            ui.label_strong("Selection");
            ui.property("Count", |ui| ui.number_field(&mut self.number));
            ui.property("Visible", |ui| ui.toggle(&mut self.on));
            ui.property("Mode", |ui| ui.combo(&mut self.combo, &["Claude Opus", "GPT", "DeepSeek"]));
        });
    }
}

async fn create_device() -> (wgpu::Device, wgpu::Queue, bool) {
    // Like the app shell: shaders compiled while the GPU is picked, DX12 on Windows unless
    // WGPU_BACKEND says otherwise, and no GPU checks of indirect draws (plume draws nothing
    // indirectly).
    plumeui::render::prepare_shaders();
    let mut desc = wgpu::InstanceDescriptor::new_without_display_handle();
    if cfg!(windows) {
        desc.backends = wgpu::Backends::DX12;
    }
    desc.flags.remove(wgpu::InstanceFlags::VALIDATION_INDIRECT_CALL);
    let instance = wgpu::Instance::new(desc.with_env());
    // Like the app shell: the integrated / low-power GPU unless PLUME_GPU=high.
    let power_preference = match std::env::var("PLUME_GPU").as_deref() {
        Ok("high") => wgpu::PowerPreference::HighPerformance,
        _ => wgpu::PowerPreference::LowPower,
    };
    let adapter = instance
        .request_adapter(&wgpu::RequestAdapterOptions { power_preference, ..Default::default() })
        .await
        .expect("no GPU adapter");
    let timestamps = adapter.features().contains(wgpu::Features::TIMESTAMP_QUERY);
    let mut device_desc = Renderer::device_descriptor(&adapter);
    if timestamps {
        device_desc.required_features |= wgpu::Features::TIMESTAMP_QUERY;
    }
    let (device, queue) = adapter.request_device(&device_desc).await.expect("no device");
    println!("adapter: {:?} ({:?})", adapter.get_info().name, adapter.get_info().backend);
    (device, queue, timestamps)
}
