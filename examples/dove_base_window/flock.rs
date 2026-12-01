//! The Flock pane: the conversation with the agents and the composer, as in the FigCraft
//! frame "Dove · Agent chat (Flock) v2", with the composer bar of "Model pill & context
//! meter" (provider logo in the pill, the context meter beside it).
//!
//! The conversation is sample content; what you do in the composer is real: Enter queues
//! the message, Ctrl+Enter (or the send button) sends it, queued messages can be sent,
//! edited or dropped, stop ends the streaming answer, the pill opens the model & effort
//! picker and the meter the context card (with Compact and the details dialog).

use plumeui::anim::{Keyframes, Repeat};
use plumeui::ui::{
    Button, ButtonKind, Dialog, DropdownPill, Glyph, IconButtonKind, LegendRow, MenuItem, Meter, Popover, Segmented, Side,
    Swatch, TextArea, TextEdit, UsagePill, UsagePillPart,
};

use super::*;

/// Where text sits on the pane's glass (for translucent fills, see [`glass`]).
const PANE_BG: Color = over(BG, Color::hex(0x1c1c1c), 0.55);
/// Reading text: Inter 13.5 on a 21px line.
const BODY_SIZE: f32 = 13.5;
const BODY_LINE: f32 = 21.0;
const PAD_X: f32 = 24.0;
const ROW_GAP: f32 = 10.0;
/// How long a compaction takes in this sample.
const COMPACT_SECONDS: f64 = 2.5;

enum Entry {
    /// "2 agents working in the background".
    Agents,
    /// An earlier turn, folded: what was asked, what happened, how long ago.
    Folded { text: &'static str, note: &'static str, age: &'static str },
    You { text: String, age: &'static str },
    /// The agent's tool work, folded ("Worked 3s · screenshot Agents popover").
    Worked { seconds: u32, tool: &'static str, what: &'static str },
    Answer { text: &'static str },
    /// A captured image with its caption.
    Image { name: &'static str, about: &'static str },
}

pub(crate) struct Flock {
    entries: Vec<Entry>,
    /// The last answer is still streaming in (stop ends it).
    streaming: bool,
    queue: Vec<String>,
    draft: String,
    mode: usize,
    effort: usize,
    search: String,
    picker_open: bool,
    card_open: bool,
    details_open: bool,
    /// Share of the context window in use.
    context: f32,
    /// When the running compaction started.
    compacting_since: Option<f64>,
    /// Composer height last frame (the composer grows with its text).
    composer_height: f32,
    shot: Option<ImageId>,
    breathe: Keyframes<f32>,
    wave: Keyframes<f32>,
}

impl Flock {
    pub(crate) fn new() -> Flock {
        let entries = vec![
            Entry::Agents,
            Entry::Folded {
                text: "Make the gutter debounce configurable per project, then have someone review it",
                note: "· handed to 2 agents",
                age: "3m",
            },
            Entry::You { text: "While they work: screenshot the agents popover so I can see the new style.".into(), age: "40s" },
            Entry::Worked { seconds: 3, tool: "screenshot", what: "Agents popover" },
            Entry::Answer {
                text: "Here it is, with the new glass style and the role chips. The two dots are the agents working on your debounce right now:",
            },
            Entry::Image { name: "agents-popover.png", about: "1240 × 860 · captured from dove" },
            Entry::You { text: "What does the reviewer check exactly?".into(), age: "6s" },
            Entry::Answer {
                text: "It re-reads the fallback order against the docs, then tries the edge cases: no project file, a 0 ms value, and a non-number. It flags anything that would change the default for people who have no project file",
            },
        ];
        Flock {
            entries,
            streaming: true,
            queue: vec!["also make the popover corners 2px rounder".into()],
            draft: "and match it to this mockup".into(),
            mode: 1,
            effort: 3,
            search: String::new(),
            picker_open: false,
            card_open: false,
            details_open: false,
            context: 0.27,
            compacting_since: None,
            composer_height: 110.0,
            shot: None,
            // The banner's dot breathes (100% → 40% → 100% over 1.6s).
            breathe: Keyframes {
                frames: vec![(0.0, 1.0, Easing::Linear), (0.8, 0.4, Easing::InOutQuad), (1.6, 1.0, Easing::InOutQuad)],
                repeat: Repeat::Loop,
            },
            // The typing dots' wave: 0 → 1 over 1.2s.
            wave: Keyframes { frames: vec![(0.0, 0.0, Easing::Linear), (1.2, 1.0, Easing::Linear)], repeat: Repeat::Loop },
        }
    }

    pub(crate) fn init(&mut self, assets: &mut Assets) {
        self.shot = assets.images.add_png(include_bytes!("../assets/dove/agents-popover.png")).ok();
    }

    /// The pane in `rect`. Returns whether its close button was clicked.
    pub(crate) fn show(&mut self, ui: &mut Ui, icons: &Icons, rect: Rect) -> bool {
        let st = ui.style().clone();
        let inner = pane_frame(ui, rect, true);
        let header = Rect::from_min_size(inner.min, vec2(inner.width(), 40.0));
        let closed = self.header(ui, icons, header);

        // The composer at the bottom, the queue above it, the conversation above that.
        let bottom = inner.max.y - 12.0;
        let width = inner.width() - 2.0 * PAD_X;
        let composer = Rect::from_xywh(inner.min.x + PAD_X, bottom - self.composer_height, width, self.composer_height);
        let queue_h = self.queue.len() as f32 * (36.0 + 8.0);
        let queue = Rect::from_xywh(composer.min.x, composer.min.y - queue_h, width, queue_h);
        let transcript = Rect::from_min_max(vec2(inner.min.x + PAD_X, header.max.y + 10.0), vec2(inner.max.x - PAD_X, queue.min.y - 8.0));
        self.transcript(ui, icons, transcript);
        self.queue(ui, icons, queue);
        let (pill, meter) = self.composer(ui, icons, composer);

        // Compaction finishes after a while and frees most of the context.
        if let Some(since) = self.compacting_since {
            if ui.input().time - since >= COMPACT_SECONDS {
                self.compacting_since = None;
                self.context = 0.08;
            } else {
                ui.request_repaint();
            }
        }
        self.model_picker(ui, icons, pill);
        self.context_card(ui, &st, meter);
        self.context_details(ui, &st);
        closed
    }

    fn header(&mut self, ui: &mut Ui, icons: &Icons, header: Rect) -> bool {
        let st = ui.style().clone();
        pane_header(ui, header);
        let mid = header.center().y;
        let mark = Rect::from_xywh(header.min.x + 10.0, mid - 11.0, 22.0, 22.0);
        ui.painter().rect(mark, 6.0, glass(st.accent, 0.16, PANE_BG));
        ui.paint_icon(mark.center(), 13.0, icons.sparkles, st.accent);
        let title = Rect::from_xywh(mark.max.x + 8.0, mid - 10.0, 60.0, 20.0);
        let w = ui.text_width("Flock", FontId::UI, 13.0);
        ui.paint_text(title, Align::Left, "Flock", FontId::UI_SEMIBOLD, 13.0, st.text);
        let topic = Rect::from_xywh(title.min.x + w + 9.0, mid - 10.0, 200.0, 20.0);
        ui.paint_text(topic, Align::Left, "gutter debounce", FontId::UI, 12.5, st.text_muted);

        let mut closed = false;
        let buttons = Rect::from_min_max(vec2(header.max.x - 200.0, header.min.y + 6.0), vec2(header.max.x - 8.0, header.max.y - 6.0));
        ui.child(buttons, |ui| {
            ui.right_to_left(|ui| {
                closed = ui.icon_button(icons.x, IconButtonKind::Ghost).clicked;
                ui.icon_button(icons.ellipsis, IconButtonKind::Ghost);
                ui.icon_button(icons.history, IconButtonKind::Ghost);
                ui.text("$0.57", FontId::MONO, 11.5, st.text_muted);
            })
        });
        closed
    }

    // -----------------------------------------------------------------------
    // The conversation

    fn transcript(&mut self, ui: &mut Ui, icons: &Icons, rect: Rect) {
        let spacing = ui.style().spacing;
        ui.style_mut().spacing = vec2(spacing.x, ROW_GAP);
        let last = self.entries.len() - 1;
        let streaming = self.streaming;
        let shot = self.shot;
        let (breathe, wave) = (&self.breathe, &self.wave);
        let entries = &self.entries;
        ui.child_clipped(rect, |ui| {
            ui.scroll_area_to_bottom("flock_transcript", |ui| {
                for (i, entry) in entries.iter().enumerate() {
                    match entry {
                        Entry::Agents => agents_banner(ui, breathe),
                        Entry::Folded { text, note, age } => folded_turn(ui, icons, text, note, age),
                        Entry::You { text, age } => user_message(ui, icons, text, age),
                        Entry::Worked { seconds, tool, what } => worked(ui, icons, *seconds, tool, what),
                        Entry::Answer { text } => answer(ui, text, streaming && i == last, wave),
                        Entry::Image { name, about } => image_card(ui, icons, shot, name, about),
                    }
                }
                ui.add_space(4.0);
            });
        });
        ui.style_mut().spacing = spacing;
    }

    // -----------------------------------------------------------------------
    // Queue and composer

    fn queue(&mut self, ui: &mut Ui, icons: &Icons, rect: Rect) {
        let st = ui.style().clone();
        let mut action = None;
        for (i, text) in self.queue.iter().enumerate() {
            let row = Rect::from_xywh(rect.min.x, rect.min.y + i as f32 * 44.0, rect.width(), 36.0);
            ui.painter().rect_bordered(row, 10.0, glass(Color::WHITE, 0.02, PANE_BG), 1.0, glass(Color::WHITE, 0.16, PANE_BG));
            let mid = row.center().y;
            // Grip: two columns of three dots.
            for (dx, dy) in [(0.0, -3.5), (3.0, -3.5), (0.0, 0.0), (3.0, 0.0), (0.0, 3.5), (3.0, 3.5)] {
                let dot = Rect::from_center_size(vec2(row.min.x + 16.5 + dx, mid + dy), vec2(1.5, 1.5));
                ui.painter().rect(dot, 0.75, st.text_faint);
            }
            let badge = Rect::from_xywh(row.min.x + 35.0, mid - 9.0, 18.0, 18.0);
            ui.painter().rect(badge, 5.0, glass(Color::WHITE, 0.07, PANE_BG));
            let digit = [b'1' + i.min(8) as u8];
            let n = std::str::from_utf8(&digit).unwrap_or("·");
            ui.paint_text(badge, Align::Center, n, FontId::MONO, 10.5, st.text_secondary);
            let tw = ui.text_width(text, FontId::UI, 12.5).min(row.width() - 360.0);
            let label = Rect::from_xywh(badge.max.x + 10.0, mid - 9.0, tw, 18.0);
            ui.paint_text_truncated(label, Align::Left, text, FontId::UI, 12.5, st.text);
            let note = Rect::from_xywh(label.max.x + 10.0, mid - 9.0, 160.0, 18.0);
            ui.paint_text(note, Align::Left, "sends after this answer", FontId::UI, 12.0, st.text_muted);
            let buttons = Rect::from_min_max(vec2(row.max.x - 200.0, row.min.y + 4.0), vec2(row.max.x - 8.0, row.max.y - 4.0));
            ui.child(buttons, |ui| {
                ui.right_to_left(|ui| {
                    if small_icon_button(ui, icons.x, ("queue_drop", i)) {
                        action = Some((i, QueueAction::Drop));
                    }
                    if small_icon_button(ui, icons.pencil, ("queue_edit", i)) {
                        action = Some((i, QueueAction::Edit));
                    }
                    if Button::new("Send now").kind(ButtonKind::Outline).icon(icons.arrow_up).small().show(ui).clicked {
                        action = Some((i, QueueAction::Send));
                    }
                })
            });
        }
        if let Some((i, action)) = action {
            let text = self.queue.remove(i);
            match action {
                QueueAction::Send => self.send(text),
                QueueAction::Edit => self.draft = text,
                QueueAction::Drop => {}
            }
        }
    }

    fn send(&mut self, text: String) {
        self.streaming = false;
        self.entries.push(Entry::You { text, age: "now" });
    }

    /// The composer: attachments, the message, then mode, model, context and the buttons.
    /// Returns the model pill's and the context meter's rects (the popovers hang off them).
    fn composer(&mut self, ui: &mut Ui, icons: &Icons, rect: Rect) -> (Rect, Rect) {
        let st = ui.style().clone();
        ui.painter().rect_bordered(rect, 14.0, glass(Color::WHITE, 0.04, PANE_BG), 1.0, glass(Color::WHITE, 0.13, PANE_BG));
        let inner = Rect::from_min_max(rect.min + vec2(14.0, 11.0), rect.max - vec2(12.0, 10.0));
        let spacing = ui.style().spacing;
        ui.style_mut().spacing = vec2(8.0, 10.0);
        let mut pill = Rect::ZERO;
        let mut meter = Rect::ZERO;
        let mut submit = None;
        let compacting = self.compacting_since.is_some();
        let used = ui.child(inner, |ui| {
            ui.horizontal(|ui| {
                file_chip(ui, "mockup.png");
                small_icon_button(ui, icons.plus, "attach_more");
            });
            let id = ui.make_id("flock_draft");
            let r = TextArea::new(&mut self.draft).id(id).hint("Ask a follow-up…").size(BODY_SIZE).frameless().max_lines(6).show(ui);
            if r.submitted && !self.draft.trim().is_empty() {
                submit = Some(ui.modifiers().ctrl);
            }
            ui.horizontal(|ui| {
                Segmented::new(&mut self.mode, &["Ask", "Edit", "Auto"]).compact().show(ui);
                let p = DropdownPill::new("opus-5-5").value("high").icon(icons.anthropic).open(self.picker_open).show(ui);
                if p.clicked {
                    self.picker_open = !self.picker_open;
                }
                pill = p.rect;
                let m = UsagePill::new(self.context).compacting(compacting).show(ui);
                match m.clicked {
                    Some(UsagePillPart::Compact) => self.compacting_since = Some(ui.input().time),
                    Some(UsagePillPart::Pill) => self.card_open = !self.card_open,
                    None => {}
                }
                meter = m.response.rect;
                ui.right_to_left(|ui| {
                    let (icon, kind) = if self.streaming { (icons.square, IconButtonKind::Filled) } else { (icons.arrow_up, IconButtonKind::Filled) };
                    if ui.icon_button(icon, kind).clicked {
                        if self.streaming {
                            self.streaming = false;
                        } else if !self.draft.trim().is_empty() {
                            submit = Some(true);
                        }
                    }
                    ui.icon_button(icons.mic, IconButtonKind::Subtle);
                    ui.icon_button(icons.paperclip, IconButtonKind::Subtle);
                    ui.text("Enter queues · Ctrl+Enter sends now", FontId::UI, 11.0, st.text_faint);
                });
            });
            ui.min_rect().height()
        });
        ui.style_mut().spacing = spacing;
        // Enter queues the message; Ctrl+Enter (and the send button) sends it now.
        if let Some(now) = submit {
            let text = std::mem::take(&mut self.draft).trim().to_string();
            if now {
                self.send(text);
            } else {
                self.queue.push(text);
            }
        }
        let height = used + 21.0;
        if (height - self.composer_height).abs() > 0.5 {
            self.composer_height = height;
            ui.request_repaint();
        }
        (pill, meter)
    }

    // -----------------------------------------------------------------------
    // Popovers

    fn model_picker(&mut self, ui: &mut Ui, icons: &Icons, anchor: Rect) {
        let effort = &mut self.effort;
        let search = &mut self.search;
        let mut picked = false;
        Popover::new("flock_model_picker").anchor(anchor).side(Side::Top).width(370.0).open(&mut self.picker_open).show(ui, |ui| {
            TextEdit::new(search).icon(icons.search).hint("Search models").trailing("214").show(ui);
            ui.menu_section("Current");
            picked |= ui.menu_item(MenuItem::new("opus-5-5").badge("A").mono().meta("anthropic").checked(true).height(28.0)).clicked;
            ui.menu_section("Recent");
            picked |= ui.menu_item(MenuItem::new("sonnet-5-5").badge("A").mono().meta("anthropic").height(28.0)).clicked;
            picked |= ui.menu_item(MenuItem::new("gpt-5.5").badge("O").mono().meta("openai").height(28.0)).clicked;
            ui.menu_section("Providers");
            ui.menu_group("Anthropic", 6, true, |ui| {
                for (model, current) in [("opus-5-5", true), ("sonnet-5-5", false), ("haiku-5", false)] {
                    picked |= ui.menu_item(MenuItem::new(model).badge("A").mono().checked(current).height(28.0)).clicked;
                }
            });
            for (provider, count, model, badge) in [("OpenAI", 9, "gpt-5.5", "O"), ("Google", 4, "gemini-3-pro", "G"), ("OpenRouter", 195, "deepseek-v4", "D")] {
                ui.menu_group(provider, count, false, |ui| {
                    picked |= ui.menu_item(MenuItem::new(model).badge(badge).mono().height(28.0)).clicked;
                });
            }
            ui.menu_separator();
            effort_section(ui, icons, effort);
            ui.horizontal(|ui| {
                ui.shortcut("↑↓ move   ↵ pick");
                ui.right_to_left(|ui| ui.shortcut("Tab effort   Esc close"));
            });
        });
        if picked {
            self.picker_open = false;
        }
    }

    fn context_card(&mut self, ui: &mut Ui, st: &Style, anchor: Rect) {
        let mut compact = false;
        let mut details = false;
        let fraction = self.context;
        Popover::new("flock_context_card")
            .anchor(anchor)
            .side(Side::Top)
            .width(320.0)
            .padding(13.0)
            .spacing(10.0)
            .open(&mut self.card_open)
            .show(ui, |ui| {
                ui.horizontal(|ui| {
                    ui.text("Context", FontId::UI, 13.5, st.text);
                    ui.text("opus-5-5", FontId::UI, 13.5, st.text_muted);
                });
                let used = (fraction * 1_000_000.0) as u64;
                let total = format!("of 1M · {}", plumeui::ui::format_percent(fraction).replace(".0%", "%"));
                ui.horizontal(|ui| {
                    ui.text(&plumeui::ui::format_count(used), FontId::UI_SEMIBOLD, 24.0, st.text);
                    ui.text(&total, FontId::UI, 13.0, st.text_muted);
                });
                let (segments, shades, buffer) = usage_segments(st, fraction);
                Meter::new(&segments).markers(&[(0.85, st.warning)]).height(6.0).show(ui);
                for (label, share, shade) in [("Setup", 0.1, shades[0]), ("Conversation", 0.067, shades[1]), ("Thinking", 0.144, shades[2]), ("Tools", 0.689, shades[3])] {
                    let n = (used as f32 * share) as u64;
                    LegendRow::new(label).swatch(Swatch::Fill(shade)).share(n, 1_000_000).show(ui);
                }
                ui.legend_note("write 62K · eval 36K · read 33K · 4 more");
                ui.separator();
                let left = format!("{} left before auto-compact at 85%", plumeui::ui::format_count(((0.85 - fraction).max(0.0) * 1_000_000.0) as u64));
                LegendRow::new(&left).swatch(Swatch::Fill(buffer)).muted().show(ui);
                ui.horizontal(|ui| {
                    compact = Button::new("Compact now").kind(ButtonKind::Outline).show(ui).clicked;
                    ui.shortcut("Ctrl+Shift+K");
                    ui.right_to_left(|ui| details = Button::new("Details").kind(ButtonKind::Link).chevron().show(ui).clicked);
                });
            });
        if compact {
            self.card_open = false;
            self.compacting_since = Some(ui.input().time);
        }
        if details {
            self.card_open = false;
            self.details_open = true;
        }
    }

    fn context_details(&mut self, ui: &mut Ui, st: &Style) {
        let fraction = self.context;
        let used = (fraction * 1_000_000.0) as u64;
        let mut close = false;
        let mut compact = false;
        Dialog::new("Context")
            .id("flock_context_details")
            .subtitle("opus-5-5 · this chat")
            .hint("Esc")
            .width(660.0)
            .padding(20.0)
            .spacing(2.0)
            .open(&mut self.details_open)
            .show_with_footer(
                ui,
                |ui| {
                    let (segments, shades, buffer) = usage_segments(st, fraction);
                    ui.horizontal(|ui| {
                        ui.text(&plumeui::ui::format_count(used), FontId::UI_SEMIBOLD, 30.0, st.text);
                        ui.text(&format!("of 1M · {}", plumeui::ui::format_percent(fraction)), FontId::UI, 14.0, st.text_muted);
                    });
                    Meter::new(&segments).markers(&[(0.85, st.warning)]).height(8.0).show(ui);
                    ui.add_space(10.0);
                    let share = |s: f32| (used as f32 * s) as u64;
                    let rows: [(u8, &str, u64, Option<Color>); 14] = [
                        (0, "Setup", share(0.1), Some(shades[0])),
                        (1, "System prompt", share(0.06), None),
                        (1, "Built-in tools", share(0.04), None),
                        (1, "Instruction files", 0, None),
                        (0, "Conversation", share(0.067), Some(shades[1])),
                        (1, "Assistant messages", share(0.037), None),
                        (1, "User / developer messages", share(0.03), None),
                        (0, "Thinking", share(0.144), Some(shades[2])),
                        (0, "Tools", share(0.689), Some(shades[3])),
                        (1, "Tool output", share(0.52), None),
                        (2, "write", share(0.23), None),
                        (1, "Tool calls", share(0.17), None),
                        (0, "Auto-compact buffer", 150_000, Some(buffer)),
                        (0, "Free", 1_000_000 - used.min(850_000) - 150_000, None),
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
                        close = Button::new("Done").kind(ButtonKind::Primary).show(ui).clicked;
                        compact = Button::new("Compact now").kind(ButtonKind::Outline).show(ui).clicked;
                    });
                },
            );
        if close || compact {
            self.details_open = false;
        }
        if compact {
            self.compacting_since = Some(ui.input().time);
        }
    }
}

#[derive(Clone, Copy)]
enum QueueAction {
    Send,
    Edit,
    Drop,
}

/// The context bar's segments for `fraction` used: the used groups (graded shades), the
/// free space, then the auto-compact buffer. Also returns the shades and the buffer color.
fn usage_segments(st: &Style, fraction: f32) -> ([(f32, Color); 6], [Color; 4], Color) {
    let shades = [Meter::shade(st, 0.9), Meter::shade(st, 0.7), Meter::shade(st, 0.5), Meter::shade(st, 0.34)];
    let buffer = over(Color::hex(0x2a2a2a), st.warning, 0.22);
    let parts = [0.1, 0.067, 0.144, 0.689];
    let used = fraction.min(0.85);
    let segments = [
        (used * parts[0], shades[0]),
        (used * parts[1], shades[1]),
        (used * parts[2], shades[2]),
        (used * parts[3], shades[3]),
        (0.85 - used, Color::TRANSPARENT),
        (0.15, buffer),
    ];
    (segments, shades, buffer)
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
        for line in ["Thinks longer on hard steps. Slower and costs more than Med.", "Applies from your next message."] {
            ui.text(line, FontId::UI, 11.5, st.text_muted);
        }
    });
}

// ---------------------------------------------------------------------------
// Conversation rows

fn agents_banner(ui: &mut Ui, breathe: &Keyframes<f32>) {
    let st = ui.style().clone();
    let r = ui.allocate(vec2(ui.available_width(), 31.0));
    ui.painter().rect_bordered(r, 10.0, glass(st.accent, 0.05, PANE_BG), 1.0, glass(st.accent, 0.14, PANE_BG));
    let mid = r.center().y;
    // The pulse: a silver dot that breathes while agents work.
    let alpha = ui.keyframes("flock_pulse", breathe);
    ui.painter().rect(Rect::from_center_size(vec2(r.min.x + 16.0, mid), vec2(8.0, 8.0)), 4.0, st.accent.with_alpha(alpha));
    let x = r.min.x + 29.0;
    let lead = "2 agents working in the background";
    let w = ui.text_width(lead, FontId::UI, 12.5);
    ui.paint_text(Rect::from_xywh(x, mid - 9.0, w + 2.0, 18.0), Align::Left, lead, FontId::UI_SEMIBOLD, 12.5, st.text);
    let detail = Rect::from_min_max(vec2(x + w + 12.0, mid - 9.0), vec2(r.max.x - 110.0, mid + 9.0));
    ui.paint_text_truncated(detail, Align::Left, "Worker editing settings.rs · Reviewer waiting for it", FontId::UI, 12.0, st.text_secondary);
    // Who: two overlapping agent dots, then "Watch ›".
    let watch_x = r.max.x - 68.0;
    for (i, color) in [st.accent, Color::hex(0x9db8d6)].into_iter().enumerate().rev() {
        let c = vec2(watch_x - 30.0 + i as f32 * 10.0, mid);
        ui.painter().rect(Rect::from_center_size(c, vec2(14.0, 14.0)), 7.0, Color::hex(0x1e1e1e));
        ui.painter().rect(Rect::from_center_size(c, vec2(12.0, 12.0)), 6.0, color);
    }
    ui.paint_text(Rect::from_xywh(watch_x, mid - 9.0, 40.0, 18.0), Align::Left, "Watch", FontId::UI, 11.5, st.text_muted);
    ui.paint_glyph(Glyph::ChevronRight, vec2(r.max.x - 17.0, mid), 11.0, st.text_muted);
}

fn folded_turn(ui: &mut Ui, icons: &Icons, text: &str, note: &str, age: &str) {
    let st = ui.style().clone();
    let r = ui.allocate(vec2(ui.available_width(), 19.0));
    let mid = r.center().y;
    ui.paint_icon(vec2(r.min.x + 16.0, mid), 12.0, icons.chevron_right, st.text_muted);
    let age_w = ui.text_width(age, FontId::UI, 12.0);
    let note_w = ui.text_width(note, FontId::UI, 12.0);
    let text_w = (r.width() - 30.0 - note_w - age_w - 40.0).max(0.0);
    let t = Rect::from_xywh(r.min.x + 30.0, r.min.y, text_w, 19.0);
    ui.paint_text_truncated(t, Align::Left, text, FontId::UI, 12.5, st.text_secondary);
    let shown = ui.text_width(text, FontId::UI, 12.5).min(text_w);
    ui.paint_text(Rect::from_xywh(t.min.x + shown + 8.0, r.min.y, note_w + 2.0, 19.0), Align::Left, note, FontId::UI, 12.0, st.text_muted);
    ui.paint_text(Rect::from_min_max(r.min, r.max - vec2(10.0, 0.0)), Align::Right, age, FontId::UI, 12.0, st.text_muted);
}

fn user_message(ui: &mut Ui, icons: &Icons, text: &str, age: &str) {
    let st = ui.style().clone();
    let w = ui.available_width();
    let age_w = ui.text_width(age, FontId::UI, 12.0);
    let text_w = w - 12.0 - 20.0 - 10.0 - 10.0 - age_w - 12.0;
    let text_h = ui.text_wrapped_height(text, FontId::UI, BODY_SIZE, BODY_LINE, text_w);
    let r = ui.allocate(vec2(w, text_h + 20.0));
    ui.painter().rect(r, 12.0, glass(Color::WHITE, 0.045, PANE_BG));
    // Avatar: the user, as a round person glyph.
    let av = Rect::from_xywh(r.min.x + 12.0, r.min.y + 10.0 + (BODY_LINE - 20.0) * 0.5, 20.0, 20.0);
    ui.painter().rect_bordered(av, 10.0, HOVER, 1.0, glass(Color::WHITE, 0.10, PANE_BG));
    ui.paint_icon(av.center(), 12.0, icons.user, st.text_secondary);
    let body = Rect::from_xywh(av.max.x + 10.0, r.min.y + 10.0, text_w, text_h);
    ui.child(body, |ui| ui.text_wrapped(text, FontId::UI, BODY_SIZE, BODY_LINE, st.text));
    let age_rect = Rect::from_xywh(r.max.x - 12.0 - age_w, r.min.y + 10.0, age_w, BODY_LINE);
    ui.paint_text(age_rect, Align::Right, age, FontId::UI, 12.0, st.text_muted);
}

fn worked(ui: &mut Ui, icons: &Icons, seconds: u32, tool: &str, what: &str) {
    let st = ui.style().clone();
    let r = ui.allocate(vec2(ui.available_width(), 16.0));
    let mid = r.center().y;
    ui.paint_icon(vec2(r.min.x + 6.0, mid), 12.0, icons.chevron_right, st.text_muted);
    let mut x = r.min.x + 19.0;
    let label = format!("Worked {seconds}s");
    let mut part = |ui: &mut Ui, text: &str, font: FontId, size: f32, color: Color, gap: f32| {
        let w = ui.text_width(text, font, size);
        ui.paint_text(Rect::from_xywh(x, r.min.y, w + 1.0, 16.0), Align::Left, text, font, size, color);
        x += w + gap;
    };
    part(ui, &label, FontId::UI_SEMIBOLD, 12.0, st.text_secondary, 7.0);
    part(ui, "·", FontId::UI, 12.0, st.text_muted, 7.0);
    ui.paint_icon(vec2(x + 6.0, mid), 12.0, icons.image, st.text_muted);
    x += 19.0;
    let mut part = |ui: &mut Ui, text: &str, font: FontId, size: f32, color: Color| {
        let w = ui.text_width(text, font, size);
        ui.paint_text(Rect::from_xywh(x, r.min.y, w + 1.0, 16.0), Align::Left, text, font, size, color);
        x += w + 7.0;
    };
    part(ui, tool, FontId::MONO, 12.0, st.text_secondary);
    part(ui, what, FontId::UI, 12.0, st.text_muted);
}

fn answer(ui: &mut Ui, text: &str, streaming: bool, wave: &Keyframes<f32>) {
    let st = ui.style().clone();
    // Leave room for the typing dots at the end of the last line.
    let w = ui.available_width() - if streaming { 32.0 } else { 0.0 };
    let h = ui.text_wrapped_height(text, FontId::UI, BODY_SIZE, BODY_LINE, w);
    let r = ui.allocate(vec2(ui.available_width(), h));
    ui.child(Rect::from_min_size(r.min, vec2(w, h)), |ui| ui.text_wrapped(text, FontId::UI, BODY_SIZE, BODY_LINE, st.text));
    if streaming {
        // Three dots that pulse one after another.
        let t = ui.keyframes("flock_typing", wave);
        for i in 0..3 {
            let phase = (t - i as f32 * 0.18).rem_euclid(1.0);
            let pulse = 0.33 + 0.67 * (1.0 - (phase * 2.0 - 1.0).abs());
            let c = vec2(r.max.x - 26.0 + i as f32 * 9.0, r.max.y - 7.5);
            ui.painter().rect(Rect::from_center_size(c, vec2(5.0, 5.0)), 2.5, st.text_muted.with_alpha(pulse));
        }
    }
}

fn image_card(ui: &mut Ui, icons: &Icons, shot: Option<ImageId>, name: &str, about: &str) {
    let st = ui.style().clone();
    let w = ui.available_width().min(520.0);
    let r = ui.allocate(vec2(w, 237.0));
    ui.painter().rect_bordered(r, 12.0, glass(Color::WHITE, 0.024, PANE_BG), 1.0, glass(Color::WHITE, 0.13, PANE_BG));
    let well = Rect::from_xywh(r.min.x + 1.0, r.min.y + 1.0, r.width() - 2.0, 206.0);
    ui.painter().rect(well, Corners([11.0, 11.0, 0.0, 0.0]), glass(Color::BLACK, 0.19, PANE_BG));
    if let Some(shot) = shot {
        let img = Rect::from_center_size(well.center(), vec2(250.0, 199.0));
        ui.painter().image(img, shot, 10.0, Color::WHITE);
    }
    let cap = Rect::from_min_max(vec2(r.min.x + 12.0, well.max.y), vec2(r.max.x - 12.0, r.max.y));
    let mid = cap.center().y;
    ui.paint_icon(vec2(cap.min.x + 6.0, mid), 12.0, icons.image, st.text_muted);
    let name_w = ui.text_width(name, FontId::UI, 12.0);
    ui.paint_text(Rect::from_xywh(cap.min.x + 20.0, cap.min.y, name_w + 2.0, cap.height()), Align::Left, name, FontId::UI, 12.0, st.text_secondary);
    let about_r = Rect::from_min_max(vec2(cap.min.x + 28.0 + name_w, cap.min.y), vec2(cap.max.x - 90.0, cap.max.y));
    ui.paint_text_truncated(about_r, Align::Left, about, FontId::UI, 12.0, st.text_muted);
    // Open and copy, on the right.
    let open = Rect::from_xywh(cap.max.x - 85.0, cap.min.y, 50.0, cap.height());
    let resp = ui.interact(open, ui.make_id(("image_open", name)), Sense::CLICK);
    let hover = ui.animate_bool(("image_open_hover", name), resp.hovered);
    let color = st.text_muted.lerp(st.text, hover);
    ui.paint_text(open, Align::Left, "Open", FontId::UI, 11.5, color);
    ui.paint_icon(vec2(open.min.x + 43.0, mid), 11.0, icons.external_link, color);
    small_icon_button_at(ui, icons.copy, ("image_copy", name), Rect::from_center_size(vec2(cap.max.x - 6.0, mid), vec2(22.0, 22.0)));
}

/// A file attached to the composer: thumbnail and name.
fn file_chip(ui: &mut Ui, name: &str) {
    let st = ui.style().clone();
    let w = 2.0 + 18.0 + 6.0 + ui.text_width(name, FontId::UI, 11.5) + 7.0;
    let r = ui.allocate(vec2(w, 22.0));
    ui.painter().rect(r, 6.0, glass(Color::WHITE, 0.05, PANE_BG));
    ui.painter().rect(Rect::from_xywh(r.min.x + 2.0, r.min.y + 2.0, 18.0, 18.0), 4.0, Color::hex(0x4a4a4a));
    ui.paint_text(Rect::from_min_max(vec2(r.min.x + 26.0, r.min.y), r.max), Align::Left, name, FontId::UI, 11.5, st.text_secondary);
}

/// A 22px icon button (queue rows, attachments): fills on hover.
fn small_icon_button(ui: &mut Ui, icon: IconId, id: impl Hash) -> bool {
    let r = ui.allocate(vec2(22.0, 22.0));
    small_icon_button_at(ui, icon, id, r)
}

fn small_icon_button_at(ui: &mut Ui, icon: IconId, id: impl Hash, r: Rect) -> bool {
    let st = ui.style().clone();
    let id = ui.make_id(id);
    let resp = ui.interact(r, id, Sense::CLICK);
    let hover = ui.animate_bool(id, resp.hovered);
    if hover > 0.0 {
        ui.painter().rect(r, 7.0, HOVER.with_alpha(hover));
    }
    ui.paint_icon(r.center(), 12.0, icon, st.text_muted.lerp(st.text, hover));
    resp.clicked
}
