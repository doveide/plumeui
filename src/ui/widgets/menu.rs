//! Menu content: rows ([`MenuItem`]), separators, section labels and collapsible groups.
//! Inside a [`Popover`](crate::ui::Popover) the rows follow ↑/↓ and Enter.

use std::fmt::Write;

use super::popover::menu_hairline;
use crate::assets::IconId;
use crate::geom::{vec2, Color, Rect};
use crate::text::FontId;
use crate::ui::{Align, Glyph, Response, Sense, Ui};

/// Default height of a menu row.
const ROW_HEIGHT: f32 = 30.0;
const ROW_RADIUS: f32 = 7.0;
/// Height of a menu group's header row.
const GROUP_HEIGHT: f32 = 28.0;
/// Extra left padding of the rows inside a menu group.
const GROUP_INDENT: f32 = 18.0;
/// Leading icons and badges are centered this far from the row's left edge.
const LEAD_CENTER: f32 = 17.0;
/// Labels start this far from the row's left edge after a leading icon or badge…
const LABEL_AFTER_LEAD: f32 = 34.0;
/// …or without one.
const LABEL_PAD: f32 = 10.0;
const BADGE: f32 = 14.0;

/// How a [`MenuItem`] reads.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum MenuTone {
    /// Regular text.
    #[default]
    Normal,
    /// Destructive ("Remove from strip"): red.
    Danger,
    /// Not possible right now: dimmed, never highlighted or clicked.
    Disabled,
}

#[derive(Clone, Copy, Debug)]
enum Leading<'a> {
    None,
    Icon(IconId),
    Badge(&'a str),
}

#[derive(Clone, Copy, Debug)]
enum Trailing<'a> {
    None,
    Shortcut(&'a str),
    Value(&'a str),
    Meta(&'a str),
    Count(usize),
}

/// A menu row for [`Ui::menu_item`]: optional leading icon or letter badge, label, and
/// trailing detail (shortcut, value, meta, count), check mark and/or submenu chevron.
#[derive(Clone, Copy, Debug)]
pub struct MenuItem<'a> {
    label: &'a str,
    leading: Leading<'a>,
    trailing: Trailing<'a>,
    mono: bool,
    checked: bool,
    submenu: bool,
    tone: MenuTone,
    height: f32,
}

impl<'a> MenuItem<'a> {
    /// A plain row labelled `label`: no icon, trailing detail or check mark, 30 tall.
    pub fn new(label: &'a str) -> MenuItem<'a> {
        MenuItem {
            label,
            leading: Leading::None,
            trailing: Trailing::None,
            mono: false,
            checked: false,
            submenu: false,
            tone: MenuTone::Normal,
            height: ROW_HEIGHT,
        }
    }
    /// Leading icon.
    pub fn icon(mut self, icon: IconId) -> Self {
        self.leading = Leading::Icon(icon);
        self
    }
    /// Leading letter tile ("A" for a provider).
    pub fn badge(mut self, text: &'a str) -> Self {
        self.leading = Leading::Badge(text);
        self
    }
    /// Label in the mono font (model ids, paths).
    pub fn mono(mut self) -> Self {
        self.mono = true;
        self
    }
    /// Keyboard shortcut at the right ("Ctrl+O").
    pub fn shortcut(mut self, keys: &'a str) -> Self {
        self.trailing = Trailing::Shortcut(keys);
        self
    }
    /// Current value at the right ("Graphite", "2 running").
    pub fn value(mut self, value: &'a str) -> Self {
        self.trailing = Trailing::Value(value);
        self
    }
    /// Small mono detail at the right ("anthropic").
    pub fn meta(mut self, meta: &'a str) -> Self {
        self.trailing = Trailing::Meta(meta);
        self
    }
    /// Count at the right.
    pub fn count(mut self, count: usize) -> Self {
        self.trailing = Trailing::Count(count);
        self
    }
    /// Chevron at the right: the row opens a submenu (after any value).
    pub fn submenu(mut self) -> Self {
        self.submenu = true;
        self
    }
    /// Check mark at the right when `checked` (the current choice).
    pub fn checked(mut self, checked: bool) -> Self {
        self.checked = checked;
        self
    }
    /// How the row reads. Default [`MenuTone::Normal`].
    pub fn tone(mut self, tone: MenuTone) -> Self {
        self.tone = tone;
        self
    }
    /// Shorthand for [`MenuTone::Danger`].
    pub fn danger(self) -> Self {
        self.tone(MenuTone::Danger)
    }
    /// Disabled ([`MenuTone::Disabled`]) unless `enabled`.
    pub fn enabled(self, enabled: bool) -> Self {
        if enabled {
            self
        } else {
            self.tone(MenuTone::Disabled)
        }
    }
    /// Row height. Default 30 (pickers use 28).
    pub fn height(mut self, height: f32) -> Self {
        self.height = height;
        self
    }
}

impl<'a> Ui<'a> {
    /// A full-width menu row (for vertical layouts, usually a [`Popover`](crate::ui::Popover)):
    /// highlighted under the pointer and, in a popover, by ↑/↓; clicked by the pointer or
    /// Enter while highlighted. Disabled rows never highlight or click.
    pub fn menu_item(&mut self, item: MenuItem) -> Response {
        let st = self.style().clone();
        let w = self.available_width();
        let rect = self.allocate(vec2(w, item.height));
        let id = self.next_auto_id();
        let enabled = item.tone != MenuTone::Disabled;
        let (mut resp, highlighted) = if enabled {
            let mut resp = self.interact(rect, id, Sense::CLICK);
            let (highlighted, activated) = self.menu_nav_slot(resp.hovered);
            resp.clicked |= activated;
            (resp, highlighted)
        } else {
            // Not registered: the panel below takes its clicks.
            (Response { id, rect, ..Response::default() }, false)
        };
        self.ctx.menus.after_item = true;
        let hl = self.anim_bool(id.with("highlight"), highlighted);
        if hl > 0.0 {
            self.painter().rect(rect, ROW_RADIUS, st.raised_hover.with_alpha(hl));
        }
        let (lead, label, trail) = match item.tone {
            MenuTone::Normal => (st.text_secondary.lerp(st.text, hl), st.text, st.text_muted),
            MenuTone::Danger => (st.danger, st.danger, st.text_muted),
            MenuTone::Disabled => (st.text_faint, st.text_muted, st.text_faint),
        };

        // Leading icon or badge, then the label.
        let left = rect.min.x + self.ctx.menus.indent;
        let lead_center = vec2(left + LEAD_CENTER, rect.center().y);
        let label_x = match item.leading {
            Leading::None => left + LABEL_PAD,
            Leading::Icon(icon) => {
                self.paint_icon(lead_center, 14.0, icon, lead);
                left + LABEL_AFTER_LEAD
            }
            Leading::Badge(text) => {
                self.paint_badge(lead_center, text, if enabled { st.text_secondary } else { st.text_faint });
                left + LABEL_AFTER_LEAD
            }
        };

        // Trailing marks from the right edge: chevron, check, then the detail text.
        let mut right = rect.max.x - 10.0;
        if item.submenu {
            self.paint_glyph(Glyph::ChevronRight, vec2(right - 7.0, rect.center().y), 14.0, st.text_muted);
            right -= 24.0;
        }
        if item.checked {
            let color = if enabled { st.accent } else { st.text_faint };
            self.paint_glyph(Glyph::Check, vec2(right - 6.5, rect.center().y), 13.0, color);
            right -= 21.0;
        }
        let mut scratch = std::mem::take(&mut self.ctx.scratch);
        scratch.clear();
        let detail = match item.trailing {
            Trailing::None => None,
            Trailing::Shortcut(s) => Some((s, FontId::MONO, st.mono_size - 1.0, trail)),
            Trailing::Value(s) => Some((s, FontId::UI, st.font_size - 0.5, trail)),
            Trailing::Meta(s) => Some((s, FontId::MONO, st.mono_size - 1.5, trail)),
            Trailing::Count(n) => {
                let _ = write!(scratch, "{n}");
                Some((scratch.as_str(), FontId::MONO, st.mono_size - 1.5, st.text_faint))
            }
        };
        let mut label_right = right;
        if let Some((text, font, size, color)) = detail {
            let tw = self.text_width(text, font, size);
            self.paint_text(Rect::from_min_max(rect.min, vec2(right, rect.max.y)), Align::Right, text, font, size, color);
            label_right = right - tw - 12.0;
        }
        self.ctx.scratch = scratch;
        let (font, size) = if item.mono { (FontId::MONO, st.mono_size) } else { (FontId::UI, st.font_size) };
        let label_rect = Rect::from_min_max(vec2(label_x, rect.min.y), vec2(label_right, rect.max.y));
        self.paint_text_truncated(label_rect, Align::Left, item.label, font, size, label);
        resp.hovered &= enabled;
        resp
    }

    /// A hairline across a menu, in a 9px band.
    pub fn menu_separator(&mut self) {
        let w = self.available_width();
        let rect = self.allocate(vec2(w, 9.0));
        let color = menu_hairline(self.style(), 0.08);
        self.painter().rect(Rect::from_xywh(rect.min.x + 6.0, rect.min.y + 4.0, w - 12.0, 1.0), 0.0, color);
        self.ctx.menus.after_item = false;
    }

    /// A small muted label over the rows that follow ("Recent"). When it follows menu
    /// rows, a hairline above it closes the previous section.
    pub fn menu_section(&mut self, text: &str) {
        let st = self.style().clone();
        let divided = self.ctx.menus.after_item && self.used.is_some();
        self.ctx.menus.after_item = false;
        let w = self.available_width();
        let rect = self.allocate(vec2(w, if divided { 24.0 } else { 19.0 }));
        if divided {
            self.painter().rect(Rect::from_xywh(rect.min.x, rect.min.y, w, 1.0), 0.0, menu_hairline(&st, 0.06));
        }
        let left = rect.min.x + self.ctx.menus.indent + LABEL_PAD;
        let text_rect = Rect::from_min_max(vec2(left, rect.max.y - 15.0), vec2(rect.max.x - LABEL_PAD, rect.max.y - 2.0));
        self.paint_text_truncated(text_rect, Align::Left, text, FontId::UI, st.small_size - 0.5, st.text_muted);
    }

    /// A collapsible group of menu rows (a tree level: "Anthropic  6"): a header with a
    /// chevron (down when open), the title and a right-aligned `count`; the rows inside
    /// are indented. Clicking the header (or Enter while it's highlighted) toggles it;
    /// the open state is remembered per title. Returns `add`'s result while open.
    pub fn menu_group<R>(&mut self, title: &str, count: usize, default_open: bool, add: impl FnOnce(&mut Ui) -> R) -> Option<R> {
        let st = self.style().clone();
        let id = self.make_id(("menu_group", title));
        let mut open = *self.ctx.menus.groups.entry(id).or_insert(default_open);
        let w = self.available_width();
        let rect = self.allocate(vec2(w, GROUP_HEIGHT));
        let mut resp = self.interact(rect, id, Sense::CLICK);
        let (highlighted, activated) = self.menu_nav_slot(resp.hovered);
        resp.clicked |= activated;
        if resp.clicked {
            open = !open;
            self.ctx.menus.groups.insert(id, open);
        }
        self.ctx.menus.after_item = true;
        let hl = self.anim_bool(id.with("highlight"), highlighted);
        if hl > 0.0 {
            self.painter().rect(rect, ROW_RADIUS, st.raised_hover.with_alpha(hl));
        }
        let indent = self.ctx.menus.indent;
        let left = rect.min.x + indent;
        let glyph = if open { Glyph::ChevronDown } else { Glyph::ChevronRight };
        self.paint_glyph(glyph, vec2(left + 16.0, rect.center().y), 12.0, st.text_muted);

        let mut scratch = std::mem::take(&mut self.ctx.scratch);
        scratch.clear();
        let _ = write!(scratch, "{count}");
        let count_size = st.mono_size - 1.5;
        let right = rect.max.x - 10.0;
        let cw = self.text_width(&scratch, FontId::MONO, count_size);
        self.paint_text(Rect::from_min_max(rect.min, vec2(right, rect.max.y)), Align::Right, &scratch, FontId::MONO, count_size, st.text_faint);
        self.ctx.scratch = scratch;
        let label = Rect::from_min_max(vec2(left + 30.0, rect.min.y), vec2(right - cw - 12.0, rect.max.y));
        self.paint_text_truncated(label, Align::Left, title, FontId::UI, st.font_size - 0.5, st.text);

        if !open {
            return None;
        }
        self.ctx.menus.indent = indent + GROUP_INDENT;
        let r = add(self);
        self.ctx.menus.indent = indent;
        Some(r)
    }

    /// A letter tile (provider badge) centered at `center`.
    fn paint_badge(&mut self, center: crate::geom::Vec2, text: &str, color: Color) {
        let st = self.style();
        let (fill, size) = (st.border_strong.lerp(st.raised_hover, 0.5), st.small_size - 3.0);
        let tile = Rect::from_center_size(center, vec2(BADGE, BADGE));
        self.painter().rect(tile, 4.0, fill);
        self.paint_text(tile, Align::Center, text, FontId::UI_SEMIBOLD, size, color);
    }

    /// Gives an enabled menu row its place in the open popover's keyboard navigation.
    /// Returns (highlighted, activated by Enter).
    fn menu_nav_slot(&mut self, hovered: bool) -> (bool, bool) {
        match &mut self.ctx.menus.nav {
            Some(nav) => {
                let i = nav.next;
                nav.next += 1;
                if hovered {
                    nav.hovered = Some(i);
                }
                let current = nav.highlight == Some(i);
                let highlighted = if nav.moved { hovered } else { current };
                (highlighted, nav.activate && current)
            }
            None => (hovered, false),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::super::popover::Popover;
    use super::*;
    use crate::input::Key;
    use crate::ui::tests::{key, mv, press, release, Harness};

    const ANCHOR: Rect = Rect { min: vec2(100.0, 100.0), max: vec2(180.0, 124.0) };

    /// A popover with rows "A", "B" (disabled) and "C"; records clicked labels.
    fn menu(ui: &mut Ui, picked: &mut Vec<&'static str>) {
        let mut open = true;
        Popover::new("menu").anchor(ANCHOR).width(200.0).open(&mut open).show(ui, |ui| {
            for (label, enabled) in [("A", true), ("B", false), ("C", true)] {
                if ui.menu_item(MenuItem::new(label).enabled(enabled)).clicked {
                    picked.push(label);
                }
            }
        });
    }

    fn warm_up(h: &mut Harness, picked: &mut Vec<&'static str>) {
        for _ in 0..3 {
            h.frame(vec![], |ui| menu(ui, picked));
        }
    }

    #[test]
    fn arrows_and_enter_pick_items_skipping_disabled() {
        let mut h = Harness::new();
        let mut picked = Vec::new();
        warm_up(&mut h, &mut picked);
        h.frame(vec![key(Key::Down)], |ui| menu(ui, &mut picked));
        h.frame(vec![key(Key::Enter)], |ui| menu(ui, &mut picked));
        assert_eq!(picked, ["A"]);
        // The disabled "B" is skipped.
        h.frame(vec![key(Key::Down)], |ui| menu(ui, &mut picked));
        h.frame(vec![key(Key::Enter)], |ui| menu(ui, &mut picked));
        assert_eq!(picked, ["A", "C"]);
        // Down wraps to the first item, Up back to the last.
        h.frame(vec![key(Key::Down), key(Key::Up)], |ui| menu(ui, &mut picked));
        h.frame(vec![key(Key::Enter)], |ui| menu(ui, &mut picked));
        assert_eq!(picked, ["A", "C", "C"]);
    }

    #[test]
    fn hover_moves_the_highlight() {
        let mut h = Harness::new();
        let mut picked = Vec::new();
        warm_up(&mut h, &mut picked);
        // Rows start at y 135 (anchor bottom 124 + gap 4 + border and padding 7): C is the third.
        h.frame(vec![mv(150.0, 135.0 + 75.0)], |ui| menu(ui, &mut picked));
        h.frame(vec![key(Key::Enter)], |ui| menu(ui, &mut picked));
        assert_eq!(picked, ["C"]);
        h.frame(vec![key(Key::Up), key(Key::Up)], |ui| menu(ui, &mut picked));
        h.frame(vec![key(Key::Enter)], |ui| menu(ui, &mut picked));
        assert_eq!(picked, ["C", "C"], "two steps up from C wrap around to C");
    }

    #[test]
    fn disabled_item_never_clicks() {
        let mut h = Harness::new();
        let mut picked = Vec::new();
        warm_up(&mut h, &mut picked);
        let y = 135.0 + 45.0;
        for ev in [mv(150.0, y), press(150.0, y), release(150.0, y)] {
            h.frame(vec![ev], |ui| menu(ui, &mut picked));
        }
        h.frame(vec![key(Key::Enter)], |ui| menu(ui, &mut picked));
        assert!(picked.is_empty());
        // Pointer clicks still reach enabled rows.
        let y = 135.0 + 15.0;
        for ev in [mv(150.0, y), press(150.0, y), release(150.0, y)] {
            h.frame(vec![ev], |ui| menu(ui, &mut picked));
        }
        assert_eq!(picked, ["A"]);
    }

    #[test]
    fn group_toggles_on_header_click() {
        let mut h = Harness::new();
        let mut shown = false;
        let build = |ui: &mut Ui, shown: &mut bool| {
            ui.child(Rect::from_xywh(0.0, 0.0, 300.0, 400.0), |ui| {
                *shown = ui
                    .menu_group("Anthropic", 3, false, |ui| {
                        ui.menu_item(MenuItem::new("opus").mono());
                    })
                    .is_some();
            });
        };
        h.frame(vec![], |ui| build(ui, &mut shown));
        assert!(!shown);
        for ev in [mv(50.0, 14.0), press(50.0, 14.0), release(50.0, 14.0)] {
            h.frame(vec![ev], |ui| build(ui, &mut shown));
        }
        assert!(shown, "a header click opens it");
        for ev in [press(50.0, 14.0), release(50.0, 14.0)] {
            h.frame(vec![ev], |ui| build(ui, &mut shown));
        }
        assert!(!shown, "a second click closes it");
    }
}
