//! plume's widget kit in dove's Graphite theme, laid out like the FigCraft design frames
//! (`dove.figcraft`, page "Redesign"): one page per frame.
//!
//! - Composer: the composer bar with the context meter in each of its states, and the
//!   context card that opens from the meter ("Model pill & context meter").
//! - Model picker: the chat composer (attachments, a multi-line box) with the model &
//!   effort picker open on its model pill ("Model & effort picker").
//! - Context details: the details dialog ("Context details").
//! - Editor & terminal: editor tabs, a diff in the code view, test output in a terminal.
//! - Agents: the dock's agent avatars in every state ("Dock · agent activity").
//!
//! The pace switch (top right) sets `Style::pace` for the whole kit.
//!
//! Run with `cargo run --release --example graphite_kit`.
//! `-- --snapshot <page 0-4> <file.png>` renders a page headlessly at 2x, popovers open.

use plumeui::anim::Pace;
use plumeui::app::{run, App, AppConfig};
use plumeui::headless;
use plumeui::text::FontId;
use plumeui::ui::{
    AgentAvatar, AgentStatus, AvatarContent, AvatarStack, Button, ButtonKind, CodeView, Dialog, DropdownPill, IconButtonKind,
    LegendRow, LineMark, MenuItem, Meter, Popover, Segmented, Side, Style, StyledLine, Swatch, Tab, TabBar, TerminalView,
    TextArea, TextEdit, Ui, UsagePill, UsagePillPart,
};
use plumeui::{vec2, Assets, Color, IconId, Rect};

const SIZE: (f32, f32) = (1440.0, 900.0);
const PAGES: [&str; 5] = ["Composer", "Model picker", "Context details", "Editor & terminal", "Agents"];

/// The Anthropic mark (Simple Icons, CC0), as the provider logo in the model pill.
const ANTHROPIC_SVG: &str = r#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24"><path fill="currentColor" d="M13.827 3.52h3.603L24 20h-3.603l-6.57-16.48zm-7.258 0h3.767L16.906 20h-3.674l-1.343-3.461H5.017l-1.344 3.46H0L6.57 3.522zm4.132 9.959L8.453 7.687 6.205 13.48H10.7z"/></svg>"#;

/// `color` at `alpha` over the opaque `base`, blended in sRGB like the design.
const fn over(base: Color, color: Color, alpha: f32) -> Color {
    Color::rgba(
        base.r + (color.r - base.r) * alpha,
        base.g + (color.g - base.g) * alpha,
        base.b + (color.b - base.b) * alpha,
        1.0,
    )
}

const BG: Color = Color::hex(0x151515);
const GREEN: Color = Color::hex(0x8fc29b);
const CODE_KEYWORD: Color = Color::hex(0xc8a2d8);
const CODE_FN: Color = Color::hex(0x9cc4e4);
const CODE_TEXT: Color = Color::hex(0xd6d6d6);

#[derive(Clone, Copy)]
struct Icons {
    anthropic: IconId,
    mic: IconId,
    arrow_up: IconId,
    stop: IconId,
    paperclip: IconId,
    search: IconId,
    gauge: IconId,
    file_code: IconId,
    flask: IconId,
    terminal: IconId,
    sparkles: IconId,
    bot: IconId,
    ellipsis: IconId,
    image: IconId,
    plus: IconId,
}

/// A context meter state on the composer page: label, fill, compacting.
const COMPOSER_STATES: [(&str, f32, bool); 5] = [
    ("PLENTY OF ROOM · 18%", 0.18, false),
    ("HOVER THE METER · WHAT FILLS IT", 0.18, false),
    ("GETTING FULL · 72% · AMBER FROM 60%", 0.72, false),
    ("NEARLY FULL · 91% · RED FROM 85%, OFFERS TO COMPACT", 0.91, false),
    ("COMPACTING", 0.91, true),
];

struct Kit {
    icons: Option<Icons>,
    styled: bool,
    page: usize,
    pace: usize,
    modes: [usize; 6],
    /// The composer whose context card is open.
    card_for: Option<usize>,
    card_open: bool,
    picker_open: bool,
    details_open: bool,
    compacting: bool,
    search: String,
    draft: String,
    effort: usize,
    editor_tab: usize,
    terminal_tab: usize,
    code: Vec<StyledLine<'static>>,
    output: Vec<StyledLine<'static>>,
}

impl Kit {
    fn new() -> Kit {
        Kit {
            icons: None,
            styled: false,
            page: 0,
            pace: 1,
            modes: [1; 6],
            card_for: None,
            card_open: false,
            picker_open: false,
            details_open: false,
            compacting: false,
            search: String::new(),
            draft: "and match it to this mockup".to_string(),
            effort: 3,
            editor_tab: 0,
            terminal_tab: 0,
            code: code_lines(),
            output: test_output(),
        }
    }

    /// Opens what a page shows open in the design (for snapshots).
    fn open_everything(&mut self) {
        self.card_for = Some(1);
        self.card_open = true;
        self.picker_open = true;
        self.details_open = true;
    }
}

impl App for Kit {
    fn init(&mut self, assets: &mut Assets) {
        assets.fonts.set_font(FontId::UI, include_bytes!("assets/dove/Inter-Regular.ttf").to_vec());
        assets.fonts.set_font(FontId::UI_SEMIBOLD, include_bytes!("assets/dove/Inter-SemiBold.ttf").to_vec());
        assets.fonts.set_font(FontId::MONO, include_bytes!("assets/dove/JetBrainsMono-Regular.ttf").to_vec());
        let anthropic = assets.icons.add_svg("anthropic", ANTHROPIC_SVG).expect("valid Anthropic mark");
        let icon = |name: &str| assets.icons.get(name).unwrap_or_else(|| panic!("missing Lucide icon {name}"));
        self.icons = Some(Icons {
            anthropic,
            mic: icon("mic"),
            arrow_up: icon("arrow-up"),
            stop: icon("square"),
            paperclip: icon("paperclip"),
            search: icon("search"),
            gauge: icon("gauge"),
            file_code: icon("file-code"),
            flask: icon("flask-conical"),
            terminal: icon("terminal"),
            sparkles: icon("sparkles"),
            bot: icon("bot"),
            ellipsis: icon("ellipsis"),
            image: icon("image"),
            plus: icon("plus"),
        });
    }

    fn ui(&mut self, ui: &mut Ui) {
        if !self.styled {
            *ui.style_mut() = Style::graphite();
            self.styled = true;
        }
        let Some(icons) = self.icons else { return };
        ui.style_mut().pace = Pace::ALL[self.pace];
        let screen = ui.screen_rect();
        ui.painter().rect(screen, 0.0, BG);

        // Page tabs, and the pace switch on the right.
        let bar = Rect::from_min_size(screen.min, vec2(screen.width(), 40.0));
        let tabs: Vec<Tab> = PAGES.iter().map(|p| Tab::new(p).closable(false)).collect();
        let r = ui.child(bar, |ui| TabBar::new(&tabs).height(40.0).show(ui, &mut self.page));
        let pace = Rect::from_min_max(vec2(r.trailing.max.x - 250.0, bar.min.y + 6.0), vec2(r.trailing.max.x - 12.0, bar.max.y - 6.0));
        ui.child(pace, |ui| {
            ui.horizontal(|ui| {
                ui.text("Pace", FontId::UI, 12.0, ui.style().text_muted);
                Segmented::new(&mut self.pace, &["Calm", "Balanced", "Fast"]).compact().show(ui);
            })
        });

        let page = Rect::from_min_max(vec2(screen.min.x, bar.max.y), screen.max);
        match self.page {
            0 => self.composer_page(ui, &icons, page),
            1 => self.picker_page(ui, &icons, page),
            2 => self.details_page(ui, page),
            3 => self.editor_page(ui, &icons, page),
            _ => agents_page(ui, &icons, page),
        }
    }
}

// ---------------------------------------------------------------------------
// Composer page

/// The composer's bar: mode, model pill, context meter, mic and send. Returns the
/// model pill's and the meter's responses.
fn composer_bar(
    ui: &mut Ui,
    icons: &Icons,
    rect: Rect,
    key: usize,
    mode: &mut usize,
    fraction: f32,
    compacting: bool,
) -> (plumeui::ui::Response, plumeui::ui::UsagePillResponse) {
    ui.painter().rect_bordered(rect, 12.0, over(BG, Color::WHITE, 0.04), 1.0, over(BG, Color::WHITE, 0.10));
    let inner = Rect::from_min_max(rect.min + vec2(9.0, 9.0), rect.max - vec2(9.0, 9.0));
    let spacing = ui.style().spacing;
    ui.style_mut().spacing = vec2(10.0, spacing.y);
    let out = ui.child(inner, |ui| {
        ui.horizontal(|ui| {
            Segmented::new(mode, &["Ask", "Edit", "Auto"]).show(ui);
            let pill = DropdownPill::new("opus-5-5").value("high").icon(icons.anthropic).show(ui);
            let meter = UsagePill::new(fraction).compacting(compacting).id(ui.make_id(("meter", key))).show(ui);
            ui.right_to_left(|ui| {
                ui.icon_button(icons.arrow_up, IconButtonKind::Filled);
                ui.icon_button(icons.mic, IconButtonKind::Subtle);
            });
            (pill, meter)
        })
    });
    ui.style_mut().spacing = spacing;
    out
}

/// The context card: what fills the context and how much room is left.
fn context_card(ui: &mut Ui) {
    let st = ui.style().clone();
    ui.horizontal(|ui| {
        ui.text("Context", FontId::UI, 13.5, st.text);
        ui.text("opus-5-5", FontId::UI, 13.5, st.text_muted);
    });
    ui.horizontal(|ui| {
        ui.text("274K", FontId::UI_SEMIBOLD, 24.0, st.text);
        ui.text("of 1M · 27%", FontId::UI, 13.0, st.text_muted);
    });
    let shades = [Meter::shade(&st, 0.9), Meter::shade(&st, 0.7), Meter::shade(&st, 0.5), Meter::shade(&st, 0.34)];
    let buffer = over(Color::hex(0x2a2a2a), st.warning, 0.22);
    let segments = [
        (0.027, shades[0]),
        (0.018, shades[1]),
        (0.039, shades[2]),
        (0.189, shades[3]),
        (0.577, Color::TRANSPARENT),
        (0.15, buffer),
    ];
    Meter::new(&segments).markers(&[(0.85, st.warning)]).height(6.0).show(ui);
    let groups = [("Setup", 27_000, shades[0]), ("Conversation", 18_000, shades[1]), ("Thinking", 39_000, shades[2]), ("Tools", 189_000, shades[3])];
    for (label, count, color) in groups {
        LegendRow::new(label).swatch(Swatch::Fill(color)).share(count, 1_000_000).show(ui);
    }
    ui.legend_note("write 62K · eval 36K · read 33K · 4 more");
    ui.separator();
    LegendRow::new("576K left before auto-compact at 85%").swatch(Swatch::Fill(over(BG, st.warning, 0.5))).muted().show(ui);
    ui.horizontal(|ui| {
        Button::new("Compact now").kind(ButtonKind::Outline).show(ui);
        ui.shortcut("Ctrl+Shift+K");
        ui.right_to_left(|ui| Button::new("Details").kind(ButtonKind::Link).chevron().show(ui));
    });
}

impl Kit {
    fn composer_page(&mut self, ui: &mut Ui, icons: &Icons, page: Rect) {
        let st = ui.style().clone();
        let x = page.min.x + 64.0;
        let mut y = page.min.y + 40.0;
        ui.paint_text(Rect::from_xywh(x, y, 600.0, 27.0), plumeui::ui::Align::Left, "Model pill & context meter", FontId::UI_SEMIBOLD, 22.0, st.text);
        y += 45.0;
        let intro = "The pill is who's answering. Context gets its own small meter: quiet until it matters, then a percentage, amber, then red with Compact.";
        ui.paint_text(Rect::from_xywh(x, y, 1100.0, 20.0), plumeui::ui::Align::Left, intro, FontId::UI, 13.5, st.text_muted);
        y += 40.0;
        let mut card_anchor = None;
        for (i, (label, fraction, compacting)) in COMPOSER_STATES.into_iter().enumerate() {
            ui.paint_text(Rect::from_xywh(x, y, 600.0, 13.0), plumeui::ui::Align::Left, label, FontId::UI_SEMIBOLD, 11.0, st.text_faint);
            y += 31.0;
            let bar = Rect::from_xywh(x, y, 760.0, 46.0);
            let compacting = compacting || (i == 3 && self.compacting);
            let (_, meter) = composer_bar(ui, icons, bar, i, &mut self.modes[i], fraction, compacting);
            match meter.clicked {
                Some(UsagePillPart::Compact) => self.compacting = true,
                Some(UsagePillPart::Pill) => {
                    self.card_for = Some(i);
                    self.card_open = true;
                }
                None => {}
            }
            if self.card_for == Some(i) {
                card_anchor = Some(bar);
            }
            y += 46.0 + 31.0;
        }
        if let Some(anchor) = card_anchor {
            Popover::new("context_card")
                .anchor(anchor)
                .side(Side::Right)
                .width(320.0)
                .padding(13.0)
                .gap(12.0)
                .spacing(10.0)
                .open(&mut self.card_open)
                .show(ui, context_card);
        }
    }

    // -----------------------------------------------------------------------
    // Model picker page

    fn picker_page(&mut self, ui: &mut Ui, icons: &Icons, page: Rect) {
        let st = ui.style().clone();
        // The chat composer: attachments, the message box, then the bar.
        let composer = Rect::from_xywh(page.min.x + 112.0, page.max.y - 200.0, 795.0, 106.0);
        ui.painter().rect_bordered(composer, 12.0, over(BG, Color::WHITE, 0.04), 1.0, over(BG, Color::WHITE, 0.10));
        let inner = Rect::from_min_max(composer.min + vec2(12.0, 10.0), composer.max - vec2(12.0, 8.0));
        let mut pill_rect = None;
        ui.child(inner, |ui| {
            ui.horizontal(|ui| {
                Button::new("mockup.png").kind(ButtonKind::Default).icon(icons.image).small().show(ui);
                ui.icon_button(icons.plus, IconButtonKind::Ghost);
            });
            TextArea::new(&mut self.draft).hint("Ask anything").frameless().min_lines(1).max_lines(6).show(ui);
            ui.horizontal(|ui| {
                Segmented::new(&mut self.modes[5], &["Ask", "Edit", "Auto"]).compact().show(ui);
                let pill = DropdownPill::new("opus-5-5").value("high").icon(icons.anthropic).open(self.picker_open).show(ui);
                if pill.clicked {
                    self.picker_open = !self.picker_open;
                }
                pill_rect = Some(pill.rect);
                ui.right_to_left(|ui| {
                    ui.icon_button(icons.stop, IconButtonKind::Filled);
                    ui.icon_button(icons.mic, IconButtonKind::Ghost);
                    ui.icon_button(icons.paperclip, IconButtonKind::Ghost);
                    ui.text("Enter queues · Ctrl+Enter sends now", FontId::UI, 11.5, st.text_faint);
                });
            });
        });
        let Some(anchor) = pill_rect else { return };
        let effort = &mut self.effort;
        let search = &mut self.search;
        Popover::new("model_picker").anchor(anchor).side(Side::Top).width(370.0).open(&mut self.picker_open).show(ui, |ui| {
            TextEdit::new(search).icon(icons.search).hint("Search models").trailing("214").show(ui);
            ui.menu_section("Current");
            ui.menu_item(MenuItem::new("opus-5-5").badge("A").mono().meta("anthropic").checked(true).height(28.0));
            ui.menu_section("Recent");
            ui.menu_item(MenuItem::new("sonnet-5-5").badge("A").mono().meta("anthropic").height(28.0));
            ui.menu_item(MenuItem::new("gpt-5.5").badge("O").mono().meta("openai").height(28.0));
            ui.menu_section("Providers");
            ui.menu_group("Anthropic", 6, true, |ui| {
                ui.menu_item(MenuItem::new("opus-5-5").badge("A").mono().checked(true).height(28.0));
                ui.menu_item(MenuItem::new("sonnet-5-5").badge("A").mono().height(28.0));
                ui.menu_item(MenuItem::new("haiku-5").badge("A").mono().height(28.0));
            });
            ui.menu_group("OpenAI", 9, false, |ui| {
                ui.menu_item(MenuItem::new("gpt-5.5").badge("O").mono().height(28.0));
            });
            ui.menu_group("Google", 4, false, |ui| {
                ui.menu_item(MenuItem::new("gemini-3-pro").badge("G").mono().height(28.0));
            });
            ui.menu_group("OpenRouter", 195, false, |ui| {
                ui.menu_item(MenuItem::new("deepseek-v4").badge("D").mono().height(28.0));
            });
            ui.menu_separator();
            effort_section(ui, icons, effort);
            ui.horizontal(|ui| {
                ui.shortcut("↑↓ move   ↵ pick");
                ui.right_to_left(|ui| ui.shortcut("Tab effort   Esc close"));
            });
        });
    }

    // -----------------------------------------------------------------------
    // Context details page

    fn details_page(&mut self, ui: &mut Ui, page: Rect) {
        let st = ui.style().clone();
        let open_at = Rect::from_xywh(page.min.x + 64.0, page.min.y + 40.0, 200.0, 32.0);
        ui.child(open_at, |ui| {
            if Button::new("Show context details").kind(ButtonKind::Outline).show(ui).clicked {
                self.details_open = true;
            }
        });
        let mut compact = false;
        let mut done = false;
        Dialog::new("Context")
            .subtitle("opus-5-5 · this chat")
            .hint("Esc")
            .width(660.0)
            .padding(20.0)
            .spacing(2.0)
            .open(&mut self.details_open)
            .show_with_footer(
                ui,
                |ui| {
                    ui.horizontal(|ui| {
                        ui.text("274K", FontId::UI_SEMIBOLD, 30.0, st.text);
                        ui.text("of 1M · 27%", FontId::UI, 14.0, st.text_muted);
                        ui.right_to_left(|ui| ui.text("576K left before auto-compact at 85%", FontId::UI, 13.0, st.text_muted));
                    });
                    let shades = [Meter::shade(&st, 0.9), Meter::shade(&st, 0.7), Meter::shade(&st, 0.5), Meter::shade(&st, 0.34)];
                    let buffer = over(Color::hex(0x2a2a2a), st.warning, 0.22);
                    let segments = [
                        (0.027, shades[0]),
                        (0.018, shades[1]),
                        (0.039, shades[2]),
                        (0.189, shades[3]),
                        (0.577, Color::TRANSPARENT),
                        (0.15, buffer),
                    ];
                    Meter::new(&segments).markers(&[(0.85, st.warning)]).height(8.0).show(ui);
                    ui.add_space(10.0);
                    let rows: [(u8, &str, u64, Option<Color>); 23] = [
                        (0, "Setup", 27_000, Some(shades[0])),
                        (1, "System prompt", 16_000, None),
                        (1, "Built-in tools", 11_000, None),
                        (1, "Skills", 179, None),
                        (1, "Instruction files", 0, None),
                        (1, "Custom tools", 0, None),
                        (0, "Conversation", 18_000, Some(shades[1])),
                        (1, "Assistant messages", 10_000, None),
                        (1, "User / developer messages", 8_200, None),
                        (0, "Thinking", 39_000, Some(shades[2])),
                        (1, "Assistant thinking", 39_000, None),
                        (0, "Tools", 189_000, Some(shades[3])),
                        (1, "Tool output", 143_000, None),
                        (2, "write", 62_000, None),
                        (2, "eval", 36_000, None),
                        (2, "read", 33_000, None),
                        (2, "grep", 9_000, None),
                        (2, "bash", 2_400, None),
                        (2, "find", 300, None),
                        (2, "edit", 137, None),
                        (1, "Tool calls", 46_000, None),
                        (0, "Auto-compact buffer", 150_000, Some(buffer)),
                        (0, "Free", 576_000, None),
                    ];
                    for (level, label, count, swatch) in rows {
                        let mut row = LegendRow::new(label).share(count, 1_000_000).level(level).dimmed(count == 0);
                        if level == 0 {
                            row = row.strong().swatch(swatch.map_or(Swatch::Hollow, Swatch::Fill));
                        }
                        row.show(ui);
                    }
                },
                |ui| {
                    ui.text("Group totals are estimated shares of what's used.", FontId::UI, 12.0, st.text_faint);
                    ui.right_to_left(|ui| {
                        done = Button::new("Done").kind(ButtonKind::Primary).show(ui).clicked;
                        compact = Button::new("Compact now").kind(ButtonKind::Outline).show(ui).clicked;
                    });
                },
            );
        if done || compact {
            self.details_open = false;
        }
    }

    // -----------------------------------------------------------------------
    // Editor & terminal page

    fn editor_page(&mut self, ui: &mut Ui, icons: &Icons, page: Rect) {
        let st = ui.style().clone();
        let area = page.expand(-24.0);
        let editor = Rect::from_min_max(area.min, vec2(area.max.x, area.min.y + area.height() * 0.55));
        let terminal = Rect::from_min_max(vec2(area.min.x, editor.max.y + 12.0), area.max);
        for pane in [editor, terminal] {
            ui.painter().rect_bordered(pane, 12.0, st.panel, 1.0, st.border);
        }

        let inner = editor.expand(-1.0);
        let tabs = [Tab::new("gutter.rs").icon(icons.file_code).dirty(true), Tab::new("settings.rs").icon(icons.file_code)];
        let header = Rect::from_min_size(inner.min, vec2(inner.width(), 40.0));
        let r = ui.child(header, |ui| TabBar::new(&tabs).height(40.0).show(ui, &mut self.editor_tab));
        ui.child(r.trailing.expand(-6.0), |ui| ui.right_to_left(|ui| ui.icon_button(icons.ellipsis, IconButtonKind::Ghost)));
        // The agent's edit, to keep or undo.
        let banner = Rect::from_min_size(vec2(inner.min.x, header.max.y), vec2(inner.width(), 30.0));
        ui.painter().rect(banner, 0.0, st.raised);
        ui.child(banner.expand(-4.0), |ui| {
            ui.horizontal(|ui| {
                ui.icon_colored(icons.sparkles, 14.0, st.text_secondary);
                ui.text("Worker edit · 1 hunk", FontId::UI, 12.5, st.text_secondary);
                ui.right_to_left(|ui| {
                    Button::new("Undo").kind(ButtonKind::Toolbar).small().show(ui);
                    Button::new("Keep  Ctrl Y").kind(ButtonKind::Primary).small().show(ui);
                });
            });
        });
        let code = Rect::from_min_max(vec2(inner.min.x, banner.max.y), inner.max);
        ui.child_clipped(code, |ui| CodeView::new(&self.code).first_line_number(36).show(ui));

        let inner = terminal.expand(-1.0);
        let tabs = [Tab::new("cargo test").icon(icons.flask).closable(false), Tab::new("Terminal").icon(icons.terminal).detail("pwsh")];
        let header = Rect::from_min_size(inner.min, vec2(inner.width(), 40.0));
        let r = ui.child(header, |ui| TabBar::new(&tabs).height(40.0).show(ui, &mut self.terminal_tab));
        ui.child(r.trailing.expand(-6.0), |ui| {
            ui.right_to_left(|ui| {
                ui.icon_button(icons.ellipsis, IconButtonKind::Ghost);
                ui.status_pill("12 passed", GREEN);
            })
        });
        let out = Rect::from_min_max(vec2(inner.min.x, header.max.y), inner.max);
        ui.child_clipped(out, |ui| TerminalView::new(&self.output).show(ui));
    }
}

/// The picker's effort section, framed: which effort, what it means.
fn effort_section(ui: &mut Ui, icons: &Icons, effort: &mut usize) {
    let st = ui.style().clone();
    let frame = ui.allocate(vec2(ui.available_width(), 114.0));
    ui.painter().rect_bordered(frame, 8.0, st.raised, 1.0, st.border);
    ui.child(frame.expand(-10.0), |ui| {
        ui.horizontal(|ui| {
            ui.icon_colored(icons.gauge, 14.0, st.text_secondary);
            ui.text("Effort", FontId::UI, 13.0, st.text);
            ui.text("for opus-5-5", FontId::UI, 12.0, st.text_muted);
            ui.right_to_left(|ui| ui.shortcut("Ctrl+→"));
        });
        Segmented::new(effort, &["Min", "Low", "Med", "High", "XHigh", "Max"])
            .disabled(&[true, false, false, false, false, false])
            .show(ui);
        ui.add_space(2.0);
        let about = ["Thinks longer on hard steps. Slower and costs more than Med.", "Applies from your next message."];
        for line in about {
            ui.text(line, FontId::UI, 11.5, st.text_muted);
        }
    });
}

// ---------------------------------------------------------------------------
// Agents page

fn agents_page(ui: &mut Ui, icons: &Icons, page: Rect) {
    let st = ui.style().clone();
    let rows: [(&str, &str, AgentStatus); 6] = [
        ("Working", "A silver dot that breathes (40% to 100%, 1.6s).", AgentStatus::Working),
        ("Tool call", "The dot pops (7 to 9px, a soft glow, 200ms) and settles back.", AgentStatus::ToolCall),
        ("Needs you", "Amber, steady.", AgentStatus::NeedsYou),
        ("Done", "Green for a few seconds, then idle.", AgentStatus::Done),
        ("Failed", "Red until you open the agent.", AgentStatus::Failed),
        ("Idle", "Greyscale at 45%, no dot.", AgentStatus::Idle),
    ];
    let mut y = page.min.y + 40.0;
    for (i, (name, about, status)) in rows.into_iter().enumerate() {
        let card = Rect::from_xywh(page.min.x + 64.0, y, 254.0, 62.0);
        ui.painter().rect_bordered(card, 12.0, st.panel, 1.0, st.border_strong);
        let agents = [
            AgentAvatar { key: i as u64 * 10, content: AvatarContent::Icon(icons.bot), status },
            AgentAvatar { key: i as u64 * 10 + 1, content: AvatarContent::Initials("RV"), status: AgentStatus::Working },
            AgentAvatar { key: i as u64 * 10 + 2, content: AvatarContent::Icon(icons.sparkles), status: AgentStatus::Idle },
            AgentAvatar { key: i as u64 * 10 + 3, content: AvatarContent::Initials("QA"), status: AgentStatus::Idle },
        ];
        ui.child(card.expand(-16.0), |ui| ui.horizontal(|ui| AvatarStack::new(&agents).max(3).show(ui)));
        let text = Rect::from_xywh(card.max.x + 32.0, y + 10.0, 800.0, 18.0);
        ui.paint_text(text, plumeui::ui::Align::Left, name, FontId::UI_SEMIBOLD, 14.0, st.text);
        ui.paint_text(text.translate(vec2(0.0, 22.0)), plumeui::ui::Align::Left, about, FontId::UI, 13.0, st.text_muted);
        y += 84.0;
    }
}

// ---------------------------------------------------------------------------
// Sample content

fn code_lines() -> Vec<StyledLine<'static>> {
    use std::ops::Range;
    const KW: &[(Range<usize>, Color)] = &[];
    let line = |text: &'static str, ranges: &'static [(Range<usize>, Color)]| StyledLine::ranges(text, ranges);
    vec![
        line("impl GutterWatcher {", &[(0..4, CODE_KEYWORD)]),
        line("    pub fn spawn(settings: &Settings, cx: &mut App) {", &[(4..10, CODE_KEYWORD), (11..16, CODE_FN)]),
        line("        let debounce = Duration::from_millis(", &[(8..11, CODE_KEYWORD), (33..44, CODE_FN)]).mark(LineMark::Added),
        line("            settings.gutter.debounce_ms,", KW).mark(LineMark::Added),
        line("        );", KW).mark(LineMark::Added),
        line("        if settings.gutter.on_save_only {", &[(8..10, CODE_KEYWORD)]).mark(LineMark::Added),
        line("            return Self::on_save(cx);", &[(12..18, CODE_KEYWORD), (25..32, CODE_FN)]).mark(LineMark::Added),
        line("        }", KW).mark(LineMark::Added),
        line("        cx.spawn(async move |cx| {", &[(11..16, CODE_FN), (17..22, CODE_KEYWORD), (23..27, CODE_KEYWORD)]),
        line("            loop {", &[(12..16, CODE_KEYWORD)]),
        line("                edits.settled(debounce).await;", &[(22..29, CODE_FN), (40..45, CODE_KEYWORD)]),
        line("                Self::refresh(&cx);", &[(22..29, CODE_FN)]),
        line("            }", KW),
        line("        })", KW),
        line("    }", KW),
        line("}", KW),
    ]
}

fn test_output() -> Vec<StyledLine<'static>> {
    let text = |t: &'static str| StyledLine::plain(t);
    let ok = |t: &'static [(&'static str, Color)]| StyledLine::pieces(t);
    vec![
        ok(&[("   Compiling ", GREEN), ("dove-git v0.1.0", CODE_TEXT)]),
        ok(&[("    Finished ", GREEN), ("`test` profile in 1.62s", CODE_TEXT)]),
        ok(&[("     Running ", GREEN), ("unittests src/lib.rs", CODE_TEXT)]),
        text(""),
        text("running 12 tests"),
        ok(&[("test gutter::debounce_respects_setting ... ", CODE_TEXT), ("ok", GREEN)]),
        ok(&[("test gutter::on_save_only_skips_live ... ", CODE_TEXT), ("ok", GREEN)]),
        ok(&[("test gutter::marks_added_lines ... ", CODE_TEXT), ("ok", GREEN)]),
        ok(&[("test gutter::marks_deleted_hunk ... ", CODE_TEXT), ("ok", GREEN)]),
        ok(&[("test status::detects_staged_rename ... ", CODE_TEXT), ("ok", GREEN)]),
        text(""),
        ok(&[("test result: ", CODE_TEXT), ("ok", GREEN), (". 12 passed; 0 failed; finished in 0.21s", CODE_TEXT)]),
    ]
}

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let mut args = std::env::args().skip(1);
    if let Some(flag) = args.next() {
        if flag != "--snapshot" {
            return Err(format!("unknown argument {flag}; expected --snapshot <page> <file.png>").into());
        }
        let page: usize = args.next().ok_or("--snapshot needs a page number")?.parse()?;
        let path = args.next().ok_or("--snapshot needs a file path")?;
        let mut kit = Kit::new();
        kit.page = page.min(PAGES.len() - 1);
        kit.open_everything();
        headless::snapshot(&mut kit, SIZE, 2.0, BG, &path)?;
        println!("wrote {path}");
        return Ok(());
    }
    run(
        AppConfig { title: "plume · Graphite kit".into(), size: SIZE, clear_color: BG, dark: true, ..AppConfig::default() },
        Kit::new(),
    )
}
