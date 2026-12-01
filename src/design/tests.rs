use super::*;
use crate::geom::{vec2, Rect, Vec2};
use crate::text::FontId;
use crate::ui::TextMeasure;

#[test]
fn state_looks_match_layer_names() {
    let look = |pattern| StateLook { pattern, state: State::Hover, fills: &[], stroke: None, icon: None, text: None };
    assert!(look("win/*").applies("win/x", State::Hover));
    assert!(look("win/*").applies("win/minus", State::Hover));
    assert!(!look("win/*").applies("win/x", State::Pressed));
    assert!(!look("win/*").applies("btn/bell", State::Hover));
    assert!(look("project · *").applies("project · D · active", State::Hover));
    assert!(look("win/x").applies("win/x", State::Hover));
    assert!(!look("win/x").applies("win/xl", State::Hover));
    assert!(look("*/gutter.rs").applies("recent/gutter.rs", State::Hover));
}

/// Every char is 7 px wide, every line 15 px tall.
struct Mono;

impl TextMeasure for Mono {
    fn line_height(&self, _: FontId, _: f32) -> f32 {
        15.0
    }
    fn measure(&mut self, text: &str, _: FontId, _: f32) -> Vec2 {
        vec2(text.chars().count() as f32 * 7.0, 15.0)
    }
    fn caret_offsets(&mut self, text: &str, _: FontId, _: f32) -> Vec<f32> {
        (0..=text.chars().count()).map(|i| i as f32 * 7.0).collect()
    }
    fn truncate(&mut self, text: &str, _: FontId, _: f32, _: f32) -> String {
        text.to_string()
    }
}

const fn text(name: &'static str, content: &'static str) -> Node {
    Node {
        name,
        kind: Kind::Text(Text {
            content,
            family: "Inter",
            style: "Regular",
            size: 12.5,
            line_height: None,
            letter_spacing: 0.0,
            align: TextAlign::Left,
            resize: TextResize::WidthAndHeight,
        }),
        // As FigCraft would have measured it with `Mono`.
        width: content.len() as f32 * 7.0,
        height: 15.0,
        sizing: [Sizing::Hug, Sizing::Hug],
        ..Node::FRAME
    }
}

const fn boxed(name: &'static str, w: f32, h: f32) -> Node {
    Node { name, width: w, height: h, ..Node::FRAME }
}

const fn row(main: MainAlign) -> AutoLayout {
    AutoLayout { axis: Axis::Horizontal, gap: 8.0, padding: [0.0, 10.0, 0.0, 16.0], main, cross: CrossAlign::Center, strokes_included: true, wrap: None }
}

fn lay(root: &'static Node, rect: Rect) -> Placed {
    layout(root, rect, &Library::new(), &mut Mono, &mut AsDesigned)
}

static STRIP: Node = Node {
    name: "strip",
    width: 400.0,
    height: 40.0,
    layout: Some(row(MainAlign::Min)),
    children: &[
        boxed("mark", 20.0, 20.0),
        text("crumb", "dove"),
        Node { name: "spacer", width: 10.0, height: 1.0, sizing: [Sizing::Fill, Sizing::Fixed], ..Node::FRAME },
        boxed("close", 46.0, 40.0),
    ],
    ..Node::FRAME
};

#[test]
fn a_repeated_layer_lays_out_once_per_instance() {
    struct Three;
    impl Bind for Three {
        fn repeat(&mut self, path: &str) -> Option<usize> {
            (path == "strip/mark").then_some(3)
        }
    }
    let placed = layout(&STRIP, Rect::from_min_size(Vec2::ZERO, vec2(400.0, 40.0)), &Library::new(), &mut Mono, &mut Three);
    let xs: Vec<f32> = (0..3).map(|i| placed.rect(&format!("strip/mark[{i}]")).unwrap().min.x).collect();
    assert_eq!(xs, [16.0, 44.0, 72.0]);
    assert!(placed.rect("strip/mark").is_none());
    // What follows moves along.
    assert_eq!(placed.rect("strip/crumb").unwrap().min.x, 100.0);
}

#[test]
fn a_bound_width_resizes_a_fixed_layer_and_moves_what_follows() {
    struct WideMark;
    impl Bind for WideMark {
        fn width(&mut self, path: &str) -> Option<f32> {
            (path == "strip/mark").then_some(60.0)
        }
    }
    let placed = layout(&STRIP, Rect::from_min_size(Vec2::ZERO, vec2(400.0, 40.0)), &Library::new(), &mut Mono, &mut WideMark);
    assert_eq!(placed.rect("strip/mark").unwrap().width(), 60.0);
    assert_eq!(placed.rect("strip/crumb").unwrap().min.x, 16.0 + 60.0 + 8.0);
}

#[test]
fn a_row_places_fixed_hug_and_fill_children() {
    let placed = lay(&STRIP, Rect::from_xywh(0.0, 0.0, 400.0, 40.0));
    // Left padding 16, then the mark, gap 8, the crumb (4 chars × 7), gap 8, the spacer.
    assert_eq!(placed.rect("mark"), Some(Rect::from_xywh(16.0, 10.0, 20.0, 20.0)));
    assert_eq!(placed.rect("crumb"), Some(Rect::from_xywh(44.0, 12.5, 28.0, 15.0)));
    // The spacer takes what's left, so the close button ends at the right padding.
    assert_eq!(placed.rect("close"), Some(Rect::from_xywh(400.0 - 10.0 - 46.0, 0.0, 46.0, 40.0)));
    let spacer = placed.rect("spacer").unwrap();
    assert_eq!(spacer.min.x, 80.0);
    assert_eq!(spacer.max.x + 8.0, 344.0);
}

#[test]
fn a_wider_window_grows_the_fill_child_only() {
    let placed = lay(&STRIP, Rect::from_xywh(0.0, 0.0, 1000.0, 40.0));
    assert_eq!(placed.rect("crumb").unwrap().min.x, 44.0);
    assert_eq!(placed.rect("close").unwrap().min.x, 1000.0 - 10.0 - 46.0);
}

#[test]
fn a_tween_moves_what_both_have_and_fades_what_only_one_has() {
    struct NoCrumb;
    impl Bind for NoCrumb {
        fn visible(&mut self, path: &str) -> Option<bool> {
            (path == "strip/crumb").then_some(false)
        }
    }
    let rect = Rect::from_xywh(0.0, 0.0, 400.0, 40.0);
    let with = lay(&STRIP, rect);
    let without = layout(&STRIP, rect, &Library::new(), &mut Mono, &mut NoCrumb);
    let spacer_x = |p: &Placed| p.rect("strip/spacer").unwrap().min.x;

    // The crumb comes in: halfway, the spacer is halfway between its places and the crumb
    // half there.
    let coming = tween(&without, &with, 0.5);
    assert_eq!(spacer_x(&coming), (spacer_x(&without) + spacer_x(&with)) / 2.0);
    assert_eq!(coming.get("strip/crumb").unwrap().alpha, 0.5);
    assert_eq!(coming.get("strip/mark").unwrap().alpha, 1.0);

    // It goes: still drawn, fading, until the end.
    let going = tween(&with, &without, 0.25);
    assert_eq!(going.get("strip/crumb").unwrap().alpha, 0.75);
    assert_eq!(tween(&with, &without, 1.0).rect("strip/spacer"), without.rect("strip/spacer"));
}

static NOTE: Node = Node {
    name: "note",
    width: 140.0,
    height: 15.0,
    sizing: [Sizing::Fill, Sizing::Hug],
    layout: Some(AutoLayout {
        axis: Axis::Vertical,
        gap: 0.0,
        padding: [0.0; 4],
        main: MainAlign::Min,
        cross: CrossAlign::Min,
        strokes_included: true,
        wrap: None,
    }),
    children: &[Node {
        name: "body",
        kind: Kind::Text(Text {
            content: "aaaa bbbb cccc dddd",
            family: "Inter",
            style: "Regular",
            size: 12.5,
            line_height: None,
            letter_spacing: 0.0,
            align: TextAlign::Left,
            resize: TextResize::Height,
        }),
        width: 140.0,
        height: 15.0,
        sizing: [Sizing::Fill, Sizing::Hug],
        ..Node::FRAME
    }],
    ..Node::FRAME
};

#[test]
fn text_wraps_at_the_width_it_gets() {
    // Half the designed width: two lines (9 chars of 7 px fit in 70), and the note hugs them.
    assert_eq!(measure_at(&NOTE, 70.0, &Library::new(), &mut Mono, &mut AsDesigned), vec2(70.0, 30.0));
    let placed = lay(&NOTE, Rect::from_xywh(0.0, 0.0, 70.0, 30.0));
    assert_eq!(placed.rect("note/body"), Some(Rect::from_xywh(0.0, 0.0, 70.0, 30.0)));
    // At its designed width it keeps its designed size.
    assert_eq!(measure_at(&NOTE, 140.0, &Library::new(), &mut Mono, &mut AsDesigned), vec2(140.0, 15.0));
}

static PILL: Node = Node {
    name: "pill",
    sizing: [Sizing::Hug, Sizing::Hug],
    layout: Some(AutoLayout {
        axis: Axis::Horizontal,
        gap: 6.0,
        padding: [4.0, 10.0, 4.0, 10.0],
        main: MainAlign::Min,
        cross: CrossAlign::Center,
        strokes_included: true,
        wrap: None,
    }),
    children: &[boxed("icon", 13.0, 13.0), text("label", "main")],
    ..Node::FRAME
};

static HOLDER: Node = Node {
    name: "holder",
    width: 300.0,
    height: 40.0,
    layout: Some(AutoLayout {
        axis: Axis::Horizontal,
        gap: 0.0,
        padding: [0.0; 4],
        main: MainAlign::Max,
        cross: CrossAlign::Center,
        strokes_included: true,
        wrap: None,
    }),
    children: &[PILL],
    ..Node::FRAME
};

struct Branch;

impl Bind for Branch {
    fn text(&mut self, path: &str) -> Option<String> {
        (path == "holder/pill/label").then(|| "feat/gutter".into())
    }
}

#[test]
fn a_hugging_frame_follows_its_bound_text() {
    let placed = layout(&HOLDER, Rect::from_xywh(0.0, 0.0, 300.0, 40.0), &Library::new(), &mut Mono, &mut Branch);
    // 10 + 13 + 6 + 11 chars × 7 + 10, pushed to the right end.
    let width = 10.0 + 13.0 + 6.0 + 77.0 + 10.0;
    assert_eq!(placed.rect("pill"), Some(Rect::from_xywh(300.0 - width, 8.5, width, 23.0)));
    assert_eq!(placed.get("label").unwrap().text.as_deref(), Some("feat/gutter"));
}

/// The same pill with another icon and label: a state of it designed separately.
static WIDE_PILL: Node = Node {
    name: "pill · wide",
    // Somewhere on a component sheet; a variant goes where the layer it replaces is.
    x: 900.0,
    y: 700.0,
    children: &[boxed("icon", 20.0, 13.0), text("label", "main branch")],
    ..PILL
};

struct Wide;

impl Bind for Wide {
    fn replace(&mut self, path: &str) -> Option<&'static Node> {
        (path == "holder/pill").then_some(&WIDE_PILL)
    }
}

#[test]
fn a_variant_takes_its_place_and_keeps_its_path() {
    let placed = layout(&HOLDER, Rect::from_xywh(0.0, 0.0, 300.0, 40.0), &Library::new(), &mut Mono, &mut Wide);
    let width = 10.0 + 20.0 + 6.0 + 11.0 * 7.0 + 10.0;
    assert_eq!(placed.rect("holder/pill"), Some(Rect::from_xywh(300.0 - width, 8.5, width, 23.0)));
    assert_eq!(placed.get("holder/pill/label").unwrap().text.as_deref(), Some("main branch"));
}

static CORNER: Node = Node {
    name: "frame",
    width: 200.0,
    height: 100.0,
    children: &[Node { name: "badge", x: 170.0, y: 10.0, width: 20.0, height: 20.0, constraints: [Constraint::Max, Constraint::Min], ..Node::FRAME }],
    ..Node::FRAME
};

#[test]
fn constraints_keep_a_layer_at_its_edge() {
    let placed = lay(&CORNER, Rect::from_xywh(0.0, 0.0, 500.0, 100.0));
    assert_eq!(placed.rect("badge"), Some(Rect::from_xywh(470.0, 10.0, 20.0, 20.0)));
}

struct HideCrumb;

impl Bind for HideCrumb {
    fn visible(&mut self, path: &str) -> Option<bool> {
        (path == "strip/crumb").then_some(false)
    }
}

#[test]
fn hidden_layers_take_no_room() {
    let placed = layout(&STRIP, Rect::from_xywh(0.0, 0.0, 400.0, 40.0), &Library::new(), &mut Mono, &mut HideCrumb);
    assert!(placed.get("crumb").is_none());
    assert_eq!(placed.rect("spacer").unwrap().min.x, 44.0);
}

static COLUMN: Node = Node {
    name: "picker",
    width: 200.0,
    height: 50.0,
    sizing: [Sizing::Fixed, Sizing::Hug],
    layout: Some(AutoLayout {
        axis: Axis::Vertical,
        gap: 4.0,
        padding: [6.0, 6.0, 6.0, 6.0],
        main: MainAlign::Min,
        cross: CrossAlign::Min,
        strokes_included: true,
        wrap: None,
    }),
    children: &[
        boxed("search", 188.0, 20.0),
        Node { name: "list", width: 188.0, height: 0.0, sizing: [Sizing::Fill, Sizing::Hug], ..Node::FRAME },
        boxed("footer", 188.0, 10.0),
    ],
    ..Node::FRAME
};

#[test]
fn a_bound_height_makes_room_in_a_hugging_column() {
    struct ListOf120;
    impl Bind for ListOf120 {
        fn height(&mut self, path: &str) -> Option<f32> {
            (path == "picker/list").then_some(120.0)
        }
    }
    let size = measure_at(&COLUMN, 200.0, &Library::new(), &mut Mono, &mut ListOf120);
    assert_eq!(size.y, 6.0 + 20.0 + 4.0 + 120.0 + 4.0 + 10.0 + 6.0);
    let placed = layout(&COLUMN, Rect::from_min_size(Vec2::ZERO, size), &Library::new(), &mut Mono, &mut ListOf120);
    assert_eq!(placed.rect("picker/list").unwrap().height(), 120.0);
    assert_eq!(placed.rect("picker/footer").unwrap().min.y, 6.0 + 20.0 + 4.0 + 120.0 + 4.0);
}

/// A pane's header: a title cut short when the row is full, its id, a spacer, an icon.
static HEADER: Node = Node {
    name: "header",
    width: 300.0,
    height: 40.0,
    layout: Some(row(MainAlign::Min)),
    children: &[
        Node {
            kind: Kind::Text(Text {
                content: "A very long commit title that won't fit",
                family: "Inter",
                style: "Regular",
                size: 12.5,
                line_height: None,
                letter_spacing: 0.0,
                align: TextAlign::Left,
                resize: TextResize::Truncate,
            }),
            sizing: [Sizing::Fill, Sizing::Hug],
            ..text("title", "A very long commit title that won't fit")
        },
        text("id", "3f9e2a1"),
        Node { name: "spacer", width: 10.0, height: 1.0, sizing: [Sizing::Fill, Sizing::Fixed], ..Node::FRAME },
        boxed("icon", 26.0, 26.0),
    ],
    ..Node::FRAME
};

#[test]
fn a_title_cut_short_gives_way_in_a_full_row() {
    // 274 inside, 24 of gaps: the 273 wide title gives 98, the id and the icon keep theirs.
    let placed = lay(&HEADER, Rect::from_xywh(0.0, 0.0, 300.0, 40.0));
    assert_eq!(placed.rect("header/title").map(|r| r.width()), Some(175.0));
    assert_eq!(placed.rect("header/id").map(|r| r.width()), Some(49.0));
    assert_eq!(placed.rect("header/icon").map(|r| r.max.x), Some(290.0));
    // With room, it's its line's width.
    let wide = lay(&HEADER, Rect::from_xywh(0.0, 0.0, 600.0, 40.0));
    assert_eq!(wide.rect("header/title").map(|r| r.width()), Some(273.0));
}

#[test]
fn a_variant_sizes_as_the_layer_it_stands_in_for() {
    // Designed on its own at a set size; in the picker it fills across as the list does.
    static EMPTY_LIST: Node = Node { name: "list · empty", width: 50.0, height: 30.0, ..Node::FRAME };
    struct Empty;
    impl Bind for Empty {
        fn replace(&mut self, path: &str) -> Option<&'static Node> {
            (path == "picker/list").then_some(&EMPTY_LIST)
        }
    }
    let placed = layout(&COLUMN, Rect::from_xywh(0.0, 0.0, 200.0, 100.0), &Library::new(), &mut Mono, &mut Empty);
    assert_eq!(placed.rect("picker/list"), Some(Rect::from_xywh(6.0, 30.0, 188.0, 30.0)));
}

/// A section header with a rule above it: an inside stroke on the top only.
static RULED: Node = Node {
    name: "section",
    width: 200.0,
    height: 24.0,
    sizing: [Sizing::Fixed, Sizing::Hug],
    stroke: Some(Stroke { color: Color::WHITE, weight: 1.0, align: StrokeAlign::Inside, sides: [true, false, false, false] }),
    layout: Some(AutoLayout {
        axis: Axis::Horizontal,
        gap: 0.0,
        padding: [8.0, 10.0, 2.0, 10.0],
        main: MainAlign::Min,
        cross: CrossAlign::Min,
        strokes_included: true,
        wrap: None,
    }),
    children: &[boxed("title", 40.0, 13.0)],
    ..Node::FRAME
};

#[test]
fn a_stroke_on_some_sides_takes_room_on_those_only() {
    let size = measure_at(&RULED, 200.0, &Library::new(), &mut Mono, &mut AsDesigned);
    assert_eq!(size.y, 1.0 + 8.0 + 13.0 + 2.0);
    let placed = lay(&RULED, Rect::from_min_size(Vec2::ZERO, size));
    assert_eq!(placed.rect("section/title").unwrap().min, vec2(10.0, 9.0));
}

/// A big number and its unit, on one baseline: `274K of 1M`.
static TOTAL: Node = Node {
    name: "total",
    width: 200.0,
    height: 27.0,
    sizing: [Sizing::Fixed, Sizing::Hug],
    layout: Some(AutoLayout {
        axis: Axis::Horizontal,
        gap: 6.0,
        padding: [0.0; 4],
        main: MainAlign::Min,
        cross: CrossAlign::Baseline,
        strokes_included: true,
        wrap: None,
    }),
    children: &[
        Node {
            name: "tokens",
            kind: Kind::Text(Text {
                content: "274K",
                family: "Inter",
                style: "Regular",
                size: 22.0,
                line_height: Some(27.0),
                letter_spacing: 0.0,
                align: TextAlign::Left,
                resize: TextResize::WidthAndHeight,
            }),
            width: 28.0,
            height: 27.0,
            sizing: [Sizing::Hug, Sizing::Hug],
            ..Node::FRAME
        },
        text("of", "of 1M"),
    ],
    ..Node::FRAME
};

#[test]
fn a_row_on_baselines_lines_its_texts_up() {
    // The big text's baseline: its 15px line centered in 27px, plus the ascent (0.8 × 15).
    let (big, small) = ((27.0 - 15.0) / 2.0 + 12.0, 12.0);
    let size = measure_at(&TOTAL, 200.0, &Library::new(), &mut Mono, &mut AsDesigned);
    let placed = lay(&TOTAL, Rect::from_min_size(Vec2::ZERO, size));
    let of = placed.rect("total/of").unwrap();
    assert_eq!(placed.rect("total/tokens").unwrap().min.y, 0.0);
    assert_eq!(of.min.y, big - small);
    assert_eq!(size.y, 27.0);
}

const fn card(name: &'static str) -> Node {
    Node { name, width: 100.0, height: 30.0, sizing: [Sizing::Fill, Sizing::Fixed], ..Node::FRAME }
}

/// Cards two to a line in the design (210 wide, 10 apart), lines 6 apart.
static GRID: Node = Node {
    name: "grid",
    width: 210.0,
    height: 66.0,
    sizing: [Sizing::Fill, Sizing::Hug],
    layout: Some(AutoLayout {
        axis: Axis::Horizontal,
        gap: 10.0,
        padding: [0.0; 4],
        main: MainAlign::Min,
        cross: CrossAlign::Min,
        strokes_included: true,
        wrap: Some(6.0),
    }),
    children: &[card("a"), card("b"), card("c")],
    ..Node::FRAME
};

#[test]
fn wrapping_lines_fill_their_rows_and_stack() {
    // Two fit on a line, filling it; the third starts the next line and fills it alone.
    assert_eq!(measure_at(&GRID, 300.0, &Library::new(), &mut Mono, &mut AsDesigned), vec2(300.0, 66.0));
    let placed = lay(&GRID, Rect::from_xywh(0.0, 0.0, 300.0, 66.0));
    assert_eq!(placed.rect("grid/a"), Some(Rect::from_xywh(0.0, 0.0, 145.0, 30.0)));
    assert_eq!(placed.rect("grid/b"), Some(Rect::from_xywh(155.0, 0.0, 145.0, 30.0)));
    assert_eq!(placed.rect("grid/c"), Some(Rect::from_xywh(0.0, 36.0, 300.0, 30.0)));
    // Narrower than two: one a line.
    assert_eq!(measure_at(&GRID, 150.0, &Library::new(), &mut Mono, &mut AsDesigned).y, 30.0 * 3.0 + 6.0 * 2.0);
}

/// A chat column: your message's bubble at its right, hugging its words (which may be as
/// wide as 200) and its time.
static CHAT_COLUMN: Node = Node {
    name: "column",
    width: 300.0,
    height: 40.0,
    layout: Some(AutoLayout { axis: Axis::Vertical, gap: 0.0, padding: [0.0; 4], main: MainAlign::Min, cross: CrossAlign::Max, strokes_included: true, wrap: None }),
    children: &[Node {
        name: "bubble",
        sizing: [Sizing::Hug, Sizing::Hug],
        layout: Some(AutoLayout { axis: Axis::Horizontal, gap: 6.0, padding: [0.0, 10.0, 0.0, 10.0], main: MainAlign::Min, cross: CrossAlign::Min, strokes_included: true, wrap: None }),
        children: &[Node { max_width: Some(200.0), ..text("words", "aaaa bbbb cccc dddd eeee") }, boxed("time", 14.0, 10.0)],
        ..Node::FRAME
    }],
    ..Node::FRAME
};

#[test]
fn a_hugging_bubble_wraps_its_words_to_fit_a_narrow_column() {
    // 120 wide: the words get what the padding, gap and time leave (80), three lines of
    // up to 9 characters, and the bubble stays inside, at the right.
    let placed = lay(&CHAT_COLUMN, Rect::from_xywh(0.0, 0.0, 120.0, 100.0));
    assert_eq!(placed.rect("column/bubble/words").map(|r| r.size()), Some(vec2(63.0, 45.0)));
    assert_eq!(placed.rect("column/bubble"), Some(Rect::from_xywh(120.0 - 103.0, 0.0, 103.0, 45.0)));
    // With room, one line as designed.
    let placed = lay(&CHAT_COLUMN, Rect::from_xywh(0.0, 0.0, 300.0, 100.0));
    assert_eq!(placed.rect("column/bubble/words").map(|r| r.size()), Some(vec2(168.0, 15.0)));
}
