//! Icons (SVG, e.g. the bundled Lucide set) and images.
//!
//! Icons are parsed once on registration and rasterized lazily per (icon, physical size)
//! into an R8 coverage atlas, exactly like glyphs: the renderer tints the coverage at draw
//! time, so icons batch with text and shapes. Atlas validity follows the glyph atlas rules
//! (see [`crate::text`]): uvs become stale when [`Icons::atlas_epoch`] changes.

use std::collections::HashMap;

use resvg::{tiny_skia, usvg};

use crate::text::{Atlas, Fonts};

pub mod lucide;

/// Handle to an icon registered in [`Icons`].
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub struct IconId(pub u32);

/// Handle to an image registered in [`Images`].
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub struct ImageId(pub u32);

const INITIAL_ATLAS_SIZE: u32 = 512;
const MAX_ATLAS_SIZE: u32 = 4096;
/// Empty texels kept around every icon so linear filtering never bleeds a neighbour in.
const PAD: u32 = 1;

/// One rasterized size of an icon: its texel rect in the atlas.
#[derive(Clone, Copy)]
struct Slot {
    width: u32,
    height: u32,
    x: u32,
    y: u32,
}

struct Icon {
    tree: usvg::Tree,
    /// Rasterized sizes. Icons are drawn at a handful of sizes, so a linear scan beats hashing.
    slots: Vec<Slot>,
}

/// A row of the shelf packer: icons are placed left to right, each row has a fixed height.
struct Shelf {
    y: u32,
    height: u32,
    next_x: u32,
}

/// Monochrome vector icons. SVGs are parsed once on registration; each (icon, physical
/// size) is rasterized on demand into an R8 coverage atlas (like glyphs) and tinted
/// at draw time, so icons batch with text and shapes.
pub struct Icons {
    atlas: Atlas,
    icons: Vec<Icon>,
    names: HashMap<String, IconId>,
    shelves: Vec<Shelf>,
    /// Bumped when previously returned uvs become invalid (atlas grown or cleared).
    epoch: u64,
    /// Reused RGBA scratch buffer for rasterization.
    scratch: Vec<u8>,
}

impl Default for Icons {
    fn default() -> Self {
        Icons::new()
    }
}

impl Icons {
    /// No icons registered (see [`Icons::with_lucide`] for the bundled set).
    pub fn new() -> Icons {
        let size = INITIAL_ATLAS_SIZE;
        Icons {
            atlas: Atlas { width: size, height: size, pixels: vec![0; (size * size) as usize], generation: 1 },
            icons: Vec::new(),
            names: HashMap::new(),
            shelves: Vec::new(),
            epoch: 0,
            scratch: Vec::new(),
        }
    }

    /// Icons with every bundled Lucide icon (and the [`lucide::ALIASES`]) registered.
    pub fn with_lucide() -> Icons {
        let mut icons = Icons::new();
        for (name, svg) in lucide::LUCIDE {
            icons.add_svg(name, svg).unwrap_or_else(|e| panic!("bundled lucide icon {name}: {e}"));
        }
        for (alias, name) in lucide::ALIASES {
            let id = icons.get(name).expect("alias of a bundled icon");
            icons.alias(alias, id);
        }
        icons
    }

    /// Registers an SVG document (any viewBox; `currentColor` and explicit colors are all
    /// treated as coverage). Errors on unparsable SVG.
    ///
    /// Registering an existing name replaces that icon's drawing but keeps its id.
    pub fn add_svg(&mut self, name: &str, svg: &str) -> Result<IconId, String> {
        let tree = usvg::Tree::from_str(svg, &usvg::Options::default()).map_err(|e| e.to_string())?;
        if let Some(&id) = self.names.get(name) {
            // Old atlas texels are simply abandoned; uvs handed out earlier still point at
            // valid (old) pixels, so this needs no epoch bump.
            self.icons[id.0 as usize] = Icon { tree, slots: Vec::new() };
            return Ok(id);
        }
        let id = IconId(self.icons.len() as u32);
        self.icons.push(Icon { tree, slots: Vec::new() });
        self.names.insert(name.to_string(), id);
        Ok(id)
    }

    /// Reads and registers an SVG file.
    pub fn add_svg_file(&mut self, name: &str, path: impl AsRef<std::path::Path>) -> Result<IconId, String> {
        let path = path.as_ref();
        let svg = std::fs::read_to_string(path).map_err(|e| format!("{}: {e}", path.display()))?;
        self.add_svg(name, &svg)
    }

    /// Makes `alias` an additional name of `icon`.
    pub fn alias(&mut self, alias: &str, icon: IconId) {
        self.names.insert(alias.to_string(), icon);
    }

    /// Looks up an icon registered under `name`.
    pub fn get(&self, name: &str) -> Option<IconId> {
        self.names.get(name).copied()
    }

    /// Every registered name (including aliases), in no particular order.
    pub fn names(&self) -> impl Iterator<Item = &str> {
        self.names.keys().map(String::as_str)
    }

    /// Number of registered icons (aliases not counted).
    pub fn len(&self) -> usize {
        self.icons.len()
    }

    /// No icons registered.
    pub fn is_empty(&self) -> bool {
        self.icons.is_empty()
    }

    /// Rasterizes (or fetches from cache) `icon` at `width`×`height` physical px and
    /// returns its normalized atlas uv rect `[u0, v0, u1, v1]`; `None` for unknown ids
    /// or zero sizes. May grow/clear the atlas (see [`Icons::atlas_epoch`]).
    ///
    /// The SVG is scaled uniformly to fit the box and centered in it. The uv rect always
    /// spans exactly `width`×`height` texels, so drawing it on a pixel-aligned rect of that
    /// size samples 1:1.
    pub fn rasterize(&mut self, icon: IconId, width: u32, height: u32) -> Option<[f32; 4]> {
        let index = icon.0 as usize;
        if width == 0 || height == 0 || index >= self.icons.len() {
            return None;
        }
        if let Some(slot) = self.icons[index].slots.iter().find(|s| s.width == width && s.height == height) {
            return Some(self.uv(*slot));
        }
        let (x, y) = self.allocate(width, height)?;
        let slot = Slot { width, height, x, y };
        self.render(index, slot);
        self.icons[index].slots.push(slot);
        self.atlas.generation += 1;
        Some(self.uv(slot))
    }

    /// The coverage atlas icons are rasterized into (the renderer uploads it).
    pub fn atlas(&self) -> &Atlas {
        &self.atlas
    }

    /// Changes whenever previously returned uvs become invalid (atlas grown or cleared).
    pub fn atlas_epoch(&self) -> u64 {
        self.epoch
    }

    fn uv(&self, s: Slot) -> [f32; 4] {
        let (aw, ah) = (self.atlas.width as f32, self.atlas.height as f32);
        [s.x as f32 / aw, s.y as f32 / ah, (s.x + s.width) as f32 / aw, (s.y + s.height) as f32 / ah]
    }

    /// Renders icon `index` into the atlas texels of `slot`, keeping only the alpha channel.
    fn render(&mut self, index: usize, slot: Slot) {
        let (w, h) = (slot.width, slot.height);
        self.scratch.clear();
        self.scratch.resize((w * h * 4) as usize, 0);
        let mut pixmap = tiny_skia::PixmapMut::from_bytes(&mut self.scratch, w, h).expect("non-zero icon size");

        // usvg already maps the viewBox onto the document size; fit that size into the box
        // with a uniform scale and center it.
        let tree = &self.icons[index].tree;
        let size = tree.size();
        let scale = (w as f32 / size.width()).min(h as f32 / size.height());
        let tx = (w as f32 - size.width() * scale) * 0.5;
        let ty = (h as f32 - size.height() * scale) * 0.5;
        resvg::render(tree, tiny_skia::Transform::from_row(scale, 0.0, 0.0, scale, tx, ty), &mut pixmap);

        // Whatever the paint color (currentColor resolves to black), alpha is the coverage.
        let stride = self.atlas.width as usize;
        for row in 0..h as usize {
            let dst = (slot.y as usize + row) * stride + slot.x as usize;
            let src = &self.scratch[row * w as usize * 4..(row + 1) * w as usize * 4];
            for (d, px) in self.atlas.pixels[dst..dst + w as usize].iter_mut().zip(src.as_chunks::<4>().0) {
                *d = px[3];
            }
        }
    }

    /// Shelf packer: finds room for a `w`x`h` bitmap (plus padding), growing the atlas up to
    /// `MAX_ATLAS_SIZE` and, once at the maximum, clearing it as a last resort.
    fn allocate(&mut self, w: u32, h: u32) -> Option<(u32, u32)> {
        let (pw, ph) = (w + PAD, h + PAD);
        if pw + PAD > MAX_ATLAS_SIZE || ph + PAD > MAX_ATLAS_SIZE {
            return None;
        }
        let mut cleared = false;
        loop {
            // Best fit: the lowest existing shelf that is tall enough (but not wastefully tall).
            let width = self.atlas.width;
            let best = self
                .shelves
                .iter_mut()
                .filter(|s| s.height >= ph && s.height <= ph + ph / 2 + 2 && s.next_x + pw <= width)
                .min_by_key(|s| s.height);
            if let Some(s) = best {
                let pos = (s.next_x, s.y);
                s.next_x += pw;
                return Some(pos);
            }
            let next_y = self.shelves.last().map_or(PAD, |s| s.y + s.height);
            if next_y + ph <= self.atlas.height && PAD + pw <= width {
                self.shelves.push(Shelf { y: next_y, height: ph, next_x: PAD + pw });
                return Some((PAD, next_y));
            }
            if self.atlas.width < MAX_ATLAS_SIZE {
                self.grow();
            } else if !cleared {
                self.clear();
                cleared = true;
            } else {
                return None;
            }
        }
    }

    /// Doubles both atlas dimensions, keeping existing icons at the same texel positions.
    fn grow(&mut self) {
        let (old_w, old_h) = (self.atlas.width as usize, self.atlas.height as usize);
        let (new_w, new_h) = (old_w * 2, old_h * 2);
        let mut pixels = vec![0u8; new_w * new_h];
        for row in 0..old_h {
            pixels[row * new_w..row * new_w + old_w].copy_from_slice(&self.atlas.pixels[row * old_w..(row + 1) * old_w]);
        }
        self.atlas.pixels = pixels;
        self.atlas.width = new_w as u32;
        self.atlas.height = new_h as u32;
        self.atlas.generation += 1;
        self.epoch += 1;
    }

    /// Drops every rasterized icon; they are re-rasterized on demand.
    fn clear(&mut self) {
        self.atlas.pixels.fill(0);
        for icon in &mut self.icons {
            icon.slots.clear();
        }
        self.shelves.clear();
        self.atlas.generation += 1;
        self.epoch += 1;
    }
}

/// Decoded RGBA8 (non-premultiplied sRGB) image data.
pub struct ImageData {
    /// Width in px.
    pub width: u32,
    /// Height in px.
    pub height: u32,
    /// `width * height` RGBA8 pixels, rows top to bottom.
    pub pixels: Vec<u8>,
    /// Bumped when the pixels are replaced; the renderer re-uploads when it differs.
    pub generation: u64,
}

/// Full-color images. The renderer uploads each image to the GPU lazily on first use
/// and again only when its generation changes.
#[derive(Default)]
pub struct Images {
    /// Indexed by `ImageId`; `None` once removed (ids are never reused).
    images: Vec<Option<ImageData>>,
}

impl Images {
    /// No images.
    pub fn new() -> Images {
        Images { images: Vec::new() }
    }

    /// `pixels` is RGBA8, `width * height * 4` bytes. Panics on a length mismatch.
    pub fn add_rgba(&mut self, width: u32, height: u32, pixels: Vec<u8>) -> ImageId {
        check_len(width, height, &pixels);
        let id = ImageId(self.images.len() as u32);
        self.images.push(Some(ImageData { width, height, pixels, generation: 1 }));
        id
    }

    /// Decodes a PNG file's bytes (any color type and bit depth; converted to RGBA8).
    pub fn add_png(&mut self, bytes: &[u8]) -> Result<ImageId, String> {
        let (width, height, pixels) = decode_png(bytes)?;
        Ok(self.add_rgba(width, height, pixels))
    }

    /// Reads and decodes a PNG file.
    pub fn add_png_file(&mut self, path: impl AsRef<std::path::Path>) -> Result<ImageId, String> {
        let path = path.as_ref();
        let bytes = std::fs::read(path).map_err(|e| format!("{}: {e}", path.display()))?;
        self.add_png(&bytes)
    }

    /// Replaces an image's pixels (e.g. video frames, thumbnails). The size may change.
    /// Panics on a length mismatch or an unknown/removed id.
    pub fn update_rgba(&mut self, id: ImageId, width: u32, height: u32, pixels: Vec<u8>) {
        check_len(width, height, &pixels);
        let image = self
            .images
            .get_mut(id.0 as usize)
            .and_then(Option::as_mut)
            .unwrap_or_else(|| panic!("plume: update_rgba on unknown {id:?}"));
        image.width = width;
        image.height = height;
        image.pixels = pixels;
        image.generation += 1;
    }

    /// Frees an image's pixels; its id stays invalid afterwards (`get` returns `None`).
    pub fn remove(&mut self, id: ImageId) {
        if let Some(slot) = self.images.get_mut(id.0 as usize) {
            *slot = None;
        }
    }

    /// An image's pixels; `None` for unknown or removed ids.
    pub fn get(&self, id: ImageId) -> Option<&ImageData> {
        self.images.get(id.0 as usize)?.as_ref()
    }
}

fn check_len(width: u32, height: u32, pixels: &[u8]) {
    let expected = width as usize * height as usize * 4;
    assert!(
        pixels.len() == expected,
        "plume: RGBA8 image {width}x{height} needs {expected} bytes, got {}",
        pixels.len()
    );
}

/// Decodes a PNG to (width, height, RGBA8 pixels): off the UI thread, then
/// [`Images::add_rgba`].
pub fn decode_png(bytes: &[u8]) -> Result<(u32, u32, Vec<u8>), String> {
    let mut decoder = png::Decoder::new(bytes);
    // Palette -> RGB, low bit depths -> 8 bit, tRNS -> alpha, 16 bit -> 8 bit.
    decoder.set_transformations(png::Transformations::normalize_to_color8());
    let mut reader = decoder.read_info().map_err(|e| e.to_string())?;
    let mut buf = vec![0; reader.output_buffer_size()];
    let info = reader.next_frame(&mut buf).map_err(|e| e.to_string())?;
    let (w, h) = (info.width as usize, info.height as usize);
    let channels = match info.color_type {
        png::ColorType::Grayscale => 1,
        png::ColorType::GrayscaleAlpha => 2,
        png::ColorType::Rgb => 3,
        png::ColorType::Rgba => 4,
        png::ColorType::Indexed => return Err("indexed PNG was not expanded".to_string()),
    };
    if info.bit_depth != png::BitDepth::Eight {
        return Err(format!("unexpected PNG bit depth {:?} after normalization", info.bit_depth));
    }
    let mut rgba = Vec::with_capacity(w * h * 4);
    for row in buf.chunks(info.line_size).take(h) {
        for px in row[..w * channels].chunks_exact(channels) {
            let pixel = match channels {
                1 => [px[0], px[0], px[0], 255],
                2 => [px[0], px[0], px[0], px[1]],
                3 => [px[0], px[1], px[2], 255],
                _ => [px[0], px[1], px[2], px[3]],
            };
            rgba.extend_from_slice(&pixel);
        }
    }
    Ok((info.width, info.height, rgba))
}

/// Everything the renderer needs besides the draw list.
pub struct Assets {
    /// Loaded fonts; text is shaped and rasterized with these.
    pub fonts: Fonts,
    /// SVG icons, by name.
    pub icons: Icons,
    /// Full-color RGBA images.
    pub images: Images,
}

impl Default for Assets {
    fn default() -> Self {
        Assets::new()
    }
}

impl Assets {
    /// Default system fonts, plus the bundled Lucide icons registered under their
    /// Lucide names (e.g. "search", "x", "chevron-down").
    pub fn new() -> Assets {
        Assets { fonts: Fonts::new(), icons: Icons::with_lucide(), images: Images::new() }
    }
}

#[cfg(test)]
mod tests;
