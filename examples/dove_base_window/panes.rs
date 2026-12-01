//! The workspace's panes besides Flock: the editor (with the agent's edit to keep or undo)
//! and the checks pane (the test run, or the terminal). Panes share their glass frame and
//! header band.

use plumeui::ui::{Button, ButtonKind, CodeView, IconButtonKind, LineMark, Meter, StyledLine, Tab, TabBar, TerminalView};

use super::*;

const CODE_KEYWORD: Color = Color::hex(0xc8a2d8);
const CODE_FN: Color = Color::hex(0x9cc4e4);
const CODE_TEXT: Color = Color::hex(0xd6d6d6);
const GREEN: Color = Color::hex(0x8fc29b);
/// How long a rerun of the checks takes in this sample.
const RUN_SECONDS: f64 = 1.4;

/// A pane's glass: drop shadow, translucent fill and a 1px border (accent while it has
/// focus). Returns the rect inside the border.
pub(crate) fn pane_frame(ui: &mut Ui, rect: Rect, focused: bool) -> Rect {
    let st = ui.style().clone();
    let border = if focused { glass(st.accent, 0.35, BG) } else { glass(Color::hex(0x333333), 0.5, BG) };
    let p = ui.painter();
    p.shadow(rect, 12.0, Color::BLACK.with_alpha(0.4), 28.0, 0.0, vec2(0.0, 10.0));
    p.rect_bordered(rect, 12.0, glass(Color::hex(0x1c1c1c), 0.55, BG), 1.0, border);
    // Clicks on the pane's background stay in the pane.
    ui.interact(rect, ui.make_id(("pane", rect.min.x as i32, rect.min.y as i32)), Sense::HOVER);
    rect.expand(-1.0)
}

/// The band at the top of a pane (tabs or a title), with its bottom line.
pub(crate) fn pane_header(ui: &mut Ui, rect: Rect) {
    let pane_bg = over(BG, Color::hex(0x1c1c1c), 0.55);
    let p = ui.painter();
    p.rect(rect, Corners([11.0, 11.0, 0.0, 0.0]), glass(Color::hex(0x232323), 0.45, pane_bg));
    p.rect(Rect::from_xywh(rect.min.x, rect.max.y - 1.0, rect.width(), 1.0), 0.0, glass(Color::hex(0x333333), 0.5, pane_bg));
}

/// The agent's edit in the editor: waiting for a decision, kept, or undone.
#[derive(Clone, Copy, PartialEq)]
enum Edit {
    Pending,
    Kept,
    Undone,
}

/// A test in the checks pane: name, new in this run, how long it took.
const TESTS: [(&str, bool, &str); 5] = [
    ("gutter::debounce_respects_setting", true, "4 ms"),
    ("gutter::on_save_only_skips_live", true, "3 ms"),
    ("gutter::marks_added_lines", false, "2 ms"),
    ("gutter::marks_deleted_hunk", false, "2 ms"),
    ("status::detects_staged_rename", false, "6 ms"),
];
const TEST_COUNT: usize = 12;

pub(crate) struct Workspace {
    editor_tab: usize,
    bottom_tab: usize,
    edit: Edit,
    /// The file with the agent's edit applied, and as it was before.
    edited: Vec<StyledLine<'static>>,
    original: Vec<StyledLine<'static>>,
    output: Vec<StyledLine<'static>>,
    /// When the running checks started (rerun).
    run_since: Option<f64>,
}

impl Workspace {
    pub(crate) fn new() -> Workspace {
        Workspace {
            editor_tab: 0,
            bottom_tab: 0,
            edit: Edit::Pending,
            edited: code(true),
            original: code(false),
            output: test_output(),
            run_since: None,
        }
    }

    pub(crate) fn editor(&mut self, ui: &mut Ui, icons: &Icons, rect: Rect) {
        let st = ui.style().clone();
        let inner = pane_frame(ui, rect, false);
        let header = Rect::from_min_size(inner.min, vec2(inner.width(), 40.0));
        pane_header(ui, header);
        let tabs = [
            Tab::new("gutter.rs").icon(icons.file_code).dirty(self.edit != Edit::Undone),
            Tab::new("settings.rs").icon(icons.file_code),
        ];
        let r = ui.child(Rect::from_min_max(header.min + vec2(8.0, 0.0), header.max), |ui| {
            TabBar::new(&tabs).height(40.0).show(ui, &mut self.editor_tab)
        });
        ui.child(r.trailing.expand(-6.0), |ui| ui.right_to_left(|ui| ui.icon_button(icons.ellipsis, IconButtonKind::Ghost)));

        let mut top = header.max.y;
        if self.edit == Edit::Pending {
            // The agent's edit: keep it or undo it.
            let banner = Rect::from_min_size(vec2(inner.min.x, top), vec2(inner.width(), 30.0));
            ui.painter().rect(banner, 0.0, glass(st.accent, 0.06, over(BG, Color::hex(0x1c1c1c), 0.55)));
            let mut decided = None;
            ui.child(Rect::from_min_max(banner.min + vec2(10.0, 4.0), banner.max - vec2(6.0, 4.0)), |ui| {
                ui.horizontal(|ui| {
                    ui.icon_colored(icons.sparkles, 13.0, st.text_secondary);
                    ui.text("Worker edit · 1 hunk", FontId::UI, 12.5, st.text_secondary);
                    ui.right_to_left(|ui| {
                        if Button::new("Undo").kind(ButtonKind::Toolbar).small().show(ui).clicked {
                            decided = Some(Edit::Undone);
                        }
                        if Button::new("Keep  Ctrl Y").kind(ButtonKind::Primary).small().show(ui).clicked {
                            decided = Some(Edit::Kept);
                        }
                    });
                });
            });
            if let Some(d) = decided {
                self.edit = d;
                if d == Edit::Kept {
                    // Kept: the lines are just part of the file now.
                    for line in &mut self.edited {
                        line.mark = LineMark::None;
                    }
                }
            }
            top = banner.max.y;
        }
        let lines = if self.edit == Edit::Undone { &self.original } else { &self.edited };
        let code_rect = Rect::from_min_max(vec2(inner.min.x, top), inner.max - vec2(0.0, 6.0));
        ui.child_clipped(code_rect, |ui| CodeView::new(lines).id(ui.make_id("editor_code")).first_line_number(36).show(ui));
    }

    pub(crate) fn checks(&mut self, ui: &mut Ui, icons: &Icons, rect: Rect) {
        let st = ui.style().clone();
        let inner = pane_frame(ui, rect, false);
        let header = Rect::from_min_size(inner.min, vec2(inner.width(), 40.0));
        pane_header(ui, header);
        let tabs = [
            Tab::new("Checks").icon(icons.list_checks).closable(false),
            Tab::new("Terminal").icon(icons.terminal).detail("pwsh").closable(false),
        ];
        let r = ui.child(Rect::from_min_max(header.min + vec2(8.0, 0.0), header.max), |ui| {
            TabBar::new(&tabs).height(40.0).show(ui, &mut self.bottom_tab)
        });
        // How far the rerun is (all done when not running).
        let now = ui.input().time;
        let progress = match self.run_since {
            Some(since) if now - since < RUN_SECONDS => {
                ui.request_repaint();
                ((now - since) / RUN_SECONDS) as f32
            }
            _ => {
                self.run_since = None;
                1.0
            }
        };
        let passed = (progress * TEST_COUNT as f32) as usize;
        ui.child(r.trailing.expand(-6.0), |ui| {
            ui.right_to_left(|ui| {
                ui.icon_button(icons.ellipsis, IconButtonKind::Ghost);
                if ui.icon_button(icons.refresh, IconButtonKind::Ghost).clicked && self.run_since.is_none() {
                    self.run_since = Some(now);
                }
                if passed < TEST_COUNT {
                    ui.status_pill("running…", st.text_muted);
                } else {
                    ui.status_pill("12 passed", GREEN);
                }
            })
        });

        let body = Rect::from_min_max(vec2(inner.min.x, header.max.y), inner.max);
        if self.bottom_tab == 1 {
            ui.child_clipped(body.expand(-2.0), |ui| TerminalView::new(&self.output).id(ui.make_id("terminal")).show(ui));
            return;
        }
        let content = Rect::from_min_max(body.min + vec2(14.0, 12.0), body.max - vec2(14.0, 12.0));
        ui.child_clipped(content, |ui| {
            let spacing = ui.style().spacing;
            ui.style_mut().spacing = vec2(8.0, 6.0);
            ui.horizontal(|ui| {
                ui.text("cargo test", FontId::MONO, 12.0, st.text);
                ui.text("dove-git · 0.21s", FontId::MONO, 11.5, st.text_faint);
                ui.right_to_left(|ui| {
                    ui.text("ran after Worker edit", FontId::UI, 12.0, st.text_muted);
                    ui.icon_colored(icons.wrench, 12.0, st.text_muted);
                });
            });
            // One segment per test: the new ones bright, the rest dimmer, unrun ones empty.
            let mut segments = [(0.0, Color::TRANSPARENT); TEST_COUNT];
            let share = 1.0 / TEST_COUNT as f32;
            for (i, s) in segments.iter_mut().enumerate() {
                let color = if i >= passed { Color::TRANSPARENT } else if i < 2 { GREEN } else { over(PANE, GREEN, 0.45) };
                *s = (share, color);
            }
            Meter::new(&segments).height(4.0).gap(3.0).rounded_fill(true).show(ui);
            ui.add_space(4.0);
            // Rows are 22px, as in the design (horizontal rows default to the control height).
            let row_height = ui.style().interact_height;
            ui.style_mut().interact_height = 22.0;
            for (i, (name, new, took)) in TESTS.iter().enumerate() {
                if i >= passed {
                    break;
                }
                ui.horizontal(|ui| {
                    let mark = ui.allocate(vec2(13.0, 22.0));
                    ui.paint_glyph(plumeui::ui::Glyph::Check, mark.center(), 13.0, GREEN);
                    ui.text(name, FontId::MONO, 12.0, st.text_secondary);
                    if *new {
                        ui.tag_colored("new", GREEN);
                    }
                    ui.right_to_left(|ui| ui.text(took, FontId::MONO, 11.0, st.text_faint));
                });
            }
            if passed == TEST_COUNT {
                ui.text("+ 7 more passed", FontId::UI, 12.0, st.text_faint);
            }
            ui.style_mut().interact_height = row_height;
            ui.style_mut().spacing = spacing;
        });
    }
}

/// The pane's surface, for colors mixed over it.
const PANE: Color = over(BG, Color::hex(0x1c1c1c), 0.55);

/// `gutter.rs` around the agent's edit: with it (`edited`, its lines marked as added) or
/// without it.
fn code(edited: bool) -> Vec<StyledLine<'static>> {
    use std::ops::Range;
    const PLAIN: &[(Range<usize>, Color)] = &[];
    let line = |text: &'static str, ranges: &'static [(Range<usize>, Color)]| StyledLine::ranges(text, ranges);
    let mut lines = vec![
        line("impl GutterWatcher {", &[(0..4, CODE_KEYWORD)]),
        line("    pub fn spawn(settings: &Settings, cx: &mut App) {", &[(4..10, CODE_KEYWORD), (11..16, CODE_FN)]),
    ];
    if edited {
        lines.extend([
            line("        let debounce = Duration::from_millis(", &[(8..11, CODE_KEYWORD), (33..44, CODE_FN)]).mark(LineMark::Added),
            line("            settings.gutter.debounce_ms,", PLAIN).mark(LineMark::Added),
            line("        );", PLAIN).mark(LineMark::Added),
            line("        if settings.gutter.on_save_only {", &[(8..10, CODE_KEYWORD)]).mark(LineMark::Added),
            line("            return Self::on_save(cx);", &[(12..18, CODE_KEYWORD), (25..32, CODE_FN)]).mark(LineMark::Added),
            line("        }", PLAIN).mark(LineMark::Added),
        ]);
    } else {
        lines.push(line("        let debounce = DEBOUNCE;", &[(8..11, CODE_KEYWORD)]));
    }
    lines.extend([
        line("        cx.spawn(async move |cx| {", &[(11..16, CODE_FN), (17..22, CODE_KEYWORD), (23..27, CODE_KEYWORD)]),
        line("            loop {", &[(12..16, CODE_KEYWORD)]),
        line("                edits.settled(debounce).await;", &[(22..29, CODE_FN), (40..45, CODE_KEYWORD)]),
        line("                Self::refresh(&cx);", &[(22..29, CODE_FN)]),
        line("            }", PLAIN),
        line("        })", PLAIN),
        line("    }", PLAIN),
        line("}", PLAIN),
    ]);
    lines
}

fn test_output() -> Vec<StyledLine<'static>> {
    let text = StyledLine::plain;
    let pieces = StyledLine::pieces;
    vec![
        pieces(&[("   Compiling ", GREEN), ("dove-git v0.1.0", CODE_TEXT)]),
        pieces(&[("    Finished ", GREEN), ("`test` profile in 1.62s", CODE_TEXT)]),
        pieces(&[("     Running ", GREEN), ("unittests src/lib.rs", CODE_TEXT)]),
        text(""),
        text("running 12 tests"),
        pieces(&[("test gutter::debounce_respects_setting ... ", CODE_TEXT), ("ok", GREEN)]),
        pieces(&[("test gutter::on_save_only_skips_live ... ", CODE_TEXT), ("ok", GREEN)]),
        pieces(&[("test gutter::marks_added_lines ... ", CODE_TEXT), ("ok", GREEN)]),
        pieces(&[("test gutter::marks_deleted_hunk ... ", CODE_TEXT), ("ok", GREEN)]),
        pieces(&[("test status::detects_staged_rename ... ", CODE_TEXT), ("ok", GREEN)]),
        text(""),
        pieces(&[("test result: ", CODE_TEXT), ("ok", GREEN), (". 12 passed; 0 failed; finished in 0.21s", CODE_TEXT)]),
    ]
}
