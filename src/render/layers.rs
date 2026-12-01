//! Pool of offscreen textures for effect layers.
//!
//! A texture is taken when a layer opens and given back when it closes, so sequential layers
//! of a frame reuse one texture and only nested layers need more. Textures persist across
//! frames (sizes are rounded up so small size changes don't reallocate) and each comes with
//! its bind group, created once.

use super::blur::texture_bind_group;

struct LayerTexture {
    texture: wgpu::Texture,
    view: wgpu::TextureView,
    bind_group: wgpu::BindGroup,
    size: (u32, u32),
    format: wgpu::TextureFormat,
    busy: bool,
}

#[derive(Default)]
pub(crate) struct LayerPool {
    entries: Vec<LayerTexture>,
}

/// Most idle textures kept; beyond that the smallest idle one is replaced instead of adding more.
const MAX_ENTRIES: usize = 8;

impl LayerPool {
    /// A free texture of at least `w`×`h`, created if needed. Returns its slot.
    pub fn acquire(
        &mut self,
        device: &wgpu::Device,
        layout: &wgpu::BindGroupLayout,
        sampler: &wgpu::Sampler,
        format: wgpu::TextureFormat,
        w: u32,
        h: u32,
    ) -> usize {
        // Smallest idle texture that fits.
        let fit = self
            .entries
            .iter()
            .enumerate()
            .filter(|(_, e)| !e.busy && e.format == format && e.size.0 >= w && e.size.1 >= h)
            .min_by_key(|(_, e)| e.size.0 as u64 * e.size.1 as u64)
            .map(|(i, _)| i);
        if let Some(i) = fit {
            self.entries[i].busy = true;
            return i;
        }

        let size = (w.next_multiple_of(128), h.next_multiple_of(128));
        let texture = device.create_texture(&wgpu::TextureDescriptor {
            label: Some("plume effect layer"),
            size: wgpu::Extent3d { width: size.0, height: size.1, depth_or_array_layers: 1 },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format,
            // COPY_SRC: backdrop blurs inside the layer copy from it.
            usage: wgpu::TextureUsages::RENDER_ATTACHMENT
                | wgpu::TextureUsages::TEXTURE_BINDING
                | wgpu::TextureUsages::COPY_SRC,
            view_formats: &[],
        });
        let view = texture.create_view(&wgpu::TextureViewDescriptor::default());
        let bind_group = texture_bind_group(device, layout, &view, sampler);
        let entry = LayerTexture { texture, view, bind_group, size, format, busy: true };

        if self.entries.len() >= MAX_ENTRIES {
            // Replace the smallest idle texture (a smaller one can't have fit).
            if let Some(i) = self
                .entries
                .iter()
                .enumerate()
                .filter(|(_, e)| !e.busy)
                .min_by_key(|(_, e)| e.size.0 as u64 * e.size.1 as u64)
                .map(|(i, _)| i)
            {
                self.entries[i] = entry;
                return i;
            }
        }
        self.entries.push(entry);
        self.entries.len() - 1
    }

    pub fn release(&mut self, slot: usize) {
        self.entries[slot].busy = false;
    }

    pub fn size(&self, slot: usize) -> (u32, u32) {
        self.entries[slot].size
    }

    pub fn bind_group(&self, slot: usize) -> &wgpu::BindGroup {
        &self.entries[slot].bind_group
    }

    pub fn target(&self, slot: usize) -> (&wgpu::Texture, &wgpu::TextureView) {
        (&self.entries[slot].texture, &self.entries[slot].view)
    }
}
