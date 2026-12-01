//! Headless renderer check: paints a scene that exercises every primitive and effect into an
//! offscreen sRGB texture at scale 1.0 and 2.0 and writes `target/render_test_1x.png` / `_2x.png`.
//!
//! It also checks damage tracking: frames that differ in a few places (a moved button, a
//! changed glow, content moved under the frosted glass, a removed glow, new image pixels) are
//! painted incrementally over each other and must match a full repaint of the same frame.
//! Full repaints without occlusion culling are the reference: culling must not change a pixel.
//! Frames painted straight into the target (runs of frames that change everywhere) must match
//! the same frames painted through the canvas.
//!
//! Run with `cargo run --example render_test`.

use plumeui::paint::{BackdropBlur, ColorAdjust, DropShadow, Effect, Glow, Stops};
use plumeui::render::Renderer;
use plumeui::text::FontId;
use plumeui::{vec2, Assets, Color, Corners, DrawList, Fill, ImageId, Rect, StrokeStyle, Transform, Vec2};

const LOGICAL_SIZE: (f32, f32) = (1320.0, 860.0);
const FORMAT: wgpu::TextureFormat = wgpu::TextureFormat::Rgba8UnormSrgb;

const APP_BG: Color = Color::hex(0x1b1918);
const PANEL_BG: Color = Color::hex(0x201e1c);
const NODE_BG: Color = Color::hex(0x2a2725);
const BORDER: Color = Color::hex(0x2f2c29);
const TEXT: Color = Color::hex(0xe8e4df);
const MUTED: Color = Color::hex(0x8f8a84);
const ORANGE: Color = Color::hex(0xe07a5f);
const BLUE: Color = Color::hex(0x7fa7e0);
const PURPLE: Color = Color::hex(0xa58be0);
const GREEN: Color = Color::hex(0x7fb07f);

fn main() {
    let (device, queue) = pollster::block_on(create_device());
    let mut renderer = Renderer::new(&device, &queue, FORMAT);
    let mut assets = Assets::new();
    let photo = assets.images.add_rgba(256, 160, photo_pixels(256, 160));
    let list = scene(&mut assets, photo, 0);

    let mut reference = Vec::new();
    for (scale, name) in [(1.0f32, "1x"), (2.0, "2x")] {
        let width = (LOGICAL_SIZE.0 * scale) as u32;
        let height = (LOGICAL_SIZE.1 * scale) as u32;
        let target = device.create_texture(&wgpu::TextureDescriptor {
            label: Some("render_test target"),
            size: wgpu::Extent3d { width, height, depth_or_array_layers: 1 },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: FORMAT,
            usage: Renderer::TARGET_USAGE | wgpu::TextureUsages::COPY_SRC,
            view_formats: &[],
        });
        // Warm up (atlas uploads, buffer, layer and scratch allocation), then time steady-state frames.
        // `render` repaints only what changed, so force full repaints for a meaningful time.
        renderer.render(&device, &queue, &target, &list, &mut assets, scale, APP_BG);
        const FRAMES: u32 = 100;
        let start = std::time::Instant::now();
        for _ in 0..FRAMES {
            renderer.invalidate();
            renderer.render(&device, &queue, &target, &list, &mut assets, scale, APP_BG);
        }
        device.poll(wgpu::PollType::wait_indefinitely()).expect("poll failed");
        let per_frame = start.elapsed() / FRAMES;
        let stats = renderer.stats();
        println!(
            "scale {scale}: {} draw calls ({} ui instances, {} occluded, {} trimmed, {} backdrop blurs, {} effect layers) for {} commands; {per_frame:?} per frame",
            stats.draw_calls,
            stats.instances,
            stats.occluded,
            stats.trimmed,
            stats.blurs,
            stats.layers,
            list.commands.len()
        );
        // The same frame again: nothing to repaint.
        renderer.render(&device, &queue, &target, &list, &mut assets, scale, APP_BG);
        assert_eq!(renderer.stats().repainted, 0, "an unchanged frame was repainted");
        let pixels = read_back(&device, &queue, &target);
        let path = format!("{}/target/render_test_{name}.png", env!("CARGO_MANIFEST_DIR"));
        write_png(&path, width, height, &pixels);
        println!("wrote {path}");
        // Occlusion culling must not change a pixel.
        renderer.set_occlusion_culling(false);
        renderer.invalidate();
        renderer.render(&device, &queue, &target, &list, &mut assets, scale, APP_BG);
        renderer.set_occlusion_culling(true);
        let unculled = read_back(&device, &queue, &target);
        let bad = pixels.chunks(4).zip(unculled.chunks(4)).filter(|(p, q)| p != q).count();
        assert_eq!(bad, 0, "occlusion culling changed {bad} pixels at scale {scale}");
        if scale == 1.0 {
            reference = pixels;
        }
    }

    // The same frame on a non-sRGB target (the shaders encode themselves) must match closely.
    let format = wgpu::TextureFormat::Rgba8Unorm;
    let mut renderer = Renderer::new(&device, &queue, format);
    let (width, height) = (LOGICAL_SIZE.0 as u32, LOGICAL_SIZE.1 as u32);
    let target = device.create_texture(&wgpu::TextureDescriptor {
        label: Some("render_test unorm target"),
        size: wgpu::Extent3d { width, height, depth_or_array_layers: 1 },
        mip_level_count: 1,
        sample_count: 1,
        dimension: wgpu::TextureDimension::D2,
        format,
        usage: Renderer::TARGET_USAGE | wgpu::TextureUsages::COPY_SRC,
        view_formats: &[],
    });
    renderer.render(&device, &queue, &target, &list, &mut assets, 1.0, APP_BG);
    let pixels = read_back(&device, &queue, &target);
    let diffs = pixels.iter().zip(&reference).map(|(a, b)| a.abs_diff(*b) as u64);
    let (max, sum) = diffs.fold((0, 0), |(m, s), d| (m.max(d), s + d));
    let mean = sum as f64 / pixels.len() as f64;
    let path = format!("{}/target/render_test_1x_unorm.png", env!("CARGO_MANIFEST_DIR"));
    write_png(&path, width, height, &pixels);
    println!("wrote {path}: vs sRGB target, mean channel difference {mean:.2}, max {max}");
    // Blending happens in encoded space there, so soft falloffs (shadows, glows, text edges)
    // come out thinner on dark backgrounds: a few levels on average; this only catches gross breakage.
    assert!(mean < 4.0, "non-sRGB target differs too much from the sRGB one");

    for scale in [1.0, 2.0] {
        damage_check(&device, &queue, &mut assets, photo, scale);
        direct_check(&device, &queue, &mut assets, photo, scale);
    }
}

/// Paints a sequence of scene variants incrementally and compares every frame with a full
/// repaint of it by a second renderer: damage tracking must not leave stale pixels.
fn damage_check(device: &wgpu::Device, queue: &wgpu::Queue, assets: &mut Assets, photo: ImageId, scale: f32) {
    let (width, height) = ((LOGICAL_SIZE.0 * scale) as u32, (LOGICAL_SIZE.1 * scale) as u32);
    let texture = |label| {
        device.create_texture(&wgpu::TextureDescriptor {
            label: Some(label),
            size: wgpu::Extent3d { width, height, depth_or_array_layers: 1 },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: FORMAT,
            usage: Renderer::TARGET_USAGE | wgpu::TextureUsages::COPY_SRC,
            view_formats: &[],
        })
    };
    let (incremental_target, full_target) = (texture("incremental"), texture("full"));
    let mut incremental = Renderer::new(device, queue, FORMAT);
    let mut full = Renderer::new(device, queue, FORMAT);
    full.set_occlusion_culling(false);
    let total = (width * height) as u64;
    for (step, variant) in [0, 1, 2, 1, 0, 3, 0].into_iter().enumerate() {
        if variant == 3 {
            // New pixels for the image (same size): only the image instances need repainting.
            let mut pixels = photo_pixels(256, 160);
            pixels.iter_mut().step_by(7).for_each(|c| *c = 255 - *c);
            assets.images.update_rgba(photo, 256, 160, pixels);
        }
        let list = scene(assets, photo, variant);
        incremental.render(device, queue, &incremental_target, &list, assets, scale, APP_BG);
        let repainted = incremental.stats().repainted;
        full.invalidate();
        full.render(device, queue, &full_target, &list, assets, scale, APP_BG);
        let a = read_back(device, queue, &incremental_target);
        let b = read_back(device, queue, &full_target);
        let bad = a.chunks(4).zip(b.chunks(4)).filter(|(p, q)| p != q).count();
        println!(
            "damage check, scale {scale}, step {step} (variant {variant}): repainted {:.1}% of the frame, {bad} pixels differ from a full repaint",
            100.0 * repainted as f64 / total as f64
        );
        if bad != 0 {
            let path = format!("{}/target/render_test_damage_{scale}x_{step}.png", env!("CARGO_MANIFEST_DIR"));
            write_png(&path, width, height, &a);
            panic!("incremental frame differs from a full repaint in {bad} pixels (wrote {path})");
        }
        if step > 0 {
            assert!(repainted < total / 2, "a small change repainted {repainted} of {total} pixels");
        }
    }
    // Restore the image for anything after this.
    assets.images.update_rgba(photo, 256, 160, photo_pixels(256, 160));
}

/// Frames that change everywhere (here: with the clear color) are painted straight into the
/// target from the second in a row on, and the first frame after such a run repaints the whole
/// canvas. Every step must match the same frame painted through the canvas by a second
/// renderer: it presents into a target of the other sRGB-ness, which it can copy into but never
/// paints into straight.
fn direct_check(device: &wgpu::Device, queue: &wgpu::Queue, assets: &mut Assets, photo: ImageId, scale: f32) {
    let (width, height) = ((LOGICAL_SIZE.0 * scale) as u32, (LOGICAL_SIZE.1 * scale) as u32);
    let texture = |label, format, (w, h): (u32, u32)| {
        device.create_texture(&wgpu::TextureDescriptor {
            label: Some(label),
            size: wgpu::Extent3d { width: w, height: h, depth_or_array_layers: 1 },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format,
            usage: Renderer::TARGET_USAGE | wgpu::TextureUsages::COPY_SRC,
            view_formats: &[],
        })
    };
    let target = texture("direct", FORMAT, (width, height));
    let canvas_target = texture("through the canvas", FORMAT.remove_srgb_suffix(), (width, height));
    // Larger than the frame: a frame left to `present` goes through the canvas there.
    let big = texture("larger", FORMAT, (width + 64, height + 32));
    let mut renderer = Renderer::new(device, queue, FORMAT);
    let mut reference = Renderer::new(device, queue, FORMAT);
    let clears = [APP_BG, Color::hex(0x23201e), Color::hex(0x1a2030)];
    // Scene variant, clear color, where the frame is presented (`None`: nowhere) and whether
    // it's painted straight into the target.
    let steps: [(u32, usize, Option<&wgpu::Texture>, bool); 14] = [
        (0, 0, Some(&target), false), // the first frame (everything new)
        (0, 1, Some(&target), true),  // changed everywhere, after a frame that did too
        (0, 2, Some(&target), true),
        (1, 0, Some(&target), true),
        (2, 0, Some(&target), false), // a small change: the whole canvas repainted
        (2, 0, Some(&target), false), // no change
        (1, 1, Some(&target), false), // changed everywhere, once
        (1, 2, None, false),          // left to a present that doesn't come
        (1, 2, Some(&target), false), // no change, but never painted: through the canvas
        (0, 0, Some(&target), false),
        (0, 1, Some(&target), true),
        (0, 1, Some(&target), false), // no change after a frame painted straight in
        (0, 2, Some(&target), false),
        (0, 0, Some(&big), false), // left to present, which can't paint into a larger target
    ];
    for (step, &(variant, clear, to, straight)) in steps.iter().enumerate() {
        let list = scene(assets, photo, variant);
        let clear = clears[clear];
        renderer.update(device, queue, &list, assets, (width, height), scale, clear);
        let Some(to) = to else { continue };
        renderer.present(device, queue, to);
        let direct = renderer.stats().direct;
        reference.invalidate();
        reference.render(device, queue, &canvas_target, &list, assets, scale, clear);
        let want = read_back(device, queue, &canvas_target);
        let got = read_back(device, queue, to);
        // A larger target holds the frame in its top-left corner, the rest transparent.
        let (w, frame_w) = (to.width() as usize, width as usize);
        let mut bad = 0;
        for (i, px) in got.chunks(4).enumerate() {
            let (x, y) = (i % w, i / w);
            let expected: &[u8] = if x < frame_w && y < height as usize { &want[(y * frame_w + x) * 4..][..4] } else { &[0; 4] };
            bad += (px != expected) as usize;
        }
        println!(
            "direct check, scale {scale}, step {step}: painted straight into the target: {direct}, {bad} pixels differ from the frame painted through the canvas"
        );
        if bad != 0 {
            let path = format!("{}/target/render_test_direct_{scale}x_{step}.png", env!("CARGO_MANIFEST_DIR"));
            write_png(&path, to.width(), to.height(), &got);
            panic!("a frame differs from the same frame painted through the canvas in {bad} pixels (wrote {path})");
        }
        assert_eq!(direct, straight, "step {step}: painted straight into the target: {direct}, expected {straight}");
    }
}

async fn create_device() -> (wgpu::Device, wgpu::Queue) {
    let instance = wgpu::Instance::new(wgpu::InstanceDescriptor::new_without_display_handle());
    let adapter = instance
        .request_adapter(&wgpu::RequestAdapterOptions::default())
        .await
        .expect("no GPU adapter");
    println!("adapter: {:?}", adapter.get_info().name);
    adapter.request_device(&wgpu::DeviceDescriptor::default()).await.expect("no device")
}

/// A small procedural "photo": sky gradient, a sun, hills and a translucent corner.
fn photo_pixels(w: u32, h: u32) -> Vec<u8> {
    let mut px = Vec::with_capacity((w * h * 4) as usize);
    for y in 0..h {
        for x in 0..w {
            let (fx, fy) = (x as f32 / w as f32, y as f32 / h as f32);
            let mut c = [40.0 + 120.0 * fy, 70.0 + 90.0 * fy, 160.0 - 40.0 * fy];
            let sun = ((fx - 0.7).powi(2) + (fy - 0.35).powi(2) * 0.4).sqrt();
            if sun < 0.12 {
                c = [250.0, 200.0, 120.0];
            }
            let hill = 0.7 + 0.08 * (fx * 9.0).sin();
            if fy > hill {
                c = [60.0 + 40.0 * fx, 110.0, 70.0];
            }
            // Thin vertical stripes alias badly when downscaled without mipmaps.
            if fy > 0.9 && x % 4 < 2 {
                c = [230.0, 230.0, 230.0];
            }
            px.extend_from_slice(&[c[0] as u8, c[1] as u8, c[2] as u8, 255]);
        }
    }
    px
}

/// The test scene. `variant` 1 and 2 change a few things against 0 (see `damage_check`).
fn scene(assets: &mut Assets, photo: ImageId, variant: u32) -> DrawList {
    let mut d = DrawList::new();
    let (w, h) = LOGICAL_SIZE;

    // Dot grid like the flow editor canvas.
    let mut y = 12.0;
    while y < h {
        let mut x = 12.0;
        while x < w {
            d.rect(Rect::from_center_size(vec2(x, y), vec2(2.0, 2.0)), 1.0, Color::hex(0x2c2926));
            x += 24.0;
        }
        y += 24.0;
    }

    flow_bits(&mut d, assets, variant);
    middle_column(&mut d, assets, photo);
    glass(&mut d, assets, variant);
    effects(&mut d, assets, variant);
    d
}

/// Round-1 content: nodes, wires, buttons, nested clips, analytic glow. Variant 1 moves the
/// button and its shadow; variant 2 drops the chip's glow.
fn flow_bits(d: &mut DrawList, assets: &mut Assets, variant: u32) {
    let wire = |a: Vec2, b: Vec2| {
        let dx = (b.x - a.x).abs() * 0.5 + 30.0;
        [a, a + vec2(dx, 0.0), b - vec2(dx, 0.0), b]
    };
    let [a, b, c, e] = wire(vec2(250.0, 140.0), vec2(330.0, 330.0));
    d.cubic(a, b, c, e, StrokeStyle::new(2.0, BLUE));
    let [a, b, c, e] = wire(vec2(250.0, 170.0), vec2(330.0, 420.0));
    d.cubic(a, b, c, e, StrokeStyle::new(2.0, PURPLE).dashed(8.0, 5.0));
    let [a, b, c, e] = wire(vec2(250.0, 200.0), vec2(540.0, 120.0));
    d.cubic(a, b, c, e, StrokeStyle::new(2.5, GREEN).glow(10.0));
    let [a, b, c, e] = wire(vec2(40.0, 620.0), vec2(520.0, 480.0));
    d.cubic(a, b, c, e, StrokeStyle::new(10.0, ORANGE.with_alpha(0.45)));
    // A sharp zigzag (miter fallback to round joins) and hairlines.
    d.polyline(&[vec2(40.0, 800.0), vec2(80.0, 720.0), vec2(120.0, 800.0), vec2(160.0, 720.0)], 4.0, TEXT);
    for i in 0..6 {
        let x = 200.0 + i as f32 * 8.5;
        d.line(vec2(x, 720.0), vec2(x + 30.0, 800.0), 0.5 + i as f32 * 0.4, MUTED);
    }

    node(d, assets, Rect::from_xywh(40.0, 90.0, 210.0, 150.0), Color::hex(0x3a2f2a), "Chat model", "claude-opus-4", true);
    node(d, assets, Rect::from_xywh(330.0, 300.0, 200.0, 150.0), Color::hex(0x2f3a2f), "Output", "text/markdown", false);

    let button = Rect::from_xywh(40.0, 280.0, 130.0, 34.0).translate(vec2(if variant == 1 { 9.0 } else { 0.0 }, 0.0));
    d.shadow(button, 7.0, Color::BLACK.with_alpha(0.35), 8.0, 0.0, vec2(0.0, 2.0));
    d.rect(button, 7.0, Fill::linear(button.min, vec2(button.min.x, button.max.y), Color::hex(0xea8a70), Color::hex(0xc9654c)));
    d.icon(Rect::from_xywh(52.0, 289.0, 16.0, 16.0), lucide(assets, "play"), Color::WHITE);
    centered_text(d, assets, button.translate(vec2(10.0, 0.0)), "Run flow", FontId::UI_SEMIBOLD, 14.0, Color::WHITE);
    let ghost = Rect::from_xywh(180.0, 280.0, 110.0, 34.0);
    d.rect_bordered(ghost, 7.0, PANEL_BG, 1.0, Color::hex(0x4a4541));
    centered_text(d, assets, ghost, "Cancel", FontId::UI, 14.0, TEXT);

    // Nested clips: a scroll panel whose rows overflow, with an inner clip cutting a column.
    let panel = Rect::from_xywh(40.0, 340.0, 250.0, 160.0);
    d.rect_bordered(panel, Corners([8.0, 8.0, 2.0, 14.0]), PANEL_BG, 1.0, BORDER);
    d.push_clip(panel.expand(-1.0));
    for i in 0..9 {
        let row = Rect::from_xywh(30.0, 350.0 + i as f32 * 22.0, 300.0, 20.0);
        d.rect(row, 4.0, if i % 2 == 0 { NODE_BG } else { Color::hex(0x24211f) });
        d.text(vec2(row.min.x + 18.0, row.min.y + 1.0), &format!("row {i}: clipped by the panel edges"), FontId::UI, 13.0, MUTED);
    }
    d.push_clip(Rect::from_xywh(200.0, 300.0, 300.0, 120.0));
    d.rect(Rect::from_xywh(150.0, 330.0, 200.0, 200.0), 0.0, ORANGE.with_alpha(0.25));
    d.pop_clip();
    d.pop_clip();

    let chip = Rect::from_xywh(330.0, 520.0, 160.0, 44.0);
    if variant != 2 {
        d.glow(chip, 10.0, PURPLE.with_alpha(0.6), 18.0);
    }
    d.rect_bordered(chip, 10.0, Color::hex(0x34304a), 1.5, PURPLE);
    centered_text(d, assets, chip, "If / Else", FontId::UI_SEMIBOLD, 14.0, TEXT);
}

/// Gradients, inner shadows, icons, images and transformed / faded groups.
fn middle_column(d: &mut DrawList, assets: &mut Assets, photo: ImageId) {
    let x0 = 580.0;
    label(d, vec2(x0, 4.0), "gradients: 4-stop linear, radial, conic, 2-stop");
    let s0 = Rect::from_xywh(x0, 24.0, 70.0, 70.0);
    let stops4 = Stops::new(&[(0.0, ORANGE), (0.35, PURPLE), (0.7, BLUE), (1.0, GREEN)]);
    d.rect(s0, 10.0, Fill::Linear { from: s0.min, to: s0.max, stops: stops4 });
    let s1 = s0.translate(vec2(80.0, 0.0));
    d.rect(s1, 35.0, Fill::Radial { center: s1.center() - vec2(10.0, 10.0), radius: 45.0, stops: Stops::new(&[(0.0, Color::WHITE), (0.3, ORANGE), (1.0, Color::hex(0x3a1f18))]) });
    let s2 = s1.translate(vec2(80.0, 0.0));
    let wheel = Stops::new(&[(0.0, Color::hex(0xff5050)), (0.33, Color::hex(0x50ff50)), (0.66, Color::hex(0x5050ff)), (1.0, Color::hex(0xff5050))]);
    d.rect(s2, 35.0, Fill::Conic { center: s2.center(), angle: 0.0, stops: wheel });
    let s3 = s2.translate(vec2(80.0, 0.0));
    d.rect_bordered(s3, 10.0, Fill::linear(s3.min, vec2(s3.max.x, s3.min.y), BLUE.with_alpha(0.0), BLUE), 1.0, BORDER);

    // Banding test: a large, very subtle dark gradient (dithered).
    let band = Rect::from_xywh(x0, 104.0, 310.0, 60.0);
    d.rect(band, 8.0, Fill::linear(band.min, vec2(band.max.x, band.min.y), Color::hex(0x161413), Color::hex(0x2c2826)));
    label(d, vec2(x0 + 8.0, 108.0), "dark gradient, dithered");

    // Inner shadows: a sunken input and a pressed round button.
    let input = Rect::from_xywh(x0, 176.0, 250.0, 36.0);
    d.rect(input, 8.0, Color::hex(0x161413));
    d.inner_shadow(input, 8.0, Color::BLACK.with_alpha(0.7), 8.0, 0.0, vec2(0.0, 2.0));
    d.rect_bordered(input, 8.0, Color::TRANSPARENT, 1.0, BORDER);
    d.icon(Rect::from_xywh(x0 + 10.0, 186.0, 16.0, 16.0), lucide(assets, "search"), MUTED);
    d.text(vec2(x0 + 34.0, 185.0), "Search nodes…", FontId::UI, 14.0, MUTED);
    let pressed = Rect::from_xywh(x0 + 262.0, 172.0, 44.0, 44.0);
    d.rect(pressed, 22.0, NODE_BG);
    d.inner_shadow(pressed, 22.0, ORANGE.with_alpha(0.8), 12.0, 2.0, Vec2::ZERO);
    d.icon(Rect::from_center_size(pressed.center(), vec2(20.0, 20.0)), lucide(assets, "zap"), ORANGE);

    // Icons at several sizes (each rasterized at its exact physical size).
    label(d, vec2(x0, 226.0), "lucide icons at 14 / 16 / 20 / 24 / 32 px");
    let names = ["search", "git-branch", "settings", "terminal", "folder", "bell", "star", "sparkles", "bug", "cpu"];
    for (row, size) in [14.0f32, 16.0, 20.0, 24.0].into_iter().enumerate() {
        for (i, name) in names.iter().enumerate() {
            let r = Rect::from_xywh(x0 + i as f32 * 31.0, 246.0 + row as f32 * 30.0, size, size);
            d.icon(r, lucide(assets, name), if i % 3 == 0 { ORANGE } else { TEXT });
        }
    }
    for (i, (name, color)) in [("heart", ORANGE), ("workflow", BLUE), ("palette", PURPLE), ("shield-check", GREEN)].into_iter().enumerate() {
        d.icon(Rect::from_xywh(x0 + i as f32 * 44.0, 366.0, 32.0, 32.0), lucide(assets, name), color);
    }

    // Images: rounded with a shadow, a mipmapped thumbnail, a tinted crop.
    label(d, vec2(x0, 410.0), "images: rounded, thumbnail (mips), tinted uv crop");
    let img = Rect::from_xywh(x0, 430.0, 176.0, 110.0);
    d.shadow(img, 12.0, Color::BLACK.with_alpha(0.6), 16.0, 0.0, vec2(0.0, 6.0));
    d.image(img, photo, 12.0, Color::WHITE);
    d.image(Rect::from_xywh(x0 + 190.0, 430.0, 48.0, 30.0), photo, 4.0, Color::WHITE);
    d.push(plumeui::paint::Command::Image(plumeui::paint::ImageShape {
        rect: Rect::from_xywh(x0 + 190.0, 470.0, 70.0, 70.0),
        image: photo,
        corners: Corners::all(35.0),
        tint: Color::hex(0xffd0b0),
        uv: Rect::from_xywh(0.55, 0.15, 0.3, 0.45),
    }));

    // Transforms: the same card at identity, scaled down + faded, and scaled up (crisp text).
    label(d, vec2(x0, 556.0), "transforms: 1x, 0.75x + 50% opacity, 1.6x");
    let card = |d: &mut DrawList, assets: &mut Assets| {
        let r = Rect::from_xywh(x0, 576.0, 120.0, 64.0);
        d.shadow(r, 8.0, Color::BLACK.with_alpha(0.5), 12.0, 0.0, vec2(0.0, 4.0));
        d.rect_bordered(r, 8.0, NODE_BG, 1.0, BORDER);
        d.icon(Rect::from_xywh(x0 + 10.0, 586.0, 16.0, 16.0), lucide(assets, "bot"), PURPLE);
        d.text(vec2(x0 + 32.0, 585.0), "Agent", FontId::UI_SEMIBOLD, 14.0, TEXT);
        d.text(vec2(x0 + 10.0, 610.0), "gpt-4o · 0.7", FontId::MONO, 12.0, MUTED);
    };
    card(d, assets);
    d.push_transform(Transform { translate: vec2(140.0, 0.0), scale: 1.0 });
    d.push_transform(Transform::scale_around(vec2(x0, 576.0), 0.75));
    d.push_opacity(0.5);
    card(d, assets);
    d.pop_opacity();
    d.pop_transform();
    d.pop_transform();
    d.push_transform(Transform::scale_around(vec2(x0, 576.0), 1.6));
    d.push_transform(Transform::translate(vec2(0.0, 48.0)));
    card(d, assets);
    d.pop_transform();
    d.pop_transform();
}

/// Colorful content under an acrylic panel and a plain frosted pill. Variant 1 moves a blob
/// under the acrylic panel.
fn glass(d: &mut DrawList, assets: &mut Assets, variant: u32) {
    let blobs = [
        (vec2(980.0, 90.0) + vec2(if variant == 1 { 23.0 } else { 0.0 }, 0.0), 70.0, ORANGE),
        (vec2(1100.0, 150.0), 60.0, BLUE),
        (vec2(1030.0, 230.0), 55.0, PURPLE),
        (vec2(1200.0, 80.0), 45.0, GREEN),
    ];
    for (c, r, color) in blobs {
        d.rect(Rect::from_center_size(c, vec2(2.0 * r, 2.0 * r)), r, color);
    }
    for i in 0..8 {
        let x = 920.0 + i as f32 * 42.0;
        d.rect(Rect::from_xywh(x, 270.0, 14.0, 60.0), 2.0, if i % 2 == 0 { TEXT } else { ORANGE });
    }
    d.text(vec2(940.0, 20.0), "Sharp text behind the glass", FontId::UI_SEMIBOLD, 22.0, TEXT);

    let panel = Rect::from_xywh(940.0, 60.0, 300.0, 230.0);
    d.shadow(panel, 14.0, Color::BLACK.with_alpha(0.5), 24.0, 0.0, vec2(0.0, 8.0));
    d.backdrop(BackdropBlur {
        saturation: 1.5,
        brightness: 0.9,
        noise: 0.04,
        ..BackdropBlur::new(panel, 14.0, 16.0, Color::hex(0x201e1c).with_alpha(0.4))
    });
    d.rect_bordered(panel, 14.0, Color::TRANSPARENT, 1.0, Color::WHITE.with_alpha(0.12));
    d.icon(Rect::from_xywh(960.0, 78.0, 18.0, 18.0), lucide(assets, "layers"), TEXT);
    d.text(vec2(986.0, 76.0), "Acrylic panel", FontId::UI_SEMIBOLD, 15.0, TEXT);
    d.text(vec2(960.0, 100.0), "blur 16, saturation 1.5, grain 0.04", FontId::UI, 13.0, MUTED);
    d.text(vec2(960.0, 122.0), "gpt-4o-mini  temperature=0.7", FontId::MONO, 13.0, TEXT);

    // A strong blur partly off-screen (edge clamping), no saturation change.
    let pill = Rect::from_xywh(1210.0, 230.0, 140.0, 60.0);
    d.backdrop_blur(pill, 30.0, 40.0, Color::hex(0x34304a).with_alpha(0.35));
}

/// Effect layers: blur-based glow, drop shadows of arbitrary shapes, color adjust,
/// content blur, group opacity, nesting and a backdrop inside a layer. Variant 1 pulses the
/// recolored glow (like the showcase logo).
fn effects(d: &mut DrawList, assets: &mut Assets, variant: u32) {
    let x0 = 920.0;
    label(d, vec2(x0, 344.0), "effect layers");

    // Neon: text and an icon with an additive glow over them.
    let neon = Rect::from_xywh(x0, 364.0, 380.0, 64.0);
    d.rect(neon, 10.0, Color::hex(0x121011));
    let content = Rect::from_xywh(x0 + 16.0, 376.0, 300.0, 40.0);
    d.push_effect(Effect {
        glow: Some(Glow { color: None, radius: 14.0, intensity: 1.6, over: true }),
        ..Effect::new(content)
    });
    d.icon(Rect::from_xywh(x0 + 22.0, 382.0, 28.0, 28.0), lucide(assets, "sparkles"), Color::hex(0xff7ad9));
    d.text(vec2(x0 + 60.0, 380.0), "Neon glow", FontId::UI_SEMIBOLD, 24.0, Color::hex(0x7ae0ff));
    d.pop_effect();
    // Recolored glow behind an icon.
    d.push_effect(Effect {
        glow: Some(Glow { color: Some(ORANGE), radius: if variant == 1 { 16.0 } else { 12.0 }, intensity: 1.2, over: false }),
        ..Effect::new(Rect::from_xywh(x0 + 320.0, 372.0, 48.0, 48.0))
    });
    d.icon(Rect::from_xywh(x0 + 328.0, 380.0, 32.0, 32.0), lucide(assets, "star"), TEXT);
    d.pop_effect();

    // Drop shadow from a non-rect shape: an icon, a circle and text.
    let row = 446.0;
    d.rect(Rect::from_xywh(x0, row, 380.0, 70.0), 10.0, Color::hex(0xd8d2cc));
    d.push_effect(Effect {
        shadow: Some(DropShadow { color: Color::BLACK.with_alpha(0.6), radius: 8.0, offset: vec2(3.0, 5.0) }),
        ..Effect::new(Rect::from_xywh(x0 + 10.0, row + 6.0, 360.0, 58.0))
    });
    d.rect(Rect::from_xywh(x0 + 18.0, row + 13.0, 44.0, 44.0), 22.0, ORANGE);
    d.icon(Rect::from_xywh(x0 + 76.0, row + 17.0, 36.0, 36.0), lucide(assets, "cloud"), BLUE);
    d.text(vec2(x0 + 126.0, row + 20.0), "Shadow of any shape", FontId::UI_SEMIBOLD, 20.0, Color::hex(0x3a2f2a));
    d.pop_effect();

    // Color adjust: the same mini scene, original / grayscale / hue-rotated + contrast.
    let row = 534.0;
    for (i, adjust) in [
        ColorAdjust::default(),
        ColorAdjust { saturation: 0.0, ..ColorAdjust::default() },
        ColorAdjust { hue: 2.0, contrast: 1.3, brightness: 1.1, ..ColorAdjust::default() },
    ]
    .into_iter()
    .enumerate()
    {
        let r = Rect::from_xywh(x0 + i as f32 * 128.0, row, 120.0, 70.0);
        d.push_effect(Effect { color: adjust, ..Effect::new(r) });
        d.rect(r, 8.0, Fill::linear(r.min, r.max, ORANGE, BLUE));
        d.rect(Rect::from_xywh(r.min.x + 12.0, r.min.y + 12.0, 46.0, 46.0), 23.0, GREEN);
        d.icon(Rect::from_xywh(r.min.x + 70.0, r.min.y + 20.0, 32.0, 32.0), lucide(assets, "heart"), Color::hex(0xff4060));
        d.pop_effect();
    }

    // Content blur, group opacity (layer) vs. cheap opacity (overlaps show through).
    let row = 622.0;
    d.push_effect(Effect { blur: 4.0, ..Effect::new(Rect::from_xywh(x0, row, 120.0, 70.0)) });
    d.rect(Rect::from_xywh(x0 + 4.0, row + 4.0, 112.0, 62.0), 8.0, NODE_BG);
    d.text(vec2(x0 + 14.0, row + 24.0), "Blurred", FontId::UI_SEMIBOLD, 18.0, TEXT);
    d.pop_effect();
    let circles = |d: &mut DrawList, x: f32| {
        d.rect(Rect::from_xywh(x, row + 6.0, 56.0, 56.0), 28.0, ORANGE);
        d.rect(Rect::from_xywh(x + 30.0, row + 6.0, 56.0, 56.0), 28.0, BLUE);
    };
    d.push_effect(Effect { opacity: 0.5, ..Effect::new(Rect::from_xywh(x0 + 130.0, row, 100.0, 70.0)) });
    circles(d, x0 + 136.0);
    d.pop_effect();
    d.push_opacity(0.5);
    circles(d, x0 + 250.0);
    d.pop_opacity();

    // Nested layers: a glowing card whose content has its own drop-shadowed icon, plus a
    // backdrop blur inside the layer.
    let row = 712.0;
    let card = Rect::from_xywh(x0 + 10.0, row, 360.0, 110.0);
    d.push_effect(Effect {
        glow: Some(Glow { color: Some(PURPLE), radius: 20.0, intensity: 0.9, over: false }),
        ..Effect::new(card)
    });
    d.rect(card, 12.0, Fill::linear(card.min, card.max, Color::hex(0x34304a), Color::hex(0x1f1c2c)));
    for i in 0..6 {
        d.rect(Rect::from_xywh(card.min.x + 150.0 + i as f32 * 30.0, row + 10.0, 14.0, 90.0), 3.0, if i % 2 == 0 { ORANGE } else { GREEN });
    }
    let frosted = Rect::from_xywh(card.min.x + 160.0, row + 30.0, 180.0, 50.0);
    d.backdrop_blur(frosted, 10.0, 10.0, Color::WHITE.with_alpha(0.1));
    d.text(vec2(frosted.min.x + 12.0, frosted.min.y + 14.0), "backdrop in a layer", FontId::UI, 14.0, TEXT);
    d.push_effect(Effect {
        shadow: Some(DropShadow { color: Color::BLACK.with_alpha(0.8), radius: 6.0, offset: vec2(0.0, 4.0) }),
        ..Effect::new(Rect::from_xywh(card.min.x + 16.0, row + 20.0, 120.0, 70.0))
    });
    d.icon(Rect::from_xywh(card.min.x + 24.0, row + 30.0, 40.0, 40.0), lucide(assets, "workflow"), TEXT);
    d.text(vec2(card.min.x + 70.0, row + 40.0), "Nested", FontId::UI_SEMIBOLD, 16.0, TEXT);
    d.pop_effect();
    d.pop_effect();
}

fn node(d: &mut DrawList, assets: &mut Assets, r: Rect, header: Color, title: &str, model: &str, selected: bool) {
    if selected {
        d.glow(r, 8.0, ORANGE.with_alpha(0.55), 14.0);
    }
    d.shadow(r, 8.0, Color::BLACK.with_alpha(0.55), 20.0, 0.0, vec2(0.0, 6.0));
    d.rect(r, 8.0, NODE_BG);
    let (head, body) = r.split_top(30.0);
    d.rect(head, Corners::top(8.0), Fill::linear(head.min, vec2(head.min.x, head.max.y), header.lerp(Color::WHITE, 0.06), header));
    d.rect(Rect::from_min_size(body.min, vec2(body.width(), 1.0)), 0.0, BORDER);
    d.rect_bordered(r, 8.0, Color::TRANSPARENT, 1.0, if selected { ORANGE } else { BORDER });
    let lh = assets.fonts.line_height(FontId::UI_SEMIBOLD, 14.0);
    d.icon(Rect::from_xywh(head.min.x + 10.0, head.center().y - 8.0, 16.0, 16.0), lucide(assets, "bot"), TEXT);
    d.text(vec2(head.min.x + 32.0, head.center().y - lh * 0.5), title, FontId::UI_SEMIBOLD, 14.0, TEXT);
    d.text(vec2(body.min.x + 12.0, body.min.y + 12.0), "Model", FontId::UI, 13.0, MUTED);
    let field = Rect::from_xywh(body.min.x + 12.0, body.min.y + 32.0, body.width() - 24.0, 26.0);
    d.rect(field, 5.0, PANEL_BG);
    d.inner_shadow(field, 5.0, Color::BLACK.with_alpha(0.5), 4.0, 0.0, vec2(0.0, 1.0));
    d.rect_bordered(field, 5.0, Color::TRANSPARENT, 1.0, BORDER);
    d.text(vec2(field.min.x + 8.0, field.min.y + 5.0), model, FontId::MONO, 13.0, TEXT);
    d.icon(Rect::from_xywh(field.max.x - 20.0, field.min.y + 5.0, 16.0, 16.0), lucide(assets, "chevron-down"), MUTED);
    for (p, c) in [(vec2(r.max.x, r.min.y + 50.0), BLUE), (vec2(r.min.x, r.min.y + 50.0), GREEN)] {
        d.rect_bordered(Rect::from_center_size(p, vec2(12.0, 12.0)), 6.0, c, 2.0, NODE_BG);
    }
}

fn lucide(assets: &Assets, name: &str) -> plumeui::IconId {
    assets.icons.get(name).unwrap_or_else(|| panic!("no lucide icon {name}"))
}

fn label(d: &mut DrawList, pos: Vec2, text: &str) {
    d.text(pos, text, FontId::UI, 12.0, MUTED);
}

fn centered_text(d: &mut DrawList, assets: &mut Assets, r: Rect, text: &str, font: FontId, size: f32, color: Color) {
    let width = assets.fonts.measure(text, font, size).x;
    let lh = assets.fonts.line_height(font, size);
    d.text(vec2(r.center().x - width * 0.5, r.center().y - lh * 0.5), text, font, size, color);
}

fn read_back(device: &wgpu::Device, queue: &wgpu::Queue, target: &wgpu::Texture) -> Vec<u8> {
    let (width, height) = (target.width(), target.height());
    let row = width * 4;
    let padded_row = row.next_multiple_of(wgpu::COPY_BYTES_PER_ROW_ALIGNMENT);
    let buffer = device.create_buffer(&wgpu::BufferDescriptor {
        label: Some("readback"),
        size: (padded_row * height) as u64,
        usage: wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ,
        mapped_at_creation: false,
    });
    let mut encoder = device.create_command_encoder(&wgpu::CommandEncoderDescriptor::default());
    encoder.copy_texture_to_buffer(
        wgpu::TexelCopyTextureInfo { texture: target, mip_level: 0, origin: wgpu::Origin3d::ZERO, aspect: wgpu::TextureAspect::All },
        wgpu::TexelCopyBufferInfo {
            buffer: &buffer,
            layout: wgpu::TexelCopyBufferLayout { offset: 0, bytes_per_row: Some(padded_row), rows_per_image: Some(height) },
        },
        wgpu::Extent3d { width, height, depth_or_array_layers: 1 },
    );
    queue.submit([encoder.finish()]);
    buffer.map_async(wgpu::MapMode::Read, .., |r| r.expect("map failed"));
    device.poll(wgpu::PollType::wait_indefinitely()).expect("poll failed");
    let data = buffer.get_mapped_range(..).expect("mapped range");
    let mut pixels = Vec::with_capacity((row * height) as usize);
    for y in 0..height {
        let start = (y * padded_row) as usize;
        pixels.extend_from_slice(&data[start..start + row as usize]);
    }
    pixels
}

fn write_png(path: &str, width: u32, height: u32, rgba: &[u8]) {
    let file = std::io::BufWriter::new(std::fs::File::create(path).expect("create png"));
    let mut encoder = png::Encoder::new(file, width, height);
    encoder.set_color(png::ColorType::Rgba);
    encoder.set_depth(png::BitDepth::Eight);
    encoder.set_source_srgb(png::SrgbRenderingIntent::Perceptual);
    encoder.write_header().expect("png header").write_image_data(rgba).expect("png data");
}
