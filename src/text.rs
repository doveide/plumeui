//! Fonts, text measuring and the glyph atlas.
//!
//! All measuring APIs work in logical px. `layout_glyphs` produces quads in physical px
//! (logical * scale factor) that are snapped to whole pixels, with glyphs rasterized from
//! the font's outlines at the physical size (the first time each is drawn) so text stays
//! crisp at any DPI. A font is kept as its file's bytes; nothing is unpacked up front.
//!
//! Chars none of the loaded fonts has (Chinese, Japanese, Korean, emoji, symbols, other
//! scripts) come from a system font that has them, found by the kind of char and loaded
//! the first time one shows up.
//!
//! Atlas validity: quads carry normalized uvs. When the atlas has to grow or (at its
//! maximum size) is cleared, uvs of quads produced earlier become stale. `layout_glyphs`
//! repairs its own output, and `Fonts::atlas_epoch` changes whenever that happens so a
//! caller that laid out several lines can redo the frame's text layout.

use std::collections::{HashMap, HashSet};
use std::hash::{BuildHasherDefault, Hasher};
use std::sync::{Arc, OnceLock};

use rustybuzz::ttf_parser::{self, GlyphId};

use crate::geom::Vec2;

/// A loaded font: one of the `FontId::*` defaults or the id [`Fonts::add_font`] returns.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub struct FontId(pub u32);

impl FontId {
    /// Proportional UI font (Segoe UI on Windows).
    pub const UI: FontId = FontId(0);
    /// Semibold UI font for titles and headers.
    pub const UI_SEMIBOLD: FontId = FontId(1);
    /// Monospace font (model names, code).
    pub const MONO: FontId = FontId(2);
}

/// One glyph to draw, in physical pixels (already multiplied by the scale factor and pixel-snapped).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct GlyphQuad {
    /// min_x, min_y, max_x, max_y in physical px.
    pub rect: [f32; 4],
    /// min_u, min_v, max_u, max_v, normalized atlas coordinates.
    pub uv: [f32; 4],
}

/// Single-channel (R8 coverage) glyph atlas.
pub struct Atlas {
    /// Width in px.
    pub width: u32,
    /// Height in px.
    pub height: u32,
    /// `width * height` coverage bytes, rows top to bottom.
    pub pixels: Vec<u8>,
    /// Bumped whenever `pixels` or the size changes; the renderer re-uploads when it differs.
    pub generation: u64,
}

const INITIAL_ATLAS_SIZE: u32 = 1024;
const MAX_ATLAS_SIZE: u32 = 4096;
/// Empty pixels kept between glyphs so linear filtering never bleeds a neighbour in.
const PAD: u32 = 1;
/// Marks a char that no loaded font can draw (it still advances, using the requested font's notdef).
const MISSING: u32 = u32::MAX;

/// Small, fast hasher for the hot glyph caches (FxHash). The keys are tiny integers, so
/// SipHash's DoS resistance only costs time here.
#[derive(Default)]
struct FxHasher(u64);

impl FxHasher {
    fn add(&mut self, v: u64) {
        self.0 = (self.0.rotate_left(5) ^ v).wrapping_mul(0x51_7c_c1_b7_27_22_0a_95);
    }
}

impl Hasher for FxHasher {
    fn write(&mut self, bytes: &[u8]) {
        for &b in bytes {
            self.add(b as u64);
        }
    }
    fn write_u32(&mut self, v: u32) {
        self.add(v as u64);
    }
    fn write_u64(&mut self, v: u64) {
        self.add(v);
    }
    fn write_usize(&mut self, v: usize) {
        self.add(v as u64);
    }
    fn finish(&self) -> u64 {
        self.0
    }
}

type FastMap<K, V> = HashMap<K, V, BuildHasherDefault<FxHasher>>;
type FastSet<K> = HashSet<K, BuildHasherDefault<FxHasher>>;

/// A font file, read as needed: glyph outlines, advances and kerning come straight from its
/// bytes.
struct FontFile {
    /// What shapes kerning pairs, made on first use (making one takes ~0.1 ms). It borrows
    /// the bytes of `data`, so it's declared before it: dropped first.
    shaper: OnceLock<Option<rustybuzz::Face<'static>>>,
    /// The file, behind an `Arc` so moving the `FontFile` never moves or re-borrows the bytes
    /// `shaper` reads.
    data: Arc<[u8]>,
    /// Which font of a collection (`.ttc`) it is.
    index: u32,
    units_per_em: f32,
    /// The font's ascender, descender and line gap, in font units.
    ascender: f32,
    descender: f32,
    line_gap: f32,
}

impl FontFile {
    /// Font `index` of `data` (0 unless it's a collection); `None` if it isn't a font.
    fn new(data: Vec<u8>, index: u32) -> Option<FontFile> {
        let face = ttf_parser::Face::parse(&data, index).ok()?;
        let (ascender, descender, line_gap) = (face.ascender() as f32, face.descender() as f32, face.line_gap() as f32);
        let units_per_em = face.units_per_em() as f32;
        Some(FontFile { shaper: OnceLock::new(), data: data.into(), index, units_per_em, ascender, descender, line_gap })
    }

    /// The font, ready to shape with (kerning).
    fn shaper(&self) -> Option<&rustybuzz::Face<'_>> {
        self.shaper
            .get_or_init(|| {
                // SAFETY: the bytes live in `data`'s allocation, which is neither freed, moved nor
                // written while `self` lives (`data` is never replaced: a `FontFile` is only ever
                // dropped whole), and `shaper` is dropped before `data`. The face is lent out
                // only for as long as `&self`.
                let bytes: &'static [u8] = unsafe { &*Arc::as_ptr(&self.data) };
                rustybuzz::Face::from_slice(bytes, self.index)
            })
            .as_ref()
    }

    /// The font's tables (parsing them is a lookup of where each one is: microseconds).
    fn face(&self) -> ttf_parser::Face<'_> {
        ttf_parser::Face::parse(&self.data, self.index).expect("plume: font parsed when it was loaded")
    }

    /// The glyph `c` maps to (one mapped to the "missing" glyph 0 counts as absent).
    fn glyph(&self, c: char) -> Option<GlyphId> {
        self.face().glyph_index(c).filter(|g| g.0 != 0)
    }

    /// Advance of `glyph` at `size` px per em.
    fn advance(&self, glyph: GlyphId, size: f32) -> f32 {
        let units = self.face().glyph_hor_advance(glyph).map_or(0.0, f32::from);
        (size / self.units_per_em) * units
    }
}

/// A font's line box at one size, in logical px.
struct LineMetrics {
    /// Top of the line box to the baseline.
    ascent: f32,
    /// Ascent - descent + line gap.
    new_line_size: f32,
}

/// (requested font, size in px as f32 bits, char)
type GlyphKey = (u32, u32, char);

/// Layout info of one char at one logical size.
#[derive(Clone, Copy)]
struct CharInfo {
    advance: f32,
    /// Font that actually provides the glyph (may be a fallback), or `MISSING`.
    font: u32,
    /// The char itself: kerning is looked up by char pair.
    c: char,
}

impl CharInfo {
    const UNKNOWN: CharInfo = CharInfo { advance: 0.0, font: MISSING, c: '\0' };
}

/// The ASCII fast path of one (font, size): each char's info by index, no hashing. Most
/// text a UI measures is ASCII, and measuring runs thousands of times a frame.
struct AsciiInfo {
    font: u32,
    size: u32,
    info: [CharInfo; 128],
    /// Which entries of `info` are filled in.
    known: u128,
}

/// Most ASCII tables kept: one per (font, size) measured; past this (text animating
/// through sizes) they start over.
const MAX_ASCII_TABLES: usize = 64;

/// Where a rasterized glyph lives in the atlas and how it sits relative to the pen.
#[derive(Clone, Copy)]
struct AtlasGlyph {
    x: u32,
    y: u32,
    w: u32,
    h: u32,
    /// Bitmap left edge relative to the pen x (physical px).
    xmin: i32,
    /// Bitmap bottom edge relative to the baseline, positive up (physical px).
    ymin: i32,
}

/// A row of the shelf packer: glyphs are placed left to right, each row has a fixed height.
struct Shelf {
    y: u32,
    height: u32,
    next_x: u32,
}

/// Loaded fonts with their glyph caches: measures, lays out and rasterizes text.
pub struct Fonts {
    atlas: Atlas,
    fonts: Vec<FontFile>,
    /// Kerning of a char pair in a font, in em, as the font's GPOS (or `kern`) has it.
    kerns: FastMap<(u32, char, char), f32>,
    chars: FastMap<GlyphKey, CharInfo>,
    /// ASCII fast path of `chars`, per (font, size); `ascii_last` the table used last.
    ascii: Vec<AsciiInfo>,
    ascii_last: usize,
    /// ASCII fast path of `kerns`, per font: 128×128 pairs in em, NaN until looked up.
    ascii_kerns: Vec<Option<Box<[f32]>>>,
    glyphs: FastMap<GlyphKey, AtlasGlyph>,
    shelves: Vec<Shelf>,
    /// Bumped when previously returned uvs become invalid (atlas resized or cleared).
    epoch: u64,
    /// System fallback fonts loaded so far (their paths), and chars none of them has.
    fallbacks: Vec<String>,
    no_fallback: FastSet<char>,
}

impl Default for Fonts {
    fn default() -> Self {
        Fonts::new()
    }
}

impl Fonts {
    /// Loads the default system fonts into `FontId::UI`, `UI_SEMIBOLD` and `MONO`.
    ///
    /// For every slot the first existing, parseable file of a candidate list wins (Windows, macOS
    /// and common Linux paths), else on Linux/BSD the file `fc-match` picks for the slot's generic
    /// family. A slot with no font reuses another slot's font, or any font file in the system font
    /// folders; panics only if no font could be loaded at all.
    pub fn new() -> Fonts {
        let size = INITIAL_ATLAS_SIZE;
        let mut fonts = Fonts {
            atlas: Atlas {
                width: size,
                height: size,
                pixels: vec![0; (size * size) as usize],
                generation: 1,
            },
            fonts: Vec::new(),
            kerns: FastMap::default(),
            chars: FastMap::default(),
            ascii: Vec::new(),
            ascii_last: 0,
            ascii_kerns: Vec::new(),
            glyphs: FastMap::default(),
            shelves: Vec::new(),
            epoch: 0,
            fallbacks: Vec::new(),
            no_fallback: FastSet::default(),
        };

        let slots = [ui_candidates(), semibold_candidates(), mono_candidates()];
        let mut loaded: Vec<Option<Vec<u8>>> = slots.iter().map(|c| load_first(c)).collect();
        // Linux/BSD fonts the lists don't know: what fontconfig picks for the generic family.
        for (slot, pattern) in loaded.iter_mut().zip(["sans-serif", "sans-serif:semibold", "monospace"]) {
            if slot.is_none() {
                *slot = fontconfig_match(pattern).and_then(|path| load_first(&[path]));
            }
        }
        let Some(any) = loaded.iter().flatten().next().cloned().or_else(any_installed_font) else {
            panic!(
                "plume: no usable system font found; tried {:?} and every .ttf/.otf/.ttc in {:?}",
                slots.iter().flatten().collect::<Vec<_>>(),
                font_dirs()
            );
        };
        // Missing slots fall back: semibold -> regular, mono -> regular, otherwise any loaded font.
        if loaded[0].is_none() {
            loaded[0] = Some(any.clone());
        }
        if loaded[1].is_none() {
            loaded[1] = loaded[0].clone();
        }
        if loaded[2].is_none() {
            loaded[2] = loaded[0].clone();
        }
        for data in loaded {
            fonts.fonts.push(FontFile::new(data.unwrap(), 0).expect("font parsed during probing"));
        }
        fonts
    }

    /// Adds a TTF/OTF font and returns its id. Added fonts also serve as fallbacks for
    /// chars missing in the other fonts. Panics if the data is not a valid font.
    pub fn add_font(&mut self, data: Vec<u8>) -> FontId {
        let font = FontFile::new(data, 0).unwrap_or_else(|| panic!("plume: invalid font data"));
        self.fonts.push(font);
        // Chars previously missing everywhere may now resolve to the new font.
        self.chars.retain(|_, info| info.font != MISSING);
        self.no_fallback.clear();
        self.ascii.clear();
        FontId(self.fonts.len() as u32 - 1)
    }

    /// Replaces the font in slot `id` (e.g. [`FontId::UI`] to use a bundled font instead of
    /// the system one), so every widget drawing with that slot switches to it. Cached layout
    /// and rasterized glyphs are dropped. Panics if the data is not a valid font or `id` is
    /// not a loaded slot.
    pub fn set_font(&mut self, id: FontId, data: Vec<u8>) {
        let font = FontFile::new(data, 0).unwrap_or_else(|| panic!("plume: invalid font data"));
        let slot = self.fonts.get_mut(id.0 as usize).unwrap_or_else(|| panic!("plume: no font slot {}", id.0));
        *slot = font;
        self.kerns.retain(|&(font, _, _), _| font != id.0);
        if let Some(k) = self.ascii_kerns.get_mut(id.0 as usize) {
            *k = None;
        }
        self.chars.clear();
        self.ascii.clear();
        self.clear();
    }

    /// Height of a line box in logical px (ascent - descent + line gap).
    pub fn line_height(&self, font: FontId, size: f32) -> f32 {
        self.line_metrics(font, size).new_line_size
    }

    /// Distance from the top of the line box to the baseline, in logical px.
    pub fn ascent(&self, font: FontId, size: f32) -> f32 {
        self.line_metrics(font, size).ascent
    }

    /// (width, line height) of a single line in logical px. The width is the sum of advances
    /// (plus kerning), so it matches the last entry of `caret_offsets`.
    pub fn measure(&mut self, text: &str, font: FontId, size: f32) -> Vec2 {
        let t = self.ascii_table(font, size);
        let x = match self.measure_ascii(t, text, size) {
            Some(x) => x,
            None => {
                let mut pen = 0.0;
                let mut prev: Option<CharInfo> = None;
                for c in text.chars() {
                    let info = self.info(t, font, size, c);
                    pen += self.kern(prev, info, size) + info.advance;
                    prev = Some(info);
                }
                pen
            }
        };
        Vec2 { x, y: self.line_height(font, size) }
    }

    /// The width of an ASCII `text` from the ASCII tables alone (no hashing, no branches
    /// but the loop's): `None` when it isn't ASCII or something it needs isn't looked up yet
    /// (the general path fills that in). Adds exactly as the general path does, so both
    /// give the same width to the bit.
    #[inline]
    fn measure_ascii(&self, t: usize, text: &str, size: f32) -> Option<f32> {
        if !text.is_ascii() {
            return None;
        }
        let table = &self.ascii[t];
        let mut pen = 0.0;
        let mut prev_font = MISSING;
        let mut prev = 0usize;
        for &b in text.as_bytes() {
            let b = b as usize;
            if table.known >> b & 1 == 0 {
                return None;
            }
            let info = &table.info[b];
            let kern = if prev_font == info.font && info.font != MISSING {
                let k = self.ascii_kerns.get(info.font as usize)?.as_deref()?[prev << 7 | b];
                if k.is_nan() {
                    return None;
                }
                k * size
            } else {
                0.0
            };
            pen += kern + info.advance;
            prev_font = info.font;
            prev = b;
        }
        Some(pen)
    }

    /// X offset (logical px) of every char boundary: `chars().count() + 1` entries, first is 0.
    pub fn caret_offsets(&mut self, text: &str, font: FontId, size: f32) -> Vec<f32> {
        let t = self.ascii_table(font, size);
        let mut offsets = Vec::with_capacity(text.len() + 1);
        offsets.push(0.0);
        let mut pen = 0.0;
        let mut prev: Option<CharInfo> = None;
        for c in text.chars() {
            let info = self.info(t, font, size, c);
            pen += self.kern(prev, info, size) + info.advance;
            offsets.push(pen);
            prev = Some(info);
        }
        offsets
    }

    /// Returns `text` cut to fit `max_width`, ending in "…" when cut. Returns an empty string
    /// when not even the ellipsis fits.
    pub fn truncate(&mut self, text: &str, font: FontId, size: f32, max_width: f32) -> String {
        if self.measure(text, font, size).x <= max_width {
            return text.to_string();
        }
        let t = self.ascii_table(font, size);
        let ellipsis = self.char_info(font, size, '…');
        let mut pen = 0.0;
        let mut prev: Option<CharInfo> = None;
        // Byte length of the longest prefix that still leaves room for the ellipsis.
        let mut keep = 0;
        for (i, c) in text.char_indices() {
            let info = self.info(t, font, size, c);
            pen += self.kern(prev, info, size) + info.advance;
            if pen + self.kern(Some(info), ellipsis, size) + ellipsis.advance > max_width {
                break;
            }
            keep = i + c.len_utf8();
            prev = Some(info);
        }
        if keep == 0 && ellipsis.advance > max_width {
            return String::new();
        }
        // Don't leave a dangling space before the ellipsis (only makes the result narrower).
        let mut out = text[..keep].trim_end().to_string();
        out.push('…');
        out
    }

    /// Appends the quads for one line whose line box top-left is `pos` (logical px).
    /// Rasterizes missing glyphs at physical size (`size * scale_factor`) into the atlas.
    /// Whitespace and chars no font can draw produce no quad but still advance.
    pub fn layout_glyphs(
        &mut self,
        pos: Vec2,
        text: &str,
        font: FontId,
        size: f32,
        scale_factor: f32,
        out: &mut Vec<GlyphQuad>,
    ) {
        let start = out.len();
        let epoch = self.epoch;
        self.layout_line(pos, text, font, size, scale_factor, out);
        if self.epoch != epoch {
            // The atlas was resized or cleared mid-line: earlier uvs of this line are stale.
            // Every glyph of the line is cached now, so a second pass is stable.
            out.truncate(start);
            self.layout_line(pos, text, font, size, scale_factor, out);
        }
    }

    /// The glyph atlas quads point into (the renderer uploads it).
    pub fn atlas(&self) -> &Atlas {
        &self.atlas
    }

    /// Changes whenever the atlas was resized or cleared, which invalidates the uvs of every
    /// quad produced before. A renderer that lays out a whole frame should compare this before
    /// and after layout and redo the frame's layout if it changed (rare: only on growth).
    pub fn atlas_epoch(&self) -> u64 {
        self.epoch
    }

    fn line_metrics(&self, font: FontId, size: f32) -> LineMetrics {
        let f = self.font(font);
        let scale = size / f.units_per_em;
        let new_line_size = f.ascender - f.descender + f.line_gap;
        if new_line_size <= 0.0 {
            // A font without line metrics: typical proportions of the em size.
            return LineMetrics { ascent: size * 0.8, new_line_size: size };
        }
        LineMetrics { ascent: f.ascender * scale, new_line_size: new_line_size * scale }
    }

    fn font(&self, font: FontId) -> &FontFile {
        self.fonts
            .get(font.0 as usize)
            .unwrap_or_else(|| panic!("plume: unknown {font:?} ({} fonts loaded)", self.fonts.len()))
    }

    /// Advance and resolved font of `c`, cached per (font, size, char).
    fn char_info(&mut self, font: FontId, size: f32, c: char) -> CharInfo {
        let key = (font.0, size.to_bits(), c);
        if let Some(info) = self.chars.get(&key) {
            return *info;
        }
        let requested = self.font(font);
        let found = match requested.glyph(c) {
            Some(g) => Some((font.0, g)),
            None => (0..self.fonts.len() as u32).filter(|&i| i != font.0).find_map(|i| Some((i, self.fonts[i as usize].glyph(c)?))),
        };
        let found = found.or_else(|| {
            let i = self.system_fallback(c)?;
            Some((i, self.fonts[i as usize].glyph(c)?))
        });
        let info = match found {
            Some((i, glyph)) => CharInfo { advance: self.fonts[i as usize].advance(glyph, size), font: i, c },
            // Nothing can draw it: advance like the requested font's notdef glyph.
            None => CharInfo { advance: self.font(font).advance(GlyphId(0), size), font: MISSING, c },
        };
        self.chars.insert(key, info);
        info
    }

    /// A system font with `c`, loaded the first time a char none of the loaded fonts has
    /// shows up (CJK, emoji, symbols, other scripts); its index. Candidates are picked by the
    /// kind of char and checked for it before loading, so one that hasn't got it costs a
    /// file read, not a font.
    fn system_fallback(&mut self, c: char) -> Option<u32> {
        if self.no_fallback.contains(&c) {
            return None;
        }
        for path in fallback_candidates(c) {
            // Loaded already (so it hasn't got `c`).
            if self.fallbacks.contains(&path) {
                continue;
            }
            let Ok(data) = std::fs::read(&path) else { continue };
            if !ttf_parser::Face::parse(&data, 0).is_ok_and(|f| f.glyph_index(c).is_some()) {
                continue;
            }
            let Some(file) = FontFile::new(data, 0) else { continue };
            self.fonts.push(file);
            self.fallbacks.push(path);
            // Chars no font had may be in this one. (The ASCII tables stay: a table index may
            // be in use further up, and every font has ASCII.)
            self.chars.retain(|_, info| info.font != MISSING);
            return Some(self.fonts.len() as u32 - 1);
        }
        self.no_fallback.insert(c);
        None
    }

    /// Index of the ASCII table of (`font`, `size`) in `ascii`, made on first use.
    fn ascii_table(&mut self, font: FontId, size: f32) -> usize {
        let size = size.to_bits();
        let last = self.ascii_last;
        if self.ascii.get(last).is_some_and(|t| t.font == font.0 && t.size == size) {
            return last;
        }
        let i = match self.ascii.iter().position(|t| t.font == font.0 && t.size == size) {
            Some(i) => i,
            None => {
                if self.ascii.len() >= MAX_ASCII_TABLES {
                    self.ascii.clear();
                }
                self.ascii.push(AsciiInfo { font: font.0, size, info: [CharInfo::UNKNOWN; 128], known: 0 });
                self.ascii.len() - 1
            }
        };
        self.ascii_last = i;
        i
    }

    /// [`Fonts::char_info`] through the ASCII table `t` (of the same font and size) for
    /// ASCII chars.
    #[inline]
    fn info(&mut self, t: usize, font: FontId, size: f32, c: char) -> CharInfo {
        let i = c as u32;
        if i >= 128 {
            return self.char_info(font, size, c);
        }
        let table = &self.ascii[t];
        if table.known >> i & 1 == 1 {
            return table.info[i as usize];
        }
        let info = self.char_info(font, size, c);
        let table = &mut self.ascii[t];
        table.info[i as usize] = info;
        table.known |= 1 << i;
        info
    }

    /// Kerning between two adjacent chars; only applies when both come from the same font.
    #[inline]
    fn kern(&mut self, prev: Option<CharInfo>, cur: CharInfo, size: f32) -> f32 {
        match prev {
            Some(p) if p.font == cur.font && cur.font != MISSING => {
                let (a, b) = (p.c as u32, cur.c as u32);
                let f = cur.font as usize;
                if a < 128 && b < 128 {
                    if self.ascii_kerns.len() <= f {
                        self.ascii_kerns.resize(f + 1, None);
                    }
                    let table = self.ascii_kerns[f].get_or_insert_with(|| vec![f32::NAN; 128 * 128].into_boxed_slice());
                    let slot = &mut table[(a as usize) << 7 | b as usize];
                    if slot.is_nan() {
                        *slot = pair_kerning(&self.fonts[f], p.c, cur.c);
                    }
                    return *slot * size;
                }
                let key = (cur.font, p.c, cur.c);
                let em = match self.kerns.get(&key) {
                    Some(&em) => em,
                    None => {
                        let em = pair_kerning(&self.fonts[f], p.c, cur.c);
                        self.kerns.insert(key, em);
                        em
                    }
                };
                em * size
            }
            _ => 0.0,
        }
    }

    fn layout_line(
        &mut self,
        pos: Vec2,
        text: &str,
        font: FontId,
        size: f32,
        scale_factor: f32,
        out: &mut Vec<GlyphQuad>,
    ) {
        let phys_size = size * scale_factor;
        // The pen advances in logical px (identical to `measure`), each glyph origin is then
        // snapped to the physical pixel grid; the bitmaps' offsets are whole pixels.
        let baseline = ((pos.y + self.ascent(font, size)) * scale_factor).round();
        let mut pen = 0.0;
        let mut prev: Option<CharInfo> = None;
        let t = self.ascii_table(font, size);
        for c in text.chars() {
            let info = self.info(t, font, size, c);
            pen += self.kern(prev, info, size);
            prev = Some(info);
            if info.font != MISSING && !c.is_whitespace() {
                if let Some(g) = self.atlas_glyph(font, phys_size, c, info.font) {
                    let x = ((pos.x + pen) * scale_factor).round() + g.xmin as f32;
                    // ymin is the bitmap's bottom relative to the baseline (y up, as in the font).
                    let y = baseline - (g.ymin + g.h as i32) as f32;
                    let (aw, ah) = (self.atlas.width as f32, self.atlas.height as f32);
                    out.push(GlyphQuad {
                        rect: [x, y, x + g.w as f32, y + g.h as f32],
                        uv: [
                            g.x as f32 / aw,
                            g.y as f32 / ah,
                            (g.x + g.w) as f32 / aw,
                            (g.y + g.h) as f32 / ah,
                        ],
                    });
                }
            }
            pen += info.advance;
        }
    }

    /// Returns the atlas slot of `c` at physical size `phys_size`, rasterizing it on first use.
    /// `None` for empty bitmaps or glyphs larger than the maximum atlas.
    fn atlas_glyph(&mut self, font: FontId, phys_size: f32, c: char, resolved: u32) -> Option<AtlasGlyph> {
        let key = (font.0, phys_size.to_bits(), c);
        if let Some(g) = self.glyphs.get(&key) {
            return (g.w > 0).then_some(*g);
        }
        let f = &self.fonts[resolved as usize];
        let face = f.face();
        let glyph = face.glyph_index(c).unwrap_or(GlyphId(0));
        let (b, bitmap) = crate::glyph::rasterize(&face, glyph, phys_size);
        let (w, h) = (b.width as u32, b.height as u32);
        let mut g = AtlasGlyph { x: 0, y: 0, w, h, xmin: b.xmin, ymin: b.ymin };
        if w == 0 || h == 0 {
            g.w = 0;
            self.glyphs.insert(key, g);
            return None;
        }
        let (x, y) = self.allocate(w, h)?;
        g.x = x;
        g.y = y;
        let stride = self.atlas.width as usize;
        for row in 0..h as usize {
            let dst = (y as usize + row) * stride + x as usize;
            self.atlas.pixels[dst..dst + w as usize].copy_from_slice(&bitmap[row * w as usize..(row + 1) * w as usize]);
        }
        self.atlas.generation += 1;
        self.glyphs.insert(key, g);
        Some(g)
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

    /// Doubles both atlas dimensions, keeping existing glyphs at the same pixel positions.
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

    /// Drops every rasterized glyph; they are re-rasterized on demand.
    fn clear(&mut self) {
        self.atlas.pixels.fill(0);
        self.glyphs.clear();
        self.shelves.clear();
        self.atlas.generation += 1;
        self.epoch += 1;
    }
}

/// How much the font moves `b` towards `a` (negative) or away, in em: shaped with the font's
/// own kerning (GPOS pair adjustments, or the `kern` table), without ligatures or contextual
/// alternates, so every char still draws its own glyph.
fn pair_kerning(font: &FontFile, a: char, b: char) -> f32 {
    let Some(face) = font.shaper() else {
        return 0.0;
    };
    let mut text = [0u8; 8];
    let len = a.encode_utf8(&mut text).len();
    let len = len + b.encode_utf8(&mut text[len..]).len();
    let mut buffer = rustybuzz::UnicodeBuffer::new();
    buffer.push_str(std::str::from_utf8(&text[..len]).unwrap_or_default());
    let off = |tag: &[u8; 4]| rustybuzz::Feature::new(rustybuzz::ttf_parser::Tag::from_bytes(tag), 0, ..);
    let features = [off(b"liga"), off(b"clig"), off(b"calt"), off(b"dlig")];
    let shaped = rustybuzz::shape(face, &features, buffer);
    let (infos, positions) = (shaped.glyph_infos(), shaped.glyph_positions());
    if infos.len() != 2 {
        return 0.0;
    }
    let glyph = rustybuzz::ttf_parser::GlyphId(infos[0].glyph_id as u16);
    let plain = face.glyph_hor_advance(glyph).map_or(0, i32::from);
    (positions[0].x_advance - plain) as f32 / face.units_per_em() as f32
}

/// Reads the first candidate that exists and parses as a font.
fn load_first(candidates: &[String]) -> Option<Vec<u8>> {
    candidates.iter().find_map(|path| {
        let data = std::fs::read(path).ok()?;
        ttf_parser::Face::parse(&data, 0).ok()?;
        Some(data)
    })
}

/// Windows font directories: the system one and the per-user one (fonts installed without admin).
/// None on other systems.
fn windows_font_dirs() -> Vec<String> {
    let mut dirs = Vec::new();
    if !cfg!(windows) {
        return dirs;
    }
    let windir = std::env::var("WINDIR").unwrap_or_else(|_| "C:/Windows".to_string());
    dirs.push(format!("{windir}/Fonts"));
    if let Ok(local) = std::env::var("LOCALAPPDATA") {
        dirs.push(format!("{local}/Microsoft/Windows/Fonts"));
    }
    dirs
}

/// The system's font directories (system-wide and per-user), searched when no known font exists.
fn font_dirs() -> Vec<String> {
    if cfg!(windows) {
        return windows_font_dirs();
    }
    let home = std::env::var("HOME").ok();
    let mut dirs = Vec::new();
    if cfg!(target_os = "macos") {
        dirs.extend(["/System/Library/Fonts".to_string(), "/Library/Fonts".to_string()]);
        dirs.extend(home.map(|h| format!("{h}/Library/Fonts")));
    } else {
        dirs.extend(["/usr/share/fonts".to_string(), "/usr/local/share/fonts".to_string()]);
        match std::env::var("XDG_DATA_HOME") {
            Ok(data) if !data.is_empty() => dirs.push(format!("{data}/fonts")),
            _ => dirs.extend(home.as_ref().map(|h| format!("{h}/.local/share/fonts"))),
        }
        dirs.extend(home.map(|h| format!("{h}/.fonts")));
    }
    dirs
}

/// The font file fontconfig picks for `pattern` (e.g. "monospace"), on Linux and the BSDs.
fn fontconfig_match(pattern: &str) -> Option<String> {
    if cfg!(any(windows, target_os = "macos")) {
        return None;
    }
    let out = std::process::Command::new("fc-match").args(["--format=%{file}", pattern]).output().ok()?;
    let path = String::from_utf8(out.stdout).ok()?;
    (out.status.success() && !path.is_empty()).then_some(path)
}

/// The first parseable font file with Latin letters under the system font directories (in name
/// order), if any.
fn any_installed_font() -> Option<Vec<u8>> {
    let mut stack: Vec<std::path::PathBuf> = font_dirs().into_iter().rev().map(Into::into).collect();
    while let Some(dir) = stack.pop() {
        let Ok(entries) = std::fs::read_dir(&dir) else { continue };
        let mut paths: Vec<_> = entries.flatten().map(|e| e.path()).collect();
        paths.sort();
        let mut subdirs = Vec::new();
        for path in paths {
            if path.is_dir() {
                subdirs.push(path);
                continue;
            }
            let ext = path.extension().and_then(|e| e.to_str()).map(str::to_ascii_lowercase);
            if matches!(ext.as_deref(), Some("ttf" | "otf" | "ttc")) {
                let Ok(data) = std::fs::read(&path) else { continue };
                let font = ttf_parser::Face::parse(&data, 0);
                if font.is_ok_and(|f| f.glyph_index('a').is_some_and(|g| g.0 != 0)) {
                    return Some(data);
                }
            }
        }
        stack.extend(subdirs.into_iter().rev());
    }
    None
}

fn candidates(windows_files: &[&str], other_paths: &[&str]) -> Vec<String> {
    let mut out = Vec::new();
    for file in windows_files {
        for dir in windows_font_dirs() {
            out.push(format!("{dir}/{file}"));
        }
    }
    out.extend(other_paths.iter().map(|p| p.to_string()));
    out
}

/// System fonts to look in for `c` when no loaded font has it, best first, by the kind of
/// char: Hangul, Japanese kana, Chinese characters (and the CJK punctuation and full-width
/// forms), emoji, and everything else (symbols, arrows, other scripts). Emoji draw as
/// outlines in the text's color (color glyphs aren't drawn).
fn fallback_candidates(c: char) -> Vec<String> {
    let u = c as u32;
    let hangul = matches!(u, 0x1100..=0x11FF | 0x3130..=0x318F | 0xA960..=0xA97F | 0xAC00..=0xD7FF);
    let kana = matches!(u, 0x3040..=0x30FF | 0x31F0..=0x31FF | 0xFF66..=0xFF9F);
    let han = matches!(
        u,
        0x2E80..=0x2FDF | 0x3000..=0x303F | 0x3100..=0x312F | 0x31A0..=0x31EF | 0x3200..=0x4DBF | 0x4E00..=0x9FFF | 0xF900..=0xFAFF
            | 0xFE30..=0xFE4F | 0xFF00..=0xFFEF | 0x20000..=0x3FFFF
    );
    let emoji = matches!(u, 0x2600..=0x27BF | 0x2B00..=0x2BFF | 0x1F000..=0x1FAFF);
    // Windows: files in the font folders.
    let windows: &[&str] = if hangul {
        &["malgun.ttf", "gulim.ttc", "batang.ttc"]
    } else if kana {
        &["YuGothR.ttc", "meiryo.ttc", "msgothic.ttc", "msyh.ttc"]
    } else if han {
        &["msyh.ttc", "msjh.ttc", "YuGothR.ttc", "meiryo.ttc", "simsun.ttc", "msgothic.ttc", "malgun.ttf"]
    } else if emoji {
        &["seguiemj.ttf", "seguisym.ttf"]
    } else {
        &["seguisym.ttf", "Nirmala.ttc", "Nirmala.ttf", "LeelawUI.ttf", "ebrima.ttf", "gadugi.ttf", "mmrtext.ttf", "seguihis.ttf", "msyh.ttc"]
    };
    // macOS and Linux: well-known paths.
    let other: &[&str] = if hangul || kana || han {
        &[
            "/System/Library/Fonts/Hiragino Sans GB.ttc",
            "/System/Library/Fonts/ヒラギノ角ゴシック W3.ttc",
            "/System/Library/Fonts/AppleSDGothicNeo.ttc",
            "/System/Library/Fonts/STHeiti Light.ttc",
            "/System/Library/Fonts/Supplemental/Arial Unicode.ttf",
            "/usr/share/fonts/opentype/noto/NotoSansCJK-Regular.ttc",
            "/usr/share/fonts/noto-cjk/NotoSansCJK-Regular.ttc",
            "/usr/share/fonts/google-noto-cjk/NotoSansCJK-Regular.ttc",
            "/usr/share/fonts/opentype/noto-cjk/NotoSansCJK-Regular.ttc",
            "/usr/share/fonts/truetype/wqy/wqy-microhei.ttc",
            "/usr/share/fonts/wenquanyi/wqy-microhei/wqy-microhei.ttc",
            "/usr/share/fonts/truetype/droid/DroidSansFallbackFull.ttf",
        ]
    } else {
        &[
            "/System/Library/Fonts/Apple Symbols.ttf",
            "/System/Library/Fonts/Supplemental/Arial Unicode.ttf",
            "/usr/share/fonts/truetype/dejavu/DejaVuSans.ttf",
            "/usr/share/fonts/TTF/DejaVuSans.ttf",
            "/usr/share/fonts/truetype/noto/NotoSansSymbols-Regular.ttf",
            "/usr/share/fonts/truetype/noto/NotoSansSymbols2-Regular.ttf",
        ]
    };
    let mut out = if cfg!(windows) { candidates(windows, &[]) } else { candidates(&[], other) };
    // Linux and the BSDs: whatever fontconfig has for this char.
    if let Some(path) = fontconfig_match(&format!("sans-serif:charset={u:x}")) {
        out.push(path);
    }
    out
}

fn ui_candidates() -> Vec<String> {
    candidates(
        &["segoeui.ttf", "arial.ttf"],
        &[
            "/System/Library/Fonts/SFNS.ttf",
            "/System/Library/Fonts/Helvetica.ttc",
            "/System/Library/Fonts/Supplemental/Arial.ttf",
            "/Library/Fonts/Arial.ttf",
            "/usr/share/fonts/truetype/dejavu/DejaVuSans.ttf",
            "/usr/share/fonts/TTF/DejaVuSans.ttf",
            "/usr/share/fonts/dejavu/DejaVuSans.ttf",
            "/usr/share/fonts/dejavu-sans-fonts/DejaVuSans.ttf",
            "/usr/share/fonts/truetype/noto/NotoSans-Regular.ttf",
            "/usr/share/fonts/noto/NotoSans-Regular.ttf",
            "/usr/share/fonts/truetype/liberation/LiberationSans-Regular.ttf",
            "/usr/share/fonts/liberation/LiberationSans-Regular.ttf",
        ],
    )
}

fn semibold_candidates() -> Vec<String> {
    candidates(
        &["seguisb.ttf", "segoeuib.ttf", "arialbd.ttf"],
        &[
            "/System/Library/Fonts/Supplemental/Arial Bold.ttf",
            "/Library/Fonts/Arial Bold.ttf",
            "/usr/share/fonts/truetype/dejavu/DejaVuSans-Bold.ttf",
            "/usr/share/fonts/TTF/DejaVuSans-Bold.ttf",
            "/usr/share/fonts/dejavu/DejaVuSans-Bold.ttf",
            "/usr/share/fonts/dejavu-sans-fonts/DejaVuSans-Bold.ttf",
            "/usr/share/fonts/truetype/noto/NotoSans-SemiBold.ttf",
            "/usr/share/fonts/noto/NotoSans-SemiBold.ttf",
            "/usr/share/fonts/truetype/liberation/LiberationSans-Bold.ttf",
            "/usr/share/fonts/liberation/LiberationSans-Bold.ttf",
        ],
    )
}

fn mono_candidates() -> Vec<String> {
    candidates(
        &["CascadiaMono.ttf", "consola.ttf", "cour.ttf"],
        &[
            "/System/Library/Fonts/SFNSMono.ttf",
            "/System/Library/Fonts/Menlo.ttc",
            "/System/Library/Fonts/Monaco.ttf",
            "/usr/share/fonts/truetype/dejavu/DejaVuSansMono.ttf",
            "/usr/share/fonts/TTF/DejaVuSansMono.ttf",
            "/usr/share/fonts/dejavu/DejaVuSansMono.ttf",
            "/usr/share/fonts/dejavu-sans-mono-fonts/DejaVuSansMono.ttf",
            "/usr/share/fonts/truetype/noto/NotoSansMono-Regular.ttf",
            "/usr/share/fonts/noto/NotoSansMono-Regular.ttf",
            "/usr/share/fonts/truetype/liberation/LiberationMono-Regular.ttf",
            "/usr/share/fonts/liberation/LiberationMono-Regular.ttf",
        ],
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::geom::vec2;

    #[test]
    fn fonts_can_move_and_be_shared_across_threads() {
        fn send_sync<T: Send + Sync>() {}
        send_sync::<Fonts>();
    }

    #[test]
    fn chars_no_loaded_font_has_come_from_a_system_font() {
        let mut fonts = Fonts::new();
        let mut quads = Vec::new();
        // Chinese: on any desktop system with a CJK font (all of Windows, macOS).
        fonts.layout_glyphs(vec2(0.0, 0.0), "你好", FontId::UI, 14.0, 1.0, &mut quads);
        if cfg!(any(windows, target_os = "macos")) {
            assert_eq!(quads.len(), 2, "both drawn");
        }
        // Measured as wide as they're drawn: the fallback's advances, not the missing glyph's.
        let w = fonts.measure("你好", FontId::UI, 14.0).x;
        assert!(quads.is_empty() || w > 20.0, "{w}");
    }

    #[test]
    fn gpos_kerning_pulls_pairs_together() {
        // Inter kerns only through GPOS: "To" is narrower than "T" and "o" apart.
        let mut fonts = Fonts::new();
        let inter = fonts.add_font(include_bytes!("../examples/assets/dove/Inter-Regular.ttf").to_vec());
        let apart = fonts.measure("T", inter, 20.0).x + fonts.measure("o", inter, 20.0).x;
        let together = fonts.measure("To", inter, 20.0).x;
        assert!(together < apart - 1.0, "To {together} vs T + o {apart}");
        // Caret offsets follow the same pen.
        assert_eq!(*fonts.caret_offsets("To", inter, 20.0).last().unwrap(), together);
    }

    #[test]
    fn loads_three_fonts() {
        let fonts = Fonts::new();
        assert!(fonts.fonts.len() >= 3);
        for id in [FontId::UI, FontId::UI_SEMIBOLD, FontId::MONO] {
            let lh = fonts.line_height(id, 14.0);
            assert!(lh > 14.0 && lh < 30.0, "{id:?} line height {lh}");
            assert!(fonts.ascent(id, 14.0) > 0.0);
        }
    }

    #[test]
    fn measure_is_monotonic() {
        let mut fonts = Fonts::new();
        let text = "Hello, World! AVAWAT To yy 123 …";
        let mut last = 0.0;
        for (i, _) in text.char_indices().skip(1) {
            let w = fonts.measure(&text[..i], FontId::UI, 14.0).x;
            assert!(w >= last, "width shrank at {i}: {w} < {last}");
            last = w;
        }
        let full = fonts.measure(text, FontId::UI, 14.0);
        assert!(full.x > last);
        assert_eq!(full.y, fonts.line_height(FontId::UI, 14.0));
        assert_eq!(fonts.measure("", FontId::UI, 14.0).x, 0.0);
    }

    #[test]
    fn caret_offsets_match_measure() {
        let mut fonts = Fonts::new();
        for text in ["", "a", "Wave AV To", "héllo wörld …"] {
            let offsets = fonts.caret_offsets(text, FontId::UI, 13.0);
            assert_eq!(offsets.len(), text.chars().count() + 1);
            assert_eq!(offsets[0], 0.0);
            assert_eq!(*offsets.last().unwrap(), fonts.measure(text, FontId::UI, 13.0).x);
        }
    }

    #[test]
    fn truncate_fits() {
        let mut fonts = Fonts::new();
        let text = "a fairly long node title that will not fit";
        let full = fonts.measure(text, FontId::UI, 14.0).x;
        assert_eq!(fonts.truncate(text, FontId::UI, 14.0, full + 1.0), text);
        for max in [2.0, 10.0, 40.0, 100.0, full - 1.0] {
            let t = fonts.truncate(text, FontId::UI, 14.0, max);
            assert!(fonts.measure(&t, FontId::UI, 14.0).x <= max, "{t:?} wider than {max}");
            if !t.is_empty() {
                assert!(t.ends_with('…'));
            }
        }
    }

    #[test]
    fn generation_bumps_only_on_new_glyphs() {
        let mut fonts = Fonts::new();
        let mut quads = Vec::new();
        let g0 = fonts.atlas().generation;
        fonts.layout_glyphs(vec2(0.0, 0.0), "abc", FontId::UI, 14.0, 1.0, &mut quads);
        let g1 = fonts.atlas().generation;
        assert!(g1 > g0);
        assert_eq!(quads.len(), 3);
        // Same glyphs again (different position): no atlas change.
        fonts.layout_glyphs(vec2(10.5, 3.25), "cab ba", FontId::UI, 14.0, 1.0, &mut quads);
        assert_eq!(fonts.atlas().generation, g1);
        assert_eq!(quads.len(), 3 + 5, "whitespace must not produce a quad");
        // Measuring never touches the atlas.
        fonts.measure("xyz", FontId::UI, 14.0);
        assert_eq!(fonts.atlas().generation, g1);
        // A new size rasterizes new glyphs.
        fonts.layout_glyphs(vec2(0.0, 0.0), "a", FontId::UI, 14.0, 2.0, &mut quads);
        assert!(fonts.atlas().generation > g1);
    }

    #[test]
    fn quads_are_pixel_snapped() {
        let mut fonts = Fonts::new();
        let mut quads = Vec::new();
        fonts.layout_glyphs(vec2(3.3, 7.7), "Snapped text, gjy!", FontId::UI, 13.0, 1.5, &mut quads);
        assert!(!quads.is_empty());
        let (aw, ah) = (fonts.atlas().width as f32, fonts.atlas().height as f32);
        for q in &quads {
            for v in q.rect {
                assert_eq!(v, v.round(), "rect {:?} not on the pixel grid", q.rect);
            }
            // Quad size equals the atlas texel size: 1:1 sampling.
            assert_eq!(q.rect[2] - q.rect[0], ((q.uv[2] - q.uv[0]) * aw).round());
            assert_eq!(q.rect[3] - q.rect[1], ((q.uv[3] - q.uv[1]) * ah).round());
            // Glyphs sit inside the (physical) line box, roughly.
            assert!(q.rect[1] >= 7.7 * 1.5 - 2.0);
            assert!(q.rect[3] <= (7.7 + fonts.line_height(FontId::UI, 13.0)) * 1.5 + 2.0);
        }
    }

    #[test]
    fn atlas_grows_and_keeps_uvs_consistent() {
        let mut fonts = Fonts::new();
        let mut quads = Vec::new();
        let epoch = fonts.atlas_epoch();
        // Big glyphs fill the 1024 atlas quickly.
        let text: String = ('A'..='Z').chain('a'..='z').collect();
        for size in [100.0, 150.0, 200.0] {
            quads.clear();
            fonts.layout_glyphs(vec2(0.0, 0.0), &text, FontId::UI, size, 1.0, &mut quads);
        }
        assert!(fonts.atlas().width > INITIAL_ATLAS_SIZE);
        assert!(fonts.atlas_epoch() > epoch);
        let (aw, ah) = (fonts.atlas().width as f32, fonts.atlas().height as f32);
        for q in &quads {
            assert_eq!(q.rect[2] - q.rect[0], ((q.uv[2] - q.uv[0]) * aw).round());
            assert_eq!(q.rect[3] - q.rect[1], ((q.uv[3] - q.uv[1]) * ah).round());
        }
    }

    #[test]
    fn missing_glyph_advances_without_quad() {
        let mut fonts = Fonts::new();
        let mut quads = Vec::new();
        // A private-use char no system font should have.
        let missing = '\u{F8FF0}';
        let text = format!("a{missing}b");
        fonts.layout_glyphs(vec2(0.0, 0.0), &text, FontId::UI, 14.0, 1.0, &mut quads);
        assert_eq!(quads.len(), 2);
        let offsets = fonts.caret_offsets(&text, FontId::UI, 14.0);
        assert!(offsets[2] >= offsets[1]);
    }
}
