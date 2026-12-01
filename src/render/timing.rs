//! Optional GPU timing with timestamp queries (needs `Features::TIMESTAMP_QUERY`).
//!
//! Every pass of the paint part writes its own begin and end timestamps, tagged with a
//! [`PassKind`]; painting spans from the first pass's begin to the last pass's end (an empty
//! marker pass ends it instead when the passes outgrow the query set). The present copy, which
//! is submitted separately after the shell acquired its swapchain image (the gap between the
//! two submits is not counted), is bracketed by empty passes on a 1x1 texture writing
//! timestamps 0 and 1. All of them are resolved and copied into one of a few small readback
//! buffers that are mapped asynchronously, so reading a result never stalls: the reported
//! times are of the latest finished frame, typically one or two frames behind.

use std::sync::atomic::{AtomicU8, Ordering};
use std::sync::Arc;
use std::time::Duration;

use super::GpuPasses;

const IDLE: u8 = 0;
const PENDING: u8 = 1;
const READY: u8 = 2;
/// Readback buffers in flight; when all are pending a frame simply isn't timed.
const RING: usize = 3;
/// Timestamps per frame: the two present markers, then a begin/end pair per timed pass.
const CAPACITY: u32 = 128;
const SIZE: u64 = CAPACITY as u64 * 8;
/// First timestamp index of the timed passes.
const PASSES: u32 = 2;

/// What a timed pass does, for the per-pass breakdown.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum PassKind {
    /// Ui instances (and composites) painted into the canvas / target.
    Main,
    /// Backdrop blur down/up-sample passes.
    Backdrop,
    /// Effect layer content and its blur passes.
    Layer,
}

struct Readback {
    buffer: wgpu::Buffer,
    state: Arc<AtomicU8>,
    /// Kind of each pass pair (timestamps `PASSES + 2i`, `PASSES + 1 + 2i`) recorded into this buffer.
    kinds: Vec<PassKind>,
    /// Timestamp index of the buffer's first entry: 0, or `PASSES` for a frame without a present part.
    first: u32,
    /// Index of the paint end marker, when there is one.
    paint_end: Option<u32>,
}

pub(crate) struct GpuTimer {
    query_set: wgpu::QuerySet,
    resolve: wgpu::Buffer,
    ring: [Readback; RING],
    /// Target of the bracketing empty passes.
    marker: wgpu::TextureView,
    /// Readback buffer the current frame copies into (`None`: all busy, not timed).
    current: Option<usize>,
    /// Pass kinds of the frame being recorded.
    kinds: Vec<PassKind>,
    in_frame: bool,
    /// The paint part ended; the present part follows.
    paused: bool,
    /// A pass of this frame found the query set full: painting ends with a marker pass.
    overflow: bool,
    /// Index of that marker, once written.
    paint_end: Option<u32>,
    period_ns: f64,
    pub last: Option<GpuPasses>,
}

impl GpuTimer {
    /// `None` when the device lacks `TIMESTAMP_QUERY`.
    pub fn new(device: &wgpu::Device, queue: &wgpu::Queue) -> Option<GpuTimer> {
        if !device.features().contains(wgpu::Features::TIMESTAMP_QUERY) {
            return None;
        }
        let query_set = device.create_query_set(&wgpu::QuerySetDescriptor {
            label: Some("plume gpu timer"),
            ty: wgpu::QueryType::Timestamp,
            count: CAPACITY,
        });
        let resolve = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("plume gpu timer resolve"),
            size: SIZE,
            usage: wgpu::BufferUsages::QUERY_RESOLVE | wgpu::BufferUsages::COPY_SRC,
            mapped_at_creation: false,
        });
        let ring = std::array::from_fn(|_| Readback {
            buffer: device.create_buffer(&wgpu::BufferDescriptor {
                label: Some("plume gpu timer readback"),
                size: SIZE,
                usage: wgpu::BufferUsages::MAP_READ | wgpu::BufferUsages::COPY_DST,
                mapped_at_creation: false,
            }),
            state: Arc::new(AtomicU8::new(IDLE)),
            kinds: Vec::new(),
            first: 0,
            paint_end: None,
        });
        let marker = device
            .create_texture(&wgpu::TextureDescriptor {
                label: Some("plume gpu timer marker"),
                size: wgpu::Extent3d { width: 1, height: 1, depth_or_array_layers: 1 },
                mip_level_count: 1,
                sample_count: 1,
                dimension: wgpu::TextureDimension::D2,
                format: wgpu::TextureFormat::R8Unorm,
                usage: wgpu::TextureUsages::RENDER_ATTACHMENT,
                view_formats: &[],
            })
            .create_view(&wgpu::TextureViewDescriptor::default());
        Some(GpuTimer {
            query_set,
            resolve,
            ring,
            marker,
            current: None,
            kinds: Vec::new(),
            in_frame: false,
            paused: false,
            overflow: false,
            paint_end: None,
            period_ns: queue.get_timestamp_period() as f64,
            last: None,
        })
    }

    /// Picks up finished readbacks and chooses the buffer for this frame.
    pub fn begin_frame(&mut self, device: &wgpu::Device) {
        // Drives map callbacks without blocking.
        let _ = device.poll(wgpu::PollType::Poll);
        for r in &mut self.ring {
            if r.state.load(Ordering::Acquire) != READY {
                continue;
            }
            if let Ok(view) = r.buffer.get_mapped_range(..) {
                let t: &[u64] = bytemuck::cast_slice(&view);
                let at = |i: u32| t[(i - r.first) as usize];
                let ns = |a: u64, b: u64| Duration::from_nanos((b.saturating_sub(a) as f64 * self.period_ns) as u64);
                let timed = r.kinds.len() as u32;
                if timed > 0 {
                    let start = at(PASSES);
                    let end = r.paint_end.map_or_else(|| (0..timed).map(|i| at(PASSES + 1 + 2 * i)).max().unwrap_or(start), at);
                    let has_present = r.first == 0;
                    if end >= start && (!has_present || at(1) >= at(0)) {
                        let present = if has_present { ns(at(0), at(1)) } else { Duration::ZERO };
                        let mut passes = GpuPasses { total: ns(start, end) + present, present, ..GpuPasses::default() };
                        for (i, kind) in r.kinds.iter().enumerate() {
                            let b = PASSES + 2 * i as u32;
                            let d = ns(at(b), at(b + 1));
                            match kind {
                                PassKind::Main => passes.main += d,
                                PassKind::Backdrop => passes.backdrop += d,
                                PassKind::Layer => passes.layers += d,
                            }
                            passes.passes += 1;
                        }
                        self.last = Some(passes);
                    }
                }
            }
            r.buffer.unmap();
            r.state.store(IDLE, Ordering::Release);
        }
        self.current = self.ring.iter().position(|r| r.state.load(Ordering::Acquire) == IDLE);
        self.kinds.clear();
        self.in_frame = true;
        self.paused = false;
        self.overflow = false;
        self.paint_end = None;
    }

    /// Ends the paint part of the frame (its encoder is submitted before the present part).
    pub fn pause(&mut self, encoder: &mut wgpu::CommandEncoder) {
        if self.in_frame && !self.paused {
            self.paused = true;
            self.end_paint(encoder);
        }
    }

    /// Starts the present part of the frame. No-op unless [`pause`](GpuTimer::pause)d.
    pub fn resume(&mut self, encoder: &mut wgpu::CommandEncoder) {
        if self.in_frame && self.paused {
            self.marker_pass(encoder, Some(0), None);
        }
    }

    /// Begin/end timestamp writes for a pass of `kind`, while there is room in the query set.
    pub fn pass(&mut self, kind: PassKind) -> Option<wgpu::RenderPassTimestampWrites<'_>> {
        if !self.in_frame || self.paused {
            return None;
        }
        let base = PASSES + 2 * self.kinds.len() as u32;
        // One timestamp stays free for the paint end marker.
        if base + 3 > CAPACITY {
            self.overflow = true;
            return None;
        }
        self.kinds.push(kind);
        Some(wgpu::RenderPassTimestampWrites {
            query_set: &self.query_set,
            beginning_of_pass_write_index: Some(base),
            end_of_pass_write_index: Some(base + 1),
        })
    }

    /// Records the end timestamp and copies the results out. No-op outside a frame.
    pub fn end_frame(&mut self, encoder: &mut wgpu::CommandEncoder) {
        if !self.in_frame {
            return;
        }
        self.in_frame = false;
        let first = if self.paused {
            self.marker_pass(encoder, None, Some(1));
            0
        } else {
            // No present part: only the paint timestamps.
            self.end_paint(encoder);
            PASSES
        };
        let count = PASSES + 2 * self.kinds.len() as u32 + self.paint_end.is_some() as u32;
        if count == first {
            self.current = None;
            return;
        }
        encoder.resolve_query_set(&self.query_set, first..count, &self.resolve, 0);
        if let Some(i) = self.current {
            encoder.copy_buffer_to_buffer(&self.resolve, 0, &self.ring[i].buffer, 0, (count - first) as u64 * 8);
            let r = &mut self.ring[i];
            r.kinds.clone_from(&self.kinds);
            r.first = first;
            r.paint_end = self.paint_end;
        }
    }

    /// Starts mapping this frame's readback; call after the submit that ended the frame.
    pub fn after_submit(&mut self) {
        let Some(i) = self.current.take() else {
            return;
        };
        let r = &self.ring[i];
        r.state.store(PENDING, Ordering::Release);
        let state = r.state.clone();
        r.buffer.map_async(wgpu::MapMode::Read, .., move |result| {
            state.store(if result.is_ok() { READY } else { IDLE }, Ordering::Release);
        });
    }

    /// Ends painting with a marker when the passes ran out of timestamps.
    fn end_paint(&mut self, encoder: &mut wgpu::CommandEncoder) {
        if self.overflow {
            let i = PASSES + 2 * self.kinds.len() as u32;
            self.marker_pass(encoder, None, Some(i));
            self.paint_end = Some(i);
        }
    }

    fn marker_pass(&self, encoder: &mut wgpu::CommandEncoder, begin: Option<u32>, end: Option<u32>) {
        drop(encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
            label: super::frame_label("plume gpu timer marker"),
            color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                view: &self.marker,
                depth_slice: None,
                resolve_target: None,
                ops: wgpu::Operations { load: wgpu::LoadOp::Load, store: wgpu::StoreOp::Store },
            })],
            timestamp_writes: Some(wgpu::RenderPassTimestampWrites {
                query_set: &self.query_set,
                beginning_of_pass_write_index: begin,
                end_of_pass_write_index: end,
            }),
            ..Default::default()
        }));
    }
}
