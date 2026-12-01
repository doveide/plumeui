//! GPU copies of [`Images`]: uploaded lazily on first use and again only when an image's
//! generation changes, each with a full mip chain (so downscaled thumbnails don't alias)
//! and its bind group, created once per upload.

use super::{texture_entry, Blending};
use crate::assets::{ImageData, ImageId, Images};

struct GpuImage {
    texture: wgpu::Texture,
    bind_group: wgpu::BindGroup,
    size: (u32, u32),
    generation: u64,
}

pub(crate) struct ImageCache {
    layout: wgpu::BindGroupLayout,
    /// Indexed by `ImageId`.
    entries: Vec<Option<GpuImage>>,
    /// Bound when a batch samples no image.
    dummy: wgpu::BindGroup,
    /// Reused mip generation buffers.
    mip_a: Vec<u8>,
    mip_b: Vec<u8>,
    /// The texture format: images sample in the space colors blend in.
    format: wgpu::TextureFormat,
}

/// The image bind group (the ui pipeline's group 1): the sampled image.
pub(crate) const IMAGE_LAYOUT: [wgpu::BindGroupLayoutEntry; 1] = [texture_entry(0)];

impl ImageCache {
    pub fn new(device: &wgpu::Device, queue: &wgpu::Queue, blending: Blending) -> ImageCache {
        // sRGB textures sample (and filter) in linear space; plain ones keep the sRGB values.
        let format = match blending {
            Blending::Linear => wgpu::TextureFormat::Rgba8UnormSrgb,
            Blending::Srgb => wgpu::TextureFormat::Rgba8Unorm,
        };
        let layout =
            device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor { label: Some("plume image"), entries: &IMAGE_LAYOUT });
        let (texture, dummy) = create_image(device, &layout, format, 1, 1, 1);
        queue.write_texture(
            texture.as_image_copy(),
            &[255; 4],
            wgpu::TexelCopyBufferLayout { offset: 0, bytes_per_row: Some(4), rows_per_image: None },
            wgpu::Extent3d { width: 1, height: 1, depth_or_array_layers: 1 },
        );
        ImageCache { layout, entries: Vec::new(), dummy, mip_a: Vec::new(), mip_b: Vec::new(), format }
    }

    pub fn layout(&self) -> &wgpu::BindGroupLayout {
        &self.layout
    }

    /// Uploads `id` if it isn't on the GPU yet or changed since.
    pub fn prepare(&mut self, device: &wgpu::Device, queue: &wgpu::Queue, images: &Images, id: ImageId) {
        let Some(data) = images.get(id) else {
            return;
        };
        let index = id.0 as usize;
        if self.entries.len() <= index {
            self.entries.resize_with(index + 1, || None);
        }
        if self.entries[index].as_ref().is_some_and(|e| e.generation == data.generation) {
            return;
        }
        let (w, h) = (data.width.max(1), data.height.max(1));
        let levels = 32 - w.max(h).leading_zeros();
        if self.entries[index].as_ref().is_none_or(|e| e.size != (w, h)) {
            let (texture, bind_group) = create_image(device, &self.layout, self.format, w, h, levels);
            self.entries[index] = Some(GpuImage { texture, bind_group, size: (w, h), generation: 0 });
        }
        let entry = self.entries[index].as_mut().unwrap();
        upload_mips(queue, &entry.texture, data, levels, &mut self.mip_a, &mut self.mip_b);
        entry.generation = data.generation;
    }

    pub fn bind_group(&self, id: Option<ImageId>) -> &wgpu::BindGroup {
        id.and_then(|id| self.entries.get(id.0 as usize))
            .and_then(|e| e.as_ref())
            .map_or(&self.dummy, |e| &e.bind_group)
    }
}

fn create_image(
    device: &wgpu::Device,
    layout: &wgpu::BindGroupLayout,
    format: wgpu::TextureFormat,
    w: u32,
    h: u32,
    levels: u32,
) -> (wgpu::Texture, wgpu::BindGroup) {
    let texture = device.create_texture(&wgpu::TextureDescriptor {
        label: Some("plume image"),
        size: wgpu::Extent3d { width: w, height: h, depth_or_array_layers: 1 },
        mip_level_count: levels,
        sample_count: 1,
        dimension: wgpu::TextureDimension::D2,
        format,
        usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST,
        view_formats: &[],
    });
    let view = texture.create_view(&wgpu::TextureViewDescriptor::default());
    let bind_group = device.create_bind_group(&wgpu::BindGroupDescriptor {
        label: Some("plume image"),
        layout,
        entries: &[wgpu::BindGroupEntry { binding: 0, resource: wgpu::BindingResource::TextureView(&view) }],
    });
    (texture, bind_group)
}

/// Writes level 0 and box-filtered smaller levels. Colors are averaged weighted by alpha so
/// transparent texels don't darken edges.
fn upload_mips(queue: &wgpu::Queue, texture: &wgpu::Texture, data: &ImageData, levels: u32, a: &mut Vec<u8>, b: &mut Vec<u8>) {
    let (mut w, mut h) = (data.width.max(1), data.height.max(1));
    let write = |level: u32, w: u32, h: u32, pixels: &[u8]| {
        queue.write_texture(
            wgpu::TexelCopyTextureInfo { texture, mip_level: level, origin: wgpu::Origin3d::ZERO, aspect: wgpu::TextureAspect::All },
            pixels,
            wgpu::TexelCopyBufferLayout { offset: 0, bytes_per_row: Some(w * 4), rows_per_image: Some(h) },
            wgpu::Extent3d { width: w, height: h, depth_or_array_layers: 1 },
        );
    };
    write(0, w, h, &data.pixels);
    a.clear();
    a.extend_from_slice(&data.pixels);
    for level in 1..levels {
        let (nw, nh) = ((w / 2).max(1), (h / 2).max(1));
        b.clear();
        b.resize((nw * nh * 4) as usize, 0);
        for y in 0..nh {
            for x in 0..nw {
                let mut sum = [0u32; 4];
                for (dx, dy) in [(0, 0), (1, 0), (0, 1), (1, 1)] {
                    let sx = (2 * x + dx).min(w - 1);
                    let sy = (2 * y + dy).min(h - 1);
                    let i = ((sy * w + sx) * 4) as usize;
                    let alpha = a[i + 3] as u32;
                    for c in 0..3 {
                        sum[c] += a[i + c] as u32 * alpha;
                    }
                    sum[3] += alpha;
                }
                let o = ((y * nw + x) * 4) as usize;
                for c in 0..3 {
                    b[o + c] = (sum[c] + sum[3] / 2).checked_div(sum[3]).unwrap_or(0) as u8;
                }
                b[o + 3] = ((sum[3] + 2) / 4) as u8;
            }
        }
        write(level, nw, nh, b);
        std::mem::swap(a, b);
        (w, h) = (nw, nh);
    }
}
