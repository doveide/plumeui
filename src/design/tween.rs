//! Smart animate: one layout blended into another (a design and its variant), for the
//! frames between them.

use std::collections::HashMap;

use super::layout::{Placed, PlacedNode};
use crate::geom::{Rect, Vec2};

/// `from` turned `t` (0 to 1) of the way into `to`, by path (the nth layer of a path in one
/// is the nth of it in the other: designs repeat names):
/// - a layer in both moves and resizes from its place in `from` to its place in `to`, and
///   fades its old fills out as its new ones fade in when they differ;
/// - a layer only in `to` fades in, one only in `from` fades out (drawn in its parent, after
///   what's new there), each moving with its nearest layer that's in both.
pub fn tween(from: &Placed, to: &Placed, t: f32) -> Placed {
    let (from_keys, from_at) = keys(from);
    let (to_keys, to_at) = keys(to);
    let mut tween = Tween { from, to, t: t.clamp(0.0, 1.0), from_keys, from_at, to_keys, to_at, out: Vec::with_capacity(to.nodes.len()) };
    let mut i = 0;
    while i < to.nodes.len() {
        tween.kept_or_new(i, Vec2::ZERO, true);
        i = to.nodes[i].end;
    }
    Placed { nodes: tween.out }
}

/// A layer's path, and which of the layers with that path it is.
type Key<'a> = (&'a str, usize);

/// Each layer's [`Key`], and the layers by key.
fn keys(placed: &Placed) -> (Vec<Key<'_>>, HashMap<Key<'_>, usize>) {
    let mut seen: HashMap<&str, usize> = HashMap::new();
    let keys: Vec<Key> = placed
        .nodes
        .iter()
        .map(|n| {
            let nth = seen.entry(n.path.as_str()).or_default();
            *nth += 1;
            (n.path.as_str(), *nth - 1)
        })
        .collect();
    let at = keys.iter().enumerate().map(|(i, k)| (*k, i)).collect();
    (keys, at)
}

struct Tween<'a> {
    from: &'a Placed,
    to: &'a Placed,
    t: f32,
    from_keys: Vec<Key<'a>>,
    from_at: HashMap<Key<'a>, usize>,
    to_keys: Vec<Key<'a>>,
    to_at: HashMap<Key<'a>, usize>,
    out: Vec<PlacedNode>,
}

impl Tween<'_> {
    /// Layer `i` of `to` and its subtree. `shift` is how far its parent has moved from its
    /// place in `to`; `parent_kept` whether that parent is in both.
    fn kept_or_new(&mut self, i: usize, shift: Vec2, parent_kept: bool) {
        let mut node = self.to.nodes[i].clone();
        let was = self.from_at.get(&self.to_keys[i]).copied();
        match was {
            Some(j) => {
                let old = &self.from.nodes[j];
                node.rect = lerp_rect(old.rect, node.rect, self.t);
                if old.fills != node.fills {
                    node.was = Some((old.fills, 1.0 - self.t));
                }
            }
            None => {
                node.rect = node.rect.translate(shift);
                // Only the root of what's new fades; its layers inherit the opacity.
                if parent_kept {
                    node.alpha *= self.t;
                }
            }
        }
        let moved = node.rect.min - self.to.nodes[i].rect.min;
        let at = self.out.len();
        self.out.push(node);
        let mut child = i + 1;
        while child < self.to.nodes[i].end {
            self.kept_or_new(child, moved, was.is_some());
            child = self.to.nodes[child].end;
        }
        // What this layer had that its new self doesn't, fading out in it.
        if let Some(j) = was {
            let moved = self.out[at].rect.min - self.from.nodes[j].rect.min;
            let mut child = j + 1;
            while child < self.from.nodes[j].end {
                if !self.to_at.contains_key(&self.from_keys[child]) {
                    self.gone(child, moved);
                }
                child = self.from.nodes[child].end;
            }
        }
        self.out[at].end = self.out.len();
    }

    /// Layer `j` of `from`, only there, and its subtree: fading out, moved by `shift`.
    fn gone(&mut self, j: usize, shift: Vec2) {
        let base = self.out.len();
        let end = self.from.nodes[j].end;
        for (k, node) in self.from.nodes[j..end].iter().enumerate() {
            let mut node = node.clone();
            node.rect = node.rect.translate(shift);
            node.end = node.end - j + base;
            if k == 0 {
                node.alpha *= 1.0 - self.t;
            }
            self.out.push(node);
        }
    }
}

fn lerp_rect(a: Rect, b: Rect, t: f32) -> Rect {
    Rect::from_min_max(a.min.lerp(b.min, t), a.max.lerp(b.max, t))
}
