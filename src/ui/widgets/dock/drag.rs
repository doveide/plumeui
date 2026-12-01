//! Dragging tabs and floating containers: drag state, drop targets and drop indicators.

use super::tree::{Container, NodeId, Side};
use crate::geom::{vec2, Color, Rect, Vec2};
use crate::paint::DrawList;
use crate::ui::Id;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(in crate::ui) enum DragSource {
    Tab { node: NodeId, index: usize },
    /// A whole floating container, dragged by its title bar.
    Container(NodeId),
}

#[derive(Clone, Copy, Debug)]
pub(in crate::ui) struct DockDrag {
    pub area: Id,
    pub source: DragSource,
    /// Last drop preview shown (the preview springs from here to the next target).
    pub preview: Option<Rect>,
    /// Where a release would have dropped last frame: a tab bar it would go into opens a
    /// gap there (known only once every pane was drawn, so a frame late).
    pub target: Option<DropTarget>,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub(in crate::ui) enum DropTarget {
    /// Into a group (`None` = as a tab, at the end) or beside it.
    Node(NodeId, Option<Side>),
    /// Into a group's tab bar, before the tab at this index (among the group's other tabs).
    Insert(NodeId, usize),
    /// Along an outer edge of a container.
    Outer(Container, Side),
    /// A new floating window.
    Float,
}

/// Screen rects of a pane (`node: Some`) or of a whole container (`node: None`),
/// collected while a drag is in progress.
#[derive(Clone, Copy, Debug)]
pub(in crate::ui) struct Spot {
    pub(super) container: Container,
    pub(super) node: Option<NodeId>,
    pub(super) rect: Rect,
    pub(super) bar: Rect,
    /// With the pointer over `bar`: where in the bar the tab would go, and the slot it
    /// would take there.
    pub(super) insert: usize,
    pub(super) slot: Rect,
}

const INDICATOR: f32 = 34.0;

/// Part of `r` a drop at `side` would occupy.
fn preview_rect(r: Rect, side: Option<Side>, fraction: f32) -> Rect {
    let (w, h) = (r.width() * fraction, r.height() * fraction);
    match side {
        None => r,
        Some(Side::Left) => Rect::from_min_max(r.min, vec2(r.min.x + w, r.max.y)),
        Some(Side::Right) => Rect::from_min_max(vec2(r.max.x - w, r.min.y), r.max),
        Some(Side::Top) => Rect::from_min_max(r.min, vec2(r.max.x, r.min.y + h)),
        Some(Side::Bottom) => Rect::from_min_max(vec2(r.min.x, r.max.y - h), r.max),
    }
}

/// One drop indicator: what it does, where it is, and the region it previews.
#[derive(Clone, Copy, Debug)]
pub(super) struct Indicator {
    pub(super) target: DropTarget,
    pub(super) rect: Rect,
    pub(super) side: Option<Side>,
    /// Share of the target shown in the indicator's little diagram.
    pub(super) fraction: f32,
    pub(super) preview: Rect,
}

/// Fixed-capacity indicator list (pane cross + two sets of outer edges): no allocation.
pub(super) struct Indicators {
    items: [Option<Indicator>; 13],
    len: usize,
}

impl Indicators {
    pub(super) fn new() -> Indicators {
        Indicators { items: [None; 13], len: 0 }
    }
    fn push(&mut self, i: Indicator) {
        if self.len < self.items.len() {
            self.items[self.len] = Some(i);
            self.len += 1;
        }
    }
    pub(super) fn iter(&self) -> impl Iterator<Item = &Indicator> {
        self.items[..self.len].iter().flatten()
    }
    /// The cross at the center of a pane: into it, and beside it when it is big enough.
    pub(super) fn pane_cross(&mut self, node: NodeId, r: Rect) {
        let c = r.center();
        let step = INDICATOR + 6.0;
        let sq = |d: Vec2| Rect::from_center_size(c + d, vec2(INDICATOR, INDICATOR));
        let mut add = |side: Option<Side>, rect: Rect| {
            self.push(Indicator { target: DropTarget::Node(node, side), rect, side, fraction: 0.5, preview: preview_rect(r, side, 0.5) })
        };
        add(None, sq(Vec2::ZERO));
        if r.width() > 3.0 * step && r.height() > 3.0 * step {
            add(Some(Side::Left), sq(vec2(-step, 0.0)));
            add(Some(Side::Right), sq(vec2(step, 0.0)));
            add(Some(Side::Top), sq(vec2(0.0, -step)));
            add(Some(Side::Bottom), sq(vec2(0.0, step)));
        }
    }
    /// One indicator at the middle of each outer edge of a container; the top one sits
    /// `top_inset` lower, below the tab bar there (so it never covers tabs a drop could go
    /// between).
    pub(super) fn outer(&mut self, container: Container, r: Rect, fraction: f32, top_inset: f32) {
        let c = r.center();
        let m = 10.0 + INDICATOR * 0.5;
        let sq = |p: Vec2| Rect::from_center_size(p, vec2(INDICATOR, INDICATOR));
        for (side, rect) in [
            (Side::Left, sq(vec2(r.min.x + m, c.y))),
            (Side::Right, sq(vec2(r.max.x - m, c.y))),
            (Side::Top, sq(vec2(c.x, r.min.y + top_inset + m))),
            (Side::Bottom, sq(vec2(c.x, r.max.y - m))),
        ] {
            let target = DropTarget::Outer(container, side);
            self.push(Indicator { target, rect, side: Some(side), fraction: 0.3, preview: preview_rect(r, Some(side), fraction) });
        }
    }
}

pub(super) fn paint_indicator(p: &mut DrawList, r: Rect, side: Option<Side>, fraction: f32, hot: f32, st: &crate::ui::Style) {
    let r = Rect::from_center_size(r.center(), r.size() * (1.0 + 0.12 * hot));
    p.shadow(r, 6.0, Color::rgba(0.0, 0.0, 0.0, 0.35), 10.0, 0.0, vec2(0.0, 3.0));
    p.rect_bordered(r, 6.0, st.raised.with_alpha(0.95), 1.0, st.border_strong.lerp(st.accent, hot));
    let icon = r.expand(-8.0);
    p.rect_bordered(icon, 2.0, Color::TRANSPARENT, 1.0, st.text_muted);
    let fill = preview_rect(icon, side, fraction).expand(-2.0);
    p.rect(fill, 1.0, st.accent.with_alpha(0.55 + 0.4 * hot));
}
