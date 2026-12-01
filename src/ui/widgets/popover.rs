//! Floating panels: [`Popover`] (anchored to a widget, the glass of menus and pickers)
//! and [`Dialog`] (a centered modal card over a dimmed window).

use crate::ui::id::IdMap;

use super::Side;
use crate::anim::{Easing, Motion};
use crate::geom::{vec2, Color, Rect, Vec2};
use crate::input::{Event, Key, PointerButton};
use crate::paint::Transform;
use crate::text::FontId;
use crate::ui::layout::Dir;
use crate::ui::{Align, Id, LayerId, Order, Sense, Style, Ui};

/// Popovers rise in from slightly smaller, anchored at the corner nearest their anchor.
const POPOVER_MOTION: Motion = Motion::Tween { duration: 0.14, easing: Easing::OutCubic, delay: 0.0 };
const POPOVER_RADIUS: f32 = 12.0;
const POPOVER_BLUR: f32 = 24.0;
/// Popovers keep this far from the screen edges.
const SCREEN_MARGIN: f32 = 8.0;
const MIN_WIDTH: f32 = 200.0;

const DIALOG_RADIUS: f32 = 16.0;
const DIALOG_MARGIN: f32 = 48.0;
const DIALOG_HEADER: f32 = 48.0;
const DIALOG_FOOTER: f32 = 52.0;
/// How dark the window behind a dialog gets.
const DIALOG_DIM: f32 = 0.45;

/// The opaque surface of menus and dialogs: the style's window tint without its
/// translucency (plume blends in linear light, so translucent grays read too bright).
pub(super) fn menu_surface(st: &Style) -> Color {
    st.window_tint.with_alpha(1.0)
}

/// A hairline on a menu or dialog surface: white at `alpha`, precomposited.
pub(super) fn menu_hairline(st: &Style, alpha: f32) -> Color {
    menu_surface(st).lerp(Color::WHITE, alpha)
}

/// Where a [`Popover`] sits along the side of its anchor.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum PopoverAlign {
    /// Lines up with the anchor's left (or top) edge.
    #[default]
    Start,
    /// Centered on the anchor.
    Center,
    /// Lines up with the anchor's right (or bottom) edge.
    End,
}

/// What a popover remembers between frames.
#[derive(Clone, Copy, Debug, Default)]
pub(super) struct PopoverState {
    /// Height of the content last frame (the panel hugs it).
    pub(super) content_height: f32,
    /// `content_height` was measured at least once.
    pub(super) measured: bool,
    /// The panel was laid out at a measured height (later changes animate).
    pub(super) sized: bool,
    /// Highlighted menu item (index among the enabled items).
    pub(super) highlight: Option<usize>,
    /// Enabled menu items last frame (↑/↓ wrap around them).
    pub(super) items: usize,
    /// Panel rect last shown.
    pub(super) rect: Rect,
    /// The popover whose content opened this one (submenus).
    pub(super) parent: Option<Id>,
    /// Frame it was last shown on.
    pub(super) shown: u64,
    pub(super) open: bool,
}

/// Keyboard navigation of the popover whose content is being built.
#[derive(Clone, Copy, Debug)]
pub(super) struct MenuNav {
    pub(super) popover: Id,
    /// Index the next enabled menu item gets.
    pub(super) next: usize,
    /// Highlight after this frame's arrow keys.
    pub(super) highlight: Option<usize>,
    /// Enter was pressed: the highlighted item activates.
    pub(super) activate: bool,
    /// The pointer moved this frame: the highlight follows it.
    pub(super) moved: bool,
    /// Item under the pointer this frame.
    pub(super) hovered: Option<usize>,
    /// [`Ui::close_popover`] was called.
    pub(super) close: bool,
}

/// Memory of popovers and menus across frames (kept by the context).
#[derive(Debug, Default)]
pub(in crate::ui) struct MenuMemory {
    pub(super) popovers: IdMap<PopoverState>,
    /// Open state of menu groups.
    pub(super) groups: IdMap<bool>,
    /// Navigation of the innermost popover being built.
    pub(super) nav: Option<MenuNav>,
    /// Extra left padding of menu rows inside menu groups.
    pub(super) indent: f32,
    /// The last menu widget was a row (the next section gets a divider).
    pub(super) after_item: bool,
}

impl MenuMemory {
    /// `id` was opened from within `ancestor` (directly or through submenus).
    fn descends(&self, mut id: Id, ancestor: Id) -> bool {
        for _ in 0..16 {
            match self.popovers.get(&id).and_then(|s| s.parent) {
                Some(p) if p == ancestor => return true,
                Some(p) => id = p,
                None => return false,
            }
        }
        false
    }

    fn live(s: &PopoverState, frame: u64) -> bool {
        s.open && s.shown + 1 >= frame
    }

    /// A popover opened from `ancestor` is open (it takes Escape and the arrow keys).
    fn has_open_child(&self, ancestor: Id, frame: u64) -> bool {
        self.popovers.iter().any(|(&id, s)| Self::live(s, frame) && self.descends(id, ancestor))
    }

    /// `p` lies on a popover opened from `ancestor`.
    fn child_contains(&self, ancestor: Id, p: Vec2, frame: u64) -> bool {
        self.popovers
            .iter()
            .any(|(&id, s)| Self::live(s, frame) && s.rect.contains(p) && self.descends(id, ancestor))
    }

    /// Any popover is open (a dialog leaves Escape to it).
    fn any_open(&self, frame: u64) -> bool {
        self.popovers.values().any(|s| Self::live(s, frame))
    }
}

/// A floating panel anchored to a rect (usually the widget that opened it), in the
/// glass look of menus: drop shadow, blurred backdrop tinted with
/// [`Style::window_tint`], 1px border. Its height hugs the content; it flips to the
/// other side or shifts to stay on screen. Fades and scales in about the corner nearest
/// the anchor.
///
/// With [`Popover::open`], Escape or a mouse press outside the panel and the anchor
/// closes it (the anchor handles its own clicks, e.g. toggling). Clicks inside never
/// reach widgets underneath. Content is laid out top to bottom at full width, without
/// gaps between widgets (see [`Popover::spacing`]); ↑/↓ and Enter drive the
/// [`Ui::menu_item`]s in it.
///
/// ```no_run
/// # use plumeui::ui::{Popover, MenuItem, Side, Ui};
/// # fn f(ui: &mut Ui, open: &mut bool) {
/// let pill = ui.button("opus-5-5");
/// if pill.clicked { *open = !*open; }
/// Popover::new("model_picker").anchor(pill.rect).side(Side::Top).width(380.0).open(open).show(ui, |ui| {
///     ui.menu_section("Recent");
///     if ui.menu_item(MenuItem::new("sonnet-5-5").badge("A").mono().meta("anthropic")).clicked {
///         ui.close_popover();
///     }
/// });
/// # }
/// ```
pub struct Popover<'o> {
    id: Id,
    anchor: Rect,
    side: Side,
    align: PopoverAlign,
    width: Option<f32>,
    padding: f32,
    gap: f32,
    spacing: f32,
    open: Option<&'o mut bool>,
}

impl<'o> Popover<'o> {
    /// A popover identified by `id_source` (unique among popovers).
    pub fn new(id_source: impl std::hash::Hash) -> Popover<'o> {
        Popover {
            id: Id::new(("popover", id_source)),
            anchor: Rect::ZERO,
            side: Side::Bottom,
            align: PopoverAlign::Start,
            width: None,
            padding: 6.0,
            gap: 4.0,
            spacing: 0.0,
            open: None,
        }
    }
    /// The rect it hangs off (e.g. the response rect of the button that opens it).
    pub fn anchor(mut self, rect: Rect) -> Self {
        self.anchor = rect;
        self
    }
    /// Which side of the anchor it opens on (flips when there's no room). Default: below.
    pub fn side(mut self, side: Side) -> Self {
        self.side = side;
        self
    }
    /// Where it sits along the anchor's side. Default [`PopoverAlign::Start`].
    pub fn align(mut self, align: PopoverAlign) -> Self {
        self.align = align;
        self
    }
    /// Panel width. Default: the anchor's width, at least 200.
    pub fn width(mut self, width: f32) -> Self {
        self.width = Some(width);
        self
    }
    /// Space between the 1px border and the content. Default 6.
    pub fn padding(mut self, padding: f32) -> Self {
        self.padding = padding;
        self
    }
    /// Distance from the anchor. Default 4.
    pub fn gap(mut self, gap: f32) -> Self {
        self.gap = gap;
        self
    }
    /// Vertical gap between the content's widgets. Default 0: menus stack their rows.
    pub fn spacing(mut self, spacing: f32) -> Self {
        self.spacing = spacing;
        self
    }
    /// Shown while `*open`; Escape and outside presses set it to false. Without it the
    /// popover is always shown.
    pub fn open(mut self, open: &'o mut bool) -> Self {
        self.open = Some(open);
        self
    }
    /// Id of the popover (its layer and memory).
    pub fn popover_id(&self) -> Id {
        self.id
    }

    /// Shows the popover (while open, and while it fades out) and returns `add`'s result
    /// while open.
    pub fn show<R>(self, ui: &mut Ui, add: impl FnOnce(&mut Ui) -> R) -> Option<R> {
        let Popover { id, anchor, side, align, width, padding, gap, spacing, open: open_ref } = self;
        let frame = ui.ctx.frame;
        let mut open = open_ref.as_deref().copied().unwrap_or(true);
        let mut state = ui.ctx.menus.popovers.get(&id).copied().unwrap_or_default();
        let parent = ui.ctx.menus.nav.map(|n| n.popover);
        let st = ui.style().clone();

        // Geometry: the panel hugs last frame's content, inside the screen.
        let screen = ui.screen_rect();
        let bounds = screen.expand(-SCREEN_MARGIN);
        let inset = 1.0 + padding;
        let width = width.unwrap_or(anchor.width().max(MIN_WIDTH)).min(bounds.width()).max(2.0 * inset);
        let max_content = (bounds.height() - 2.0 * inset).max(0.0);
        let target_h = state.content_height.min(max_content) + 2.0 * inset;
        let motion = if state.sized { st.motion } else { Motion::INSTANT };
        let height = ui.animate_id(id.with("height"), target_h, motion);
        let side = resolve_side(side, anchor, vec2(width, target_h), gap, bounds);
        let (rect, origin) = place(anchor, side, align, vec2(width, height), gap, bounds);

        // Escape and outside presses close it (a submenu open above takes them first). Not
        // presses of the frame it opens in: those opened it (a right click pressed and
        // released within one frame, say).
        let child_open = ui.ctx.menus.has_open_child(id, frame);
        let opening = !MenuMemory::live(&state, frame);
        if open && open_ref.is_some() {
            let input = ui.input();
            let escape = input.key_pressed(Key::Escape) && !child_open;
            let outside = !opening
                && [PointerButton::Primary, PointerButton::Secondary]
                    .into_iter()
                    .filter_map(|b| input.button_pressed(b))
                    .any(|p| !rect.contains(p) && !anchor.contains(p) && !ui.ctx.menus.child_contains(id, p, frame));
            if escape || outside {
                open = false;
            }
        }

        let Some(shown) = ui.presence_id(id.with("presence"), open, POPOVER_MOTION) else {
            if let Some(s) = ui.ctx.menus.popovers.get_mut(&id) {
                s.open = false;
                s.highlight = None;
            }
            if let Some(o) = open_ref {
                *o = open;
            }
            return None;
        };

        // Keyboard navigation over the menu items (the innermost open popover only).
        let mut highlight = state.highlight.filter(|&h| h < state.items);
        let mut activate = false;
        let mut moved = false;
        if open && !child_open {
            let n = state.items;
            let mut keyed = false;
            for e in &ui.ctx.input.events {
                match e {
                    Event::Key { key: Key::Down, pressed: true } if n > 0 => {
                        highlight = Some(highlight.map_or(0, |h| (h + 1) % n));
                        keyed = true;
                    }
                    Event::Key { key: Key::Up, pressed: true } if n > 0 => {
                        highlight = Some(highlight.map_or(n - 1, |h| (h + n - 1) % n));
                        keyed = true;
                    }
                    Event::PointerMoved(_) => moved = true,
                    _ => {}
                }
            }
            moved &= !keyed;
            activate = highlight.is_some() && ui.input().key_pressed(Key::Enter);
        }
        let nav = MenuNav { popover: id, next: 0, highlight, activate, moved, hovered: None, close: false };

        let layer = LayerId { order: Order::Tooltip, id };
        let (r, used, nav) = {
            let mut pui = ui.layer_ui(layer, id);
            pui.interactive = open;
            let p = pui.painter();
            p.push_opacity(shown);
            p.push_transform(Transform::scale_around(origin, 0.96 + 0.04 * shown));
            p.shadow(rect, POPOVER_RADIUS, st.shadow, 36.0, 0.0, vec2(0.0, 14.0));
            if st.window_blur > 0.0 {
                p.backdrop_blur(rect, POPOVER_RADIUS, POPOVER_BLUR, st.window_tint);
            } else {
                p.rect(rect, POPOVER_RADIUS, menu_surface(&st));
            }
            p.rect_bordered(rect, POPOVER_RADIUS, Color::TRANSPARENT, 1.0, st.border_strong);
            // Takes the clicks on the panel's padding, so nothing below sees them.
            pui.interact(rect, id.with("panel"), Sense::CLICK);

            let content = Rect::from_min_size(rect.min + vec2(inset, inset), vec2(width - 2.0 * inset, max_content));
            let clip = rect.expand(-1.0).intersect(&pui.clip);
            pui.painter().push_clip(clip);
            let outer_nav = pui.ctx.menus.nav.replace(nav);
            let outer_indent = std::mem::replace(&mut pui.ctx.menus.indent, 0.0);
            pui.ctx.menus.after_item = false;
            let outer_spacing = std::mem::replace(&mut pui.ctx.style.spacing.y, spacing);
            let (r, used) = {
                let mut child = pui.sub(id.with("content"), content, Dir::Vertical);
                child.clip = clip;
                let r = add(&mut child);
                (r, child.used)
            };
            pui.ctx.style.spacing.y = outer_spacing;
            pui.ctx.menus.indent = outer_indent;
            let nav = std::mem::replace(&mut pui.ctx.menus.nav, outer_nav).unwrap_or(nav);
            let p = pui.painter();
            p.pop_clip();
            p.pop_transform();
            p.pop_opacity();
            (r, used, nav)
        };

        let was_open = open;
        if nav.close {
            open = false;
        }
        if let Some(o) = open_ref {
            *o = open;
        }
        state.content_height = used.map_or(0.0, |u| u.max.y - rect.min.y - inset);
        state.sized = state.measured;
        state.measured = true;
        state.items = nav.next;
        state.highlight = if nav.moved { nav.hovered } else { nav.highlight };
        state.rect = rect;
        state.parent = parent;
        state.shown = frame;
        state.open = open;
        ui.ctx.menus.popovers.insert(id, state);
        was_open.then_some(r)
    }
}

/// `side`, or the opposite one when `size` doesn't fit there and there's more room
/// on the other side.
fn resolve_side(side: Side, anchor: Rect, size: Vec2, gap: f32, bounds: Rect) -> Side {
    let (above, below) = (anchor.min.y - bounds.min.y, bounds.max.y - anchor.max.y);
    let (left, right) = (anchor.min.x - bounds.min.x, bounds.max.x - anchor.max.x);
    match side {
        Side::Bottom if size.y + gap > below && above > below => Side::Top,
        Side::Top if size.y + gap > above && below > above => Side::Bottom,
        Side::Right if size.x + gap > right && left > right => Side::Left,
        Side::Left if size.x + gap > left && right > left => Side::Right,
        s => s,
    }
}

/// The panel rect on `side` of `anchor` (shifted into `bounds`), and the point it
/// scales about: on the edge facing the anchor, at the aligned end.
fn place(anchor: Rect, side: Side, align: PopoverAlign, size: Vec2, gap: f32, bounds: Rect) -> (Rect, Vec2) {
    let along = |start: f32, end: f32, len: f32| match align {
        PopoverAlign::Start => start,
        PopoverAlign::Center => (start + end - len) * 0.5,
        PopoverAlign::End => end - len,
    };
    let min = match side {
        Side::Bottom => vec2(along(anchor.min.x, anchor.max.x, size.x), anchor.max.y + gap),
        Side::Top => vec2(along(anchor.min.x, anchor.max.x, size.x), anchor.min.y - gap - size.y),
        Side::Right => vec2(anchor.max.x + gap, along(anchor.min.y, anchor.max.y, size.y)),
        Side::Left => vec2(anchor.min.x - gap - size.x, along(anchor.min.y, anchor.max.y, size.y)),
    };
    let min = vec2(
        min.x.min(bounds.max.x - size.x).max(bounds.min.x),
        min.y.min(bounds.max.y - size.y).max(bounds.min.y),
    );
    let rect = Rect::from_min_size(min, size);
    let edge = |lo: f32, hi: f32| match align {
        PopoverAlign::Start => lo,
        PopoverAlign::Center => (lo + hi) * 0.5,
        PopoverAlign::End => hi,
    };
    let origin = match side {
        Side::Bottom => vec2(edge(rect.min.x, rect.max.x), rect.min.y),
        Side::Top => vec2(edge(rect.min.x, rect.max.x), rect.max.y),
        Side::Right => vec2(rect.min.x, edge(rect.min.y, rect.max.y)),
        Side::Left => vec2(rect.max.x, edge(rect.min.y, rect.max.y)),
    };
    (rect, origin)
}

impl<'a> Ui<'a> {
    /// Closes the innermost [`Popover`] being built (e.g. once a menu item was picked).
    pub fn close_popover(&mut self) {
        if let Some(nav) = &mut self.ctx.menus.nav {
            nav.close = true;
        }
    }
}

/// A centered modal card over a dimmed window: a header band (title, muted subtitle,
/// optional hint like "Esc" on the right), a scrolling body and an optional footer band
/// (e.g. a note and buttons). Its height hugs the body up to the screen's. Nothing
/// behind it takes input while it's open; with [`Dialog::open`], Escape or a click on
/// the dimmed backdrop closes it.
pub struct Dialog<'o> {
    id: Id,
    title: &'o str,
    subtitle: &'o str,
    hint: &'o str,
    width: f32,
    padding: f32,
    spacing: Option<f32>,
    open: Option<&'o mut bool>,
}

impl<'o> Dialog<'o> {
    /// A dialog titled `title` (which also identifies it; see [`Dialog::id`]), 540 wide.
    pub fn new(title: &'o str) -> Dialog<'o> {
        Dialog {
            id: Id::new(("dialog", title)),
            title,
            subtitle: "",
            hint: "",
            width: 540.0,
            padding: 12.0,
            spacing: None,
            open: None,
        }
    }
    /// Identifies the dialog by `source` instead of its title.
    pub fn id(mut self, source: impl std::hash::Hash) -> Self {
        self.id = Id::new(("dialog", source));
        self
    }
    /// Muted text after the title ("opus-5-5 · this chat").
    pub fn subtitle(mut self, subtitle: &'o str) -> Self {
        self.subtitle = subtitle;
        self
    }
    /// Faint mono text at the header's right ("Esc").
    pub fn hint(mut self, hint: &'o str) -> Self {
        self.hint = hint;
        self
    }
    /// Card width (at most the screen's). Default 540.
    pub fn width(mut self, width: f32) -> Self {
        self.width = width;
        self
    }
    /// Space around the body's content. Default 12.
    pub fn padding(mut self, padding: f32) -> Self {
        self.padding = padding;
        self
    }
    /// Vertical gap between the body's widgets. Default: the style's.
    pub fn spacing(mut self, spacing: f32) -> Self {
        self.spacing = Some(spacing);
        self
    }
    /// Shown while `*open`; Escape and backdrop clicks set it to false.
    pub fn open(mut self, open: &'o mut bool) -> Self {
        self.open = Some(open);
        self
    }

    /// Shows the dialog with `body` and returns its result while open.
    pub fn show<R>(self, ui: &mut Ui, body: impl FnOnce(&mut Ui) -> R) -> Option<R> {
        self.show_impl(ui, body, None::<fn(&mut Ui)>)
    }

    /// Like [`Dialog::show`] with a footer band below the body. The footer lays out left
    /// to right, vertically centered (use [`Ui::right_to_left`] for right-aligned buttons).
    pub fn show_with_footer<R>(self, ui: &mut Ui, body: impl FnOnce(&mut Ui) -> R, footer: impl FnOnce(&mut Ui)) -> Option<R> {
        self.show_impl(ui, body, Some(footer))
    }

    fn show_impl<R>(self, ui: &mut Ui, body: impl FnOnce(&mut Ui) -> R, footer: Option<impl FnOnce(&mut Ui)>) -> Option<R> {
        let Dialog { id, title, subtitle, hint, width, padding, spacing, open: open_ref } = self;
        let frame = ui.ctx.frame;
        let mut open = open_ref.as_deref().copied().unwrap_or(true);
        // Escape belongs to a popover open above the dialog.
        if open && open_ref.is_some() && ui.input().key_pressed(Key::Escape) && !ui.ctx.menus.any_open(frame) {
            open = false;
        }
        let was_open = open;
        let st = ui.style().clone();
        let Some(shown) = ui.presence_id(id.with("presence"), open, st.motion) else {
            if let Some(o) = open_ref {
                *o = open;
            }
            return None;
        };

        // The card hugs last frame's body height, inside the screen.
        let screen = ui.screen_rect();
        let body_id = id.with("body");
        let scroll_id = body_id.with(("scroll", "body"));
        let content_h = ui.ctx.scroll.get(&scroll_id).map_or(0.0, |s| s.content_height);
        let footer_h = if footer.is_some() { DIALOG_FOOTER } else { 0.0 };
        let chrome = 2.0 + DIALOG_HEADER + footer_h;
        let width = width.min(screen.width() - 2.0 * DIALOG_MARGIN).max(2.0 * DIALOG_RADIUS);
        let body_h = content_h.min((screen.height() - 2.0 * DIALOG_MARGIN - chrome).max(0.0));
        let card = Rect::from_center_size(screen.center(), vec2(width, chrome + body_h));
        let (card_min, card_max) = (card.min, card.max);
        let surface = menu_surface(&st);
        let line = menu_hairline(&st, 0.06);

        let layer = LayerId { order: Order::Tooltip, id };
        let mut close = false;
        let r = {
            let mut dui = ui.layer_ui(layer, id);
            dui.interactive = open;
            // The backdrop takes every click outside the card (modal); a click on it closes.
            close |= dui.interact(screen, id.with("backdrop"), Sense::CLICK).clicked;
            dui.painter().rect(screen, 0.0, Color::BLACK.with_alpha(DIALOG_DIM * shown));
            let p = dui.painter();
            p.push_opacity(shown);
            p.push_transform(Transform::scale_around(card.center(), 0.96 + 0.04 * shown));
            p.shadow(card, DIALOG_RADIUS, st.shadow, 48.0, 0.0, vec2(0.0, 20.0));
            p.rect_bordered(card, DIALOG_RADIUS, surface, 1.0, st.border_strong);
            dui.interact(card, id.with("card"), Sense::CLICK);

            // Header: title, subtitle, hint; a hairline below.
            let header = Rect::from_min_max(card_min + vec2(1.0, 1.0), vec2(card_max.x - 1.0, card_min.y + 1.0 + DIALOG_HEADER));
            let mut x = header.min.x + 20.0;
            let title_size = st.font_size + 1.0;
            dui.paint_text(Rect::from_min_max(vec2(x, header.min.y), header.max), Align::Left, title, FontId::UI_SEMIBOLD, title_size, st.text);
            x += dui.text_width(title, FontId::UI_SEMIBOLD, title_size) + 6.0;
            let hint_size = st.mono_size - 1.5;
            let hint_w = if hint.is_empty() { 0.0 } else { dui.text_width(hint, FontId::MONO, hint_size) + 12.0 };
            if !subtitle.is_empty() {
                let r = Rect::from_min_max(vec2(x, header.min.y), vec2(header.max.x - 12.0 - hint_w, header.max.y));
                dui.paint_text_truncated(r, Align::Left, subtitle, FontId::UI, st.font_size, st.text_muted);
            }
            if !hint.is_empty() {
                let r = Rect::from_min_max(header.min, vec2(header.max.x - 12.0, header.max.y));
                dui.paint_text(r, Align::Right, hint, FontId::MONO, hint_size, st.text_faint);
            }
            dui.painter().rect(Rect::from_xywh(header.min.x, header.max.y - 1.0, header.width(), 1.0), 0.0, line);

            // Body: scrolls when taller than the screen allows.
            let body_rect = Rect::from_min_size(vec2(header.min.x, header.max.y), vec2(header.width(), body_h));
            let outer_nav = dui.ctx.menus.nav.take();
            let outer_spacing = dui.ctx.style.spacing.y;
            if let Some(s) = spacing {
                dui.ctx.style.spacing.y = s;
            }
            let r = {
                let clip = body_rect.intersect(&dui.clip);
                let mut bui = dui.sub(body_id, body_rect, Dir::Vertical);
                bui.clip = clip;
                bui.scroll_area("body", |ui| {
                    let outer = ui.max_rect();
                    let inner = Rect::from_min_max(outer.min + vec2(padding, padding), vec2(outer.max.x - padding, outer.max.y));
                    let (r, used) = {
                        let mut c = ui.sub(ui.id().with("padded"), inner, Dir::Vertical);
                        let r = body(&mut c);
                        (r, c.used)
                    };
                    let bottom = used.map_or(inner.min.y, |u| u.max.y) + padding;
                    ui.allocate_rect(Rect::from_min_max(outer.min, vec2(outer.max.x, bottom)));
                    r
                })
            };
            dui.ctx.style.spacing.y = outer_spacing;
            dui.ctx.menus.nav = outer_nav;

            // Footer: a hairline above, content centered in the band.
            if let Some(footer) = footer {
                let band = Rect::from_min_max(vec2(header.min.x, card_max.y - 1.0 - DIALOG_FOOTER), vec2(header.max.x, card_max.y - 1.0));
                dui.painter().rect(Rect::from_xywh(band.min.x, band.min.y, band.width(), 1.0), 0.0, line);
                let ih = st.interact_height;
                let row = Rect::from_min_max(vec2(band.min.x + 20.0, band.center().y - ih * 0.5), vec2(band.max.x - 12.0, band.center().y + ih * 0.5));
                let mut fui = dui.sub(id.with("footer"), row, Dir::Horizontal);
                footer(&mut fui);
            }
            let p = dui.painter();
            p.pop_transform();
            p.pop_opacity();
            r
        };
        if close {
            open = false;
        }
        if let Some(o) = open_ref {
            *o = open;
        }
        was_open.then_some(r)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use super::super::menu::MenuItem;
    use crate::ui::tests::{key, mv, press, release, Harness, SCREEN};

    const ANCHOR: Rect = Rect { min: vec2(100.0, 100.0), max: vec2(180.0, 124.0) };

    fn popover(ui: &mut Ui, open: &mut bool) {
        Popover::new("p").anchor(ANCHOR).width(200.0).open(open).show(ui, |ui| {
            ui.menu_item(MenuItem::new("One"));
            ui.menu_item(MenuItem::new("Two"));
        });
    }

    fn click(h: &mut Harness, x: f32, y: f32, open: &mut bool) {
        for ev in [mv(x, y), press(x, y), release(x, y)] {
            h.frame(vec![ev], |ui| popover(ui, open));
        }
    }

    fn secondary_press(x: f32, y: f32) -> Event {
        Event::PointerButton { pos: vec2(x, y), button: PointerButton::Secondary, pressed: true }
    }

    #[test]
    fn popover_closes_on_escape_and_outside_press_only() {
        let mut h = Harness::new();
        let mut open = true;
        for _ in 0..3 {
            h.frame(vec![], |ui| popover(ui, &mut open));
        }
        // Panel: x 100..300, y 128..(128 + 2 * 30 + 14).
        click(&mut h, 150.0, 140.0, &mut open);
        assert!(open, "a click on an item keeps it open");
        click(&mut h, 290.0, 198.0, &mut open);
        assert!(open, "a click on the panel's padding keeps it open");
        click(&mut h, 120.0, 110.0, &mut open);
        assert!(open, "the anchor handles its own presses");
        click(&mut h, 600.0, 500.0, &mut open);
        assert!(!open, "an outside press closes it");

        open = true;
        h.frame(vec![], |ui| popover(ui, &mut open));
        h.frame(vec![secondary_press(600.0, 500.0)], |ui| popover(ui, &mut open));
        assert!(!open, "a secondary press outside closes it too");

        open = true;
        h.frame(vec![], |ui| popover(ui, &mut open));
        h.frame(vec![key(Key::Escape)], |ui| popover(ui, &mut open));
        assert!(!open, "Escape closes it");
    }

    #[test]
    fn popover_blocks_clicks_to_widgets_below() {
        let mut h = Harness::new();
        let mut open = true;
        let mut clicks = 0;
        let mut build = |ui: &mut Ui, open: &mut bool| {
            ui.child(Rect::from_xywh(110.0, 180.0, 100.0, 30.0), |ui| {
                if ui.button("under").clicked {
                    clicks += 1;
                }
            });
            popover(ui, open);
        };
        for _ in 0..3 {
            h.frame(vec![], |ui| build(ui, &mut open));
        }
        // On the panel's bottom padding, over the button.
        for ev in [mv(150.0, 196.0), press(150.0, 196.0), release(150.0, 196.0)] {
            h.frame(vec![ev], |ui| build(ui, &mut open));
        }
        assert!(open);
        drop(build);
        assert_eq!(clicks, 0);
    }

    fn dialog(ui: &mut Ui, open: &mut bool, done: &mut bool) {
        Dialog::new("Context").subtitle("this chat").hint("Esc").open(open).show_with_footer(
            ui,
            |ui| {
                ui.label("body");
            },
            |ui| {
                if ui.button("Done").clicked {
                    *done = true;
                }
            },
        );
    }

    #[test]
    fn dialog_closes_on_escape_and_backdrop_click() {
        let mut h = Harness::new();
        let (mut open, mut done) = (true, false);
        for _ in 0..3 {
            h.frame(vec![], |ui| dialog(ui, &mut open, &mut done));
        }
        let c = SCREEN * 0.5;
        // A click on the card (its header) keeps it open.
        for ev in [mv(c.x, c.y - 40.0), press(c.x, c.y - 40.0), release(c.x, c.y - 40.0)] {
            h.frame(vec![ev], |ui| dialog(ui, &mut open, &mut done));
        }
        assert!(open);
        for ev in [mv(20.0, 20.0), press(20.0, 20.0), release(20.0, 20.0)] {
            h.frame(vec![ev], |ui| dialog(ui, &mut open, &mut done));
        }
        assert!(!open, "a backdrop click closes it");

        open = true;
        h.frame(vec![], |ui| dialog(ui, &mut open, &mut done));
        h.frame(vec![key(Key::Escape)], |ui| dialog(ui, &mut open, &mut done));
        assert!(!open, "Escape closes it");
    }
}
