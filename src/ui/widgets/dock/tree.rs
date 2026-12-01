//! The dock layout model: tab groups, splits and floating containers, and the tree
//! operations on [`DockState`].

use std::hash::Hash;
use std::sync::atomic::{AtomicU64, Ordering};

use super::drag::{DragSource, DropTarget};
use crate::assets::IconId;
use crate::geom::{vec2, Rect, Vec2};
use crate::ui::Ui;

/// Smallest a floating dock window can be made.
pub(super) const FLOAT_MIN: Vec2 = vec2(180.0, 120.0);

/// A tab of a dock area. `Hash` identifies the tab (keep it unique within a state).
///
/// Implemented for `String` and `&str` (title only, closable).
pub trait DockTab: Hash {
    /// Text on the tab button (and on the title bar of a floating window).
    fn title(&self) -> &str;
    /// Icon before the title.
    fn icon(&self) -> Option<IconId> {
        None
    }
    /// Shows a close button on the tab.
    fn closable(&self) -> bool {
        true
    }
    /// Unsaved changes: the tab shows a dot where its close button goes (the button shows
    /// on hover), and closing it doesn't remove it but asks the app
    /// ([`DockResponse::close_requests`](super::DockResponse::close_requests)).
    fn dirty(&self) -> bool {
        false
    }
    /// Rows of the app's own at the top of the tab's right-click menu ("Copy path",
    /// "Reveal in explorer"), drawn with [`Ui::menu_item`]; call [`Ui::close_popover`] once
    /// one is picked. The dock's rows (close, split, move to a new window, maximize) follow.
    fn context_menu(&mut self, ui: &mut Ui) {
        let _ = ui;
    }
}

impl DockTab for String {
    fn title(&self) -> &str {
        self
    }
}

impl DockTab for &str {
    fn title(&self) -> &str {
        self
    }
}

/// Identifies a tab group or floating container, unique within its [`DockState`].
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct NodeId(pub u64);

/// How a split arranges its two children.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Axis {
    /// Side by side: `children[0]` left, `children[1]` right.
    Horizontal,
    /// Stacked: `children[0]` top, `children[1]` bottom.
    Vertical,
}

/// An edge of a tab group: where [`DockState::split`] puts the new group.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Side {
    /// Left edge.
    Left,
    /// Right edge.
    Right,
    /// Top edge.
    Top,
    /// Bottom edge.
    Bottom,
}

/// A group of tabs with one visible.
#[derive(Clone, Debug)]
pub struct TabsNode<T> {
    /// The group's id (what [`DockState`]'s methods take).
    pub id: NodeId,
    /// The tabs, in order along the tab bar.
    pub tabs: Vec<T>,
    /// Index into `tabs` of the visible tab.
    pub active: usize,
}

/// A node of a dock tree: a split in two, or a tab group.
#[derive(Clone, Debug)]
pub enum DockNode<T> {
    /// Two children; `fraction` is the share of `children[0]` (0..1).
    Split {
        /// Side by side or stacked.
        axis: Axis,
        /// Share of `children[0]` (0..1).
        fraction: f32,
        /// Left then right, or top then bottom.
        children: Box<[DockNode<T>; 2]>,
    },
    /// A tab group.
    Tabs(TabsNode<T>),
}

/// Which dock tree a node lives in.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Container {
    /// The tree drawn in the dock area's rect ([`DockState::root`]).
    Main,
    /// A floating container ([`FloatingDock::id`]).
    Floating(NodeId),
}

/// A floating window holding a dock tree of its own (tabs and splits).
#[derive(Clone, Debug)]
pub struct FloatingDock<T> {
    /// The container's id ([`Container::Floating`]).
    pub id: NodeId,
    /// Its tree of tab groups and splits.
    pub root: DockNode<T>,
    /// The window's screen rect.
    pub rect: Rect,
}

/// The dock layout, owned by the app. `T` is the app's tab type (see [`DockTab`]).
#[derive(Clone, Debug)]
pub struct DockState<T> {
    /// The docked tree, filling the dock area.
    pub root: DockNode<T>,
    /// Floating containers, back to front as created (the window z-order is kept by the UI).
    pub floating: Vec<FloatingDock<T>>,
    pub(super) next_id: u64,
    /// Distinguishes dock areas (ids of tabs, windows and drags derive from it).
    pub(super) uid: u64,
    /// The docked group filling the whole area ([`DockState::toggle_maximized`]).
    pub(super) maximized: Option<NodeId>,
    /// The group last pressed: its active tab is accented and takes Ctrl+PageUp/PageDown.
    pub(super) focused: Option<NodeId>,
    /// The group drawn over the others while it grows to fill the area or shrinks back.
    pub(super) lifted: Option<NodeId>,
}

impl<T> DockNode<T> {
    pub(super) fn empty() -> DockNode<T> {
        DockNode::Tabs(TabsNode { id: NodeId(0), tabs: Vec::new(), active: 0 })
    }
    pub(super) fn is_empty_tabs(&self) -> bool {
        matches!(self, DockNode::Tabs(t) if t.tabs.is_empty())
    }
    /// The first tab group in this subtree.
    pub fn first_leaf(&self) -> &TabsNode<T> {
        match self {
            DockNode::Tabs(t) => t,
            DockNode::Split { children, .. } => children[0].first_leaf(),
        }
    }
    /// Calls `f` for every tab group, in tree order.
    pub fn for_each_leaf<'s>(&'s self, f: &mut impl FnMut(&'s TabsNode<T>)) {
        match self {
            DockNode::Tabs(t) => f(t),
            DockNode::Split { children, .. } => {
                children[0].for_each_leaf(f);
                children[1].for_each_leaf(f);
            }
        }
    }
    /// Calls `f` for every tab group, in tree order, mutably.
    pub fn for_each_leaf_mut(&mut self, f: &mut impl FnMut(&mut TabsNode<T>)) {
        match self {
            DockNode::Tabs(t) => f(t),
            DockNode::Split { children, .. } => {
                let [a, b] = &mut **children;
                a.for_each_leaf_mut(f);
                b.for_each_leaf_mut(f);
            }
        }
    }
    /// Number of tabs in this subtree.
    pub fn tab_count(&self) -> usize {
        let mut n = 0;
        self.for_each_leaf(&mut |t| n += t.tabs.len());
        n
    }
    /// Moves every tab out, in tree order.
    pub(super) fn drain_tabs(self, out: &mut Vec<T>) {
        match self {
            DockNode::Tabs(t) => out.extend(t.tabs),
            DockNode::Split { children, .. } => {
                let [a, b] = *children;
                a.drain_tabs(out);
                b.drain_tabs(out);
            }
        }
    }
}

/// The tab group `id` in this subtree.
pub(super) fn find_leaf_mut<T>(node: &mut DockNode<T>, id: NodeId) -> Option<&mut DockNode<T>> {
    if matches!(node, DockNode::Tabs(t) if t.id == id) {
        return Some(node);
    }
    match node {
        DockNode::Split { children, .. } => {
            let [a, b] = &mut **children;
            match find_leaf_mut(a, id) {
                Some(n) => Some(n),
                None => find_leaf_mut(b, id),
            }
        }
        DockNode::Tabs(_) => None,
    }
}

pub(super) fn find_leaf<T>(node: &DockNode<T>, id: NodeId) -> Option<&TabsNode<T>> {
    match node {
        DockNode::Tabs(t) => (t.id == id).then_some(t),
        DockNode::Split { children, .. } => find_leaf(&children[0], id).or_else(|| find_leaf(&children[1], id)),
    }
}

/// The two halves of `rect` a split gives its children: the line between them is 1px,
/// at a whole pixel.
pub(super) fn split_rects(axis: Axis, fraction: f32, rect: Rect) -> (Rect, Rect) {
    match axis {
        Axis::Horizontal => {
            let pos = (rect.min.x + rect.width() * fraction).round();
            (Rect::from_min_max(rect.min, vec2(pos, rect.max.y)), Rect::from_min_max(vec2(pos + 1.0, rect.min.y), rect.max))
        }
        Axis::Vertical => {
            let pos = (rect.min.y + rect.height() * fraction).round();
            (Rect::from_min_max(rect.min, vec2(rect.max.x, pos)), Rect::from_min_max(vec2(rect.min.x, pos + 1.0), rect.max))
        }
    }
}

/// Where the group `id` of the tree `node` laid out in `rect` is drawn.
pub(super) fn leaf_rect<T>(node: &DockNode<T>, rect: Rect, id: NodeId) -> Option<Rect> {
    match node {
        DockNode::Tabs(t) => (t.id == id).then_some(rect),
        DockNode::Split { axis, fraction, children } => {
            let (a, b) = split_rects(*axis, *fraction, rect);
            leaf_rect(&children[0], a, id).or_else(|| leaf_rect(&children[1], b, id))
        }
    }
}

/// Replaces splits that have an empty tab group with their other child.
fn collapse<T>(node: &mut DockNode<T>) {
    if let DockNode::Split { children, .. } = node {
        collapse(&mut children[0]);
        collapse(&mut children[1]);
        let keep = if children[0].is_empty_tabs() {
            1
        } else if children[1].is_empty_tabs() {
            0
        } else {
            return;
        };
        let kept = std::mem::replace(&mut children[keep], DockNode::empty());
        *node = kept;
    }
}

/// Puts `new` at `side` of `node`, giving it `new_fraction` of the space.
fn split_node<T>(node: &mut DockNode<T>, side: Side, new_fraction: f32, new: DockNode<T>) {
    let old = std::mem::replace(node, DockNode::empty());
    if old.is_empty_tabs() {
        *node = new;
        return;
    }
    let (axis, children, fraction) = match side {
        Side::Left => (Axis::Horizontal, [new, old], new_fraction),
        Side::Right => (Axis::Horizontal, [old, new], 1.0 - new_fraction),
        Side::Top => (Axis::Vertical, [new, old], new_fraction),
        Side::Bottom => (Axis::Vertical, [old, new], 1.0 - new_fraction),
    };
    *node = DockNode::Split { axis, fraction, children: Box::new(children) };
}

static NEXT_DOCK_UID: AtomicU64 = AtomicU64::new(1);

impl<T> DockState<T> {
    /// A single tab group holding `tabs`.
    pub fn new(tabs: Vec<T>) -> DockState<T> {
        DockState::from_root(DockNode::Tabs(TabsNode { id: NodeId(1), tabs, active: 0 }), 2)
    }

    /// A state around a tree whose ids are all below `next_id`.
    pub(super) fn from_root(root: DockNode<T>, next_id: u64) -> DockState<T> {
        DockState {
            root,
            floating: Vec::new(),
            next_id,
            uid: NEXT_DOCK_UID.fetch_add(1, Ordering::Relaxed),
            maximized: None,
            focused: None,
            lifted: None,
        }
    }

    pub(super) fn new_id(&mut self) -> NodeId {
        self.next_id += 1;
        NodeId(self.next_id - 1)
    }

    /// The first tab group of the docked tree (the only one right after [`DockState::new`]).
    pub fn root_id(&self) -> NodeId {
        self.root.first_leaf().id
    }

    /// Splits the tab group `node` (docked or floating), putting a new group with `tabs`
    /// at `side` taking `fraction` of the space. Returns the new group's id. A maximized
    /// group is restored first when the split is docked (the new pane would be hidden).
    pub fn split(&mut self, node: NodeId, side: Side, fraction: f32, tabs: Vec<T>) -> Option<NodeId> {
        if find_leaf(&self.root, node).is_some() {
            self.maximized = None;
        }
        let id = self.new_id();
        let target = self.leaf_mut(node)?;
        split_node(target, side, fraction, DockNode::Tabs(TabsNode { id, tabs, active: 0 }));
        Some(id)
    }

    /// Adds a floating container with one tab group holding `tabs`; returns the group's
    /// id (split it with [`DockState::split`] to build a layout inside the window).
    pub fn add_floating(&mut self, tabs: Vec<T>, rect: Rect) -> NodeId {
        let id = self.new_id();
        let leaf = self.new_id();
        self.floating.push(FloatingDock { id, root: DockNode::Tabs(TabsNode { id: leaf, tabs, active: 0 }), rect });
        leaf
    }

    /// The tab group node `id`, wherever it is.
    fn leaf_mut(&mut self, id: NodeId) -> Option<&mut DockNode<T>> {
        if let Some(n) = find_leaf_mut(&mut self.root, id) {
            return Some(n);
        }
        self.floating.iter_mut().find_map(|f| find_leaf_mut(&mut f.root, id))
    }

    /// A tab group, docked or floating.
    pub fn tabs_node(&self, id: NodeId) -> Option<&TabsNode<T>> {
        find_leaf(&self.root, id).or_else(|| self.floating.iter().find_map(|f| find_leaf(&f.root, id)))
    }

    /// A tab group, docked or floating, to change.
    pub fn tabs_node_mut(&mut self, id: NodeId) -> Option<&mut TabsNode<T>> {
        match self.leaf_mut(id)? {
            DockNode::Tabs(t) => Some(t),
            DockNode::Split { .. } => None,
        }
    }

    /// The container the tab group `id` lives in.
    pub fn container_of(&self, id: NodeId) -> Option<Container> {
        if find_leaf(&self.root, id).is_some() {
            return Some(Container::Main);
        }
        self.floating.iter().find(|f| find_leaf(&f.root, id).is_some()).map(|f| Container::Floating(f.id))
    }

    /// All tab groups: docked ones in tree order, then floating ones.
    pub fn all_nodes(&self) -> Vec<&TabsNode<T>> {
        let mut out = Vec::new();
        self.root.for_each_leaf(&mut |t| out.push(t));
        for f in &self.floating {
            f.root.for_each_leaf(&mut |t| out.push(t));
        }
        out
    }

    /// Calls `f` for every tab group, docked ones in tree order, then floating ones.
    pub fn for_each_node(&self, mut f: impl FnMut(&TabsNode<T>)) {
        self.root.for_each_leaf(&mut |t| f(t));
        for fl in &self.floating {
            fl.root.for_each_leaf(&mut |t| f(t));
        }
    }

    /// Finds the first tab matching `pred`: (group, index).
    pub fn find_tab(&self, pred: impl Fn(&T) -> bool) -> Option<(NodeId, usize)> {
        let mut found = None;
        self.for_each_node(|n| {
            if found.is_none() {
                found = n.tabs.iter().position(&pred).map(|i| (n.id, i));
            }
        });
        found
    }

    /// Appends a tab to a group and makes it active.
    pub fn push_tab(&mut self, node: NodeId, tab: T) -> bool {
        match self.tabs_node_mut(node) {
            Some(t) => {
                t.tabs.push(tab);
                t.active = t.tabs.len() - 1;
                true
            }
            None => false,
        }
    }

    /// Makes tab `index` of group `node` the active one and gives the group the focus
    /// (its tab bar scrolls the tab into view). A docked group hidden behind the maximized
    /// one is shown again (the maximized one is restored).
    pub fn set_active(&mut self, node: NodeId, index: usize) -> bool {
        match self.tabs_node_mut(node) {
            Some(t) if index < t.tabs.len() => {
                t.active = index;
                self.reveal(node);
                self.focused = Some(node);
                true
            }
            _ => false,
        }
    }

    /// Shows the first tab matching `pred` (an editor already open for a file, say): makes
    /// it active and focuses its group. False when no tab matches.
    pub fn focus_tab(&mut self, pred: impl Fn(&T) -> bool) -> bool {
        match self.find_tab(pred) {
            Some((node, index)) => self.set_active(node, index),
            None => false,
        }
    }

    /// The active tab of the focused group.
    pub fn active_tab(&self) -> Option<&T> {
        let t = self.tabs_node(self.focused_node())?;
        t.tabs.get(t.active)
    }

    /// The group with the focus: the one last pressed (or given it with
    /// [`DockState::set_active`]), else the maximized one, else the first docked group.
    /// Never a docked group hidden behind the maximized one.
    pub fn focused_node(&self) -> NodeId {
        self.focused
            .filter(|&f| self.tabs_node(f).is_some() && !self.hidden(f))
            .or(self.maximized)
            .unwrap_or_else(|| self.root_id())
    }

    /// Gives group `node` the focus (showing it, if the maximized group hides it).
    pub fn focus(&mut self, node: NodeId) {
        if self.tabs_node(node).is_some() {
            self.reveal(node);
            self.focused = Some(node);
        }
    }

    /// A docked group behind the maximized one (not drawn).
    fn hidden(&self, node: NodeId) -> bool {
        self.maximized.is_some_and(|m| m != node) && find_leaf(&self.root, node).is_some()
    }

    /// Restores the maximized group if it hides `node`.
    fn reveal(&mut self, node: NodeId) {
        if self.hidden(node) {
            self.maximized = None;
        }
    }

    /// Activates the tab `delta` places after the active one in group `node`, wrapping
    /// around (Ctrl+PageDown is `1`, Ctrl+PageUp `-1`).
    pub fn select_relative(&mut self, node: NodeId, delta: isize) {
        if let Some(t) = self.tabs_node_mut(node) {
            let n = t.tabs.len() as isize;
            if n > 0 {
                t.active = (t.active as isize + delta).rem_euclid(n) as usize;
            }
        }
    }

    /// The docked group shown filling the whole dock area, if any.
    pub fn maximized(&self) -> Option<NodeId> {
        self.maximized
    }

    /// Makes the docked group `node` fill the dock area (it grows over the others), or
    /// puts it back when it already does. Floating groups don't maximize.
    pub fn toggle_maximized(&mut self, node: NodeId) {
        if self.maximized == Some(node) {
            self.maximized = None;
        } else if find_leaf(&self.root, node).is_some() && matches!(self.root, DockNode::Split { .. }) {
            self.maximized = Some(node);
            self.focused = Some(node);
        }
    }

    /// Puts the maximized group (if any) back in its place.
    pub fn restore(&mut self) {
        self.maximized = None;
    }

    /// Forgets the maximized / focused groups once they're gone.
    pub(super) fn validate(&mut self) {
        if self.maximized.is_some_and(|m| find_leaf(&self.root, m).is_none()) {
            self.maximized = None;
        }
        if self.lifted.is_some_and(|m| find_leaf(&self.root, m).is_none()) {
            self.lifted = None;
        }
        if self.focused.is_some_and(|f| self.tabs_node(f).is_none()) {
            self.focused = None;
        }
    }

    /// Moves tab `index` of group `from` into group `to` at position `at` (clamped; within
    /// one group, the place among the other tabs), making it the active tab there. Groups
    /// left empty collapse. False when either group or the tab doesn't exist.
    pub fn move_tab(&mut self, from: NodeId, index: usize, to: NodeId, at: usize) -> bool {
        if self.tabs_node(to).is_none() || self.tabs_node(from).is_none_or(|t| index >= t.tabs.len()) {
            return false;
        }
        if from == to {
            let t = self.tabs_node_mut(from).expect("checked above");
            let tab = t.tabs.remove(index);
            let at = at.min(t.tabs.len());
            t.tabs.insert(at, tab);
            t.active = at;
        } else {
            let tab = self.take_tab(from, index).expect("checked above");
            let t = self.tabs_node_mut(to).expect("checked above");
            let at = at.min(t.tabs.len());
            t.tabs.insert(at, tab);
            t.active = at;
            self.collapse_empty();
        }
        self.reveal(to);
        self.focused = Some(to);
        true
    }

    /// Moves tab `index` of group `node` into a new group at `side` of it, taking half
    /// the space; returns the new group. None when the group has only that tab.
    pub fn split_tab(&mut self, node: NodeId, index: usize, side: Side) -> Option<NodeId> {
        if self.tabs_node(node)?.tabs.len() < 2 {
            return None;
        }
        let tab = self.take_tab(node, index)?;
        let id = self.split(node, side, 0.5, vec![tab])?;
        self.maximized = None;
        self.focused = Some(id);
        Some(id)
    }

    /// Moves tab `index` of group `node` into a new floating window at `rect`; returns
    /// the window's group. None when it's already the only tab of a floating window.
    pub fn float_tab(&mut self, node: NodeId, index: usize, rect: Rect) -> Option<NodeId> {
        let alone = self.tabs_node(node)?.tabs.len() == 1
            && matches!(self.container_of(node), Some(Container::Floating(c))
                if self.floating.iter().any(|f| f.id == c && matches!(f.root, DockNode::Tabs(_))));
        if alone {
            return None;
        }
        let tab = self.take_tab(node, index)?;
        self.collapse_empty();
        let leaf = self.add_floating(vec![tab], rect);
        self.focused = Some(leaf);
        Some(leaf)
    }

    /// Removes a tab; empty groups collapse and empty floating containers close.
    pub fn remove_tab(&mut self, node: NodeId, index: usize) -> Option<T> {
        let tab = self.take_tab(node, index)?;
        self.collapse_empty();
        Some(tab)
    }

    /// Removes the first tab matching `pred` (see [`DockState::remove_tab`]).
    pub fn remove_where(&mut self, pred: impl Fn(&T) -> bool) -> Option<T> {
        let (node, index) = self.find_tab(pred)?;
        self.remove_tab(node, index)
    }

    /// Removes a floating container and returns its tabs.
    pub fn close_floating(&mut self, id: NodeId) -> Vec<T> {
        let mut out = Vec::new();
        if let Some(i) = self.floating.iter().position(|f| f.id == id) {
            self.floating.remove(i).root.drain_tabs(&mut out);
        }
        out
    }

    pub(super) fn take_tab(&mut self, node: NodeId, index: usize) -> Option<T> {
        let t = self.tabs_node_mut(node)?;
        if index >= t.tabs.len() {
            return None;
        }
        let tab = t.tabs.remove(index);
        if t.active > index || t.active >= t.tabs.len() {
            t.active = t.active.saturating_sub(1);
        }
        Some(tab)
    }

    pub(super) fn collapse_empty(&mut self) {
        collapse(&mut self.root);
        for f in &mut self.floating {
            collapse(&mut f.root);
        }
        self.floating.retain(|f| !f.root.is_empty_tabs());
        self.validate();
    }

    /// Moves the dragged tab (or floating container) to `target`.
    pub(super) fn apply_drop(&mut self, source: DragSource, target: DropTarget, pointer: Vec2) {
        // Drops that would leave everything as it is.
        let tabs_in = |s: &Self, node: NodeId| s.tabs_node(node).map_or(0, |n| n.tabs.len());
        let noop = match (source, target) {
            (DragSource::Container(_), DropTarget::Float) => true,
            (DragSource::Container(c), DropTarget::Node(t, _) | DropTarget::Insert(t, _)) => {
                self.container_of(t) == Some(Container::Floating(c))
            }
            (DragSource::Container(c), DropTarget::Outer(Container::Floating(o), _)) => c == o,
            (DragSource::Tab { node, .. }, DropTarget::Node(t, None)) => node == t,
            (DragSource::Tab { node, .. }, DropTarget::Node(t, Some(_))) => node == t && tabs_in(self, node) <= 1,
            // The only tab of a floating window dropped outside: the window itself stays.
            (DragSource::Tab { node, .. }, DropTarget::Float) => {
                tabs_in(self, node) <= 1
                    && matches!(self.container_of(node), Some(Container::Floating(c))
                        if self.floating.iter().any(|f| f.id == c && matches!(f.root, DockNode::Tabs(_))))
            }
            _ => false,
        };
        if noop {
            return;
        }
        // A drop that adds a split shows it: the maximized group goes back to its place.
        if matches!(target, DropTarget::Node(_, Some(_)) | DropTarget::Outer(..)) {
            self.maximized = None;
        }
        if let (DragSource::Tab { node, index }, DropTarget::Insert(to, at)) = (source, target) {
            self.move_tab(node, index, to, at);
            return;
        }
        let payload = match source {
            DragSource::Tab { node, index } => match self.take_tab(node, index) {
                Some(t) => DockNode::Tabs(TabsNode { id: self.new_id(), tabs: vec![t], active: 0 }),
                None => return,
            },
            DragSource::Container(id) => match self.floating.iter().position(|f| f.id == id) {
                Some(i) => self.floating.remove(i).root,
                None => return,
            },
        };
        self.collapse_empty();
        let payload = match target {
            DropTarget::Node(id, None) | DropTarget::Insert(id, _) => match self.tabs_node_mut(id) {
                Some(t) => {
                    let at = match target {
                        DropTarget::Insert(_, at) => at.min(t.tabs.len()),
                        _ => t.tabs.len(),
                    };
                    let active = at + payload.first_leaf().active;
                    let mut moved = Vec::new();
                    payload.drain_tabs(&mut moved);
                    t.tabs.splice(at..at, moved);
                    t.active = active.min(t.tabs.len().saturating_sub(1));
                    self.focused = Some(id);
                    return;
                }
                None => payload,
            },
            DropTarget::Node(id, Some(side)) => {
                let new = payload.first_leaf().id;
                match self.leaf_mut(id) {
                    Some(n) => {
                        split_node(n, side, 0.5, payload);
                        self.focused = Some(new);
                        return;
                    }
                    None => payload,
                }
            }
            DropTarget::Outer(Container::Main, side) => {
                self.focused = Some(payload.first_leaf().id);
                split_node(&mut self.root, side, 0.25, payload);
                return;
            }
            DropTarget::Outer(Container::Floating(c), side) => match self.floating.iter_mut().find(|f| f.id == c) {
                Some(f) => {
                    self.focused = Some(payload.first_leaf().id);
                    split_node(&mut f.root, side, 0.35, payload);
                    return;
                }
                None => payload,
            },
            DropTarget::Float => payload,
        };
        let id = self.new_id();
        self.focused = Some(payload.first_leaf().id);
        let rect = Rect::from_min_size(pointer - vec2(60.0, 14.0), vec2(360.0, 260.0));
        self.floating.push(FloatingDock { id, root: payload, rect });
    }
}
