//! Reordering, crowded bars, menus, closing, maximizing, focus and layouts of dock areas.
//!
//! Geometry (the fake fonts draw every char 6.75 px wide at the default size): a tab is
//! 46 px plus its title (12 + title + 22 for the close button + 12), tabs start 6 px into
//! the bar, 2 px apart, from y 5 to 32. So in a bar at x 0: "A" spans 6..58.75, "B"
//! 60.75..113.5 and "C" 115.5..168.25.

use super::drag::DropTarget;
use super::{DockNode, DockResponse, DockState, DockTab, NodeId, Side};
use crate::geom::{vec2, Rect, Vec2};
use crate::input::{Event, FrameOutput, Key, Modifiers, PointerButton};
use crate::paint::Command;
use crate::ui::tests::{drag, key, mv, press, release, Harness};
use crate::ui::Ui;

const AREA: Rect = Rect { min: Vec2::ZERO, max: vec2(1000.0, 700.0) };

fn tabs_of<T: Clone>(n: &DockNode<T>) -> Vec<T> {
    match n {
        DockNode::Tabs(t) => t.tabs.clone(),
        DockNode::Split { .. } => panic!("expected tabs"),
    }
}

fn strings(names: &[&str]) -> Vec<String> {
    names.iter().map(|s| s.to_string()).collect()
}

/// One frame of `dock` in `rect`, labelling each tab's content with its title.
fn show(h: &mut Harness, dock: &mut DockState<String>, rect: Rect, events: Vec<Event>) -> (FrameOutput, DockResponse<String>) {
    let mut out = None;
    let frame = h.frame(events, |ui| {
        out = Some(ui.dock_area(dock, rect, |ui, tab| {
            ui.label(tab);
        }))
    });
    (frame, out.unwrap())
}

/// Top-left of the painted `text`, if it's painted.
fn text_pos(out: &FrameOutput, text: &str) -> Option<Vec2> {
    let list = &out.draw_list;
    list.commands.iter().find_map(|c| match c {
        Command::Text(t) if list.text_of(t) == text => Some(t.pos),
        _ => None,
    })
}

/// Top-left of `text` painted on a tab of a bar at the top of the area (not the content).
fn tab_text_pos(out: &FrameOutput, text: &str) -> Option<Vec2> {
    let list = &out.draw_list;
    list.commands.iter().find_map(|c| match c {
        Command::Text(t) if list.text_of(t) == text && t.pos.y < 32.0 => Some(t.pos),
        _ => None,
    })
}

fn button(b: PointerButton, p: Vec2, pressed: bool) -> Event {
    Event::PointerButton { pos: p, button: b, pressed }
}

#[test]
fn dragging_a_tab_along_its_bar_reorders() {
    let mut h = Harness::new();
    let mut dock = DockState::new(strings(&["A", "B", "C"]));
    let mut build = |ui: &mut Ui| {
        ui.dock_area(&mut dock, AREA, |ui, tab| {
            ui.label(tab);
        });
    };
    h.frame(vec![], |ui| build(ui));
    // A, dropped right of C's middle: last.
    drag(&mut h, vec2(30.0, 18.0), vec2(160.0, 18.0), &mut build);
    drop(build);
    assert_eq!(tabs_of(&dock.root), strings(&["B", "C", "A"]));
    let DockNode::Tabs(t) = &dock.root else { unreachable!() };
    assert_eq!(t.active, 2, "the moved tab is the active one");
}

#[test]
fn a_tab_dropped_on_another_bar_goes_where_the_tabs_part() {
    let mut h = Harness::new();
    let mut dock = DockState::new(strings(&["A", "B"]));
    let right = dock.split(dock.root_id(), Side::Right, 0.5, strings(&["C", "D"])).unwrap();
    let mut build = |ui: &mut Ui| {
        ui.dock_area(&mut dock, AREA, |ui, tab| {
            ui.label(tab);
        });
    };
    h.frame(vec![], |ui| build(ui));
    // The right group starts at x 501: C spans 507..559.75 (middle 533.4), D's middle is
    // at 588.1. Between them: before D.
    drag(&mut h, vec2(70.0, 18.0), vec2(560.0, 18.0), &mut build);
    drop(build);
    let DockNode::Split { children, .. } = &dock.root else { panic!("still split") };
    assert_eq!(tabs_of(&children[0]), strings(&["A"]));
    assert_eq!(tabs_of(&children[1]), strings(&["C", "B", "D"]));
    assert_eq!(dock.focused_node(), right, "the group the tab went to has the focus");
}

#[test]
fn the_gap_holds_still_under_a_resting_pointer() {
    let mut h = Harness::new();
    let mut dock = DockState::new(strings(&["Alpha", "B", "C", "D"]));
    let mut targets = Vec::new();
    let frame = |h: &mut Harness, dock: &mut DockState<String>, ev: Vec<Event>| {
        show(h, dock, AREA, ev);
    };
    frame(&mut h, &mut dock, vec![mv(40.0, 18.0)]);
    frame(&mut h, &mut dock, vec![press(40.0, 18.0)]);
    frame(&mut h, &mut dock, vec![mv(120.0, 18.0)]);
    // Rest over every spot along the bar: the drop target settles and stays.
    for x in [60.0, 100.0, 140.0, 175.0, 210.0, 240.0] {
        targets.clear();
        for _ in 0..6 {
            frame(&mut h, &mut dock, vec![mv(x, 18.0)]);
            targets.push(h.ctx.dock_drag.and_then(|d| d.target));
        }
        assert!(targets[2..].windows(2).all(|w| w[0] == w[1]), "target flickers at x {x}: {targets:?}");
        assert!(matches!(targets[5], Some(DropTarget::Insert(..))), "over the bar a drop goes into it ({targets:?})");
    }
    frame(&mut h, &mut dock, vec![release(240.0, 18.0)]);
    assert_eq!(tabs_of(&dock.root), strings(&["B", "C", "D", "Alpha"]));
}

#[test]
fn escape_cancels_a_drag() {
    let mut h = Harness::new();
    let mut dock = DockState::new(strings(&["A", "B"]));
    for ev in [mv(70.0, 18.0), press(70.0, 18.0), mv(300.0, 200.0), mv(540.0, 350.0), key(Key::Escape), release(540.0, 350.0)] {
        show(&mut h, &mut dock, AREA, vec![ev]);
    }
    // (540, 350) is the pane's right indicator: without Escape, B would have split off.
    assert_eq!(tabs_of(&dock.root), strings(&["A", "B"]));
    assert!(h.ctx.dock_drag.is_none());
}

#[test]
fn a_crowded_bar_scrolls_and_lists_its_tabs() {
    let mut h = Harness::new();
    let names: Vec<String> = (0..30).map(|i| format!("Tab {i:02}")).collect();
    let mut dock = DockState::new(names.clone());
    let area = Rect::from_xywh(0.0, 0.0, 400.0, 700.0);
    let (out, _) = show(&mut h, &mut dock, area, vec![]);
    assert!(tab_text_pos(&out, "Tab 00").is_some());
    assert!(tab_text_pos(&out, "Tab 29").is_none(), "far tabs aren't drawn");

    // The wheel over the bar scrolls it sideways.
    show(&mut h, &mut dock, area, vec![mv(200.0, 18.0)]);
    show(&mut h, &mut dock, area, vec![Event::Scroll(vec2(0.0, -400.0))]);
    let mut out = None;
    for _ in 0..90 {
        out = Some(show(&mut h, &mut dock, area, vec![]).0);
    }
    let out = out.unwrap();
    assert!(tab_text_pos(&out, "Tab 00").is_none(), "scrolled out of view");
    assert!(tab_text_pos(&out, "Tab 05").is_some());

    // A tab that becomes active comes into view.
    dock.push_tab(dock.root_id(), "New".to_string());
    let mut out = None;
    for _ in 0..90 {
        out = Some(show(&mut h, &mut dock, area, vec![]).0);
    }
    let x = tab_text_pos(&out.unwrap(), "New").expect("the new tab is in view").x;
    assert!(x > 0.0 && x < 370.0, "inside the bar, left of its ⌄ button: {x}");

    // The ⌄ button at the end lists every tab; picking one makes it active.
    let more = vec2(384.0, 18.0);
    for ev in [mv(more.x, more.y), press(more.x, more.y), release(more.x, more.y)] {
        show(&mut h, &mut dock, area, vec![ev]);
    }
    let mut out = None;
    for _ in 0..3 {
        out = Some(show(&mut h, &mut dock, area, vec![]).0);
    }
    let p = text_pos(&out.unwrap(), "Tab 07").expect("listed") + vec2(4.0, 6.0);
    for ev in [mv(p.x, p.y), press(p.x, p.y), release(p.x, p.y)] {
        show(&mut h, &mut dock, area, vec![ev]);
    }
    let DockNode::Tabs(t) = &dock.root else { unreachable!() };
    assert_eq!(t.tabs[t.active], "Tab 07");
    assert!(h.ctx.dock_menu.is_none(), "the list closes once a tab is picked");
}

#[test]
fn a_middle_click_closes_a_tab() {
    let mut h = Harness::new();
    let mut dock = DockState::new(strings(&["A", "B"]));
    let b = vec2(70.0, 18.0);
    let mut closed = Vec::new();
    for ev in [mv(b.x, b.y), button(PointerButton::Middle, b, true), button(PointerButton::Middle, b, false)] {
        closed.extend(show(&mut h, &mut dock, AREA, vec![ev]).1.closed);
    }
    assert_eq!(closed, strings(&["B"]));
    assert_eq!(tabs_of(&dock.root), strings(&["A"]));
}

/// Right-clicks the tab at `tab`, then clicks the menu row `row`; returns what closed.
fn menu_pick(h: &mut Harness, dock: &mut DockState<String>, tab: Vec2, row: &str) -> Vec<String> {
    let mut closed = Vec::new();
    for ev in [mv(tab.x, tab.y), button(PointerButton::Secondary, tab, true), button(PointerButton::Secondary, tab, false)] {
        closed.extend(show(h, dock, AREA, vec![ev]).1.closed);
    }
    let mut out = None;
    for _ in 0..3 {
        out = Some(show(h, dock, AREA, vec![]).0);
    }
    let p = text_pos(&out.unwrap(), row).unwrap_or_else(|| panic!("menu row {row:?}")) + vec2(4.0, 6.0);
    for ev in [mv(p.x, p.y), press(p.x, p.y), release(p.x, p.y)] {
        closed.extend(show(h, dock, AREA, vec![ev]).1.closed);
    }
    closed
}

#[test]
fn the_tab_menu_closes_splits_and_floats() {
    let mut h = Harness::new();
    let mut dock = DockState::new(strings(&["A", "B", "C", "D"]));
    show(&mut h, &mut dock, AREA, vec![]);
    // Right-click B: close the tabs right of it.
    assert_eq!(menu_pick(&mut h, &mut dock, vec2(70.0, 18.0), "Close to the right"), strings(&["C", "D"]));
    assert_eq!(tabs_of(&dock.root), strings(&["A", "B"]));
    assert!(h.ctx.dock_menu.is_none());

    // Split B off to the right.
    menu_pick(&mut h, &mut dock, vec2(70.0, 18.0), "Split right");
    let DockNode::Split { children, .. } = &dock.root else { panic!("split") };
    assert_eq!(tabs_of(&children[0]), strings(&["A"]));
    assert_eq!(tabs_of(&children[1]), strings(&["B"]));

    // B (now at the right group's first tab) into a window of its own.
    for _ in 0..30 {
        show(&mut h, &mut dock, AREA, vec![]);
    }
    menu_pick(&mut h, &mut dock, vec2(530.0, 18.0), "Move to new window");
    assert_eq!(tabs_of(&dock.root), strings(&["A"]));
    assert_eq!(dock.floating.len(), 1);
    assert_eq!(tabs_of(&dock.floating[0].root), strings(&["B"]));
}

#[test]
fn close_others_keeps_the_tab() {
    let mut h = Harness::new();
    let mut dock = DockState::new(strings(&["A", "B", "C"]));
    show(&mut h, &mut dock, AREA, vec![]);
    assert_eq!(menu_pick(&mut h, &mut dock, vec2(70.0, 18.0), "Close others"), strings(&["A", "C"]));
    assert_eq!(tabs_of(&dock.root), strings(&["B"]));
}

#[derive(Clone, Debug, PartialEq, Hash)]
struct Doc {
    name: &'static str,
    dirty: bool,
}

impl DockTab for Doc {
    fn title(&self) -> &str {
        self.name
    }
    fn dirty(&self) -> bool {
        self.dirty
    }
}

#[test]
fn closing_a_dirty_tab_asks_instead() {
    let mut h = Harness::new();
    let mut dock = DockState::new(vec![Doc { name: "A", dirty: true }, Doc { name: "B", dirty: false }]);
    let root = dock.root_id();
    let mut requests = Vec::new();
    let mut closed = Vec::new();
    // A's close button: 14 px in from its right end (58.75).
    let c = vec2(44.75, 18.5);
    for ev in [mv(c.x, c.y), press(c.x, c.y), release(c.x, c.y)] {
        h.frame(vec![ev], |ui| {
            let out = ui.dock_area(&mut dock, AREA, |_, _| {});
            requests.extend(out.close_requests);
            closed.extend(out.closed);
        });
    }
    assert!(closed.is_empty());
    assert_eq!(requests, vec![(root, 0)]);
    assert_eq!(dock.tabs_node(root).unwrap().tabs.len(), 2, "still open until the app says so");
    assert_eq!(dock.remove_tab(root, 0).map(|d| d.name), Some("A"));
}

#[test]
fn double_clicking_a_tab_maximizes_its_group_and_back() {
    let mut h = Harness::new();
    let mut dock = DockState::new(strings(&["A"]));
    let left = dock.root_id();
    dock.split(left, Side::Right, 0.5, strings(&["B"]));
    let mut built = Vec::new();
    let frame = |h: &mut Harness, dock: &mut DockState<String>, ev: Vec<Event>, built: &mut Vec<String>| {
        built.clear();
        h.frame(ev, |ui| {
            ui.dock_area(dock, AREA, |_, tab| built.push(tab.clone()));
        });
    };
    let a = vec2(30.0, 18.0);
    for ev in [mv(a.x, a.y), press(a.x, a.y), release(a.x, a.y), press(a.x, a.y), release(a.x, a.y)] {
        frame(&mut h, &mut dock, vec![ev], &mut built);
    }
    assert_eq!(dock.maximized(), Some(left));
    // While it grows over the others they're still drawn; once grown, only it is.
    frame(&mut h, &mut dock, vec![], &mut built);
    assert_eq!(built, strings(&["B", "A"]));
    for _ in 0..120 {
        frame(&mut h, &mut dock, vec![], &mut built);
    }
    assert_eq!(built, strings(&["A"]));

    for ev in [press(a.x, a.y), release(a.x, a.y), press(a.x, a.y), release(a.x, a.y)] {
        frame(&mut h, &mut dock, vec![ev], &mut built);
    }
    assert_eq!(dock.maximized(), None);
    for _ in 0..120 {
        frame(&mut h, &mut dock, vec![], &mut built);
    }
    assert_eq!(built, strings(&["A", "B"]));
    assert!(dock.lifted.is_none(), "back in its place");
}

#[test]
fn ctrl_page_down_goes_through_the_focused_groups_tabs() {
    let mut h = Harness::new();
    let mut dock = DockState::new(strings(&["A", "B", "C"]));
    let left = dock.root_id();
    let right = dock.split(left, Side::Right, 0.5, strings(&["D", "E"])).unwrap();
    let mut content_saw_page = false;
    let mut frame = |h: &mut Harness, dock: &mut DockState<String>, m: Modifiers, ev: Vec<Event>| {
        h.frame_with(m, ev, |ui| {
            ui.dock_area(dock, AREA, |ui, _| content_saw_page |= ui.input().key_pressed(Key::PageDown));
        });
    };
    frame(&mut h, &mut dock, Modifiers::default(), vec![]);
    // A press in the right group's body gives it the focus.
    for ev in [mv(750.0, 400.0), press(750.0, 400.0), release(750.0, 400.0)] {
        frame(&mut h, &mut dock, Modifiers::default(), vec![ev]);
    }
    assert_eq!(dock.focused_node(), right);
    let ctrl = Modifiers { ctrl: true, ..Modifiers::default() };
    frame(&mut h, &mut dock, ctrl, vec![key(Key::PageDown)]);
    assert_eq!(dock.tabs_node(right).unwrap().active, 1);
    frame(&mut h, &mut dock, ctrl, vec![key(Key::PageDown)]);
    assert_eq!(dock.tabs_node(right).unwrap().active, 0, "wraps around");
    assert_eq!(dock.tabs_node(left).unwrap().active, 0, "the other group stays");
    // With Shift the active tab moves instead.
    frame(&mut h, &mut dock, Modifiers { shift: true, ..ctrl }, vec![key(Key::PageDown)]);
    assert_eq!(tabs_of(&children(&dock)[1]), strings(&["E", "D"]));
    drop(frame);
    assert!(!content_saw_page, "the keys don't reach the tabs' content");
}

fn children<T>(dock: &DockState<T>) -> &[DockNode<T>; 2] {
    match &dock.root {
        DockNode::Split { children, .. } => children,
        DockNode::Tabs(_) => panic!("expected a split"),
    }
}

#[test]
fn double_clicking_a_splitter_shares_the_space_evenly() {
    let mut h = Harness::new();
    let mut dock = DockState::new(strings(&["A"]));
    dock.split(dock.root_id(), Side::Right, 0.5, strings(&["B"]));
    let mut build = |ui: &mut Ui| {
        ui.dock_area(&mut dock, AREA, |_, _| {});
    };
    h.frame(vec![], |ui| build(ui));
    drag(&mut h, vec2(500.0, 300.0), vec2(300.0, 300.0), &mut build);
    for ev in [press(300.0, 300.0), release(300.0, 300.0), press(300.0, 300.0), release(300.0, 300.0)] {
        h.frame(vec![ev], |ui| build(ui));
    }
    drop(build);
    let DockNode::Split { fraction, .. } = &dock.root else { panic!() };
    assert_eq!(*fraction, 0.5);
}

#[test]
fn layouts_save_and_load_back() {
    let mut dock = DockState::new(strings(&["explorer"]));
    let left = dock.root_id();
    let editors = dock.split(left, Side::Right, 0.75, strings(&["main.rs", "lib \"quoted\".rs"])).unwrap();
    dock.split(editors, Side::Bottom, 0.3, strings(&["terminal"]));
    dock.set_active(editors, 1);
    dock.toggle_maximized(editors);
    dock.add_floating(strings(&["console", "notes"]), Rect::from_xywh(860.0, 380.0, 380.0, 320.5));

    let text = dock.save_layout(|t| t.clone());
    let loaded = DockState::load_layout(&text, |k| Some(k.to_string())).expect("loads");
    assert_eq!(loaded.save_layout(|t| t.clone()), text, "same layout: {text}");
    assert!(loaded.maximized().is_some());
    let max = loaded.tabs_node(loaded.maximized().unwrap()).unwrap();
    assert_eq!((max.tabs.clone(), max.active), (strings(&["main.rs", "lib \"quoted\".rs"]), 1));
    assert_eq!(loaded.floating[0].rect, Rect::from_xywh(860.0, 380.0, 380.0, 320.5));

    // Tabs that are gone are left out; their groups collapse, the active tab stays active.
    let gone = DockState::load_layout(&text, |k| (k != "explorer" && k != "main.rs").then(|| k.to_string())).unwrap();
    let DockNode::Split { children, .. } = &gone.root else { panic!("editors over terminal") };
    let DockNode::Tabs(top) = &children[0] else { panic!() };
    assert_eq!((top.tabs.clone(), top.active), (strings(&["lib \"quoted\".rs"]), 0));
    assert_eq!(tabs_of(&children[1]), strings(&["terminal"]));

    for bad in ["", "(dock", "(dock (tabs x))", "(dock (split d 0.5 (tabs 0) (tabs 0)))", "(dock (tabs 0 \"a\")) extra", "(dock (split h 2 (tabs 0) (tabs 0)))"] {
        assert!(DockState::<String>::load_layout(bad, |k| Some(k.to_string())).is_err(), "{bad:?} loads");
    }
}

#[test]
fn focus_tab_finds_activates_and_focuses() {
    let mut dock = DockState::new(strings(&["a.rs", "b.rs"]));
    let right = dock.split(dock.root_id(), Side::Right, 0.5, strings(&["c.rs", "d.rs"])).unwrap();
    assert!(dock.focus_tab(|t| t == "d.rs"));
    assert_eq!(dock.focused_node(), right);
    assert_eq!(dock.active_tab().map(String::as_str), Some("d.rs"));
    assert!(!dock.focus_tab(|t| t == "e.rs"));
    assert!(dock.move_tab(right, 1, dock.root_id(), 0));
    assert_eq!(tabs_of(&children(&dock)[0]), strings(&["d.rs", "a.rs", "b.rs"]));
    assert_eq!(dock.focused_node(), NodeId(1));
}

#[test]
fn ctrl_shift_page_down_in_an_empty_dock_does_nothing() {
    let mut h = Harness::new();
    let mut dock = DockState::<String>::new(Vec::new());
    let m = Modifiers { ctrl: true, shift: true, ..Modifiers::default() };
    h.frame_with(m, vec![key(Key::PageDown)], |ui| {
        ui.dock_area(&mut dock, AREA, |_, _| {});
    });
}

#[test]
fn a_right_click_within_one_frame_opens_the_tab_menu() {
    let mut h = Harness::new();
    let mut dock = DockState::new(strings(&["A", "B"]));
    let b = vec2(80.0, 18.0);
    show(&mut h, &mut dock, AREA, vec![]);
    show(&mut h, &mut dock, AREA, vec![mv(b.x, b.y)]);
    show(&mut h, &mut dock, AREA, vec![button(PointerButton::Secondary, b, true), button(PointerButton::Secondary, b, false)]);
    show(&mut h, &mut dock, AREA, vec![]);
    assert!(h.ctx.dock_menu.is_some(), "the menu stays open");
}

#[test]
fn the_maximized_group_has_the_focus_and_hidden_groups_come_back_when_shown() {
    let t = r#"(dock (split h 0.25 (tabs 0 "x" "y") (tabs 1 max "main.rs" "lib.rs")))"#;
    let mut d = DockState::<String>::load_layout(t, |k| Some(k.to_string())).unwrap();
    assert_eq!(Some(d.focused_node()), d.maximized());
    assert_eq!(d.active_tab().map(String::as_str), Some("lib.rs"), "the tab shown");
    // Showing a tab of the hidden group restores the maximized one.
    assert!(d.focus_tab(|t| t == "y"));
    assert_eq!(d.maximized(), None);
    assert_eq!(d.active_tab().map(String::as_str), Some("y"));
}

#[test]
fn layouts_nested_too_deeply_or_with_repeated_tabs_load_safely() {
    let deep = format!("(dock {}(tabs 0 \"a\"){})", "(split h 0.5 (tabs 0) ".repeat(1000), ")".repeat(1000));
    assert!(DockState::<String>::load_layout(&deep, |k| Some(k.to_string())).is_err());
    let repeated = r#"(dock (split h 0.5 (tabs 0 "a" "b") (tabs 0 "a")) (float 10 10 0 0 (tabs 0 "c")))"#;
    let d = DockState::<String>::load_layout(repeated, |k| Some(k.to_string())).unwrap();
    let mut keys = Vec::new();
    d.for_each_node(|n| keys.extend(n.tabs.iter().cloned()));
    assert_eq!(keys, strings(&["a", "b", "c"]), "one tab per key");
    let w = d.floating[0].rect;
    assert!(w.width() >= 180.0 && w.height() >= 120.0, "a window big enough to use: {w:?}");
    for bad in ["(dock (tabs 0) (float NaN 0 100 100 (tabs 0)))", "(dock (tabs 0) (float 0 0 inf 100 (tabs 0)))"] {
        assert!(DockState::<String>::load_layout(bad, |k| Some(k.to_string())).is_err(), "{bad:?} loads");
    }
}

#[test]
fn a_press_outside_the_dock_takes_the_tab_keys_away_from_it() {
    let mut h = Harness::new();
    let mut dock = DockState::new(strings(&["A", "B", "C"]));
    let area = Rect::from_min_size(Vec2::ZERO, vec2(600.0, 700.0));
    let ctrl = Modifiers { ctrl: true, ..Modifiers::default() };
    let frame = |h: &mut Harness, dock: &mut DockState<String>, m: Modifiers, ev: Vec<Event>| {
        h.frame_with(m, ev, |ui| {
            ui.dock_area(dock, area, |ui, tab| {
                ui.label(tab);
            });
        });
    };
    frame(&mut h, &mut dock, Modifiers::default(), vec![]);
    frame(&mut h, &mut dock, ctrl, vec![key(Key::PageDown)]);
    let active = |d: &DockState<String>| d.tabs_node(d.root_id()).unwrap().active;
    assert_eq!(active(&dock), 1, "nothing pressed yet: the dock takes them");
    // A press right of the dock (another panel, say): the keys are that panel's.
    frame(&mut h, &mut dock, Modifiers::default(), vec![press(800.0, 300.0), release(800.0, 300.0)]);
    frame(&mut h, &mut dock, ctrl, vec![key(Key::PageDown)]);
    assert_eq!(active(&dock), 1);
    // Back in the dock: the keys are the dock's again.
    frame(&mut h, &mut dock, Modifiers::default(), vec![press(300.0, 300.0), release(300.0, 300.0)]);
    frame(&mut h, &mut dock, ctrl, vec![key(Key::PageDown)]);
    assert_eq!(active(&dock), 2);
}

#[test]
fn a_tab_dropped_on_a_folded_window_joins_it() {
    let mut h = Harness::new();
    let mut dock = DockState::new(strings(&["A", "B"]));
    let leaf = dock.add_floating(strings(&["C"]), Rect::from_xywh(500.0, 300.0, 300.0, 200.0));
    let window = crate::ui::Id::new(("dock_area", dock.uid)).with(("float", dock.floating[0].id));
    h.ctx.collapsed_windows.insert(window);
    let mut build = |ui: &mut Ui| {
        ui.dock_area(&mut dock, AREA, |ui, tab| {
            ui.label(tab);
        });
    };
    h.frame(vec![], |ui| build(ui));
    // "A" onto the folded window's title bar, right of its middle (clear of the indicator).
    drag(&mut h, vec2(30.0, 18.0), vec2(760.0, 316.0), &mut build);
    drop(build);
    assert_eq!(dock.tabs_node(leaf).map(|t| t.tabs.clone()), Some(strings(&["C", "A"])));
    assert_eq!(tabs_of(&dock.root), strings(&["B"]), "not docked into the pane underneath");
}
