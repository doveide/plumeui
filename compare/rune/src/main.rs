//! Rune port of plume's `examples/ui_bench.rs`: the same dense frame, timed on the CPU with no GPU
//! unless `--gpu`.
//!
//! The frame: a dock-like layout of 4 tab groups (24 + 10 + 6 tabs side by side and split, plus
//! a floating group of 2 tabs), the first group's active tab a list of 1500 rows (a label, a
//! button, a switch, a toggleable badge chip and a muted label each), a floating "Inspector" panel
//! of 24 label + switch rows, and the pointer sweeping over all of it (hover changes every
//! frame). Rune has no dock widget: groups are kit `TabStrip`s in a row/column split, floating
//! panels are absolutely placed cards (no drag/resize behaviour is built).
//!
//! Rune is retained and reactive: a frame re-runs the view only when state changed. Each list
//! variant (`scroll`: every row built; `virtual`: `El::virtual_rows`, rows in view built) runs
//! four ways:
//! - `hover`: pointer moves only, as plume's bench drives it. Rune doesn't run the view; it hit
//!   tests, steps hover motion and paints.
//! - `commit`: also `Runtime::update` every frame with a state change, so every frame runs the
//!   view, flatten, text, Taffy layout, apply and paint: what plume does every frame.
//! - `memo`: `commit` with each row in `rune::memo` keyed on its own data, Rune's idiom for long
//!   lists: the view still runs, unchanged rows reuse their last subtree.
//! - `rows`: `commit` plus every row's muted label text changing, so all rows reshape.
//!
//! `cargo run --release -- [--frames N] [--gpu] [--only scroll|virtual] [--case hover|commit|memo|rows]`
use std::alloc::{GlobalAlloc, Layout, System};
use std::borrow::Cow;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, Instant};

use rune::render::{Gpu, OFFSCREEN_FORMAT, Offscreen, Renderer};
use rune::{Cx, El, Env, GrowthSpec, Runtime, ScrollSpec, TextEdit, TextStyle, col, el, memo, row, text};
use rune_kit::shell::{TabItem, TabOrientation, TabStrip};
use rune_kit::{Badge, BadgeVariant, Button, ControlSize, Kit, SegmentedControl, Switch, TextInput};

/// Counts every allocation on every thread, as plume's bench does.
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
const ROW_H: f32 = 28.0;
const ROW_GAP: f32 = 4.0;

#[derive(Clone, Copy, PartialEq)]
enum Case { Hover, Commit, Memo, Rows }

struct Group {
    key: &'static str,
    tabs: Vec<String>,
    active: usize,
}

struct State {
    kit: Kit,
    groups: Vec<Group>,
    toggles: Vec<bool>,
    chips: Vec<bool>,
    row_keys: Vec<String>,
    /// Each row's muted label; `Case::Rows` rewrites all of them every frame.
    muted: Vec<String>,
    text: TextEdit,
    seg: usize,
    tick: u64,
    virtual_rows: bool,
    /// Rows wrapped in `memo`, rebuilt only when their own data changes (`Case::Memo`).
    memo_rows: bool,
}

fn row_el(s: &State, i: usize) -> El {
    if !s.memo_rows { return row_body(s, i); }
    memo(s.row_keys[i].as_str(), (s.toggles[i], s.chips[i], s.muted[i].as_str()), || row_body(s, i))
}

fn row_body(s: &State, i: usize) -> El {
    let k = &s.kit;
    row().w_full().h(ROW_H).gap(8.0).center_y()
        .child(text("src/ui/widgets/dock/view.rs").font(k.ty.ui).color(k.c.text_base))
        .child(Button::new("Open").control_size(ControlSize::Regular).on_press(move |s: &mut State| s.seg = i % 3).build(k))
        .child(Switch::new(s.toggles[i]).label("Enabled").hide_label().on_toggle(move |s: &mut State| s.toggles[i] ^= true).build(k))
        .child(Badge::new("staged").variant(if s.chips[i] { BadgeVariant::Accent } else { BadgeVariant::Subtle }).build(k)
            .role("checkbox").label("staged").checked(s.chips[i]).on_press(move |s: &mut State| s.chips[i] ^= true))
        .child(text(s.muted[i].as_str()).font(k.ty.ui).color(k.c.text_muted))
}

fn rows(s: &State) -> El {
    let list = col().key("rows").w_full().px(8.0).py(6.0).gap(ROW_GAP);
    let list = if s.virtual_rows {
        list.growth(GrowthSpec::default())
            .virtual_rows(ROWS, ROW_H + ROW_GAP, |s: &State, i| Cow::Borrowed(s.row_keys[i].as_str()), row_el)
    } else {
        list.children((0..ROWS).map(|i| row_el(s, i).key(s.row_keys[i].as_str())))
    };
    col().key("rows-scroll").w_full().grow(1.0).min_h(0.0).scroll(ScrollSpec { stick_bottom: false }).child(list)
}

fn other_tab(s: &State, title: &str) -> El {
    let k = &s.kit;
    col().w_full().grow(1.0).min_h(0.0).padding(12.0).gap(8.0)
        .child(text(title).font(TextStyle::new(20.0, 600.0)).color(k.c.text_base))
        .child(SegmentedControl::new(&["Alpha", "Beta", "Gamma"], Some(s.seg)).on_pick(|s: &mut State, i, _| s.seg = i).build(k))
        .child(TextInput::new(&s.text).on_edit(|s: &mut State| &mut s.text).build(k))
}

fn group(s: &State, g: usize) -> El {
    let k = &s.kit;
    let grp = &s.groups[g];
    let strip = TabStrip::new(grp.key, TabOrientation::Horizontal)
        .tabs(grp.tabs.iter().map(|t| TabItem::new(t.as_str(), t.as_str()).closable(true)))
        .active(Some(grp.tabs[grp.active].as_str()))
        .on_select(move |s: &mut State, id: &str, _| {
            let grp = &mut s.groups[g];
            if let Some(i) = grp.tabs.iter().position(|t| t == id) { grp.active = i; }
        })
        .build(k);
    let active = grp.tabs[grp.active].as_str();
    let body = if active == "rows" { rows(s) } else { other_tab(s, active) };
    // The strip grows along its parent's main axis: hold it in a fixed-height bar.
    let bar = row().key("bar").w_full().h(34.0).px(4.0).center_y().child(strip);
    col().key(grp.key).min_h(0.0).min_w(0.0).fill(k.c.bg_base).border(1.0, k.c.border_muted).child(bar).child(body)
}

fn view(s: &State, _: &mut Cx<State>) -> El {
    let k = &s.kit;
    let dock = row().w_full().h_full()
        .child(group(s, 0).w_frac(0.65).h_full())
        .child(col().grow(1.0).h_full().min_w(0.0).child(group(s, 1).h_frac(0.6)).child(group(s, 2).grow(1.0)));
    let floating = group(s, 3).absolute(300.0, 500.0).size(420.0, 260.0).radius(8.0);
    let props = (0..24).fold(col().key("props").w_full().gap(4.0), |c, i| {
        c.child(row().key(s.row_keys[i].as_str()).w_full().gap(8.0).center_y()
            .child(text("property").font(k.ty.ui).color(k.c.text_base).grow(1.0))
            .child(Switch::new(s.toggles[i]).label("property").hide_label().on_toggle(move |s: &mut State| s.toggles[i] ^= true).build(k)))
    });
    let inspector = col().key("inspector").absolute(900.0, 120.0).size(320.0, 420.0).radius(8.0).fill(k.c.layer_01)
        .border(1.0, k.c.border_base).padding(8.0).gap(4.0)
        .child(text("Inspector").font(k.ty.ui_medium).color(k.c.text_base))
        .child(col().key("props-scroll").w_full().grow(1.0).min_h(0.0).scroll(ScrollSpec { stick_bottom: false }).child(props));
    el().w_full().h_full().fill(k.c.bg_deep).child(dock).child(floating).child(inspector)
}

fn state(virtual_rows: bool) -> State {
    let mut tabs0: Vec<String> = vec!["rows".into()];
    tabs0.extend((1..24).map(|i| format!("file_{i:02}.rs")));
    let groups = vec![
        Group { key: "g0", tabs: tabs0, active: 0 },
        Group { key: "g1", tabs: (0..10).map(|i| format!("panel {i}")).collect(), active: 0 },
        Group { key: "g2", tabs: (0..6).map(|i| format!("log {i}")).collect(), active: 0 },
        Group { key: "g3", tabs: vec!["console".into(), "notes".into()], active: 0 },
    ];
    State {
        kit: Kit::neutral(true),
        groups,
        toggles: vec![false; ROWS],
        chips: vec![true; ROWS],
        row_keys: (0..ROWS).map(|i| format!("r{i}")).collect(),
        muted: vec!["+12 −3".into(); ROWS],
        text: TextEdit::new("hello"),
        seg: 0,
        tick: 0,
        virtual_rows,
        memo_rows: false,
    }
}

struct Draw { gpu: Gpu, renderer: Renderer, out: Offscreen }

impl Draw {
    fn new() -> Draw {
        let gpu = Gpu::headless();
        let renderer = Renderer::new(&gpu.device, OFFSCREEN_FORMAT);
        let out = Offscreen::new(&gpu.device, (SIZE.0 * SCALE) as u32, (SIZE.1 * SCALE) as u32);
        Draw { gpu, renderer, out }
    }
    /// Uploads, encodes and submits the frame, then waits for the GPU to finish it.
    fn draw(&mut self, rt: &mut Runtime<State>) {
        self.renderer.upload_images(&self.gpu.device, &self.gpu.queue, &mut rt.images);
        self.renderer.prepare(&self.gpu.device, &self.gpu.queue, &mut rt.text.atlas, &rt.instances, (self.out.width, self.out.height));
        let mut encoder = self.gpu.device.create_command_encoder(&Default::default());
        self.renderer.draw(&mut encoder, &self.out.view, rt.clear_color());
        self.renderer.submit(&self.gpu.queue, encoder);
        self.gpu.device.poll(wgpu::PollType::wait_indefinitely()).ok();
    }
}

/// Renders the scroll-list frame (pointer over the first rows) to a PNG, to check what the bench builds.
fn snap(path: &str) {
    let mut d = Draw::new();
    let mut rt = Runtime::new(state(false), view, SIZE, Env::new(true, SCALE));
    rt.pointer_move(200.0, 120.0);
    for _ in 0..60 { rt.frame(1.0 / 60.0); }
    d.renderer.render_runtime_to_offscreen(&d.gpu.device, &d.gpu.queue, &d.out, &mut rt);
    let rgba = d.out.read(&d.gpu.device);
    rune::render::write_png(std::path::Path::new(path), d.out.width, d.out.height, &rgba).expect("write png");
    println!("wrote {path} ({}x{}, {} instances)", d.out.width, d.out.height, rt.instances.len());
}

fn run(frames: usize, virtual_rows: bool, case: Case, mut gpu: Option<&mut Draw>) {
    let mut st = state(virtual_rows);
    st.memo_rows = case == Case::Memo;
    let mut rt = Runtime::new(st, view, SIZE, Env::new(true, SCALE));
    rt.frame(0.0);
    let mut times = Vec::with_capacity(frames);
    let mut allocs = 0;
    let warmup = 120;
    let commits0 = rt.stats.commits;
    #[cfg(feature = "phases")]
    let mut phases = [0.0f64; 2 * rune::PHASES];
    for f in 0..warmup + frames {
        // The pointer sweeps across the frame: hover moves from widget to widget.
        let t = f as f32 / 90.0;
        let p = (800.0 + 700.0 * (t * 1.3).sin(), 500.0 + 450.0 * (t * 0.7).cos());
        #[cfg(feature = "phases")]
        rune::take_frame_phases();
        let a0 = ALLOCS.load(Ordering::Relaxed);
        let t0 = Instant::now();
        rt.pointer_move(p.0, p.1);
        match case {
            Case::Hover => {}
            Case::Commit | Case::Memo => rt.update(|s, _| s.tick += 1),
            Case::Rows => rt.update(|s, _| {
                s.tick += 1;
                for (i, m) in s.muted.iter_mut().enumerate() {
                    use std::fmt::Write;
                    m.clear();
                    let _ = write!(m, "+{} −3", (s.tick as usize + i) % 100);
                }
            }),
        }
        rt.frame(1.0 / 60.0);
        if let Some(d) = gpu.as_deref_mut() { d.draw(&mut rt); }
        let dt = t0.elapsed();
        let a1 = ALLOCS.load(Ordering::Relaxed);
        if f >= warmup {
            times.push(dt);
            allocs += a1 - a0;
            #[cfg(feature = "phases")]
            for (sum, v) in phases.iter_mut().zip(rune::take_frame_phases()) { *sum += v; }
        }
    }
    let commits = rt.stats.commits - commits0;
    times.sort();
    let at = |q: f64| times[((times.len() - 1) as f64 * q).round() as usize];
    let us = |d: Duration| d.as_secs_f64() * 1e6;
    let list = if virtual_rows { "virtual_rows (rows in view)" } else { "scroll (every row)" };
    let case = match case {
        Case::Hover => "hover only",
        Case::Commit => "commit every frame",
        Case::Memo => "commit every frame, rows in memo",
        Case::Rows => "every row's text changes",
    };
    let what = if gpu.is_some() { "frame + GPU submit + wait" } else { "frame (CPU)" };
    println!("{ROWS} rows in {list}, {case}: {frames} frames, {} instances, {} layout nodes, {commits} commits ({} warm-up frames)",
        rt.instances.len(), rt.stats.layout_nodes, warmup);
    println!("  {what}: median {:.1} µs, p95 {:.1} µs, max {:.1} µs", us(at(0.5)), us(at(0.95)), us(at(1.0)));
    println!("  heap allocations per frame: {:.2}", allocs as f64 / frames as f64);
    #[cfg(feature = "phases")]
    {
        let n = frames as f64;
        let names = ["view", "commit", "layout", "text", "paint", "apply"];
        let line: Vec<String> = names.iter().enumerate().map(|(i, name)| format!("{name} {:.1}", phases[i] / n * 1000.0)).collect();
        println!("  phases, mean wall µs (commit includes view/layout/apply; layout includes text): {}", line.join(", "));
    }
}

fn main() {
    let mut frames = 600;
    let (mut use_gpu, mut only, mut cases) = (false, None::<String>, None::<String>);
    let mut args = std::env::args().skip(1);
    while let Some(a) = args.next() {
        match a.as_str() {
            "--frames" => frames = args.next().and_then(|n| n.parse().ok()).expect("--frames N"),
            "--gpu" => use_gpu = true,
            "--only" => only = args.next(),
            "--case" => cases = args.next(),
            "--snap" => return snap(&args.next().expect("--snap PATH")),
            other => panic!("unknown argument {other:?} (expected --frames N, --gpu, --only scroll|virtual, --case hover|commit|memo|rows, --snap PATH)"),
        }
    }
    if cfg!(debug_assertions) { eprintln!("debug build: time a --release build"); }
    let mut draw = use_gpu.then(Draw::new);
    for virtual_rows in [false, true] {
        if only.as_deref().is_some_and(|o| o != if virtual_rows { "virtual" } else { "scroll" }) { continue; }
        for (case, name) in [(Case::Hover, "hover"), (Case::Commit, "commit"), (Case::Memo, "memo"), (Case::Rows, "rows")] {
            if cases.as_deref().is_some_and(|c| c != name) { continue; }
            run(frames, virtual_rows, case, draw.as_mut());
        }
    }
}
