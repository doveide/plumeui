//! Drawing a dock area: splitters, tab bars (reordering, scrolling, menus), floating dock
//! windows, the maximized group and the drag-and-drop overlay.

use super::drag::{paint_indicator, DockDrag, DragSource, DropTarget, Indicators, Spot};
use super::tree::{
    find_leaf_mut, leaf_rect, split_rects, Axis, Container, DockNode, DockState, DockTab, FloatingDock, NodeId, Side, TabsNode, FLOAT_MIN,
};
use crate::anim::Motion;
use crate::geom::{vec2, Rect, Vec2};
use crate::input::{CursorIcon, Event, Key, PointerButton};
use crate::paint::{Corners, Transform};
use crate::text::FontId;
use crate::ui::widgets::window::{window_frame, WindowFrame};
use crate::ui::{Align, Glyph, Id, LayerId, MenuItem, Order, Popover, PopoverAlign, Response, Sense, Style, Ui};

const SPLITTER_HIT: f32 = 6.0;
const MIN_PANE: f32 = 80.0;
/// Space before the first tab and after the last.
const BAR_PAD: f32 = 6.0;
/// Space between two tabs.
const TAB_GAP: f32 = 2.0;
/// Width of the button listing a crowded bar's tabs.
const OVERFLOW_W: f32 = 30.0;
/// How close to either end of a crowded bar a dragged tab scrolls it, and how fast (px/s).
const EDGE_SCROLL: f32 = 28.0;
const EDGE_SCROLL_SPEED: f32 = 600.0;

/// What a dock area did this frame ([`Ui::dock_area`]). Empty most frames (no allocation).
#[derive(Debug)]
pub struct DockResponse<T> {
    /// Tabs closed this frame (their close button, a middle click, the tab menu, a floating
    /// window's close button), already out of the state.
    pub closed: Vec<T>,
    /// [`DockTab::dirty`] tabs asked to close, still in the state: ask the user, then
    /// [`DockState::remove_tab`] them (or keep them). Group and index as of the end of the
    /// frame: a confirmation that takes frames (a dialog) should remember the tab itself and
    /// remove it with [`DockState::remove_where`], as the user may move tabs meanwhile.
    pub close_requests: Vec<(NodeId, usize)>,
}

impl<T> Default for DockResponse<T> {
    fn default() -> Self {
        DockResponse { closed: Vec::new(), close_requests: Vec::new() }
    }
}

/// What a tab bar remembers: how far a crowded bar is scrolled, and the tab it last showed
/// active (one that becomes active is scrolled into view).
#[derive(Clone, Copy, Debug, Default)]
pub(in crate::ui) struct TabBarMemory {
    offset: f32,
    active: Option<Id>,
}

/// The dock menu that is open (one at a time).
#[derive(Clone, Copy, Debug, PartialEq)]
pub(in crate::ui) enum DockMenu {
    /// A tab's right-click menu, at the pointer.
    Tab { area: Id, node: NodeId, tab: Id, at: Vec2 },
    /// The list of a crowded tab bar's tabs.
    Overflow { area: Id, node: NodeId },
}

/// A change asked for while the tree was drawn, made once it's drawn.
#[derive(Clone, Copy, Debug)]
enum Action {
    Close(NodeId, usize),
    CloseOthers(NodeId, usize),
    CloseRight(NodeId, usize),
    CloseAll(NodeId),
    Split(NodeId, usize, Side),
    Float(NodeId, usize, Rect),
    ToggleMaximize(NodeId),
    /// A floating container's close button.
    CloseWindow(NodeId),
}

/// What the recursive drawing passes around.
struct DockCtx<'c, T> {
    area: Id,
    content: &'c mut dyn FnMut(&mut Ui, &mut T),
    /// Record pane rects for drop targeting (a drag of this area is in progress).
    collect: bool,
    container: Container,
    /// Show tab bars even on single-tab groups.
    always_bar: bool,
    /// The container is a single group (a floating window without splits).
    single_group: bool,
    /// Draw the pane background (floating windows keep their frosted glass).
    fill_body: bool,
    /// The group with the focus (its active tab is accented).
    focused: NodeId,
    /// The drag of this area in progress, and the width of the gap it opens in a tab bar.
    drag: Option<DockDrag>,
    drag_w: f32,
    /// More than one docked group: one can be maximized.
    can_maximize: bool,
    maximized: Option<NodeId>,
    /// The group drawn over the others (growing to fill the area or shrinking back): its
    /// place is left empty.
    lifted: Option<NodeId>,
    /// A group was pressed: it takes the focus.
    focus_to: Option<NodeId>,
    /// The open dock menu's group was drawn (a menu whose group isn't is dropped).
    menu_seen: bool,
    action: Option<Action>,
}

fn show_node<T: DockTab>(ui: &mut Ui, dc: &mut DockCtx<T>, node: &mut DockNode<T>, rect: Rect) {
    match node {
        DockNode::Tabs(tabs) if dc.lifted == Some(tabs.id) => {
            let bg = ui.style().bg;
            ui.painter().rect(rect, 0.0, bg);
        }
        DockNode::Tabs(tabs) => show_tabs(ui, dc, tabs, rect),
        DockNode::Split { axis, fraction, children } => {
            let horizontal = *axis == Axis::Horizontal;
            let (start, size) = if horizontal { (rect.min.x, rect.width()) } else { (rect.min.y, rect.height()) };
            let splitter = |pos: f32| {
                if horizontal {
                    Rect::from_min_max(vec2(pos - SPLITTER_HIT * 0.5, rect.min.y), vec2(pos + SPLITTER_HIT * 0.5, rect.max.y))
                } else {
                    Rect::from_min_max(vec2(rect.min.x, pos - SPLITTER_HIT * 0.5), vec2(rect.max.x, pos + SPLITTER_HIT * 0.5))
                }
            };
            let sid = dc.area.with(("splitter", children[0].first_leaf().id, children[1].first_leaf().id));
            let resp = ui.response(sid, splitter(start + size * *fraction), Sense::CLICK_AND_DRAG);
            if resp.dragged {
                if let Some(p) = ui.pointer_pos() {
                    let v = if horizontal { p.x } else { p.y };
                    let min_f = (MIN_PANE / size.max(1.0)).min(0.5);
                    *fraction = ((v - start) / size.max(1.0)).clamp(min_f, 1.0 - min_f);
                }
            }
            // A double click shares the space evenly again.
            if resp.double_clicked {
                *fraction = 0.5;
            }
            if resp.hovered || resp.dragged {
                ui.set_cursor(if horizontal { CursorIcon::ResizeHorizontal } else { CursorIcon::ResizeVertical });
            }

            // Children share the space, separated by a 1px line.
            let (a, b) = split_rects(*axis, *fraction, rect);
            let pos = if horizontal { a.max.x } else { a.max.y };
            {
                let [c0, c1] = &mut **children;
                show_node(ui, dc, c0, a);
                show_node(ui, dc, c1, b);
            }

            // Registered after the children so it takes input over their edges.
            ui.register(sid, splitter(pos), Sense::CLICK_AND_DRAG);
            let st = ui.style().clone();
            let hot = ui.anim_bool(sid.with("hot"), resp.hovered || resp.dragged);
            let line = if horizontal {
                Rect::from_xywh(pos, rect.min.y, 1.0, rect.height())
            } else {
                Rect::from_xywh(rect.min.x, pos, rect.width(), 1.0)
            };
            ui.painter().rect(line, 0.0, st.border.lerp(st.accent.with_alpha(0.8), hot));
        }
    }
}

/// Width of a tab button.
fn tab_width<T: DockTab>(ui: &mut Ui, tab: &T, font_size: f32, icon_size: f32) -> f32 {
    let tw = ui.text_width(tab.title(), FontId::UI, font_size);
    let icon = if tab.icon().is_some() { icon_size + 6.0 } else { 0.0 };
    let close = if tab.closable() || tab.dirty() { 22.0 } else { 0.0 };
    (12.0 + icon + tw + close + 12.0).clamp(48.0, 220.0)
}

fn tab_close_rect(r: Rect) -> Rect {
    Rect::from_center_size(vec2(r.max.x - 14.0, r.center().y), vec2(16.0, 16.0))
}

/// A pointer button went down in `rect` this frame on this ui's layer (nothing above it
/// took the press).
fn pressed_in(ui: &Ui, rect: Rect) -> bool {
    let ctx = &*ui.ctx;
    ctx.input.pressed.iter().flatten().any(|&p| rect.contains(p) && ctx.top_hit(p).is_some_and(|w| w.layer == ui.layer_id))
}

/// A tab group: tab bar plus the active tab's content.
fn show_tabs<T: DockTab>(ui: &mut Ui, dc: &mut DockCtx<T>, tabs: &mut TabsNode<T>, rect: Rect) {
    let st = ui.style().clone();
    let show_bar = dc.always_bar || tabs.tabs.len() > 1;
    let bar_h = if show_bar { st.tab_bar_height } else { 0.0 };
    let (bar, body) = rect.split_top(bar_h);
    tabs.active = tabs.active.min(tabs.tabs.len().saturating_sub(1));

    // The whole group takes presses on its empty parts (so a press anywhere in it gives it
    // the focus) and blocks the pointer to whatever is beneath.
    let gid = dc.area.with(("group", tabs.id));
    if pressed_in(ui, rect) {
        dc.focus_to = Some(tabs.id);
    }
    ui.register(gid, rect, Sense::HOVER);

    let (insert, slot) = if show_bar { tab_bar(ui, dc, tabs, bar, rect, &st) } else { (0, Rect::ZERO) };
    if dc.collect {
        ui.ctx.dock_spots.push(Spot { container: dc.container, node: Some(tabs.id), rect, bar, insert, slot });
    }
    if dc.fill_body {
        ui.painter().rect(body, 0.0, st.panel);
    }
    let inner = body.expand(-st.padding);
    match tabs.tabs.get_mut(tabs.active) {
        Some(tab) => {
            let cid = dc.area.with(("content", &*tab));
            let content = &mut *dc.content;
            ui.clipped_child(cid, inner, body, |cui| content(cui, tab));
        }
        None => ui.paint_text(body, Align::Center, "Drop a tab here", FontId::UI, st.font_size, st.text_faint),
    }
}

/// A group's tab bar: the tabs (parting for a tab dragged over the bar, sliding into new
/// places, scrolling when crowded), the active tab's highlight, close buttons and dirty
/// dots, the overflow button and the menus. Returns where a tab dragged over the bar
/// would go (an index among the group's other tabs) and the slot it would take.
fn tab_bar<T: DockTab>(ui: &mut Ui, dc: &mut DockCtx<T>, tabs: &mut TabsNode<T>, bar: Rect, group: Rect, st: &Style) -> (usize, Rect) {
    let bar_id = dc.area.with(("bar", tabs.id));
    {
        let p = ui.painter();
        p.rect(bar, 0.0, st.bg);
        p.rect(Rect::from_xywh(bar.min.x, bar.max.y - 1.0, bar.width(), 1.0), 0.0, st.border);
    }
    let isz = (st.font_size + 1.0).round();
    let top = bar.min.y + 5.0;
    let tab_h = bar.max.y - top;

    // A tab of this area being dragged: from this group (`dragged`), and where in this bar
    // last frame's drop would have gone (`gap_at`). While the bar is the target, the tabs
    // part there and the dragged tab leaves its own place.
    // (A dragged index past the end: the tab went away mid-drag.)
    let dragged = match dc.drag {
        Some(DockDrag { source: DragSource::Tab { node, index }, .. }) if node == tabs.id && index < tabs.tabs.len() => Some(index),
        _ => None,
    };
    let gap_at = match dc.drag.and_then(|d| d.target) {
        Some(DropTarget::Insert(n, i)) if n == tabs.id => Some(i),
        _ => None,
    };
    let hidden = gap_at.and(dragged);
    let gap_w = dc.drag_w + TAB_GAP;

    // Each tab's (x, width) along the bar's content (NaN x: not shown), from a reused
    // buffer: no allocation once it has grown.
    let mut spans = std::mem::take(&mut ui.ctx.dock_spans);
    spans.clear();
    for tab in &tabs.tabs {
        let w = tab_width(ui, tab, st.font_size, isz);
        spans.push((0.0, w));
    }
    let mut x = BAR_PAD;
    let mut shown = 0;
    for (i, span) in spans.iter_mut().enumerate() {
        if Some(i) == hidden {
            span.0 = f32::NAN;
            continue;
        }
        if gap_at == Some(shown) {
            x += gap_w;
        }
        span.0 = x;
        x += span.1 + TAB_GAP;
        shown += 1;
    }
    if gap_at.is_some_and(|g| g >= shown) {
        x += gap_w;
    }
    let content_w = x - TAB_GAP + BAR_PAD;
    let overflow = content_w > bar.width() + 0.5;
    let strip = Rect::from_min_max(bar.min, vec2(if overflow { bar.max.x - OVERFLOW_W } else { bar.max.x }, bar.max.y));

    // Scrolling: the wheel over the bar, a dragged tab near either end, and a tab that
    // just became active (clicked, dropped, opened, picked from the list) comes into view.
    ui.register(bar_id, bar, Sense::SCROLL);
    let mut mem = ui.ctx.tab_bars.get(&bar_id).copied().unwrap_or_default();
    if ui.ctx.scroll_target == Some(bar_id) {
        let s = ui.input().scroll;
        mem.offset -= s.x + s.y;
    }
    if dc.drag.is_some() && overflow {
        if let Some(p) = ui.pointer_pos().filter(|p| bar.contains(*p)) {
            let step = EDGE_SCROLL_SPEED * ui.input().dt;
            if p.x < strip.min.x + EDGE_SCROLL {
                mem.offset -= step;
                ui.request_repaint();
            } else if p.x > strip.max.x - EDGE_SCROLL {
                mem.offset += step;
                ui.request_repaint();
            }
        }
    }
    let active_id = tabs.tabs.get(tabs.active).map(|t| dc.area.with(("tab", t)));
    if active_id != mem.active {
        mem.active = active_id;
        if let Some(&(ax, aw)) = spans.get(tabs.active).filter(|s| !s.0.is_nan()) {
            let view = strip.width();
            if ax - BAR_PAD < mem.offset {
                mem.offset = ax - BAR_PAD;
            } else if ax + aw + BAR_PAD > mem.offset + view {
                mem.offset = ax + aw + BAR_PAD - view;
            }
        }
    }
    mem.offset = mem.offset.clamp(0.0, (content_w - strip.width()).max(0.0));
    ui.ctx.tab_bars.insert(bar_id, mem);
    let offset = ui.animate_id(bar_id.with("offset"), mem.offset, st.motion_spring);
    // Bar content x to screen x.
    let origin = strip.min.x - offset;

    // Where a tab dragged over the bar would go: before the first tab (as drawn, so an
    // open gap keeps its place under the pointer) whose middle is right of the pointer.
    let mut insert = 0;
    let mut slot = Rect::ZERO;
    let own_container = matches!(dc.drag, Some(DockDrag { source: DragSource::Container(c), .. }) if dc.container == Container::Floating(c));
    if dc.collect && !own_container {
        if let Some(p) = ui.pointer_pos().filter(|p| bar.contains(*p)) {
            let px = p.x - origin;
            let others = spans.len() - usize::from(dragged.is_some());
            insert = others;
            let mut k = 0;
            for (i, &(x, w)) in spans.iter().enumerate() {
                if Some(i) == dragged {
                    continue;
                }
                if px < x + w * 0.5 {
                    insert = k;
                    break;
                }
                k += 1;
            }
            // The slot: where the tab would sit once dropped (the other tabs closed up).
            let mut sx = BAR_PAD;
            let mut k = 0;
            for (i, &(_, w)) in spans.iter().enumerate() {
                if Some(i) == dragged {
                    continue;
                }
                if k == insert {
                    break;
                }
                sx += w + TAB_GAP;
                k += 1;
            }
            slot = Rect::from_min_size(vec2(origin + sx, top), vec2(dc.drag_w, tab_h));
        }
    }

    // The tabs, clipped to the strip (input too).
    let saved_clip = ui.clip;
    let strip_clip = strip.intersect(&saved_clip);
    ui.clip = strip_clip;
    ui.painter().push_clip(strip_clip);

    // Sliding highlight behind the active tab (bar-relative, so a moving window carries it
    // along), accented while the group has the focus.
    let focus = ui.anim_bool(dc.area.with(("focus", tabs.id)), dc.focused == tabs.id);
    if let Some(&(ax, aw)) = spans.get(tabs.active).filter(|s| !s.0.is_nan()) {
        let target = Rect::from_min_size(vec2(ax, 5.0), vec2(aw, tab_h));
        let hl = ui.animate_id(dc.area.with(("tab_highlight", tabs.id)), target, st.motion_spring);
        let hl = hl.translate(vec2(origin, bar.min.y));
        let p = ui.painter();
        p.rect_bordered(hl, Corners::top(st.rounding), st.panel, 1.0, st.border);
        // Open the bottom edge so the tab joins the panel below.
        p.rect(Rect::from_xywh(hl.min.x + 1.0, hl.max.y - 1.0, hl.width() - 2.0, 1.0), 0.0, st.panel);
        let accent = st.accent.with_alpha(0.85 * (0.25 + 0.75 * focus));
        p.rect(Rect::from_xywh(hl.min.x + 6.0, hl.min.y, (hl.width() - 12.0).max(0.0), 2.0), 1.0, accent);
    }

    let mut activate = None;
    for (i, tab) in tabs.tabs.iter().enumerate() {
        let (x, w) = spans[i];
        if x.is_nan() {
            continue;
        }
        let tid = dc.area.with(("tab", tab));
        // Tabs slide into new places (reordered, a neighbour closed, parting for a drop).
        let ax = ui.animate_id(tid.with("x"), x, st.motion_spring);
        let r = Rect::from_min_size(vec2(origin + ax, top), vec2(w, tab_h));
        if r.max.x <= strip.min.x || r.min.x >= strip.max.x {
            continue;
        }
        let resp = ui.interact(r, tid, Sense::CLICK_AND_DRAG);
        if resp.pressed {
            activate = Some(i);
        }
        if resp.drag_started {
            ui.ctx.dock_drag =
                Some(DockDrag { area: dc.area, source: DragSource::Tab { node: tabs.id, index: i }, preview: None, target: None });
        }
        if resp.double_clicked && dc.can_maximize && dc.container == Container::Main {
            dc.action = Some(Action::ToggleMaximize(tabs.id));
        }
        if resp.middle_clicked && tab.closable() {
            dc.action = Some(Action::Close(tabs.id, i));
        }
        if resp.secondary_clicked {
            let at = ui.pointer_pos().unwrap_or(r.center());
            ui.ctx.dock_menu = Some(DockMenu::Tab { area: dc.area, node: tabs.id, tab: tid, at });
            activate = Some(i);
        }
        let active = i == tabs.active;
        let hover = ui.anim_bool(tid.with("hover"), resp.hovered);
        if !active && hover > 0.0 {
            ui.painter().rect(r, Corners::top(st.rounding), st.raised.with_alpha(0.6 * hover));
        }
        let mut color = if active { st.text } else { st.text_muted.lerp(st.text, hover) };
        if dragged == Some(i) {
            color = color.with_alpha(0.4);
        }

        let mut tx = r.min.x + 12.0;
        if let Some(icon) = tab.icon() {
            let ic = if active { st.accent_text } else { color };
            ui.paint_icon(vec2(tx + isz * 0.5, r.center().y), isz, icon, ic);
            tx += isz + 6.0;
        }
        let (closable, dirty) = (tab.closable(), tab.dirty());
        let right = if closable || dirty { r.max.x - 24.0 } else { r.max.x - 10.0 };
        let label = Rect::from_min_max(vec2(tx, r.min.y), vec2(right, r.max.y));
        ui.paint_text_truncated(label, Align::Left, tab.title(), FontId::UI, st.font_size, color);

        // The close button; a dirty tab shows a dot there until it's hovered.
        if closable || dirty {
            let cr = tab_close_rect(r);
            let cid = tid.with("close");
            let c = if closable { ui.interact(cr, cid, Sense::CLICK) } else { Response::default() };
            if c.clicked || c.middle_clicked {
                dc.action = Some(Action::Close(tabs.id, i));
            }
            let ch = ui.anim_bool(cid.with("hover"), c.hovered);
            let cross = if closable { hover.max(ch).max(if active && !dirty { 0.7 } else { 0.0 }) } else { 0.0 };
            if dirty && cross < 1.0 {
                let dot = Rect::from_center_size(cr.center(), vec2(7.0, 7.0));
                ui.painter().rect(dot, 3.5, color.with_alpha(color.a * (1.0 - cross)));
            }
            if ch > 0.0 {
                ui.painter().rect(cr, 4.0, st.raised_hover.with_alpha(ch));
            }
            if cross > 0.0 {
                let k = cr.center();
                let xc = st.text_muted.lerp(st.text, ch).with_alpha(cross);
                ui.painter().line(k + vec2(-3.5, -3.5), k + vec2(3.5, 3.5), 1.3, xc);
                ui.painter().line(k + vec2(3.5, -3.5), k + vec2(-3.5, 3.5), 1.3, xc);
            }
        }
    }
    ui.painter().pop_clip();
    ui.clip = saved_clip;

    // A crowded bar: a button at its end lists every tab.
    let more = Rect::from_min_max(vec2(strip.max.x + 2.0, top + 1.0), vec2(bar.max.x - 4.0, bar.max.y - 3.0));
    let list_open = matches!(ui.ctx.dock_menu, Some(DockMenu::Overflow { area, node }) if area == dc.area && node == tabs.id);
    if overflow {
        let mid = bar_id.with("more");
        let resp = ui.interact(more, mid, Sense::CLICK);
        if resp.clicked {
            ui.ctx.dock_menu = if list_open { None } else { Some(DockMenu::Overflow { area: dc.area, node: tabs.id }) };
        }
        let hot = ui.anim_bool(mid.with("hover"), resp.hovered || list_open);
        if hot > 0.0 {
            ui.painter().rect(more, st.rounding, st.raised_hover.with_alpha(hot));
        }
        // The tabs run out under a fade into the button.
        let fade = Rect::from_min_max(vec2(strip.max.x - 16.0, top), vec2(strip.max.x, bar.max.y - 1.0));
        ui.painter().rect(fade, 0.0, crate::paint::Fill::linear(fade.min, vec2(fade.max.x, fade.min.y), st.bg.with_alpha(0.0), st.bg));
        ui.paint_glyph(Glyph::ChevronDown, more.center(), 14.0, st.text_muted.lerp(st.text, hot));
    }

    // The open menu, if it's one of this group's.
    let mut picked = None;
    match ui.ctx.dock_menu {
        Some(DockMenu::Overflow { area, node }) if area == dc.area && node == tabs.id => {
            dc.menu_seen = true;
            if overflow {
                picked = overflow_menu(ui, dc.area, tabs, more);
            } else {
                ui.ctx.dock_menu = None;
            }
        }
        Some(DockMenu::Tab { area, node, tab, at }) if area == dc.area && node == tabs.id => {
            dc.menu_seen = true;
            match tabs.tabs.iter().position(|t| dc.area.with(("tab", t)) == tab) {
                Some(i) => tab_menu(ui, dc, tabs, i, at, group),
                None => ui.ctx.dock_menu = None,
            }
        }
        _ => {}
    }
    if let Some(i) = activate.or(picked) {
        tabs.active = i;
    }
    ui.ctx.dock_spans = spans;
    (insert, slot)
}

/// Every tab of a crowded bar; returns the one picked.
fn overflow_menu<T: DockTab>(ui: &mut Ui, area: Id, tabs: &TabsNode<T>, anchor: Rect) -> Option<usize> {
    let mut open = true;
    let mut picked = None;
    Popover::new(("dock_overflow", area)).anchor(anchor).align(PopoverAlign::End).width(260.0).open(&mut open).show(ui, |ui| {
        for (i, tab) in tabs.tabs.iter().enumerate() {
            let mut item = MenuItem::new(tab.title()).checked(i == tabs.active);
            if let Some(icon) = tab.icon() {
                item = item.icon(icon);
            }
            if ui.menu_item(item).clicked {
                picked = Some(i);
                ui.close_popover();
            }
        }
    });
    if !open {
        ui.ctx.dock_menu = None;
    }
    picked
}

/// The right-click menu of tab `i`: the tab's own rows, then closing, splitting, floating
/// and maximizing.
fn tab_menu<T: DockTab>(ui: &mut Ui, dc: &mut DockCtx<T>, tabs: &mut TabsNode<T>, i: usize, at: Vec2, group: Rect) {
    let node = tabs.id;
    let n = tabs.tabs.len();
    let closable = tabs.tabs[i].closable();
    let others = tabs.tabs.iter().enumerate().any(|(j, t)| j != i && t.closable());
    let right = tabs.tabs[i + 1..].iter().any(|t| t.closable());
    let floats = !(dc.single_group && dc.container != Container::Main && n == 1);
    let maximize = dc.container == Container::Main && dc.can_maximize;
    let maximized = dc.maximized == Some(node);
    let window = Rect::from_min_size(group.min + vec2(40.0, 40.0), vec2(group.width().clamp(320.0, 520.0), group.height().clamp(220.0, 420.0)));
    let mut open = true;
    let mut action = None;
    Popover::new(("dock_tab_menu", dc.area)).anchor(Rect::from_min_size(at, Vec2::ZERO)).width(220.0).open(&mut open).show(ui, |ui| {
        let before = ui.used;
        tabs.tabs[i].context_menu(ui);
        if ui.used != before {
            ui.menu_separator();
        }
        let mut row = |ui: &mut Ui, label: &str, enabled: bool, then: Action| {
            if ui.menu_item(MenuItem::new(label).enabled(enabled)).clicked {
                action = Some(then);
                ui.close_popover();
            }
        };
        row(ui, "Close", closable, Action::Close(node, i));
        row(ui, "Close others", others, Action::CloseOthers(node, i));
        row(ui, "Close to the right", right, Action::CloseRight(node, i));
        row(ui, "Close all", closable || others, Action::CloseAll(node));
        ui.menu_separator();
        row(ui, "Split right", n > 1, Action::Split(node, i, Side::Right));
        row(ui, "Split down", n > 1, Action::Split(node, i, Side::Bottom));
        row(ui, "Move to new window", floats, Action::Float(node, i, window));
        if maximize {
            ui.menu_separator();
            row(ui, if maximized { "Restore" } else { "Maximize" }, true, Action::ToggleMaximize(node));
        }
    });
    if action.is_some() {
        dc.action = action;
    }
    if !open {
        ui.ctx.dock_menu = None;
    }
}

/// Closes the closable tabs of group `node` that `pick` picks (by index): clean ones are
/// removed into `out.closed`, dirty ones only asked for in `out.close_requests`.
fn close_tabs<T: DockTab>(state: &mut DockState<T>, node: NodeId, pick: impl Fn(usize) -> bool, out: &mut DockResponse<T>) {
    let Some(group) = state.tabs_node(node) else { return };
    let mut remove = Vec::new();
    for (j, tab) in group.tabs.iter().enumerate() {
        if !pick(j) || !tab.closable() {
            continue;
        }
        if tab.dirty() {
            out.close_requests.push((node, j - remove.len()));
        } else {
            remove.push(j);
        }
    }
    let from = out.closed.len();
    for &j in remove.iter().rev() {
        out.closed.extend(state.take_tab(node, j));
    }
    out.closed[from..].reverse();
    state.collapse_empty();
}

fn apply_action<T: DockTab>(state: &mut DockState<T>, action: Action, out: &mut DockResponse<T>) {
    match action {
        Action::Close(node, i) => close_tabs(state, node, |j| j == i, out),
        Action::CloseOthers(node, i) => close_tabs(state, node, |j| j != i, out),
        Action::CloseRight(node, i) => close_tabs(state, node, |j| j > i, out),
        Action::CloseAll(node) => close_tabs(state, node, |_| true, out),
        Action::Split(node, i, side) => {
            state.split_tab(node, i, side);
        }
        Action::Float(node, i, rect) => {
            state.float_tab(node, i, rect);
        }
        Action::ToggleMaximize(node) => state.toggle_maximized(node),
        Action::CloseWindow(id) => {
            let mut groups = Vec::new();
            if let Some(f) = state.floating.iter().find(|f| f.id == id) {
                f.root.for_each_leaf(&mut |l| groups.push(l.id));
            }
            for g in groups {
                close_tabs(state, g, |_| true, out);
            }
        }
    }
}

/// Width of the gap the dragged tab (or the floating container's first tab) opens in a
/// tab bar it's dragged over.
fn drag_width<T: DockTab>(ui: &mut Ui, state: &DockState<T>, source: DragSource) -> f32 {
    let size = ui.style().font_size;
    let tab = match source {
        DragSource::Tab { node, index } => state.tabs_node(node).and_then(|t| t.tabs.get(index)),
        DragSource::Container(c) => state.floating.iter().find(|f| f.id == c).and_then(|f| {
            let l = f.root.first_leaf();
            l.tabs.get(l.active)
        }),
    };
    tab.map_or(120.0, |t| tab_width(ui, t, size, (size + 1.0).round()))
}

impl<'a> Ui<'a> {
    /// Draws `state` in `rect`: tab bars, content (via `content(ui, tab)`), draggable
    /// splitters, floating dock windows, and drag-and-drop of tabs and windows.
    ///
    /// - Drag a tab along its bar (or into another bar) to put it there: the tabs part to
    ///   show where it goes; drop it on a pane's indicators to split, elsewhere to float it.
    ///   Escape cancels the drag.
    /// - A crowded bar scrolls (wheel, or a tab dragged to either end) and lists every tab
    ///   in a menu behind its ⌄ button.
    /// - Close a tab with its ×, a middle click or its right-click menu (which also splits,
    ///   floats and maximizes); double-click a tab to maximize its group (and back).
    /// - The group last pressed has the focus: Ctrl+PageDown / Ctrl+PageUp go through its
    ///   tabs, with Shift they move the active tab.
    pub fn dock_area<T: DockTab>(
        &mut self,
        state: &mut DockState<T>,
        rect: Rect,
        mut content: impl FnMut(&mut Ui, &mut T),
    ) -> DockResponse<T> {
        let area = Id::new(("dock_area", state.uid));
        self.ctx.dock_areas.push(area);
        state.validate();
        let st = self.style().clone();
        let drag = self.ctx.dock_drag.filter(|d| d.area == area);
        let collect = drag.is_some();
        if collect {
            self.ctx.dock_spots.clear();
            self.ctx.dock_spots.push(Spot { container: Container::Main, node: None, rect, bar: Rect::ZERO, insert: 0, slot: Rect::ZERO });
        }
        let drag_w = drag.map_or(0.0, |d| drag_width(self, state, d.source));
        self.dock_keys(area, state);

        // The maximized group grows from its place to the whole area, and shrinks back
        // once restored; meanwhile it's drawn over the others.
        if state.maximized.is_some() {
            state.lifted = state.maximized;
        }
        let mut lifted = None;
        if let Some(l) = state.lifted {
            match leaf_rect(&state.root, rect, l) {
                Some(slot) => {
                    let target = if state.maximized == Some(l) { rect } else { slot };
                    let motion = self.motion(Motion::SMOOTH);
                    let r = self.ctx.anim.animate_from(area.with(("zoom", l)).value(), slot, target, motion);
                    let settled = (r.min - target.min).length() < 0.5 && (r.max - target.max).length() < 0.5;
                    if settled && state.maximized.is_none() {
                        state.lifted = None;
                    } else {
                        lifted = Some((l, r, settled));
                    }
                }
                None => state.lifted = None,
            }
        }

        let mut dc = DockCtx {
            area,
            content: &mut content,
            collect,
            container: Container::Main,
            always_bar: true,
            single_group: !matches!(state.root, DockNode::Split { .. }),
            fill_body: true,
            focused: state.focused_node(),
            drag,
            drag_w,
            can_maximize: matches!(state.root, DockNode::Split { .. }),
            maximized: state.maximized,
            lifted: lifted.map(|(l, _, _)| l),
            focus_to: None,
            menu_seen: false,
            action: None,
        };
        match lifted {
            // Maximized and grown: the others aren't drawn.
            Some((l, r, true)) if state.maximized == Some(l) => {
                dc.lifted = None;
                if let Some(DockNode::Tabs(t)) = find_leaf_mut(&mut state.root, l) {
                    show_tabs(self, &mut dc, t, r);
                }
            }
            Some((l, r, _)) => {
                show_node(self, &mut dc, &mut state.root, rect);
                dc.lifted = None;
                if let Some(DockNode::Tabs(t)) = find_leaf_mut(&mut state.root, l) {
                    // Over the others, inside the area.
                    let saved = self.clip;
                    self.clip = rect.intersect(&saved);
                    let clip = self.clip;
                    let p = self.painter();
                    p.push_clip(clip);
                    p.shadow(r, 0.0, st.shadow, 24.0, 0.0, vec2(0.0, 6.0));
                    show_tabs(self, &mut dc, t, r);
                    self.painter().pop_clip();
                    self.clip = saved;
                }
            }
            None => show_node(self, &mut dc, &mut state.root, rect),
        }

        let motion = st.motion;
        for fw in state.floating.iter_mut() {
            let FloatingDock { id: fid, root, rect: wrect } = fw;
            let fid = *fid;
            let wid = area.with(("float", fid));
            // Title of the window: the first group's active tab. Copied into a reused
            // buffer because the tree is borrowed mutably while the frame is drawn.
            let mut title = std::mem::take(&mut self.ctx.dock_title);
            title.clear();
            let first = root.first_leaf();
            let icon = first.tabs.get(first.active).and_then(|t| {
                title.push_str(t.title());
                t.icon()
            });
            let mut closable = true;
            root.for_each_leaf(&mut |l| closable &= l.tabs.iter().all(|t| t.closable()));
            let appear = self.presence_id(wid.with("presence"), true, motion).unwrap_or(1.0);
            let opts = WindowFrame {
                title: &title,
                icon,
                closable,
                resizable: true,
                collapsible: true,
                blur: true,
                min_size: FLOAT_MIN,
                padding: 0.0,
                appear,
                interactive: true,
            };
            dc.container = Container::Floating(fid);
            dc.always_bar = matches!(root, DockNode::Split { .. });
            dc.single_group = !dc.always_bar;
            dc.fill_body = false;
            let out = window_frame(self, wid, wrect, &opts, |wui| {
                let r = wui.max_rect();
                if dc.collect {
                    wui.ctx.dock_spots.push(Spot { container: dc.container, node: None, rect: r, bar: Rect::ZERO, insert: 0, slot: Rect::ZERO });
                }
                show_node(wui, &mut dc, root, r);
            });
            self.ctx.dock_title = title;
            // Folded up to its title bar (its content isn't drawn, so it collected nothing):
            // a tab dropped on the title joins the window's first group.
            if dc.collect && out.inner.is_none() {
                let (bar, first) = (out.title.rect, root.first_leaf());
                let spots = &mut self.ctx.dock_spots;
                spots.push(Spot { container: dc.container, node: None, rect: bar, bar: Rect::ZERO, insert: 0, slot: Rect::ZERO });
                spots.push(Spot { container: dc.container, node: Some(first.id), rect: bar, bar, insert: first.tabs.len(), slot: bar });
            }
            if out.title.drag_started {
                self.ctx.dock_drag = Some(DockDrag { area, source: DragSource::Container(fid), preview: None, target: None });
            }
            if out.close_clicked {
                dc.action = Some(Action::CloseWindow(fid));
            }
        }

        if let Some(f) = dc.focus_to {
            state.focused = Some(f);
            self.ctx.dock_focus = Some(area);
        } else if self.ctx.input.pressed[0].is_some() && self.ctx.dock_focus.is_none_or(|a| a == area) {
            // A press outside the dock (not on a splitter of it, nor on a menu): the keys go
            // elsewhere until a group is pressed again.
            let on_menu = self.ctx.pressed_layer.is_some_and(|l| matches!(l.order, Order::Foreground | Order::Tooltip));
            if !on_menu && !pressed_in(self, rect) {
                self.ctx.dock_focus = Some(Id::new("dock_focus_elsewhere"));
            }
        }
        // A menu of a group no longer drawn (maximized away, folded up) doesn't come back.
        let menu_here = matches!(self.ctx.dock_menu, Some(DockMenu::Tab { area: a, .. } | DockMenu::Overflow { area: a, .. }) if a == area);
        if menu_here && !dc.menu_seen {
            self.ctx.dock_menu = None;
        }
        let mut response = DockResponse::default();
        if let Some(action) = dc.action {
            apply_action(state, action, &mut response);
            self.request_repaint();
        }
        if collect {
            self.dock_drop(area, state);
        }
        response
    }

    /// Ctrl+PageDown / Ctrl+PageUp: the focused group's next / previous tab; with Shift,
    /// the active tab moves instead. Taken out of the input before the content is drawn
    /// (an editor in a tab doesn't page as well). Only the dock area last pressed takes
    /// them (any area while none has been, or the one pressed is gone); none does after a
    /// press outside every dock.
    fn dock_keys<T: DockTab>(&mut self, area: Id, state: &mut DockState<T>) {
        let m = self.modifiers();
        let focus = self.ctx.dock_focus.filter(|a| *a == Id::new("dock_focus_elsewhere") || self.ctx.prev_dock_areas.contains(a));
        if !m.ctrl || focus.is_some_and(|a| a != area) {
            return;
        }
        let paging = |e: &Event| matches!(e, Event::Key { key: Key::PageUp | Key::PageDown, .. });
        if !self.ctx.input.events.iter().any(paging) {
            return;
        }
        let node = state.focused_node();
        for e in self.take_events(paging) {
            let Event::Key { key, pressed: true } = e else { continue };
            let delta: isize = if key == Key::PageDown { 1 } else { -1 };
            if m.shift {
                if let Some(t) = state.tabs_node(node).filter(|t| !t.tabs.is_empty()) {
                    let at = (t.active as isize + delta).clamp(0, t.tabs.len() as isize - 1) as usize;
                    state.move_tab(node, t.active, node, at);
                }
            } else {
                state.select_relative(node, delta);
            }
        }
        self.request_repaint();
    }

    /// Drop indicators, the springy preview and the drop itself while a tab or floating
    /// container of `area` is dragged.
    fn dock_drop<T: DockTab>(&mut self, area: Id, state: &mut DockState<T>) {
        let Some(drag) = self.ctx.dock_drag.filter(|d| d.area == area) else { return };
        // Escape: nothing moves (and nothing else sees that Escape).
        if self.input().key_pressed(Key::Escape) {
            self.take_events(|e| matches!(e, Event::Key { key: Key::Escape, pressed: true }));
            self.ctx.dock_drag = None;
            self.request_repaint();
            return;
        }
        let Some(pointer) = self.pointer_pos() else { return };
        let st = self.style().clone();
        let spots = std::mem::take(&mut self.ctx.dock_spots);
        let dragged = match drag.source {
            DragSource::Container(c) => Some(Container::Floating(c)),
            DragSource::Tab { .. } => None,
        };

        // Topmost container under the pointer (floating windows by z-order), skipping the
        // one being dragged; then the pane under the pointer inside it.
        let z_of = |c: Container| match c {
            Container::Main => 0,
            Container::Floating(id) => {
                let wid = area.with(("float", id));
                1 + self.ctx.window_order.iter().position(|w| *w == wid).unwrap_or(0)
            }
        };
        let mut hovered: Option<(Container, Rect, usize)> = None;
        for s in spots.iter().filter(|s| s.node.is_none() && Some(s.container) != dragged && s.rect.contains(pointer)) {
            let z = z_of(s.container);
            if hovered.is_none_or(|h| z >= h.2) {
                hovered = Some((s.container, s.rect, z));
            }
        }
        let pane = hovered.and_then(|(c, _, _)| spots.iter().find(|s| s.container == c && s.node.is_some() && s.rect.contains(pointer)));

        let mut indicators = Indicators::new();
        if let Some(Spot { node: Some(node), rect, .. }) = pane {
            indicators.pane_cross(*node, *rect);
        }
        if let Some((c @ Container::Floating(id), r, _)) = hovered {
            // Edge indicators split a window with splits; a folded one is just its title bar.
            let folded = self.ctx.collapsed_windows.contains(&area.with(("float", id)));
            if !folded && state.floating.iter().any(|f| f.id == id && matches!(f.root, DockNode::Split { .. })) {
                indicators.outer(c, r, 0.35, st.tab_bar_height);
            }
        }
        if let Some(main) = spots.iter().find(|s| s.container == Container::Main && s.node.is_none()) {
            indicators.outer(Container::Main, main.rect, 0.25, st.tab_bar_height);
        }

        let mut target = DropTarget::Float;
        let mut highlight = None;
        if let Some(i) = indicators.iter().find(|i| i.rect.contains(pointer)) {
            target = i.target;
            highlight = Some(i.preview);
        } else if let Some(Spot { node: Some(node), bar, insert, slot, .. }) = pane {
            // Over a tab bar: into it, where the tabs part.
            if bar.contains(pointer) {
                target = DropTarget::Insert(*node, *insert);
                highlight = Some(*slot);
            }
        }

        let layer = LayerId { order: Order::Foreground, id: area.with("dock_overlay") };
        let preview_id = area.with("dock_preview");
        let fade = self.presence_id(preview_id.with("fade"), highlight.is_some(), st.motion_fast);
        let preview = highlight.or(drag.preview);
        let mut o = self.layer_ui(layer, layer.id);
        if let (Some(target_rect), Some(fade)) = (preview, fade) {
            let r = o.animate_id(preview_id, target_rect, Motion::BOUNCY);
            o.painter().rect_bordered(r.expand(-3.0), st.rounding, st.accent.with_alpha(0.18 * fade), 1.5, st.accent.with_alpha(0.8 * fade));
        }
        for (k, i) in indicators.iter().enumerate() {
            let hot = o.anim_bool(area.with(("indicator_hot", k)), i.target == target);
            paint_indicator(o.painter(), i.rect, i.side, i.fraction, hot, &st);
        }
        if let DragSource::Tab { node, index } = drag.source {
            if let Some(tab) = state.tabs_node(node).and_then(|n| n.tabs.get(index)) {
                let tip = LayerId { order: Order::Tooltip, id: area.with("dock_drag_preview") };
                let mut t = o.layer_ui(tip, tip.id);
                let isz = (st.font_size + 1.0).round();
                let icon_w = if tab.icon().is_some() { isz + 6.0 } else { 0.0 };
                let w = t.text_width(tab.title(), FontId::UI, st.font_size) + icon_w + 24.0;
                let r = Rect::from_min_size(pointer + vec2(12.0, 8.0), vec2(w.min(260.0), 26.0));
                let lift = t.animate_from(("lift", node, index), 0.9f32, 1.0, Motion::BOUNCY);
                // Faded while it's over an indicator, so it doesn't hide the ones beside it.
                let over = t.anim_bool(area.with("drag_chip_over"), matches!(target, DropTarget::Node(..) | DropTarget::Outer(..)));
                let p = t.painter();
                p.push_opacity(1.0 - 0.6 * over);
                p.push_transform(Transform::scale_around(r.min, lift));
                p.shadow(r, st.rounding, st.shadow, 14.0, 0.0, vec2(0.0, 4.0));
                p.rect_bordered(r, st.rounding, st.raised, 1.0, st.accent.with_alpha(0.7));
                let mut x = r.min.x + 12.0;
                if let Some(icon) = tab.icon() {
                    t.paint_icon(vec2(x + isz * 0.5, r.center().y), isz, icon, st.accent_text);
                    x += icon_w;
                }
                let label = Rect::from_min_max(vec2(x, r.min.y), vec2(r.max.x - 10.0, r.max.y));
                t.paint_text_truncated(label, Align::Left, tab.title(), FontId::UI, st.font_size, st.text);
                t.painter().pop_transform();
                t.painter().pop_opacity();
            }
        }
        self.set_cursor(CursorIcon::Grabbing);
        if let Some(d) = self.ctx.dock_drag.as_mut() {
            d.preview = preview;
            d.target = Some(target);
        }
        self.ctx.dock_spots = spots;

        if self.input().button_released(PointerButton::Primary).is_some() {
            state.apply_drop(drag.source, target, pointer);
            self.ctx.dock_drag = None;
            self.request_repaint();
        }
    }
}
