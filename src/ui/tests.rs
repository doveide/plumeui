//! Drives `Context` with synthetic input and a fake text measurer.

use super::*;
use crate::anim::{Motion, Pace};
use crate::geom::{vec2, Color, Rect, Vec2};
use crate::input::{Event, FrameInput, FrameOutput, Key, Modifiers, PointerButton};
use crate::text::FontId;
use crate::test_alloc::allocations;

/// Monospaced stand-in for `Fonts`: every char is `size * 0.5` wide.
pub(crate) struct FakeFonts;

impl TextMeasure for FakeFonts {
    fn line_height(&self, _font: FontId, size: f32) -> f32 {
        size * 1.25
    }
    fn measure(&mut self, text: &str, font: FontId, size: f32) -> Vec2 {
        vec2(text.chars().count() as f32 * size * 0.5, self.line_height(font, size))
    }
    fn caret_offsets(&mut self, text: &str, _font: FontId, size: f32) -> Vec<f32> {
        (0..=text.chars().count()).map(|i| i as f32 * size * 0.5).collect()
    }
    fn truncate(&mut self, text: &str, _font: FontId, size: f32, max_width: f32) -> String {
        let n = (max_width / (size * 0.5)).max(0.0) as usize;
        if text.chars().count() <= n {
            text.to_string()
        } else {
            let mut s: String = text.chars().take(n.saturating_sub(1)).collect();
            s.push('…');
            s
        }
    }
}

/// Drives a `Context` frame by frame at 60 fps with synthetic input (shared with the
/// widgets' own test modules).
pub(crate) struct Harness {
    pub(crate) ctx: Context,
    pub(crate) fonts: FakeFonts,
    pub(crate) time: f64,
}

pub(crate) const SCREEN: Vec2 = vec2(1000.0, 700.0);

impl Harness {
    pub(crate) fn new() -> Harness {
        Harness { ctx: Context::new(), fonts: FakeFonts, time: 0.0 }
    }
    pub(crate) fn frame(&mut self, events: Vec<Event>, build: impl FnOnce(&mut Ui)) -> FrameOutput {
        self.frame_with(Modifiers::default(), events, build)
    }
    pub(crate) fn frame_with(&mut self, modifiers: Modifiers, events: Vec<Event>, build: impl FnOnce(&mut Ui)) -> FrameOutput {
        self.time += 1.0 / 60.0;
        let input = FrameInput {
            screen_size: SCREEN,
            scale_factor: 1.0,
            time: self.time,
            dt: 1.0 / 60.0,
            modifiers,
            events,
            window: Default::default(),
        };
        self.ctx.run_with(input, &mut self.fonts, build)
    }
}

pub(crate) fn mv(x: f32, y: f32) -> Event {
    Event::PointerMoved(vec2(x, y))
}
pub(crate) fn press(x: f32, y: f32) -> Event {
    Event::PointerButton { pos: vec2(x, y), button: PointerButton::Primary, pressed: true }
}
pub(crate) fn release(x: f32, y: f32) -> Event {
    Event::PointerButton { pos: vec2(x, y), button: PointerButton::Primary, pressed: false }
}
pub(crate) fn key(k: Key) -> Event {
    Event::Key { key: k, pressed: true }
}

/// Press at `from`, drag through `via`, release at `to`, one frame per step.
pub(crate) fn drag(h: &mut Harness, from: Vec2, to: Vec2, build: &mut dyn FnMut(&mut Ui)) {
    let via = from.lerp(to, 0.5);
    for ev in [mv(from.x, from.y), press(from.x, from.y), mv(via.x, via.y), mv(to.x, to.y), release(to.x, to.y)] {
        h.frame(vec![ev], |ui| build(ui));
    }
}

#[test]
fn window_moves_when_title_dragged() {
    let mut h = Harness::new();
    let mut open = true;
    let mut build = |ui: &mut Ui| {
        Window::new("W").open(&mut open).default_rect(Rect::from_xywh(100.0, 100.0, 300.0, 200.0)).show(ui, |ui| {
            ui.label("hello");
        });
    };
    h.frame(vec![], |ui| build(ui));
    drag(&mut h, vec2(150.0, 115.0), vec2(250.0, 165.0), &mut build);
    let r = h.ctx.window_rect(Window::new("W").window_id()).unwrap();
    assert_eq!(r.min, vec2(200.0, 150.0));
    assert_eq!(r.size(), vec2(300.0, 200.0));
}

#[test]
fn window_resizes_from_corner_with_min_size() {
    let mut h = Harness::new();
    let mut build = |ui: &mut Ui| {
        Window::new("R").default_rect(Rect::from_xywh(100.0, 100.0, 300.0, 200.0)).min_size(vec2(160.0, 100.0)).show(ui, |_| {});
    };
    h.frame(vec![], |ui| build(ui));
    // Bottom-right corner, dragged 50px out.
    drag(&mut h, vec2(398.0, 298.0), vec2(448.0, 348.0), &mut build);
    let id = Window::new("R").window_id();
    assert_eq!(h.ctx.window_rect(id).unwrap(), Rect::from_xywh(100.0, 100.0, 350.0, 250.0));
    // Left edge dragged far right stops at the min width.
    drag(&mut h, vec2(100.0, 200.0), vec2(600.0, 200.0), &mut build);
    let r = h.ctx.window_rect(id).unwrap();
    assert_eq!(r.width(), 160.0);
    assert_eq!(r.max.x, 450.0);
}

#[test]
fn window_blocks_input_and_raises_on_press() {
    let mut h = Harness::new();
    let mut clicks = 0;
    let mut build = |ui: &mut Ui| {
        ui.child(Rect::from_xywh(120.0, 150.0, 100.0, 30.0), |ui| {
            if ui.button("under").clicked {
                clicks += 1;
            }
        });
        Window::new("A").default_rect(Rect::from_xywh(100.0, 100.0, 300.0, 200.0)).show(ui, |_| {});
        Window::new("B").default_rect(Rect::from_xywh(200.0, 150.0, 300.0, 200.0)).show(ui, |_| {});
    };
    h.frame(vec![], |ui| build(ui));
    // Click where the button lies under window A.
    for ev in [mv(130.0, 160.0), press(130.0, 160.0), release(130.0, 160.0)] {
        h.frame(vec![ev], |ui| build(ui));
    }
    drop(build);
    assert_eq!(clicks, 0);

    let a = Window::new("A").window_id();
    let b = Window::new("B").window_id();
    let build = |ui: &mut Ui| {
        Window::new("A").default_rect(Rect::from_xywh(100.0, 100.0, 300.0, 200.0)).show(ui, |_| {});
        Window::new("B").default_rect(Rect::from_xywh(200.0, 150.0, 300.0, 200.0)).show(ui, |_| {});
    };
    // The press on A's body above raised A.
    assert_eq!(h.ctx.window_order.last(), Some(&a));
    // Press on B's visible part raises B.
    for ev in [mv(450.0, 320.0), press(450.0, 320.0), release(450.0, 320.0)] {
        h.frame(vec![ev], |ui| build(ui));
    }
    assert_eq!(h.ctx.window_order.last(), Some(&b));
    // Press in the overlap: B is on top and stays in front.
    for ev in [mv(300.0, 250.0), press(300.0, 250.0), release(300.0, 250.0)] {
        h.frame(vec![ev], |ui| build(ui));
    }
    assert_eq!(h.ctx.window_order.last(), Some(&b));
    // Press on A's visible part raises it.
    for ev in [mv(120.0, 250.0), press(120.0, 250.0), release(120.0, 250.0)] {
        h.frame(vec![ev], |ui| build(ui));
    }
    assert_eq!(h.ctx.window_order.last(), Some(&a));
}

#[test]
fn button_click_and_idle() {
    let mut h = Harness::new();
    let mut clicks = 0;
    let mut build = |ui: &mut Ui| {
        if ui.button("Go").clicked {
            clicks += 1;
        }
    };
    let out = h.frame(vec![], |ui| build(ui));
    assert!(!out.repaint, "first frame with no input must not ask for more frames");
    // Hover animates, then settles.
    let out = h.frame(vec![mv(10.0, 10.0)], |ui| build(ui));
    assert!(out.repaint);
    let mut settled = false;
    for _ in 0..20 {
        if !h.frame(vec![], |ui| build(ui)).repaint {
            settled = true;
            break;
        }
    }
    assert!(settled, "hover animation must settle so the app idles");
    h.frame(vec![press(10.0, 10.0)], |ui| build(ui));
    h.frame(vec![release(10.0, 10.0)], |ui| build(ui));
    drop(build);
    assert_eq!(clicks, 1);
}

#[test]
fn text_edit_typing_selection_and_submit() {
    let mut h = Harness::new();
    let mut text = String::from("ab");
    let mut submitted = false;
    let build = |events_note: &mut bool, text: &mut String, ui: &mut Ui| {
        let r = ui.text_edit(text);
        if r.submitted {
            *events_note = true;
        }
    };
    h.frame(vec![], |ui| build(&mut submitted, &mut text, ui));
    // Click far right of the text: caret goes to the end.
    for ev in [mv(500.0, 16.0), press(500.0, 16.0), release(500.0, 16.0)] {
        h.frame(vec![ev], |ui| build(&mut submitted, &mut text, ui));
    }
    assert!(h.ctx.focus.is_some());
    h.frame(vec![Event::Text("c".into()), Event::Text("d".into()), key(Key::Backspace)], |ui| {
        build(&mut submitted, &mut text, ui)
    });
    assert_eq!(text, "abc");
    h.frame(vec![key(Key::Left), key(Key::Left), Event::Text("X".into())], |ui| build(&mut submitted, &mut text, ui));
    assert_eq!(text, "aXbc");
    h.frame(vec![key(Key::Home), key(Key::Delete), key(Key::End), Event::Text("!".into())], |ui| {
        build(&mut submitted, &mut text, ui)
    });
    assert_eq!(text, "Xbc!");
    // Shift+Left twice selects "c!", typing replaces it.
    let input_mods = Modifiers { shift: true, ..Modifiers::default() };
    h.time += 1.0 / 60.0;
    let input = FrameInput {
        screen_size: SCREEN,
        scale_factor: 1.0,
        time: h.time,
        dt: 1.0 / 60.0,
        modifiers: input_mods,
        events: vec![key(Key::Left), key(Key::Left)],
        window: Default::default(),
    };
    h.ctx.run_with(input, &mut h.fonts, |ui| build(&mut submitted, &mut text, ui));
    h.frame(vec![Event::Text("?".into())], |ui| build(&mut submitted, &mut text, ui));
    assert_eq!(text, "Xb?");
    assert!(!submitted);
    h.frame(vec![key(Key::Enter)], |ui| build(&mut submitted, &mut text, ui));
    assert!(submitted);
    assert!(h.ctx.focus.is_none());
    // Unfocused: typing does nothing.
    h.frame(vec![Event::Text("z".into())], |ui| build(&mut submitted, &mut text, ui));
    assert_eq!(text, "Xb?");
}

#[test]
fn text_edit_focus_request_clipboard_and_paste() {
    let mut h = Harness::new();
    let mut text = String::from("dove");
    let id = Id::new("rename");
    let ctrl = Modifiers { ctrl: true, ..Modifiers::default() };
    let build = |text: &mut String, ui: &mut Ui| {
        TextEdit::new(text).id(id).show(ui);
    };
    // A requested focus selects everything: Ctrl+C copies it all, Ctrl+X also removes it.
    h.frame(vec![], |ui| {
        ui.request_focus(id);
        build(&mut text, ui)
    });
    let out = h.frame_with(ctrl, vec![key(Key::C)], |ui| build(&mut text, ui));
    assert_eq!(out.copied_text.as_deref(), Some("dove"));
    assert_eq!(text, "dove");
    let out = h.frame_with(ctrl, vec![key(Key::X)], |ui| build(&mut text, ui));
    assert_eq!(out.copied_text.as_deref(), Some("dove"));
    assert_eq!(text, "");
    // Nothing selected: Ctrl+C copies nothing.
    let out = h.frame_with(ctrl, vec![key(Key::C)], |ui| build(&mut text, ui));
    assert_eq!(out.copied_text, None);
    // A pasted line break becomes a space in a single-line field; the trailing one goes.
    h.frame(vec![Event::Paste("new\r\nwindow\n".into())], |ui| build(&mut text, ui));
    assert_eq!(text, "new window");
    assert_eq!(h.ctx.focus, Some(id));
}

/// The text runs a frame paints, with their alpha.
pub(crate) fn text_runs(out: &FrameOutput) -> Vec<(String, f32)> {
    let list = &out.draw_list;
    list.commands
        .iter()
        .filter_map(|c| match c {
            crate::paint::Command::Text(t) => Some((list.text_of(t).to_string(), t.color.a)),
            _ => None,
        })
        .collect()
}

#[test]
fn typed_text_fades_in_at_the_style_pace() {
    let id = Id::new("field");
    let run = |pace: Pace| {
        let mut h = Harness::new();
        h.ctx.style_mut().pace = pace;
        let mut text = String::from("dove");
        let build = |text: &mut String, ui: &mut Ui| {
            TextEdit::new(text).id(id).show(ui);
        };
        h.frame(vec![], |ui| {
            ui.request_focus(id);
            build(&mut text, ui)
        });
        h.frame(vec![key(Key::End), key(Key::Left), Event::Text("s".into())], |ui| build(&mut text, ui));
        let typed = h.frame(vec![], |ui| build(&mut text, ui));
        let mut last = h.frame(vec![], |ui| build(&mut text, ui));
        for _ in 0..30 {
            last = h.frame(vec![], |ui| build(&mut text, ui));
        }
        assert_eq!(text, "dovse");
        (text_runs(&typed), text_runs(&last), !last.repaint)
    };
    // The typed char is painted on its own, fading in, between the text around it...
    let (typing, done, settled) = run(Pace::Balanced);
    assert_eq!(typing.iter().map(|(s, _)| s.as_str()).collect::<Vec<_>>(), ["dov", "s", "e"]);
    assert!(typing[1].1 > 0.0 && typing[1].1 < 1.0, "{typing:?}");
    // ...then the text is one run again, and nothing is left to animate.
    assert_eq!(done, [("dovse".to_string(), 1.0)]);
    assert!(settled);
    // Fast: no fade at all.
    let (typing, _, _) = run(Pace::Fast);
    assert_eq!(typing, [("dovse".to_string(), 1.0)]);
}

#[test]
fn number_field_drag_and_type() {
    let mut h = Harness::new();
    let mut v = 10.0;
    let mut build = |ui: &mut Ui| {
        NumberField::new(&mut v).speed(0.5).range(0.0, 100.0).show(ui);
    };
    h.frame(vec![], |ui| build(ui));
    drag(&mut h, vec2(60.0, 16.0), vec2(100.0, 16.0), &mut build);
    // 40px * 0.5 = +20.
    drop(build);
    assert_eq!(v, 30.0);

    let mut build = |ui: &mut Ui| {
        NumberField::new(&mut v).speed(0.5).range(0.0, 100.0).show(ui);
    };
    for ev in [mv(60.0, 16.0), press(60.0, 16.0), release(60.0, 16.0)] {
        h.frame(vec![ev], |ui| build(ui));
    }
    // Everything is selected after the click; typing replaces it.
    h.frame(vec![Event::Text("42".into())], |ui| build(ui));
    h.frame(vec![key(Key::Enter)], |ui| build(ui));
    drop(build);
    assert_eq!(v, 42.0);
}

#[test]
fn segmented_toggle_chip_combo() {
    let mut h = Harness::new();
    let mut seg = 0usize;
    let mut on = false;
    let mut chip = false;
    let mut choice = 0usize;
    let mut build = |ui: &mut Ui| {
        ui.segmented(&mut seg, &["Wired", "Open"]); // y 0..30, two halves of 1000px
        ui.toggle(&mut on); // y 36..56
        ui.chip(&mut chip, "Web"); // y 62..88
        ui.combo(&mut choice, &["None", "Alpha", "Beta"]); // y 94..126
        ui.label("below");
    };
    h.frame(vec![], |ui| build(ui));
    let click = |h: &mut Harness, x: f32, y: f32, build: &mut dyn FnMut(&mut Ui)| {
        for ev in [mv(x, y), press(x, y), release(x, y)] {
            h.frame(vec![ev], |ui| build(ui));
        }
    };
    click(&mut h, 750.0, 15.0, &mut build);
    click(&mut h, 10.0, 46.0, &mut build);
    click(&mut h, 10.0, 75.0, &mut build);
    // Open the combo, pick the third item (popup items start at y = 126 + 4 + 4).
    click(&mut h, 100.0, 110.0, &mut build);
    click(&mut h, 100.0, 134.0 + 2.0 * 28.0 + 14.0, &mut build);
    // Open again and close with an outside click: nothing changes.
    click(&mut h, 100.0, 110.0, &mut build);
    assert!(h.ctx.open_popup.is_some());
    click(&mut h, 900.0, 600.0, &mut build);
    assert!(h.ctx.open_popup.is_none());
    drop(build);
    assert_eq!(seg, 1);
    assert!(on);
    assert!(chip);
    assert_eq!(choice, 2);
}

#[test]
fn scroll_area_scrolls_and_clamps() {
    let mut h = Harness::new();
    let build = |ui: &mut Ui| {
        ui.child(Rect::from_xywh(0.0, 0.0, 300.0, 200.0), |ui| {
            ui.scroll_area("list", |ui| {
                for i in 0..50 {
                    ui.label(&format!("row {i}"));
                }
            });
        });
    };
    h.frame(vec![], |ui| build(ui));
    h.frame(vec![mv(100.0, 100.0)], |ui| build(ui));
    h.frame(vec![Event::Scroll(vec2(0.0, -120.0))], |ui| build(ui));
    let id = Id::ROOT.with(("auto", 1u64)).with(("scroll", "list"));
    let st = h.ctx.scroll[&id];
    assert_eq!(st.offset, 120.0);
    h.frame(vec![Event::Scroll(vec2(0.0, -100000.0))], |ui| build(ui));
    let st = h.ctx.scroll[&id];
    assert!((st.offset - (st.content_height - 200.0)).abs() < 0.01);
}

fn tabs_of<T: Clone>(n: &DockNode<T>) -> Vec<T> {
    match n {
        DockNode::Tabs(t) => t.tabs.clone(),
        DockNode::Split { .. } => panic!("expected tabs"),
    }
}

#[test]
fn dragging_tab_onto_right_indicator_splits() {
    let mut h = Harness::new();
    let mut dock = DockState::new(vec!["A".to_string(), "B".to_string()]);
    let mut build = |ui: &mut Ui| {
        ui.dock_area(&mut dock, Rect::from_xywh(0.0, 0.0, 1000.0, 700.0), |ui, tab| {
            ui.label(tab);
        });
    };
    h.frame(vec![], |ui| build(ui));
    // Tab "B": tab A spans x 6..58.75 (12 + text + 22 close + 12), B starts at 60.75.
    drag(&mut h, vec2(70.0, 18.0), vec2(540.0, 350.0), &mut build);
    drop(build);
    match &dock.root {
        DockNode::Split { axis, fraction, children } => {
            assert_eq!(*axis, Axis::Horizontal);
            assert_eq!(*fraction, 0.5);
            assert_eq!(tabs_of(&children[0]), vec!["A".to_string()]);
            assert_eq!(tabs_of(&children[1]), vec!["B".to_string()]);
        }
        _ => panic!("root should be split"),
    }
}

#[test]
fn tab_floats_and_docks_back() {
    let mut h = Harness::new();
    let mut dock = DockState::new(vec!["A".to_string(), "B".to_string()]);
    let mut build = |ui: &mut Ui| {
        ui.dock_area(&mut dock, Rect::from_xywh(0.0, 0.0, 1000.0, 700.0), |ui, tab| {
            ui.label(tab);
        });
    };
    h.frame(vec![], |ui| build(ui));
    // Drop away from every indicator: becomes a floating window at the pointer.
    drag(&mut h, vec2(70.0, 18.0), vec2(300.0, 500.0), &mut build);
    h.frame(vec![], |ui| build(ui));
    drop(build);
    assert_eq!(dock.floating.len(), 1);
    assert_eq!(tabs_of(&dock.floating[0].root), vec!["B".to_string()]);
    assert_eq!(tabs_of(&dock.root), vec!["A".to_string()]);
    let title = dock.floating[0].rect.min + vec2(40.0, 14.0);

    // Drag the floating window's title onto the left outer indicator.
    let mut build = |ui: &mut Ui| {
        ui.dock_area(&mut dock, Rect::from_xywh(0.0, 0.0, 1000.0, 700.0), |ui, tab| {
            ui.label(tab);
        });
    };
    drag(&mut h, title, vec2(27.0, 350.0), &mut build);
    drop(build);
    assert!(dock.floating.is_empty());
    match &dock.root {
        DockNode::Split { axis, children, .. } => {
            assert_eq!(*axis, Axis::Horizontal);
            assert_eq!(tabs_of(&children[0]), vec!["B".to_string()]);
            assert_eq!(tabs_of(&children[1]), vec!["A".to_string()]);
        }
        _ => panic!("root should be split"),
    }
}

#[test]
fn splitter_drag_and_collapse() {
    let mut h = Harness::new();
    let mut dock = DockState::new(vec!["A".to_string()]);
    let root = dock.root_id();
    let right = dock.split(root, Side::Right, 0.5, vec!["B".to_string()]).unwrap();
    let mut build = |ui: &mut Ui| {
        ui.dock_area(&mut dock, Rect::from_xywh(0.0, 0.0, 1000.0, 700.0), |_, _| {});
    };
    h.frame(vec![], |ui| build(ui));
    drag(&mut h, vec2(500.0, 300.0), vec2(300.0, 300.0), &mut build);
    drop(build);
    match &dock.root {
        DockNode::Split { fraction, .. } => assert!((fraction - 0.3).abs() < 1e-4),
        _ => panic!(),
    }
    // Removing the last tab of a group collapses the split.
    assert_eq!(dock.remove_tab(right, 0), Some("B".to_string()));
    assert_eq!(tabs_of(&dock.root), vec!["A".to_string()]);
}

#[test]
fn canvas_zooms_around_pointer_and_pans() {
    let mut h = Harness::new();
    let mut cs = CanvasState::default();
    let mut build = |ui: &mut Ui| {
        ui.canvas("c", &mut cs, |ui, t| {
            ui.wire(t.to_screen(vec2(0.0, 0.0)), t.to_screen(vec2(100.0, 50.0)), Color::WHITE, true, true);
        });
    };
    h.frame(vec![], |ui| build(ui));
    h.frame(vec![mv(400.0, 300.0)], |ui| build(ui));
    h.frame(vec![Event::Scroll(vec2(0.0, 200.0))], |ui| build(ui));
    drop(build);
    assert!(cs.zoom > 1.0);
    let t = CanvasTransform { rect: Rect::from_min_size(Vec2::ZERO, SCREEN), offset: cs.offset, zoom: cs.zoom };
    let p = t.to_canvas(vec2(400.0, 300.0));
    assert!((p - vec2(400.0, 300.0)).length() < 1e-3, "point under pointer must stay fixed");

    let before = cs.offset;
    let mut build = |ui: &mut Ui| {
        ui.canvas("c", &mut cs, |_, _| {});
    };
    drag(&mut h, vec2(400.0, 300.0), vec2(450.0, 320.0), &mut build);
    drop(build);
    assert_eq!(cs.offset - before, vec2(50.0, 20.0));
}

#[test]
fn layers_are_painted_back_to_front() {
    let mut h = Harness::new();
    let out = h.frame(vec![], |ui| {
        Window::new("Top").blur(false).show(ui, |_| {});
        ui.painter().rect(Rect::from_xywh(0.0, 0.0, 10.0, 10.0), 0.0, Color::BLACK);
    });
    // The background rect comes first even though it was painted after the window.
    match &out.draw_list.commands[0] {
        crate::paint::Command::Rect(r) => assert_eq!(r.rect, Rect::from_xywh(0.0, 0.0, 10.0, 10.0)),
        c => panic!("unexpected first command {c:?}"),
    }
    let pushes = out.draw_list.commands.iter().filter(|c| matches!(c, crate::paint::Command::PushClip(_))).count();
    let pops = out.draw_list.commands.iter().filter(|c| matches!(c, crate::paint::Command::PopClip)).count();
    assert_eq!(pushes, pops);
}

#[test]
fn tab_drops_into_floating_container() {
    let mut h = Harness::new();
    let mut dock = DockState::new(vec!["A".to_string(), "B".to_string()]);
    dock.add_floating(vec!["C".to_string()], Rect::from_xywh(500.0, 200.0, 360.0, 260.0));
    let mut build = |ui: &mut Ui| {
        ui.dock_area(&mut dock, Rect::from_xywh(0.0, 0.0, 1000.0, 700.0), |ui, tab| {
            ui.label(tab);
        });
    };
    h.frame(vec![], |ui| build(ui));
    // The floating window's body is y 232..460, so its pane cross is centered at (680, 346).
    drag(&mut h, vec2(70.0, 18.0), vec2(680.0, 346.0), &mut build);
    drop(build);
    assert_eq!(dock.floating.len(), 1);
    assert_eq!(tabs_of(&dock.floating[0].root), vec!["C".to_string(), "B".to_string()]);
    assert_eq!(tabs_of(&dock.root), vec!["A".to_string()]);
}

#[test]
fn container_drops_into_another_container() {
    let mut h = Harness::new();
    let mut dock = DockState::new(vec!["A".to_string()]);
    dock.add_floating(vec!["C".to_string()], Rect::from_xywh(100.0, 300.0, 400.0, 300.0));
    dock.add_floating(vec!["D".to_string()], Rect::from_xywh(600.0, 100.0, 300.0, 200.0));
    let mut build = |ui: &mut Ui| {
        ui.dock_area(&mut dock, Rect::from_xywh(0.0, 0.0, 1000.0, 700.0), |ui, tab| {
            ui.label(tab);
        });
    };
    h.frame(vec![], |ui| build(ui));
    // First window's body: (100, 332)..(500, 600), center (300, 466); its right
    // indicator sits one step (40px) to the right.
    drag(&mut h, vec2(650.0, 114.0), vec2(340.0, 466.0), &mut build);
    h.frame(vec![], |ui| build(ui));
    drop(build);
    assert_eq!(dock.floating.len(), 1);
    match &dock.floating[0].root {
        DockNode::Split { axis, children, .. } => {
            assert_eq!(*axis, Axis::Horizontal);
            assert_eq!(tabs_of(&children[0]), vec!["C".to_string()]);
            assert_eq!(tabs_of(&children[1]), vec!["D".to_string()]);
        }
        _ => panic!("floating root should be split"),
    }
    assert_eq!(tabs_of(&dock.root), vec!["A".to_string()]);
}

#[test]
fn closing_tabs_and_floating_windows_reports_them() {
    let mut h = Harness::new();
    let mut dock = DockState::new(vec!["A".to_string(), "B".to_string()]);
    dock.add_floating(vec!["C".to_string()], Rect::from_xywh(500.0, 200.0, 360.0, 260.0));
    let mut closed: Vec<String> = Vec::new();
    let mut build = |ui: &mut Ui| {
        let out = ui.dock_area(&mut dock, Rect::from_xywh(0.0, 0.0, 1000.0, 700.0), |ui, tab| {
            ui.label(tab);
        });
        closed.extend(out.closed);
    };
    h.frame(vec![], |ui| build(ui));
    let click = |h: &mut Harness, x: f32, y: f32, build: &mut dyn FnMut(&mut Ui)| {
        for ev in [mv(x, y), press(x, y), release(x, y)] {
            h.frame(vec![ev], |ui| build(ui));
        }
    };
    // Tab B spans x 60.75..113.5 and y 5..32: its close button is centered at (99.5, 18.5).
    click(&mut h, 99.5, 18.5, &mut build);
    // The floating window's close button: 16px in from its top-right corner.
    click(&mut h, 844.0, 216.0, &mut build);
    drop(build);
    assert_eq!(closed, vec!["B".to_string(), "C".to_string()]);
    assert_eq!(tabs_of(&dock.root), vec!["A".to_string()]);
    assert!(dock.floating.is_empty());
}

#[test]
fn windows_snap_to_screen_and_each_other() {
    let mut h = Harness::new();
    let mut build = |ui: &mut Ui| {
        Window::new("A").default_rect(Rect::from_xywh(100.0, 100.0, 300.0, 200.0)).show(ui, |_| {});
        Window::new("B").default_rect(Rect::from_xywh(450.0, 100.0, 200.0, 200.0)).show(ui, |_| {});
    };
    let (a, b) = (Window::new("A").window_id(), Window::new("B").window_id());
    h.frame(vec![], |ui| build(ui));
    // B's left edge dropped 5px right of A's right edge snaps onto it.
    drag(&mut h, vec2(500.0, 115.0), vec2(455.0, 115.0), &mut build);
    assert_eq!(h.ctx.window_rect(b).unwrap().min, vec2(400.0, 100.0));
    // A's left edge 5px from the screen edge snaps to it.
    drag(&mut h, vec2(150.0, 115.0), vec2(55.0, 215.0), &mut build);
    assert_eq!(h.ctx.window_rect(a).unwrap().min, vec2(0.0, 200.0));
    // Dragged past the right edge: clamped on-screen.
    drag(&mut h, vec2(420.0, 115.0), vec2(1200.0, 115.0), &mut build);
    let r = h.ctx.window_rect(b).unwrap();
    assert_eq!(r.max.x, 1000.0);
    assert_eq!(r.size(), vec2(200.0, 200.0));
}

#[test]
fn closed_window_fades_out_then_goes_idle() {
    let mut h = Harness::new();
    let mut open = true;
    let mut shown = 0;
    let frame = |h: &mut Harness, open: &mut bool, shown: &mut i32| {
        h.frame(vec![], |ui| {
            if Window::new("W").open(open).show(ui, |_| {}).is_some() {
                *shown += 1;
            }
        })
    };
    let first = frame(&mut h, &mut open, &mut shown);
    assert!(first.repaint, "pop-in animates");
    for _ in 0..120 {
        frame(&mut h, &mut open, &mut shown);
    }
    assert!(!frame(&mut h, &mut open, &mut shown).repaint);
    open = false;
    shown = 0;
    // Still painted (fading) for a few frames, then gone and idle.
    let fading = frame(&mut h, &mut open, &mut shown);
    assert!(fading.repaint);
    assert!(fading.draw_list.commands.len() > 2);
    let mut last = fading;
    for _ in 0..120 {
        last = frame(&mut h, &mut open, &mut shown);
    }
    assert_eq!(shown, 0, "content is not built while closing");
    assert!(!last.repaint);
    assert!(last.draw_list.commands.is_empty());
}

#[test]
fn double_clicking_the_title_folds_a_window_up_and_back() {
    let mut h = Harness::new();
    let id = Window::new("F").window_id();
    let frame = |h: &mut Harness, ev: Vec<Event>| {
        let mut built = false;
        h.frame(ev, |ui| {
            Window::new("F").default_rect(Rect::from_xywh(100.0, 100.0, 300.0, 200.0)).show(ui, |_| built = true);
        });
        built
    };
    let settle = |h: &mut Harness| {
        let mut built = false;
        for _ in 0..60 {
            built = frame(h, vec![]);
        }
        built
    };
    assert!(settle(&mut h));
    let double_click = |h: &mut Harness| {
        for ev in [mv(150.0, 115.0), press(150.0, 115.0), release(150.0, 115.0), press(150.0, 115.0), release(150.0, 115.0)] {
            frame(h, vec![ev]);
        }
    };
    double_click(&mut h);
    assert!(h.ctx.window_collapsed(id));
    assert!(!settle(&mut h), "folded up, the content isn't built");
    let title_h = h.ctx.style().title_bar_height;
    let shows = h.ctx.window_rects.iter().find(|(w, _)| *w == id).unwrap().1;
    assert_eq!(shows, Rect::from_xywh(100.0, 100.0, 300.0, title_h), "only the title bar shows (and snaps)");
    assert_eq!(h.ctx.window_rect(id), Some(Rect::from_xywh(100.0, 100.0, 300.0, 200.0)), "it keeps its size");

    double_click(&mut h);
    assert!(!h.ctx.window_collapsed(id));
    assert!(settle(&mut h));

    // The app can do the same, and move it.
    h.ctx.set_window_collapsed(id, true);
    h.ctx.set_window_rect(id, Rect::from_xywh(400.0, 300.0, 250.0, 180.0));
    assert!(!settle(&mut h));
    assert_eq!(h.ctx.window_rect(id), Some(Rect::from_xywh(400.0, 300.0, 250.0, 180.0)));
}

#[test]
fn fast_pace_jumps_to_end_state() {
    let mut h = Harness::new();
    h.ctx.style_mut().pace = Pace::Fast;
    let mut on = false;
    let out = h.frame(vec![], |ui| {
        Window::new("W").show(ui, |ui| {
            ui.toggle(&mut on);
        });
        let v = ui.animate("x", 10.0f32, Motion::SMOOTH);
        assert_eq!(v, 10.0);
        assert_eq!(ui.presence("p", true, Motion::SMOOTH), Some(1.0));
        ui.overlay("o", |ui| ui.painter().rect(Rect::from_min_size(vec2(10.0, 10.0), vec2(50.0, 20.0)), 4.0, Color::WHITE));
    });
    // No pop-in transform or opacity, and nothing left to animate.
    assert!(!out.repaint);
    assert!(!out.draw_list.commands.iter().any(|c| matches!(c, crate::paint::Command::PushOpacity(_))));
}

#[test]
fn two_dock_areas_are_independent() {
    let mut h = Harness::new();
    let mut left = DockState::new(vec!["A".to_string(), "B".to_string()]);
    let mut right = DockState::new(vec!["C".to_string(), "D".to_string()]);
    let mut build = |ui: &mut Ui| {
        ui.dock_area(&mut left, Rect::from_xywh(0.0, 0.0, 500.0, 700.0), |ui, tab| {
            ui.label(tab);
        });
        ui.dock_area(&mut right, Rect::from_xywh(500.0, 0.0, 500.0, 700.0), |ui, tab| {
            ui.label(tab);
        });
    };
    h.frame(vec![], |ui| build(ui));
    // Drag B onto the right area's pane center: it isn't a target for another area, so
    // the tab floats instead of moving into `right`.
    drag(&mut h, vec2(70.0, 18.0), vec2(750.0, 366.0), &mut build);
    drop(build);
    assert_eq!(tabs_of(&right.root), vec!["C".to_string(), "D".to_string()]);
    assert!(right.floating.is_empty());
    assert_eq!(tabs_of(&left.root), vec!["A".to_string()]);
    assert_eq!(left.floating.len(), 1);
}

/// Every widget kind, a window and a dock area with a floating container.
fn rich_frame(ui: &mut Ui, s: &mut RichState) {
    ui.heading("Settings");
    ui.horizontal(|ui| {
        ui.button("One");
        ui.primary_button("Two");
        ui.toolbar_button("Three");
    });
    ui.segmented(&mut s.seg, &["Alpha", "Beta", "Gamma"]);
    ui.toggle(&mut s.on);
    ui.chip(&mut s.chip, "Chip");
    ui.combo(&mut s.choice, &["None", "Alpha", "Beta"]);
    ui.collapsing("More", true, |ui| {
        ui.label("inside");
        NumberField::new(&mut s.number).decimals(2).suffix(" px").show(ui);
    });
    ui.text_edit(&mut s.text);
    ui.selectable(true, "Selected");
    ui.child(Rect::from_xywh(0.0, 400.0, 300.0, 100.0), |ui| {
        ui.scroll_area("list", |ui| {
            for _ in 0..20 {
                ui.label("row");
            }
        });
    });
    Window::new("Win").default_rect(Rect::from_xywh(320.0, 380.0, 200.0, 150.0)).show(ui, |ui| {
        ui.label("window body");
    });
    ui.dock_area(&mut s.dock, Rect::from_xywh(540.0, 0.0, 460.0, 700.0), |ui, tab| {
        ui.label(tab);
    });
}

struct RichState {
    seg: usize,
    on: bool,
    chip: bool,
    choice: usize,
    number: f64,
    text: String,
    dock: DockState<String>,
}

#[test]
fn identical_frames_do_not_allocate() {
    let mut h = Harness::new();
    let mut dock = DockState::new(vec!["A".to_string(), "B".to_string()]);
    dock.add_floating(vec!["C".to_string()], Rect::from_xywh(600.0, 300.0, 300.0, 200.0));
    let mut s = RichState { seg: 1, on: true, chip: false, choice: 2, number: 3.5, text: "hello".to_string(), dock };
    let frame = |h: &mut Harness, s: &mut RichState| {
        let out = h.frame(Vec::new(), |ui| rich_frame(ui, s));
        let caps = (out.draw_list.commands.capacity(), h.ctx.widgets.capacity(), h.ctx.prev_widgets.capacity());
        h.ctx.recycle(out.draw_list);
        caps
    };
    // Warm up until every animation has settled and every buffer has grown.
    for _ in 0..180 {
        frame(&mut h, &mut s);
    }
    let caps = frame(&mut h, &mut s);
    let layers: Vec<usize> = h.ctx.layers.iter().map(|l| l.list.commands.capacity()).collect();
    let before = allocations();
    for _ in 0..30 {
        assert_eq!(frame(&mut h, &mut s), caps);
    }
    let allocated = allocations() - before;
    assert_eq!(allocated, 0, "steady-state frames allocated {allocated} times");
    let after: Vec<usize> = h.ctx.layers.iter().map(|l| l.list.commands.capacity()).collect();
    assert_eq!(layers, after);
}

#[test]
fn overlays_fade_in_and_their_last_picture_fades_out() {
    use crate::paint::Command;
    let mut h = Harness::new();
    let panel = Rect::from_min_size(vec2(100.0, 100.0), vec2(200.0, 80.0));
    let card = |ui: &mut Ui| ui.overlay("card", |ui| ui.painter().rect(panel, 6.0, Color::WHITE));
    let opacity = |out: &FrameOutput| out.draw_list.commands.iter().find_map(|c| if let Command::PushOpacity(o) = c { Some(*o) } else { None });
    let has_panel = |out: &FrameOutput| out.draw_list.commands.iter().any(|c| matches!(c, Command::Rect(r) if r.rect == panel));

    let first = h.frame(vec![], card);
    assert_eq!(opacity(&first), Some(0.0));
    assert!(first.repaint, "frames keep coming while it fades in");
    for _ in 0..20 {
        h.frame(vec![], card);
    }
    let settled = h.frame(vec![], card);
    assert_eq!(opacity(&settled), None);
    assert!(has_panel(&settled));

    // No longer drawn: its last picture fades out, then nothing's left.
    let gone = h.frame(vec![], |_| {});
    assert!(opacity(&gone).is_some() && has_panel(&gone) && gone.repaint);
    for _ in 0..20 {
        h.frame(vec![], |_| {});
    }
    let after = h.frame(vec![], |_| {});
    assert!(after.draw_list.commands.is_empty() && !after.repaint);
}
