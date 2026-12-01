//! Occlusion culling on the CPU, for the main target.
//!
//! UIs paint opaque panels over opaque backgrounds, so at 6 MP a full repaint shades and blends
//! many pixels several times (each full-screen layer costs ~1.6 ms on an Intel UHD 770). Before
//! upload, the main target's instances are walked back to front against the opaque interiors
//! of the solid rects painted after them: an instance they hide entirely is dropped, and a big
//! one they hide in part is drawn as up to [`MAX_PIECES`] smaller quads around them. The
//! shaders compute every pixel from the instance's shape and position (the quad only decides
//! which pixels run), so trimmed quads paint exactly the same pixels; glyphs, icons and strokes
//! map their quads to texture or segment coordinates and are only ever dropped whole. A
//! border-only rect also loses its transparent middle this way.
//!
//! A backdrop blur reads what is painted before it, so it ends the occluders' reach: nothing
//! painted after it hides anything before it. Effect layers paint their own targets and are
//! left alone (their composites onto the main target are not instances, and whatever an
//! occluder painted later covers, the composite included, ends up under that occluder).

use super::build::{Frame, Instance, Op, KIND_GLYPH, KIND_ICON, KIND_RECT, KIND_STROKE};

/// Occluders smaller than this (physical px²) aren't worth testing against.
const MIN_AREA: f32 = 32.0 * 32.0;
/// Occluders kept per stretch between backdrop blurs (the nearest ones).
const MAX_OCCLUDERS: usize = 256;
/// Most quads an instance is split into; past this it is drawn whole.
const MAX_PIECES: usize = 8;
/// Smallest hidden area (physical px²) worth splitting a quad for.
const MIN_SAVING: f32 = 64.0 * 64.0;
/// Side of the grid cells (physical px) that index the occluders.
const CELL: f32 = 128.0;

/// min x, min y, max x, max y.
type R = [f32; 4];

#[derive(Clone, Copy, Debug, PartialEq)]
enum Fate {
    Whole,
    Hidden,
    /// Drawn as `pieces[start..end]`.
    Pieces(u32, u32),
}

#[derive(Default)]
pub(crate) struct Culler {
    occluders: Vec<R>,
    /// Per grid cell (row-major, `cols` wide), the occluders overlapping it.
    grid: Vec<Vec<u16>>,
    cols: usize,
    rows: usize,
    /// Per occluder, the last `stamp` it was collected for (to collect each once).
    seen: Vec<u32>,
    stamp: u32,
    candidates: Vec<u16>,
    fates: Vec<Fate>,
    pieces: Vec<R>,
    work: Vec<R>,
    next: Vec<R>,
    out: Vec<Instance>,
}

impl Culler {
    /// Drops or trims what later opaque rects hide (see the module docs), rewriting
    /// `frame.instances` and the ranges of its draw ops. `size` is the target's. Returns
    /// (dropped, trimmed) counts.
    pub fn cull(&mut self, frame: &mut Frame, size: (u32, u32)) -> (u32, u32) {
        self.cols = (size.0 as f32 / CELL).ceil().max(1.0) as usize;
        self.rows = (size.1 as f32 / CELL).ceil().max(1.0) as usize;
        if self.grid.len() < self.cols * self.rows {
            self.grid.resize_with(self.cols * self.rows, Vec::new);
        }
        self.clear_occluders();
        self.pieces.clear();
        self.fates.clear();
        self.fates.resize(frame.instances.len(), Fate::Whole);
        let (mut hidden, mut trimmed) = (0, 0);
        // Effect layer nesting, walking backwards: only ops at depth 0 paint the main target.
        let mut depth = 0usize;
        for op in frame.ops.iter().rev() {
            match op {
                Op::Draw { range, .. } if depth == 0 => {
                    for i in range.clone().rev() {
                        let inst = &frame.instances[i as usize];
                        let fate = self.fate(inst);
                        self.fates[i as usize] = fate;
                        match fate {
                            // Hidden entirely: it adds nothing to the occluders either.
                            Fate::Hidden => {
                                hidden += 1;
                                continue;
                            }
                            Fate::Pieces(..) => trimmed += 1,
                            Fate::Whole => {}
                        }
                        if self.occluders.len() < MAX_OCCLUDERS {
                            if let Some(r) = interior(inst) {
                                self.add_occluder(r);
                            }
                        }
                    }
                }
                Op::Draw { .. } => {}
                Op::Backdrop(_) if depth == 0 => self.clear_occluders(),
                Op::Backdrop(_) => {}
                Op::EndLayer(_) => depth += 1,
                Op::BeginLayer(_) => depth -= 1,
            }
        }
        if hidden + trimmed == 0 {
            return (0, 0);
        }

        self.out.clear();
        for op in &mut frame.ops {
            if let Op::Draw { range, .. } = op {
                let start = self.out.len() as u32;
                for i in range.clone() {
                    let inst = frame.instances[i as usize];
                    match self.fates[i as usize] {
                        Fate::Whole => self.out.push(inst),
                        Fate::Hidden => {}
                        Fate::Pieces(a, b) => {
                            for &bounds in &self.pieces[a as usize..b as usize] {
                                self.out.push(Instance { bounds, ..inst });
                            }
                        }
                    }
                }
                *range = start..self.out.len() as u32;
            }
        }
        std::mem::swap(&mut frame.instances, &mut self.out);
        (hidden, trimmed)
    }

    fn clear_occluders(&mut self) {
        self.occluders.clear();
        self.seen.clear();
        let cells = self.cols * self.rows;
        self.grid[..cells].iter_mut().for_each(Vec::clear);
    }

    fn add_occluder(&mut self, r: R) {
        let index = self.occluders.len() as u16;
        self.occluders.push(r);
        self.seen.push(0);
        let (xs, ys) = self.cells(&r);
        for y in ys {
            for x in xs.clone() {
                self.grid[y * self.cols + x].push(index);
            }
        }
    }

    /// The grid cells `r` overlaps (columns, rows).
    fn cells(&self, r: &R) -> (std::ops::Range<usize>, std::ops::Range<usize>) {
        let span = |min: f32, max: f32, n: usize| {
            let a = (min / CELL).floor().max(0.0) as usize;
            let b = ((max / CELL).ceil().max(0.0) as usize).min(n);
            a.min(b)..b
        };
        (span(r[0], r[2], self.cols), span(r[1], r[3], self.rows))
    }

    /// What of `inst` stays visible past the current occluders.
    fn fate(&mut self, inst: &Instance) -> Fate {
        let kind = inst.kind & 0xff;
        // A border-only rect paints nothing inside its border.
        let hollow = (inst.kind == KIND_RECT && inst.color == [0.0; 4] && inst.border > 0.0)
            .then(|| snap_in(inset(inst.shape, max_radius(inst) + inst.border + 1.0)))
            .filter(|r| r[2] > r[0] && r[3] > r[1]);
        if self.occluders.is_empty() && hollow.is_none() {
            return Fate::Whole;
        }
        let (quad, splittable) = match kind {
            KIND_STROKE => {
                // Bounds hold the segment's ends; the quad is the segment grown by params[1]
                // on every side, at any angle.
                let [ax, ay, bx, by] = inst.bounds;
                let e = inst.params[1] * std::f32::consts::SQRT_2;
                ([ax.min(bx) - e, ay.min(by) - e, ax.max(bx) + e, ay.max(by) + e], false)
            }
            KIND_GLYPH | KIND_ICON => (inst.bounds, false),
            _ => (inst.bounds, true),
        };
        // Pixels more than half a pixel outside the clip get no coverage.
        let c = inst.clip;
        let region = intersect(quad, [c[0] - 0.5, c[1] - 0.5, c[2] + 0.5, c[3] + 0.5]);
        if !(region[2] > region[0] && region[3] > region[1]) {
            return Fate::Whole;
        }

        // The occluders sharing a grid cell with it, each once.
        self.stamp = self.stamp.wrapping_add(1);
        self.candidates.clear();
        let (xs, ys) = self.cells(&region);
        for y in ys {
            for x in xs.clone() {
                for &o in &self.grid[y * self.cols + x] {
                    if self.seen[o as usize] != self.stamp {
                        self.seen[o as usize] = self.stamp;
                        self.candidates.push(o);
                    }
                }
            }
        }
        if self.candidates.is_empty() && hollow.is_none() {
            return Fate::Whole;
        }

        self.work.clear();
        self.work.push(region);
        let mut cut = false;
        for o in self.candidates.iter().map(|&o| self.occluders[o as usize]).chain(hollow) {
            let o = &o;
            if !self.work.iter().any(|p| overlaps(p, o)) {
                continue;
            }
            cut = true;
            self.next.clear();
            for p in &self.work {
                if overlaps(p, o) {
                    subtract(p, o, &mut self.next);
                } else {
                    self.next.push(*p);
                }
            }
            std::mem::swap(&mut self.work, &mut self.next);
            if self.work.is_empty() {
                return Fate::Hidden;
            }
            if self.work.len() > MAX_PIECES {
                return Fate::Whole;
            }
        }
        if !cut || !splittable || area(&region) - self.work.iter().map(area).sum::<f32>() < MIN_SAVING {
            return Fate::Whole;
        }
        let start = self.pieces.len() as u32;
        self.pieces.extend_from_slice(&self.work);
        Fate::Pieces(start, self.pieces.len() as u32)
    }
}

/// The rect (physical px, snapped inward to whole pixels) inside which `inst` paints every
/// pixel fully opaque, if it's a solid opaque rect with a big enough interior.
///
/// A pixel center at least `max radius + 0.5` inside the shape has `sd_round_box <= -0.5`
/// (coverage 1), and at least 0.5 inside the clip has clip coverage 1; one more pixel of
/// margin absorbs rounding. A translucent border is excluded too; an opaque one mixes two
/// opaque colors. Whole-pixel edges keep pixel centers half a pixel away from every edge
/// of the trimmed quads, so rasterization can't tie.
fn interior(inst: &Instance) -> Option<R> {
    if inst.kind != KIND_RECT || inst.color[3] < 1.0 {
        return None;
    }
    let border = if inst.border > 0.0 && inst.color2[3] < 1.0 { inst.border } else { 0.0 };
    let shape = inset(inst.shape, max_radius(inst) + border + 1.0);
    let clip = inset(inst.clip, 1.0);
    // The quad that is rasterized; the shape may extend past it.
    let r = snap_in(intersect(intersect(shape, clip), inst.bounds));
    (r[2] > r[0] && r[3] > r[1] && area(&r) >= MIN_AREA).then_some(r)
}

fn max_radius(inst: &Instance) -> f32 {
    inst.radii.iter().fold(0.0f32, |a, &b| a.max(b))
}

fn inset(r: R, d: f32) -> R {
    [r[0] + d, r[1] + d, r[2] - d, r[3] - d]
}

fn snap_in(r: R) -> R {
    [r[0].ceil(), r[1].ceil(), r[2].floor(), r[3].floor()]
}

fn intersect(a: R, b: R) -> R {
    [a[0].max(b[0]), a[1].max(b[1]), a[2].min(b[2]), a[3].min(b[3])]
}

fn overlaps(a: &R, b: &R) -> bool {
    a[0] < b[2] && b[0] < a[2] && a[1] < b[3] && b[1] < a[3]
}

fn area(r: &R) -> f32 {
    (r[2] - r[0]) * (r[3] - r[1])
}

/// Pushes `p` minus the overlapping `o` as up to 4 disjoint rects: full-width bands above and
/// below `o`, then the parts left and right of it.
fn subtract(p: &R, o: &R, out: &mut Vec<R>) {
    if o[1] > p[1] {
        out.push([p[0], p[1], p[2], o[1]]);
    }
    if o[3] < p[3] {
        out.push([p[0], o[3], p[2], p[3]]);
    }
    let (y0, y1) = (p[1].max(o[1]), p[3].min(o[3]));
    if o[0] > p[0] {
        out.push([p[0], y0, o[0], y1]);
    }
    if o[2] < p[2] {
        out.push([o[2], y0, p[2], y1]);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::render::build::KIND_SHADOW;

    const SIZE: (u32, u32) = (1000, 1000);

    fn solid(shape: R, radius: f32, alpha: f32) -> Instance {
        Instance {
            bounds: shape,
            shape,
            radii: [radius; 4],
            color: [0.2 * alpha, 0.2 * alpha, 0.2 * alpha, alpha],
            clip: [0.0, 0.0, 1e6, 1e6],
            kind: KIND_RECT,
            ..Default::default()
        }
    }

    fn frame(instances: Vec<Instance>, ops: Vec<Op>) -> Frame {
        let mut frame = Frame::default();
        frame.instances = instances;
        frame.ops = ops;
        frame
    }

    fn draw(range: std::ops::Range<u32>) -> Op {
        Op::Draw { range, image: None }
    }

    #[test]
    fn interior_of_opaque_rects_only() {
        assert_eq!(interior(&solid([0.0, 0.0, 100.0, 100.0], 0.0, 1.0)), Some([1.0, 1.0, 99.0, 99.0]));
        assert_eq!(interior(&solid([0.5, 0.0, 100.0, 100.0], 8.0, 1.0)), Some([10.0, 9.0, 91.0, 91.0]));
        assert_eq!(interior(&solid([0.0, 0.0, 100.0, 100.0], 0.0, 0.99)), None);
        assert_eq!(interior(&solid([0.0, 0.0, 20.0, 20.0], 0.0, 1.0)), None, "too small");
        let mut clipped = solid([0.0, 0.0, 100.0, 100.0], 0.0, 1.0);
        clipped.clip = [10.0, 0.0, 60.0, 100.0];
        assert_eq!(interior(&clipped), Some([11.0, 1.0, 59.0, 99.0]));
        let mut bordered = solid([0.0, 0.0, 100.0, 100.0], 0.0, 1.0);
        bordered.border = 2.0;
        bordered.color2 = [0.0, 0.0, 0.0, 0.5];
        assert_eq!(interior(&bordered), Some([3.0, 3.0, 97.0, 97.0]));
        let mut gradient = solid([0.0, 0.0, 100.0, 100.0], 0.0, 1.0);
        gradient.kind = KIND_RECT | (1 << 8);
        assert_eq!(interior(&gradient), None);
    }

    #[test]
    fn hidden_instances_are_dropped_and_big_ones_trimmed() {
        let mut text = solid([300.0, 300.0, 310.0, 310.0], 0.0, 1.0);
        text.kind = KIND_GLYPH;
        let mut shadow = solid([0.0, 0.0, 1000.0, 1000.0], 0.0, 0.3);
        shadow.kind = KIND_SHADOW;
        let instances = vec![
            solid([0.0, 0.0, 1000.0, 1000.0], 0.0, 1.0), // background, under the panel
            text,                                        // under the panel: dropped
            shadow,                                      // translucent: trimmed, not an occluder
            solid([100.0, 100.0, 900.0, 900.0], 0.0, 1.0), // the panel
            solid([0.0, 0.0, 50.0, 50.0], 0.0, 0.5),     // translucent, outside the panel
        ];
        let mut f = frame(instances, vec![draw(0..3), draw(3..5)]);
        let mut culler = Culler::default();
        assert_eq!(culler.cull(&mut f, SIZE), (1, 2));
        assert_eq!(f.ops, vec![draw(0..8), draw(8..10)]);
        // The background and shadow keep the frame around the panel's interior.
        let frame_pieces = [
            [0.0, 0.0, 1000.0, 101.0],
            [0.0, 899.0, 1000.0, 1000.0],
            [0.0, 101.0, 101.0, 899.0],
            [899.0, 101.0, 1000.0, 899.0],
        ];
        assert_eq!(f.instances[..4].iter().map(|i| i.bounds).collect::<Vec<_>>(), frame_pieces);
        assert_eq!(f.instances[4..8].iter().map(|i| i.bounds).collect::<Vec<_>>(), frame_pieces);
        assert!(f.instances[4..8].iter().all(|i| i.kind == KIND_SHADOW));
        assert_eq!(f.instances[8].bounds, [100.0, 100.0, 900.0, 900.0]);
    }

    #[test]
    fn backdrops_and_layers_stop_culling() {
        let instances = vec![
            solid([10.0, 10.0, 90.0, 90.0], 0.0, 1.0),
            solid([0.0, 0.0, 100.0, 100.0], 0.0, 1.0),
            solid([0.0, 0.0, 100.0, 100.0], 0.0, 1.0),
        ];
        // A blur between them reads the first; the last one paints a layer.
        let ops = vec![draw(0..1), Op::Backdrop(0), draw(1..2), Op::BeginLayer(0), draw(2..3), Op::EndLayer(0)];
        let mut f = frame(instances.clone(), ops.clone());
        assert_eq!(Culler::default().cull(&mut f, SIZE), (0, 0));
        assert_eq!(f.ops, ops);
        // Without the blur, the first is hidden by the second (not by the layer's).
        let mut f = frame(instances, vec![draw(0..1), draw(1..2), Op::BeginLayer(0), draw(2..3), Op::EndLayer(0)]);
        assert_eq!(Culler::default().cull(&mut f, SIZE), (1, 0));
        assert_eq!(f.ops, vec![draw(0..0), draw(0..1), Op::BeginLayer(0), draw(1..2), Op::EndLayer(0)]);
    }

    #[test]
    fn border_only_rects_lose_their_middle() {
        let mut outline = solid([0.0, 0.0, 200.0, 200.0], 4.0, 0.0);
        outline.border = 2.0;
        outline.color2 = [0.5, 0.5, 0.5, 0.5];
        let mut f = frame(vec![outline], vec![draw(0..1)]);
        assert_eq!(Culler::default().cull(&mut f, SIZE), (0, 1));
        let bands: Vec<R> = f.instances.iter().map(|i| i.bounds).collect();
        assert_eq!(bands, [[0.0, 0.0, 200.0, 7.0], [0.0, 193.0, 200.0, 200.0], [0.0, 7.0, 7.0, 193.0], [193.0, 7.0, 200.0, 193.0]]);
    }
}
