//! Immediate-mode UI on top of [`DrawList`](crate::paint::DrawList) and [`Fonts`](crate::text::Fonts).
//!
//! Each frame the app calls [`Context::run`] with the frame's input and a
//! closure that builds the UI through [`Ui`]. Widgets are plain method calls
//! that allocate space, interact and paint in one go.
//!
//! How interaction works:
//! - Every interactive widget registers its (clipped) rect and [`Sense`] each
//!   frame. At the start of the next frame the pointer is hit-tested against
//!   those rects, topmost first: layers by z-order (background, windows by
//!   z, popups, tooltips), then later registrations above earlier ones. So a
//!   window always takes input before what is beneath it, and a node drawn on a
//!   canvas takes input before the canvas background.
//! - The topmost widget under the pointer is *hovered*; a primary press on a
//!   clickable/draggable widget makes it *active* until the button is released.
//! - Painting goes to per-layer draw lists that are concatenated back-to-front
//!   at the end of the frame.
//!
//! Redraw policy: [`FrameOutput::repaint`](crate::input::FrameOutput::repaint) is true only while something
//! animates, after input that may have changed state (one extra frame so
//! widgets drawn earlier in the frame catch up), or on request.
//!
//! Allocation policy: after a couple of warm-up frames, building an unchanged
//! frame allocates nothing, as long as the shell hands the draw list back with
//! [`Context::recycle`] and the events buffer with [`Context::recycle_events`]
//! (the [`crate::app`] shell does both).
//!
//! # Animation
//!
//! The [`Context`] owns an [`Animator`](crate::anim::Animator): every value is keyed by an id and moved
//! toward its target each frame; the frame output asks for repaints only while
//! something moves. Widgets animate hover/press, toggles, highlights, popups,
//! collapsing headers, windows, scrolling and dock previews on their own;
//! [`Style::pace`] stretches all of it (and your own animations) or turns it off.
//!
//! ```
//! use plumeui::anim::{Easing, Keyframes, Motion, Repeat};
//! use plumeui::paint::Transform;
//! use plumeui::ui::{Sense, Ui, Window};
//! use plumeui::{vec2, Color, Rect};
//!
//! // A window: pop-in / fade-out on open and close is built in; pick its motion.
//! fn settings(ui: &mut Ui, open: &mut bool) {
//!     Window::new("Settings").open(open).motion(Motion::BOUNCY).show(ui, |ui| {
//!         ui.label("Springs in, fades out");
//!     });
//! }
//!
//! // A widget: hover fade plus a springy press scale on a custom button.
//! fn fancy_button(ui: &mut Ui, label: &str) -> bool {
//!     let rect = ui.allocate(vec2(140.0, 32.0));
//!     let id = ui.make_id(label);
//!     let resp = ui.interact(rect, id, Sense::CLICK);
//!     let hover = ui.animate_bool((id, "hover"), resp.hovered);
//!     let scale = ui.animate((id, "press"), if ui.is_active(id) { 0.94 } else { 1.0 }, Motion::BOUNCY);
//!     let fill = Color::hex(0x2a2725).lerp(Color::hex(0xe07a5f), hover);
//!     let p = ui.painter();
//!     p.push_transform(Transform::scale_around(rect.center(), scale));
//!     p.rect(rect, 8.0, fill);
//!     p.pop_transform();
//!     resp.clicked
//! }
//!
//! // Any painted element: a toast in an overlay (which fades and grows in, and fades
//! // out, by itself at the style's pace), with a pulsing dot driven by looping keyframes.
//! fn toast(ui: &mut Ui, visible: bool) {
//!     if !visible {
//!         return;
//!     }
//!     let pulse = Keyframes {
//!         frames: vec![(0.0, 0.3f32, Easing::Linear), (0.6, 1.0, Easing::InOutCubic), (1.2, 0.3, Easing::InOutCubic)],
//!         repeat: Repeat::Loop,
//!     };
//!     let glow = ui.keyframes("toast_pulse", &pulse);
//!     let screen = ui.screen_rect();
//!     let rect = Rect::from_xywh(screen.max.x - 260.0, screen.max.y - 80.0, 240.0, 56.0);
//!     ui.overlay("toast", |ui| {
//!         let p = ui.painter();
//!         p.rect(rect, 10.0, Color::hex(0x2a2725));
//!         p.glow(Rect::from_center_size(rect.min + vec2(24.0, 28.0), vec2(10.0, 10.0)), 5.0, Color::hex(0x7fb07f).with_alpha(glow), 10.0);
//!     });
//! }
//! # let _ = (settings, fancy_button, toast);
//! ```

mod animate;
mod builder;
mod context;
mod id;
mod input_state;
mod layout;
mod painting;
mod style;
mod text_measure;
mod widgets;

#[cfg(test)]
mod tests;

pub use builder::Ui;
pub use context::Context;
pub use id::{Id, LayerId, Order, Response, Sense};
pub use input_state::InputState;
pub use painting::{Align, Glyph};
pub use style::Style;
pub use text_measure::TextMeasure;
pub use widgets::{
    format_count, format_percent, paint_wire, write_count, write_percent, AgentAvatar, AgentStatus, AvatarContent, AvatarStack,
    AvatarStackResponse, Axis, Button, ButtonKind, CanvasState, CanvasTransform, CodeDocument, CodeEditor, CodeView, CodeViewResponse, Column, Completion, CompletionList,
    Container, Decor, Dialog, DockNode, DockResponse, DockState, DockTab, DropdownPill, EditorResponse, FloatingDock, GridKind, IconButtonKind,
    LayoutError, LegendRow, LineMark, LineSink, MenuItem, MenuTone, Meter, NodeId, NumberField, Popover, PopoverAlign, Pos, Segmented, Selection,
    Side, Slider, SortOrder, Spans, StyledLine, Swatch, Tab, TabBar, TabBarResponse, Table, TableResponse, TableState, TabsNode,
    TerminalResponse, TerminalView, TextArea, TextEdit, TextLines, UsagePill, UsagePillPart, UsagePillResponse, Window,
};
