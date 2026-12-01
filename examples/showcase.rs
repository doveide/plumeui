//! A compact gallery of plume: a dock area plus floating dock windows, every
//! widget, a 2,000-row table, Lucide icons, animations (springs, tweens, presence,
//! keyframes) and the renderer's effects (glow, drop shadow, color adjust, acrylic
//! backdrop blur, radial/conic/linear gradients, inner shadow).
//!
//! - Drag tabs along a bar to reorder them, onto any pane (or a floating window) to
//!   re-dock them; drag a floating window by its title to dock the whole window; close
//!   tabs with ×, a middle click or their right-click menu, and bring them back with
//!   "Reopen". Double-click a tab to maximize its group; double-click a window's title
//!   to fold it up.
//! - "Live" runs the looping keyframe animations; switch it off (or show the
//!   Widgets tab) and the app goes fully idle.
//!
//! Run with `cargo run --release --example showcase`.
//! `-- --snapshot <file.png> [width height [tab]]` renders headlessly at 2x instead (at
//! 1280×800 unless a size is given; a `tab` — Widgets, Files, Effects or Motion — is
//! brought to the front and the About window left closed).

use std::f32::consts::TAU;
use std::fmt::Write as _;
use std::sync::OnceLock;
use std::time::Instant;

use plumeui::anim::{Easing, Keyframes, Motion, Pace, Repeat};
use plumeui::app::{run, App, AppConfig};
use plumeui::headless;
use plumeui::paint::{BackdropBlur, ColorAdjust, DropShadow, Effect, Glow, Stops};
use plumeui::text::FontId;
use plumeui::ui::{Align, Column, DockState, DockTab, NumberField, Slider, SortOrder, Table, TableState, TextEdit, Ui, Window};
use plumeui::{vec2, Assets, Color, Fill, IconId, Rect, Transform, Vec2};

const BG: Color = Color::hex(0x1b1918);
const ORANGE: Color = Color::hex(0xe07a5f);
const BLUE: Color = Color::hex(0x7fa7e0);
const PURPLE: Color = Color::hex(0xa58be0);
const GREEN: Color = Color::hex(0x7fb07f);
const YELLOW: Color = Color::hex(0xd4b05c);
/// Initial window size, and the `--snapshot` size unless one is given.
const WINDOW_SIZE: (f32, f32) = (1280.0, 800.0);

// ---------------------------------------------------------------------------
// Icons, looked up once in `App::init`.

struct Icons {
    sparkles: IconId,
    grid: IconId,
    zap: IconId,
    play: IconId,
    sliders: IconId,
    terminal: IconId,
    note: IconId,
    info: IconId,
    plus: IconId,
    undo: IconId,
    search: IconId,
    star: IconId,
    heart: IconId,
    bell: IconId,
    folder: IconId,
    file: IconId,
    settings: IconId,
    cloud: IconId,
    check: IconId,
    palette: IconId,
}

static ICONS: OnceLock<Icons> = OnceLock::new();

fn icons() -> &'static Icons {
    ICONS.get().expect("icons are loaded in App::init")
}

fn load_icons(assets: &Assets) {
    let get = |name: &str| assets.icons.get(name).unwrap_or_else(|| panic!("missing Lucide icon {name:?}"));
    let _ = ICONS.set(Icons {
        sparkles: get("sparkles"),
        grid: get("layout-grid"),
        zap: get("zap"),
        play: get("play"),
        sliders: get("sliders-horizontal"),
        terminal: get("terminal"),
        note: get("file-text"),
        info: get("info"),
        plus: get("plus"),
        undo: get("undo-2"),
        search: get("search"),
        star: get("star"),
        heart: get("heart"),
        bell: get("bell"),
        folder: get("folder"),
        file: get("file"),
        settings: get("settings"),
        cloud: get("cloud"),
        check: get("check"),
        palette: get("palette"),
    });
}

// ---------------------------------------------------------------------------
// Dock tabs

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
enum Tab {
    Widgets,
    Files,
    Effects,
    Motion,
    Inspector,
    Console,
    Note(usize),
}

const NOTE_TITLES: [&str; 8] = ["Note 1", "Note 2", "Note 3", "Note 4", "Note 5", "Note 6", "Note 7", "Note 8"];

impl DockTab for Tab {
    fn title(&self) -> &str {
        match self {
            Tab::Widgets => "Widgets",
            Tab::Files => "Files",
            Tab::Effects => "Effects",
            Tab::Motion => "Motion",
            Tab::Inspector => "Inspector",
            Tab::Console => "Console",
            Tab::Note(n) => NOTE_TITLES[n % NOTE_TITLES.len()],
        }
    }
    fn icon(&self) -> Option<IconId> {
        let i = icons();
        Some(match self {
            Tab::Widgets => i.grid,
            Tab::Files => i.folder,
            Tab::Effects => i.sparkles,
            Tab::Motion => i.play,
            Tab::Inspector => i.sliders,
            Tab::Console => i.terminal,
            Tab::Note(_) => i.note,
        })
    }
    /// Widgets stays; everything else can be closed (and reopened from the top bar).
    fn closable(&self) -> bool {
        *self != Tab::Widgets
    }
}

// ---------------------------------------------------------------------------
// State

struct Widgets {
    seg: usize,
    on: bool,
    chips: [bool; 3],
    combo: usize,
    text: String,
    search: String,
    number: f64,
    opacity: f64,
    selected: usize,
    wrap: bool,
    indent: u8,
    volume: f32,
}

/// One row of the Files table; its texts are made once, not every frame.
struct FileRow {
    id: usize,
    name: String,
    folder: bool,
    size: u64,
    size_text: String,
    kind: &'static str,
    /// Minutes ago.
    modified: u32,
    modified_text: String,
}

struct Files {
    table: TableState,
    rows: Vec<FileRow>,
    opened: String,
}

impl Files {
    fn new() -> Files {
        const STEMS: [&str; 12] = ["main", "lib", "dock", "table", "render", "text", "window", "style", "anim", "input", "paint", "layout"];
        const KINDS: [(&str, &str); 6] =
            [("rs", "Rust source"), ("md", "Markdown"), ("toml", "TOML"), ("png", "PNG image"), ("wgsl", "WGSL shader"), ("json", "JSON")];
        let rows = (0..2000)
            .map(|k| {
                let folder = k % 17 == 0;
                let (ext, kind) = KINDS[(k * 7) % KINDS.len()];
                let size = if folder { 0 } else { (k as u64 * 7919) % 900_000 + 120 };
                let modified = ((k * 104_729) % 60_000) as u32;
                FileRow {
                    id: k,
                    name: if folder { format!("{}_{k}", STEMS[k % 12]) } else { format!("{}_{k}.{ext}", STEMS[(k * 5) % 12]) },
                    folder,
                    size,
                    size_text: if folder { "—".to_string() } else { format_size(size) },
                    kind: if folder { "Folder" } else { kind },
                    modified,
                    modified_text: match modified {
                        m if m < 60 => format!("{m} min ago"),
                        m if m < 60 * 24 => format!("{} h ago", m / 60),
                        m => format!("{} days ago", m / (60 * 24)),
                    },
                }
            })
            .collect();
        Files { table: TableState::new(), rows, opened: String::new() }
    }

    /// Sorts the rows the way the table says, keeping the same file selected (and in view).
    fn sort(&mut self) {
        let Some((column, order)) = self.table.sort() else { return };
        let selected = self.table.selected().map(|i| self.rows[i].id);
        self.rows.sort_by(|a, b| {
            let o = match column {
                0 => a.name.cmp(&b.name),
                1 => a.size.cmp(&b.size),
                2 => a.kind.cmp(b.kind),
                _ => a.modified.cmp(&b.modified),
            };
            if order == SortOrder::Descending { o.reverse() } else { o }
        });
        self.table.set_selected(selected.and_then(|id| self.rows.iter().position(|r| r.id == id)));
        if let Some(row) = self.table.selected() {
            self.table.reveal(row);
        }
    }
}

fn format_size(bytes: u64) -> String {
    match bytes {
        b if b < 1024 => format!("{b} B"),
        b if b < 1024 * 1024 => format!("{:.1} KB", b as f64 / 1024.0),
        b => format!("{:.1} MB", b as f64 / (1024.0 * 1024.0)),
    }
}

struct Anims {
    /// Live looping animations (pulses, shimmer, spinner).
    live: bool,
    moved: bool,
    items: [bool; 4],
    /// 0..1 loop over 1.6 s, eased in and out (pulsing glow).
    pulse: Keyframes<f32>,
    /// 0..1 linear loop (shimmer sweep, spinner phase, hue rotation).
    phase: Keyframes<f32>,
}

struct Showcase {
    dock: DockState<Tab>,
    closed: Vec<Tab>,
    next_note: usize,
    w: Widgets,
    files: Files,
    a: Anims,
    show_about: bool,
    toast_until: f64,
    toast: &'static str,
    fps: Fps,
}

/// Frames actually drawn per second. The app only redraws on input or animation, so after
/// a pause the readout says "idle" (redrawing on demand) instead of showing a stale rate.
#[derive(Default)]
struct Fps {
    window_start: f64,
    last_frame: f64,
    frames: u32,
    ui_time: f32,
    fps: f32,
    ui_ms: f32,
    text: String,
}

impl Fps {
    fn frame(&mut self, now: f64, ui_secs: f32) {
        // A gap means the app was idle: start a fresh measurement window.
        if now - self.last_frame > 0.5 {
            self.window_start = now;
            self.frames = 0;
            self.ui_time = 0.0;
            self.fps = 0.0;
        }
        self.last_frame = now;
        self.frames += 1;
        self.ui_time += ui_secs;
        let elapsed = now - self.window_start;
        if elapsed >= 0.5 {
            self.fps = (self.frames as f64 / elapsed) as f32;
            self.ui_ms = self.ui_time * 1000.0 / self.frames as f32;
            self.window_start = now;
            self.frames = 0;
            self.ui_time = 0.0;
        }
        self.text.clear();
        if self.fps == 0.0 {
            let _ = write!(self.text, "idle  ui {:.2} ms", ui_secs * 1000.0);
        } else {
            let _ = write!(self.text, "{:.0} fps  ui {:.2} ms", self.fps, self.ui_ms);
        }
    }
}

impl Showcase {
    /// The floating dock window starts near the bottom-right corner of a `screen`-sized window.
    fn new(screen: (f32, f32)) -> Showcase {
        let mut dock = DockState::new(vec![Tab::Widgets, Tab::Files, Tab::Effects, Tab::Motion]);
        dock.add_floating(vec![Tab::Inspector, Tab::Console], Rect::from_xywh(screen.0 - 420.0, screen.1 - 420.0, 380.0, 320.0));
        Showcase {
            dock,
            closed: Vec::new(),
            next_note: 0,
            w: Widgets {
                seg: 1,
                on: true,
                chips: [true, false, true],
                combo: 0,
                text: "Hello, plume".to_string(),
                search: String::new(),
                number: 42.0,
                opacity: 0.8,
                selected: 0,
                wrap: true,
                indent: 1,
                volume: 0.6,
            },
            files: Files::new(),
            a: Anims {
                live: true,
                moved: false,
                items: [true; 4],
                pulse: Keyframes {
                    frames: vec![(0.0, 0.0, Easing::Linear), (0.8, 1.0, Easing::InOutCubic), (1.6, 0.0, Easing::InOutCubic)],
                    repeat: Repeat::Loop,
                },
                phase: Keyframes { frames: vec![(0.0, 0.0, Easing::Linear), (2.0, 1.0, Easing::Linear)], repeat: Repeat::Loop },
            },
            show_about: true,
            toast_until: 0.0,
            toast: "",
            fps: Fps::default(),
        }
    }
}

impl App for Showcase {
    fn init(&mut self, assets: &mut Assets) {
        load_icons(assets);
    }

    fn ui(&mut self, ui: &mut Ui) {
        let start = Instant::now();
        let screen = ui.screen_rect();
        let (bar, rest) = screen.split_top(46.0);
        top_bar(ui, self, bar);

        let Showcase { dock, w, files, a, .. } = self;
        let out = ui.dock_area(dock, rest.expand(-1.0), |ui, tab| match *tab {
            Tab::Widgets => widgets_pane(ui, w),
            Tab::Files => files_pane(ui, files),
            Tab::Effects => effects_pane(ui, a),
            Tab::Motion => motion_pane(ui, a),
            Tab::Inspector => inspector_pane(ui, w),
            Tab::Console => console_pane(ui),
            Tab::Note(n) => {
                ui.heading(NOTE_TITLES[n % NOTE_TITLES.len()]);
                ui.label_muted("A floating dock container: drag its title onto any pane or edge.");
            }
        });
        if !out.closed.is_empty() {
            self.closed.extend(out.closed);
            self.toast("Tab closed. \"Reopen\" brings it back.", ui);
        }

        let i = icons();
        let mut open = self.show_about;
        let mut toast = false;
        Window::new("About plume")
            .icon(i.info)
            .open(&mut open)
            .motion(Motion::BOUNCY)
            .default_rect(Rect::from_xywh(screen.max.x - 470.0, 80.0, 410.0, 210.0))
            .show(ui, |ui| {
                ui.label_strong("A GPU UI library for Rust");
                ui.label_muted("Windows pop in with a spring and fade out on close.");
                ui.label_muted("Drag a window near an edge or another window: it snaps.");
                ui.add_space(6.0);
                ui.horizontal(|ui| {
                    if ui.primary_button_icon(i.bell, "Show toast").clicked {
                        toast = true;
                    }
                });
            });
        self.show_about = open;
        if toast {
            self.toast("Presence: slides in, fades out, then costs nothing.", ui);
        }
        toast_overlay(ui, self);

        // FPS readout (top-right). Measures this frame's UI build time; the number for the
        // previous frames is shown, so the readout itself never forces an extra redraw.
        let st = ui.style().clone();
        let r = Rect::from_min_max(vec2(bar.max.x - 260.0, bar.min.y), vec2(bar.max.x - 14.0, bar.max.y));
        ui.paint_text(r, Align::Right, &self.fps.text, FontId::MONO, 12.0, st.text_muted);
        self.fps.frame(ui.input().time, start.elapsed().as_secs_f32());
    }
}

impl Showcase {
    fn toast(&mut self, text: &'static str, ui: &mut Ui) {
        self.toast = text;
        self.toast_until = ui.input().time + 2.5;
        ui.request_repaint();
    }
}

// ---------------------------------------------------------------------------
// Top bar

fn top_bar(ui: &mut Ui, s: &mut Showcase, bar: Rect) {
    let st = ui.style().clone();
    let i = icons();
    ui.painter().rect(bar, 0.0, st.bg);
    ui.painter().rect(Rect::from_xywh(bar.min.x, bar.max.y - 1.0, bar.width(), 1.0), 0.0, st.border);

    // Glowing logo: icon + wordmark rendered into an effect layer with a pulsing glow.
    let pulse = if s.a.live { ui.keyframes("logo_pulse", &s.a.pulse) } else { 0.5 };
    let logo = Rect::from_xywh(bar.min.x + 14.0, bar.min.y, 150.0, bar.height());
    let p = ui.painter();
    p.push_effect(Effect {
        glow: Some(Glow { color: Some(ORANGE), radius: 8.0 + 6.0 * pulse, intensity: 0.8 + 0.8 * pulse, over: false }),
        ..Effect::new(logo)
    });
    ui.paint_icon(vec2(logo.min.x + 10.0, logo.center().y), 18.0, i.sparkles, ORANGE);
    ui.paint_text(Rect::from_min_max(logo.min + vec2(28.0, 0.0), logo.max), Align::Left, "plume showcase", FontId::UI_SEMIBOLD, 15.0, st.text);
    ui.painter().pop_effect();

    let row = Rect::from_min_max(vec2(logo.max.x + 12.0, bar.min.y + 7.0), vec2(bar.max.x - 12.0, bar.max.y - 7.0));
    ui.child(row, |ui| {
        ui.horizontal(|ui| {
            if ui.toolbar_button_icon(i.plus, "New note").clicked {
                let n = s.next_note;
                s.next_note += 1;
                let off = 28.0 * (n % 6) as f32;
                s.dock.add_floating(vec![Tab::Note(n)], Rect::from_xywh(320.0 + off, 140.0 + off, 300.0, 200.0));
            }
            let reopen = ui.toolbar_button_icon(i.undo, "Reopen");
            if reopen.clicked {
                let root = s.dock.root_id();
                for tab in s.closed.drain(..) {
                    s.dock.push_tab(root, tab);
                }
            }
            ui.tooltip(&reopen, "Reopen closed tabs in the main dock area");
            if ui.toolbar_button_icon(i.info, "About").clicked {
                s.show_about = !s.show_about;
            }
            ui.separator();
            ui.chip_icon(&mut s.a.live, i.zap, "Live");
            let mut pace = Pace::ALL.iter().position(|&p| p == ui.style().pace).unwrap_or(1);
            let r = ui.segmented(&mut pace, &["Calm", "Balanced", "Fast"]);
            ui.style_mut().pace = Pace::ALL[pace];
            ui.tooltip(&r, "Style::pace: calm stretches every transition, fast turns them off");
        });
    });
}

// ---------------------------------------------------------------------------
// Widgets

fn widgets_pane(ui: &mut Ui, w: &mut Widgets) {
    let i = icons();
    ui.scroll_area("widgets", |ui| {
        ui.heading("Widgets");
        ui.label_muted("Hover and press feedback, springs and sliding highlights are built in.");
        ui.add_space(4.0);
        ui.horizontal(|ui| {
            ui.button("Button");
            ui.primary_button_icon(i.check, "Primary");
            ui.button_icon(i.folder, "Open");
            let r = ui.toolbar_button_icon(i.settings, "");
            ui.tooltip(&r, "Icon-only toolbar button");
            ui.toolbar_button_icon(i.search, "");
        });
        ui.segmented(&mut w.seg, &["Day", "Week", "Month", "Year"]);
        ui.horizontal(|ui| {
            ui.toggle(&mut w.on);
            ui.label(if w.on { "Notifications on" } else { "Notifications off" });
        });
        ui.horizontal(|ui| {
            ui.chip_icon(&mut w.chips[0], i.star, "Starred");
            ui.chip_icon(&mut w.chips[1], i.heart, "Liked");
            ui.chip(&mut w.chips[2], "Plain chip");
        });
        ui.horizontal(|ui| {
            ui.checkbox(&mut w.wrap, "Word wrap");
            ui.radio_value(&mut w.indent, 0, "Tabs");
            ui.radio_value(&mut w.indent, 1, "Spaces");
        });
        ui.horizontal(|ui| {
            ui.label("Volume");
            Slider::new(&mut w.volume, 0.0..=1.0).width(180.0).show(ui);
        });
        ui.combo(&mut w.combo, &["Claude Opus", "GPT", "DeepSeek", "A very long model name that gets truncated"]);
        let field = TextEdit::new(&mut w.search).hint("Search…").padding_left(30.0).show(ui).rect;
        let muted = ui.style().text_muted;
        ui.paint_icon(vec2(field.min.x + 15.0, field.center().y), 14.0, i.search, muted);
        ui.text_edit(&mut w.text);

        ui.collapsing("Properties", true, |ui| {
            ui.property("Count", |ui| ui.number_field(&mut w.number));
            ui.property("Opacity", |ui| NumberField::new(&mut w.opacity).range(0.0, 1.0).speed(0.01).decimals(2).show(ui));
        });
        ui.collapsing("Files", false, |ui| {
            for (k, name) in ["main.rs", "lib.rs", "Cargo.toml"].iter().enumerate() {
                if ui.selectable_icon(w.selected == k, i.file, name).clicked {
                    w.selected = k;
                }
            }
        });
        ui.separator();
        ui.label_strong("Icons");
        ui.horizontal(|ui| {
            for (icon, color) in [(i.star, YELLOW), (i.heart, ORANGE), (i.bell, BLUE), (i.cloud, PURPLE), (i.check, GREEN), (i.palette, Color::WHITE)] {
                ui.icon_colored(icon, 20.0, color);
            }
        });
    });
}

const FILE_COLUMNS: [Column; 4] = [
    Column::new("Name").width(260.0).min_width(120.0),
    Column::new("Size").width(100.0).align(Align::Right),
    Column::new("Kind").width(130.0),
    Column::new("Modified"),
];

fn files_pane(ui: &mut Ui, f: &mut Files) {
    let i = icons();
    ui.heading("Files");
    if f.opened.is_empty() {
        ui.label_muted("2,000 rows; only the ones in view are built. Click a title to sort, drag an edge to resize.");
    } else {
        ui.label_muted(&f.opened);
    }
    ui.add_space(4.0);
    let rows = &f.rows;
    let muted = ui.style().text_muted;
    let out = Table::new("files", &mut f.table, &FILE_COLUMNS).striped(true).show(ui, rows.len(), |ui, row, column| {
        let r = &rows[row];
        match column {
            0 => {
                ui.icon_colored(if r.folder { i.folder } else { i.file }, 15.0, muted);
                ui.label(&r.name);
            }
            1 => {
                ui.label_muted(&r.size_text);
            }
            2 => {
                ui.label_muted(r.kind);
            }
            _ => {
                ui.label_muted(&r.modified_text);
            }
        }
    });
    if out.sort_changed {
        f.sort();
    }
    if let Some(row) = out.activated {
        f.opened = format!("Opened {} (double click or Enter)", f.rows[row].name);
    }
}

fn inspector_pane(ui: &mut Ui, w: &mut Widgets) {
    ui.label_strong("Selection");
    ui.property("Count", |ui| NumberField::new(&mut w.number).suffix(" px").show(ui));
    ui.property("Opacity", |ui| NumberField::new(&mut w.opacity).range(0.0, 1.0).speed(0.01).decimals(2).show(ui));
    ui.property("Visible", |ui| ui.toggle(&mut w.on));
    ui.property("Mode", |ui| ui.combo(&mut w.combo, &["Claude Opus", "GPT", "DeepSeek"]));
}

fn console_pane(ui: &mut Ui) {
    const LINES: [&str; 12] = [
        "$ cargo run --release --example showcase",
        "   Compiling plume v0.1.0",
        "    Finished `release` profile [optimized]",
        "     Running `target/release/examples/showcase`",
        "[ui] frame 1: 1 812 commands, 0 allocations",
        "[ui] idle: no redraw requested",
        "[dock] tab \"Motion\" moved to floating container",
        "[dock] container docked into main (right)",
        "[anim] 3 values moving",
        "[anim] settled",
        "[render] glyph atlas: 412 glyphs",
        "[render] icon atlas epoch 2",
    ];
    ui.scroll_area("console", |ui| {
        for line in LINES {
            ui.label_mono(line);
        }
    });
}

// ---------------------------------------------------------------------------
// Effects

/// A captioned card; returns its content rect.
fn card(ui: &mut Ui, r: Rect, title: &str) -> Rect {
    let st = ui.style().clone();
    ui.painter().rect_bordered(r, 10.0, st.raised.with_alpha(0.5), 1.0, st.border);
    let (cap, body) = r.split_top(28.0);
    ui.paint_text(Rect::from_min_max(cap.min + vec2(12.0, 2.0), cap.max), Align::Left, title, FontId::UI_SEMIBOLD, st.small_size, st.text_muted);
    body.expand(-12.0)
}

fn effects_pane(ui: &mut Ui, a: &mut Anims) {
    let i = icons();
    let (pulse, phase) = if a.live { (ui.keyframes("fx_pulse", &a.pulse), ui.keyframes("fx_phase", &a.phase)) } else { (0.5, 0.0) };
    let st = ui.style().clone();
    ui.scroll_area("effects", |ui| {
        let cols = 3usize;
        let gap = 12.0;
        let w = ((ui.available_width() - gap * (cols - 1) as f32) / cols as f32).max(160.0);
        let h = 170.0;
        let area = ui.allocate(vec2(ui.available_width(), 3.0 * h + 2.0 * gap));
        let cell = |k: usize| {
            let (col, row) = (k % cols, k / cols);
            Rect::from_xywh(area.min.x + col as f32 * (w + gap), area.min.y + row as f32 * (h + gap), w, h)
        };

        // 1. Radial gradient.
        let r = card(ui, cell(0), "Radial gradient");
        let stops = Stops::new(&[(0.0, Color::hex(0xffd6a0)), (0.45, ORANGE), (1.0, Color::hex(0x2a1420))]);
        ui.painter().rect(r, 10.0, Fill::Radial { center: r.center() - vec2(r.width() * 0.2, r.height() * 0.2), radius: r.width() * 0.8, stops });

        // 2. Conic gradient (rotating while live).
        let r = card(ui, cell(1), "Conic gradient");
        let d = r.height().min(r.width());
        let c = Rect::from_center_size(r.center(), vec2(d, d));
        let stops = Stops::new(&[(0.0, ORANGE), (0.33, PURPLE), (0.66, BLUE), (1.0, ORANGE)]);
        ui.painter().rect(c, d * 0.5, Fill::Conic { center: c.center(), angle: phase * TAU, stops });
        ui.painter().rect(c.expand(-d * 0.18), d * 0.32, st.panel);

        // 3. Inner shadow: an inset well with a raised knob.
        let r = card(ui, cell(2), "Inner shadow");
        let well = Rect::from_center_size(r.center(), vec2(r.width() * 0.8, 44.0));
        let p = ui.painter();
        p.rect(well, 22.0, Color::hex(0x141211));
        p.inner_shadow(well, 22.0, Color::BLACK.with_alpha(0.8), 10.0, 0.0, vec2(0.0, 3.0));
        let knob = Rect::from_center_size(vec2(well.min.x + 22.0 + (well.width() - 44.0) * pulse, well.center().y), vec2(34.0, 34.0));
        p.shadow(knob, 17.0, Color::BLACK.with_alpha(0.5), 8.0, 0.0, vec2(0.0, 2.0));
        p.rect(knob, 17.0, Fill::linear(knob.min, knob.max, Color::hex(0x4a4440), Color::hex(0x2a2725)));

        // 4. Acrylic: colorful blobs behind a blurred, saturated, noisy pane.
        let r = card(ui, cell(3), "Acrylic backdrop");
        let p = ui.painter();
        p.push_clip(r);
        for (k, color) in [ORANGE, BLUE, PURPLE, GREEN].into_iter().enumerate() {
            let t = phase * TAU + k as f32 * 1.7;
            let c = r.center() + vec2(t.cos() * r.width() * 0.3, (t * 1.3).sin() * r.height() * 0.3);
            p.rect(Rect::from_center_size(c, vec2(70.0, 70.0)), 35.0, Fill::radial(c, 35.0, color, color.with_alpha(0.0)));
        }
        let glass = Rect::from_min_max(vec2(r.center().x - r.width() * 0.32, r.min.y + 10.0), vec2(r.center().x + r.width() * 0.32, r.max.y - 10.0));
        p.backdrop(BackdropBlur { saturation: 1.6, brightness: 1.08, noise: 0.04, ..BackdropBlur::new(glass, 12.0, 18.0, Color::WHITE.with_alpha(0.06)) });
        p.rect_bordered(glass, 12.0, Color::TRANSPARENT, 1.0, Color::WHITE.with_alpha(0.12));
        p.pop_clip();
        ui.paint_text(glass, Align::Center, "Frosted", FontId::UI_SEMIBOLD, 15.0, st.text);

        // 5. Glow on text and icons (blur-based bloom via an effect layer).
        let r = card(ui, cell(4), "Glow (text + icon)");
        let p = ui.painter();
        p.rect(r, 8.0, Color::hex(0x100e0d));
        p.push_effect(Effect {
            glow: Some(Glow { color: None, radius: 6.0 + 10.0 * pulse, intensity: 1.0 + pulse, over: true }),
            ..Effect::new(r)
        });
        ui.paint_icon(vec2(r.center().x - 52.0, r.center().y), 26.0, i.zap, YELLOW);
        ui.paint_text(Rect::from_min_max(vec2(r.center().x - 32.0, r.min.y), r.max), Align::Left, "NEON", FontId::UI_SEMIBOLD, 26.0, Color::hex(0xff9a7a));
        ui.painter().pop_effect();

        // 6. Drop shadow of arbitrary content + color adjust (hue rotation).
        let r = card(ui, cell(5), "Drop shadow + hue rotate");
        let p = ui.painter();
        let left = Rect::from_center_size(vec2(r.min.x + r.width() * 0.27, r.center().y), vec2(56.0, 56.0));
        p.push_effect(Effect { shadow: Some(DropShadow { color: Color::BLACK.with_alpha(0.7), radius: 6.0, offset: vec2(0.0, 6.0) }), ..Effect::new(left.expand(4.0)) });
        ui.paint_icon(left.center(), 52.0, i.cloud, BLUE);
        ui.painter().pop_effect();
        let right = Rect::from_center_size(vec2(r.min.x + r.width() * 0.72, r.center().y), vec2(80.0, 56.0));
        let p = ui.painter();
        p.push_effect(Effect { color: ColorAdjust { hue: phase * TAU, saturation: 1.2, ..ColorAdjust::default() }, ..Effect::new(right) });
        p.rect(right, 10.0, Fill::linear(right.min, right.max, ORANGE, YELLOW));
        p.pop_effect();
        ui.paint_icon(right.center(), 26.0, i.palette, Color::WHITE);

        // 7-9. Shimmer skeleton rows across the last row.
        let r = card(ui, Rect::from_min_max(cell(6).min, cell(8).max), "Shimmer (looping keyframes)");
        let base = st.raised;
        let hi = st.raised_hover.lerp(Color::WHITE, 0.08);
        let sweep = r.min.x - r.width() + phase * 3.0 * r.width();
        for (k, frac) in [0.9f32, 0.7, 0.8, 0.45].into_iter().enumerate() {
            let line = Rect::from_xywh(r.min.x + 52.0, r.min.y + 4.0 + k as f32 * 24.0, (r.width() - 52.0) * frac, 14.0);
            let fill = Fill::Linear { from: vec2(sweep, 0.0), to: vec2(sweep + r.width(), 0.0), stops: Stops::new(&[(0.0, base), (0.5, hi), (1.0, base)]) };
            ui.painter().rect(line, 7.0, fill);
        }
        let avatar = Rect::from_xywh(r.min.x, r.min.y + 4.0, 40.0, 40.0);
        let fill = Fill::Linear { from: vec2(sweep, 0.0), to: vec2(sweep + r.width(), 0.0), stops: Stops::new(&[(0.0, base), (0.5, hi), (1.0, base)]) };
        ui.painter().rect(avatar, 20.0, fill);
    });
}

// ---------------------------------------------------------------------------
// Motion

fn motion_pane(ui: &mut Ui, a: &mut Anims) {
    let st = ui.style().clone();
    ui.scroll_area("motion", |ui| {
        ui.heading("Motion");
        ui.label_muted("Every value is keyed by an id; frames are only drawn while something moves.");
        ui.horizontal(|ui| {
            if ui.primary_button("Toggle").clicked {
                a.moved = !a.moved;
            }
            ui.label_muted("Springs keep their velocity when retargeted mid-flight: click twice.");
        });
        // A spinner turns while "Live" is on (it keeps frames coming, so the app can't idle).
        if a.live {
            ui.horizontal(|ui| {
                ui.spinner(16.0);
                ui.label_muted("Indexing the workspace…");
            });
        }

        // Spring vs. tweens with different easings, all racing to the same target.
        let rows: [(&str, Motion); 4] = [
            ("spring (bouncy)", Motion::BOUNCY),
            ("tween OutBack", Motion::tween(0.6, Easing::OutBack)),
            ("tween OutBounce", Motion::tween(0.8, Easing::OutBounce)),
            ("tween OutElastic", Motion::tween(1.0, Easing::OutElastic)),
        ];
        for (k, (name, motion)) in rows.into_iter().enumerate() {
            let r = ui.allocate(vec2(ui.available_width(), 30.0));
            let label = Rect::from_xywh(r.min.x, r.min.y, 130.0, r.height());
            ui.paint_text(label, Align::Left, name, FontId::UI, st.small_size, st.text_muted);
            let track = Rect::from_min_max(vec2(r.min.x + 136.0, r.center().y - 2.0), vec2(r.max.x - 12.0, r.center().y + 2.0));
            ui.painter().rect(track, 2.0, st.border);
            let t = ui.animate(("race", k), if a.moved { 1.0f32 } else { 0.0 }, motion);
            let x = track.min.x + 10.0 + (track.width() - 20.0) * t;
            let ball = Rect::from_center_size(vec2(x, track.center().y), vec2(20.0, 20.0));
            let color = [ORANGE, BLUE, PURPLE, GREEN][k];
            ui.painter().shadow(ball, 10.0, color.with_alpha(0.45), 10.0, 0.0, Vec2::ZERO);
            ui.painter().rect(ball, 10.0, color);
        }

        // Presence: items fade and collapse out instead of popping.
        ui.add_space(6.0);
        ui.label_strong("Presence");
        ui.horizontal(|ui| {
            for (k, name) in ["Alpha", "Beta", "Gamma", "Delta"].iter().enumerate() {
                ui.chip(&mut a.items[k], name);
            }
        });
        for (k, name) in ["Alpha", "Beta", "Gamma", "Delta"].iter().enumerate() {
            let Some(t) = ui.presence(("item", k), a.items[k], st.motion) else { continue };
            let r = ui.allocate(vec2(ui.available_width(), 34.0 * t));
            let row = Rect::from_xywh(r.min.x + 16.0 * (1.0 - t), r.min.y, r.width() - 16.0, 30.0);
            let p = ui.painter();
            p.push_opacity(t);
            p.push_transform(Transform::scale_around(row.center(), 0.97 + 0.03 * t));
            p.rect_bordered(row, 8.0, st.raised, 1.0, st.border);
            p.rect(Rect::from_xywh(row.min.x + 10.0, row.center().y - 4.0, 8.0, 8.0), 4.0, [ORANGE, BLUE, PURPLE, GREEN][k]);
            ui.paint_text(Rect::from_min_max(row.min + vec2(28.0, 0.0), row.max), Align::Left, name, FontId::UI, st.font_size, st.text);
            let p = ui.painter();
            p.pop_transform();
            p.pop_opacity();
        }

        // Keyframes: pulsing dot and a spinner (only while "Live" is on).
        ui.add_space(6.0);
        ui.label_strong("Keyframes");
        let r = ui.allocate(vec2(ui.available_width(), 64.0));
        let (pulse, phase) = if a.live { (ui.keyframes("m_pulse", &a.pulse), ui.keyframes("m_phase", &a.phase)) } else { (0.0, 0.0) };
        let dot = Rect::from_center_size(vec2(r.min.x + 30.0, r.center().y), vec2(14.0, 14.0));
        let p = ui.painter();
        p.glow(dot, 7.0, GREEN.with_alpha(0.3 + 0.6 * pulse), 6.0 + 12.0 * pulse);
        p.rect(dot, 7.0, GREEN);
        let c = vec2(r.min.x + 110.0, r.center().y);
        for k in 0..10 {
            let ang = k as f32 / 10.0 * TAU;
            let lag = (phase - k as f32 / 10.0).rem_euclid(1.0);
            let pos = c + vec2(ang.cos(), ang.sin()) * 18.0;
            p.rect(Rect::from_center_size(pos, vec2(5.0, 5.0)), 2.5, ORANGE.with_alpha(0.15 + 0.85 * (1.0 - lag)));
        }
        let bar = Rect::from_xywh(r.min.x + 160.0, r.center().y - 4.0, (r.width() - 180.0).max(40.0), 8.0);
        p.rect(bar, 4.0, st.border);
        p.rect(Rect::from_xywh(bar.min.x, bar.min.y, bar.width() * phase, bar.height()), 4.0, Fill::linear(bar.min, bar.max, ORANGE, YELLOW));
    });
}

// ---------------------------------------------------------------------------
// Toast

fn toast_overlay(ui: &mut Ui, s: &Showcase) {
    let now = ui.input().time;
    let visible = now < s.toast_until;
    if visible {
        // Keep frames coming until it's time to hide (the only timer in the app).
        ui.request_repaint();
    }
    let Some(t) = ui.presence("toast", visible, Motion::BOUNCY) else { return };
    let st = ui.style().clone();
    let screen = ui.screen_rect();
    let text = s.toast;
    let w = ui.text_width(text, FontId::UI, st.font_size) + 56.0;
    let rect = Rect::from_xywh(screen.center().x - w * 0.5, screen.max.y - 70.0 + 20.0 * (1.0 - t), w, 42.0);
    let bell = icons().bell;
    ui.overlay("toast", |ui| {
        let p = ui.painter();
        p.push_opacity(t.clamp(0.0, 1.0));
        p.shadow(rect, 12.0, Color::BLACK.with_alpha(0.5), 18.0, 0.0, vec2(0.0, 6.0));
        p.backdrop(BackdropBlur { saturation: 1.4, noise: 0.03, ..BackdropBlur::new(rect, 12.0, 16.0, st.raised.with_alpha(0.75)) });
        p.rect_bordered(rect, 12.0, Color::TRANSPARENT, 1.0, st.border_strong);
        ui.paint_icon(vec2(rect.min.x + 22.0, rect.center().y), 16.0, bell, ORANGE);
        ui.paint_text(Rect::from_min_max(rect.min + vec2(40.0, 0.0), rect.max), Align::Left, text, FontId::UI, st.font_size, st.text);
        ui.painter().pop_opacity();
    });
}

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let mut args = std::env::args().skip(1);
    if let Some(flag) = args.next() {
        if flag != "--snapshot" {
            return Err(format!("unknown argument {flag}; expected --snapshot <file.png> [width height [tab]]").into());
        }
        let path = args.next().ok_or("--snapshot needs a file path")?;
        let size = match (args.next(), args.next()) {
            (Some(w), Some(h)) => (w.parse()?, h.parse()?),
            _ => WINDOW_SIZE,
        };
        let mut app = Showcase::new(size);
        // A tab named: in front, with the About window closed so it doesn't cover the pane.
        if let Some(tab) = args.next() {
            if !app.dock.focus_tab(|t| t.title().eq_ignore_ascii_case(&tab)) {
                return Err(format!("no tab {tab:?}").into());
            }
            app.show_about = false;
        }
        // "Live" animations loop forever: render the frame 2 s in, when windows have settled.
        headless::snapshot_at(&mut app, size, 2.0, BG, Some(2.0), &path)?;
        println!("wrote {path}");
        return Ok(());
    }
    run(AppConfig { title: "plume showcase".into(), size: WINDOW_SIZE, clear_color: BG, ..AppConfig::default() }, Showcase::new(WINDOW_SIZE))
}
