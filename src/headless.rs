//! Rendering an [`App`] without a window: one settled frame to RGBA pixels or a PNG file.
//!
//! For screenshots in docs, visual checks against a design, and golden-image tests.
//! The frame is built exactly as the windowed shell builds it, with no pointer over the
//! window unless input is scripted ([`render_with`]), and repeated (60 frames per
//! simulated second) until animations settle.

use std::error::Error;
use std::path::Path;

use crate::app::App;
use crate::assets::Assets;
use crate::geom::{vec2, Color};
use crate::input::{Event, FrameInput};
use crate::render::{Blending, Renderer};
use crate::ui;

/// The format the frame is rendered in: sRGB values either way (blending in linear light,
/// the hardware encodes on write; blending in sRGB, the values are written as they are).
fn format(blending: Blending) -> wgpu::TextureFormat {
    match blending {
        Blending::Linear => wgpu::TextureFormat::Rgba8UnormSrgb,
        Blending::Srgb => wgpu::TextureFormat::Rgba8Unorm,
    }
}

/// Upper bound on frames simulated while waiting for animations to settle (5 s at 60 fps).
const MAX_FRAMES: u32 = 300;

/// Pixels of a rendered frame: `width * height` RGBA8 (sRGB), rows top to bottom.
pub struct Image {
    /// Width in physical px.
    pub width: u32,
    /// Height in physical px.
    pub height: u32,
    /// `width * height` RGBA8 pixels.
    pub rgba: Vec<u8>,
}

/// Initializes `app` (fonts, icons, images), builds its UI at `size` logical px and
/// `scale` physical px per logical px until nothing animates, and renders that frame.
pub fn render(app: &mut impl App, size: (f32, f32), scale: f32, clear: Color) -> Result<Image, Box<dyn Error>> {
    render_at(app, size, scale, clear, None)
}

/// [`render`], stopping at `at` seconds in when given: a frame in the middle of a motion.
pub fn render_at(app: &mut impl App, size: (f32, f32), scale: f32, clear: Color, at: Option<f32>) -> Result<Image, Box<dyn Error>> {
    render_with(app, size, scale, clear, at, &[])
}

/// [`render_at`] with scripted input: `input[i]`, the events of one frame, arrives at frame
/// `i + 1` (after a first frame laid out without input). The frame rendered is the settled
/// one after the last (or the one at `at`, when it comes later).
pub fn render_with(
    app: &mut impl App,
    size: (f32, f32),
    scale: f32,
    clear: Color,
    at: Option<f32>,
    input: &[Vec<Event>],
) -> Result<Image, Box<dyn Error>> {
    let (device, queue) = pollster::block_on(create_device())?;
    let mut assets = Assets::new();
    app.init(&mut assets);

    let mut context = ui::Context::new();
    let dt = 1.0 / 60.0;
    let mut frame: u32 = 0;
    // The modifiers held, as the input's `Event::Modifiers` last said.
    let mut held = crate::input::Modifiers::default();
    let mut ui_times = Vec::new();
    let output = loop {
        let time = frame as f32 * dt;
        let events: Vec<Event> = frame.checked_sub(1).and_then(|i| input.get(i as usize)).cloned().unwrap_or_default();
        if let Some(Event::Modifiers(now)) = events.iter().rev().find(|e| matches!(e, Event::Modifiers(_))) {
            held = *now;
        }
        let input_left = (frame as usize) <= input.len();
        let frame_input = FrameInput {
            screen_size: vec2(size.0, size.1),
            scale_factor: scale,
            time: f64::from(time),
            dt,
            modifiers: held,
            events,
            ..FrameInput::default()
        };
        app.prepare(&mut assets);
        let started = std::time::Instant::now();
        let output = context.run(frame_input, &mut assets.fonts, |ui| app.ui(ui));
        ui_times.push(started.elapsed());
        frame += 1;
        let done = !input_left && at.map_or(!output.repaint, |at| time + dt * 0.5 >= at);
        if done || frame >= MAX_FRAMES {
            break output;
        }
        context.recycle(output.draw_list);
    };
    // PLUME_STATS: what building the UI took a frame (the slowest, the middle one).
    if std::env::var_os("PLUME_STATS").is_some() && !ui_times.is_empty() {
        let mut sorted = ui_times.clone();
        sorted.sort();
        eprintln!("plume: {} frames built, ui median {:?}, slowest {:?}, first {:?}", sorted.len(), sorted[sorted.len() / 2], sorted[sorted.len() - 1], ui_times[0]);
    }

    let (width, height) = ((size.0 * scale).round() as u32, (size.1 * scale).round() as u32);
    let target = device.create_texture(&wgpu::TextureDescriptor {
        label: Some("plume headless target"),
        size: wgpu::Extent3d { width, height, depth_or_array_layers: 1 },
        mip_level_count: 1,
        sample_count: 1,
        dimension: wgpu::TextureDimension::D2,
        format: format(app.blending()),
        usage: Renderer::TARGET_USAGE | wgpu::TextureUsages::COPY_SRC,
        view_formats: &[],
    });
    let mut renderer = Renderer::with_blending(&device, &queue, format(app.blending()), app.blending());
    renderer.render(&device, &queue, &target, &output.draw_list, &mut assets, scale, clear);
    // PLUME_STATS: what painting the whole frame again costs (CPU and GPU), as a window
    // repainting all of it each frame would pay.
    if std::env::var_os("PLUME_STATS").is_some() {
        let timed = renderer.set_gpu_timing(&device, &queue, true);
        let mut cpu = Vec::new();
        for _ in 0..30 {
            renderer.invalidate();
            renderer.render(&device, &queue, &target, &output.draw_list, &mut assets, scale, clear);
            device.poll(wgpu::PollType::wait_indefinitely())?;
            cpu.push(renderer.stats().cpu_time);
        }
        cpu.sort();
        let st = renderer.stats();
        eprintln!(
            "plume: full repaint cpu median {:?} (build {:?}), gpu {:?} {:?}, {} draws, {} instances, {} blurs, {} layers{}",
            cpu[cpu.len() / 2], st.build_time, st.gpu_time, st.gpu_passes, st.draw_calls, st.instances, st.blurs, st.layers,
            if timed { "" } else { " (no gpu timing)" }
        );
    }
    let rgba = read_back(&device, &queue, &target)?;
    Ok(Image { width, height, rgba })
}

/// [`render`] and write the frame to a PNG file at `path`.
pub fn snapshot(app: &mut impl App, size: (f32, f32), scale: f32, clear: Color, path: impl AsRef<Path>) -> Result<(), Box<dyn Error>> {
    snapshot_at(app, size, scale, clear, None, path)
}

/// [`render_at`] and write the frame to a PNG file at `path`.
pub fn snapshot_at(
    app: &mut impl App,
    size: (f32, f32),
    scale: f32,
    clear: Color,
    at: Option<f32>,
    path: impl AsRef<Path>,
) -> Result<(), Box<dyn Error>> {
    snapshot_with(app, size, scale, clear, at, &[], path)
}

/// [`render_with`] and write the frame to a PNG file at `path`.
pub fn snapshot_with(
    app: &mut impl App,
    size: (f32, f32),
    scale: f32,
    clear: Color,
    at: Option<f32>,
    input: &[Vec<Event>],
    path: impl AsRef<Path>,
) -> Result<(), Box<dyn Error>> {
    let image = render_with(app, size, scale, clear, at, input)?;
    let file = std::io::BufWriter::new(std::fs::File::create(path)?);
    let mut encoder = png::Encoder::new(file, image.width, image.height);
    encoder.set_color(png::ColorType::Rgba);
    encoder.set_depth(png::BitDepth::Eight);
    encoder.set_source_srgb(png::SrgbRenderingIntent::Perceptual);
    // Each row filtered the way that packs best, then deflated hard: UI frames (flat fills,
    // text) come out about half the size they would with the defaults.
    encoder.set_adaptive_filter(png::AdaptiveFilterType::Adaptive);
    encoder.set_compression(png::Compression::Best);
    encoder.write_header()?.write_image_data(&image.rgba)?;
    Ok(())
}

/// A device on the GPU and backend the app shell would draw with (DX12 and the integrated
/// GPU on Windows; see `app::first_backends` and `app::power_preference`), so frames come out
/// as a window shows them. Falls back to every backend (and so to a software adapter where
/// there's no GPU).
async fn create_device() -> Result<(wgpu::Device, wgpu::Queue), Box<dyn Error>> {
    // DX12 shaders compile while the GPU is picked (see `prepare_shaders`).
    crate::render::prepare_shaders();
    let instance = |backends: Option<wgpu::Backends>| {
        let mut desc = wgpu::InstanceDescriptor::new_without_display_handle();
        if let Some(backends) = backends {
            desc.backends = backends;
        }
        // As the app shell: no GPU checks of indirect draws (plume draws nothing indirectly),
        // which spares compiling their pipelines (WGPU_VALIDATION_INDIRECT_CALL=1 turns them on).
        desc.flags.remove(wgpu::InstanceFlags::VALIDATION_INDIRECT_CALL);
        wgpu::Instance::new(desc.with_env())
    };
    let options = wgpu::RequestAdapterOptions { power_preference: crate::app::power_preference(), ..Default::default() };
    let adapter = match instance(crate::app::first_backends()).request_adapter(&options).await {
        Ok(adapter) => adapter,
        Err(_) if crate::app::first_backends().is_some() => instance(None).request_adapter(&options).await?,
        Err(err) => return Err(err.into()),
    };
    Ok(adapter.request_device(&Renderer::device_descriptor(&adapter)).await?)
}

fn read_back(device: &wgpu::Device, queue: &wgpu::Queue, target: &wgpu::Texture) -> Result<Vec<u8>, Box<dyn Error>> {
    let (width, height) = (target.width(), target.height());
    let row = width * 4;
    let padded_row = row.next_multiple_of(wgpu::COPY_BYTES_PER_ROW_ALIGNMENT);
    let buffer = device.create_buffer(&wgpu::BufferDescriptor {
        label: Some("plume headless readback"),
        size: u64::from(padded_row * height),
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
    let (sender, receiver) = std::sync::mpsc::channel();
    buffer.map_async(wgpu::MapMode::Read, .., move |result| {
        let _ = sender.send(result);
    });
    device.poll(wgpu::PollType::wait_indefinitely())?;
    receiver.recv()??;
    let data = buffer.get_mapped_range(..)?;
    let mut pixels = Vec::with_capacity((row * height) as usize);
    for y in 0..height {
        let start = (y * padded_row) as usize;
        pixels.extend_from_slice(&data[start..start + row as usize]);
    }
    Ok(pixels)
}
