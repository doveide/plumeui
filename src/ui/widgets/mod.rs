//! The widgets, one module per widget (family), each adding its methods to [`Ui`] or
//! providing a builder (e.g. [`Window`]). This module also holds the leading-icon +
//! label painting shared by buttons, list items and chips.

mod avatar;
mod badge;
mod button;
mod canvas;
mod chip;
mod choice;
mod code_doc;
mod code_editor;
mod code_view;
mod collapsing;
mod combo_box;
mod dock;
mod icon;
mod kbd;
mod label;
mod menu;
mod meter;
mod pill;
mod popover;
mod property;
mod scroll_area;
mod segmented;
mod selectable;
mod separator;
mod slider;
mod table;
mod tabs;
mod terminal;
mod text_area;
mod text_edit;
mod toggle;
mod tooltip;
mod window;

pub use avatar::{AgentAvatar, AgentStatus, AvatarContent, AvatarStack, AvatarStackResponse};
pub use button::{Button, ButtonKind, IconButtonKind};
pub use canvas::{paint_wire, CanvasState, CanvasTransform, GridKind};
pub use code_doc::{CodeDocument, Pos, Selection};
pub use code_editor::{CodeEditor, Completion, CompletionList, Decor, EditorResponse};
pub use code_view::{CodeView, CodeViewResponse, LineMark, LineSink, Spans, StyledLine, TextLines};
pub use dock::{Axis, Container, DockNode, DockResponse, DockState, DockTab, FloatingDock, LayoutError, NodeId, Side, TabsNode};
pub use menu::{MenuItem, MenuTone};
pub use meter::{
    format_count, format_percent, write_count, write_percent, LegendRow, Meter, Swatch, UsagePill, UsagePillPart, UsagePillResponse,
};
pub use pill::DropdownPill;
pub use popover::{Dialog, Popover, PopoverAlign};
pub use segmented::Segmented;
pub use slider::Slider;
pub use table::{Column, SortOrder, Table, TableResponse, TableState};
pub use tabs::{Tab, TabBar, TabBarResponse};
pub use terminal::{TerminalResponse, TerminalView};
pub use text_area::TextArea;
pub use text_edit::{NumberField, TextEdit};
pub use window::Window;

pub(super) use collapsing::CollapseState;
pub(super) use dock::{DockDrag, DockMenu, Spot, TabBarMemory};
pub(super) use popover::MenuMemory;
pub(super) use scroll_area::ScrollState;
pub(super) use text_edit::{EditState, TypingFx};

use crate::assets::IconId;
use crate::geom::{vec2, Color, Rect};
use crate::text::FontId;
use crate::ui::{Align, Ui};

/// Gap between a leading icon and its label.
const ICON_GAP: f32 = 6.0;

impl<'a> Ui<'a> {
    /// Size of leading icons in buttons, list items and chips.
    fn icon_size(&self) -> f32 {
        (self.style().font_size + 2.0).round()
    }

    /// Paints an optional leading icon and a label, the pair centered in `rect`
    /// (or left-aligned at `rect.min.x` when `left`). `text_w`: the label's width when the
    /// caller measured it already (measuring is most of what labels cost).
    #[allow(clippy::too_many_arguments)]
    fn paint_icon_label(
        &mut self,
        rect: Rect,
        icon: Option<IconId>,
        text: &str,
        text_w: Option<f32>,
        font: FontId,
        size: f32,
        color: Color,
        left: bool,
    ) {
        let isz = self.icon_size();
        let tw = if text.is_empty() { 0.0 } else { text_w.unwrap_or_else(|| self.text_width(text, font, size)) };
        let iw = if icon.is_some() { isz + if text.is_empty() { 0.0 } else { ICON_GAP } } else { 0.0 };
        let x = if left { rect.min.x } else { (rect.center().x - (iw + tw) * 0.5).round() };
        if let Some(icon) = icon {
            self.paint_icon(vec2(x + isz * 0.5, rect.center().y), isz, icon, color);
        }
        if !text.is_empty() {
            let tr = Rect::from_min_max(vec2(x + iw, rect.min.y), rect.max);
            if tw <= tr.width() {
                self.paint_text(tr, Align::Left, text, font, size, color);
            } else {
                self.paint_text_truncated(tr, Align::Left, text, font, size, color);
            }
        }
    }
}
