//! Usage meters: a segmented bar ([`Meter`]), legend rows that explain it
//! ([`LegendRow`], [`Ui::legend_note`]), the compact usage pill of a composer
//! ([`UsagePill`]), and the count / percent formatting they share.

use std::fmt::{self, Write as _};
use std::sync::LazyLock;

use crate::anim::{Easing, Keyframes, Repeat};
use crate::geom::{vec2, Color, Rect};
use crate::paint::{Corners, Fill, Stops};
use crate::text::FontId;
use crate::ui::{Align, Id, Response, Sense, Style, Ui};

// --- Number formatting ------------------------------------------------------

/// Writes a token-style count: `179`, `8.2K`, `274K`, `1M` (one decimal below 10 of a
/// unit, dropped when it is `.0`; whole units above).
pub fn write_count(out: &mut impl fmt::Write, n: u64) -> fmt::Result {
    if n < 1000 {
        return write!(out, "{n}");
    }
    const UNITS: [(u64, char); 3] = [(1_000, 'K'), (1_000_000, 'M'), (1_000_000_000, 'B')];
    for (i, &(div, suffix)) in UNITS.iter().enumerate() {
        let last = i + 1 == UNITS.len();
        let (n, div) = (n as u128, div as u128);
        let tenths = (n * 10 + div / 2) / div;
        if tenths < 100 {
            let (whole, frac) = (tenths / 10, tenths % 10);
            return if frac == 0 { write!(out, "{whole}{suffix}") } else { write!(out, "{whole}.{frac}{suffix}") };
        }
        let whole = (n + div / 2) / div;
        // 999.6K reads better as 1M.
        if whole < 1000 || last {
            return write!(out, "{whole}{suffix}");
        }
    }
    Ok(())
}

/// [`write_count`] into a new string: `format_count(274_000) == "274K"`.
pub fn format_count(n: u64) -> String {
    let mut s = String::new();
    let _ = write_count(&mut s, n);
    s
}

/// Writes `fraction` (0..=1) as a percentage with `decimals` decimals: `2.7%`, `18.9%`.
/// Exactly zero is `0%`; anything that would round to zero is `<0.1%` (`<1%` with no
/// decimals), so a small but present share never reads as empty.
pub fn write_percent(out: &mut impl fmt::Write, fraction: f32, decimals: usize) -> fmt::Result {
    let pct = if fraction.is_finite() { (fraction as f64 * 100.0).max(0.0) } else { 0.0 };
    if pct == 0.0 {
        return out.write_str("0%");
    }
    let decimals = decimals.min(3);
    let scale = 10f64.powi(decimals as i32);
    let rounded = (pct * scale).round();
    if rounded == 0.0 {
        return write!(out, "<{:.*}%", decimals, 1.0 / scale);
    }
    write!(out, "{:.*}%", decimals, rounded / scale)
}

/// [`write_percent`] with one decimal into a new string: `format_percent(0.189) == "18.9%"`.
pub fn format_percent(fraction: f32) -> String {
    let mut s = String::new();
    let _ = write_percent(&mut s, fraction, 1);
    s
}

/// Fixed-capacity string on the stack, so widgets can format numbers every frame without
/// allocating. Writes that don't fit fail whole (the contents stay valid UTF-8).
struct StackStr<const N: usize> {
    buf: [u8; N],
    len: usize,
}

impl<const N: usize> StackStr<N> {
    fn new() -> Self {
        StackStr { buf: [0; N], len: 0 }
    }
    fn as_str(&self) -> &str {
        std::str::from_utf8(&self.buf[..self.len]).unwrap_or("")
    }
}

impl<const N: usize> fmt::Write for StackStr<N> {
    fn write_str(&mut self, s: &str) -> fmt::Result {
        let end = self.len + s.len();
        if end > N {
            return Err(fmt::Error);
        }
        self.buf[self.len..end].copy_from_slice(s.as_bytes());
        self.len = end;
        Ok(())
    }
}

/// `count · percent of total`, e.g. `27K · 2.7%`.
fn write_share(out: &mut impl fmt::Write, count: u64, total: u64) -> fmt::Result {
    write_count(out, count)?;
    out.write_str(" · ")?;
    let fraction = if total == 0 { 0.0 } else { (count as f64 / total as f64) as f32 };
    write_percent(out, fraction, 1)
}

// --- Meter ------------------------------------------------------------------

/// Width of a [`Meter`] in horizontal layouts when none is given.
const DEFAULT_METER_WIDTH: f32 = 120.0;
/// Width of threshold markers.
const MARKER_WIDTH: f32 = 1.5;
/// Width of the indeterminate sweep, as a fraction of the bar.
const SWEEP_WIDTH: f32 = 0.45;

/// Start of the indeterminate sweep along the bar (fraction), looping. It starts and
/// rests fully off the bar's left end, so at `Pace::Fast` (keyframes rest on the first
/// frame) no frozen highlight is left behind.
static SWEEP: LazyLock<Keyframes<f32>> = LazyLock::new(|| Keyframes {
    frames: vec![(0.0, -SWEEP_WIDTH, Easing::Linear), (1.3, 1.0, Easing::EASE_IN_OUT), (1.7, 1.0, Easing::Linear)],
    repeat: Repeat::Loop,
});

/// Default track of meters: an opaque groove between `raised` and `border_strong`.
fn meter_track(st: &Style) -> Color {
    st.raised.lerp(st.border_strong, 0.5)
}

/// Horizontal usage bar: a rounded track with stacked segments (`(fraction, color)`,
/// laid left to right and separated by 1px gaps), optional threshold markers, and an
/// indeterminate mode (a soft light sweeping along the bar, e.g. while compacting).
/// Segment widths animate at the style's pace when values change.
///
/// A segment with a transparent color is a spacer: it pushes later segments right
/// (e.g. a reserved zone at the end of the bar).
///
/// ```
/// # use plumeui::ui::{Meter, Ui};
/// # fn f(ui: &mut Ui) {
/// let st = ui.style();
/// let used = [(0.027, Meter::shade(st, 0.95)), (0.189, Meter::shade(st, 0.32))];
/// let marks = [(0.85, st.warning)];
/// Meter::new(&used).markers(&marks).show(ui);
/// # }
/// ```
pub struct Meter<'s> {
    segments: &'s [(f32, Color)],
    markers: &'s [(f32, Color)],
    height: f32,
    width: Option<f32>,
    track: Option<Color>,
    gap: f32,
    rounded_fill: bool,
    indeterminate: bool,
    id: Option<Id>,
}

impl<'s> Meter<'s> {
    /// A bar of `segments` (`(fraction, color)`, left to right), 6 thick.
    pub fn new(segments: &'s [(f32, Color)]) -> Meter<'s> {
        Meter {
            segments,
            markers: &[],
            height: 6.0,
            width: None,
            track: None,
            gap: 1.0,
            rounded_fill: false,
            indeterminate: false,
            id: None,
        }
    }
    /// Thin vertical ticks at fractions of the bar (thresholds such as auto-compact).
    pub fn markers(mut self, markers: &'s [(f32, Color)]) -> Self {
        self.markers = markers;
        self
    }
    /// Bar thickness (default 6).
    pub fn height(mut self, height: f32) -> Self {
        self.height = height;
        self
    }
    /// Bar length. Defaults to the available width in vertical layouts.
    pub fn width(mut self, width: f32) -> Self {
        self.width = Some(width);
        self
    }
    /// Track (empty part) color; defaults to an opaque groove derived from the style.
    pub fn track(mut self, color: Color) -> Self {
        self.track = Some(color);
        self
    }
    /// Space between adjacent segments (default 1).
    pub fn gap(mut self, gap: f32) -> Self {
        self.gap = gap;
        self
    }
    /// Rounds both ends of every segment (progress-bar look for single-value bars);
    /// otherwise only the bar's outer ends are round.
    pub fn rounded_fill(mut self, on: bool) -> Self {
        self.rounded_fill = on;
        self
    }
    /// Shows a looping light sweep over the bar (work in progress of unknown length).
    pub fn indeterminate(mut self, on: bool) -> Self {
        self.indeterminate = on;
        self
    }
    /// Stable id for the segment animations (default: the next automatic id).
    pub fn id(mut self, id: Id) -> Self {
        self.id = Some(id);
        self
    }

    /// `strength` (0..=1) of the accent over the default track: the opaque equivalent of
    /// a translucent accent segment, for graded segments and their legend swatches.
    pub fn shade(style: &Style, strength: f32) -> Color {
        meter_track(style).lerp(style.accent, strength.clamp(0.0, 1.0))
    }

    /// Allocates the bar and paints it. The response senses hover (for detail popovers).
    pub fn show(self, ui: &mut Ui) -> Response {
        let w = self.width.unwrap_or_else(|| if ui.is_vertical() { ui.available_width() } else { DEFAULT_METER_WIDTH });
        let rect = ui.allocate(vec2(w, self.height));
        let id = self.id.unwrap_or_else(|| ui.next_auto_id());
        let resp = ui.interact(rect, id, Sense::HOVER);
        self.paint(ui, id, rect);
        resp
    }

    /// Paints the bar in `rect`; animations are keyed under `id`.
    fn paint(&self, ui: &mut Ui, id: Id, rect: Rect) {
        let st = ui.style();
        let track = self.track.unwrap_or_else(|| meter_track(st));
        let (motion, light) = (st.motion, st.text);
        let s = ui.ctx.input.scale_factor.max(1e-3);
        let snap = |x: f32| (x * s).round() / s;
        let radius = (rect.height() * 0.5).min(rect.width() * 0.5);
        ui.painter().rect(rect, radius, track);

        // Corners of a piece of the bar: round where it meets the bar's ends (or all
        // around with `rounded_fill`), never more than the piece can hold.
        let corners = |piece: Rect, all: bool| {
            let w = piece.width();
            if all {
                return Corners::all(radius.min(w * 0.5));
            }
            let l = if piece.min.x <= rect.min.x + 0.01 { radius.min(w) } else { 0.0 };
            let r = if piece.max.x >= rect.max.x - 0.01 { radius.min(w) } else { 0.0 };
            Corners([l, r, r, l])
        };

        let mut start = 0.0f32;
        let last = self.segments.len().saturating_sub(1);
        for (i, &(fraction, color)) in self.segments.iter().enumerate() {
            let f = ui.animate_id(id.with(("seg", i)), fraction.clamp(0.0, 1.0), motion).max(0.0);
            let end = (start + f).min(1.0);
            let x0 = snap(rect.min.x + start * rect.width());
            let mut x1 = snap(rect.min.x + end * rect.width());
            start = end;
            if i < last && x1 < rect.max.x - 0.01 {
                x1 -= self.gap;
            }
            if x1 - x0 < 0.5 || color.a <= 0.0 {
                continue;
            }
            let piece = Rect::from_min_max(vec2(x0, rect.min.y), vec2(x1, rect.max.y));
            ui.painter().rect(piece, corners(piece, self.rounded_fill), color);
        }

        if self.indeterminate {
            let pos = ui.keyframes(id.with("sweep"), &*SWEEP);
            let x0 = rect.min.x + pos * rect.width();
            let blob = Rect::from_min_max(vec2(x0, rect.min.y), vec2(x0 + SWEEP_WIDTH * rect.width(), rect.max.y));
            let piece = blob.intersect(&rect);
            if piece.width() > 0.5 {
                let (clear, glow) = (light.with_alpha(0.0), light.with_alpha(0.4));
                let cy = rect.center().y;
                let fill = Fill::Linear {
                    from: vec2(blob.min.x, cy),
                    to: vec2(blob.max.x, cy),
                    stops: Stops::new(&[(0.0, clear), (0.5, glow), (1.0, clear)]),
                };
                ui.painter().rect(piece, corners(piece, false), fill);
            }
        }

        let mw = MARKER_WIDTH.max(1.0 / s);
        for &(fraction, color) in self.markers {
            let x = snap(rect.min.x + fraction.clamp(0.0, 1.0) * rect.width() - mw * 0.5);
            let tick = Rect::from_min_max(vec2(x, rect.min.y), vec2(x + mw, rect.max.y)).intersect(&rect);
            if tick.width() > 0.0 {
                ui.painter().rect(tick, 0.0, color);
            }
        }
    }
}

// --- Legend -----------------------------------------------------------------

/// Swatch at the start of a [`LegendRow`].
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Swatch {
    /// No swatch (sub-rows).
    None,
    /// A filled square in the color of its meter segment.
    Fill(Color),
    /// An outlined, empty square: the unused part of the meter ("Free").
    Hollow,
}

/// Size of legend swatches.
const SWATCH_SIZE: f32 = 8.0;
/// Width of one legend indent step: a swatch plus the gap after it, so sub-rows line
/// up with their parent's label.
const LEGEND_SLOT: f32 = SWATCH_SIZE + 8.0;
/// Default height of legend rows.
const LEGEND_ROW_HEIGHT: f32 = 22.0;
/// Height of [`Ui::legend_note`] lines.
const LEGEND_NOTE_HEIGHT: f32 = 18.0;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Tone {
    Normal,
    Strong,
    Muted,
}

#[derive(Clone, Copy, Debug)]
enum LegendValue<'t> {
    None,
    Text(&'t str),
    Share(u64, u64),
}

/// One row of a meter's legend: swatch, label, and a right-aligned mono value such as
/// `27K · 2.7%`. Sub-rows indent under their parent's label; rows with nothing in them
/// can be dimmed.
///
/// ```
/// # use plumeui::ui::{LegendRow, Meter, Swatch, Ui};
/// # fn f(ui: &mut Ui) {
/// let setup = Meter::shade(ui.style(), 0.95);
/// LegendRow::new("Setup").swatch(Swatch::Fill(setup)).share(27_000, 1_000_000).strong().show(ui);
/// LegendRow::new("Skills").level(1).share(179, 1_000_000).show(ui);
/// LegendRow::new("Custom tools").level(1).share(0, 1_000_000).dimmed(true).show(ui);
/// # }
/// ```
pub struct LegendRow<'t> {
    label: &'t str,
    swatch: Swatch,
    value: LegendValue<'t>,
    level: u8,
    tone: Tone,
    dimmed: bool,
    height: f32,
}

impl<'t> LegendRow<'t> {
    /// A row labelled `label`: no swatch or value, indent level 0.
    pub fn new(label: &'t str) -> LegendRow<'t> {
        LegendRow {
            label,
            swatch: Swatch::None,
            value: LegendValue::None,
            level: 0,
            tone: Tone::Normal,
            dimmed: false,
            height: LEGEND_ROW_HEIGHT,
        }
    }
    /// Swatch before the label (default [`Swatch::None`]).
    pub fn swatch(mut self, swatch: Swatch) -> Self {
        self.swatch = swatch;
        self
    }
    /// Right-aligned value text, as is.
    pub fn value(mut self, value: &'t str) -> Self {
        self.value = LegendValue::Text(value);
        self
    }
    /// Right-aligned `count · share of total` (`27K · 2.7%`), formatted without allocating.
    pub fn share(mut self, count: u64, total: u64) -> Self {
        self.value = LegendValue::Share(count, total);
        self
    }
    /// Indent level: 1 lines the label up under a level-0 row's label, 2 one step further.
    pub fn level(mut self, level: u8) -> Self {
        self.level = level;
        self
    }
    /// Group header: brighter label and value.
    pub fn strong(mut self) -> Self {
        self.tone = Tone::Strong;
        self
    }
    /// Secondary information (e.g. "576K left before auto-compact"): muted label.
    pub fn muted(mut self) -> Self {
        self.tone = Tone::Muted;
        self
    }
    /// Faint label and value, for rows that are empty (zero usage).
    pub fn dimmed(mut self, dimmed: bool) -> Self {
        self.dimmed = dimmed;
        self
    }
    /// Row height (default 22).
    pub fn height(mut self, height: f32) -> Self {
        self.height = height;
        self
    }

    /// Fills the available width in vertical layouts. The response senses hover.
    pub fn show(self, ui: &mut Ui) -> Response {
        let st = ui.style();
        let secondary = st.text_secondary;
        let (label_color, value_color) = match (self.dimmed, self.tone) {
            (true, _) => (st.text_faint, st.text_faint),
            (false, Tone::Strong) => (st.text, secondary),
            (false, Tone::Normal) => (secondary, st.text_muted),
            (false, Tone::Muted) => (st.text_muted, st.text_muted),
        };
        let label_size = if self.tone == Tone::Strong { st.font_size } else { st.font_size - 0.5 };
        let value_size = st.mono_size - 1.0;
        let (faint, hollow_fill, hollow_border) = (st.text_faint, meter_track(st), st.border_strong.lerp(st.text_muted, 0.25));

        let mut value = StackStr::<48>::new();
        let value: &str = match self.value {
            LegendValue::None => "",
            LegendValue::Text(t) => t,
            LegendValue::Share(count, total) => {
                let _ = write_share(&mut value, count, total);
                value.as_str()
            }
        };

        let has_swatch = self.swatch != Swatch::None;
        let label_x = LEGEND_SLOT * (self.level as f32 + if has_swatch { 1.0 } else { 0.0 });
        let label_w = ui.text_width(self.label, FontId::UI, label_size);
        let value_w = if value.is_empty() { 0.0 } else { ui.text_width(value, FontId::MONO, value_size) };
        let w = if ui.is_vertical() { ui.available_width() } else { label_x + label_w + 16.0 + value_w };
        let rect = ui.allocate(vec2(w, self.height));
        let id = ui.next_auto_id();
        let resp = ui.interact(rect, id, Sense::HOVER);

        let cy = rect.center().y;
        if has_swatch {
            let x = rect.min.x + LEGEND_SLOT * self.level as f32;
            let sw = ui.icon_rect(vec2(x + SWATCH_SIZE * 0.5, cy), SWATCH_SIZE);
            match self.swatch {
                Swatch::Fill(c) => {
                    let c = if self.dimmed { c.lerp(faint, 0.5) } else { c };
                    ui.painter().rect(sw, 2.0, c);
                }
                Swatch::Hollow => ui.painter().rect_bordered(sw, 2.0, hollow_fill, 1.0, hollow_border),
                Swatch::None => {}
            }
        }
        if !value.is_empty() {
            ui.paint_text(rect, Align::Right, value, FontId::MONO, value_size, value_color);
        }
        let value_gap = if value.is_empty() { 0.0 } else { value_w + 12.0 };
        let label_rect = Rect::from_min_max(vec2(rect.min.x + label_x, rect.min.y), vec2(rect.max.x - value_gap, rect.max.y));
        ui.paint_text_truncated(label_rect, Align::Left, self.label, FontId::UI, label_size, label_color);
        resp
    }
}

impl<'a> Ui<'a> {
    /// A legend row: swatch, label and right-aligned value (see [`LegendRow`] for
    /// indented, strong, muted and dimmed rows).
    pub fn legend_row(&mut self, swatch: Swatch, label: &str, value: &str) -> Response {
        LegendRow::new(label).swatch(swatch).value(value).show(self)
    }

    /// Faint footnote under a legend, aligned with the labels
    /// ("write 62K · eval 36K · read 33K · 4 more"). Cut with "…" when too long.
    pub fn legend_note(&mut self, text: &str) -> Response {
        let st = self.style();
        let (size, color) = (st.small_size, st.text_faint);
        let w = if self.is_vertical() { self.available_width() } else { LEGEND_SLOT + self.text_width(text, FontId::UI, size) };
        let rect = self.allocate(vec2(w, LEGEND_NOTE_HEIGHT));
        let id = self.next_auto_id();
        let resp = self.interact(rect, id, Sense::HOVER);
        let text_rect = Rect::from_min_max(vec2(rect.min.x + LEGEND_SLOT, rect.min.y), rect.max);
        self.paint_text_truncated(text_rect, Align::Left, text, FontId::UI, size, color);
        resp
    }
}

// --- Usage pill -------------------------------------------------------------

/// Which part of a [`UsagePill`] was clicked.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum UsagePillPart {
    /// Anywhere but the action (open the usage details).
    Pill,
    /// The "Compact" action, offered only from the danger threshold on.
    Compact,
}

/// Result of [`UsagePill::show`].
#[derive(Clone, Copy, Debug)]
pub struct UsagePillResponse {
    /// The whole pill (hovered while the pointer is anywhere on it, e.g. to show details).
    pub response: Response,
    /// The part clicked this frame, if any.
    pub clicked: Option<UsagePillPart>,
}

/// Length of the pill's mini bar.
const PILL_BAR_WIDTH: f32 = 28.0;
const PILL_BAR_HEIGHT: f32 = 4.0;
const PILL_HEIGHT: f32 = 26.0;
const PILL_PAD: f32 = 8.0;
const PILL_GAP: f32 = 7.0;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Level {
    Normal,
    Warn,
    Danger,
}

/// Compact context/usage meter for a composer bar: a mini bar that stays quiet until it
/// matters. Below the warn threshold it is just the bar (a background on hover); from
/// the warn threshold the bar turns amber and shows the percentage; from the danger
/// threshold the pill turns red and offers a "Compact" action; while compacting the bar
/// sweeps and reads "compacting…".
///
/// ```
/// # use plumeui::ui::{UsagePill, UsagePillPart, Ui};
/// # fn f(ui: &mut Ui, used: f32, compacting: bool) {
/// let pill = UsagePill::new(used).compacting(compacting).show(ui);
/// match pill.clicked {
///     Some(UsagePillPart::Compact) => { /* start compacting */ }
///     Some(UsagePillPart::Pill) => { /* open the details */ }
///     None => {}
/// }
/// # }
/// ```
pub struct UsagePill<'t> {
    fraction: f32,
    warn: f32,
    danger: f32,
    compacting: bool,
    action: &'t str,
    compacting_label: &'t str,
    id: Option<Id>,
}

impl<'t> UsagePill<'t> {
    /// `fraction` of the budget used (0..=1).
    pub fn new(fraction: f32) -> UsagePill<'t> {
        UsagePill {
            fraction,
            warn: 0.6,
            danger: 0.85,
            compacting: false,
            action: "Compact",
            compacting_label: "compacting…",
            id: None,
        }
    }
    /// Fractions where the pill turns amber (default 0.6) and red with the action (0.85).
    pub fn thresholds(mut self, warn: f32, danger: f32) -> Self {
        self.warn = warn;
        self.danger = danger;
        self
    }
    /// Shows the indeterminate bar and the compacting label instead of the usage.
    pub fn compacting(mut self, compacting: bool) -> Self {
        self.compacting = compacting;
        self
    }
    /// Label of the danger-state action (default "Compact").
    pub fn action(mut self, label: &'t str) -> Self {
        self.action = label;
        self
    }
    /// Label while compacting (default "compacting…").
    pub fn compacting_label(mut self, label: &'t str) -> Self {
        self.compacting_label = label;
        self
    }
    /// Stable id (default: the next automatic id).
    pub fn id(mut self, id: Id) -> Self {
        self.id = Some(id);
        self
    }

    /// Lays out and paints the pill, and says which part was clicked.
    pub fn show(self, ui: &mut Ui) -> UsagePillResponse {
        let st = ui.style().clone();
        let fraction = if self.fraction.is_finite() { self.fraction.clamp(0.0, 1.0) } else { 0.0 };
        let level = if fraction >= self.danger {
            Level::Danger
        } else if fraction >= self.warn {
            Level::Warn
        } else {
            Level::Normal
        };
        let danger = level == Level::Danger && !self.compacting;

        // Whole percent, rounded down so the label never shows a threshold the pill
        // hasn't reached yet.
        let mut pct = StackStr::<8>::new();
        let _ = write!(pct, "{}%", (fraction * 100.0 + 1e-3).floor() as u32);
        let (mono, small) = (st.mono_size - 1.0, st.small_size);
        let dot = "·";

        // Layout: [pad | bar | gap | text…  | pad]; the danger state has a 1px border.
        let pad = PILL_PAD + if danger { 1.0 } else { 0.0 };
        let mut w = 2.0 * pad + PILL_BAR_WIDTH;
        let (pct_w, dot_w, action_w, busy_w);
        if self.compacting {
            busy_w = ui.text_width(self.compacting_label, FontId::UI, small);
            w += PILL_GAP + busy_w;
            (pct_w, dot_w, action_w) = (0.0, 0.0, 0.0);
        } else {
            busy_w = 0.0;
            pct_w = if level == Level::Normal { 0.0 } else { ui.text_width(pct.as_str(), FontId::MONO, mono) };
            if pct_w > 0.0 {
                w += PILL_GAP + pct_w;
            }
            if danger {
                dot_w = ui.text_width(dot, FontId::UI, small);
                action_w = ui.text_width(self.action, FontId::UI, small);
                w += 2.0 * PILL_GAP + dot_w + action_w;
            } else {
                (dot_w, action_w) = (0.0, 0.0);
            }
        }

        let rect = ui.allocate(vec2(w, PILL_HEIGHT));
        let id = self.id.unwrap_or_else(|| ui.next_auto_id());
        let pill = ui.interact(rect, id, Sense::CLICK);
        // The action takes input on top of the pill: from halfway into the gap after
        // the dot to the pill's end.
        let action_x = rect.max.x - pad - action_w - PILL_GAP * 0.5;
        let action_rect = Rect::from_min_max(vec2(action_x, rect.min.y), rect.max);
        let action = if danger { Some(ui.interact(action_rect, id.with("action"), Sense::CLICK)) } else { None };
        let action_hovered = action.is_some_and(|a| a.hovered);
        let hovered = pill.hovered || action_hovered;

        // Background and border follow the state and hover.
        let clear = st.raised_hover.with_alpha(0.0);
        let (fill, border) = if danger {
            let hover = if hovered { 0.05 } else { 0.0 };
            (st.panel.lerp(st.danger, 0.10 + hover), st.panel.lerp(st.danger, 0.25 + 2.0 * hover))
        } else if self.compacting {
            (if hovered { st.raised_hover } else { st.raised }, clear)
        } else if hovered {
            (st.raised_hover, clear)
        } else {
            (clear, clear)
        };
        let fill = ui.animate_id(id.with("fill"), fill, st.motion_fast);
        let border = ui.animate_id(id.with("border"), border, st.motion_fast);
        if fill.a > 0.0 || border.a > 0.0 {
            ui.painter().rect_bordered(rect, st.rounding + 2.0, fill, if border.a > 0.0 { 1.0 } else { 0.0 }, border);
        }
        let action_t = ui.anim_bool(id.with("action_hover"), action_hovered);
        if danger && action_t > 0.0 {
            let hl = action_rect.expand(-3.0);
            ui.painter().rect(hl, st.rounding, st.panel.lerp(st.danger, 0.2).with_alpha(action_t));
        }

        // Mini bar.
        let track = st.border_strong;
        let tone = match level {
            _ if self.compacting => track.lerp(st.accent, 0.75),
            Level::Normal => track.lerp(st.accent, 0.75),
            Level::Warn => st.warning,
            Level::Danger => st.danger,
        };
        let tone = ui.animate_id(id.with("tone"), tone, st.motion);
        let cy = rect.center().y;
        let mut x = rect.min.x + pad;
        let bar = Rect::from_min_size(vec2(x, cy - PILL_BAR_HEIGHT * 0.5), vec2(PILL_BAR_WIDTH, PILL_BAR_HEIGHT));
        let segment = [(fraction, tone)];
        Meter::new(&segment).track(track).rounded_fill(true).indeterminate(self.compacting).paint(ui, id.with("meter"), bar);
        x += PILL_BAR_WIDTH + PILL_GAP;

        // Labels.
        let text_rect = |x: f32, w: f32| Rect::from_min_max(vec2(x, rect.min.y), vec2(x + w, rect.max.y));
        if self.compacting {
            ui.paint_text(text_rect(x, busy_w), Align::Left, self.compacting_label, FontId::UI, small, st.text_secondary);
        } else if pct_w > 0.0 {
            let color = if level == Level::Danger { st.danger } else { st.warning };
            ui.paint_text(text_rect(x, pct_w), Align::Left, pct.as_str(), FontId::MONO, mono, color);
            x += pct_w + PILL_GAP;
            if danger {
                ui.paint_text(text_rect(x, dot_w), Align::Left, dot, FontId::UI, small, st.text_muted);
                x += dot_w + PILL_GAP;
                ui.paint_text(text_rect(x, action_w), Align::Left, self.action, FontId::UI, small, st.text);
            }
        }

        let clicked = if action.is_some_and(|a| a.clicked) {
            Some(UsagePillPart::Compact)
        } else if pill.clicked {
            Some(UsagePillPart::Pill)
        } else {
            None
        };
        let mut response = pill;
        response.hovered = hovered;
        UsagePillResponse { response, clicked }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::anim::Pace;
    use crate::paint::Command;
    use crate::ui::tests::{mv, press, release, text_runs, Harness};

    #[test]
    fn counts_read_like_the_design() {
        assert_eq!(format_count(274_000), "274K");
        assert_eq!(format_count(1_000_000), "1M");
        assert_eq!(format_count(8_200), "8.2K");
        assert_eq!(format_count(2_400), "2.4K");
        assert_eq!(format_count(9_000), "9K");
        assert_eq!(format_count(179), "179");
        assert_eq!(format_count(137), "137");
        assert_eq!(format_count(0), "0");
        // Rounding up into the next unit switches units.
        assert_eq!(format_count(999_700), "1M");
        assert_eq!(format_count(9_970), "10K");
        assert_eq!(format_count(1_500_000), "1.5M");
    }

    #[test]
    fn percents_never_hide_small_shares() {
        assert_eq!(format_percent(179.0 / 1_000_000.0), "<0.1%");
        assert_eq!(format_percent(0.189), "18.9%");
        assert_eq!(format_percent(0.027), "2.7%");
        assert_eq!(format_percent(0.15), "15.0%");
        assert_eq!(format_percent(0.0), "0%");
        let mut s = String::new();
        write_percent(&mut s, 0.27, 0).unwrap();
        assert_eq!(s, "27%");
    }

    #[test]
    fn legend_share_formats_without_the_caller() {
        let mut h = Harness::new();
        let out = h.frame(vec![], |ui| {
            LegendRow::new("Skills").level(1).share(179, 1_000_000).show(ui);
            LegendRow::new("Tools").swatch(Swatch::Fill(Color::WHITE)).share(189_000, 1_000_000).strong().show(ui);
        });
        let runs: Vec<String> = text_runs(&out).into_iter().map(|(t, _)| t).collect();
        assert!(runs.iter().any(|t| t == "179 · <0.1%"), "{runs:?}");
        assert!(runs.iter().any(|t| t == "189K · 18.9%"), "{runs:?}");
    }

    /// Clicks at `(x, y)` (hover, press, release frames) and returns the last frame's part.
    fn click(h: &mut Harness, x: f32, y: f32, build: &mut dyn FnMut(&mut Ui) -> UsagePillResponse) -> Option<UsagePillPart> {
        let mut last = None;
        for ev in [mv(x, y), press(x, y), release(x, y)] {
            h.frame(vec![ev], |ui| last = build(ui).clicked);
        }
        last
    }

    #[test]
    fn usage_pill_offers_compact_only_when_nearly_full() {
        for (fraction, compacting, offers) in [(0.91, false, true), (0.72, false, false), (0.18, false, false), (0.91, true, false)] {
            let mut h = Harness::new();
            let mut build = |ui: &mut Ui| ui.horizontal(|ui| UsagePill::new(fraction).compacting(compacting).show(ui));
            let mut rect = Rect::ZERO;
            h.frame(vec![], |ui| rect = build(ui).response.rect);
            let y = rect.center().y;
            // The far end is the action in the danger state, part of the pill otherwise.
            let end = click(&mut h, rect.max.x - 4.0, y, &mut build);
            let want = if offers { UsagePillPart::Compact } else { UsagePillPart::Pill };
            assert_eq!(end, Some(want), "fraction {fraction}, compacting {compacting}");
            // The bar is always the pill.
            assert_eq!(click(&mut h, rect.min.x + 14.0, y, &mut build), Some(UsagePillPart::Pill));
            // Nothing is clicked by just hovering.
            let mut idle = Some(UsagePillPart::Pill);
            h.frame(vec![mv(rect.min.x + 14.0, y)], |ui| idle = build(ui).clicked);
            assert_eq!(idle, None);
        }
    }

    #[test]
    fn usage_pill_thresholds_are_configurable() {
        let mut h = Harness::new();
        let mut build = |ui: &mut Ui| ui.horizontal(|ui| UsagePill::new(0.5).thresholds(0.3, 0.45).show(ui));
        let mut rect = Rect::ZERO;
        h.frame(vec![], |ui| rect = build(ui).response.rect);
        assert_eq!(click(&mut h, rect.max.x - 4.0, rect.center().y, &mut build), Some(UsagePillPart::Compact));
    }

    const SEG: Color = Color::rgba(1.0, 0.0, 0.0, 1.0);

    /// Width of the painted segment (identified by its color).
    fn segment_width(h: &mut Harness, fraction: f32) -> f32 {
        let segments = [(fraction, SEG)];
        let out = h.frame(vec![], |ui| {
            Meter::new(&segments).width(200.0).show(ui);
        });
        out.draw_list
            .commands
            .iter()
            .find_map(|c| match c {
                Command::Rect(r) if r.fill == Fill::Solid(SEG) => Some(r.rect.width()),
                _ => None,
            })
            .unwrap_or(0.0)
    }

    #[test]
    fn meter_segments_settle_at_their_targets() {
        let mut h = Harness::new();
        assert_eq!(segment_width(&mut h, 0.2), 40.0);
        // The retarget frame still shows the old value; the next one is on its way.
        segment_width(&mut h, 0.6);
        let moving = segment_width(&mut h, 0.6);
        assert!(moving > 40.0 && moving < 120.0, "animates toward the new value: {moving}");
        let mut w = moving;
        for _ in 0..60 {
            w = segment_width(&mut h, 0.6);
        }
        assert_eq!(w, 120.0);

        let mut h = Harness::new();
        h.ctx.style_mut().pace = Pace::Fast;
        assert_eq!(segment_width(&mut h, 0.2), 40.0);
        assert_eq!(segment_width(&mut h, 0.6), 120.0, "fast pace jumps straight to the value");
    }

    #[test]
    fn indeterminate_meter_keeps_animating_except_at_fast_pace() {
        let mut h = Harness::new();
        let build = |ui: &mut Ui| {
            Meter::new(&[]).width(100.0).indeterminate(true).show(ui);
        };
        h.frame(vec![], build);
        assert!(h.frame(vec![], build).repaint, "the sweep loops");

        let mut h = Harness::new();
        h.ctx.style_mut().pace = Pace::Fast;
        h.frame(vec![], build);
        assert!(!h.frame(vec![], build).repaint, "at fast pace the sweep rests");
    }
}
