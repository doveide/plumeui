//! [`InputState`]: the frame's input as widgets see it.

use crate::geom::{Rect, Vec2};
use crate::input::{Event, Key, Modifiers, PointerButton, WindowState};

/// Input of the current frame, with button/key state carried across frames.
#[derive(Clone, Debug, Default)]
pub struct InputState {
    /// Window size in logical px.
    pub screen_size: Vec2,
    /// Physical px per logical px.
    pub scale_factor: f32,
    /// Seconds since the app started.
    pub time: f64,
    /// Seconds since the previous frame.
    pub dt: f32,
    /// Modifier keys held.
    pub modifiers: Modifiers,
    /// Last known pointer position; `None` when it left the window.
    pub pointer: Option<Vec2>,
    /// Pointer movement since the previous frame.
    pub pointer_delta: Vec2,
    /// Wheel scroll this frame (positive y = scroll up / content down).
    pub scroll: Vec2,
    /// This frame's events, in order.
    pub events: Vec<Event>,
    /// How the platform presents the window (blur behind, system-rounded corners, maximized).
    pub window: WindowState,
    pub(super) down: [bool; 3],
    pub(super) pressed: [Option<Vec2>; 3],
    pub(super) released: [Option<Vec2>; 3],
    pub(super) keys_down: Vec<Key>,
}

pub(super) fn button_index(b: PointerButton) -> usize {
    match b {
        PointerButton::Primary => 0,
        PointerButton::Secondary => 1,
        PointerButton::Middle => 2,
    }
}

impl InputState {
    /// The whole window (logical px).
    pub fn screen_rect(&self) -> Rect {
        Rect::from_min_size(Vec2::ZERO, self.screen_size)
    }
    /// `b` is held down.
    pub fn button_down(&self, b: PointerButton) -> bool {
        self.down[button_index(b)]
    }
    /// Where `b` went down this frame, if it did.
    pub fn button_pressed(&self, b: PointerButton) -> Option<Vec2> {
        self.pressed[button_index(b)]
    }
    /// Where `b` went up this frame, if it did.
    pub fn button_released(&self, b: PointerButton) -> Option<Vec2> {
        self.released[button_index(b)]
    }
    /// `key` went down this frame.
    pub fn key_pressed(&self, key: Key) -> bool {
        self.events.iter().any(|e| matches!(e, Event::Key { key: k, pressed: true } if *k == key))
    }
    /// `key` is held down.
    pub fn key_down(&self, key: Key) -> bool {
        self.keys_down.contains(&key)
    }
}
