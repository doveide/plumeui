//! Glyph outlines to coverage bitmaps, one glyph at a time, straight from the font file.
//!
//! Step for step what fontdue 0.9 does, so glyphs come out bit-identical to it: the same
//! curve flattening (in font units, for fontdue's default 40 px), the same bounds and bitmap
//! box, the same coverage accumulation, in the same float order. fontdue did all of this for
//! every glyph of a font when it loaded it, keeping the result: 18 MB for Segoe UI, 170 MB for
//! a CJK font. Here a glyph is flattened and drawn when it's first needed, and nothing is kept
//! but its bitmap.
//!
//! Derived from fontdue, Copyright (c) 2019 Joe C (mooman219), used under the MIT license:
//! `licenses/fontdue-LICENSE-MIT`.

use rustybuzz::ttf_parser::{Face, GlyphId, OutlineBuilder};

/// The pixel size fontdue's default settings flatten curves for.
const FLATTEN_SCALE: f32 = 40.0;
/// How far (in pixels at that size) a flattened curve may stray from the real one.
const FLATTEN_ERROR: f32 = 3.0;

/// A rasterized glyph's box, relative to the pen on the baseline (y up), in whole pixels.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) struct GlyphBox {
    pub xmin: i32,
    pub ymin: i32,
    pub width: usize,
    pub height: usize,
}

/// Rasterizes glyph `glyph` of `face` at `px` pixels per em: its box and its coverage
/// (0..=255 per pixel, rows top to bottom). Empty for glyphs without an outline.
pub(crate) fn rasterize(face: &Face, glyph: GlyphId, px: f32) -> (GlyphBox, Vec<u8>) {
    if px <= 0.0 {
        return (GlyphBox::default(), Vec::new());
    }
    let units_per_em = face.units_per_em() as f32;
    let mut g = Geometry::new(units_per_em);
    face.outline_glyph(glyph, &mut g);
    let outline = g.finish();

    let scale = px / units_per_em;
    let (bxmin, bymin, bw, bh) = (outline.xmin * scale, outline.ymin * scale, outline.width * scale, outline.height * scale);
    let mut offset_x = fract(bxmin + 0.0);
    let mut offset_y = fract(1.0 - fract(bh) - fract(bymin));
    if is_negative(offset_x) {
        offset_x += 1.0;
    }
    if is_negative(offset_y) {
        offset_y += 1.0;
    }
    let bbox = GlyphBox {
        xmin: as_i32(bxmin.floor()),
        ymin: as_i32(bymin.floor()),
        width: as_i32((bw + offset_x).ceil()) as usize,
        height: as_i32((bh + offset_y).ceil()) as usize,
    };
    if outline.v.is_empty() && outline.m.is_empty() {
        return (bbox, vec![0; bbox.width * bbox.height]);
    }
    let mut raster = Raster { w: bbox.width, a: vec![0.0; bbox.width * bbox.height + 3] };
    let params = [1.0 / scale, 1.0 / scale, scale, scale];
    let place = |c: [f32; 4]| [c[0] * scale + offset_x, c[1] * scale + offset_y, c[2] * scale + offset_x, c[3] * scale + offset_y];
    for line in &outline.v {
        raster.v_line(line, place(line.coords));
    }
    for line in &outline.m {
        let p = line.params;
        raster.m_line(line, place(line.coords), [p[0] * params[0], p[1] * params[1], p[2] * params[2], p[3] * params[3]]);
    }
    (bbox, raster.bitmap(bbox.width * bbox.height))
}

// fontdue's float helpers, as its SSE build computes them.

fn fract(v: f32) -> f32 {
    v - trunc(v)
}

/// Truncation through a 32-bit integer (out of range: the integer's minimum).
fn trunc(v: f32) -> f32 {
    if v.is_nan() || v.abs() >= 2_147_483_648.0 {
        -2_147_483_648.0
    } else {
        (v as i32) as f32
    }
}

/// Conversion that rounds to nearest even (only ever used on whole numbers).
fn as_i32(v: f32) -> i32 {
    v.round_ties_even() as i32
}

fn is_negative(v: f32) -> bool {
    v.to_bits() >= 0x8000_0000
}

fn copysign(v: f32, sign: f32) -> f32 {
    f32::from_bits((v.to_bits() & 0x7fff_ffff) | (sign.to_bits() & 0x8000_0000))
}

/// One edge of a flattened outline (relative to the outline's top-left, y down), with what
/// walking it across the pixel grid needs.
#[derive(Clone, Copy)]
struct Line {
    /// x0, y0, x1, y1.
    coords: [f32; 4],
    /// Moves an end one float down before truncating it (1) or not (0): start x, y; end x, y.
    nudge: [u32; 4],
    /// x, y of the first pixel boundary crossed, relative to the truncated start.
    adjust: [f32; 2],
    /// 1/dx, 1/dy, dx, dy.
    params: [f32; 4],
}

impl Line {
    fn new(x0: f32, y0: f32, x1: f32, y1: f32) -> Line {
        let (x_start_nudge, x_first_adj) = if x1 >= x0 { (0, 1.0) } else { (1, 0.0) };
        let (y_start_nudge, y_first_adj) = if y1 >= y0 { (0, 1.0) } else { (1, 0.0) };
        let x_end_nudge = u32::from(x1 > x0);
        let y_end_nudge = u32::from(y1 > y0);
        let (dx, dy) = (x1 - x0, y1 - y0);
        let tdx = if dx == 0.0 { f32::MAX } else { 1.0 / dx };
        Line {
            coords: [x0, y0, x1, y1],
            nudge: [x_start_nudge, y_start_nudge, x_end_nudge, y_end_nudge],
            adjust: [x_first_adj, y_first_adj],
            params: [tdx, 1.0 / dy, dx, dy],
        }
    }

    /// The pixel each end is in: the coords nudged and truncated.
    fn cells(&self, coords: [f32; 4]) -> [f32; 4] {
        let n = |i: usize| trunc(f32::from_bits(coords[i].to_bits().wrapping_sub(self.nudge[i])));
        [n(0), n(1), n(2), n(3)]
    }
}

/// A glyph's outline flattened into edges: vertical ones (`v`) and the rest (`m`).
struct Outline {
    v: Vec<Line>,
    m: Vec<Line>,
    xmin: f32,
    ymin: f32,
    width: f32,
    height: f32,
}

/// Collects a glyph's outline as edges, flattening curves.
struct Geometry {
    /// Edges as drawn (font units, y up): vertical ones, then the rest.
    v: Vec<[f32; 4]>,
    m: Vec<[f32; 4]>,
    /// xmin, xmax, ymin, ymax of the edges' ends (horizontal edges left out).
    bounds: [f32; 4],
    start: (f32, f32),
    prev: (f32, f32),
    /// Twice the signed area: which way the outline winds.
    area: f32,
    /// Flatness: how big (twice) the triangle a curve's middle makes may be.
    max_area: f32,
    /// Curve pieces left to flatten.
    stack: Vec<Piece>,
}

/// A stretch of a curve: its start point and parameter, its end point and parameter.
type Piece = ((f32, f32), f32, (f32, f32), f32);

impl Geometry {
    fn new(units_per_em: f32) -> Geometry {
        Geometry {
            v: Vec::new(),
            m: Vec::new(),
            bounds: [f32::MAX, f32::MIN, f32::MAX, f32::MIN],
            start: (0.0, 0.0),
            prev: (0.0, 0.0),
            area: 0.0,
            max_area: FLATTEN_ERROR * 2.0 * (units_per_em / FLATTEN_SCALE),
            stack: Vec::new(),
        }
    }

    fn push(&mut self, (sx, sy): (f32, f32), (ex, ey): (f32, f32)) {
        // Horizontal edges add no coverage (compared exactly, as bits).
        if sy.to_bits() == ey.to_bits() {
            return;
        }
        self.area += (ey - sy) * (ex + sx);
        if sx.to_bits() == ex.to_bits() {
            self.v.push([sx, sy, ex, ey]);
        } else {
            self.m.push([sx, sy, ex, ey]);
        }
        for (x, y) in [(sx, sy), (ex, ey)] {
            let b = &mut self.bounds;
            if x < b[0] {
                b[0] = x;
            }
            if x > b[1] {
                b[1] = x;
            }
            if y < b[2] {
                b[2] = y;
            }
            if y > b[3] {
                b[3] = y;
            }
        }
    }

    /// Splits the curve `point(t)` from the last point to `to` until every piece is flat.
    fn flatten(&mut self, to: (f32, f32), point: impl Fn(f32) -> (f32, f32)) {
        self.stack.push((self.prev, 0.0, to, 1.0));
        while let Some((a, at, c, ct)) = self.stack.pop() {
            let bt = (at + ct) * 0.5;
            let b = point(bt);
            let area = (b.0 - a.0) * (c.1 - a.1) - (c.0 - a.0) * (b.1 - a.1);
            if area.abs() > self.max_area {
                self.stack.push((a, at, b, bt));
                self.stack.push((b, bt, c, ct));
            } else {
                self.push(a, c);
            }
        }
        self.prev = to;
    }

    /// The edges relative to the outline's top-left with y down, wound the way the
    /// rasterizer expects.
    fn finish(self) -> Outline {
        if self.v.is_empty() && self.m.is_empty() {
            return Outline { v: Vec::new(), m: Vec::new(), xmin: 0.0, ymin: 0.0, width: 0.0, height: 0.0 };
        }
        let [xmin, xmax, ymin, ymax] = self.bounds;
        let reverse = self.area > 0.0;
        let place = |&[x0, y0, x1, y1]: &[f32; 4]| {
            let (x0, y0, x1, y1) = if reverse { (x1, y1, x0, y0) } else { (x0, y0, x1, y1) };
            Line::new(x0 - xmin, (y0 - ymax).abs(), x1 - xmin, (y1 - ymax).abs())
        };
        Outline {
            v: self.v.iter().map(place).collect(),
            m: self.m.iter().map(place).collect(),
            xmin,
            ymin,
            width: xmax - xmin,
            height: ymax - ymin,
        }
    }
}

impl OutlineBuilder for Geometry {
    fn move_to(&mut self, x: f32, y: f32) {
        self.start = (x, y);
        self.prev = (x, y);
    }

    fn line_to(&mut self, x: f32, y: f32) {
        self.push(self.prev, (x, y));
        self.prev = (x, y);
    }

    fn quad_to(&mut self, x1: f32, y1: f32, x: f32, y: f32) {
        let (a, b, c) = (self.prev, (x1, y1), (x, y));
        self.flatten(c, |t| {
            let tm = 1.0 - t;
            let (ka, kb, kc) = (tm * tm, 2.0 * tm * t, t * t);
            (ka * a.0 + kb * b.0 + kc * c.0, ka * a.1 + kb * b.1 + kc * c.1)
        });
    }

    fn curve_to(&mut self, x1: f32, y1: f32, x2: f32, y2: f32, x: f32, y: f32) {
        let (a, b, c, d) = (self.prev, (x1, y1), (x2, y2), (x, y));
        self.flatten(d, |t| {
            let tm = 1.0 - t;
            let (ka, kb, kc, kd) = (tm * tm * tm, 3.0 * (tm * tm) * t, 3.0 * tm * (t * t), t * t * t);
            (ka * a.0 + kb * b.0 + kc * c.0 + kd * d.0, ka * a.1 + kb * b.1 + kc * c.1 + kd * d.1)
        });
    }

    fn close(&mut self) {
        if self.start != self.prev {
            self.push(self.prev, self.start);
        }
        self.prev = self.start;
    }
}

/// Signed coverage per pixel (plus 3 spare cells, as fontdue reads them), summed along
/// each row into the bitmap.
struct Raster {
    w: usize,
    a: Vec<f32>,
}

impl Raster {
    fn add(&mut self, index: i32, height: f32, mid_x: f32) {
        let i = index as usize;
        if index < 0 || i + 1 >= self.a.len() {
            return;
        }
        let m = height * mid_x;
        self.a[i] += height - m;
        self.a[i + 1] += m;
    }

    fn v_line(&mut self, line: &Line, c: [f32; 4]) {
        let (x0, y0, y1) = (c[0], c[1], c[3]);
        let [start_x, start_y, end_x, end_y] = line.cells(c);
        let mut target_y = start_y + line.adjust[1];
        let sy = copysign(1.0, y1 - y0);
        let w = self.w as f32;
        let mut y_prev = y0;
        let mut index = as_i32(start_x + start_y * w);
        let index_y_inc = as_i32(copysign(w, sy));
        let mut dist = as_i32((start_y - end_y).abs());
        let mid_x = fract(x0);
        while dist > 0 {
            dist -= 1;
            self.add(index, y_prev - target_y, mid_x);
            index += index_y_inc;
            y_prev = target_y;
            target_y += sy;
        }
        self.add(as_i32(end_x + end_y * w), y_prev - y1, mid_x);
    }

    fn m_line(&mut self, line: &Line, c: [f32; 4], [tdx, tdy, dx, dy]: [f32; 4]) {
        let [x0, y0, x1, y1] = c;
        let [start_x, start_y, end_x, end_y] = line.cells(c);
        let (mut target_x, mut target_y) = (start_x + line.adjust[0], start_y + line.adjust[1]);
        let sx = copysign(1.0, tdx);
        let sy = copysign(1.0, tdy);
        let mut tmx = tdx * (target_x - x0);
        let mut tmy = tdy * (target_y - y0);
        let (tdx, tdy) = (tdx.abs(), tdy.abs());
        let w = self.w as f32;
        let (mut x_prev, mut y_prev) = (x0, y0);
        let mut index = as_i32(start_x + start_y * w);
        let index_x_inc = as_i32(sx);
        let index_y_inc = as_i32(copysign(w, sy));
        let mut dist = as_i32((start_x - end_x).abs() + (start_y - end_y).abs());
        while dist > 0 {
            dist -= 1;
            let prev_index = index;
            let (x_next, y_next);
            if tmx < tmy {
                y_next = tmx * dy + y0;
                x_next = target_x;
                tmx += tdx;
                target_x += sx;
                index += index_x_inc;
            } else {
                y_next = target_y;
                x_next = tmy * dx + x0;
                tmy += tdy;
                target_y += sy;
                index += index_y_inc;
            }
            self.add(prev_index, y_prev - y_next, fract((x_prev + x_next) / 2.0));
            x_prev = x_next;
            y_prev = y_next;
        }
        self.add(as_i32(end_x + end_y * w), y_prev - y1, fract((x_prev + x1) / 2.0));
    }

    /// Running sums of the cells, four at a time in the order fontdue's SSE code adds them,
    /// as coverage bytes.
    fn bitmap(&self, len: usize) -> Vec<u8> {
        let mut out = vec![0u8; len.div_ceil(4) * 4];
        let mut offset = 0.0f32;
        for (i, block) in out.as_chunks_mut::<4>().0.iter_mut().enumerate() {
            let a = &self.a[i * 4..i * 4 + 4];
            let s = [a[0] + 0.0, a[1] + a[0], a[2] + a[1], a[3] + a[2]];
            let s = [s[0] + 0.0, s[1] + 0.0, s[2] + s[0], s[3] + s[1]];
            let s = [s[0] + offset, s[1] + offset, s[2] + offset, s[3] + offset];
            for (o, x) in block.iter_mut().zip(s) {
                let y = (x * 255.9).abs();
                let i = if y.is_nan() || y >= 2_147_483_648.0 { i32::MIN } else { y as i32 };
                *o = i.clamp(0, 255) as u8;
            }
            offset = s[3];
        }
        out.truncate(len);
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Every char of the bundled fonts at many sizes: the same box, advance and coverage as
    /// fontdue, to the byte. Only on x86: what plume computes is fontdue's SSE build (the same
    /// on every CPU); fontdue elsewhere rounds through other helpers.
    #[test]
    #[cfg(any(target_arch = "x86", target_arch = "x86_64"))]
    fn glyphs_match_fontdue_exactly() {
        let fonts: [&[u8]; 2] = [
            include_bytes!("../examples/assets/dove/Inter-Regular.ttf"),
            include_bytes!("../examples/assets/dove/JetBrainsMono-Regular.ttf"),
        ];
        let mut checked = 0;
        for data in fonts {
            let face = Face::parse(data, 0).unwrap();
            let reference = fontdue::Font::from_bytes(data, fontdue::FontSettings::default()).unwrap();
            for c in (0x20u32..0x250).chain(0x2000..0x2070).chain(0x2190..0x2200).filter_map(char::from_u32) {
                let Some(glyph) = face.glyph_index(c) else { continue };
                for px in [7.0, 9.5, 12.0, 13.5, 16.0, 20.25, 27.0, 33.75, 40.5, 64.0, 97.0] {
                    let (m, expected) = reference.rasterize_indexed(glyph.0, px);
                    let (b, got) = rasterize(&face, glyph, px);
                    assert_eq!((b.xmin, b.ymin, b.width, b.height), (m.xmin, m.ymin, m.width, m.height), "{c:?} at {px}");
                    assert!(got == expected, "{c:?} at {px}: coverage differs");
                    checked += 1;
                }
            }
        }
        assert!(checked > 5000, "{checked}");
    }

    /// The same against the system's fonts that exist here (CFF / cubic outlines and font
    /// collections included): `cargo test --lib -- --ignored`.
    #[test]
    #[ignore = "depends on the system's fonts"]
    fn system_fonts_match_fontdue_exactly() {
        let dirs = ["C:/Windows/Fonts", "/System/Library/Fonts", "/usr/share/fonts/truetype/dejavu"];
        let files = ["segoeui.ttf", "seguisb.ttf", "consola.ttf", "DSISO1.otf", "SourceHanSansJP-Bold.otf", "msyh.ttc", "SFNS.ttf", "DejaVuSans.ttf"];
        let mut checked = 0;
        for path in dirs.iter().flat_map(|d| files.iter().map(move |f| format!("{d}/{f}"))) {
            let Ok(data) = std::fs::read(&path) else { continue };
            let face = Face::parse(&data, 0).unwrap();
            let reference = fontdue::Font::from_bytes(data.as_slice(), fontdue::FontSettings::default()).unwrap();
            let chars = (0x20u32..0x180).chain(0x3041..0x3060).chain(0x4E00..0x4E40).chain(0xAC00..0xAC20).filter_map(char::from_u32);
            for c in chars {
                let Some(glyph) = face.glyph_index(c) else { continue };
                for px in [12.0, 13.5, 20.25, 27.0, 64.0] {
                    let (m, expected) = reference.rasterize_indexed(glyph.0, px);
                    let (b, got) = rasterize(&face, glyph, px);
                    assert_eq!((b.xmin, b.ymin, b.width, b.height), (m.xmin, m.ymin, m.width, m.height), "{path} {c:?} at {px}");
                    assert!(got == expected, "{path} {c:?} at {px}: coverage differs");
                    checked += 1;
                }
            }
        }
        eprintln!("{checked} glyphs identical");
    }
}
