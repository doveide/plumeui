//! [`Context`]: persistent UI state, running and recycling frames, layers and hit testing.

use super::input_state::button_index;
use super::widgets::{CollapseState, DockDrag, DockMenu, EditState, MenuMemory, ScrollState, Spot, TabBarMemory, TypingFx};
use super::id::{IdMap, IdSet};
use super::{Id, InputState, LayerId, Order, Response, Sense, Style, TextMeasure, Ui};
use crate::anim::{Animator, Easing};
use crate::geom::{Rect, Vec2};
use crate::input::{CursorIcon, Event, FrameInput, FrameOutput, WindowCommand};
use crate::paint::{DrawList, Transform};
use crate::text::Fonts;

#[derive(Clone, Copy, Debug)]
pub(super) struct WidgetHit {
    pub(super) id: Id,
    pub(super) layer: LayerId,
    pub(super) layer_idx: usize,
    pub(super) rect: Rect,
    pub(super) sense: Sense,
    /// Paint order of the layer (filled in at the end of the frame).
    pub(super) rank: u32,
}

pub(super) struct Layer {
    pub(super) id: LayerId,
    pub(super) list: DrawList,
    pub(super) used: bool,
    /// First-use order this frame (sorts layers within the same `Order`).
    pub(super) seq: u32,
    /// An overlay ([`Ui::overlay`]): it fades and grows in when it appears, and its last
    /// picture fades out when it's gone (its list kept until it's used again).
    pub(super) fades: bool,
    /// When it appeared, and when it went (input time).
    pub(super) shown: f64,
    pub(super) gone: Option<f64>,
}

/// How long an overlay takes to fade in or out at a balanced pace (seconds), and how
/// small it starts.
const OVERLAY_FADE: f64 = 0.14;
const OVERLAY_FROM_SCALE: f32 = 0.97;

/// Pixels the pointer must move while pressed before a press becomes a drag.
const DRAG_THRESHOLD: f32 = 3.0;
/// Max seconds between two clicks of a double click.
const DOUBLE_CLICK_TIME: f64 = 0.4;

/// Persistent UI state across frames.
pub struct Context {
    pub(super) style: Style,
    pub(super) input: InputState,
    pub(super) frame: u64,
    pub(super) anim: Animator,

    // Hit testing and interaction.
    pub(super) widgets: Vec<WidgetHit>,
    pub(super) prev_widgets: Vec<WidgetHit>,
    pub(super) hovered: Option<Id>,
    pub(super) scroll_target: Option<Id>,
    pub(super) pressed_layer: Option<LayerId>,
    pub(super) active: Option<Id>,
    pub(super) active_sense: Sense,
    pub(super) press_now: bool,
    pub(super) press_origin: Vec2,
    pub(super) dragging: bool,
    pub(super) drag_started_now: bool,
    /// Free slot for drag gestures (e.g. pointer offset from a grabbed window edge).
    pub(super) drag_anchor: Vec2,
    pub(super) secondary_target: Option<Id>,
    pub(super) secondary_clicked: Option<Id>,
    pub(super) middle_target: Option<Id>,
    pub(super) middle_clicked: Option<Id>,
    pub(super) last_click: Option<(Id, f64)>,
    pub(super) focus: Option<Id>,

    // Layers.
    pub(super) layers: Vec<Layer>,
    pub(super) layer_seq: u32,
    pub(super) window_order: Vec<Id>,
    /// Rects of the windows shown this frame / last frame (snapping targets).
    pub(super) window_rects: Vec<(Id, Rect)>,
    pub(super) prev_window_rects: Vec<(Id, Rect)>,

    // Widget memory.
    pub(super) windows: IdMap<Rect>,
    /// Windows folded up to their title bar.
    pub(super) collapsed_windows: IdSet,
    pub(super) scroll: IdMap<ScrollState>,
    pub(super) collapsing: IdMap<CollapseState>,
    pub(super) edit: Option<(Id, EditState)>,
    /// Fade-ins of the text typed into the focused field.
    pub(super) typing: TypingFx,
    /// Popovers and menus: content sizes, keyboard highlight, open groups.
    pub(super) menus: MenuMemory,
    pub(super) number_edit: Option<(Id, String)>,
    pub(super) drag_value: f64,
    pub(super) open_popup: Option<Id>,
    pub(super) tooltip: Option<(Id, f64)>,
    pub(super) dock_drag: Option<DockDrag>,
    /// Scroll positions of dock tab bars.
    pub(super) tab_bars: IdMap<TabBarMemory>,
    /// The dock menu open (a tab's right-click menu, a crowded bar's list).
    pub(super) dock_menu: Option<DockMenu>,
    /// The dock area last pressed (it takes the tab-switching keys).
    pub(super) dock_focus: Option<Id>,
    /// Dock areas drawn this frame and last frame (a pressed area that's gone has no focus).
    pub(super) dock_areas: Vec<Id>,
    pub(super) prev_dock_areas: Vec<Id>,
    pub(super) canvas_pan: Option<Id>,

    // Reused buffers (no per-frame allocation once warmed up).
    /// Draw list handed back by [`Context::recycle`].
    pub(super) spare_list: Option<DrawList>,
    pub(super) layer_order: Vec<usize>,
    pub(super) layer_ranks: Vec<u32>,
    /// Formatting scratch for widgets (number fields).
    pub(super) scratch: String,
    /// Pane rects collected by dock areas while a tab is dragged.
    pub(super) dock_spots: Vec<Spot>,
    /// A tab bar's tab positions and widths (reused while each bar is drawn).
    pub(super) dock_spans: Vec<(f32, f32)>,
    /// Title of the floating dock window being drawn.
    pub(super) dock_title: String,

    // Output.
    pub(super) cursor: CursorIcon,
    pub(super) repaint: bool,
    /// A frame wanted after this many seconds (`Ui::request_repaint_after`), the soonest asked.
    pub(super) repaint_after: Option<f64>,
    pub(super) had_input: bool,
    /// Requests to the platform window made during the frame (rare: no allocation otherwise).
    pub(super) window_commands: Vec<WindowCommand>,
    /// Text copied with `Ui::copy_text` this frame.
    pub(super) copied_text: Option<String>,
    /// Where the field with the keys takes composed text this frame (`Ui::ime_area`).
    pub(super) ime: Option<Rect>,
    /// What an input method is composing for the field with the keys.
    pub(super) preedit: Option<Preedit>,
}

/// Text an input method is composing ([`Event::Preedit`]), not typed yet.
#[derive(Clone, Debug, Default, PartialEq)]
pub(super) struct Preedit {
    pub(super) text: String,
    /// The composition's caret, a byte range in `text`.
    pub(super) cursor: Option<(usize, usize)>,
}

impl Default for Context {
    fn default() -> Context {
        Context::new()
    }
}

impl Context {
    /// Fresh UI state with the default [`Style`].
    pub fn new() -> Context {
        Context {
            style: Style::default(),
            input: InputState::default(),
            frame: 0,
            anim: Animator::new(),
            widgets: Vec::new(),
            prev_widgets: Vec::new(),
            hovered: None,
            scroll_target: None,
            pressed_layer: None,
            active: None,
            active_sense: Sense::HOVER,
            press_now: false,
            press_origin: Vec2::ZERO,
            dragging: false,
            drag_started_now: false,
            drag_anchor: Vec2::ZERO,
            secondary_target: None,
            secondary_clicked: None,
            middle_target: None,
            middle_clicked: None,
            last_click: None,
            focus: None,
            layers: Vec::new(),
            layer_seq: 0,
            window_order: Vec::new(),
            window_rects: Vec::new(),
            prev_window_rects: Vec::new(),
            windows: IdMap::default(),
            collapsed_windows: IdSet::default(),
            scroll: IdMap::default(),
            collapsing: IdMap::default(),
            edit: None,
            typing: TypingFx::default(),
            menus: MenuMemory::default(),
            number_edit: None,
            drag_value: 0.0,
            open_popup: None,
            tooltip: None,
            dock_drag: None,
            tab_bars: IdMap::default(),
            dock_menu: None,
            dock_focus: None,
            dock_areas: Vec::new(),
            prev_dock_areas: Vec::new(),
            canvas_pan: None,
            spare_list: None,
            layer_order: Vec::new(),
            layer_ranks: Vec::new(),
            scratch: String::new(),
            dock_spots: Vec::new(),
            dock_spans: Vec::new(),
            dock_title: String::new(),
            cursor: CursorIcon::Default,
            repaint: false,
            repaint_after: None,
            had_input: false,
            window_commands: Vec::new(),
            copied_text: None,
            ime: None,
            preedit: None,
        }
    }

    /// The theme every widget draws with.
    pub fn style(&self) -> &Style {
        &self.style
    }
    /// The theme, to change for the frames that follow.
    pub fn style_mut(&mut self) -> &mut Style {
        &mut self.style
    }
    /// The animation store shared by every widget (see [`Ui::anim`]).
    pub fn anim(&mut self) -> &mut Animator {
        &mut self.anim
    }
    /// Current rect of the floating window with this id (see [`Window::id`](super::Window::id)).
    pub fn window_rect(&self, id: Id) -> Option<Rect> {
        self.windows.get(&id).copied()
    }

    /// Hands a draw list returned in [`FrameOutput`] back after rendering, so the next
    /// frame reuses its allocations instead of growing a fresh list.
    pub fn recycle(&mut self, mut list: DrawList) {
        list.clear();
        self.spare_list = Some(list);
    }

    /// The events buffer of the last frame, emptied, for the shell to fill with the next
    /// frame's events (pass it back as [`FrameInput::events`]): no per-frame allocation.
    pub fn recycle_events(&mut self) -> Vec<Event> {
        let mut events = std::mem::take(&mut self.input.events);
        events.clear();
        events
    }

    /// Builds one frame: feeds `input`, calls `build`, returns the draw list and cursor.
    pub fn run(&mut self, input: FrameInput, fonts: &mut Fonts, build: impl FnOnce(&mut Ui)) -> FrameOutput {
        self.run_with(input, fonts, build)
    }

    /// Like [`Context::run`] with any text measurer (tests use a fake one).
    pub fn run_with(&mut self, input: FrameInput, fonts: &mut dyn TextMeasure, build: impl FnOnce(&mut Ui)) -> FrameOutput {
        self.begin_frame(input);
        let screen = self.input.screen_rect();
        {
            let mut ui = Ui::new(self, fonts, LayerId::BACKGROUND, Id::ROOT, screen);
            build(&mut ui);
        }
        self.end_frame()
    }

    fn begin_frame(&mut self, input: FrameInput) {
        self.frame += 1;
        self.cursor = CursorIcon::Default;
        self.repaint = false;
        self.repaint_after = None;
        self.layer_seq = 0;
        self.anim.begin_frame(input.time);
        std::mem::swap(&mut self.window_rects, &mut self.prev_window_rects);
        self.window_rects.clear();
        std::mem::swap(&mut self.dock_areas, &mut self.prev_dock_areas);
        self.dock_areas.clear();
        self.ime = None;

        let inp = &mut self.input;
        let prev_pointer = inp.pointer;
        inp.screen_size = input.screen_size;
        inp.scale_factor = if input.scale_factor > 0.0 { input.scale_factor } else { 1.0 };
        inp.time = input.time;
        inp.dt = input.dt;
        inp.modifiers = input.modifiers;
        inp.window = input.window;
        inp.pressed = [None; 3];
        inp.released = [None; 3];
        inp.scroll = Vec2::ZERO;
        inp.pointer_delta = Vec2::ZERO;
        inp.events = input.events;
        let mut had_input = false;
        let preedit = &mut self.preedit;
        for e in &inp.events {
            match e {
                Event::PointerMoved(p) => inp.pointer = Some(*p),
                Event::PointerButton { pos, button, pressed } => {
                    let i = button_index(*button);
                    inp.pointer = Some(*pos);
                    if *pressed {
                        if inp.pressed[i].is_none() {
                            inp.pressed[i] = Some(*pos);
                        }
                    } else {
                        inp.released[i] = Some(*pos);
                    }
                    inp.down[i] = *pressed;
                    had_input = true;
                }
                Event::PointerLeft => inp.pointer = None,
                Event::Scroll(d) => {
                    inp.scroll += *d;
                    had_input = true;
                }
                Event::Key { key, pressed } => {
                    inp.keys_down.retain(|k| k != key);
                    if *pressed {
                        inp.keys_down.push(*key);
                    }
                    had_input = true;
                }
                Event::Text(_) | Event::Paste(_) | Event::PasteFiles(_) | Event::PasteImage { .. } | Event::DroppedFile(_) => had_input = true,
                // The latest composition replaces the one shown; an empty one ends it.
                Event::Preedit { text, cursor } => {
                    *preedit = (!text.is_empty()).then(|| Preedit { text: text.clone(), cursor: *cursor });
                    had_input = true;
                }
                Event::Modifiers(held) => inp.modifiers = *held,
            }
        }
        if let (Some(a), Some(b)) = (prev_pointer, inp.pointer) {
            inp.pointer_delta = b - a;
        }
        self.had_input = had_input;

        // A release we never saw (e.g. outside the window): drop the active widget.
        if !self.input.down[0] && self.input.pressed[0].is_none() && self.input.released[0].is_none() {
            self.active = None;
            self.dragging = false;
        }

        // Hover and wheel target from last frame's widget rects.
        let pointer = self.input.pointer;
        let top = pointer.and_then(|p| self.top_hit(p));
        self.hovered = top.map(|w| w.id);
        self.scroll_target = match (pointer, top) {
            (Some(p), Some(top)) => self
                .prev_widgets
                .iter()
                .rfind(|w| w.sense.scroll && w.rank == top.rank && w.rect.contains(p))
                .map(|w| w.id),
            _ => None,
        };
        if self.tooltip.map(|t| t.0) != self.hovered {
            self.tooltip = None;
        }

        // Primary press: decide the active widget and the pressed layer.
        self.press_now = false;
        self.drag_started_now = false;
        self.pressed_layer = None;
        if let Some(p) = self.input.pressed[0] {
            let hit = self.top_hit(p);
            self.pressed_layer = hit.map(|w| w.layer);
            self.active = None;
            self.dragging = false;
            if let Some(w) = hit.filter(|w| w.sense.interactive()) {
                self.active = Some(w.id);
                self.active_sense = w.sense;
                self.press_origin = p;
                self.press_now = true;
            }
            if self.focus.is_some() && self.focus != self.active {
                self.focus = None;
            }
        }

        // Secondary click: press and release on the same widget.
        self.secondary_clicked = None;
        if let Some(p) = self.input.pressed[1] {
            self.secondary_target = self.top_hit(p).map(|w| w.id);
        }
        if let Some(p) = self.input.released[1] {
            if self.secondary_target.is_some() && self.top_hit(p).map(|w| w.id) == self.secondary_target {
                self.secondary_clicked = self.secondary_target;
            }
            self.secondary_target = None;
        }
        // Middle click, the same way.
        self.middle_clicked = None;
        if let Some(p) = self.input.pressed[2] {
            self.middle_target = self.top_hit(p).map(|w| w.id);
        }
        if let Some(p) = self.input.released[2] {
            if self.middle_target.is_some() && self.top_hit(p).map(|w| w.id) == self.middle_target {
                self.middle_clicked = self.middle_target;
            }
            self.middle_target = None;
        }

        // Turn a press into a drag once the pointer moved far enough.
        if self.active.is_some() && self.input.down[0] && !self.dragging && self.active_sense.drag {
            if let Some(p) = pointer {
                if (p - self.press_origin).length() > DRAG_THRESHOLD {
                    self.dragging = true;
                    self.drag_started_now = true;
                }
            }
        }
    }

    fn end_frame(&mut self) -> FrameOutput {
        // An overlay drawn last frame and not this one: gone now, fading out.
        let now = self.input.time;
        let fade = OVERLAY_FADE * self.style.pace.time_scale() as f64;
        for l in &mut self.layers {
            if l.fades && !l.used && l.gone.is_none() {
                l.gone = Some(now);
            }
        }
        let showing = |l: &Layer| l.used || l.gone.is_some_and(|gone| now - gone < fade);
        // Back-to-front layer order (keys are unique, so an unstable, allocation-free sort is fine).
        let mut order = std::mem::take(&mut self.layer_order);
        order.clear();
        order.extend((0..self.layers.len()).filter(|&i| showing(&self.layers[i])));
        let (layers, window_order) = (&self.layers, &self.window_order);
        order.sort_unstable_by_key(|&i| {
            let l = &layers[i];
            let sub = match l.id.order {
                Order::Window => window_order.iter().position(|w| *w == l.id.id).unwrap_or(usize::MAX),
                _ => l.seq as usize,
            };
            (l.id.order, sub)
        });
        let ranks = &mut self.layer_ranks;
        ranks.clear();
        ranks.resize(self.layers.len(), 0);
        for (rank, &i) in order.iter().enumerate() {
            ranks[i] = rank as u32;
        }
        for w in &mut self.widgets {
            w.rank = ranks[w.layer_idx];
        }

        // Overlays fading in or out: drawn faded, grown from a little smaller (about their
        // panel); one gone fades its last picture out.
        let mut fading = false;
        let total: usize = order.iter().map(|&i| self.layers[i].list.commands.len()).sum();
        let mut draw_list = self.spare_list.take().unwrap_or_default();
        draw_list.clear();
        draw_list.commands.reserve(total);
        for &i in &order {
            let l = &mut self.layers[i];
            if !l.fades {
                draw_list.append(&mut l.list);
                continue;
            }
            // In: quick, then settling. Out: quick, then gone.
            let t = match l.gone {
                _ if fade <= 0.0 => 1.0,
                Some(gone) => 1.0 - Easing::OutCubic.apply(((now - gone) / fade) as f32),
                None => Easing::OutCubic.apply(((now - l.shown) / fade) as f32),
            };
            if l.gone.is_none() && t >= 1.0 {
                draw_list.append_copy(&l.list);
                continue;
            }
            fading = true;
            let at = l.list.panel_bounds().map_or(Vec2::ZERO, |r| r.center());
            draw_list.push_opacity(t);
            draw_list.push_transform(Transform::scale_around(at, OVERLAY_FROM_SCALE + (1.0 - OVERLAY_FROM_SCALE) * t));
            draw_list.append_copy(&l.list);
            draw_list.pop_transform();
            draw_list.pop_opacity();
        }
        self.layer_order = order;
        // Forget the z-position of windows not shown this frame (they reopen on top).
        let layers = &self.layers;
        self.window_order
            .retain(|id| layers.iter().any(|l| l.used && l.id == LayerId { order: Order::Window, id: *id }));
        // Keep the layers (and their allocations) that were used this frame, and the
        // overlays still fading out.
        self.layers.retain(showing);
        for l in &mut self.layers {
            l.used = false;
            if !l.fades {
                l.list.clear();
            }
        }

        std::mem::swap(&mut self.widgets, &mut self.prev_widgets);
        self.widgets.clear();

        if self.input.released[0].is_some() {
            self.active = None;
            self.dragging = false;
        }
        if !self.input.down[0] {
            self.dock_drag = None;
        }
        if self.focus.is_none() {
            self.edit = None;
        }
        // No field took composed text this frame: a composition left over has nowhere to go.
        if self.ime.is_none() {
            self.preedit = None;
        }

        FrameOutput {
            draw_list,
            cursor: self.cursor,
            repaint: self.repaint || self.anim.is_animating() || self.had_input || fading,
            repaint_after: self.repaint_after.map(std::time::Duration::from_secs_f64),
            window_commands: std::mem::take(&mut self.window_commands),
            copied_text: self.copied_text.take(),
            ime: self.ime,
        }
    }

    /// Topmost widget (by layer rank, then registration order) under `pos`, from last frame.
    pub(super) fn top_hit(&self, pos: Vec2) -> Option<WidgetHit> {
        let mut best: Option<WidgetHit> = None;
        for w in &self.prev_widgets {
            if w.rect.contains(pos) && best.is_none_or(|b| w.rank >= b.rank) {
                best = Some(*w);
            }
        }
        best
    }

    pub(super) fn layer_index(&mut self, id: LayerId) -> usize {
        let now = self.input.time;
        let i = match self.layers.iter().position(|l| l.id == id) {
            Some(i) => i,
            None => {
                self.layers.push(Layer { id, list: DrawList::new(), used: false, seq: 0, fades: false, shown: now, gone: None });
                self.layers.len() - 1
            }
        };
        let l = &mut self.layers[i];
        if !l.used {
            l.used = true;
            l.seq = self.layer_seq;
            self.layer_seq += 1;
            // An overlay's last picture goes; one back while fading out fades in from there.
            l.list.clear();
            if let Some(gone) = l.gone.take() {
                let fade = OVERLAY_FADE * self.style.pace.time_scale() as f64;
                l.shown = now - (fade - (now - gone)).max(0.0);
            }
        }
        i
    }

    /// Makes sure a window is in the z-order and raises it when it was pressed this frame.
    pub(super) fn touch_window(&mut self, id: Id) {
        let layer = LayerId { order: Order::Window, id };
        match self.window_order.iter().position(|w| *w == id) {
            None => self.window_order.push(id),
            Some(i) => {
                if self.pressed_layer == Some(layer) && i + 1 != self.window_order.len() {
                    self.window_order.remove(i);
                    self.window_order.push(id);
                }
            }
        }
    }

    /// Computes the response of a widget from the current interaction state.
    pub(super) fn response(&mut self, id: Id, rect: Rect, sense: Sense) -> Response {
        let is_active = self.active == Some(id);
        let mut r = Response { id, rect, ..Response::default() };
        r.hovered = self.hovered == Some(id) && (self.active.is_none() || is_active);
        if is_active {
            r.pressed = self.press_now;
            let pointer = self.input.pointer.unwrap_or(self.press_origin);
            if sense.drag && self.dragging {
                r.dragged = true;
                r.drag_started = self.drag_started_now;
                // The first drag frame includes the movement below the threshold.
                r.drag_delta = if self.drag_started_now { pointer - self.press_origin } else { self.input.pointer_delta };
            }
            if let Some(p) = self.input.released[0] {
                if self.dragging {
                    r.drag_stopped = sense.drag;
                } else if sense.click && rect.contains(p) {
                    r.clicked = true;
                    let now = self.input.time;
                    match self.last_click {
                        Some((last, t)) if last == id && now - t < DOUBLE_CLICK_TIME => {
                            r.double_clicked = true;
                            self.last_click = None;
                        }
                        _ => self.last_click = Some((id, now)),
                    }
                }
            }
        }
        r.secondary_clicked = self.secondary_clicked == Some(id);
        r.middle_clicked = self.middle_clicked == Some(id);
        r
    }
}
