//! Platform-independent input and per-frame output, shared by the platform
//! shell (`app`) and the UI layer (`ui`).

use std::path::PathBuf;
use std::sync::Arc;

use crate::geom::{Rect, Vec2};
use crate::paint::DrawList;

/// A mouse button.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum PointerButton {
    /// Left button (the primary one of a mouse or trackpad).
    Primary,
    /// Right button: context menus.
    Secondary,
    /// Wheel button: panning, closing tabs.
    Middle,
}

/// Modifier keys held.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Modifiers {
    /// Shift.
    pub shift: bool,
    /// Ctrl (Ctrl or Cmd on macOS).
    pub ctrl: bool,
    /// Alt (Option on macOS).
    pub alt: bool,
}

/// A key, by where it is on a US layout (Ctrl+K is the key labelled K there, whatever the
/// layout prints on it).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Key {
    Enter,
    Escape,
    Tab,
    Backspace,
    Delete,
    Left,
    Right,
    Up,
    Down,
    Home,
    End,
    PageUp,
    PageDown,
    Space,
    A,
    B,
    C,
    D,
    E,
    F,
    G,
    H,
    I,
    J,
    K,
    L,
    M,
    N,
    O,
    P,
    Q,
    R,
    S,
    T,
    U,
    V,
    W,
    X,
    Y,
    Z,
    Digit0,
    Digit1,
    Digit2,
    Digit3,
    Digit4,
    Digit5,
    Digit6,
    Digit7,
    Digit8,
    Digit9,
    /// `` ` ``
    Backquote,
    Minus,
    Equal,
    BracketLeft,
    BracketRight,
    Backslash,
    Semicolon,
    Quote,
    Comma,
    Period,
    Slash,
    F1,
    F2,
    F3,
    F4,
    F5,
    F6,
    F7,
    F8,
    F9,
    F10,
    F11,
    F12,
}

impl Key {
    /// Every key, in order (to look one up by its name, `{:?}`).
    #[rustfmt::skip]
    pub const ALL: [Key; 73] = [
        Key::Enter, Key::Escape, Key::Tab, Key::Backspace, Key::Delete, Key::Left, Key::Right, Key::Up, Key::Down, Key::Home,
        Key::End, Key::PageUp, Key::PageDown, Key::Space, Key::A, Key::B, Key::C, Key::D, Key::E, Key::F, Key::G, Key::H, Key::I,
        Key::J, Key::K, Key::L, Key::M, Key::N, Key::O, Key::P, Key::Q, Key::R, Key::S, Key::T, Key::U, Key::V, Key::W, Key::X,
        Key::Y, Key::Z, Key::Digit0, Key::Digit1, Key::Digit2, Key::Digit3, Key::Digit4, Key::Digit5, Key::Digit6, Key::Digit7,
        Key::Digit8, Key::Digit9, Key::Backquote, Key::Minus, Key::Equal, Key::BracketLeft, Key::BracketRight, Key::Backslash,
        Key::Semicolon, Key::Quote, Key::Comma, Key::Period, Key::Slash, Key::F1, Key::F2, Key::F3, Key::F4, Key::F5, Key::F6,
        Key::F7, Key::F8, Key::F9, Key::F10, Key::F11, Key::F12,
    ];
}

/// Input from the platform: what [`FrameInput::events`] holds.
#[derive(Clone, Debug, PartialEq)]
pub enum Event {
    /// The pointer moved to this position (logical px).
    PointerMoved(Vec2),
    /// A mouse button went down (`pressed`) or up at `pos`.
    PointerButton {
        /// Pointer position (logical px).
        pos: Vec2,
        /// Which button.
        button: PointerButton,
        /// Down (`true`) or up.
        pressed: bool,
    },
    /// The pointer left the window.
    PointerLeft,
    /// Scroll in logical pixels (positive y = content moves down / scroll up).
    Scroll(Vec2),
    /// A key went down (`pressed`, repeated while held) or up.
    Key {
        /// Which key.
        key: Key,
        /// Down (`true`) or up.
        pressed: bool,
    },
    /// Typed text (already filtered of control characters), including text an input method
    /// composed and committed.
    Text(String),
    /// Text an input method (Chinese, Japanese, Korean...) is composing for the field with
    /// the keys, not typed yet: it replaces the composition shown so far, and an empty
    /// `text` ends it. `cursor`: the composition's own caret (a byte range in `text`).
    Preedit {
        /// The composition so far.
        text: String,
        /// The composition's caret, a byte range in `text`.
        cursor: Option<(usize, usize)>,
    },
    /// Ctrl+V (Cmd+V on macOS): the clipboard's text, read by the shell. Sent along with
    /// the key event.
    Paste(String),
    /// Ctrl+V with files on the clipboard (copied in the file manager): their paths.
    PasteFiles(Vec<PathBuf>),
    /// Ctrl+V with a picture on the clipboard (a screenshot): its pixels, RGBA8, row by row.
    PasteImage {
        /// Width in px.
        width: u32,
        /// Height in px.
        height: u32,
        /// `width * height` RGBA8 pixels.
        rgba: Arc<Vec<u8>>,
    },
    /// A file dropped on the window.
    DroppedFile(PathBuf),
    /// The modifier keys held from now on: headless input (a window has them from the
    /// platform, in [`FrameInput::modifiers`]).
    Modifiers(Modifiers),
}

/// Everything the UI needs to build one frame.
#[derive(Clone, Debug, Default)]
pub struct FrameInput {
    /// Window size in logical pixels.
    pub screen_size: Vec2,
    /// Physical pixels per logical pixel.
    pub scale_factor: f32,
    /// Seconds since the app started.
    pub time: f64,
    /// Seconds since the previous frame.
    pub dt: f32,
    /// Modifier keys held this frame.
    pub modifiers: Modifiers,
    /// Events since the previous frame, in order.
    pub events: Vec<Event>,
    /// What the platform does for the window itself.
    pub window: WindowState,
}

/// How the platform presents the window, so an app that draws its own frame can adapt.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct WindowState {
    /// The window is see-through where the app paints transparent pixels
    /// (`AppConfig::transparent` took effect).
    pub transparent: bool,
    /// The system blurs what's behind the window (`AppConfig::blur_behind` took effect).
    /// When false, paint the window background opaque: translucent pixels would show the
    /// desktop unblurred.
    pub blur_behind: bool,
    /// The system rounds the window's corners (and clips the blur to them); don't paint
    /// rounded corners of your own.
    pub system_rounded: bool,
    /// The window is maximized.
    pub maximized: bool,
}

/// Mouse cursor shape, set with `Ui::set_cursor` (back to `Default` every frame).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum CursorIcon {
    /// The platform's arrow.
    #[default]
    Default,
    /// Hand: clickable things.
    Pointer,
    /// I-beam: text.
    Text,
    /// Open hand: something draggable (a pannable canvas).
    Grab,
    /// Closed hand: dragging.
    Grabbing,
    /// Four arrows: moving something.
    Move,
    /// Left-right arrows: vertical splitters, left/right edges.
    ResizeHorizontal,
    /// Up-down arrows: horizontal splitters, top/bottom edges.
    ResizeVertical,
    /// Diagonal arrows, top-left to bottom-right corner.
    ResizeNwSe,
    /// Diagonal arrows, top-right to bottom-left corner.
    ResizeNeSw,
}

/// A request from the UI to the platform window, for apps that draw their own title bar
/// (see `AppConfig::decorations`). Sent with `Ui::window_command`, carried out by the shell
/// after the frame.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum WindowCommand {
    /// Start moving the window with the pointer (call when a drag starts on the title bar).
    StartDrag,
    /// Start resizing the window from an edge or corner with the pointer (call when a drag
    /// starts on the window's border).
    StartResize(ResizeEdge),
    /// Minimize the window.
    Minimize,
    /// Maximize, or restore if already maximized.
    ToggleMaximize,
    /// Close the window (the app's `close_requested` is not asked).
    Close,
    /// Read the clipboard's text and hand it over next frame as [`Event::Paste`] (a menu's
    /// Paste does what Ctrl+V does).
    PasteText,
}

/// The edge or corner a frameless window is resized from.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ResizeEdge {
    North,
    South,
    East,
    West,
    NorthEast,
    NorthWest,
    SouthEast,
    SouthWest,
}

/// What the UI hands back to the platform shell after a frame.
#[derive(Debug, Default)]
pub struct FrameOutput {
    /// Everything to draw this frame.
    pub draw_list: DrawList,
    /// The cursor to show over the window.
    pub cursor: CursorIcon,
    /// True while something animates; the shell then schedules another frame.
    /// When false the shell sleeps until the next input event (no idle GPU work).
    pub repaint: bool,
    /// Nothing animates, but a frame is wanted after this long (a caret's next blink);
    /// the shell sleeps until then (or the next input event).
    pub repaint_after: Option<std::time::Duration>,
    /// Window requests made with `Ui::window_command`, in order.
    pub window_commands: Vec<WindowCommand>,
    /// Text the UI copied this frame (`Ui::copy_text`); the shell puts it on the system
    /// clipboard.
    pub copied_text: Option<String>,
    /// A text field has the keys and takes composed text: the shell lets the platform's
    /// input method compose for it ([`Event::Preedit`], then [`Event::Text`]) and puts the
    /// method's candidate list beside this rect (the caret, or what's being composed;
    /// logical px). `None`: no field has the keys, input methods are off.
    pub ime: Option<Rect>,
}
