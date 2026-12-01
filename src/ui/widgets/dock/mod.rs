//! Docking: a user-owned tree of split panes and tab groups, plus floating dock
//! containers (each a full dock tree of its own, in a window).
//!
//! - Tabs are dragged by their tab button; a floating container is dragged by its
//!   title bar (it moves along). While dragging, every pane under the pointer shows a
//!   cross of drop indicators (into the group as a tab, or split beside it), and the
//!   dock area (and a split floating container) shows indicators on its outer edges.
//!   A preview of the resulting region springs between targets. Over a tab bar the tabs
//!   part where the tab would go (reordering within a bar works the same way); dropping
//!   elsewhere floats it in a new window. Escape cancels a drag.
//! - Crowded tab bars scroll (the wheel, or a tab dragged to either end), keep the active
//!   tab in view and list every tab behind a ⌄ button.
//! - Tabs have close buttons (see [`DockTab::closable`]), close on a middle click, and have
//!   a right-click menu (close others / to the right / all, split, move to a new window,
//!   maximize, plus the app's own rows: [`DockTab::context_menu`]). [`Ui::dock_area`]
//!   returns the tabs closed this frame; [`DockTab::dirty`] tabs are only asked about.
//!   Closing a floating window closes all its tabs.
//! - Double-clicking a tab maximizes its group over the dock area (and back).
//! - The group last pressed has the focus ([`DockState::focused_node`]): its active tab is
//!   accented and Ctrl+PageDown / Ctrl+PageUp go through its tabs.
//! - Layouts save to text and load back ([`DockState::save_layout`]).
//! - Empty groups collapse and empty floating containers disappear.
//! - Several dock areas can be shown at once; each [`DockState`] gets its own id.
//!
//! [`Ui::dock_area`]: crate::ui::Ui::dock_area

mod drag;
mod persist;
mod tree;
mod view;

#[cfg(test)]
mod tests;

pub use persist::LayoutError;
pub use tree::{Axis, Container, DockNode, DockState, DockTab, FloatingDock, NodeId, Side, TabsNode};
pub use view::DockResponse;

pub(in crate::ui) use drag::{DockDrag, Spot};
pub(in crate::ui) use view::{DockMenu, TabBarMemory};
