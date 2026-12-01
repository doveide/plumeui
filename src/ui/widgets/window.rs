//! Floating windows: draggable title bar, resizable edges and corners,
//! z-order (raised on press), close button, shadow and frosted-glass backdrop.
//! Windows pop in (scale + fade) when shown, fade out when closed, snap to the
//! screen edges and to other windows while dragged, and stay on screen. Double-clicking
//! the title bar folds a window up to its title (and back).

use crate::ui::layout::Dir;
use crate::ui::{Align, Id, LayerId, Order, Response, Sense, Ui};
use crate::anim::Motion;
use crate::assets::IconId;
use crate::geom::{vec2, Color, Rect, Vec2};
use crate::input::CursorIcon;
use crate::paint::{Corners, Transform};
use crate::text::FontId;

/// Floating window builder.
///
/// ```ignore
/// Window::new("Inspector").open(&mut self.show_inspector).default_rect(Rect::from_xywh(80.0, 80.0, 320.0, 400.0))
///     .show(ui, |ui| { ui.label("hello"); });
/// ```
/// Position and size are remembered in the [`Context`](crate::ui::Context) under the window id
/// (derived from the title unless set with [`Window::id`]).
pub struct Window<'o> {
    title: &'o str,
    id: Option<Id>,
    icon: Option<IconId>,
    open: Option<&'o mut bool>,
    default_rect: Option<Rect>,
    min_size: Vec2,
    resizable: bool,
    blur: bool,
    collapsible: bool,
    motion: Option<Motion>,
}

impl<'o> Window<'o> {
    /// A window titled `title` (which also identifies it; see [`Window::id`]), resizable, frosted, collapsible.
    pub fn new(title: &'o str) -> Window<'o> {
        Window {
            title,
            id: None,
            icon: None,
            open: None,
            default_rect: None,
            min_size: vec2(160.0, 100.0),
            resizable: true,
            blur: true,
            collapsible: true,
            motion: None,
        }
    }
    /// Identifies the window by `source` instead of its title (two windows with one title).
    pub fn id(mut self, source: impl std::hash::Hash) -> Self {
        self.id = Some(Id::new(("window", source)));
        self
    }
    /// Icon shown before the title.
    pub fn icon(mut self, icon: IconId) -> Self {
        self.icon = Some(icon);
        self
    }
    /// Shows a close button that sets `*open = false`; nothing is shown while false
    /// (after a short fade-out).
    pub fn open(mut self, open: &'o mut bool) -> Self {
        self.open = Some(open);
        self
    }
    /// Double-clicking the title bar folds the window up to it, and back (on by default).
    /// While folded the content isn't built.
    pub fn collapsible(mut self, collapsible: bool) -> Self {
        self.collapsible = collapsible;
        self
    }
    /// Rect used the first time the window is shown.
    pub fn default_rect(mut self, rect: Rect) -> Self {
        self.default_rect = Some(rect);
        self
    }
    /// Smallest size a resize leaves it (default 160 × 100).
    pub fn min_size(mut self, size: Vec2) -> Self {
        self.min_size = size;
        self
    }
    /// Edges and corners drag to resize (on by default).
    pub fn resizable(mut self, resizable: bool) -> Self {
        self.resizable = resizable;
        self
    }
    /// Frosted-glass background (blur what is beneath). On by default.
    pub fn blur(mut self, blur: bool) -> Self {
        self.blur = blur;
        self
    }
    /// Motion of the pop-in / fade-out (default: [`Style::motion`](crate::ui::Style::motion)).
    pub fn motion(mut self, motion: Motion) -> Self {
        self.motion = Some(motion);
        self
    }

    /// The id this window's state is stored under.
    pub fn window_id(&self) -> Id {
        self.id.unwrap_or_else(|| Id::new(("window", self.title)))
    }

    /// Shows the window (while open) and returns `add`'s result (`None` while closed or
    /// folded up).
    pub fn show<R>(self, ui: &mut Ui, add: impl FnOnce(&mut Ui) -> R) -> Option<R> {
        let id = self.window_id();
        let is_open = self.open.as_ref().is_none_or(|o| **o);
        let motion = self.motion.unwrap_or(ui.style().motion);
        let appear = ui.presence_id(id.with("presence"), is_open, motion)?;
        let cascade = 60.0 + 28.0 * (ui.ctx.windows.len() % 8) as f32;
        let default = self.default_rect.unwrap_or(Rect::from_xywh(cascade, cascade, 320.0, 240.0));
        let mut rect = *ui.ctx.windows.entry(id).or_insert(default);
        let opts = WindowFrame {
            title: self.title,
            icon: self.icon,
            closable: self.open.is_some(),
            resizable: self.resizable,
            collapsible: self.collapsible,
            blur: self.blur,
            min_size: self.min_size,
            padding: ui.style().padding,
            appear,
            interactive: is_open,
        };
        let out = window_frame(ui, id, &mut rect, &opts, add);
        ui.ctx.windows.insert(id, rect);
        if out.close_clicked {
            if let Some(open) = self.open {
                *open = false;
            }
        }
        if is_open {
            out.inner
        } else {
            None
        }
    }
}

impl<'a> Ui<'a> {
    /// Shorthand for `Window::new(title).open(open).show(ui, add)`.
    pub fn window<R>(&mut self, title: &str, open: &mut bool, add: impl FnOnce(&mut Ui) -> R) -> Option<R> {
        Window::new(title).open(open).show(self, add)
    }
}

/// Options of the shared window chrome (used by [`Window`] and floating dock windows).
pub(super) struct WindowFrame<'t> {
    pub title: &'t str,
    pub icon: Option<IconId>,
    pub closable: bool,
    pub resizable: bool,
    /// A double click on the title bar folds the window up to it (and back).
    pub collapsible: bool,
    pub blur: bool,
    pub min_size: Vec2,
    /// Inner padding around the content.
    pub padding: f32,
    /// Pop-in progress 0..=1 (scale and opacity); 1 = fully shown.
    pub appear: f32,
    /// False while the window animates out: painted only, no input.
    pub interactive: bool,
}

pub(super) struct WindowOutput<R> {
    /// What the content returned; `None` while the window is folded up (not built).
    pub inner: Option<R>,
    pub title: Response,
    pub close_clicked: bool,
}

/// Which sides of the rect a resize handle moves.
#[derive(Clone, Copy)]
struct Edges {
    left: bool,
    right: bool,
    top: bool,
    bottom: bool,
}

const HANDLES: [Edges; 8] = [
    Edges { left: true, right: false, top: false, bottom: false },
    Edges { left: false, right: true, top: false, bottom: false },
    Edges { left: false, right: false, top: true, bottom: false },
    Edges { left: false, right: false, top: false, bottom: true },
    Edges { left: true, right: false, top: true, bottom: false },
    Edges { left: false, right: true, top: true, bottom: false },
    Edges { left: true, right: false, top: false, bottom: true },
    Edges { left: false, right: true, top: false, bottom: true },
];

/// Grab zone of a resize handle: a band straddling the edge, or a corner square.
fn handle_rect(r: Rect, e: Edges) -> Rect {
    const T: f32 = 4.0; // half thickness of edge bands
    const C: f32 = 10.0; // corner square size (inside part)
    let x = if e.left {
        (r.min.x - T, r.min.x + if e.top || e.bottom { C } else { T })
    } else if e.right {
        (r.max.x - if e.top || e.bottom { C } else { T }, r.max.x + T)
    } else {
        (r.min.x + C, r.max.x - C)
    };
    let y = if e.top {
        (r.min.y - T, r.min.y + if e.left || e.right { C } else { T })
    } else if e.bottom {
        (r.max.y - if e.left || e.right { C } else { T }, r.max.y + T)
    } else {
        (r.min.y + C, r.max.y - C)
    };
    Rect::from_min_max(vec2(x.0, y.0), vec2(x.1, y.1))
}

fn handle_cursor(e: Edges) -> CursorIcon {
    match (e.left || e.right, e.top || e.bottom) {
        (true, false) => CursorIcon::ResizeHorizontal,
        (false, true) => CursorIcon::ResizeVertical,
        _ if (e.left && e.top) || (e.right && e.bottom) => CursorIcon::ResizeNwSe,
        _ => CursorIcon::ResizeNeSw,
    }
}

/// Distance within which dragged window edges snap.
pub(super) const SNAP_DISTANCE: f32 = 8.0;

/// Snapping targets for one axis: the screen edges and the edges of other windows
/// that overlap `rect` (with some slack) on the other axis.
struct SnapLines<'s> {
    screen: Rect,
    others: &'s [(Id, Rect)],
    me: Id,
}

impl SnapLines<'_> {
    /// Smallest offset that puts one of `edges` on a vertical (`x == true`) or horizontal
    /// line within [`SNAP_DISTANCE`], or 0.
    fn delta(&self, rect: Rect, x: bool, edges: &[f32]) -> f32 {
        let mut best: Option<f32> = None;
        let mut consider = |line: f32| {
            for &e in edges {
                let d = line - e;
                if d.abs() <= SNAP_DISTANCE && best.is_none_or(|b: f32| d.abs() < b.abs()) {
                    best = Some(d);
                }
            }
        };
        if x {
            consider(self.screen.min.x);
            consider(self.screen.max.x);
        } else {
            consider(self.screen.min.y);
            consider(self.screen.max.y);
        }
        for (id, o) in self.others {
            if *id == self.me {
                continue;
            }
            let near = if x {
                o.min.y - SNAP_DISTANCE <= rect.max.y && rect.min.y <= o.max.y + SNAP_DISTANCE
            } else {
                o.min.x - SNAP_DISTANCE <= rect.max.x && rect.min.x <= o.max.x + SNAP_DISTANCE
            };
            if near {
                if x {
                    consider(o.min.x);
                    consider(o.max.x);
                } else {
                    consider(o.min.y);
                    consider(o.max.y);
                }
            }
        }
        best.unwrap_or(0.0)
    }
}

/// Keeps `rect` inside `screen`: shrinks it to the screen size, then moves it in.
fn clamp_to_screen(rect: Rect, screen: Rect) -> Rect {
    if screen.is_empty() {
        return rect;
    }
    let size = vec2(rect.width().min(screen.width()), rect.height().min(screen.height()));
    let mut min = rect.min;
    min.x = min.x.min(screen.max.x - size.x).max(screen.min.x);
    min.y = min.y.min(screen.max.y - size.y).max(screen.min.y);
    Rect::from_min_size(min, size)
}

/// Draws a window in its own layer and runs `add` for the content.
/// `rect` is read and updated (move/resize).
pub(super) fn window_frame<R>(
    ui: &mut Ui,
    id: Id,
    rect: &mut Rect,
    opts: &WindowFrame,
    add: impl FnOnce(&mut Ui) -> R,
) -> WindowOutput<R> {
    let st = ui.style().clone();
    let layer_id = LayerId { order: Order::Window, id };
    ui.ctx.touch_window(id);
    let mut w = ui.layer_ui(layer_id, id);
    w.interactive = opts.interactive;
    let screen = w.screen_rect();
    let title_h = st.title_bar_height;
    let rounding = st.window_rounding;
    // Snapping targets: windows as they were last frame (taken out to avoid a borrow;
    // put back below, so no allocation).
    let others = std::mem::take(&mut w.ctx.prev_window_rects);

    // Responses first (against the current rect), so moves/resizes apply this frame.
    let body_id = id.with("body");
    let title_id = id.with("title");
    let close_id = id.with("close");
    let title_rect = Rect::from_min_size(rect.min, vec2(rect.width(), title_h));
    let close_rect = |r: Rect| Rect::from_center_size(vec2(r.max.x - title_h * 0.5, r.min.y + title_h * 0.5), vec2(22.0, 22.0));
    let title = w.response(title_id, title_rect, Sense::CLICK_AND_DRAG);
    let close = if opts.closable { w.response(close_id, close_rect(*rect), Sense::CLICK) } else { Response::default() };

    // A double click on the title bar folds the body up under it, and back.
    if opts.collapsible && title.double_clicked && !w.ctx.collapsed_windows.remove(&id) {
        w.ctx.collapsed_windows.insert(id);
    }
    let collapsed = opts.collapsible && w.ctx.collapsed_windows.contains(&id);
    let unfold = w.animate_id(id.with("unfold"), if collapsed { 0.0 } else { 1.0 }, st.motion).clamp(0.0, 1.0);
    let folded = |r: Rect| Rect::from_min_size(r.min, vec2(r.width(), title_h + (r.height() - title_h).max(0.0) * unfold));
    let snap = SnapLines { screen, others: &others, me: id };

    if opts.resizable && !collapsed && unfold >= 1.0 {
        let pointer = w.pointer_pos();
        for (k, e) in HANDLES.iter().enumerate() {
            let hid = id.with(("resize", k));
            let r = w.response(hid, handle_rect(*rect, *e), Sense::DRAG);
            if r.hovered || r.dragged {
                w.set_cursor(handle_cursor(*e));
            }
            let Some(p) = pointer else { continue };
            if r.drag_started {
                // Remember where on the edge the pointer grabbed it.
                let edge = vec2(if e.right { rect.max.x } else { rect.min.x }, if e.bottom { rect.max.y } else { rect.min.y });
                w.ctx.drag_anchor = (p - r.drag_delta) - edge;
            }
            if r.dragged {
                let mut target = p - w.ctx.drag_anchor;
                target.x += snap.delta(*rect, true, &[target.x]);
                target.y += snap.delta(*rect, false, &[target.y]);
                let target = vec2(target.x.clamp(screen.min.x, screen.max.x), target.y.clamp(screen.min.y, screen.max.y));
                if e.left {
                    rect.min.x = target.x.min(rect.max.x - opts.min_size.x);
                }
                if e.right {
                    rect.max.x = target.x.max(rect.min.x + opts.min_size.x);
                }
                if e.top {
                    rect.min.y = target.y.min(rect.max.y - opts.min_size.y);
                }
                if e.bottom {
                    rect.max.y = target.y.max(rect.min.y + opts.min_size.y);
                }
            }
        }
    }
    if title.dragged {
        if title.drag_started {
            w.ctx.drag_anchor = w.ctx.press_origin - rect.min;
        }
        if let Some(p) = w.pointer_pos() {
            // Follow the pointer from where the title was grabbed, then snap (what shows of
            // the window: a folded one snaps by its title bar).
            let moved = Rect::from_min_size(p - w.ctx.drag_anchor, rect.size());
            let shows = folded(moved);
            let dx = snap.delta(shows, true, &[shows.min.x, shows.max.x]);
            let dy = snap.delta(shows, false, &[shows.min.y, shows.max.y]);
            *rect = moved.translate(vec2(dx, dy));
        }
        w.set_cursor(CursorIcon::Grabbing);
    }
    // What shows stays on screen (a folded window keeps its size for when it unfolds).
    let shows = folded(*rect);
    let fit = clamp_to_screen(shows, screen);
    *rect = if unfold >= 1.0 { fit } else { rect.translate(fit.min - shows.min) };
    let full = *rect;
    let rect = folded(full);
    w.ctx.prev_window_rects = others;
    w.ctx.window_rects.push((id, rect));

    // Pop-in / fade-out: scale around the center and fade the whole window.
    let appear = opts.appear.clamp(0.0, 1.0);
    let animating = appear < 1.0;
    if animating {
        let p = w.painter();
        p.push_opacity(appear);
        p.push_transform(Transform::scale_around(rect.center(), 0.96 + 0.04 * appear));
    }

    // Hit regions, bottom to top: body, title bar, close button, (content), resize handles.
    let title_rect = Rect::from_min_size(rect.min, vec2(rect.width(), title_h));
    w.register(body_id, rect, Sense::HOVER);
    w.register(title_id, title_rect, Sense::CLICK_AND_DRAG);
    if opts.closable {
        w.register(close_id, close_rect(rect), Sense::CLICK);
    }

    // Chrome. Folding up, the window's rounded bottom corners reach into the title bar.
    let body_h = rect.height() - title_h;
    let p = w.painter();
    p.shadow(rect, rounding, Color::rgba(0.0, 0.0, 0.0, 0.45), 28.0, 0.0, vec2(0.0, 10.0));
    if opts.blur && st.window_blur > 0.0 {
        p.backdrop_blur(rect, rounding, st.window_blur, st.window_tint);
    } else {
        p.rect(rect, rounding, st.panel);
    }
    let bottom = (rounding - body_h).clamp(0.0, rounding);
    p.rect(title_rect, Corners([rounding, rounding, bottom, bottom]), st.raised.with_alpha(0.55));
    if body_h > 0.5 {
        p.rect(Rect::from_xywh(rect.min.x, title_rect.max.y - 1.0, rect.width(), 1.0), 0.0, st.border.with_alpha(st.border.a * unfold));
    }
    let text_right = if opts.closable { title_h + 4.0 } else { 12.0 };
    let mut text_left = 12.0;
    if let Some(icon) = opts.icon {
        let isz = (st.font_size + 2.0).round();
        w.paint_icon(vec2(title_rect.min.x + 12.0 + isz * 0.5, title_rect.center().y), isz, icon, st.text_muted);
        text_left += isz + 7.0;
    }
    let title_text_rect = Rect::from_min_max(title_rect.min + vec2(text_left, 0.0), title_rect.max - vec2(text_right, 0.0));
    w.paint_text_truncated(title_text_rect, Align::Left, opts.title, FontId::UI_SEMIBOLD, st.font_size, st.text);
    if opts.closable {
        let cr = close_rect(rect);
        let hover = w.anim_bool(close_id.with("hover"), close.hovered);
        if hover > 0.0 {
            w.painter().rect(cr, st.rounding, st.raised_hover.with_alpha(hover));
        }
        let c = cr.center();
        let color = st.text_muted.lerp(st.text, hover);
        w.painter().line(c + vec2(-4.0, -4.0), c + vec2(4.0, 4.0), 1.5, color);
        w.painter().line(c + vec2(4.0, -4.0), c + vec2(-4.0, 4.0), 1.5, color);
    }

    // Content, clipped to the body (laid out at the unfolded size, so folding doesn't
    // reflow it); not built at all while folded up.
    let inner = (body_h > 0.5).then(|| {
        let body = Rect::from_min_max(vec2(rect.min.x, title_rect.max.y), rect.max);
        let full_body = Rect::from_min_max(vec2(full.min.x, title_rect.max.y), full.max);
        let content = Rect::from_min_max(full_body.min + vec2(opts.padding, opts.padding), full_body.max - vec2(opts.padding, opts.padding));
        let clip = body.intersect(&w.clip);
        w.painter().push_clip(clip);
        let inner = {
            let mut c = w.sub(id, content, Dir::Vertical);
            c.clip = clip;
            add(&mut c)
        };
        w.painter().pop_clip();
        inner
    });

    w.painter().rect_bordered(rect, rounding, Color::TRANSPARENT, 1.0, st.border_strong);
    if opts.resizable && !collapsed && unfold >= 1.0 {
        for (k, e) in HANDLES.iter().enumerate() {
            w.register(id.with(("resize", k)), handle_rect(rect, *e), Sense::DRAG);
        }
    }
    if animating {
        let p = w.painter();
        p.pop_transform();
        p.pop_opacity();
    }
    WindowOutput { inner, title, close_clicked: close.clicked }
}

impl crate::ui::Context {
    /// Moves and sizes the floating window `id` ([`Window::window_id`]), e.g. to restore
    /// where it was last launch.
    pub fn set_window_rect(&mut self, id: Id, rect: Rect) {
        self.windows.insert(id, rect);
    }
    /// Every floating window's rect (to save them; see [`set_window_rect`](Self::set_window_rect)).
    pub fn window_rects(&self) -> impl Iterator<Item = (Id, Rect)> + '_ {
        self.windows.iter().map(|(id, r)| (*id, *r))
    }
    /// Brings the floating window `id` in front of the others.
    pub fn raise_window(&mut self, id: Id) {
        self.window_order.retain(|w| *w != id);
        self.window_order.push(id);
    }
    /// The window `id` is folded up to its title bar.
    pub fn window_collapsed(&self, id: Id) -> bool {
        self.collapsed_windows.contains(&id)
    }
    /// Folds the window `id` up to its title bar, or unfolds it (animated).
    pub fn set_window_collapsed(&mut self, id: Id, collapsed: bool) {
        if collapsed {
            self.collapsed_windows.insert(id);
        } else {
            self.collapsed_windows.remove(&id);
        }
    }
}
