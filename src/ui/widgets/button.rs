//! Buttons: default, primary, toolbar, outline and link, in two sizes, with optional
//! leading icons and trailing chevrons; and square icon buttons.

use crate::assets::IconId;
use crate::geom::{vec2, Color, Rect};
use crate::input::CursorIcon;
use crate::paint::Transform;
use crate::text::FontId;
use crate::ui::{Align, Glyph, Response, Sense, Ui};

/// Look of a [`Button`] (and of [`Ui::button_kind`]).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ButtonKind {
    /// Raised, bordered.
    Default,
    /// Accent-filled call to action ("Done").
    Primary,
    /// Flat until hovered (toolbars).
    Toolbar,
    /// Transparent with a 1px border ("Compact now").
    Outline,
    /// Bare text that brightens when hovered ("Details ›", "Watch ›").
    Link,
}

/// Look of [`Ui::icon_button`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum IconButtonKind {
    /// Transparent until hovered (header actions).
    Ghost,
    /// Quietly filled (the composer's mic and attach buttons).
    Subtle,
    /// Accent-filled with a dark icon (send ↑, stop ■).
    Filled,
}

/// A button configured with a builder: `ui.button_with(Button::new("Details").kind(ButtonKind::Link).chevron())`.
#[derive(Clone, Copy, Debug)]
pub struct Button<'t> {
    text: &'t str,
    kind: ButtonKind,
    icon: Option<IconId>,
    trailing: Option<Glyph>,
    small: bool,
    enabled: bool,
}

impl<'t> Button<'t> {
    /// A [`ButtonKind::Default`] button labelled `text`, normal size, enabled.
    pub fn new(text: &'t str) -> Button<'t> {
        Button { text, kind: ButtonKind::Default, icon: None, trailing: None, small: false, enabled: true }
    }
    /// Look of the button. Default [`ButtonKind::Default`].
    pub fn kind(mut self, kind: ButtonKind) -> Self {
        self.kind = kind;
        self
    }
    /// Leading icon. With an empty text the button is a square icon-only button.
    pub fn icon(mut self, icon: IconId) -> Self {
        self.icon = Some(icon);
        self
    }
    /// Trailing "›" (links that open something: "Details ›").
    pub fn chevron(self) -> Self {
        self.trailing(Glyph::ChevronRight)
    }
    /// Trailing built-in glyph (e.g. [`Glyph::ChevronDown`] for a menu button).
    pub fn trailing(mut self, glyph: Glyph) -> Self {
        self.trailing = Some(glyph);
        self
    }
    /// Compact size for dense rows ("Send now" in a queued message).
    pub fn small(mut self) -> Self {
        self.small = true;
        self
    }
    /// A disabled button is dimmed and doesn't react to the pointer.
    pub fn enabled(mut self, enabled: bool) -> Self {
        self.enabled = enabled;
        self
    }
    /// Lays out and paints the button (same as [`Ui::button_with`]).
    pub fn show(self, ui: &mut Ui) -> Response {
        ui.button_with(self)
    }
}

/// Gap between a button's icon, label and trailing glyph.
const GAP: f32 = 6.0;
/// Opacity of disabled buttons.
const DISABLED_OPACITY: f32 = 0.4;

impl<'a> Ui<'a> {
    /// Default raised, bordered button.
    pub fn button(&mut self, text: &str) -> Response {
        self.button_with(Button::new(text))
    }
    /// Accent-filled button.
    pub fn primary_button(&mut self, text: &str) -> Response {
        self.button_with(Button::new(text).kind(ButtonKind::Primary))
    }
    /// Flat button that only shows a background when hovered.
    pub fn toolbar_button(&mut self, text: &str) -> Response {
        self.button_with(Button::new(text).kind(ButtonKind::Toolbar))
    }
    /// Button with a leading icon. An empty `text` makes a square icon-only button.
    pub fn button_icon(&mut self, icon: IconId, text: &str) -> Response {
        self.button_with(Button::new(text).icon(icon))
    }
    /// Accent-filled button with a leading icon.
    pub fn primary_button_icon(&mut self, icon: IconId, text: &str) -> Response {
        self.button_with(Button::new(text).kind(ButtonKind::Primary).icon(icon))
    }
    /// Flat toolbar button with a leading icon (icon-only when `text` is empty).
    pub fn toolbar_button_icon(&mut self, icon: IconId, text: &str) -> Response {
        self.button_with(Button::new(text).kind(ButtonKind::Toolbar).icon(icon))
    }

    /// Button of the given [`ButtonKind`].
    pub fn button_kind(&mut self, text: &str, kind: ButtonKind) -> Response {
        self.button_with(Button::new(text).kind(kind))
    }

    /// A button from a [`Button`] builder (kind, icon, trailing chevron, size).
    pub fn button_with(&mut self, b: Button) -> Response {
        let st = self.style().clone();
        let (height, size, icon_size, pad, rounding) = if b.small {
            ((st.interact_height * 0.8).round(), st.small_size, 12.0, (st.button_padding * 0.75).round(), st.rounding - 1.0)
        } else {
            (st.interact_height, st.font_size, self.icon_size(), st.button_padding, st.rounding)
        };
        let pad = match b.kind {
            ButtonKind::Toolbar => pad * 0.66,
            ButtonKind::Link => 4.0,
            _ => pad,
        };
        let glyph_size = (size * 0.9).round();
        let tw = if b.text.is_empty() { 0.0 } else { self.text_width(b.text, FontId::UI, size) };
        // Content: [icon] [text] [glyph], with GAP between the parts that are present.
        let mut content = tw;
        if b.icon.is_some() {
            content += icon_size + if b.text.is_empty() { 0.0 } else { GAP };
        }
        if b.trailing.is_some() {
            content += glyph_size + if content > 0.0 { GAP * 0.5 } else { 0.0 };
        }
        let w = if b.text.is_empty() && b.trailing.is_none() { height } else { content + 2.0 * pad };
        let rect = self.allocate(vec2(w, height));
        let id = self.next_auto_id();
        let sense = if b.enabled { Sense::CLICK } else { Sense::HOVER };
        let mut resp = self.interact(rect, id, sense);
        if !b.enabled {
            resp.hovered = false;
        }
        let hover = self.anim_bool(id.with("hover"), resp.hovered);
        let down = self.anim_bool(id.with("down"), self.is_active(id) && resp.hovered);
        if resp.hovered && b.kind == ButtonKind::Link {
            self.set_cursor(CursorIcon::Pointer);
        }

        let (fill, border, text_color) = match b.kind {
            ButtonKind::Default => (
                st.raised.lerp(st.raised_hover, hover).lerp(st.raised_active, down),
                st.border_strong,
                st.text,
            ),
            ButtonKind::Primary => (
                st.accent.lerp(st.accent_hover, hover).lerp(st.accent.lerp(Color::BLACK, 0.12), down),
                Color::TRANSPARENT,
                st.on_accent,
            ),
            ButtonKind::Toolbar => (
                st.raised_hover.with_alpha(hover * (1.0 - 0.4 * down)),
                Color::TRANSPARENT,
                st.text_muted.lerp(st.text, hover),
            ),
            ButtonKind::Outline => (
                st.raised_hover.with_alpha(hover * (1.0 - 0.4 * down)),
                st.border_strong.lerp(st.text_faint, hover * 0.5),
                st.text,
            ),
            ButtonKind::Link => (Color::TRANSPARENT, Color::TRANSPARENT, st.text_muted.lerp(st.text, hover)),
        };
        // Pressed buttons shrink a little; disabled ones fade back.
        let pressed = down > 0.0;
        if pressed {
            self.painter().push_transform(Transform::scale_around(rect.center(), 1.0 - 0.03 * down));
        }
        if !b.enabled {
            self.painter().push_opacity(DISABLED_OPACITY);
        }
        let border_w = if border.a > 0.0 { 1.0 } else { 0.0 };
        if fill.a > 0.0 || border_w > 0.0 {
            self.painter().rect_bordered(rect, rounding, fill, border_w, border);
        }
        let cy = rect.center().y;
        let mut x = (rect.center().x - content * 0.5).round();
        if let Some(icon) = b.icon {
            self.paint_icon(vec2(x + icon_size * 0.5, cy), icon_size, icon, text_color);
            x += icon_size + if b.text.is_empty() { 0.0 } else { GAP };
        }
        if !b.text.is_empty() {
            // `x` was rounded to a whole pixel: allow that much slack before truncating.
            let tr = Rect::from_min_max(vec2(x, rect.min.y), vec2(rect.max.x - pad + 1.0, rect.max.y));
            if tw <= tr.width() {
                self.paint_text(tr, Align::Left, b.text, FontId::UI, size, text_color);
            } else {
                self.paint_text_truncated(tr, Align::Left, b.text, FontId::UI, size, text_color);
            }
            x += tw;
        }
        if let Some(glyph) = b.trailing {
            if b.icon.is_some() || !b.text.is_empty() {
                x += GAP * 0.5;
            }
            // A hovered link's chevron nudges forward.
            let nudge = if b.kind == ButtonKind::Link { 1.5 * hover } else { 0.0 };
            self.paint_glyph(glyph, vec2(x + glyph_size * 0.5 + nudge, cy), glyph_size, text_color);
        }
        if !b.enabled {
            self.painter().pop_opacity();
        }
        if pressed {
            self.painter().pop_transform();
        }
        resp
    }

    /// Square icon-only button (`interact_height` wide): send, stop, mic, close.
    pub fn icon_button(&mut self, icon: IconId, kind: IconButtonKind) -> Response {
        let st = self.style().clone();
        let side = st.interact_height;
        let rect = self.allocate(vec2(side, side));
        let id = self.next_auto_id();
        let resp = self.interact(rect, id, Sense::CLICK);
        let hover = self.anim_bool(id.with("hover"), resp.hovered);
        let down = self.anim_bool(id.with("down"), self.is_active(id) && resp.hovered);

        let (fill, icon_color) = match kind {
            IconButtonKind::Ghost => (st.raised_hover.with_alpha(hover * (1.0 - 0.4 * down)), st.text_muted.lerp(st.text, hover)),
            IconButtonKind::Subtle => (
                st.raised_hover.lerp(st.border_strong, 0.6 * hover).lerp(st.raised_active, down),
                st.text_muted.lerp(st.text, 0.5 + 0.5 * hover),
            ),
            IconButtonKind::Filled => (
                st.accent.lerp(st.accent_hover, hover).lerp(st.accent.lerp(Color::BLACK, 0.12), down),
                st.on_accent,
            ),
        };
        // Small targets shrink a bit more than text buttons to read as pressed.
        let pressed = down > 0.0;
        if pressed {
            self.painter().push_transform(Transform::scale_around(rect.center(), 1.0 - 0.06 * down));
        }
        if fill.a > 0.0 {
            self.painter().rect(rect, st.rounding, fill);
        }
        self.paint_icon(rect.center(), (side * 0.5).round(), icon, icon_color);
        if pressed {
            self.painter().pop_transform();
        }
        resp
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ui::tests::{mv, press, release, Harness};

    fn click(h: &mut Harness, x: f32, y: f32, build: &mut dyn FnMut(&mut Ui)) {
        for ev in [mv(x, y), press(x, y), release(x, y)] {
            h.frame(vec![ev], |ui| build(ui));
        }
    }

    #[test]
    fn every_button_kind_clicks() {
        let kinds = [ButtonKind::Default, ButtonKind::Primary, ButtonKind::Toolbar, ButtonKind::Outline, ButtonKind::Link];
        for kind in kinds {
            for small in [false, true] {
                let mut h = Harness::new();
                let mut clicks = 0;
                let mut build = |ui: &mut Ui| {
                    let mut b = Button::new("Details").kind(kind).chevron();
                    if small {
                        b = b.small();
                    }
                    if b.show(ui).clicked {
                        clicks += 1;
                    }
                };
                h.frame(vec![], |ui| build(ui));
                click(&mut h, 10.0, 10.0, &mut build);
                drop(build);
                assert_eq!(clicks, 1, "{kind:?} small={small}");
            }
        }
    }

    #[test]
    fn disabled_button_ignores_clicks() {
        let mut h = Harness::new();
        let mut clicks = 0;
        let mut build = |ui: &mut Ui| {
            if ui.button_with(Button::new("Compact now").kind(ButtonKind::Outline).enabled(false)).clicked {
                clicks += 1;
            }
        };
        h.frame(vec![], |ui| build(ui));
        click(&mut h, 10.0, 10.0, &mut build);
        drop(build);
        assert_eq!(clicks, 0);
    }

    #[test]
    fn every_icon_button_kind_clicks() {
        for kind in [IconButtonKind::Ghost, IconButtonKind::Subtle, IconButtonKind::Filled] {
            let mut h = Harness::new();
            let mut clicks = 0;
            let mut build = |ui: &mut Ui| {
                ui.child(Rect::from_xywh(100.0, 100.0, 200.0, 40.0), |ui| {
                    if ui.icon_button(IconId(0), kind).clicked {
                        clicks += 1;
                    }
                });
            };
            h.frame(vec![], |ui| build(ui));
            // Outside the square: nothing.
            click(&mut h, 150.0, 110.0, &mut build);
            click(&mut h, 110.0, 110.0, &mut build);
            drop(build);
            assert_eq!(clicks, 1, "{kind:?}");
        }
    }
}
