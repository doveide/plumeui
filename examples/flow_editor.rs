//! Showcase: recreates dove's "Flock flow" editor with plume.
//!
//! - Top bar with breadcrumb, centered title and actions.
//! - A dock area with three panes (Nodes palette, Canvas, Inspector): drag a
//!   tab to re-dock or float it, drag the splitters to resize.
//! - The canvas shows the flow graph: drag nodes, click to select (orange
//!   border + glow), double-click a swarm to open it, drag palette items onto
//!   the canvas to add nodes, Delete removes the selected node. Pan by dragging
//!   the background, zoom with the wheel or the zoom control.
//! - "Templates" and "Test run" open frosted-glass floating windows.
//!
//! Run with `cargo run --release --example flow_editor`.

use std::sync::OnceLock;

use plumeui::app::{run, App, AppConfig};
use plumeui::input::{CursorIcon, Key, PointerButton};
use plumeui::text::FontId;
use plumeui::ui::{paint_wire, Align, CanvasState, CanvasTransform, DockState, DockTab, GridKind, NumberField, Sense, Side, TextEdit, Ui, Window};
use plumeui::{vec2, Assets, Color, Corners, DrawList, IconId, Rect, StrokeStyle, Vec2};

// ---------------------------------------------------------------------------
// Palette

const BG: Color = Color::hex(0x1b1918);
const TOP_BAR: Color = Color::hex(0x1e1c1a);
const NODE_BG: Color = Color::hex(0x2a2725);
const NODE_BORDER: Color = Color::hex(0x35312e);
const CHIP_BG: Color = Color::hex(0x211f1d);
const RAISED: Color = Color::hex(0x2a2725);
const BORDER: Color = Color::hex(0x2f2c29);
const BORDER_STRONG: Color = Color::hex(0x3d3935);
const TEXT: Color = Color::hex(0xe8e4df);
const PORT_TEXT: Color = Color::hex(0xd6d1cb);
const LABEL: Color = Color::hex(0xbdb7b0);
const MUTED: Color = Color::hex(0x8f8a84);
const FAINT: Color = Color::hex(0x5e5954);
const ORANGE: Color = Color::hex(0xe07a5f);
const BLUE: Color = Color::hex(0x7fa7e0);
const PURPLE: Color = Color::hex(0xa58be0);
const GREEN: Color = Color::hex(0x8fbf8a);
const YELLOW: Color = Color::hex(0xd4b05c);

const TOP_BAR_H: f32 = 40.0;

const MODELS: [&str; 4] = ["claude-opus-5-5", "gpt-6-astra", "gpt-6-sol", "deepseek-v4.1-flash"];
const PROVIDERS: [&str; 4] = ["Anthropic", "OpenAI", "OpenAI", "DeepSeek"];
const EFFORTS: [&str; 4] = ["low", "medium", "high", "xhigh"];
/// Effort index meaning "model default" (no segment selected, not shown on the node).
const NO_EFFORT: usize = 4;
const TOOLS: [&str; 6] = ["Terminal", "Debugger", "Browser", "Web", "Computer", "Edit files"];
const BASED_ON: [&str; 3] = ["None", "Researcher", "Reviewer"];

// ---------------------------------------------------------------------------
// Icons: Lucide icons from plume's bundled set, resolved once in `App::init`.

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Icon {
    Agent,
    Team,
    Branch,
    Parallel,
    Wait,
    Loop,
    Ask,
    Terminal,
    Tests,
    Build,
    Commit,
    Plug,
    Chat,
    PullRequest,
    Save,
    Clock,
    Flag,
    Arrow,
    Swarm,
    Search,
    Trash,
    Map,
    Check,
    Flow,
    Grid,
    Sliders,
}

/// Lucide name of each [`Icon`], in declaration order.
const ICON_NAMES: [&str; ICON_COUNT] = [
    "bot",
    "users",
    "git-branch",
    "columns-2",
    "merge",
    "repeat",
    "hand",
    "terminal",
    "flask-conical",
    "hammer",
    "git-commit-horizontal",
    "plug",
    "message-square",
    "git-pull-request",
    "save",
    "clock",
    "flag",
    "arrow-right",
    "sparkles",
    "search",
    "trash-2",
    "maximize-2",
    "check",
    "workflow",
    "layout-grid",
    "sliders-horizontal",
];
const ICON_COUNT: usize = 26;

static ICONS: OnceLock<[IconId; ICON_COUNT]> = OnceLock::new();

/// Looks up every icon once; unknown names are a bug in `ICON_NAMES`.
fn load_icons(assets: &Assets) {
    let ids = ICON_NAMES.map(|name| assets.icons.get(name).unwrap_or_else(|| panic!("missing Lucide icon {name:?}")));
    let _ = ICONS.set(ids);
}

impl Icon {
    fn id(self) -> IconId {
        ICONS.get().expect("icons are loaded in App::init")[self as usize]
    }
}

/// Paints `icon` centered at `c`, `size` px across. The swarm icon sits on an orange tile.
fn icon(p: &mut DrawList, icon: Icon, c: Vec2, size: f32, color: Color) {
    let r = Rect::from_center_size(c, vec2(size, size));
    if icon == Icon::Swarm {
        p.rect(r, size * 0.22, ORANGE);
        p.icon(Rect::from_center_size(c, vec2(size * 0.72, size * 0.72)), icon.id(), Color::hex(0xfff3ee));
    } else {
        p.icon(r, icon.id(), color);
    }
}

/// A stylized dove: two swept wings, body and tail.
fn dove_logo(p: &mut DrawList, c: Vec2, color: Color) {
    let s = 10.0;
    let pt = |x: f32, y: f32| c + vec2(x * s, y * s);
    let w = 1.7;
    let wing = |p: &mut DrawList, pts: &[(f32, f32)]| {
        let mut buf = [Vec2::ZERO; 6];
        for (o, &(x, y)) in buf.iter_mut().zip(pts) {
            *o = pt(x, y);
        }
        p.polyline(&buf[..pts.len()], w, color);
    };
    // Back wing, front wing, body + head, tail.
    wing(p, &[(-0.95, -0.75), (-0.55, -0.15), (-0.1, 0.15)]);
    wing(p, &[(-0.5, -0.95), (-0.15, -0.35), (0.15, 0.05)]);
    wing(p, &[(-0.8, 0.25), (-0.3, 0.55), (0.25, 0.55), (0.6, 0.2), (0.75, -0.2), (0.95, -0.25)]);
    wing(p, &[(-0.8, 0.25), (-0.1, 0.15), (0.6, 0.2)]);
    wing(p, &[(-0.3, 0.55), (-0.55, 0.9)]);
}

// ---------------------------------------------------------------------------
// Flow model

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Kind {
    Trigger,
    Input,
    Flow,
    Tool,
    Swarm,
    Lead,
    Agent,
    Output,
}

impl Kind {
    fn name(self) -> &'static str {
        match self {
            Kind::Trigger => "Trigger",
            Kind::Input => "Swarm input",
            Kind::Flow => "Flow control",
            Kind::Tool => "Tool",
            Kind::Swarm => "Swarm · double-click to open",
            Kind::Lead => "Team lead",
            Kind::Agent => "Agent",
            Kind::Output => "Output",
        }
    }
    fn is_agent(self) -> bool {
        matches!(self, Kind::Swarm | Kind::Lead | Kind::Agent)
    }
}

/// What a wire (and the ports at its ends) carries.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum WireKind {
    /// "runs next": control flow, white, arrow ports.
    Next,
    /// "hands work to": orange.
    Work,
    /// "results": blue.
    Results,
}

impl WireKind {
    fn color(self) -> Color {
        match self {
            WireKind::Next => TEXT,
            WireKind::Work => ORANGE,
            WireKind::Results => BLUE,
        }
    }
}

#[derive(Clone)]
struct Port {
    name: &'static str,
    kind: WireKind,
}

#[derive(Clone)]
struct Node {
    uid: u64,
    kind: Kind,
    icon: Icon,
    tint: Color,
    title: String,
    /// Canvas position of the top-left corner.
    pos: Vec2,
    width: f32,
    /// Description shown under the title (non-agents, swarms).
    desc: String,
    inputs: Vec<Port>,
    outputs: Vec<Port>,
    // Agent settings.
    model: usize,
    effort: usize,
    purpose: String,
    instructions: String,
    tools: [bool; 6],
    based_on: usize,
    copies: f64,
    own_copy: bool,
    /// "talks to …" pill above the node.
    talk: Option<&'static str>,
    /// Graph opened by double-clicking.
    sub: Option<usize>,
}

fn port(name: &'static str, kind: WireKind) -> Port {
    Port { name, kind }
}

// Node geometry in canvas units.
const HEADER: f32 = 30.0;
const ROW: f32 = 19.0;
const PAD_TOP: f32 = 5.0;
const PAD_BOTTOM: f32 = 6.0;

impl Node {
    fn new(kind: Kind, title: &str, x: f32, y: f32) -> Node {
        let (icon, tint) = match kind {
            Kind::Trigger => (Icon::Chat, GREEN),
            Kind::Input => (Icon::Arrow, GREEN),
            Kind::Flow => (Icon::Parallel, PURPLE),
            Kind::Tool => (Icon::Terminal, BLUE),
            Kind::Swarm | Kind::Agent => (Icon::Swarm, ORANGE),
            Kind::Lead => (Icon::Team, ORANGE),
            Kind::Output => (Icon::Flag, GREEN),
        };
        Node {
            uid: 0,
            kind,
            icon,
            tint,
            title: title.to_string(),
            pos: vec2(x, y),
            width: 149.0,
            desc: String::new(),
            inputs: Vec::new(),
            outputs: Vec::new(),
            model: 0,
            effort: NO_EFFORT,
            purpose: String::new(),
            instructions: String::new(),
            tools: [false; 6],
            based_on: 0,
            copies: 1.0,
            own_copy: false,
            talk: None,
            sub: None,
        }
    }
    fn desc(mut self, d: &str) -> Node {
        self.desc = d.to_string();
        self
    }
    fn look(mut self, icon: Icon, tint: Color) -> Node {
        self.icon = icon;
        self.tint = tint;
        self
    }
    fn ports(mut self, inputs: &[(&'static str, WireKind)], outputs: &[(&'static str, WireKind)]) -> Node {
        self.inputs = inputs.iter().map(|&(n, k)| port(n, k)).collect();
        self.outputs = outputs.iter().map(|&(n, k)| port(n, k)).collect();
        self
    }
    fn agent(mut self, model: usize, effort: usize, purpose: &str) -> Node {
        self.model = model;
        self.effort = effort;
        self.purpose = purpose.to_string();
        self
    }
    fn tools(mut self, tools: &[usize]) -> Node {
        for &t in tools {
            self.tools[t] = true;
        }
        self
    }
    fn copies(mut self, n: f64) -> Node {
        self.copies = n;
        self
    }
    fn width(mut self, w: f32) -> Node {
        self.width = w;
        self
    }

    /// The mono model chip row.
    fn chip(&self) -> Option<String> {
        let model = MODELS[self.model];
        match self.kind {
            Kind::Swarm => Some(match EFFORTS.get(self.effort) {
                Some(e) => format!("lead · {model} · {e}"),
                None => format!("lead · {model}"),
            }),
            Kind::Lead | Kind::Agent => Some(model.to_string()),
            _ => None,
        }
    }
    /// The muted description row.
    fn description(&self) -> Option<String> {
        let text = match self.kind {
            Kind::Lead | Kind::Agent => match EFFORTS.get(self.effort) {
                Some(e) if !self.purpose.is_empty() => format!("{e} · {}", self.purpose),
                Some(e) => e.to_string(),
                None => self.purpose.clone(),
            },
            _ => self.desc.clone(),
        };
        (!text.is_empty()).then_some(text)
    }
    /// The faint row: tools (mono) or a hint.
    fn faint(&self) -> Option<(String, bool)> {
        match self.kind {
            Kind::Swarm => Some(("Double-click to open".to_string(), false)),
            Kind::Lead | Kind::Agent => {
                let tools: Vec<String> =
                    TOOLS.iter().zip(self.tools).filter(|(_, on)| *on).map(|(t, _)| t.to_lowercase()).collect();
                (!tools.is_empty()).then(|| (tools.join(" · "), true))
            }
            _ => None,
        }
    }
    fn info_rows(&self) -> usize {
        self.chip().is_some() as usize + self.description().is_some() as usize + self.faint().is_some() as usize
    }
    fn port_rows(&self) -> usize {
        self.inputs.len().max(self.outputs.len())
    }
    fn canvas_rect(&self) -> Rect {
        let rows = (self.info_rows() + self.port_rows()) as f32;
        Rect::from_min_size(self.pos, vec2(self.width, HEADER + PAD_TOP + rows * ROW + PAD_BOTTOM))
    }
    /// Canvas position of an input (`output == false`) or output port.
    fn port_pos(&self, output: bool, index: usize) -> Vec2 {
        let row = (self.info_rows() + index) as f32;
        let y = self.pos.y + HEADER + PAD_TOP + row * ROW + ROW * 0.5;
        vec2(if output { self.pos.x + self.width } else { self.pos.x }, y)
    }
}

/// (node index, port index)
type PortRef = (usize, usize);

#[derive(Clone, Copy)]
struct Wire {
    /// (node index, output port index)
    from: (usize, usize),
    /// (node index, input port index)
    to: (usize, usize),
}

struct Graph {
    name: &'static str,
    nodes: Vec<Node>,
    wires: Vec<Wire>,
    /// "can talk" links between two nodes of this graph.
    talks: Vec<(usize, usize)>,
    /// Paint order (node indices, topmost last).
    order: Vec<usize>,
    selected: Option<u64>,
    canvas: CanvasState,
    fitted: bool,
}

impl Graph {
    fn new(name: &'static str, nodes: Vec<Node>, wires: &[(PortRef, PortRef)], next_uid: &mut u64) -> Graph {
        let mut nodes = nodes;
        for n in &mut nodes {
            n.uid = *next_uid;
            *next_uid += 1;
        }
        let order = (0..nodes.len()).collect();
        let canvas = CanvasState { grid: GridKind::Lines, grid_spacing: 106.0, ..CanvasState::default() };
        Graph {
            name,
            nodes,
            wires: wires.iter().map(|&(from, to)| Wire { from, to }).collect(),
            talks: Vec::new(),
            order,
            selected: None,
            canvas,
            fitted: false,
        }
    }

    fn index_of(&self, uid: u64) -> Option<usize> {
        self.nodes.iter().position(|n| n.uid == uid)
    }

    fn add_node(&mut self, mut node: Node, next_uid: &mut u64) {
        node.uid = *next_uid;
        *next_uid += 1;
        self.selected = Some(node.uid);
        self.nodes.push(node);
        self.order.push(self.nodes.len() - 1);
    }

    fn delete_node(&mut self, uid: u64) {
        let Some(i) = self.index_of(uid) else { return };
        self.nodes.remove(i);
        let shift = |j: usize| if j > i { j - 1 } else { j };
        self.wires.retain(|w| w.from.0 != i && w.to.0 != i);
        for w in &mut self.wires {
            w.from.0 = shift(w.from.0);
            w.to.0 = shift(w.to.0);
        }
        self.talks.retain(|&(a, b)| a != i && b != i);
        for t in &mut self.talks {
            *t = (shift(t.0), shift(t.1));
        }
        self.order.retain(|&j| j != i);
        for j in &mut self.order {
            *j = shift(*j);
        }
        if self.selected == Some(uid) {
            self.selected = None;
        }
    }

    /// Wire kind is the kind of the output port it starts at.
    fn wire_kind(&self, w: &Wire) -> WireKind {
        self.nodes[w.from.0].outputs[w.from.1].kind
    }

    /// Bounding box of all nodes (and talk pills) in canvas units.
    fn bounds(&self) -> Option<Rect> {
        self.nodes.iter().map(|n| {
            let r = n.canvas_rect();
            if n.talk.is_some() {
                Rect::from_min_max(r.min - vec2(0.0, 30.0), r.max)
            } else {
                r
            }
        }).reduce(|a, b| a.union(&b))
    }

    /// Zooms and centers so every node is visible (never above 100%).
    fn fit(&mut self, view: Rect) {
        let Some(b) = self.bounds() else { return };
        let zoom = ((view.width() - 100.0) / b.width()).min((view.height() - 140.0) / b.height()).clamp(self.canvas.min_zoom, 1.0);
        self.canvas.zoom = zoom;
        self.canvas.offset = view.size() * 0.5 - b.center() * zoom;
    }

    /// The incoming / outgoing neighbours of node `i` by wire kind, for the inspector.
    fn neighbours(&self, i: usize, kind: WireKind, outgoing: bool) -> Vec<String> {
        let mut names: Vec<String> = Vec::new();
        for w in &self.wires {
            if self.wire_kind(w) != kind {
                continue;
            }
            let (me, other) = if outgoing { (w.from.0, w.to.0) } else { (w.to.0, w.from.0) };
            let name = &self.nodes[other].title;
            if me == i && !names.contains(name) {
                names.push(name.clone());
            }
        }
        names
    }
}

fn top_level(next_uid: &mut u64) -> Graph {
    use WireKind::*;
    let nodes = vec![
        Node::new(Kind::Trigger, "On prompt", 333.0, 655.0).desc("Your message to Flock").ports(&[], &[("then", Next), ("task", Work)]),
        Node::new(Kind::Flow, "Parallel", 526.0, 655.0)
            .desc("Both at once")
            .ports(&[("start", Next), ("task", Work)], &[("a", Work), ("b", Work)]),
        Node::new(Kind::Swarm, "Research swarm", 719.0, 441.0)
            .width(221.0)
            .agent(0, 3, "researches the question")
            .desc("×8 researchers · ×4 docs readers")
            .ports(&[("task", Work)], &[("findings", Results)]),
        Node::new(Kind::Swarm, "Build swarm", 719.0, 833.0)
            .width(221.0)
            .agent(1, 2, "builds the change")
            .desc("×3 c++ coders · ×1 tests agent")
            .ports(&[("task", Work)], &[("result", Results)]),
        Node::new(Kind::Flow, "Wait for all", 1026.0, 655.0)
            .look(Icon::Wait, PURPLE)
            .desc("Waits for 2")
            .ports(&[("a", Results), ("b", Results)], &[("then", Next), ("all", Results)]),
        Node::new(Kind::Agent, "Synthesizer", 1225.0, 655.0)
            .agent(0, 2, "merges the research and the build into one report")
            .ports(&[("start", Next), ("task", Work), ("inputs", Results)], &[("then", Next), ("result", Results)]),
        Node::new(Kind::Output, "Report to you", 1468.0, 664.0)
            .look(Icon::Flag, YELLOW)
            .desc("Summary + diff in chat")
            .ports(&[("report", Next), ("results", Results)], &[]),
    ];
    let mut g = Graph::new(
        "Flock flow",
        nodes,
        &[
            ((0, 0), (1, 0)),
            ((0, 1), (1, 1)),
            ((1, 0), (2, 0)),
            ((1, 1), (3, 0)),
            ((2, 0), (4, 0)),
            ((3, 0), (4, 1)),
            ((4, 0), (5, 0)),
            ((4, 1), (5, 2)),
            ((5, 0), (6, 0)),
            ((5, 1), (6, 1)),
        ],
        next_uid,
    );
    g.nodes[2].sub = Some(1);
    g.nodes[3].sub = Some(2);
    g.talks.push((2, 3));
    g
}

fn research_swarm(next_uid: &mut u64) -> Graph {
    use WireKind::*;
    let mut lead = Node::new(Kind::Lead, "Research lead", 555.0, 478.0)
        .agent(0, 3, "leads the research: splits the question, hands it to researchers and docs readers, merges what they find.")
        .tools(&[3])
        .ports(&[("task", Work)], &[("hands work to", Work), ("when done", Next)]);
    lead.talk = Some("talks to Build swarm");
    let nodes = vec![
        Node::new(Kind::Input, "Swarm input", 362.0, 478.0).desc("the swarm's task").ports(&[], &[("task", Work)]),
        lead,
        Node::new(Kind::Agent, "Researcher", 782.0, 407.0)
            .agent(3, NO_EFFORT, "answers one narrow question with sources")
            .copies(8.0)
            .ports(&[("task", Work)], &[("result", Results)]),
        Node::new(Kind::Agent, "Docs reader", 782.0, 549.0)
            .agent(2, NO_EFFORT, "reads external docs and summarizes what matters")
            .tools(&[3])
            .copies(4.0)
            .ports(&[("task", Work)], &[("result", Results)]),
        Node::new(Kind::Output, "Output", 995.0, 478.0).ports(&[("done", Next), ("findings", Results)], &[]),
    ];
    Graph::new(
        "Research swarm",
        nodes,
        &[((0, 0), (1, 0)), ((1, 0), (2, 0)), ((1, 0), (3, 0)), ((1, 1), (4, 0)), ((2, 0), (4, 1)), ((3, 0), (4, 1))],
        next_uid,
    )
}

fn build_swarm(next_uid: &mut u64) -> Graph {
    use WireKind::*;
    let mut lead = Node::new(Kind::Lead, "Build lead", 557.0, 425.0)
        .agent(1, 2, "leads the build: plans the change and splits it between the coders and the tests agent.")
        .tools(&[0])
        .ports(&[("task", Work)], &[("hands work to", Work), ("when done", Next), ("result", Results)]);
    lead.talk = Some("talks to Research swarm");
    let nodes = vec![
        Node::new(Kind::Input, "Swarm input", 365.0, 425.0).desc("the swarm's task").ports(&[], &[("task", Work)]),
        lead,
        Node::new(Kind::Agent, "C++ coder", 785.0, 354.0)
            .agent(1, 1, "implements one part of the change")
            .tools(&[0, 5])
            .copies(3.0)
            .ports(&[("task", Work)], &[]),
        Node::new(Kind::Agent, "Tests agent", 791.0, 609.0)
            .agent(1, 1, "writes and runs the tests")
            .tools(&[0, 5])
            .ports(&[("task", Work)], &[]),
        Node::new(Kind::Output, "Output", 998.0, 425.0).ports(&[("done", Next), ("result", Results)], &[]),
    ];
    Graph::new(
        "Build swarm",
        nodes,
        &[((0, 0), (1, 0)), ((1, 0), (2, 0)), ((1, 0), (3, 0)), ((1, 1), (4, 0)), ((1, 2), (4, 1))],
        next_uid,
    )
}

/// The node a palette item creates.
fn palette_node(item: PaletteItem, pos: Vec2) -> Node {
    use WireKind::*;
    let (kind, desc) = match item.section {
        0 => (if item.label == "Team lead" { Kind::Lead } else { Kind::Agent }, ""),
        1 => (Kind::Flow, "Flow control"),
        2 => (Kind::Tool, "Runs in the repo"),
        3 => (Kind::Trigger, "Starts the flow"),
        _ => (Kind::Output, "Shown to you"),
    };
    let node = Node::new(kind, item.label, pos.x, pos.y).look(item.icon, item.tint).desc(desc);
    match kind {
        Kind::Agent | Kind::Lead => node.look(if kind == Kind::Lead { Icon::Team } else { Icon::Swarm }, ORANGE).agent(0, 2, "does one job").ports(&[("task", Work)], &[("result", Results)]),
        Kind::Flow => node.ports(&[("start", Next), ("task", Work)], &[("then", Next), ("out", Work)]),
        Kind::Tool => node.ports(&[("start", Next)], &[("then", Next), ("output", Results)]),
        Kind::Trigger => node.ports(&[], &[("then", Next), ("task", Work)]),
        _ => node.ports(&[("report", Next), ("results", Results)], &[]),
    }
}

// ---------------------------------------------------------------------------
// Node palette

#[derive(Clone, Copy, Debug, PartialEq)]
struct PaletteItem {
    section: usize,
    icon: Icon,
    label: &'static str,
    tint: Color,
}

/// Title, tint and (icon, label) items of one palette section.
type Section = (&'static str, Color, &'static [(Icon, &'static str)]);

const SECTIONS: [Section; 5] = [
    ("Agents", ORANGE, &[(Icon::Agent, "Agent"), (Icon::Team, "Team lead")]),
    (
        "Flow control",
        PURPLE,
        &[(Icon::Branch, "Branch"), (Icon::Parallel, "Parallel"), (Icon::Wait, "Wait for all"), (Icon::Loop, "Loop until"), (Icon::Ask, "Ask me first")],
    ),
    (
        "Tools",
        BLUE,
        &[(Icon::Terminal, "Run command"), (Icon::Tests, "Run tests"), (Icon::Build, "Build"), (Icon::Commit, "Commit"), (Icon::Plug, "MCP tool")],
    ),
    (
        "Triggers",
        GREEN,
        &[(Icon::Chat, "On prompt"), (Icon::PullRequest, "On PR comment"), (Icon::Save, "On file save"), (Icon::Clock, "On schedule")],
    ),
    ("Output", YELLOW, &[(Icon::Flag, "Report to you")]),
];

// ---------------------------------------------------------------------------
// App state

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
enum Pane {
    Nodes,
    Canvas,
    Inspector,
}

impl DockTab for Pane {
    fn title(&self) -> &str {
        match self {
            Pane::Nodes => "Nodes",
            Pane::Canvas => "Canvas",
            Pane::Inspector => "Inspector",
        }
    }
    fn icon(&self) -> Option<IconId> {
        Some(match self {
            Pane::Nodes => Icon::Grid,
            Pane::Canvas => Icon::Flow,
            Pane::Inspector => Icon::Sliders,
        }.id())
    }
    /// The three panes can be rearranged but not closed.
    fn closable(&self) -> bool {
        false
    }
}

struct State {
    graphs: Vec<Graph>,
    /// Graph shown on the canvas (0 = the flow, others = swarms).
    current: usize,
    next_uid: u64,
    flow_name: String,
    budget: f64,
    max_agents: f64,
    max_depth: f64,
    messaging: usize,
    query: String,
    palette_drag: Option<PaletteItem>,
    /// Canvas point at the center of the view (where clicked palette items go).
    view_center: Vec2,
    delete_selected: bool,
    show_test_run: bool,
    show_templates: bool,
    template: usize,
}

struct Dove {
    dock: DockState<Pane>,
    s: State,
}

impl Dove {
    fn new() -> Dove {
        let mut dock = DockState::new(vec![Pane::Canvas]);
        let canvas = dock.root_id();
        dock.split(canvas, Side::Left, 0.135, vec![Pane::Nodes]);
        dock.split(canvas, Side::Right, 0.22, vec![Pane::Inspector]);
        let mut next_uid = 1;
        let graphs = vec![top_level(&mut next_uid), research_swarm(&mut next_uid), build_swarm(&mut next_uid)];
        Dove {
            dock,
            s: State {
                graphs,
                current: 0,
                next_uid,
                flow_name: "Research + build".to_string(),
                budget: 10.0,
                max_agents: 16.0,
                max_depth: 2.0,
                messaging: 0,
                query: String::new(),
                palette_drag: None,
                view_center: Vec2::ZERO,
                delete_selected: false,
                show_test_run: false,
                show_templates: false,
                template: 0,
            },
        }
    }
}

impl App for Dove {
    fn init(&mut self, assets: &mut Assets) {
        load_icons(assets);
    }

    fn ui(&mut self, ui: &mut Ui) {
        let Dove { dock, s } = self;
        let screen = ui.screen_rect();
        let (bar, rest) = screen.split_top(TOP_BAR_H);
        top_bar(ui, s, bar);
        ui.dock_area(dock, rest, |ui, pane| match pane {
            Pane::Nodes => nodes_pane(ui, s),
            Pane::Canvas => canvas_pane(ui, s),
            Pane::Inspector => inspector_pane(ui, s),
        });
        floating_windows(ui, s);

        // Keyboard: Delete removes the selected node, Escape deselects.
        if !ui.wants_keyboard() {
            if ui.input().key_pressed(Key::Delete) {
                s.delete_selected = true;
            }
            if ui.input().key_pressed(Key::Escape) {
                s.graphs[s.current].selected = None;
            }
        }
        if s.delete_selected {
            s.delete_selected = false;
            let g = &mut s.graphs[s.current];
            if let Some(uid) = g.selected {
                g.delete_node(uid);
            }
            ui.request_repaint();
        }

        // Palette drag preview follows the pointer above everything.
        if let (Some(item), Some(p)) = (s.palette_drag, ui.pointer_pos()) {
            ui.set_cursor(CursorIcon::Grabbing);
            ui.overlay("palette_drag", |ui| {
                let tw = ui.text_width(item.label, FontId::UI, 13.5);
                let r = Rect::from_min_size(p + vec2(12.0, 6.0), vec2(tw + 40.0, 28.0));
                let pt = ui.painter();
                pt.shadow(r, 6.0, Color::BLACK.with_alpha(0.45), 14.0, 0.0, vec2(0.0, 4.0));
                pt.rect_bordered(r, 6.0, RAISED, 1.0, ORANGE.with_alpha(0.7));
                icon(pt, item.icon, vec2(r.min.x + 15.0, r.center().y), 11.0, item.tint);
                ui.paint_text(Rect::from_min_max(r.min + vec2(28.0, 0.0), r.max), Align::Left, item.label, FontId::UI, 13.5, TEXT);
            });
        }
        if !ui.input().button_down(PointerButton::Primary) && s.palette_drag.is_some() {
            s.palette_drag = None;
            ui.request_repaint();
        }
    }
}

// ---------------------------------------------------------------------------
// Top bar

fn top_bar(ui: &mut Ui, s: &mut State, bar: Rect) {
    let p = ui.painter();
    p.rect(bar, 0.0, TOP_BAR);
    p.rect(Rect::from_xywh(bar.min.x, bar.max.y - 1.0, bar.width(), 1.0), 0.0, BORDER);
    dove_logo(p, vec2(bar.min.x + 21.0, bar.center().y), TEXT);

    // Breadcrumb: "Flock flow > Research swarm"; the root is a link inside a swarm.
    let root = s.graphs[0].name;
    let mut x = bar.min.x + 42.0;
    let w = ui.text_width(root, FontId::UI, 14.0);
    let r = Rect::from_xywh(x, bar.min.y + 8.0, w, bar.height() - 16.0);
    if s.current != 0 {
        let id = ui.make_id("crumb_root");
        let resp = ui.interact(r, id, Sense::CLICK);
        let hover = ui.animate_bool(id.with("hover"), resp.hovered);
        if resp.hovered {
            ui.set_cursor(CursorIcon::Pointer);
        }
        if resp.clicked {
            s.current = 0;
        }
        ui.paint_text(r, Align::Left, root, FontId::UI, 14.0, MUTED.lerp(TEXT, hover));
        x += w + 12.0;
        let c = vec2(x + 2.0, bar.center().y);
        ui.painter().polyline(&[c + vec2(-2.0, -4.0), c + vec2(2.0, 0.0), c + vec2(-2.0, 4.0)], 1.3, FAINT);
        x += 14.0;
        let name = s.graphs[s.current].name;
        let r = Rect::from_xywh(x, r.min.y, 300.0, r.height());
        ui.paint_text(r, Align::Left, name, FontId::UI, 14.0, TEXT);
    } else {
        ui.paint_text(r, Align::Left, root, FontId::UI, 14.0, TEXT);
    }

    // Centered title and subtitle.
    let c = bar.center().x;
    ui.paint_text(Rect::from_xywh(c - 300.0, bar.min.y + 2.0, 600.0, 20.0), Align::Center, &s.flow_name, FontId::UI_SEMIBOLD, 14.5, TEXT);
    ui.paint_text(Rect::from_xywh(c - 300.0, bar.min.y + 20.0, 600.0, 17.0), Align::Center, "your flow · saved", FontId::UI, 12.5, MUTED);

    // Right side, laid out right to left.
    let agents = s.graphs.iter().flat_map(|g| &g.nodes).filter(|n| matches!(n.kind, Kind::Lead | Kind::Agent)).count();
    let row_h = ui.style().interact_height;
    let group = Rect::from_min_max(vec2(c + 220.0, bar.center().y - row_h * 0.5), vec2(bar.max.x - 10.0, bar.max.y));
    ui.child(group, |ui| {
        ui.right_to_left(|ui| {
            if ui.primary_button("Done").clicked {
                s.show_test_run = false;
                s.show_templates = false;
                s.graphs[s.current].selected = None;
            }
            let (run, menu) = split_button(ui, "Test run");
            if run || menu {
                s.show_test_run = !s.show_test_run;
            }
            if ui.button("Templates").clicked {
                s.show_templates = !s.show_templates;
            }
            valid_pill(ui, &format!("Flow is valid · {agents} agents"));
        });
    });
}

/// "[ Test run | v ]": returns (main clicked, menu clicked).
fn split_button(ui: &mut Ui, label: &str) -> (bool, bool) {
    let st = ui.style().clone();
    let main_w = ui.text_width(label, FontId::UI, st.font_size) + 2.0 * st.button_padding;
    let rect = ui.allocate(vec2(main_w + 26.0, st.interact_height));
    let (a, b) = rect.split_left(main_w);
    let id = ui.make_id(("split", label));
    let ra = ui.interact(a, id, Sense::CLICK);
    let rb = ui.interact(b, id.with("menu"), Sense::CLICK);
    let ha = ui.animate_bool(id.with("ha"), ra.hovered);
    let hb = ui.animate_bool(id.with("hb"), rb.hovered);
    let rad = st.rounding;
    let p = ui.painter();
    p.rect(rect, rad, st.raised);
    p.rect(a, Corners([rad, 0.0, 0.0, rad]), st.raised_hover.with_alpha(ha));
    p.rect(b, Corners([0.0, rad, rad, 0.0]), st.raised_hover.with_alpha(hb));
    p.rect_bordered(rect, rad, Color::TRANSPARENT, 1.0, st.border_strong);
    p.rect(Rect::from_xywh(b.min.x, rect.min.y + 1.0, 1.0, rect.height() - 2.0), 0.0, st.border_strong);
    let c = b.center();
    p.polyline(&[c + vec2(-3.5, -1.5), c + vec2(0.0, 2.0), c + vec2(3.5, -1.5)], 1.4, st.text_muted.lerp(st.text, hb));
    ui.paint_text(a, Align::Center, label, FontId::UI, st.font_size, st.text);
    (ra.clicked, rb.clicked)
}

fn valid_pill(ui: &mut Ui, text: &str) {
    let size = ui.style().font_size;
    let tw = ui.text_width(text, FontId::UI, size);
    let rect = ui.allocate(vec2(tw + 40.0, ui.style().interact_height));
    let p = ui.painter();
    p.rect_bordered(rect, 6.0, GREEN.with_alpha(0.07), 1.0, GREEN.with_alpha(0.28));
    icon(p, Icon::Check, vec2(rect.min.x + 16.0, rect.center().y), 10.0, GREEN);
    ui.paint_text(Rect::from_min_max(rect.min + vec2(28.0, 0.0), rect.max), Align::Left, text, FontId::UI, size, GREEN);
}

// ---------------------------------------------------------------------------
// Nodes pane

/// Splits `text` into lines no wider than `max_w`.
fn wrap(ui: &mut Ui, text: &str, font: FontId, size: f32, max_w: f32) -> Vec<String> {
    let mut lines = Vec::new();
    let mut cur = String::new();
    for word in text.split(' ') {
        let candidate = if cur.is_empty() { word.to_string() } else { format!("{cur} {word}") };
        if !cur.is_empty() && ui.text_width(&candidate, font, size) > max_w {
            lines.push(std::mem::replace(&mut cur, word.to_string()));
        } else {
            cur = candidate;
        }
    }
    if !cur.is_empty() {
        lines.push(cur);
    }
    lines
}

/// Word-wrapped text block filling the width.
fn paragraph(ui: &mut Ui, text: &str, size: f32, color: Color) {
    let w = ui.available_width();
    let lines = wrap(ui, text, FontId::UI, size, w);
    let lh = ui.fonts().line_height(FontId::UI, size);
    let r = ui.allocate(vec2(w, lh * lines.len() as f32));
    for (i, l) in lines.iter().enumerate() {
        ui.painter().text(vec2(r.min.x, r.min.y + i as f32 * lh), l.as_str(), FontId::UI, size, color);
    }
}

fn nodes_pane(ui: &mut Ui, s: &mut State) {
    let full = ui.max_rect();
    let resp = TextEdit::new(&mut s.query).hint("Add a node").padding_left(30.0).show(ui);
    icon(ui.painter(), Icon::Search, vec2(resp.rect.min.x + 15.0, resp.rect.center().y), 12.0, MUTED);

    // Hint pinned to the bottom.
    let size = 12.5;
    let lines = wrap(ui, "Drag onto the canvas, or press Space on the canvas", FontId::UI, size, full.width());
    let lh = ui.fonts().line_height(FontId::UI, size);
    let hint_top = full.max.y - lh * lines.len() as f32;
    for (i, l) in lines.iter().enumerate() {
        ui.painter().text(vec2(full.min.x, hint_top + i as f32 * lh), l.as_str(), FontId::UI, size, MUTED);
    }

    let list = Rect::from_min_max(vec2(full.min.x, resp.rect.max.y + 10.0), vec2(full.max.x, hint_top - 8.0));
    let query = s.query.trim().to_lowercase();
    ui.child_clipped(list, |ui| {
        ui.scroll_area("palette", |ui| {
            let mut any = false;
            for (section, (title, tint, items)) in SECTIONS.iter().enumerate() {
                let shown: Vec<&(Icon, &str)> = items.iter().filter(|(_, l)| l.to_lowercase().contains(&query)).collect();
                if shown.is_empty() {
                    continue;
                }
                if any {
                    ui.add_space(4.0);
                }
                any = true;
                ui.text(title, FontId::UI, 13.0, MUTED);
                ui.add_space(-1.0);
                for &&(ic, label) in &shown {
                    let item = PaletteItem { section, icon: ic, label, tint: *tint };
                    let r = palette_item(ui, item);
                    if r.drag_started {
                        s.palette_drag = Some(item);
                    }
                    if r.clicked {
                        let g = &mut s.graphs[s.current];
                        let pos = s.view_center - vec2(75.0, 40.0);
                        g.add_node(palette_node(item, pos), &mut s.next_uid);
                    }
                }
            }
            if !any {
                ui.label_muted("No matching nodes.");
            }
        });
    });
}

fn palette_item(ui: &mut Ui, item: PaletteItem) -> plumeui::ui::Response {
    let w = ui.available_width();
    // Rows are 27px apart: the hover background spans the layout gap too.
    let slot = ui.allocate(vec2(w, 21.0));
    let rect = Rect::from_min_max(slot.min - vec2(0.0, 3.0), slot.max + vec2(0.0, 3.0));
    let id = ui.make_id(("palette", item.label));
    let resp = ui.interact(rect, id, Sense::CLICK_AND_DRAG);
    let hover = ui.animate_bool(id.with("hover"), resp.hovered || resp.dragged);
    if resp.hovered {
        ui.set_cursor(CursorIcon::Grab);
    }
    let p = ui.painter();
    if hover > 0.0 {
        p.rect(rect, 5.0, RAISED.with_alpha(0.8 * hover));
    }
    let ic = Rect::from_center_size(vec2(rect.min.x + 13.0, rect.center().y), vec2(18.0, 18.0));
    p.rect(ic, 4.0, item.tint.with_alpha(0.14));
    icon(p, item.icon, ic.center(), 11.0, item.tint);
    let tr = Rect::from_min_max(vec2(rect.min.x + 31.0, rect.min.y), rect.max);
    ui.paint_text(tr, Align::Left, item.label, FontId::UI, 14.0, TEXT);
    resp
}

// ---------------------------------------------------------------------------
// Canvas pane

#[derive(Clone, Copy, PartialEq)]
enum ZoomOp {
    In,
    Out,
    Reset,
    Fit,
}

#[derive(Default)]
struct ViewOut {
    zoom: Option<ZoomOp>,
    open: Option<usize>,
}

fn canvas_pane(ui: &mut Ui, s: &mut State) {
    // The canvas fills the whole pane body, ignoring the content padding.
    let rect = ui.clip_rect();
    let cur = s.current;
    let dropped = s.palette_drag.filter(|_| ui.input().button_released(PointerButton::Primary).is_some());
    let g = &mut s.graphs[cur];
    if !g.fitted {
        g.fit(rect);
        g.fitted = true;
    }
    let mut cs = g.canvas;
    let out = ui.child(rect, |ui| {
        // The canvas background has this id: a press on it deselects.
        let bg = ui.make_id(("canvas", ("flow", cur)));
        if ui.is_active(bg) && ui.input().button_pressed(PointerButton::Primary).is_some() {
            g.selected = None;
        }
        ui.canvas(("flow", cur), &mut cs, |ui, t| graph_view(ui, g, t))
    });

    let view = CanvasTransform { rect, offset: cs.offset, zoom: cs.zoom };
    if let Some(op) = out.zoom {
        if op == ZoomOp::Fit {
            g.canvas = cs;
            g.fit(rect);
            cs = g.canvas;
        } else {
            let target = match op {
                ZoomOp::In => cs.zoom * 1.2,
                ZoomOp::Out => cs.zoom / 1.2,
                _ => 1.0,
            };
            let c = rect.center();
            let before = view.to_canvas(c);
            cs.zoom = target.clamp(cs.min_zoom, cs.max_zoom);
            cs.offset = c - rect.min - before * cs.zoom;
        }
    }
    g.canvas = cs;
    s.view_center = CanvasTransform { rect, offset: cs.offset, zoom: cs.zoom }.to_canvas(rect.center());

    if let (Some(item), Some(p)) = (dropped, ui.pointer_pos()) {
        if rect.contains(p) {
            let pos = view.to_canvas(p) - vec2(20.0, 15.0);
            g.add_node(palette_node(item, pos), &mut s.next_uid);
        }
    }
    if let Some(sub) = out.open {
        s.current = sub;
        ui.request_repaint();
    }
}

/// Font size scaled by the canvas zoom, quantized so zooming doesn't rasterize
/// a new glyph set for every tiny step.
fn zs(base: f32, zoom: f32) -> f32 {
    ((base * zoom * 4.0).round() / 4.0).max(1.0)
}

fn graph_view(ui: &mut Ui, g: &mut Graph, t: CanvasTransform) -> ViewOut {
    let mut out = ViewOut::default();
    let z = t.zoom;
    let Graph { nodes, wires, talks, order, selected, .. } = g;

    // Interaction first, so drags move nodes (and their wires) this frame.
    let mut raise = None;
    let mut hovered = vec![false; nodes.len()];
    for &i in order.iter() {
        let n = &mut nodes[i];
        let id = ui.make_id(("node", n.uid));
        let resp = ui.response(id, t.rect_to_screen(n.canvas_rect()), Sense::CLICK_AND_DRAG);
        hovered[i] = resp.hovered;
        if resp.pressed {
            *selected = Some(n.uid);
            raise = Some(i);
        }
        if resp.dragged {
            n.pos += resp.drag_delta * (1.0 / z);
            ui.set_cursor(CursorIcon::Grabbing);
        }
        if resp.double_clicked {
            out.open = n.sub;
        }
    }
    if let Some(i) = raise {
        order.retain(|&j| j != i);
        order.push(i);
    }

    // Wires behind the nodes.
    let width = (1.6 * z).max(1.0);
    for w in wires.iter() {
        let (a, b) = (&nodes[w.from.0], &nodes[w.to.0]);
        let kind = a.outputs[w.from.1].kind;
        let from = t.to_screen(a.port_pos(true, w.from.1));
        let to = t.to_screen(b.port_pos(false, w.to.1));
        paint_wire(ui.painter(), from, to, kind.color(), width, false, false);
    }
    // "can talk" links: dashed, from the bottom of the upper node to the top of the lower one.
    let talk_ends: Vec<(Vec2, Vec2)> = talks
        .iter()
        .map(|&(a, b)| {
            let (ra, rb) = (nodes[a].canvas_rect(), nodes[b].canvas_rect());
            let (top, bottom) = if ra.center().y <= rb.center().y { (ra, rb) } else { (rb, ra) };
            (t.to_screen(vec2(top.center().x, top.max.y)), t.to_screen(vec2(bottom.center().x, bottom.min.y)))
        })
        .collect();
    for &(p0, p1) in &talk_ends {
        let d = (p1.y - p0.y).abs() * 0.4;
        let style = StrokeStyle::new((1.4 * z).max(1.0), PURPLE).dashed(4.0 * z, 3.5 * z);
        ui.painter().cubic(p0 + vec2(0.0, 5.0 * z), p0 + vec2(0.0, d), p1 - vec2(0.0, d), p1 - vec2(0.0, 5.0 * z), style);
    }

    // Nodes, bottom to top; each registers for input above the previous ones.
    for &i in order.iter() {
        let n = &nodes[i];
        let r = t.rect_to_screen(n.canvas_rect());
        paint_node(ui, n, t, *selected == Some(n.uid), hovered[i]);
        ui.register(ui.make_id(("node", n.uid)), r, Sense::CLICK_AND_DRAG);
    }

    // Diamonds and the label of "can talk" links, above the nodes.
    for &(p0, p1) in &talk_ends {
        for c in [p0, p1] {
            let s = 4.5 * z;
            let pts = [c + vec2(0.0, -s), c + vec2(s, 0.0), c + vec2(0.0, s), c + vec2(-s, 0.0), c + vec2(0.0, -s)];
            ui.painter().polyline(&pts, (1.4 * z).max(1.0), PURPLE);
        }
        talk_pill(ui, (p0 + p1) * 0.5, "can talk", z, true);
    }

    legend(ui, t.rect);
    zoom_control(ui, t, &mut out);
    out
}

/// Purple "chat" pill; `center` is its center when `centered`, else its left-middle.
fn talk_pill(ui: &mut Ui, at: Vec2, text: &str, z: f32, centered: bool) {
    let size = zs(13.0, z);
    let tw = ui.text_width(text, FontId::UI, size);
    let (w, h) = (tw + 34.0 * z, 21.0 * z);
    let min = if centered { at - vec2(w, h) * 0.5 } else { at - vec2(0.0, h * 0.5) };
    let r = Rect::from_min_size(min, vec2(w, h));
    let p = ui.painter();
    p.rect_bordered(r, h * 0.5, BG.lerp(PURPLE, 0.07), 1.0, PURPLE.with_alpha(0.32));
    icon(p, Icon::Chat, vec2(r.min.x + 13.0 * z, r.center().y), 11.0 * z, PURPLE);
    let tr = Rect::from_min_max(r.min + vec2(24.0 * z, 0.0), r.max);
    ui.paint_text(tr, Align::Left, text, FontId::UI, size, PURPLE.lerp(TEXT, 0.2));
}

fn paint_port(p: &mut DrawList, c: Vec2, kind: WireKind, z: f32) {
    match kind {
        WireKind::Next => {
            let s = 3.6 * z;
            let pts = [c + vec2(-s * 0.8, -s), c + vec2(s, 0.0), c + vec2(-s * 0.8, s), c + vec2(-s * 0.8, -s)];
            p.polyline(&pts, 1.6 * z, TEXT);
            p.line(c + vec2(-s * 0.6, 0.0), c + vec2(s * 0.5, 0.0), 2.2 * z, TEXT);
        }
        _ => {
            let d = 7.5 * z;
            p.rect_bordered(Rect::from_center_size(c, vec2(d, d)), d * 0.5, NODE_BG, (1.5 * z).max(1.0), kind.color());
        }
    }
}

fn paint_node(ui: &mut Ui, n: &Node, t: CanvasTransform, selected: bool, hovered: bool) {
    let z = t.zoom;
    let r = t.rect_to_screen(n.canvas_rect());
    let rad = 7.0 * z;
    let hover = ui.animate_bool(ui.make_id(("node_hover", n.uid)), hovered);
    let sel = ui.animate_bool(ui.make_id(("node_sel", n.uid)), selected);

    let p = ui.painter();
    p.shadow(r, rad, Color::BLACK.with_alpha(0.4), 18.0 * z, 0.0, vec2(0.0, 5.0 * z));
    if sel > 0.0 {
        p.glow(r, rad, ORANGE.with_alpha(0.3 * sel), 26.0 * z);
    }
    p.rect(r, rad, NODE_BG);
    let (head, _) = r.split_top(HEADER * z);
    p.rect(head, Corners::top(rad), NODE_BG.lerp(n.tint, 0.12));
    let border = NODE_BORDER.lerp(BORDER_STRONG.lerp(MUTED, 0.3), hover).lerp(ORANGE, sel);
    p.rect_bordered(r, rad, Color::TRANSPARENT, if selected { 1.5 } else { 1.0 }, border);

    // Header: icon, title, copies badge.
    icon(p, n.icon, vec2(r.min.x + 17.0 * z, head.center().y), 14.0 * z, n.tint);
    let mut title_right = head.max.x - 10.0 * z;
    if n.copies > 1.0 {
        let text = format!("×{}", n.copies);
        let size = zs(11.5, z);
        let tw = ui.text_width(&text, FontId::UI, size);
        let b = Rect::from_min_size(vec2(head.max.x - 10.0 * z - tw - 19.0 * z, head.center().y - 8.5 * z), vec2(tw + 19.0 * z, 17.0 * z));
        let p = ui.painter();
        p.rect(b, b.height() * 0.5, ORANGE.with_alpha(0.16));
        p.rect(Rect::from_center_size(vec2(b.min.x + 7.5 * z, b.center().y), vec2(5.0 * z, 5.0 * z)), 2.5 * z, ORANGE);
        ui.paint_text(Rect::from_min_max(b.min + vec2(12.5 * z, 0.0), b.max), Align::Left, &text, FontId::UI, size, ORANGE);
        title_right = b.min.x - 6.0 * z;
    }
    let ts = zs(13.5, z);
    let tr = Rect::from_min_max(vec2(r.min.x + 31.0 * z, head.min.y), vec2(title_right, head.max.y));
    let title = ui.fonts().truncate(&n.title, FontId::UI_SEMIBOLD, ts, tr.width());
    ui.paint_text(tr, Align::Left, &title, FontId::UI_SEMIBOLD, ts, TEXT);

    // Body rows.
    let x0 = r.min.x + 11.0 * z;
    let x1 = r.max.x - 11.0 * z;
    let row = ROW * z;
    let mut y = r.min.y + (HEADER + PAD_TOP) * z;
    let row_rect = |y: &mut f32| {
        let rr = Rect::from_min_max(vec2(x0, *y), vec2(x1, *y + row));
        *y += row;
        rr
    };
    if let Some(chip) = n.chip() {
        let rr = row_rect(&mut y);
        let cr = Rect::from_min_max(vec2(rr.min.x - 3.0 * z, rr.min.y + 1.5 * z), vec2(rr.max.x + 3.0 * z, rr.max.y - 1.5 * z));
        ui.painter().rect(cr, 3.0 * z, CHIP_BG);
        let size = zs(11.0, z);
        let tr = Rect::from_min_max(vec2(rr.min.x + 3.0 * z, rr.min.y), rr.max);
        let text = ui.fonts().truncate(&chip, FontId::MONO, size, tr.width() - 3.0 * z);
        ui.paint_text(tr, Align::Left, &text, FontId::MONO, size, TEXT);
    }
    if let Some(desc) = n.description() {
        let rr = row_rect(&mut y);
        let size = zs(12.0, z);
        let text = ui.fonts().truncate(&desc, FontId::UI, size, rr.width());
        ui.paint_text(rr, Align::Left, &text, FontId::UI, size, MUTED);
    }
    if let Some((faint, mono)) = n.faint() {
        let rr = row_rect(&mut y);
        let (font, size) = if mono { (FontId::MONO, zs(11.0, z)) } else { (FontId::UI, zs(11.5, z)) };
        let text = ui.fonts().truncate(&faint, font, size, rr.width());
        ui.paint_text(rr, Align::Left, &text, font, size, FAINT);
    }
    let size = zs(12.0, z);
    for i in 0..n.port_rows() {
        let rr = row_rect(&mut y);
        if let Some(port) = n.inputs.get(i) {
            ui.paint_text(rr, Align::Left, port.name, FontId::UI, size, PORT_TEXT);
            paint_port(ui.painter(), vec2(r.min.x, rr.center().y), port.kind, z);
        }
        if let Some(port) = n.outputs.get(i) {
            ui.paint_text(rr, Align::Right, port.name, FontId::UI, size, PORT_TEXT);
            paint_port(ui.painter(), vec2(r.max.x, rr.center().y), port.kind, z);
        }
    }

    if let Some(text) = n.talk {
        talk_pill(ui, vec2(r.min.x + 8.0 * z, r.min.y - 17.0 * z), text, z, false);
    }
}

/// Frosted bar with a backdrop blur at the bottom of the canvas.
fn glass_bar(ui: &mut Ui, r: Rect, id_source: &str) {
    let id = ui.make_id(id_source);
    ui.interact(r, id, Sense::HOVER);
    let p = ui.painter();
    p.shadow(r, 7.0, Color::BLACK.with_alpha(0.3), 12.0, 0.0, vec2(0.0, 3.0));
    p.backdrop_blur(r, 7.0, 12.0, BG.with_alpha(0.72));
    p.rect_bordered(r, 7.0, Color::TRANSPARENT, 1.0, BORDER_STRONG);
}

fn legend(ui: &mut Ui, area: Rect) {
    let items = [("runs next", TEXT, false), ("hands work to", ORANGE, false), ("results", BLUE, false), ("can talk", PURPLE, true)];
    let size = 13.5;
    let widths: Vec<f32> = items.iter().map(|(l, _, _)| ui.text_width(l, FontId::UI, size)).collect();
    let (pad, sample, gap) = (14.0, 18.0, 20.0);
    let w = 2.0 * pad + widths.iter().map(|tw| sample + 8.0 + tw).sum::<f32>() + gap * (items.len() - 1) as f32;
    let r = Rect::from_xywh(area.min.x + 16.0, area.max.y - 16.0 - 30.0, w, 30.0);
    glass_bar(ui, r, "legend");
    let mut x = r.min.x + pad;
    let cy = r.center().y;
    for ((label, color, dashed), tw) in items.iter().zip(widths) {
        let style = StrokeStyle { dash: dashed.then_some((4.0, 3.0)), ..StrokeStyle::new(2.0, *color) };
        ui.painter().stroke(&[vec2(x, cy), vec2(x + sample, cy)], style);
        x += sample + 8.0;
        ui.paint_text(Rect::from_xywh(x, r.min.y, tw + 1.0, r.height()), Align::Left, label, FontId::UI, size, TEXT);
        x += tw + gap;
    }
}

fn zoom_control(ui: &mut Ui, t: CanvasTransform, out: &mut ViewOut) {
    let cell = 30.0;
    let label_w = 46.0;
    let w = 3.0 * cell + label_w + 8.0;
    let r = Rect::from_xywh(t.rect.max.x - 16.0 - w, t.rect.max.y - 16.0 - 30.0, w, 30.0);
    glass_bar(ui, r, "zoom_bar");
    let mut x = r.min.x + 4.0;
    let button = |ui: &mut Ui, x: &mut f32, w: f32, key: &str| {
        let br = Rect::from_xywh(*x, r.min.y + 3.0, w, r.height() - 6.0);
        *x += w;
        let id = ui.make_id(("zoom", key));
        let resp = ui.interact(br, id, Sense::CLICK);
        let hover = ui.animate_bool(id.with("hover"), resp.hovered);
        if hover > 0.0 {
            ui.painter().rect(br, 5.0, RAISED.lerp(TEXT, 0.06).with_alpha(hover));
        }
        (br, resp.clicked, MUTED.lerp(TEXT, 0.5 + 0.5 * hover))
    };
    let (br, clicked, color) = button(ui, &mut x, cell, "fit");
    icon(ui.painter(), Icon::Map, br.center(), 13.0, color);
    if clicked {
        out.zoom = Some(ZoomOp::Fit);
    }
    let (br, clicked, color) = button(ui, &mut x, cell, "out");
    ui.painter().line(br.center() - vec2(5.0, 0.0), br.center() + vec2(5.0, 0.0), 1.4, color);
    if clicked {
        out.zoom = Some(ZoomOp::Out);
    }
    let (br, clicked, _) = button(ui, &mut x, label_w, "reset");
    let label = format!("{}%", (t.zoom * 100.0).round());
    ui.paint_text(br, Align::Center, &label, FontId::UI, 13.5, TEXT);
    if clicked {
        out.zoom = Some(ZoomOp::Reset);
    }
    let (br, clicked, color) = button(ui, &mut x, cell, "in");
    ui.painter().line(br.center() - vec2(5.0, 0.0), br.center() + vec2(5.0, 0.0), 1.4, color);
    ui.painter().line(br.center() - vec2(0.0, 5.0), br.center() + vec2(0.0, 5.0), 1.4, color);
    if clicked {
        out.zoom = Some(ZoomOp::In);
    }
}

// ---------------------------------------------------------------------------
// Inspector pane

fn inspector_pane(ui: &mut Ui, s: &mut State) {
    let cur = s.current;
    let selected = s.graphs[cur].selected.and_then(|uid| s.graphs[cur].index_of(uid));
    ui.scroll_area("inspector", |ui| {
        ui.add_space(2.0);
        match selected {
            None => flow_settings(ui, s),
            Some(i) => {
                if node_inspector(ui, &mut s.graphs[cur], i) {
                    s.delete_selected = true;
                }
            }
        }
    });
}

/// Icon box, title and subtitle; returns true when the trash button was clicked.
fn panel_header(ui: &mut Ui, ic: Icon, tint: Color, title: &str, subtitle: &str, trash: bool) -> bool {
    let w = ui.available_width();
    let r = ui.allocate(vec2(w, 40.0));
    let ib = Rect::from_xywh(r.min.x, r.min.y + 2.0, 28.0, 28.0);
    let p = ui.painter();
    p.rect(ib, 6.0, RAISED.lerp(tint, 0.1));
    icon(p, ic, ib.center(), 14.0, tint);
    let tx = r.min.x + 40.0;
    let right = if trash { r.max.x - 30.0 } else { r.max.x };
    let title = ui.fonts().truncate(title, FontId::UI_SEMIBOLD, 16.0, right - tx);
    ui.paint_text(Rect::from_min_max(vec2(tx, r.min.y - 2.0), vec2(right, r.min.y + 20.0)), Align::Left, &title, FontId::UI_SEMIBOLD, 16.0, TEXT);
    ui.paint_text(Rect::from_min_max(vec2(tx, r.min.y + 19.0), vec2(r.max.x, r.min.y + 37.0)), Align::Left, subtitle, FontId::UI, 13.0, MUTED);
    if !trash {
        return false;
    }
    let br = Rect::from_xywh(r.max.x - 26.0, r.min.y + 3.0, 26.0, 26.0);
    let id = ui.make_id("trash");
    let resp = ui.interact(br, id, Sense::CLICK);
    let hover = ui.animate_bool(id.with("hover"), resp.hovered);
    if hover > 0.0 {
        ui.painter().rect(br, 5.0, RAISED.with_alpha(hover));
    }
    icon(ui.painter(), Icon::Trash, br.center(), 13.0, MUTED.lerp(ORANGE, hover));
    ui.tooltip(&resp, "Delete node (Del)");
    resp.clicked
}

fn section(ui: &mut Ui, text: &str) {
    ui.add_space(6.0);
    ui.text(text, FontId::UI, 13.0, LABEL);
}

/// Section label with a faint note on the right ("Purpose ...... parents read this").
fn section_note(ui: &mut Ui, text: &str, note: &str) {
    ui.add_space(6.0);
    let w = ui.available_width();
    let lh = ui.fonts().line_height(FontId::UI, 13.0);
    let r = ui.allocate(vec2(w, lh));
    ui.paint_text(r, Align::Left, text, FontId::UI, 13.0, LABEL);
    ui.paint_text(r, Align::Right, note, FontId::UI, 12.5, FAINT);
}

fn flow_settings(ui: &mut Ui, s: &mut State) {
    panel_header(ui, Icon::Flow, ORANGE, "Flow", "Settings for every run of this flow", false);
    section(ui, "Name");
    TextEdit::new(&mut s.flow_name).id(ui.make_id("flow_name")).show(ui);
    section(ui, "Limits");
    ui.property("Budget per run", |ui| NumberField::new(&mut s.budget).prefix("$").decimals(2).speed(0.05).range(0.0, 1000.0).width(86.0).show(ui));
    ui.property("Max agents at once", |ui| NumberField::new(&mut s.max_agents).speed(0.1).range(1.0, 64.0).width(86.0).show(ui));
    ui.property("Max nesting depth", |ui| NumberField::new(&mut s.max_depth).speed(0.05).range(1.0, 6.0).width(86.0).show(ui));
    section(ui, "Messaging");
    ui.segmented(&mut s.messaging, &["Wired", "Open"]);
    let hint = if s.messaging == 0 {
        "Wired: parents and children, plus can-talk wires."
    } else {
        "Open: any agent can message any other agent."
    };
    paragraph(ui, hint, 12.5, MUTED);
    section(ui, "Problems");
    ui.text("No problems.", FontId::UI, 13.0, MUTED);
}

/// Inspector of node `i`; returns true when it asks to delete the node.
fn node_inspector(ui: &mut Ui, g: &mut Graph, i: usize) -> bool {
    // Connections, read before borrowing the node mutably.
    let conn = [
        ("Gets work from", ORANGE, g.neighbours(i, WireKind::Work, false)),
        ("Hands work to", ORANGE, g.neighbours(i, WireKind::Work, true)),
        (
            "Can talk to",
            PURPLE,
            g.talks.iter().filter_map(|&(a, b)| if a == i { Some(b) } else if b == i { Some(a) } else { None }).map(|j| g.nodes[j].title.clone()).collect(),
        ),
        ("Results go to", BLUE, g.neighbours(i, WireKind::Results, true)),
    ];
    let n = &mut g.nodes[i];
    let title = n.title.clone();
    let delete = panel_header(ui, n.icon, n.tint, &title, n.kind.name(), true);
    let uid = n.uid;

    if n.kind.is_agent() {
        section(ui, "Role name");
        TextEdit::new(&mut n.title).id(ui.make_id(("title", uid))).show(ui);
        section(ui, "Model");
        let r = ui.combo(&mut n.model, &MODELS);
        let pr = Rect::from_min_max(r.rect.min, r.rect.max - vec2(30.0, 0.0));
        ui.paint_text(pr, Align::Right, PROVIDERS[n.model], FontId::UI, 13.0, MUTED);
        ui.segmented(&mut n.effort, &EFFORTS);
        section_note(ui, "Purpose", "parents read this");
        TextEdit::new(&mut n.purpose).id(ui.make_id(("purpose", uid))).show(ui);
        section_note(ui, "Instructions", "optional");
        TextEdit::new(&mut n.instructions).hint("Its own part of the system prompt").id(ui.make_id(("instr", uid))).show(ui);
        section(ui, "Tools");
        ui.horizontal_wrapped(|ui| {
            for (on, name) in n.tools.iter_mut().zip(TOOLS) {
                ui.chip(on, name);
            }
        });
        ui.property("Based on", |ui| ui.combo(&mut n.based_on, &BASED_ON));
        section(ui, "Limits");
        ui.property("Copies at once", |ui| NumberField::new(&mut n.copies).speed(0.1).range(1.0, 32.0).width(86.0).show(ui));
        ui.property("Own copy of the repo", |ui| ui.toggle(&mut n.own_copy));
    } else {
        section(ui, "Name");
        TextEdit::new(&mut n.title).id(ui.make_id(("title", uid))).show(ui);
        section(ui, "Description");
        TextEdit::new(&mut n.desc).hint("Shown on the node").id(ui.make_id(("desc", uid))).show(ui);
    }

    section(ui, "Connections");
    for (label, color, names) in conn {
        let w = ui.available_width();
        let r = ui.allocate(vec2(w, 20.0));
        ui.painter().rect(Rect::from_center_size(vec2(r.min.x + 3.0, r.center().y), vec2(6.0, 6.0)), 3.0, color);
        let lr = Rect::from_min_max(r.min + vec2(14.0, 0.0), r.max);
        ui.paint_text(lr, Align::Left, label, FontId::UI, 13.5, MUTED);
        let label_w = ui.text_width(label, FontId::UI, 13.5);
        let (text, c) = if names.is_empty() { ("—".to_string(), FAINT) } else { (names.join(", "), TEXT) };
        let text = ui.fonts().truncate(&text, FontId::UI, 13.5, (r.width() - label_w - 30.0).max(10.0));
        ui.paint_text(r, Align::Right, &text, FontId::UI, 13.5, c);
    }
    delete
}

// ---------------------------------------------------------------------------
// Floating windows

const RUN_LOG: [(&str, &str, Color, &str); 9] = [
    ("00:00.0", "On prompt", GREEN, "received your message"),
    ("00:00.1", "Parallel", PURPLE, "started 2 branches"),
    ("00:00.4", "Research lead", ORANGE, "split the question into 8 parts"),
    ("00:00.5", "Build lead", ORANGE, "planned 3 changes + tests"),
    ("00:02.9", "Researcher ×8", ORANGE, "returned 8 findings"),
    ("00:03.6", "Tests agent", ORANGE, "41 passed, 0 failed"),
    ("00:03.8", "Wait for all", PURPLE, "both branches done"),
    ("00:04.1", "Synthesizer", ORANGE, "merged findings and diff"),
    ("00:04.2", "Report to you", YELLOW, "summary + diff sent to chat"),
];

const TEMPLATES: [(&str, &str); 4] = [
    ("Research + build", "Two swarms in parallel, merged into one report"),
    ("Review a pull request", "Reviewers per area, a lead that writes the verdict"),
    ("Fix failing tests", "Run tests, triage, fix and re-run until green"),
    ("Docs sweep", "Readers find stale docs, writers update them"),
];

fn floating_windows(ui: &mut Ui, s: &mut State) {
    let screen = ui.screen_rect();
    let State { show_test_run, show_templates, template, flow_name, .. } = s;
    Window::new("Test run")
        .icon(Icon::Tests.id())
        .open(show_test_run)
        .default_rect(Rect::from_xywh(screen.center().x - 300.0, screen.min.y + 150.0, 470.0, 330.0))
        .min_size(vec2(320.0, 200.0))
        .show(ui, |ui| {
            let w = ui.available_width();
            let r = ui.allocate(vec2(w, 22.0));
            ui.painter().glow(Rect::from_center_size(vec2(r.min.x + 5.0, r.center().y), vec2(8.0, 8.0)), 4.0, GREEN.with_alpha(0.6), 8.0);
            ui.painter().rect(Rect::from_center_size(vec2(r.min.x + 5.0, r.center().y), vec2(8.0, 8.0)), 4.0, GREEN);
            let title = format!("Run 12 · {flow_name}");
            ui.paint_text(Rect::from_min_max(r.min + vec2(18.0, 0.0), r.max), Align::Left, &title, FontId::UI_SEMIBOLD, 13.5, TEXT);
            ui.paint_text(r, Align::Right, "4.2 s · $0.31", FontId::MONO, 12.0, MUTED);
            ui.separator();
            ui.scroll_area("run_log", |ui| {
                for (time, who, color, what) in RUN_LOG {
                    let w = ui.available_width();
                    let r = ui.allocate(vec2(w, 18.0));
                    ui.paint_text(r, Align::Left, time, FontId::MONO, 12.0, FAINT);
                    let who_r = Rect::from_min_max(r.min + vec2(64.0, 0.0), r.max);
                    ui.paint_text(who_r, Align::Left, who, FontId::UI, 13.0, color);
                    let what_r = Rect::from_min_max(r.min + vec2(176.0, 0.0), r.max);
                    let what = ui.fonts().truncate(what, FontId::UI, 13.0, what_r.width());
                    ui.paint_text(what_r, Align::Left, &what, FontId::UI, 13.0, PORT_TEXT);
                }
            });
        });

    Window::new("Templates")
        .icon(Icon::Grid.id())
        .open(show_templates)
        .default_rect(Rect::from_xywh(screen.center().x - 120.0, screen.min.y + 110.0, 380.0, 300.0))
        .min_size(vec2(260.0, 180.0))
        .show(ui, |ui| {
            for (i, (name, desc)) in TEMPLATES.iter().enumerate() {
                let w = ui.available_width();
                let r = ui.allocate(vec2(w, 44.0));
                let id = ui.make_id(("template", i));
                let resp = ui.interact(r, id, Sense::CLICK);
                if resp.clicked {
                    *template = i;
                }
                let hover = ui.animate_bool(id.with("hover"), resp.hovered);
                let sel = ui.animate_bool(id.with("sel"), *template == i);
                let fill = RAISED.with_alpha((0.7 * hover).max(sel));
                if fill.a > 0.0 {
                    ui.painter().rect_bordered(r, 6.0, fill, 1.0, ORANGE.with_alpha(0.6 * sel));
                }
                ui.paint_text(Rect::from_xywh(r.min.x + 10.0, r.min.y + 3.0, w - 20.0, 20.0), Align::Left, name, FontId::UI_SEMIBOLD, 13.5, TEXT);
                ui.paint_text(Rect::from_xywh(r.min.x + 10.0, r.min.y + 21.0, w - 20.0, 18.0), Align::Left, desc, FontId::UI, 12.5, MUTED);
            }
        });
}

fn main() -> Result<(), Box<dyn std::error::Error>> {
    run(AppConfig { title: "dove — Flock flow".into(), size: (1440.0, 860.0), clear_color: BG, ..AppConfig::default() }, Dove::new())
}
