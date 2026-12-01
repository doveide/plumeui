//! Text labels: plain, muted, strong, mono, colored, small, headings and word-wrapped text.

use crate::geom::{vec2, Color};
use crate::text::FontId;
use crate::ui::{Response, TextMeasure, Ui};

impl<'a> Ui<'a> {
    /// One line of text with explicit font, size and color.
    pub fn text(&mut self, text: &str, font: FontId, size: f32, color: Color) -> Response {
        let s = self.fonts.measure(text, font, size);
        let rect = self.allocate(s);
        self.painter().text(rect.min, text, font, size, color);
        Response { id: self.id, rect, ..Response::default() }
    }

    /// Text word-wrapped to the available width, `line_height` apart (e.g. 1.5× the size
    /// for reading text). Line breaks in `text` are kept; a word wider than the line is cut.
    pub fn text_wrapped(&mut self, text: &str, font: FontId, size: f32, line_height: f32, color: Color) -> Response {
        let width = self.available_width().max(1.0);
        let height = self.text_wrapped_height(text, font, size, line_height, width);
        let rect = self.allocate(vec2(width, height));
        let lh = self.fonts.line_height(font, size);
        let mut y = rect.min.y + ((line_height - lh) * 0.5).round();
        let mut start = 0;
        while start < text.len() {
            let (end, next) = next_line(&mut *self.fonts, text, start, font, size, width);
            self.painter().text(vec2(rect.min.x, y), &text[start..end], font, size, color);
            y += line_height;
            start = next;
        }
        Response { id: self.id, rect, ..Response::default() }
    }

    /// Height [`Ui::text_wrapped`] would take for `text` at `width` (to size a surface
    /// before painting the text on it).
    pub fn text_wrapped_height(&mut self, text: &str, font: FontId, size: f32, line_height: f32, width: f32) -> f32 {
        let mut lines = 0;
        let mut start = 0;
        while start < text.len() || lines == 0 {
            start = next_line(&mut *self.fonts, text, start, font, size, width.max(1.0)).1;
            lines += 1;
        }
        lines as f32 * line_height
    }

    /// Body text in the style's text color.
    pub fn label(&mut self, text: &str) -> Response {
        let (size, color) = (self.style().font_size, self.style().text);
        self.text(text, FontId::UI, size, color)
    }
    /// Secondary text (descriptions, section captions).
    pub fn label_muted(&mut self, text: &str) -> Response {
        let (size, color) = (self.style().font_size, self.style().text_muted);
        self.text(text, FontId::UI, size, color)
    }
    /// Semibold text.
    pub fn label_strong(&mut self, text: &str) -> Response {
        let (size, color) = (self.style().font_size, self.style().text);
        self.text(text, FontId::UI_SEMIBOLD, size, color)
    }
    /// Monospace text (model names, code).
    pub fn label_mono(&mut self, text: &str) -> Response {
        let (size, color) = (self.style().mono_size, self.style().text);
        self.text(text, FontId::MONO, size, color)
    }
    /// Body text in `color`.
    pub fn label_colored(&mut self, text: &str, color: Color) -> Response {
        let size = self.style().font_size;
        self.text(text, FontId::UI, size, color)
    }
    /// Small muted text.
    pub fn small(&mut self, text: &str) -> Response {
        let (size, color) = (self.style().small_size, self.style().text_muted);
        self.text(text, FontId::UI, size, color)
    }
    /// Semibold, larger title.
    pub fn heading(&mut self, text: &str) -> Response {
        let (size, color) = (self.style().heading_size, self.style().text);
        self.text(text, FontId::UI_SEMIBOLD, size, color)
    }
}

/// The line of `text` starting at byte `start` that fits `width`: its end (trailing spaces
/// dropped) and where the next line starts.
fn next_line(fonts: &mut dyn TextMeasure, text: &str, start: usize, font: FontId, size: f32, width: f32) -> (usize, usize) {
    let rest = &text[start..];
    let para_end = rest.find('\n').map_or(text.len(), |i| start + i);
    let mut fit = None;
    let mut word_end = start;
    while word_end < para_end {
        // The end of the next word (after the spaces before it).
        let from = text[word_end..para_end].find(|c: char| c != ' ').map_or(para_end, |i| word_end + i);
        let end = text[from..para_end].find(' ').map_or(para_end, |i| from + i);
        if fonts.measure(&text[start..end], font, size).x > width {
            break;
        }
        fit = Some(end);
        word_end = end;
    }
    let end = match fit {
        Some(end) => end,
        // Not even the first word fits: cut it where it overflows (at least one char).
        None => {
            let first_end = text[start..para_end].find(' ').map_or(para_end, |i| start + i);
            let mut cut = start;
            for (i, c) in text[start..first_end].char_indices() {
                let next = start + i + c.len_utf8();
                if cut > start && fonts.measure(&text[start..next], font, size).x > width {
                    break;
                }
                cut = next;
            }
            cut
        }
    };
    // The next line starts after the spaces (and the line break) that follow.
    let mut next = end + text[end..].find(|c: char| c != ' ').unwrap_or(text.len() - end);
    if next == para_end && para_end < text.len() {
        next += 1;
    }
    (end, next)
}

#[cfg(test)]
mod tests {
    use crate::ui::tests::{text_runs, Harness};
    use crate::text::FontId;
    use crate::geom::{vec2, Color, Rect};

    /// The lines `text` wraps into at `width` (FakeFonts: each char is size * 0.5 wide).
    fn wrap(text: &str, width: f32) -> (Vec<String>, f32) {
        let mut h = Harness::new();
        let mut height = 0.0;
        let out = h.frame(vec![], |ui| {
            ui.child(Rect::from_min_size(vec2(0.0, 0.0), vec2(width, 500.0)), |ui| {
                height = ui.text_wrapped(text, FontId::UI, 10.0, 15.0, Color::WHITE).rect.height();
            });
        });
        (text_runs(&out).into_iter().map(|(s, _)| s).collect(), height)
    }

    #[test]
    fn wraps_at_words_keeps_breaks_and_cuts_long_words() {
        // 5px per char: 40px holds 8 chars.
        assert_eq!(wrap("one two three four", 40.0), (vec!["one two".into(), "three".into(), "four".into()], 45.0));
        assert_eq!(wrap("a\nb c", 40.0).0, ["a", "b c"]);
        assert_eq!(wrap("abcdefghijkl xy", 40.0).0, ["abcdefgh", "ijkl xy"]);
        assert_eq!(wrap("", 40.0), (vec![], 15.0));
    }
}
