//! Widget ids, senses, responses and layer ids.

use std::collections::{HashMap, HashSet};
use std::hash::{BuildHasherDefault, Hash, Hasher};

use crate::geom::{Rect, Vec2};

/// Stable widget id: a hash of a source value combined with its parent scope.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub struct Id(pub(super) u64);

impl Id {
    /// Scope of the root [`Ui`](super::Ui).
    pub const ROOT: Id = Id(0x9e37_79b9_7f4a_7c15);

    /// Id from a source value in the root scope.
    pub fn new(source: impl Hash) -> Id {
        Id::ROOT.with(source)
    }
    /// Child id of `self` for `source`.
    #[inline]
    pub fn with(self, source: impl Hash) -> Id {
        let mut h = IdHasher(self.0);
        source.hash(&mut h);
        Id(h.finish())
    }
    /// The raw hash (e.g. to key an [`Animator`](crate::anim::Animator) entry directly).
    pub fn value(self) -> u64 {
        self.0
    }
}

/// 64-bit folded multiply: the high and low halves of the 128-bit product, xored.
#[inline(always)]
const fn fold(a: u64, b: u64) -> u64 {
    let r = (a as u128) * (b as u128);
    (r as u64) ^ ((r >> 64) as u64)
}

const MUL: u64 = 0x9e37_79b9_7f4a_7c15;
const FIN: u64 = 0x2d35_8dcc_aa6c_78a5;
/// Mixed into the state at every step; the value written is mixed with a constant of its
/// kind (below), so the two sides of each multiply differ: `a.with(b)` isn't `b.with(a)`,
/// `x.with(x)` depends on `x`, and a byte, a `u32` and a `u64` of equal value hash apart.
const SALT: u64 = 0xa076_1d64_78bd_642f;
const K_U8: u64 = 0x1d8e_4e27_c47d_124f;
const K_U16: u64 = 0x5899_65cc_7537_4cc3;
const K_U32: u64 = 0x8ebc_6af0_9c88_c6e3;
const K_U64: u64 = 0xe703_7ed1_a0b4_28db;
const K_BYTES: u64 = 0xc2b2_ae3d_27d4_eb4f;
const K_TAIL: u64 = 0x1656_67b1_9e37_79f9;

/// Makes ids: a folded-multiply hash (8 bytes a step, like wyhash), a few times faster than
/// SipHash on the short, trusted inputs ids come from (ids aren't exposed to untrusted
/// keys), and well mixed in every bit, so maps can use an id as its own hash ([`IdMap`]).
struct IdHasher(u64);

impl IdHasher {
    #[inline(always)]
    fn step(&mut self, v: u64, kind: u64) {
        self.0 = fold(self.0 ^ SALT, v ^ kind);
    }
}

impl Hasher for IdHasher {
    #[inline]
    fn write(&mut self, bytes: &[u8]) {
        let (chunks, rest) = bytes.as_chunks::<8>();
        for c in chunks {
            self.step(u64::from_le_bytes(*c), K_BYTES);
        }
        if !rest.is_empty() {
            let mut b = [0u8; 8];
            b[..rest.len()].copy_from_slice(rest);
            self.step(u64::from_le_bytes(b) ^ ((rest.len() as u64) << 59), K_TAIL);
        }
    }
    #[inline]
    fn write_u8(&mut self, v: u8) {
        self.step(v as u64, K_U8);
    }
    #[inline]
    fn write_u16(&mut self, v: u16) {
        self.step(v as u64, K_U16);
    }
    #[inline]
    fn write_u32(&mut self, v: u32) {
        self.step(v as u64, K_U32);
    }
    #[inline]
    fn write_u64(&mut self, v: u64) {
        self.step(v, K_U64);
    }
    #[inline]
    fn write_usize(&mut self, v: usize) {
        self.step(v as u64, K_U64);
    }
    #[inline]
    fn finish(&self) -> u64 {
        fold(self.0, FIN)
    }
}

/// Hashes an [`Id`] as itself: ids are well-mixed hashes already.
#[derive(Default)]
pub(crate) struct IdPassThrough(u64);

impl Hasher for IdPassThrough {
    fn write(&mut self, bytes: &[u8]) {
        // Only ids are hashed here (one `write_u64`); anything else still works, slowly.
        for &b in bytes {
            self.0 = fold(self.0 ^ b as u64, MUL);
        }
    }
    #[inline]
    fn write_u64(&mut self, v: u64) {
        self.0 = v;
    }
    #[inline]
    fn finish(&self) -> u64 {
        self.0
    }
}

/// A map keyed by [`Id`]s, hashing each id as itself.
pub(crate) type IdMap<V> = HashMap<Id, V, BuildHasherDefault<IdPassThrough>>;
/// A set of [`Id`]s, hashing each id as itself.
pub(crate) type IdSet = HashSet<Id, BuildHasherDefault<IdPassThrough>>;

/// What a widget reacts to.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Sense {
    /// Reacts to clicks (press and release over it).
    pub click: bool,
    /// Reacts to drags (press and move).
    pub drag: bool,
    /// Receives mouse-wheel input (scroll areas, canvases).
    pub scroll: bool,
}

impl Sense {
    /// Only hover; still blocks input to what is beneath.
    pub const HOVER: Sense = Sense { click: false, drag: false, scroll: false };
    /// Clicks only.
    pub const CLICK: Sense = Sense { click: true, drag: false, scroll: false };
    /// Drags only.
    pub const DRAG: Sense = Sense { click: false, drag: true, scroll: false };
    /// Clicks and drags.
    pub const CLICK_AND_DRAG: Sense = Sense { click: true, drag: true, scroll: false };
    /// Mouse wheel only.
    pub const SCROLL: Sense = Sense { click: false, drag: false, scroll: true };

    /// Reacts to everything either reacts to.
    pub const fn union(self, o: Sense) -> Sense {
        Sense { click: self.click || o.click, drag: self.drag || o.drag, scroll: self.scroll || o.scroll }
    }
    pub(super) fn interactive(self) -> bool {
        self.click || self.drag
    }
}

/// Result of interacting with a widget this frame.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Response {
    /// The widget's id.
    pub id: Id,
    /// Where the widget is (logical px).
    pub rect: Rect,
    /// Pointer is over the widget and nothing above it (and no other widget is active).
    pub hovered: bool,
    /// Primary button went down on the widget this frame.
    pub pressed: bool,
    /// Primary button released over the widget after pressing it, without dragging.
    pub clicked: bool,
    /// A click within 0.4 s of the widget's previous click (`clicked` is set too).
    pub double_clicked: bool,
    /// Being dragged (pressed and moved past a small threshold).
    pub dragged: bool,
    /// The drag began this frame.
    pub drag_started: bool,
    /// The drag ended this frame (primary button released).
    pub drag_stopped: bool,
    /// Pointer movement this frame while dragged (logical px).
    pub drag_delta: Vec2,
    /// Secondary (right) button pressed and released over the widget: open a context menu.
    pub secondary_clicked: bool,
    /// Middle button pressed and released over the widget (closing a tab, say).
    pub middle_clicked: bool,
    /// The widget changed the value it edits.
    pub changed: bool,
    /// Text edits: Enter was pressed.
    pub submitted: bool,
}

impl Response {
    pub(super) fn union(self, o: Response) -> Response {
        Response {
            id: self.id,
            rect: self.rect.union(&o.rect),
            hovered: self.hovered || o.hovered,
            pressed: self.pressed || o.pressed,
            clicked: self.clicked || o.clicked,
            double_clicked: self.double_clicked || o.double_clicked,
            dragged: self.dragged || o.dragged,
            drag_started: self.drag_started || o.drag_started,
            drag_stopped: self.drag_stopped || o.drag_stopped,
            drag_delta: self.drag_delta + o.drag_delta,
            secondary_clicked: self.secondary_clicked || o.secondary_clicked,
            middle_clicked: self.middle_clicked || o.middle_clicked,
            changed: self.changed || o.changed,
            submitted: self.submitted || o.submitted,
        }
    }
}

/// Paint/input order of layers, back to front.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum Order {
    /// The main UI, under everything else.
    Background,
    /// Floating windows, sorted by their z-order.
    Window,
    /// Popups, drop-zone overlays.
    Foreground,
    /// Tooltips and drag previews.
    Tooltip,
}

/// A layer widgets paint into and are hit-tested in; layers paint back to front by [`Order`].
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct LayerId {
    /// Which band the layer is painted in.
    pub order: Order,
    /// Which layer of that band.
    pub id: Id,
}

impl LayerId {
    /// The main UI's layer.
    pub const BACKGROUND: LayerId = LayerId { order: Order::Background, id: Id::ROOT };
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ids_depend_on_order_and_on_what_was_hashed() {
        let (a, b) = (Id::new("a"), Id::new("b"));
        assert_ne!(a.with(b), b.with(a));
        assert_ne!(a.with(a), b.with(b), "an id with itself still depends on the id");
        assert_ne!(Id::ROOT.with(""), Id::ROOT.with(511usize), "a str's terminator isn't a number");
        assert_ne!(Id::ROOT.with(7u8), Id::ROOT.with(7u64));
        assert_ne!(Id::ROOT.with(("a", 1)), Id::ROOT.with("a1"));
        assert_eq!(a.with(("tab", 3)), Id::new("a").with(("tab", 3)), "and the same input gives the same id");
    }
}
