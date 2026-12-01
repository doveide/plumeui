//! Damage tracking: which part of the canvas must be repainted to turn the previous frame
//! into the new one.
//!
//! The target is cut into `TILE`-px tiles. Every primitive that reaches the canvas mixes a
//! hash of its complete GPU description (instance data with clip, opacity and transform
//! already resolved; layer and backdrop parameters) into the hash of each tile its visual
//! extent touches, in painting order. A tile whose final hash differs from the previous
//! frame's is dirty. Effect layers hash their whole content into one value that is stamped on
//! every tile of their composite (a glow anywhere in the layer can reach any of its pixels),
//! and a backdrop blur mixes in the hashes of every tile it reads, so a change under the
//! glass dirties the glass.
//!
//! Dirty tiles are merged into a few disjoint rects. Repainting a rect that touches a backdrop
//! blur needs the blur's whole source region repainted first (outside the damage the canvas
//! holds the previous *final* image, not what lay under the glass), so such rects grow to
//! cover the source region.

use super::build::{BackdropJob, Frame, Instance, LayerJob, Op, KIND_IMAGE, KIND_STROKE};
use crate::assets::Images;

/// Tile edge in physical px.
pub(crate) const TILE: u32 = 64;
/// Most damage rects; more are merged.
const MAX_RECTS: usize = 16;
/// What one more damage rect costs, in repainted px: each rect repeats the draw calls it
/// touches. Rects merge when their bounding box wastes fewer pixels than this.
const RECT_COST: u64 = 128 * 128;
/// Above this many raw tile rects, the damage is simply their bounding box.
const MAX_RAW_RECTS: usize = 64;

const SEED: u64 = 0x9e37_79b9_7f4a_7c15;

/// An integer rect in physical px: `x0..x1` × `y0..y1`.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) struct PxRect {
    pub x0: u32,
    pub y0: u32,
    pub x1: u32,
    pub y1: u32,
}

impl PxRect {
    pub const EMPTY: PxRect = PxRect { x0: 0, y0: 0, x1: 0, y1: 0 };

    pub fn new(x0: u32, y0: u32, x1: u32, y1: u32) -> PxRect {
        PxRect { x0, y0, x1, y1 }
    }

    /// The pixels touched by a float rect (rounded out, negative parts dropped).
    pub fn cover(min_x: f32, min_y: f32, max_x: f32, max_y: f32) -> PxRect {
        if !(max_x > min_x && max_y > min_y) {
            return PxRect::EMPTY;
        }
        let lo = |v: f32| v.floor().max(0.0) as u32;
        let hi = |v: f32| v.ceil().max(0.0) as u32;
        PxRect { x0: lo(min_x), y0: lo(min_y), x1: hi(max_x), y1: hi(max_y) }
    }

    pub fn width(&self) -> u32 {
        self.x1.saturating_sub(self.x0)
    }
    pub fn height(&self) -> u32 {
        self.y1.saturating_sub(self.y0)
    }
    pub fn is_empty(&self) -> bool {
        self.x1 <= self.x0 || self.y1 <= self.y0
    }
    pub fn area(&self) -> u64 {
        self.width() as u64 * self.height() as u64
    }
    pub fn intersect(&self, o: &PxRect) -> PxRect {
        PxRect { x0: self.x0.max(o.x0), y0: self.y0.max(o.y0), x1: self.x1.min(o.x1), y1: self.y1.min(o.y1) }
    }
    pub fn intersects(&self, o: &PxRect) -> bool {
        !self.intersect(o).is_empty()
    }
    /// Bounding box (an empty side is ignored).
    pub fn union(&self, o: &PxRect) -> PxRect {
        if self.is_empty() {
            return *o;
        }
        if o.is_empty() {
            return *self;
        }
        PxRect { x0: self.x0.min(o.x0), y0: self.y0.min(o.y0), x1: self.x1.max(o.x1), y1: self.y1.max(o.y1) }
    }

    /// Pushes `self` minus `o` as up to 4 disjoint rects: full-width bands above and below
    /// `o`, then the parts left and right of it.
    pub fn subtract(&self, o: &PxRect, out: &mut Vec<PxRect>) {
        let i = self.intersect(o);
        if i.is_empty() {
            out.push(*self);
            return;
        }
        let push = |out: &mut Vec<PxRect>, r: PxRect| {
            if !r.is_empty() {
                out.push(r);
            }
        };
        push(out, PxRect::new(self.x0, self.y0, self.x1, i.y0));
        push(out, PxRect::new(self.x0, i.y1, self.x1, self.y1));
        push(out, PxRect::new(self.x0, i.y0, i.x0, i.y1));
        push(out, PxRect::new(i.x1, i.y0, self.x1, i.y1));
    }
}

/// Pixels a ui instance can paint: its quad, cut by its clip (anti-aliased clip edges reach
/// half a pixel out).
pub(crate) fn instance_extent(i: &Instance) -> PxRect {
    let b = i.bounds;
    let (mut x0, mut y0, mut x1, mut y1) = if i.kind & 0xff == KIND_STROKE {
        // Endpoints of the segment; the quad extends `params[1]` around it.
        let e = i.params[1];
        (b[0].min(b[2]) - e, b[1].min(b[3]) - e, b[0].max(b[2]) + e, b[1].max(b[3]) + e)
    } else {
        (b[0], b[1], b[2], b[3])
    };
    let c = i.clip;
    x0 = x0.max(c[0] - 1.0);
    y0 = y0.max(c[1] - 1.0);
    x1 = x1.min(c[2] + 1.0);
    y1 = y1.min(c[3] + 1.0);
    PxRect::cover(x0, y0, x1, y1)
}

/// Pixels a backdrop composite paints (its visible rect).
pub(crate) fn backdrop_extent(job: &BackdropJob) -> PxRect {
    let v = job.rect.intersect(&job.clip);
    PxRect::cover(v.min.x, v.min.y, v.max.x, v.max.y)
}

/// Pixels a backdrop reads from its target.
fn backdrop_source(job: &BackdropJob) -> PxRect {
    let [x, y, w, h] = job.region;
    PxRect::new(x, y, x + w, y + h)
}

/// Pixels a layer composite paints into its parent.
pub(crate) fn layer_extent(job: &LayerJob) -> PxRect {
    let [x, y, w, h] = job.region;
    let c = &job.clip;
    PxRect::new(x, y, x + w, y + h).intersect(&PxRect::cover(c.min.x - 1.0, c.min.y - 1.0, c.max.x + 1.0, c.max.y + 1.0))
}

/// Order-sensitive mixing step (FxHash). For a fixed `h` it is a bijection of `w` and vice
/// versa, so two sequences that differ in a single word never collide.
fn mix(h: u64, w: u64) -> u64 {
    (h.rotate_left(5) ^ w).wrapping_mul(0x517c_c1b7_2722_0a95)
}

fn mix_words(mut h: u64, words: &[u32]) -> u64 {
    for pair in words.chunks(2) {
        let w = pair[0] as u64 | (pair.get(1).copied().unwrap_or(0) as u64) << 32;
        h = mix(h, w);
    }
    h
}

fn mix_f32s(h: u64, v: &[f32]) -> u64 {
    v.iter().fold(h, |h, f| mix(h, f.to_bits() as u64))
}

fn hash_instance(i: &Instance) -> u64 {
    let words: [u64; 16] = bytemuck::cast(*i);
    // Four independent chains (they run in parallel on the CPU), then combined: a change of a
    // single word still changes the hash.
    let mut h = [SEED, SEED ^ 1, SEED ^ 2, SEED ^ 3];
    for chunk in words.as_chunks::<4>().0 {
        for (h, &w) in h.iter_mut().zip(chunk) {
            *h = mix(*h, w);
        }
    }
    mix(mix(mix(h[0], h[1]), h[2]), h[3])
}

fn hash_backdrop(job: &BackdropJob) -> u64 {
    let r = &job.rect;
    let c = &job.clip;
    let h = mix_f32s(SEED ^ 1, &[r.min.x, r.min.y, r.max.x, r.max.y, c.min.x, c.min.y, c.max.x, c.max.y]);
    let h = mix_f32s(h, &job.radii);
    let h = mix_f32s(h, &[job.radius, job.saturation, job.brightness, job.noise]);
    mix_words(h, &job.region)
}

fn hash_layer(job: &LayerJob) -> u64 {
    let c = &job.clip;
    let mut h = mix_words(SEED ^ 2, &job.region);
    h = mix_f32s(h, &[c.min.x, c.min.y, c.max.x, c.max.y, job.opacity, job.blur]);
    if let Some(g) = &job.glow {
        h = mix_f32s(h, &g.color.unwrap_or([-1.0; 4]));
        h = mix_f32s(h, &[g.radius, g.intensity, g.over as u32 as f32]);
    }
    if let Some(s) = &job.shadow {
        h = mix_f32s(h, &s.color);
        h = mix_f32s(h, &[s.radius, s.offset.x, s.offset.y]);
    }
    if let Some(m) = &job.matrix {
        for row in m {
            h = mix_f32s(h, row);
        }
    }
    h
}

/// Tile hashes of the last painted frame and the damage of the current one.
#[derive(Default)]
pub(crate) struct Damage {
    size: (u32, u32),
    cols: u32,
    rows: u32,
    /// Tile hashes of the frame the canvas holds (valid when `valid`).
    prev: Vec<u64>,
    cur: Vec<u64>,
    valid: bool,
    layers: Vec<u64>,
    /// Pixels each op paints on the main target (empty inside layers and for non-draws).
    pub op_bounds: Vec<PxRect>,
    /// Disjoint rects to repaint this frame (empty: nothing changed).
    pub rects: Vec<PxRect>,
    /// True when `rects` is the whole target.
    pub full: bool,
    /// Scratch rects for merging and cutting (kept to reuse their allocations).
    work: Vec<PxRect>,
    next: Vec<PxRect>,
}

impl Damage {
    /// Physical px repainted this frame.
    pub fn area(&self) -> u64 {
        self.rects.iter().map(PxRect::area).sum()
    }

    /// Whole-target damage without tracking (the next `compute` repaints everything too).
    pub fn set_full(&mut self, size: (u32, u32)) {
        self.valid = false;
        self.rects.clear();
        self.rects.push(PxRect::new(0, 0, size.0, size.1));
        self.full = true;
        self.op_bounds.clear();
    }

    /// Repaints the whole target this frame, the tile hashes staying as computed (they describe
    /// the frame wherever it's painted).
    pub fn widen_to_full(&mut self, size: (u32, u32)) {
        self.rects.clear();
        self.rects.push(PxRect::new(0, 0, size.0, size.1));
        self.full = true;
    }

    /// Hashes `frame` and compares with the previous frame. `full` forces a whole-target
    /// repaint (resize, atlas reset, first frame...).
    pub fn compute(&mut self, frame: &Frame, images: &Images, size: (u32, u32), full: bool) {
        let screen = PxRect::new(0, 0, size.0, size.1);
        if size != self.size {
            self.size = size;
            self.cols = size.0.div_ceil(TILE);
            self.rows = size.1.div_ceil(TILE);
            self.valid = false;
        }
        let tiles = (self.cols * self.rows) as usize;
        self.cur.clear();
        self.cur.resize(tiles, SEED);
        self.op_bounds.clear();
        self.layers.clear();

        for op in &frame.ops {
            let mut bounds = PxRect::EMPTY;
            match op {
                Op::Draw { range, image } => {
                    // Image instances depend on the image's pixels, not just on its id.
                    let image_key = image.map(|id| mix(id.0 as u64, images.get(id).map_or(0, |d| d.generation)));
                    for inst in &frame.instances[range.start as usize..range.end as usize] {
                        let mut h = hash_instance(inst);
                        if let Some(k) = image_key {
                            if inst.kind & 0xff == KIND_IMAGE {
                                h = mix(h, k);
                            }
                        }
                        if let Some(acc) = self.layers.last_mut() {
                            *acc = mix(*acc, h);
                            continue;
                        }
                        let e = instance_extent(inst).intersect(&screen);
                        if !e.is_empty() {
                            bounds = bounds.union(&e);
                            self.stamp(e, h);
                        }
                    }
                }
                Op::Backdrop(i) => {
                    let job = &frame.backdrops[*i];
                    let h = hash_backdrop(job);
                    if let Some(acc) = self.layers.last_mut() {
                        // Reads the layer painted so far.
                        let h = mix(h, *acc);
                        *acc = mix(*acc, h);
                    } else {
                        let h = mix(h, self.gather(backdrop_source(job).intersect(&screen)));
                        bounds = backdrop_extent(job).intersect(&screen);
                        self.stamp(bounds, h);
                    }
                }
                Op::BeginLayer(i) => self.layers.push(hash_layer(&frame.layers[*i])),
                Op::EndLayer(i) => {
                    let h = self.layers.pop().unwrap_or(SEED);
                    if let Some(acc) = self.layers.last_mut() {
                        *acc = mix(*acc, h);
                    } else {
                        bounds = layer_extent(&frame.layers[*i]).intersect(&screen);
                        self.stamp(bounds, h);
                    }
                }
            }
            self.op_bounds.push(bounds);
        }

        self.rects.clear();
        self.full = full || !self.valid;
        if self.full {
            self.rects.push(screen);
        } else {
            self.dirty_rects(screen);
            self.settle(frame, screen);
            self.full = self.rects.len() == 1 && self.rects[0] == screen;
        }
        std::mem::swap(&mut self.prev, &mut self.cur);
        self.valid = true;
    }

    /// Mixes `h` into every tile `r` touches.
    fn stamp(&mut self, r: PxRect, h: u64) {
        if r.is_empty() {
            return;
        }
        let (c0, c1) = (r.x0 / TILE, (r.x1 - 1) / TILE);
        let (r0, r1) = (r.y0 / TILE, (r.y1 - 1) / TILE);
        for row in r0..=r1.min(self.rows - 1) {
            let base = (row * self.cols) as usize;
            for col in c0..=c1.min(self.cols - 1) {
                let t = &mut self.cur[base + col as usize];
                *t = mix(*t, h);
            }
        }
    }

    /// Combined current hash of every tile `r` touches.
    fn gather(&self, r: PxRect) -> u64 {
        let mut h = SEED;
        if r.is_empty() {
            return h;
        }
        for row in r.y0 / TILE..=((r.y1 - 1) / TILE).min(self.rows - 1) {
            let base = (row * self.cols) as usize;
            for col in r.x0 / TILE..=((r.x1 - 1) / TILE).min(self.cols - 1) {
                h = mix(h, self.cur[base + col as usize]);
            }
        }
        h
    }

    /// Runs of dirty tiles, stacked vertically where they line up.
    fn dirty_rects(&mut self, screen: PxRect) {
        // Rects in tile units, converted to px at the end.
        for row in 0..self.rows {
            let base = (row * self.cols) as usize;
            let mut col = 0;
            let row_start = self.rects.len();
            while col < self.cols {
                if self.cur[base + col as usize] == self.prev[base + col as usize] {
                    col += 1;
                    continue;
                }
                let c0 = col;
                while col < self.cols && self.cur[base + col as usize] != self.prev[base + col as usize] {
                    col += 1;
                }
                // Extend a rect ending at the previous row with exactly this span.
                if let Some(r) = self.rects[..row_start].iter_mut().find(|r| r.x0 == c0 && r.x1 == col && r.y1 == row) {
                    r.y1 = row + 1;
                } else {
                    self.rects.push(PxRect::new(c0, row, col, row + 1));
                }
            }
            if self.rects.len() > MAX_RAW_RECTS {
                break;
            }
        }
        if self.rects.len() > MAX_RAW_RECTS {
            // Scattered changes: one bounding box of every dirty tile.
            let mut bbox = PxRect::EMPTY;
            for row in 0..self.rows {
                for col in 0..self.cols {
                    let i = (row * self.cols + col) as usize;
                    if self.cur[i] != self.prev[i] {
                        bbox = bbox.union(&PxRect::new(col, row, col + 1, row + 1));
                    }
                }
            }
            self.rects.clear();
            self.rects.push(bbox);
        }
        for r in &mut self.rects {
            *r = PxRect::new(r.x0 * TILE, r.y0 * TILE, r.x1 * TILE, r.y1 * TILE).intersect(&screen);
        }
    }

    /// Merges the rects into a few disjoint ones and grows them over the source of every
    /// backdrop blur they touch.
    fn settle(&mut self, frame: &Frame, screen: PxRect) {
        loop {
            merge(&mut self.rects, &mut self.work);
            let mut grew = false;
            for job in frame.backdrops.iter().filter(|j| j.target == super::build::MAIN_TARGET) {
                let ext = backdrop_extent(job).intersect(&screen);
                if ext.is_empty() || !self.rects.iter().any(|r| r.intersects(&ext)) {
                    continue;
                }
                let need = ext.union(&backdrop_source(job)).intersect(&screen);
                if !covered(need, &self.rects, &mut self.work, &mut self.next) {
                    self.rects.push(need);
                    grew = true;
                }
            }
            if !grew {
                break;
            }
        }
    }
}

/// Whether the union of `rects` covers all of `r` (`work` and `next` are scratch).
fn covered(r: PxRect, rects: &[PxRect], work: &mut Vec<PxRect>, next: &mut Vec<PxRect>) -> bool {
    work.clear();
    work.push(r);
    for o in rects {
        next.clear();
        for p in work.iter() {
            p.subtract(o, next);
        }
        std::mem::swap(work, next);
        if work.is_empty() {
            return true;
        }
    }
    false
}

/// Makes the rects pairwise disjoint and at most `MAX_RECTS`, covering at least what they
/// covered, at about the least cost: a rect costs its area plus [`RECT_COST`]. Overlapping
/// rects become their bounding box, or the second is cut around the first when the box
/// would waste more than the extra rects cost and the pieces fit in `MAX_RECTS` (a box of
/// two overlapping windows can be most of the screen). Disjoint pairs are merged, least
/// waste first, while there are too many, or when that saves cost and the box overlaps no
/// other rect. Rects filling 90% of their bounding box end up as that box. `pieces` is scratch.
fn merge(rects: &mut Vec<PxRect>, pieces: &mut Vec<PxRect>) {
    // A safety net: should cutting and merging ever undo each other, overlapping rects are
    // just merged after this many steps, which always ends.
    let mut steps = 0;
    loop {
        steps += 1;
        let n = rects.len();
        let mut overlap = None;
        let mut best: Option<(usize, usize, u64)> = None;
        'pairs: for i in 0..n {
            for j in i + 1..n {
                let (a, b) = (rects[i], rects[j]);
                let u = a.union(&b);
                let inter = a.intersect(&b);
                if !inter.is_empty() {
                    overlap = Some((i, j, u.area() - (a.area() + b.area() - inter.area())));
                    break 'pairs;
                }
                let waste = u.area() - (a.area() + b.area());
                if n > MAX_RECTS {
                    if best.is_none_or(|(_, _, w)| waste < w) {
                        best = Some((i, j, waste));
                    }
                } else if waste <= RECT_COST
                    && best.is_none_or(|(_, _, w)| waste < w)
                    // A box over a third rect would be cut again: cutting and merging back
                    // would never end.
                    && !rects.iter().enumerate().any(|(k, r)| k != i && k != j && r.intersects(&u))
                {
                    best = Some((i, j, waste));
                }
            }
        }
        if let Some((i, j, waste)) = overlap {
            let (a, b) = (rects[i], rects[j]);
            pieces.clear();
            b.subtract(&a, pieces);
            if waste <= RECT_COST * pieces.len() as u64 || n - 1 + pieces.len() > MAX_RECTS || steps > 256 {
                rects[i] = a.union(&b);
                rects.swap_remove(j);
            } else {
                rects.swap_remove(j);
                rects.extend_from_slice(pieces);
            }
            continue;
        }
        let Some((i, j, _)) = best else {
            // Rects that nearly fill their bounding box become that box: on Intel, repeating
            // every draw per rect cost more (2-3 ms in bench `ide`) than painting the gaps.
            let area: u64 = rects.iter().map(PxRect::area).sum();
            let bbox = rects.iter().fold(PxRect::EMPTY, |b, r| b.union(r));
            if rects.len() > 1 && area * 10 >= bbox.area() * 9 {
                rects.clear();
                rects.push(bbox);
            }
            return;
        };
        rects[i] = rects[i].union(&rects[j]);
        rects.swap_remove(j);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::assets::Assets;
    use crate::geom::{vec2, Color, Rect};
    use crate::paint::{BackdropBlur, DrawList, Effect, Glow};
    use crate::render::build::BuildParams;

    const SIZE: (u32, u32) = (800, 600);

    struct Tracker {
        assets: Assets,
        frame: Frame,
        damage: Damage,
    }

    impl Tracker {
        fn new() -> Tracker {
            Tracker { assets: Assets::new(), frame: Frame::default(), damage: Damage::default() }
        }
        /// Builds and diffs `list`; returns the damage rects.
        fn frame(&mut self, list: &DrawList) -> Vec<PxRect> {
            let params = BuildParams { scale: 1.0, target_size: SIZE, allow_blur: true, blending: crate::render::Blending::Linear };
            self.frame.build(list, &mut self.assets, &params);
            self.damage.compute(&self.frame, &self.assets.images, SIZE, false);
            self.damage.rects.clone()
        }
    }

    fn covers(rects: &[PxRect], r: PxRect) -> bool {
        // Every pixel of `r` is in some rect (rects are disjoint, so areas add up).
        let inside: u64 = rects.iter().map(|d| d.intersect(&r).area()).sum();
        inside == r.area()
    }

    fn disjoint(rects: &[PxRect]) -> bool {
        rects.iter().enumerate().all(|(i, a)| rects[i + 1..].iter().all(|b| !a.intersects(b)))
    }

    fn scene(d: &mut DrawList, x: f32) {
        d.rect(Rect::from_xywh(0.0, 0.0, 800.0, 600.0), 0.0, Color::hex(0x202020));
        d.rect(Rect::from_xywh(x, 300.0, 50.0, 40.0), 6.0, Color::WHITE);
        d.text(vec2(500.0, 20.0), "static", crate::text::FontId::UI, 14.0, Color::WHITE);
    }

    #[test]
    fn cut_pieces_are_not_merged_back() {
        // Dirty tiles of a showcase frame plus three glass windows' blur sources: cutting a
        // source around a tile rect left pieces whose box overlapped it again, and the cycle
        // ended in one full-screen rect.
        let input = [
            (0, 0, 448, 192),
            (2176, 192, 3072, 768),
            (1408, 320, 1792, 640),
            (1088, 704, 2112, 896),
            (192, 768, 960, 1088),
            (2752, 832, 3008, 896),
            (2112, 1408, 3136, 1792),
            (1088, 896, 3136, 1152),
            (2112, 1152, 3136, 1216),
            (0, 1216, 3136, 1408),
            (128, 1408, 1536, 1472),
            (186, 757, 897, 1093),
            (2110, 910, 3140, 1790),
            (2160, 160, 3090, 765),
        ]
        .map(|(a, b, c, d)| PxRect::new(a, b, c, d));
        let mut rects = input.to_vec();
        merge(&mut rects, &mut Vec::new());
        assert!(disjoint(&rects), "{rects:?}");
        assert!(rects.len() <= MAX_RECTS, "{rects:?}");
        for r in input {
            assert!(covers(&rects, r), "{r:?} not in {rects:?}");
        }
        let area: u64 = rects.iter().map(PxRect::area).sum();
        assert!(area * 10 < 3140 * 1792 * 7, "{rects:?}");
    }

    #[test]
    fn first_frame_is_full_and_unchanged_frame_is_empty() {
        let mut t = Tracker::new();
        let mut d = DrawList::new();
        scene(&mut d, 100.0);
        assert_eq!(t.frame(&d), vec![PxRect::new(0, 0, 800, 600)]);
        assert!(t.damage.full);
        assert!(t.frame(&d).is_empty());
        assert!(t.frame(&d).is_empty());
    }

    #[test]
    fn moving_a_rect_dirties_old_and_new_bounds_only() {
        let mut t = Tracker::new();
        let mut d = DrawList::new();
        scene(&mut d, 100.0);
        t.frame(&d);
        d.clear();
        scene(&mut d, 400.0);
        let rects = t.frame(&d);
        assert!(disjoint(&rects));
        assert!(covers(&rects, PxRect::new(99, 299, 151, 341)), "{rects:?}");
        assert!(covers(&rects, PxRect::new(399, 299, 451, 341)), "{rects:?}");
        let area: u64 = rects.iter().map(PxRect::area).sum();
        assert!(area <= 4 * (TILE * TILE) as u64 * 2, "{rects:?}");
        // The text far away is untouched.
        assert!(!rects.iter().any(|r| r.intersects(&PxRect::new(500, 20, 540, 36))));
    }

    #[test]
    fn glow_change_dirties_its_spread() {
        let mut t = Tracker::new();
        let logo = Rect::from_xywh(200.0, 200.0, 100.0, 40.0);
        let frame = |radius: f32| {
            let mut d = DrawList::new();
            d.rect(Rect::from_xywh(0.0, 0.0, 800.0, 600.0), 0.0, Color::hex(0x202020));
            d.push_effect(Effect { glow: Some(Glow { color: None, radius, intensity: 1.0, over: false }), ..Effect::new(logo) });
            d.rect(logo, 4.0, Color::WHITE);
            d.pop_effect();
            d
        };
        t.frame(&frame(8.0));
        let rects = t.frame(&frame(16.0));
        // The glow reaches ~1.5 radius beyond the content.
        let spread = 1.5 * 16.0;
        let reach = PxRect::cover(logo.min.x - spread, logo.min.y - spread, logo.max.x + spread, logo.max.y + spread);
        assert!(covers(&rects, reach), "{rects:?} vs {reach:?}");
        assert!(rects.iter().all(|r| r.intersects(&reach)));
        assert!(t.frame(&frame(16.0)).is_empty());
    }

    #[test]
    fn change_under_backdrop_blur_dirties_the_blur_and_its_source() {
        let mut t = Tracker::new();
        let glass = Rect::from_xywh(300.0, 100.0, 300.0, 300.0);
        let frame = |x: f32| {
            let mut d = DrawList::new();
            d.rect(Rect::from_xywh(0.0, 0.0, 800.0, 600.0), 0.0, Color::hex(0x202020));
            // Content under the glass, then the glass.
            d.rect(Rect::from_xywh(x, 200.0, 20.0, 20.0), 0.0, Color::WHITE);
            d.backdrop(BackdropBlur::new(glass, 12.0, 20.0, Color::WHITE.with_alpha(0.1)));
            d
        };
        t.frame(&frame(350.0));
        let rects = t.frame(&frame(360.0));
        assert!(disjoint(&rects));
        // The whole glass repaints, along with the blur's source margin around it.
        assert!(covers(&rects, PxRect::new(280, 80, 620, 420)), "{rects:?}");
        assert!(t.frame(&frame(360.0)).is_empty());

        // A change outside the glass that the blur doesn't read leaves it alone.
        let mut d = frame(360.0);
        d.rect(Rect::from_xywh(10.0, 500.0, 20.0, 20.0), 0.0, Color::WHITE);
        let rects = t.frame(&d);
        assert!(!rects.is_empty() && !rects.iter().any(|r| r.intersects(&PxRect::new(300, 100, 600, 400))), "{rects:?}");
    }

    #[test]
    fn image_content_change_dirties_the_image() {
        let mut t = Tracker::new();
        let image = t.assets.images.add_rgba(2, 2, vec![255; 16]);
        let mut d = DrawList::new();
        d.image(Rect::from_xywh(10.0, 10.0, 100.0, 100.0), image, 0.0, Color::WHITE);
        t.frame(&d);
        assert!(t.frame(&d).is_empty());
        t.assets.images.update_rgba(image, 2, 2, vec![0; 16]);
        let rects = t.frame(&d);
        assert!(covers(&rects, PxRect::new(10, 10, 110, 110)), "{rects:?}");
    }

    #[test]
    fn merge_keeps_rects_disjoint_and_few() {
        let mut rects: Vec<PxRect> = (0..20).map(|i| PxRect::new(i * 100, i * 50, i * 100 + 64, i * 50 + 64)).collect();
        rects.push(PxRect::new(30, 30, 150, 150));
        merge(&mut rects, &mut Vec::new());
        assert!(rects.len() <= MAX_RECTS);
        assert!(disjoint(&rects));
        assert!(covers(&rects, PxRect::new(30, 30, 150, 150)));
        assert!(covers(&rects, PxRect::new(1900, 950, 1964, 1014)));
    }

    #[test]
    fn overlapping_far_apart_rects_are_cut_not_boxed() {
        // Two long bars crossing at one end: their bounding box would be mostly waste.
        let (a, b) = (PxRect::new(0, 0, 2000, 100), PxRect::new(1900, 0, 2000, 2000));
        let mut rects = vec![a, b];
        merge(&mut rects, &mut Vec::new());
        assert!(disjoint(&rects), "{rects:?}");
        assert!(covers(&rects, a) && covers(&rects, b), "{rects:?}");
        let area: u64 = rects.iter().map(PxRect::area).sum();
        assert_eq!(area, a.area() + b.area() - a.intersect(&b).area());
        assert!(covered(PxRect::new(1950, 50, 2000, 1000), &rects, &mut Vec::new(), &mut Vec::new()));
        assert!(!covered(PxRect::new(1000, 50, 2000, 1000), &rects, &mut Vec::new(), &mut Vec::new()));
    }
}
