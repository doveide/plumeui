//! [`Ui`], the per-frame UI builder: construction, child uis, low-level access, ids and interaction.

use std::hash::Hash;

use super::context::WidgetHit;
use super::layout::Dir;
use super::widgets::EditState;
use super::{Context, Id, InputState, LayerId, Order, Response, Sense, Style, TextMeasure};
use crate::geom::{vec2, Rect, Vec2};
use crate::input::{CursorIcon, Event, Modifiers, WindowCommand};
use crate::paint::DrawList;

/// Per-frame UI builder: a region of the screen with a layout cursor,
/// drawing into one layer.
pub struct Ui<'a> {
    pub(super) ctx: &'a mut Context,
    pub(super) fonts: &'a mut dyn TextMeasure,
    pub(super) layer: usize,
    pub(super) layer_id: LayerId,
    pub(super) id: Id,
    pub(super) max_rect: Rect,
    pub(super) clip: Rect,
    pub(super) cursor: Vec2,
    pub(super) dir: Dir,
    pub(super) wrap: bool,
    pub(super) used: Option<Rect>,
    pub(super) row_height: f32,
    pub(super) auto_id: u64,
    /// False for content that is only painted (e.g. a window fading out): nothing
    /// registers for input and responses are inert.
    pub(super) interactive: bool,
}

impl<'a> Ui<'a> {
    pub(super) fn new(ctx: &'a mut Context, fonts: &'a mut dyn TextMeasure, layer_id: LayerId, id: Id, rect: Rect) -> Ui<'a> {
        let layer = ctx.layer_index(layer_id);
        Ui {
            ctx,
            fonts,
            layer,
            layer_id,
            id,
            max_rect: rect,
            clip: rect,
            cursor: rect.min,
            dir: Dir::Vertical,
            wrap: false,
            used: None,
            row_height: 0.0,
            auto_id: 0,
            interactive: true,
        }
    }

    /// Child ui in the same layer and clip.
    pub(super) fn sub(&mut self, id: Id, rect: Rect, dir: Dir) -> Ui<'_> {
        let cursor = if dir == Dir::RightToLeft { vec2(rect.max.x, rect.min.y) } else { rect.min };
        Ui {
            ctx: &mut *self.ctx,
            fonts: &mut *self.fonts,
            layer: self.layer,
            layer_id: self.layer_id,
            id,
            max_rect: rect,
            clip: self.clip,
            cursor,
            dir,
            wrap: false,
            used: None,
            row_height: 0.0,
            auto_id: 0,
            interactive: self.interactive,
        }
    }

    /// Full-screen ui drawing into another layer.
    pub(super) fn layer_ui(&mut self, layer_id: LayerId, id: Id) -> Ui<'_> {
        let screen = self.ctx.input.screen_rect();
        let layer = self.ctx.layer_index(layer_id);
        Ui {
            ctx: &mut *self.ctx,
            fonts: &mut *self.fonts,
            layer,
            layer_id,
            id,
            max_rect: screen,
            clip: screen,
            cursor: screen.min,
            dir: Dir::Vertical,
            wrap: false,
            used: None,
            row_height: 0.0,
            auto_id: 0,
            interactive: true,
        }
    }

    /// Runs `f` in a full-screen ui on a layer above everything else (windows,
    /// popups): drag previews and other app-drawn overlays. Widgets registered
    /// there take input before anything beneath. An overlay animates by itself at the
    /// style's [`Pace`](crate::anim::Pace): it fades and grows in when it first shows, and
    /// fades out when it's no longer drawn.
    pub fn overlay<R>(&mut self, id_source: impl Hash, f: impl FnOnce(&mut Ui) -> R) -> R {
        let id = self.make_id(("overlay", id_source));
        let layer = LayerId { order: Order::Tooltip, id };
        let i = self.ctx.layer_index(layer);
        self.ctx.layers[i].fades = true;
        let mut ui = self.layer_ui(layer, id);
        f(&mut ui)
    }

    // --- Low-level access -------------------------------------------------

    /// Draw list of this ui's layer.
    pub fn painter(&mut self) -> &mut DrawList {
        &mut self.ctx.layers[self.layer].list
    }
    /// Text measurement (line height, widths) with the app's fonts.
    pub fn fonts(&mut self) -> &mut dyn TextMeasure {
        &mut *self.fonts
    }
    /// This frame's input: pointer, buttons, keys, events, time.
    pub fn input(&self) -> &InputState {
        &self.ctx.input
    }
    /// Takes this frame's events `take` picks out of the input (nothing after sees them):
    /// to handle a paste or a drop as something other than text, say.
    pub fn take_events(&mut self, mut take: impl FnMut(&Event) -> bool) -> Vec<Event> {
        let (taken, kept) = std::mem::take(&mut self.ctx.input.events).into_iter().partition(|e| take(e));
        self.ctx.input.events = kept;
        taken
    }
    /// Pointer position (logical px); `None` when outside the window.
    pub fn pointer_pos(&self) -> Option<Vec2> {
        self.ctx.input.pointer
    }
    /// Modifier keys held this frame.
    pub fn modifiers(&self) -> Modifiers {
        self.ctx.input.modifiers
    }
    /// The theme every widget draws with.
    pub fn style(&self) -> &Style {
        &self.ctx.style
    }
    /// The theme, to change for the widgets shown after (and next frames).
    pub fn style_mut(&mut self) -> &mut Style {
        &mut self.ctx.style
    }
    /// Ask for another frame after this one.
    pub fn request_repaint(&mut self) {
        self.ctx.repaint = true;
    }
    /// Ask for a frame `secs` from now, nothing else happening (a caret's next blink).
    pub fn request_repaint_after(&mut self, secs: f64) {
        let secs = secs.max(0.0);
        self.ctx.repaint_after = Some(self.ctx.repaint_after.map_or(secs, |s| s.min(secs)));
    }
    /// Sets the mouse cursor for this frame.
    pub fn set_cursor(&mut self, icon: CursorIcon) {
        self.ctx.cursor = icon;
    }
    /// Asks the platform window to move, minimize, maximize or close, for apps that draw
    /// their own title bar (`AppConfig::decorations: false`). Carried out after the frame.
    pub fn window_command(&mut self, command: WindowCommand) {
        self.ctx.window_commands.push(command);
    }
    /// Puts `text` on the system clipboard (after the frame).
    pub fn copy_text(&mut self, text: impl Into<String>) {
        self.ctx.copied_text = Some(text.into());
    }
    /// Pastes as Ctrl+V does: the clipboard's text comes next frame as `Event::Paste` (to
    /// what has the keys then).
    pub fn request_paste(&mut self) {
        self.ctx.window_commands.push(WindowCommand::PasteText);
    }
    /// The widget with the keys takes composed text this frame, its caret at `caret` (screen
    /// rect, logical px): the platform's input method may compose for it (Chinese, Japanese,
    /// Korean...), showing its candidate list beside `caret`, and what it commits comes as
    /// [`Event::Text`]. Plume's text fields call this themselves; a custom one (a terminal,
    /// say) calls it every frame it has the keys and shows [`Ui::ime_preedit`] at its caret.
    /// Input methods are off in frames where nothing calls it.
    pub fn ime_area(&mut self, caret: Rect) {
        self.ctx.ime = Some(caret);
    }
    /// What an input method is composing for the widget with the keys (not typed yet), and
    /// the composition's own caret (a byte range in it): to show at the caret, underlined.
    pub fn ime_preedit(&self) -> Option<(&str, Option<(usize, usize)>)> {
        self.ctx.preedit.as_ref().map(|p| (p.text.as_str(), p.cursor))
    }
    /// The whole window (logical px).
    pub fn screen_rect(&self) -> Rect {
        self.ctx.input.screen_rect()
    }
    /// A text field has keyboard focus (so e.g. Space shouldn't pan a canvas).
    pub fn wants_keyboard(&self) -> bool {
        self.ctx.focus.is_some()
    }
    /// Gives the text field `id` keyboard focus, with all its text selected (e.g. to
    /// start renaming something). The field must be shown this frame or the next.
    pub fn request_focus(&mut self, id: Id) {
        self.ctx.focus = Some(id);
        self.ctx.edit = Some((id, EditState::select_all()));
    }
    /// Gives the text field `id` keyboard focus with the caret at the end of its text,
    /// nothing selected (e.g. to go on editing it). The field must be shown this frame or the
    /// next.
    pub fn focus(&mut self, id: Id) {
        self.ctx.focus = Some(id);
        self.ctx.edit = Some((id, EditState::at(usize::MAX)));
    }
    /// Gives the text field `id` keyboard focus with its chars `from..to` selected (e.g. a
    /// file's name without its extension, to rename it). The field must be shown this frame
    /// or the next.
    pub fn focus_selecting(&mut self, id: Id, from: usize, to: usize) {
        self.ctx.focus = Some(id);
        self.ctx.edit = Some((id, EditState::selecting(from, to)));
    }
    /// The widget `id` has keyboard focus.
    pub fn has_focus(&self, id: Id) -> bool {
        self.ctx.focus == Some(id)
    }
    /// Takes keyboard focus from whatever has it (a prompt over a text field takes the keys
    /// itself).
    pub fn surrender_focus(&mut self) {
        self.ctx.focus = None;
    }
    /// The widget is pressed (primary button held after going down on it).
    pub fn is_active(&self, id: Id) -> bool {
        self.ctx.active == Some(id)
    }
    /// The layer this ui paints into and hit-tests in.
    pub fn layer_id(&self) -> LayerId {
        self.layer_id
    }
    /// Current clip rect.
    pub fn clip_rect(&self) -> Rect {
        self.clip
    }

    // --- Ids --------------------------------------------------------------

    /// Scope id of this ui.
    pub fn id(&self) -> Id {
        self.id
    }
    /// Id for `source` in this ui's scope.
    pub fn make_id(&self, source: impl Hash) -> Id {
        self.id.with(source)
    }
    /// Next automatic widget id (stable as long as widgets are emitted in the same order).
    pub fn next_auto_id(&mut self) -> Id {
        self.auto_id += 1;
        self.id.with(("auto", self.auto_id))
    }
    /// Runs `f` with widget ids scoped under `source` (to disambiguate repeated widgets).
    pub fn push_id<R>(&mut self, source: impl Hash, f: impl FnOnce(&mut Ui) -> R) -> R {
        let (old_id, old_auto) = (self.id, self.auto_id);
        self.id = self.id.with(source);
        self.auto_id = 0;
        let r = f(self);
        self.id = old_id;
        self.auto_id = old_auto;
        r
    }

    // --- Interaction ------------------------------------------------------

    /// Registers `rect` for hit testing and returns how the pointer interacts with it.
    pub fn interact(&mut self, rect: Rect, id: Id, sense: Sense) -> Response {
        let r = self.response(id, rect, sense);
        self.register(id, rect, sense);
        r
    }

    /// Hit-test registration only (later registrations are above earlier ones).
    /// Pair with [`Ui::response`] to compute a response early but take input on top.
    pub fn register(&mut self, id: Id, rect: Rect, sense: Sense) {
        let rect = rect.intersect(&self.clip);
        if self.interactive && !rect.is_empty() {
            self.ctx.widgets.push(WidgetHit { id, layer: self.layer_id, layer_idx: self.layer, rect, sense, rank: 0 });
        }
    }

    /// Response without registering (see [`Ui::register`]).
    pub fn response(&mut self, id: Id, rect: Rect, sense: Sense) -> Response {
        if self.interactive {
            self.ctx.response(id, rect, sense)
        } else {
            Response { id, rect, ..Response::default() }
        }
    }

    /// False while this ui only paints (see [`Ui::set_interactive`]).
    pub fn is_interactive(&self) -> bool {
        self.interactive
    }
    /// Makes this ui (and children created afterwards) paint-only: no hit regions,
    /// inert responses. Used for content that animates out.
    pub fn set_interactive(&mut self, interactive: bool) {
        self.interactive = interactive;
    }
}
