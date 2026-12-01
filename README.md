<h1 align="center">Plume</h1>

<p align="center">
  <strong>A fast, GPU-rendered UI toolkit for Rust.</strong><br>
  SDF shapes, shadows, glow and frosted glass, text, a full widget set, floating windows and docking,<br>
  repainting only the pixels that changed.
</p>

<p align="center">
  <a href="https://github.com/doveide/plumeui/actions/workflows/ci.yml"><img src="https://github.com/doveide/plumeui/actions/workflows/ci.yml/badge.svg" alt="CI"></a>
  <a href="LICENSE"><img src="https://img.shields.io/badge/license-MIT-blue.svg" alt="MIT license"></a>
  <img src="https://img.shields.io/badge/rust-1.88%2B-orange.svg" alt="Rust 1.88+">
  <img src="https://img.shields.io/badge/renderer-wgpu-5c4ee5.svg" alt="wgpu renderer">
</p>

<p align="center">
  <img src="docs/showcase.png" alt="The showcase example: a Cursor-style code editor built with Plume, with the explorer, an agent's edit shown inline, the terminal and the agent pane" width="100%">
</p>

```rust
use plumeui::app::{run, App, AppConfig};
use plumeui::ui::Ui;

#[derive(Default)]
struct Lights {
    on: bool,
    brightness: f32,
}

impl App for Lights {
    fn ui(&mut self, ui: &mut Ui) {
        ui.heading(if self.on { "Lights on" } else { "Lights off" });
        ui.toggle(&mut self.on);
        ui.slider(&mut self.brightness, 0.0..=1.0);
        if ui.button("Reset").clicked {
            *self = Lights::default();
        }
    }
}

fn main() -> Result<(), Box<dyn std::error::Error>> {
    run(AppConfig { title: "Lights".into(), ..AppConfig::default() }, Lights::default())
}
```

Plume is immediate mode: your `ui` function describes the whole interface every frame, and
Plume works out what changed. It is the UI layer of dove, an agent-native IDE.

## Highlights

- **Fast by design.** Every shape, glyph and icon is a quad in one instanced SDF pipeline, so
  text, shapes and icons share draw calls. Frames repaint only the regions that changed, an
  unchanged frame does no GPU work, and an idle app does none at all. Building the UI
  allocates nothing once warmed up.
- **Effects built in.** Frosted-glass backdrop blur, blur-based glow, drop shadows of any
  content, inner shadows, gradients (linear, radial, conic) and color adjustments, all on
  pooled offscreen layers.
- **A complete widget set.** Buttons, toggles, check boxes, radio buttons, sliders, spinners,
  segmented controls, chips, badges, combo boxes, text fields, a multi-line text area, a code
  editor, tables with sortable and resizable columns, tooltips, popovers, menus, dialogs, tab
  bars, a terminal view, a pan/zoom canvas, and lists that build only the rows in view (a
  million rows cost what fifty do).
- **Windows and docking.** Floating windows that drag, resize, snap and fold. Split panes and
  tab groups with drag-and-drop, springy drop previews, tab menus, maximize, keyboard
  navigation, and layouts that save to text and load back.
- **Motion.** Springs and tweens everywhere, at one app-wide pace (calm, balanced, or none).
- **Text and input.** Kerning from the font's own tables, glyphs rasterized on first use,
  fallback to system fonts for any script, and Chinese, Japanese and Korean input methods.
- **Frameless and glass windows.** Draw your own title bar; transparent windows with the
  system acrylic blur behind them on Windows 11.
- **Headless rendering.** Render any app to pixels or a PNG without a window, for
  screenshots and golden-image tests.

## Performance

Measured on one laptop: Intel Core i9-12900HX with Intel UHD Graphics (integrated) and an
NVIDIA RTX A3000 Laptop GPU, 32 GB RAM, Windows 11, DX12, Rust 1.99, release builds. Each
number is a median over 300 frames after warm-up, on the integrated GPU unless noted. The
commands to reproduce them are under each table.

### Plume, egui and Rune

[egui](https://github.com/emilk/egui) is the most used Rust GUI library;
[Rune](https://github.com/anomalyco/rune) is a GPU-rendered Rust UI framework from Anomaly.
All three drew the same frame: a docked layout with 40 tabs, a list of 1,500 rows (a label, a
button, a switch, a chip and a muted label each), a floating panel of 24 rows, and the pointer
sweeping across it so the hovered widget changes every frame.

| CPU time per frame, building the UI | Plume | egui 0.37 | Rune |
|---|---|---|---|
| All 1,500 rows built every frame | **0.67 ms**, 0 allocations | 7.6 ms, 41,583 allocations | 43.0 ms, 97,336 allocations |
| Only the rows in view built | **22 µs**, 0 allocations | 410 µs, 2,160 allocations | 2.61 ms, 10,115 allocations |

Building the UI, Plume is 11× faster than egui and 64× faster than Rune with every row built,
18× and 116× with only the rows in view. Rune is retained: when nothing changed it skips its
view function, and that best case (the pointer moving, nothing rebuilt) takes 4.57 ms and 242 µs.

| Frame at 2400×1500: built, painted, GPU waited for | Plume | egui 0.37 | Rune, pointer moves | Rune, rebuilt |
|---|---|---|---|---|
| Everything repainted, all 1,500 rows built | **6.7 ms** | 16.1 ms | 17.6 ms | 62.6 ms |
| Everything repainted, rows in view built | 4.9 ms | **3.8 ms** | 9.5 ms | 16.4 ms |
| Only what changed repainted, as an app runs | **0.85 ms**, rows in view **0.08 ms** | | | |

egui and Rune repaint the whole frame here. egui does in a window too, whenever anything
changes; Rune can repaint less in a window, which its headless renderer doesn't do.

How the comparison was made fair:

- Plume and egui rebuild their whole UI every frame. Rune's "pointer moves" column is its
  best case, with its view function skipped.
- egui's dock is [egui_dock](https://github.com/Adanos020/egui_dock), the dock crate egui apps
  use. Rune has no dock widget, so its version uses tab strips and absolutely placed panels,
  slightly less work than a dock. egui has no switch, so its rows use a check box.
- egui draws flat shapes, where Plume's frame has rounded corners, shadows and frosted-glass
  floating panels. That costs GPU time: with only the rows in view, egui repaints the whole
  frame faster than Plume does. Plume's full repaints also include copying its canvas into
  the target.
- egui's CPU time is `Context::run_ui` (build, layout, hit testing, shapes). Turning its
  shapes into triangles takes another 0.4 ms with every row and 0.19 ms with the rows in view;
  that is in its GPU rows, as Plume's own preparation for the GPU is in Plume's.
- Same machine and compiler, the three run interleaved; CPU rows are medians of three runs,
  GPU rows of five. Rune's "rows in view, pointer moves" alternated between 9 and 16 ms.
  Rune was at commit `dbe04be`; egui 0.37 with egui_dock 0.22 and egui-wgpu 0.37.

```sh
cargo run --release --example ui_bench -- --frames 300          # Plume, CPU
cargo run --release --example ui_bench -- --frames 300 --gpu    # Plume, with the GPU
cargo run --release --manifest-path compare/egui/Cargo.toml -- --frames 300                 # egui (add --gpu)
cargo run --release --manifest-path compare/rune/Cargo.toml -- --frames 300 --case hover    # Rune (add --gpu,
cargo run --release --manifest-path compare/rune/Cargo.toml -- --frames 300 --case commit   #  --only virtual)
```

### Renderer

| Scene | Intel UHD | NVIDIA RTX A3000 |
|---|---|---|
| App: 3200×2000, frosted-glass windows, one animated glow | 0.38 ms CPU · 1.51 ms GPU¹ | 0.27 ms CPU · 0.15 ms GPU |
| The same, repainted in full every frame | 1.03 ms CPU · 8.13 ms GPU | 0.49 ms CPU · 0.85 ms GPU |
| IDE: 2880×1620, 15,434 draw commands, 132 KB of text, scrolled every frame | 1.70 ms CPU · 5.08 ms GPU | 1.20 ms CPU · 0.48 ms GPU |
| Overdraw: 8 stacked full-screen rects at 3200×2000 | 0.23 ms CPU · 1.85 ms GPU | 0.10 ms CPU · 0.24 ms GPU |
| An unchanged frame (the app scene) | 0.04 ms CPU, no GPU work | 0.04 ms CPU, no GPU work |

¹ 1.3 ms of it is copying the frame into the window's image, which every frame needs: the
window's image doesn't keep the previous frame. Frames that change everywhere skip it.

Plume's own code allocates nothing per frame; what a painted frame still allocates (56 to 350
times) is wgpu's internal bookkeeping.

```sh
cargo run --release --example bench -- app        # also: ide, fill, --full; PLUME_GPU=high for the NVIDIA GPU
```

### Startup

From `main` to the first frame, headless: **0.28 s and 42 MB** of memory on the integrated
GPU, 0.29 s and 76 MB on the NVIDIA one. About 0.2 s of it is wgpu choosing the GPU (it opens
every adapter to compare them); Plume compiles its DX12 shaders meanwhile.

```sh
cargo run --release --example startup
```

## Getting started

Plume isn't on crates.io yet. Depend on the repository:

```toml
[dependencies]
plumeui = { git = "https://github.com/doveide/plumeui" }
```

Then run the examples:

```sh
cargo run --release --example showcase
cargo run --release --example dove_base_window
```

| Example | What it shows |
|---|---|
| `hello` | The smallest app: a label and an icon button |
| `showcase` | A Cursor-style code editor: explorer, tabs, an agent's edit inline with Keep and Undo, terminal, agent pane and composer |
| `flow_editor` | A node editor: canvas, nodes, wires, inspector |
| `dove_base_window` | dove's main window: frameless chrome, project tiles, a chat with its composer, editor and checks panes, dock |
| `graphite_kit` | The widget kit laid out like dove's designs: composer, context meter, model picker, dialog, editor, agents |
| `render_test` | Headless check of every primitive, of damage tracking and of frames painted straight into the target (writes PNGs to `target/`) |
| `bench` | Headless renderer benchmark (`-- app`, `-- ide`, `-- fill`) |
| `ui_bench` | What building a dense frame costs, every row built vs. only the rows in view; `-- --gpu` also paints each frame |
| `startup` | Time and memory to a first frame |

<p align="center">
  <img src="docs/dove.png" alt="The dove_base_window example: dove's main window built with Plume, in the Graphite theme" width="100%">
</p>

`showcase` and `dove_base_window` render headlessly at 2x with
`-- --snapshot <file.png> [width height]`; the screenshots are

```sh
cargo run --release --example showcase -- --snapshot docs/showcase.png
cargo run --release --example dove_base_window -- --snapshot docs/dove.png
```

`PLUME_STATS=1` prints per-second frame timings; `PLUME_GPU=high` picks the discrete GPU;
`WGPU_BACKEND` forces a backend.

## How it works

- **One draw list.** The UI layer emits a `DrawList`, the only contract between the UI and
  the renderer.
- **One pipeline.** Rounded rects, borders, gradients, shadows, glow, strokes, glyphs, icons
  and images are quads whose fragment shader evaluates an SDF: anti-aliasing without MSAA,
  and batches break only for a backdrop blur, an effect layer or a change of image.
- **Damage tracking.** Instances are hashed into screen tiles; a frame repaints only the
  tiles that differ from the previous one, into a persistent canvas. A run of frames that
  change everywhere (a scroll, a full-window animation) skips the canvas and is painted
  straight into the window's image.
- **Occlusion culling.** Instances hidden under later opaque rects are dropped or trimmed on
  the CPU, which removes most of the overdraw of stacked panels.
- **Blur.** Backdrop blur and effect layers use a dual-Kawase chain on pooled textures.
- **Uploads.** A frame's buffers go to the GPU through one staging allocation; atlases and
  images only when they change.
- **Shell.** A winit shell that sleeps until input or an animation needs a frame, with
  frameless windows, input methods and the clipboard.

```
src/
  paint.rs        DrawList: the contract between UI and renderer
  render/         wgpu renderer: instancing, damage, occlusion, blur, effect layers, GPU timing
  ui/             Context, Ui, layout, interaction, Style; widgets/ has one file per widget
  text.rs         fonts, measuring, kerning, glyph atlas (glyph.rs rasterizes)
  anim.rs         easing, tweens, springs, keyframes
  app.rs          winit shell: window, GPU device, event loop
  headless.rs     rendering an app without a window
  design/         FigCraft designs: layout, drawing, tweens
```

## Platforms

| Platform | Status |
|---|---|
| Windows | Tested on Windows 11 (DX12; Vulkan with `WGPU_BACKEND=vulkan`) |
| Linux | Builds, passes the unit tests and renders the examples headlessly in CI (Vulkan, Mesa's lavapipe); not yet run with a window |
| macOS | Builds, passes the unit tests and renders the examples headlessly in CI (Metal); not yet run with a window |

## Status

Plume is young and pre-1.0: its API still changes. Not there yet:

- Text: right-to-left scripts, ligatures and complex shaping (only pair kerning today),
  color emoji, subpixel glyph positioning.
- Accessibility: no screen reader support yet.
- One OS window per app: dock groups float inside it.

Issues and pull requests are welcome.

## License

MIT, see [LICENSE](LICENSE). Third-party material in this repository:

- The bundled [Lucide](https://lucide.dev) icons (`src/assets/lucide/`, compiled into the
  library) are under the ISC license; the icons Lucide derives from Feather are also under
  Feather's MIT license. Both notices are in [`src/assets/lucide/LICENSE`](src/assets/lucide/LICENSE).
  Apps that ship Plume ship these icons, so their notice belongs with the app's other licenses.
- The fonts in `examples/assets/dove` (Inter, JetBrains Mono) are under the SIL Open Font
  License 1.1; their license files sit next to them. They are used by the examples and the
  tests, not by the library.
- The glyph rasterizer (`src/glyph.rs`) is derived from
  [fontdue](https://github.com/mooman219/fontdue) (Copyright (c) 2019 Joe C, used under MIT).
  Its notice is in [`licenses/fontdue-LICENSE-MIT`](licenses/fontdue-LICENSE-MIT).
