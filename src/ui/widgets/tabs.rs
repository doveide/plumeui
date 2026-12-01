//! Editor-style tab bar: files and terminals with dirty dots and close buttons.

use crate::assets::IconId;
use crate::geom::{vec2, Rect};
use crate::text::FontId;
use crate::ui::{Align, Glyph, Id, Response, Sense, Ui};

/// Space between a tab's edge and its content (the hover background reaches the edge).
const TAB_PAD: f32 = 8.0;
/// Space between two tabs.
const TAB_GAP: f32 = 10.0;
/// Space before the first tab.
const BAR_PAD: f32 = 6.0;
/// Gap between the icon, the label and the detail.
const GAP: f32 = 7.0;
/// Gap before the dirty dot / close button slot.
const SLOT_GAP: f32 = 4.0;
/// Width of the dirty dot / close button slot.
const SLOT: f32 = 12.0;

/// One tab of a [`TabBar`].
#[derive(Clone, Copy, Debug)]
pub struct Tab<'s> {
    /// Text on the tab.
    pub label: &'s str,
    /// Icon before the label.
    pub icon: Option<IconId>,
    /// Faint mono text after the label (e.g. the shell of a terminal tab: "pwsh").
    pub detail: Option<&'s str>,
    /// Unsaved changes: a dot that turns into the close button on hover.
    pub dirty: bool,
    /// Shows a close button on hover (default true).
    pub closable: bool,
}

impl<'s> Tab<'s> {
    /// A closable tab labelled `label`, no icon or detail.
    pub fn new(label: &'s str) -> Tab<'s> {
        Tab { label, icon: None, detail: None, dirty: false, closable: true }
    }
    /// Icon before the label.
    pub fn icon(mut self, icon: IconId) -> Self {
        self.icon = Some(icon);
        self
    }
    /// Faint mono text after the label (e.g. "pwsh").
    pub fn detail(mut self, detail: &'s str) -> Self {
        self.detail = Some(detail);
        self
    }
    /// Unsaved changes: a dot that turns into the close button on hover.
    pub fn dirty(mut self, dirty: bool) -> Self {
        self.dirty = dirty;
        self
    }
    /// Shows a close button on hover (default true).
    pub fn closable(mut self, closable: bool) -> Self {
        self.closable = closable;
        self
    }
}

/// Result of [`TabBar::show`].
#[derive(Clone, Copy, Debug)]
pub struct TabBarResponse {
    /// The whole bar (`changed` when the active tab changed; `double_clicked` on empty
    /// space, e.g. to open a new tab).
    pub response: Response,
    /// Tab clicked this frame (now the active one).
    pub selected: Option<usize>,
    /// Tab whose close button was clicked (not selected; remove it and fix up the active index).
    pub closed: Option<usize>,
    /// Free space right of the tabs, for the app's buttons ("…").
    pub trailing: Rect,
}

/// Row of editor-style tabs ("gutter.rs ●", "settings.rs", "cargo test"): optional icon,
/// label, faint detail, a dirty dot that turns into a close button on hover. The active
/// tab is bright with an accent underline that slides between tabs; the others are muted
/// and light up on hover. Fills the available width at `Style::tab_bar_height`, with a
/// hairline along the bottom.
pub struct TabBar<'t> {
    tabs: &'t [Tab<'t>],
    id: Option<Id>,
    height: Option<f32>,
}

impl<'t> TabBar<'t> {
    /// A bar of `tabs`, left to right.
    pub fn new(tabs: &'t [Tab<'t>]) -> Self {
        TabBar { tabs, id: None, height: None }
    }
    /// Explicit id (keeps hover and underline animations when surrounding widgets change).
    pub fn id(mut self, id: Id) -> Self {
        self.id = Some(id);
        self
    }
    /// Bar height (default `Style::tab_bar_height`).
    pub fn height(mut self, h: f32) -> Self {
        self.height = Some(h);
        self
    }

    /// Shows the bar with `*active` as the active tab; clicking a tab makes it active.
    pub fn show(self, ui: &mut Ui, active: &mut usize) -> TabBarResponse {
        let st = ui.style().clone();
        let id = self.id.unwrap_or_else(|| ui.next_auto_id());
        let h = self.height.unwrap_or(st.tab_bar_height);
        let bar = ui.allocate(vec2(ui.available_width(), h));
        let mut response = ui.interact(bar, id, Sense::CLICK);
        let clip = bar.intersect(&ui.clip_rect());
        let p = ui.painter();
        p.rect(Rect::from_xywh(bar.min.x, bar.max.y - 1.0, bar.width(), 1.0), 0.0, st.border);
        p.push_clip(clip);

        let isz = (st.font_size + 1.0).round();
        let font = st.font_size;
        let detail_size = st.small_size;
        let hover_h = (h - 12.0).max(20.0).min(h);
        let mut selected = None;
        let mut closed = None;
        let mut underline = None;
        let mut x = bar.min.x + BAR_PAD;
        for (i, tab) in self.tabs.iter().enumerate() {
            // Content: [icon] label [detail] [slot].
            let label_w = ui.text_width(tab.label, FontId::UI, font);
            let detail_w = tab.detail.map_or(0.0, |d| GAP + ui.text_width(d, FontId::MONO, detail_size));
            let icon_w = if tab.icon.is_some() { isz + GAP } else { 0.0 };
            let has_slot = tab.dirty || tab.closable;
            let slot_w = if has_slot { SLOT_GAP + SLOT } else { 0.0 };
            let content_w = icon_w + label_w + detail_w + slot_w;
            let r = Rect::from_min_size(vec2(x, bar.min.y), vec2(content_w + 2.0 * TAB_PAD, h));
            x = r.max.x + TAB_GAP;

            let tid = id.with(("tab", i));
            let resp = ui.interact(r, tid, Sense::CLICK);
            let slot = Rect::from_center_size(vec2(r.max.x - TAB_PAD - SLOT * 0.5, r.center().y), vec2(16.0, 16.0));
            let close = if tab.closable { Some(ui.interact(slot, tid.with("close"), Sense::CLICK)) } else { None };
            if close.is_some_and(|c| c.clicked) {
                closed = Some(i);
            } else if resp.clicked {
                selected = Some(i);
                response.changed |= *active != i;
                *active = i;
            }
            let is_active = *active == i;
            let content = Rect::from_min_max(vec2(r.min.x + TAB_PAD, r.min.y), vec2(r.max.x - TAB_PAD, r.max.y));
            if is_active {
                underline = Some(Rect::from_min_max(vec2(content.min.x - 2.0, bar.max.y - 2.0), vec2(content.max.x, bar.max.y)));
            }

            let close_hover = close.is_some_and(|c| c.hovered);
            let hover = ui.anim_bool(tid.with("hover"), resp.hovered || close_hover);
            let sel = ui.anim_bool(tid.with("active"), is_active);
            if hover > 0.0 && !is_active {
                let hr = Rect::from_center_size(r.center(), vec2(r.width(), hover_h));
                ui.painter().rect(hr, st.rounding, st.raised_hover.with_alpha(0.5 * hover));
            }
            let color = st.text_muted.lerp(st.text, (0.6 * hover).max(sel));

            let mut cx = content.min.x;
            if let Some(icon) = tab.icon {
                ui.paint_icon(vec2(cx + isz * 0.5, r.center().y), isz, icon, color);
                cx += icon_w;
            }
            let lr = Rect::from_min_max(vec2(cx, r.min.y), vec2(cx + label_w, r.max.y));
            ui.paint_text(lr, Align::Left, tab.label, FontId::UI, font, color);
            cx += label_w;
            if let Some(detail) = tab.detail {
                let dr = Rect::from_min_max(vec2(cx + GAP, r.min.y), vec2(cx + detail_w, r.max.y));
                ui.paint_text(dr, Align::Left, detail, FontId::MONO, detail_size, st.text_faint);
            }

            // Dirty dot, cross-fading into the close button while the tab is hovered.
            let show_close = if tab.closable { hover } else { 0.0 };
            if tab.dirty && show_close < 1.0 {
                let dot = Rect::from_center_size(slot.center(), vec2(6.0, 6.0));
                ui.painter().rect(dot, 3.0, st.accent.with_alpha(1.0 - show_close));
            }
            if show_close > 0.0 {
                let ch = ui.anim_bool(tid.with("close_hover"), close_hover);
                if ch > 0.0 {
                    ui.painter().rect(slot, 4.0, st.raised_hover.with_alpha(ch));
                }
                let xc = st.text_muted.lerp(st.text, ch).with_alpha(show_close);
                ui.paint_glyph(Glyph::Close, slot.center(), 14.0, xc);
            }
        }

        if let Some(target) = underline {
            let u = ui.animate_id(id.with("underline"), target, st.motion_spring);
            ui.painter().rect(u, 1.0, st.accent);
        }
        ui.painter().pop_clip();

        let trailing = Rect::from_min_max(vec2((x - TAB_GAP).min(bar.max.x), bar.min.y), bar.max);
        TabBarResponse { response, selected, closed, trailing }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::input::{Event, FrameOutput};
    use crate::paint::Command;
    use crate::ui::tests::{mv, press, release, Harness};
    use crate::ui::TextMeasure;

    fn show(h: &mut Harness, tabs: &[Tab], events: Vec<Event>, active: &mut usize) -> (FrameOutput, TabBarResponse) {
        let mut r = None;
        let out = h.frame(events, |ui| r = Some(TabBar::new(tabs).show(ui, active)));
        (out, r.unwrap())
    }

    /// Top-left of the painted `text`.
    fn text_pos(out: &FrameOutput, text: &str) -> crate::geom::Vec2 {
        let list = &out.draw_list;
        list.commands
            .iter()
            .find_map(|c| match c {
                Command::Text(t) if list.text_of(t) == text => Some(t.pos),
                _ => None,
            })
            .unwrap_or_else(|| panic!("{text:?} not painted"))
    }

    #[test]
    fn click_selects_and_close_reports_without_selecting() {
        let mut h = Harness::new();
        let tabs = [Tab::new("gutter.rs").dirty(true), Tab::new("settings.rs"), Tab::new("cargo test").detail("pwsh")];
        let mut active = 0;
        let (out, _) = show(&mut h, &tabs, vec![], &mut active);
        let s = text_pos(&out, "settings.rs") + vec2(10.0, 5.0);

        let mut selected = None;
        let mut changed = false;
        for ev in [mv(s.x, s.y), press(s.x, s.y), release(s.x, s.y)] {
            let (_, r) = show(&mut h, &tabs, vec![ev], &mut active);
            selected = selected.or(r.selected);
            changed |= r.response.changed;
        }
        assert_eq!(active, 1);
        assert_eq!(selected, Some(1));
        assert!(changed);

        // The close button sits at the right end of the first tab (where its dirty dot is).
        let (out, _) = show(&mut h, &tabs, vec![], &mut active);
        let label = text_pos(&out, "gutter.rs");
        let w = h.fonts.measure("gutter.rs", FontId::UI, h.ctx.style().font_size).x;
        let c = vec2(label.x + w + SLOT_GAP + SLOT * 0.5, label.y + 5.0);
        let mut closed = None;
        for ev in [mv(c.x, c.y), press(c.x, c.y), release(c.x, c.y)] {
            let (_, r) = show(&mut h, &tabs, vec![ev], &mut active);
            closed = closed.or(r.closed);
            assert_eq!(r.selected, None);
        }
        assert_eq!(closed, Some(0));
        assert_eq!(active, 1, "closing doesn't select");
    }
}
