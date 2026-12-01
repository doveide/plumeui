//! [`TextMeasure`]: the text measuring the UI lays out with.

use crate::geom::Vec2;
use crate::text::{FontId, Fonts};

/// The text measuring the UI needs. Implemented by [`Fonts`]; widgets reach it
/// through [`Ui::fonts`](super::Ui::fonts). (Being a trait lets tests run without system fonts.)
pub trait TextMeasure {
    /// Height of a line box in logical px.
    fn line_height(&self, font: FontId, size: f32) -> f32;
    /// From the top of a line box to the baseline, in logical px.
    fn ascent(&self, font: FontId, size: f32) -> f32 {
        self.line_height(font, size) * 0.8
    }
    /// (width, line height) of a single line in logical px.
    fn measure(&mut self, text: &str, font: FontId, size: f32) -> Vec2;
    /// X offset of every char boundary: `chars().count() + 1` entries, first is 0.
    fn caret_offsets(&mut self, text: &str, font: FontId, size: f32) -> Vec<f32>;
    /// `text` cut to fit `max_width`, ending in "…" when cut.
    fn truncate(&mut self, text: &str, font: FontId, size: f32, max_width: f32) -> String;
    /// Byte length of the longest prefix of `text` that fits `max_width` together with a
    /// trailing "…" (trailing spaces dropped), or `None` when all of `text` fits.
    /// Allocation-free (binary search with [`TextMeasure::measure`]).
    fn fit_prefix(&mut self, text: &str, font: FontId, size: f32, max_width: f32) -> Option<usize> {
        if self.measure(text, font, size).x <= max_width {
            return None;
        }
        let budget = max_width - self.measure("…", font, size).x;
        // Invariant: text[..lo] fits the budget (or lo == 0), text[..hi] doesn't.
        let (mut lo, mut hi) = (0usize, text.len());
        loop {
            let mut mid = (lo + hi) / 2;
            while !text.is_char_boundary(mid) {
                mid += 1;
            }
            if mid >= hi {
                mid = lo + text[lo..].chars().next().map_or(0, char::len_utf8);
            }
            if mid <= lo || mid >= hi {
                break;
            }
            if self.measure(&text[..mid], font, size).x <= budget {
                lo = mid;
            } else {
                hi = mid;
            }
        }
        Some(text[..lo].trim_end().len())
    }
}

impl TextMeasure for Fonts {
    fn line_height(&self, font: FontId, size: f32) -> f32 {
        Fonts::line_height(self, font, size)
    }
    fn ascent(&self, font: FontId, size: f32) -> f32 {
        Fonts::ascent(self, font, size)
    }
    fn measure(&mut self, text: &str, font: FontId, size: f32) -> Vec2 {
        Fonts::measure(self, text, font, size)
    }
    fn caret_offsets(&mut self, text: &str, font: FontId, size: f32) -> Vec<f32> {
        Fonts::caret_offsets(self, text, font, size)
    }
    fn truncate(&mut self, text: &str, font: FontId, size: f32, max_width: f32) -> String {
        Fonts::truncate(self, text, font, size, max_width)
    }
}
