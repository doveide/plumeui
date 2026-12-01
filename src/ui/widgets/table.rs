//! Tables: a header of sortable, resizable columns over rows that scroll, of which only the
//! ones in view are built.

use std::hash::Hash;

use crate::anim::Motion;
use crate::geom::{vec2, Rect};
use crate::input::{CursorIcon, Event, Key};
use crate::text::FontId;
use crate::ui::layout::Dir;
use crate::ui::{Align, Sense, Ui};

/// Space between a cell's edges and its content.
const CELL_PAD: f32 = 10.0;
/// Room kept right of a sortable column's title for its sort arrow.
const ARROW_ROOM: f32 = 14.0;

/// Which way a [`Table`] sorts by a column.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SortOrder {
    Ascending,
    Descending,
}

/// A column of a [`Table`]: its title, and how it sizes, aligns and sorts.
#[derive(Clone, Copy, Debug)]
pub struct Column<'a> {
    title: &'a str,
    width: f32,
    min_width: f32,
    align: Align,
    sortable: bool,
    resizable: bool,
}

impl<'a> Column<'a> {
    /// A column titled `title`, 120 px wide, sortable and resizable.
    pub const fn new(title: &'a str) -> Column<'a> {
        Column { title, width: 120.0, min_width: 40.0, align: Align::Left, sortable: true, resizable: true }
    }
    /// Width until the user drags its edge. The last column also takes whatever room is left.
    pub const fn width(mut self, width: f32) -> Self {
        self.width = width;
        self
    }
    /// Narrowest the user can drag it (default 40).
    pub const fn min_width(mut self, width: f32) -> Self {
        self.min_width = width;
        self
    }
    /// `Align::Right` lays its cells out from their right edge (sizes, counts, times) and
    /// right-aligns its title; `Align::Center` centers the title.
    pub const fn align(mut self, align: Align) -> Self {
        self.align = align;
        self
    }
    /// Clicking its title sorts by it (on by default).
    pub const fn sortable(mut self, sortable: bool) -> Self {
        self.sortable = sortable;
        self
    }
    /// Its right edge can be dragged (on by default).
    pub const fn resizable(mut self, resizable: bool) -> Self {
        self.resizable = resizable;
        self
    }
}

/// What a [`Table`] keeps between frames: the selected row, the sort, and the widths the
/// user dragged columns to. Keep one per table.
#[derive(Clone, Debug, Default)]
pub struct TableState {
    selected: Option<usize>,
    sort: Option<(usize, SortOrder)>,
    /// Widths the user dragged columns to (0: the column's own).
    widths: Vec<f32>,
    /// This frame's column edges (reused).
    edges: Vec<f32>,
    /// The column whose right edge is dragged, and how far right of the edge it was grabbed.
    resizing: Option<(usize, f32)>,
    /// Scroll this row into view next time.
    reveal: Option<usize>,
    /// The selection the highlight was last drawn at.
    shown: Option<usize>,
}

impl TableState {
    pub fn new() -> TableState {
        TableState::default()
    }
    /// The selected row: clicking a row selects it, and the arrow keys, Page Up/Down and
    /// Home/End move the selection while the table has the keys.
    pub fn selected(&self) -> Option<usize> {
        self.selected
    }
    /// Selects `row` (e.g. the same item again after the rows were sorted), or nothing.
    pub fn set_selected(&mut self, row: Option<usize>) {
        self.selected = row;
    }
    /// The column to sort the rows by, and which way: set by clicking a column's title
    /// (again to reverse it). The table doesn't reorder the rows itself; the app sorts them
    /// when [`TableResponse::sort_changed`] says so.
    pub fn sort(&self) -> Option<(usize, SortOrder)> {
        self.sort
    }
    pub fn set_sort(&mut self, sort: Option<(usize, SortOrder)>) {
        self.sort = sort;
    }
    /// The width the user dragged `column` to; `None` while it has its own width.
    pub fn column_width(&self, column: usize) -> Option<f32> {
        self.widths.get(column).copied().filter(|w| *w > 0.0)
    }
    /// Sets `column`'s width as if the user dragged it there (restoring a saved layout, say);
    /// `None` gives it its own width back.
    pub fn set_column_width(&mut self, column: usize, width: Option<f32>) {
        if self.widths.len() <= column {
            self.widths.resize(column + 1, 0.0);
        }
        self.widths[column] = width.map_or(0.0, |w| w.max(1.0));
    }
    /// Scrolls `row` into view the next time the table is shown.
    pub fn reveal(&mut self, row: usize) {
        self.reveal = Some(row);
    }
}

/// What happened to a [`Table`] this frame.
#[derive(Clone, Copy, Debug, Default)]
pub struct TableResponse {
    /// The table's whole rect (header and rows).
    pub rect: Rect,
    /// A row was clicked.
    pub clicked: Option<usize>,
    /// A row was double-clicked, or Enter was pressed on the selected one: open it.
    pub activated: Option<usize>,
    /// A row was right-clicked (and selected): show its menu.
    pub secondary_clicked: Option<usize>,
    /// The row under the pointer.
    pub hovered: Option<usize>,
    /// The selection moved this frame (a click or the keys).
    pub selection_changed: bool,
    /// The sort column or order changed this frame: sort the rows by [`TableState::sort`].
    pub sort_changed: bool,
}

/// A table filling the rest of the available space: a header of columns over rows that
/// scroll, of which only those in view are built, so it costs the same with a thousand rows
/// as with a million.
///
/// Click a column's title to sort by it (the app sorts its rows when
/// [`TableResponse::sort_changed`] says so), drag a column's right edge to resize it, and
/// double-click the edge for its own width back. Clicking a row selects it and gives the
/// table the keys: the arrows, Page Up/Down and Home/End move the selection (scrolling it
/// into view) and Enter activates it, like a double click.
///
/// `cell(ui, row, column)` draws one cell, in a ui laid out left to right (right to left for
/// `Align::Right` columns) and clipped to the cell.
///
/// ```no_run
/// # use plumeui::ui::{Align, Column, Table, TableState, Ui};
/// # fn f(ui: &mut Ui, state: &mut TableState, files: &[(String, u64)]) {
/// let columns = [Column::new("Name").width(240.0), Column::new("Size").width(90.0).align(Align::Right)];
/// let out = Table::new("files", state, &columns).striped(true).show(ui, files.len(), |ui, row, column| {
///     let (name, size) = &files[row];
///     match column {
///         0 => ui.label(name),
///         _ => ui.label_muted(&format!("{} KB", size / 1024)),
///     };
/// });
/// if out.sort_changed {
///     // Sort `files` by `state.sort()`, then select the same file again.
/// }
/// # }
/// ```
pub struct Table<'a, 'c, H> {
    id_source: H,
    state: &'a mut TableState,
    columns: &'c [Column<'c>],
    row_height: Option<f32>,
    striped: bool,
}

impl<'a, 'c, H: Hash> Table<'a, 'c, H> {
    pub fn new(id_source: H, state: &'a mut TableState, columns: &'c [Column<'c>]) -> Self {
        Table { id_source, state, columns, row_height: None, striped: false }
    }
    /// Height of every row (default: the style's `interact_height`).
    pub fn row_height(mut self, height: f32) -> Self {
        self.row_height = Some(height);
        self
    }
    /// Every other row on a faint band.
    pub fn striped(mut self, striped: bool) -> Self {
        self.striped = striped;
        self
    }

    pub fn show(self, ui: &mut Ui, rows: usize, mut cell: impl FnMut(&mut Ui, usize, usize)) -> TableResponse {
        let Table { id_source, state, columns, row_height, striped } = self;
        let st = ui.style().clone();
        let id = ui.make_id(("table", id_source));
        let area = ui.available_rect();
        ui.allocate_rect(area);
        let mut out = TableResponse { rect: area, ..TableResponse::default() };
        let n = columns.len();
        if n == 0 || area.width() <= 0.0 || area.height() <= 0.0 {
            return out;
        }
        if state.widths.len() < n {
            state.widths.resize(n, 0.0);
        }
        if state.sort.is_some_and(|(c, _)| c >= n) {
            state.sort = None;
        }
        let before = state.selected;
        let row_h = row_height.unwrap_or(st.interact_height).max(1.0);
        let header = Rect::from_min_size(area.min, vec2(area.width(), st.interact_height.min(area.height())));
        let body = Rect::from_min_max(vec2(area.min.x, header.max.y), area.max);
        let pointer = ui.pointer_pos();

        // Column edges being dragged. Their responses come first, so this frame's titles and
        // cells already sit at the new widths; they're registered above the titles below.
        layout_edges(state, columns, area);
        let mut hot_edges = 0u64;
        for k in 0..n - 1 {
            if !columns[k].resizable {
                continue;
            }
            let edge = id.with(("edge", k));
            let x = state.edges[k + 1];
            let r = ui.response(edge, edge_rect(header, x), Sense::CLICK_AND_DRAG);
            if r.drag_started {
                state.resizing = Some((k, ui.ctx.press_origin.x - x));
            }
            if let (true, Some((rk, grab)), Some(p)) = (r.dragged, state.resizing, pointer) {
                if rk == k {
                    state.widths[k] = (p.x - grab - state.edges[k]).max(columns[k].min_width);
                    layout_edges(state, columns, area);
                }
            }
            if r.drag_stopped && state.resizing.is_some_and(|(rk, _)| rk == k) {
                state.resizing = None;
            }
            if r.double_clicked {
                state.widths[k] = 0.0;
                layout_edges(state, columns, area);
            }
            if (r.hovered || r.dragged) && k < 64 {
                hot_edges |= 1 << k;
            }
        }

        // Titles: click to sort (again to reverse), with an arrow that turns over.
        for (k, c) in columns.iter().enumerate() {
            let (x0, x1) = (state.edges[k], state.edges[k + 1].min(area.max.x));
            if x1 - x0 < 1.0 {
                continue;
            }
            let rect = Rect::from_min_max(vec2(x0, header.min.y), vec2(x1, header.max.y));
            let cid = id.with(("column", k));
            let r = ui.interact(rect, cid, if c.sortable { Sense::CLICK } else { Sense::HOVER });
            if c.sortable && r.clicked {
                let order = match state.sort {
                    Some((s, SortOrder::Ascending)) if s == k => SortOrder::Descending,
                    _ => SortOrder::Ascending,
                };
                state.sort = Some((k, order));
                out.sort_changed = true;
            }
            let hot = ui.anim_bool(cid.with("hover"), c.sortable && r.hovered);
            if hot > 0.001 {
                let bg = Rect::from_min_max(rect.min + vec2(2.0, 3.0), rect.max - vec2(2.0, 3.0));
                ui.painter().rect(bg, st.rounding, st.raised.with_alpha(0.6 * hot));
            }
            let order = state.sort.filter(|s| s.0 == k).map(|s| s.1);
            let on = ui.animate_id(cid.with("sorted"), if order.is_some() { 1.0f32 } else { 0.0 }, st.motion_fast);
            let color = st.text_muted.lerp(st.text, hot.max(on));
            let room = if c.sortable { ARROW_ROOM } else { 0.0 };
            let text = Rect::from_min_max(vec2(x0 + CELL_PAD, rect.min.y), vec2((x1 - CELL_PAD - room).max(x0 + CELL_PAD), rect.max.y));
            ui.paint_text_truncated(text, c.align, c.title, FontId::UI_SEMIBOLD, st.small_size, color);
            if c.sortable && on > 0.01 {
                let w = ui.text_width(c.title, FontId::UI_SEMIBOLD, st.small_size).min(text.width());
                let start = match c.align {
                    Align::Left => text.min.x,
                    Align::Center => text.center().x - w * 0.5,
                    Align::Right => text.max.x - w,
                };
                // A chevron that points up for ascending and turns over for descending.
                let up = ui.animate_id(cid.with("up"), if order == Some(SortOrder::Descending) { 0.0f32 } else { 1.0 }, st.motion);
                let center = vec2(start + w + 8.0, rect.center().y);
                let dy = 1.75 * (2.0 * up - 1.0);
                let chevron = [center + vec2(-3.5, dy), center + vec2(0.0, -dy), center + vec2(3.5, dy)];
                ui.painter().polyline(&chevron, 1.5, st.text_secondary.with_alpha(on));
            }
        }
        // Edges between titles: a faint rule that lights up (full height) to drag.
        for (k, column) in columns.iter().enumerate().take(n - 1) {
            let x = state.edges[k + 1];
            if x >= area.max.x {
                break;
            }
            let edge = id.with(("edge", k));
            let on = k < 64 && hot_edges & (1 << k) != 0;
            let hot = ui.anim_bool(edge.with("hot"), on);
            if on {
                ui.set_cursor(CursorIcon::ResizeHorizontal);
            }
            let inset = 8.0 * (1.0 - hot);
            let half = 0.5 + 0.5 * hot;
            let rule = Rect::from_min_max(vec2(x - half, header.min.y + inset), vec2(x + half, header.max.y - inset));
            ui.painter().rect(rule, 0.0, st.border.lerp(st.accent, hot));
            if column.resizable {
                ui.register(edge, edge_rect(header, x), Sense::CLICK_AND_DRAG);
            }
        }
        let line = Rect::from_min_max(vec2(area.min.x, header.max.y - 1.0), vec2(area.max.x, header.max.y));
        ui.painter().rect(line, 0.0, st.border);

        // The keys, while the table has them.
        let page = ((body.intersect(&ui.clip_rect()).height().max(0.0) / row_h).floor() as usize).max(1);
        let has_keys = ui.has_focus(id);
        if has_keys && rows > 0 {
            let nav = |e: &Event| {
                matches!(
                    e,
                    Event::Key { key: Key::Up | Key::Down | Key::PageUp | Key::PageDown | Key::Home | Key::End | Key::Enter, pressed: true }
                )
            };
            if ui.input().events.iter().any(nav) {
                for e in ui.take_events(nav) {
                    let Event::Key { key, .. } = e else { continue };
                    let current = state.selected.filter(|s| *s < rows);
                    let next = match (key, current) {
                        (Key::Enter, _) => {
                            out.activated = current;
                            continue;
                        }
                        (Key::Home, _) | (_, None) => 0,
                        (Key::End, _) => rows - 1,
                        (Key::Up, Some(s)) => s.saturating_sub(1),
                        (Key::Down, Some(s)) => (s + 1).min(rows - 1),
                        (Key::PageUp, Some(s)) => s.saturating_sub(page),
                        (Key::PageDown, Some(s)) => s.saturating_add(page).min(rows - 1),
                        _ => continue,
                    };
                    state.selected = Some(next);
                    state.reveal = Some(next);
                }
                ui.request_repaint();
            }
        }

        // Scroll a row into view (the view follows smoothly).
        let scope = id.with("body");
        if let Some(row) = state.reveal.take().filter(|r| *r < rows) {
            let s = ui.ctx.scroll.entry(scope.with(("scroll", "rows"))).or_default();
            s.content_height = rows as f32 * row_h;
            let (top, bottom) = (row as f32 * row_h, (row + 1) as f32 * row_h);
            if top < s.offset {
                s.offset = top;
            } else if bottom > s.offset + body.height() {
                s.offset = bottom - body.height();
            }
        }

        let mut body_ui = ui.sub(scope, body, Dir::Vertical);
        body_ui.scroll_area_impl("rows", false, |ui, c| {
            let (first, last) = c.rows_in_view(row_h, rows);
            let row_rect = |i: usize| Rect::from_min_size(vec2(c.rect.min.x, c.rect.min.y + i as f32 * row_h), vec2(c.rect.width(), row_h));
            let inset = |r: Rect| Rect::from_min_max(r.min + vec2(2.0, 1.0), r.max - vec2(2.0, 1.0));
            // The pointer is over these rows, not over something above them (a window, a popup).
            let over = pointer.filter(|p| c.clip.contains(*p) && ui.ctx.top_hit(*p).is_some_and(|w| w.layer == ui.layer_id));

            // Bands, hover and clicks first; the selection slides over them, under the cells.
            for i in first..last {
                let rect = row_rect(i);
                let rid = id.with(("row", i));
                let r = ui.interact(rect, rid, Sense::CLICK);
                if r.pressed || r.secondary_clicked {
                    state.selected = Some(i);
                    ui.ctx.focus = Some(id);
                }
                if r.clicked {
                    out.clicked = Some(i);
                }
                if r.double_clicked {
                    out.activated = Some(i);
                }
                if r.secondary_clicked {
                    out.secondary_clicked = Some(i);
                }
                let hovered = over.is_some_and(|p| rect.contains(p)) && ui.ctx.active.is_none_or(|a| a == rid);
                if hovered {
                    out.hovered = Some(i);
                }
                if striped && i % 2 == 1 {
                    ui.painter().rect(rect, 0.0, st.raised.with_alpha(0.22));
                }
                let hover = ui.anim_bool(rid.with("hover"), hovered);
                if hover > 0.001 {
                    ui.painter().rect(inset(rect), st.rounding, st.raised.with_alpha(0.6 * hover));
                }
            }

            let selected = state.selected.filter(|s| *s < rows);
            if let Some(s) = selected {
                // Slides from the last selected row; a long jump (End, a click far away) and
                // a fresh selection don't travel, the latter fades in instead.
                let far = state.shown.is_none_or(|p| p.abs_diff(s) > 2 * page);
                let y = ui.animate_id(id.with("sel-y"), s as f32 * row_h, if far { Motion::INSTANT } else { st.motion_spring });
                if state.shown.is_none() {
                    ui.animate_id(id.with("sel-in"), 0.0f32, Motion::INSTANT);
                }
                let a = ui.animate_id(id.with("sel-in"), 1.0f32, st.motion_fast);
                let focus = ui.anim_bool(id.with("keys"), has_keys);
                let hl = inset(Rect::from_min_size(vec2(c.rect.min.x, c.rect.min.y + y), vec2(c.rect.width(), row_h)));
                ui.painter().rect(hl, st.rounding, st.raised_hover.with_alpha(a));
                let bar = Rect::from_center_size(vec2(hl.min.x + 2.5, hl.center().y), vec2(3.0, (row_h - 12.0).max(6.0) * a));
                ui.painter().rect(bar, 1.5, st.accent.with_alpha(a * (0.5 + 0.5 * focus)));
            }
            state.shown = selected;

            let ih = st.interact_height;
            for i in first..last {
                let rect = row_rect(i);
                for (k, column) in columns.iter().enumerate() {
                    let (x0, x1) = (state.edges[k], state.edges[k + 1].min(rect.max.x));
                    if x1 - x0 < 1.0 {
                        break;
                    }
                    let clip = Rect::from_min_max(vec2(x0, rect.min.y), vec2(x1, rect.max.y)).intersect(&c.clip);
                    if clip.is_empty() {
                        continue;
                    }
                    let inner = Rect::from_min_max(vec2(x0 + CELL_PAD, rect.center().y - ih * 0.5), vec2(x1 - CELL_PAD, rect.center().y + ih * 0.5));
                    let dir = if column.align == Align::Right { Dir::RightToLeft } else { Dir::Horizontal };
                    ui.painter().push_clip(clip);
                    {
                        let mut child = ui.sub(id.with(("cell", i, k)), inner, dir);
                        child.clip = clip;
                        cell(&mut child, i, k);
                    }
                    ui.painter().pop_clip();
                }
            }
            ((), rows as f32 * row_h)
        });
        out.selection_changed = state.selected != before;
        out
    }
}

/// Where each column starts and ends this frame (`edges[k]..edges[k + 1]`); the last one
/// reaches the right edge of `area` at least.
fn layout_edges(state: &mut TableState, columns: &[Column], area: Rect) {
    state.edges.clear();
    let mut x = area.min.x;
    state.edges.push(x);
    for (k, c) in columns.iter().enumerate() {
        let w = if state.widths[k] > 0.0 { state.widths[k] } else { c.width };
        x += w.max(c.min_width);
        state.edges.push(x);
    }
    if let Some(last) = state.edges.last_mut() {
        *last = last.max(area.max.x);
    }
}

/// Where a column's right edge at `x` can be grabbed.
fn edge_rect(header: Rect, x: f32) -> Rect {
    Rect::from_min_max(vec2(x - 4.0, header.min.y), vec2(x + 4.0, header.max.y))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::geom::Vec2;
    use crate::ui::tests::{drag, key, mv, press, release, Harness};

    const COLUMNS: [Column; 3] = [Column::new("Name").width(200.0), Column::new("Size").width(100.0), Column::new("Kind")];

    /// One frame of a table over the whole screen (1000×700: a 28 px header, then 28 px
    /// rows); returns the response and the rows whose cells were built.
    fn show(h: &mut Harness, state: &mut TableState, rows: usize, events: Vec<Event>) -> (TableResponse, Vec<usize>) {
        let mut built = Vec::new();
        let mut out = None;
        h.frame(events, |ui| {
            out = Some(Table::new("t", state, &COLUMNS).show(ui, rows, |ui, row, column| {
                if column == 0 {
                    built.push(row);
                }
                ui.label("cell");
            }));
        });
        (out.unwrap(), built)
    }

    fn click(h: &mut Harness, state: &mut TableState, rows: usize, p: Vec2) -> TableResponse {
        show(h, state, rows, vec![mv(p.x, p.y)]);
        show(h, state, rows, vec![press(p.x, p.y)]);
        show(h, state, rows, vec![release(p.x, p.y)]).0
    }

    /// The middle of row `i` while the table is scrolled to the top.
    fn row_at(i: usize) -> Vec2 {
        vec2(300.0, 28.0 + 28.0 * i as f32 + 14.0)
    }

    #[test]
    fn only_rows_in_view_are_built() {
        let mut h = Harness::new();
        let mut state = TableState::new();
        let (_, built) = show(&mut h, &mut state, 1_000_000, vec![]);
        // 672 px of rows 28 px apart: the 24 in view (the one just below has nothing to show).
        assert_eq!(built.len(), 24);
        assert_eq!(built[0], 0);
    }

    #[test]
    fn clicking_a_row_selects_it_and_the_keys_move_the_selection() {
        let mut h = Harness::new();
        let mut state = TableState::new();
        let out = click(&mut h, &mut state, 100, row_at(3));
        assert_eq!((state.selected(), out.clicked), (Some(3), Some(3)));
        let (out, _) = show(&mut h, &mut state, 100, vec![key(Key::Down)]);
        assert_eq!(state.selected(), Some(4));
        assert!(out.selection_changed);
        show(&mut h, &mut state, 100, vec![key(Key::Up), key(Key::Up)]);
        assert_eq!(state.selected(), Some(2));
        show(&mut h, &mut state, 100, vec![key(Key::PageDown)]);
        assert_eq!(state.selected(), Some(2 + 24), "a page is the rows in view");
        let (out, _) = show(&mut h, &mut state, 100, vec![key(Key::Enter)]);
        assert_eq!(out.activated, Some(26));
        show(&mut h, &mut state, 100, vec![key(Key::Home)]);
        assert_eq!(state.selected(), Some(0));
    }

    #[test]
    fn the_keys_scroll_the_selection_into_view() {
        let mut h = Harness::new();
        let mut state = TableState::new();
        click(&mut h, &mut state, 1000, row_at(0));
        show(&mut h, &mut state, 1000, vec![key(Key::End)]);
        assert_eq!(state.selected(), Some(999));
        // The view glides down; once it's there the last row is built.
        let mut built = Vec::new();
        for _ in 0..120 {
            built = show(&mut h, &mut state, 1000, vec![]).1;
        }
        assert_eq!(built.last(), Some(&999));
    }

    #[test]
    fn keys_go_nowhere_until_the_table_is_clicked() {
        let mut h = Harness::new();
        let mut state = TableState::new();
        show(&mut h, &mut state, 10, vec![]);
        show(&mut h, &mut state, 10, vec![key(Key::Down)]);
        assert_eq!(state.selected(), None);
        // A click elsewhere takes the keys away again.
        click(&mut h, &mut state, 10, row_at(1));
        show(&mut h, &mut state, 10, vec![press(300.0, 690.0), release(300.0, 690.0)]);
        show(&mut h, &mut state, 10, vec![key(Key::Down)]);
        assert_eq!(state.selected(), Some(1));
    }

    #[test]
    fn clicking_a_title_sorts_by_it_and_again_reverses() {
        let mut h = Harness::new();
        let mut state = TableState::new();
        let out = click(&mut h, &mut state, 10, vec2(250.0, 14.0));
        assert!(out.sort_changed);
        assert_eq!(state.sort(), Some((1, SortOrder::Ascending)));
        // Past the double-click time, so it's a second click rather than a double click.
        for _ in 0..40 {
            show(&mut h, &mut state, 10, vec![]);
        }
        click(&mut h, &mut state, 10, vec2(250.0, 14.0));
        assert_eq!(state.sort(), Some((1, SortOrder::Descending)));
        click(&mut h, &mut state, 10, vec2(50.0, 14.0));
        assert_eq!(state.sort(), Some((0, SortOrder::Ascending)));
    }

    #[test]
    fn dragging_a_column_edge_resizes_it() {
        let mut h = Harness::new();
        let mut state = TableState::new();
        show(&mut h, &mut state, 10, vec![]);
        let mut build = |ui: &mut Ui| {
            Table::new("t", &mut state, &COLUMNS).show(ui, 10, |ui, _, _| {
                ui.label("cell");
            });
        };
        // "Name" ends at 200.
        drag(&mut h, vec2(200.0, 14.0), vec2(260.0, 14.0), &mut build);
        drag(&mut h, vec2(260.0, 14.0), vec2(5.0, 14.0), &mut build);
        drop(build);
        assert_eq!(state.column_width(0), Some(40.0), "no narrower than its min width");
        assert_eq!(state.sort(), None, "dragging an edge doesn't sort");
    }

    #[test]
    fn dragged_widths_move_the_cells() {
        let mut h = Harness::new();
        let mut state = TableState::new();
        state.set_column_width(0, Some(300.0));
        let mut xs = Vec::new();
        h.frame(vec![], |ui| {
            Table::new("t", &mut state, &COLUMNS).show(ui, 1, |ui, _, column| {
                xs.push((column, ui.max_rect().min.x));
            });
        });
        assert_eq!(xs, vec![(0, CELL_PAD), (1, 300.0 + CELL_PAD), (2, 400.0 + CELL_PAD)]);
    }

    #[test]
    fn a_row_double_click_activates_it() {
        let mut h = Harness::new();
        let mut state = TableState::new();
        click(&mut h, &mut state, 10, row_at(2));
        let out = click(&mut h, &mut state, 10, row_at(2));
        assert_eq!(out.activated, Some(2));
    }
}
