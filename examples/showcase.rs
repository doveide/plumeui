//! A Cursor-style code editor window built with plume, in dove's Graphite colors: the
//! explorer, editor tabs, code with an agent's edit shown inline, the terminal, the agent
//! pane (the conversation, its tool calls and edit, the composer) and the status bar, under
//! the window's own title bar.
//!
//! What works: folders fold, files open in tabs, Keep and Undo (on the hunk, the review bar
//! or the agent pane) settle the agent's edit, the composer takes text (Enter sends it to the
//! conversation), the layout buttons at the top right hide and show the explorer, the
//! terminal and the agent pane, and the title bar moves, maximizes and closes the window.
//!
//! Fonts: Inter and JetBrains Mono (SIL OFL 1.1), bundled in `examples/assets/dove`.
//!
//! Run with `cargo run --release --example showcase`.
//! `-- --snapshot <file.png> [width height]` renders it headlessly at 2x instead (at
//! 1280×800 unless a size is given).

use std::hash::Hash;

use plumeui::app::{run, App, AppConfig};
use plumeui::headless;
use plumeui::input::{CursorIcon, ResizeEdge, WindowCommand};
use plumeui::text::FontId;
use plumeui::ui::{Align, CodeView, Glyph, LineMark, LineSink, Response, Sense, Style, StyledLine, TextArea, TextLines, Ui};
use plumeui::{vec2, Assets, Color, Corners, IconId, Rect, Vec2};

/// Initial window size, and the `--snapshot` size unless one is given.
const WINDOW_SIZE: (f32, f32) = (1280.0, 800.0);

// dove's Graphite palette (`Style::graphite`) and the editor's own tokens.
const BG: Color = Color::hex(0x151515);
const EDITOR: Color = Color::hex(0x191919);
const RAISED: Color = Color::hex(0x1f1f1f);
const HOVER: Color = Color::hex(0x262626);
const SELECTED: Color = Color::hex(0x2c2c2c);
const LINE: Color = Color::hex(0x262626);
const LINE_STRONG: Color = Color::hex(0x333333);
const TEXT: Color = Color::hex(0xf2f2f2);
const SECONDARY: Color = Color::hex(0xc8c8c8);
const MUTED: Color = Color::hex(0x9c9c9c);
const FAINT: Color = Color::hex(0x5e5e5e);
const SILVER: Color = Color::hex(0xc7ccd4);
const GREEN: Color = Color::hex(0x8fc29b);
const RED: Color = Color::hex(0xff6b6b);
const AMBER: Color = Color::hex(0xe0b45f);
/// Window close button under the pointer.
const CLOSE_HOVER: Color = Color::hex(0xc94545);

// Code colors.
const KEYWORD: Color = Color::hex(0xc8a2d8);
const FUNCTION: Color = Color::hex(0x9cc4e4);
const PLAIN: Color = Color::hex(0xd6d6d6);
const STRING: Color = Color::hex(0xa9c995);
const CONSTANT: Color = Color::hex(0xe2b98a);
const KIND: Color = Color::hex(0x8fcfc4);
const COMMENT: Color = Color::hex(0x6e6e6e);
const PUNCT: Color = Color::hex(0x9a9a9a);

const TITLE_H: f32 = 38.0;
const STATUS_H: f32 = 24.0;
const EXPLORER_W: f32 = 236.0;
const AGENT_W: f32 = 384.0;
const TERMINAL_H: f32 = 212.0;
/// Width of the minimap at the editor's right edge.
const MINIMAP_W: f32 = 64.0;
const TAB_H: f32 = 36.0;
const CRUMBS_H: f32 = 26.0;
const TREE_ROW: f32 = 22.0;
const CODE_ROW: f32 = 20.0;
/// Reading text in the agent pane.
const BODY: f32 = 13.0;
const BODY_LINE: f32 = 20.0;
/// Inner margin of the agent pane.
const PAD: f32 = 16.0;

#[derive(Clone, Copy)]
struct Icons {
    mark: IconId,
    back: IconId,
    forward: IconId,
    search: IconId,
    panel_left: IconId,
    panel_bottom: IconId,
    panel_right: IconId,
    settings: IconId,
    minimize: IconId,
    maximize: IconId,
    close: IconId,
    files: IconId,
    git: IconId,
    debug: IconId,
    extensions: IconId,
    ellipsis: IconId,
    split: IconId,
    plus: IconId,
    history: IconId,
    trash: IconId,
    read: IconId,
    terminal: IconId,
    errors: IconId,
    warnings: IconId,
    bell: IconId,
    sync: IconId,
    image: IconId,
    send: IconId,
}

// ---------------------------------------------------------------------------
// Files

#[derive(Clone, Copy, PartialEq)]
enum Lang {
    Ts,
    Tsx,
    Json,
    Md,
    Ignore,
}

impl Lang {
    /// The file icon: a short tag in the language's color.
    fn tag(self) -> (&'static str, Color) {
        match self {
            Lang::Ts => ("TS", Color::hex(0x6aa1d8)),
            Lang::Tsx => ("TSX", Color::hex(0x6cc2d4)),
            Lang::Json => ("{}", Color::hex(0xd8b45f)),
            Lang::Md => ("MD", Color::hex(0x8f9fd0)),
            Lang::Ignore => ("◆", Color::hex(0x8c8c8c)),
        }
    }
}

#[derive(Clone, Copy, PartialEq)]
enum Git {
    Clean,
    Modified,
    Untracked,
}

impl Git {
    fn letter(self) -> Option<(&'static str, Color)> {
        match self {
            Git::Clean => None,
            Git::Modified => Some(("M", AMBER)),
            Git::Untracked => Some(("U", GREEN)),
        }
    }
}

/// One row of the explorer: a folder (`lang` None) or a file, `depth` levels in.
struct Node {
    depth: u8,
    name: &'static str,
    lang: Option<Lang>,
    git: Git,
}

const fn folder(depth: u8, name: &'static str, git: Git) -> Node {
    Node { depth, name, lang: None, git }
}

const fn file(depth: u8, name: &'static str, lang: Lang, git: Git) -> Node {
    Node { depth, name, lang: Some(lang), git }
}

const TREE: &[Node] = &[
    folder(0, "src", Git::Modified),
    folder(1, "net", Git::Modified),
    file(2, "backoff.ts", Lang::Ts, Git::Modified),
    file(2, "socket.ts", Lang::Ts, Git::Clean),
    file(2, "stream.test.ts", Lang::Ts, Git::Untracked),
    file(2, "stream.ts", Lang::Ts, Git::Modified),
    folder(1, "store", Git::Clean),
    file(2, "index.ts", Lang::Ts, Git::Clean),
    file(2, "sessions.ts", Lang::Ts, Git::Clean),
    folder(1, "ui", Git::Clean),
    file(2, "session-list.tsx", Lang::Tsx, Git::Clean),
    file(2, "sidebar.tsx", Lang::Tsx, Git::Clean),
    file(1, "main.ts", Lang::Ts, Git::Clean),
    folder(0, "tests", Git::Clean),
    file(1, "setup.ts", Lang::Ts, Git::Clean),
    file(0, ".gitignore", Lang::Ignore, Git::Clean),
    file(0, "package.json", Lang::Json, Git::Clean),
    file(0, "README.md", Lang::Md, Git::Clean),
    file(0, "tsconfig.json", Lang::Json, Git::Clean),
];

/// The files open in tabs: name, language, the folders above it (breadcrumbs).
const TABS: [(&str, Lang, &[&str]); 3] =
    [("stream.ts", Lang::Ts, &["src", "net"]), ("backoff.ts", Lang::Ts, &["src", "net"]), ("sidebar.tsx", Lang::Tsx, &["src", "ui"])];

use LineMark::{Added, Deleted, None as Same};

/// The last line (0-based) of the edit's second hunk in `STREAM`: Undo and Keep go under it.
const HUNK_END: usize = 13;

/// `src/net/stream.ts` with the agent's edit: two hunks.
const STREAM: &[(&str, LineMark)] = &[
    ("import { backoff } from \"./backoff\"", Same),
    ("import type { EventStream } from \"./socket\"", Same),
    ("", Same),
    ("/** No event or heartbeat for this long: the connection is gone. */", Added),
    ("const QUIET_MS = 25_000", Added),
    ("", Added),
    ("export function watch(stream: EventStream, reconnect: () => void) {", Same),
    ("  stream.onerror = () => reconnect()", Deleted),
    ("  let timer = setTimeout(fire, QUIET_MS)", Added),
    ("  stream.onmessage = () => {", Added),
    ("    clearTimeout(timer)", Added),
    ("    timer = setTimeout(fire, QUIET_MS)", Added),
    ("  }", Added),
    ("  stream.onerror = fire", Added),
    ("", Same),
    ("  function fire() {", Same),
    ("    clearTimeout(timer)", Same),
    ("    stream.close()", Same),
    ("    backoff.next().then(reconnect)", Same),
    ("  }", Same),
    ("}", Same),
    ("", Same),
    ("export function open(url: string): EventStream {", Same),
    ("  const stream = new EventSource(url, { withCredentials: true })", Same),
    ("  watch(stream, () => open(url))", Same),
    ("  return stream", Same),
    ("}", Same),
];

const BACKOFF: &[(&str, LineMark)] = &[
    ("/** Exponential backoff with jitter; a steady minute resets it. */", Same),
    ("export const backoff = {", Same),
    ("  delay: 500,", Same),
    ("", Same),
    ("  next(): Promise<void> {", Same),
    ("    const wait = this.delay * (0.5 + Math.random())", Same),
    ("    this.delay = Math.min(this.delay * 2, 30_000)", Same),
    ("    return new Promise((done) => setTimeout(done, wait))", Same),
    ("  },", Same),
    ("", Same),
    ("  reset() {", Same),
    ("    this.delay = 500", Same),
    ("  },", Same),
    ("}", Same),
];

const SIDEBAR: &[(&str, LineMark)] = &[
    ("import { useSessions } from \"../store/sessions\"", Same),
    ("import { SessionRow } from \"./session-list\"", Same),
    ("", Same),
    ("export function Sidebar() {", Same),
    ("  const sessions = useSessions((s) => s.recent)", Same),
    ("  return (", Same),
    ("    <nav className=\"sidebar\">", Same),
    ("      {sessions.map((s) => (", Same),
    ("        <SessionRow key={s.id} session={s} />", Same),
    ("      ))}", Same),
    ("    </nav>", Same),
    ("  )", Same),
    ("}", Same),
];

/// What became of the agent's edit.
#[derive(Clone, Copy, PartialEq)]
enum Edit {
    Pending,
    Kept,
    Undone,
}

/// Highlighted lines with diff marks, as the code views show them.
struct Code {
    lines: Vec<(Vec<(&'static str, Color)>, LineMark)>,
}

impl Code {
    fn new(src: &[(&'static str, LineMark)]) -> Code {
        Code { lines: src.iter().map(|&(text, mark)| (highlight(text), mark)).collect() }
    }

    /// `src` once the edit is settled: kept (added lines stay) or undone (deleted ones come back).
    fn settled(src: &[(&'static str, LineMark)], keep: bool) -> Code {
        let gone = if keep { Deleted } else { Added };
        Code { lines: src.iter().filter(|l| l.1 != gone).map(|&(text, _)| (highlight(text), Same)).collect() }
    }
}

impl TextLines for Code {
    fn line_count(&self) -> usize {
        self.lines.len()
    }
    fn spans(&self, index: usize, out: &mut LineSink<'_, '_>) {
        for &(text, color) in &self.lines[index].0 {
            out.span(text, color);
        }
    }
    fn mark(&self, index: usize) -> LineMark {
        self.lines[index].1
    }
}

/// A small TypeScript highlighter: comments, strings, numbers, keywords, calls, types.
fn highlight(line: &'static str) -> Vec<(&'static str, Color)> {
    const KEYWORDS: &[&str] = &[
        "import", "from", "export", "function", "const", "let", "return", "new", "type", "this", "void", "if", "else", "await", "async",
    ];
    const CONSTANTS: &[&str] = &["true", "false", "null", "undefined"];
    let mut out = Vec::new();
    let trimmed = line.trim_start();
    let indent = line.len() - trimmed.len();
    if trimmed.starts_with("//") || trimmed.starts_with("/*") {
        out.push((&line[..indent], PLAIN));
        out.push((trimmed, COMMENT));
        return out;
    }
    let b = line.as_bytes();
    let mut i = 0;
    while i < b.len() {
        let start = i;
        let c = b[i];
        let color = if c == b'"' || c == b'\'' || c == b'`' {
            i += 1;
            while i < b.len() && b[i] != c {
                i += 1;
            }
            i = (i + 1).min(b.len());
            STRING
        } else if c.is_ascii_digit() {
            while i < b.len() && (b[i].is_ascii_alphanumeric() || b[i] == b'_' || b[i] == b'.') {
                i += 1;
            }
            CONSTANT
        } else if c.is_ascii_alphabetic() || c == b'_' || c == b'$' {
            while i < b.len() && (b[i].is_ascii_alphanumeric() || b[i] == b'_' || b[i] == b'$') {
                i += 1;
            }
            let word = &line[start..i];
            if KEYWORDS.contains(&word) {
                KEYWORD
            } else if CONSTANTS.contains(&word) || (word.len() > 1 && word.bytes().all(|b| b.is_ascii_uppercase() || b == b'_')) {
                CONSTANT
            } else if line[i..].starts_with('(') {
                FUNCTION
            } else if word.as_bytes()[0].is_ascii_uppercase() {
                KIND
            } else {
                PLAIN
            }
        } else if c == b' ' {
            while i < b.len() && b[i] == b' ' {
                i += 1;
            }
            PLAIN
        } else if line[i..].starts_with("=>") {
            i += 2;
            KEYWORD
        } else {
            i += line[i..].chars().next().map_or(1, char::len_utf8);
            PUNCT
        };
        out.push((&line[start..i], color));
    }
    out
}

// ---------------------------------------------------------------------------
// The terminal's output

const PROMPT: &str = "PS C:\\code\\lumen> ";
const T0: &[(&str, Color)] = &[(PROMPT, MUTED), ("pnpm test net", TEXT)];
const T2: &[(&str, Color)] = &[(" ✓ ", GREEN), ("src/net/stream.test.ts ", SECONDARY), ("(6 tests) 312ms", MUTED)];
const T3: &[(&str, Color)] = &[(" ✓ ", GREEN), ("src/net/backoff.test.ts ", SECONDARY), ("(4 tests) 18ms", MUTED)];
const T4: &[(&str, Color)] = &[(" ✓ ", GREEN), ("src/ui/sidebar.test.tsx ", SECONDARY), ("(9 tests) 96ms", MUTED)];
const T5: &[(&str, Color)] = &[(" Test Files  ", MUTED), ("3 passed", GREEN), (" (3)", MUTED)];
const T6: &[(&str, Color)] = &[("      Tests  ", MUTED), ("19 passed", GREEN), (" (19)", MUTED), ("   1.42s", FAINT)];
const T8: &[(&str, Color)] = &[(PROMPT, MUTED)];

fn terminal_lines() -> Vec<StyledLine<'static>> {
    let blank = StyledLine::plain("");
    vec![
        StyledLine::pieces(T0),
        blank,
        StyledLine::pieces(T2),
        StyledLine::pieces(T3),
        StyledLine::pieces(T4),
        blank,
        StyledLine::pieces(T5),
        StyledLine::pieces(T6),
        StyledLine::pieces(T8),
    ]
}

// ---------------------------------------------------------------------------
// The conversation

/// A piece of a paragraph: plain, semibold, or inline code.
#[derive(Clone, Copy)]
enum Run {
    Text(&'static str),
    Strong(&'static str),
    Code(&'static str),
}

const ASK: &str = "The event stream drops after the laptop sleeps, and the sidebar stops updating. Can you fix it?";
const FINDING: &[Run] = &[
    Run::Text("The server sends a heartbeat every "),
    Run::Strong("10 seconds"),
    Run::Text(", but "),
    Run::Code("stream.ts"),
    Run::Text(" only reconnects on an "),
    Run::Code("error"),
    Run::Text(" event. After sleep the socket is half-open, so it never comes."),
];
const PLAN: &[Run] = &[
    Run::Text("I'll treat silence as failure: no event for "),
    Run::Strong("25 s"),
    Run::Text(" closes the stream and reconnects with backoff."),
];

/// The agent's edit, as its card in the conversation shows it.
const CARD: &[(&str, LineMark)] = &[
    ("  stream.onerror = () => reconnect()", Deleted),
    ("  let timer = setTimeout(fire, QUIET_MS)", Added),
    ("  stream.onmessage = () => {", Added),
    ("    clearTimeout(timer)", Added),
    ("    timer = setTimeout(fire, QUIET_MS)", Added),
];

// ---------------------------------------------------------------------------
// The app

struct Showcase {
    icons: Option<Icons>,
    medium: FontId,
    /// Per explorer row: the folder is open.
    open: Vec<bool>,
    /// The tab in front (into `TABS`).
    tab: usize,
    edit: Edit,
    /// `stream.ts` while the edit waits, kept and undone; then the other tabs.
    stream: [Code; 3],
    others: [Code; 2],
    card: Code,
    terminal: Vec<StyledLine<'static>>,
    prompt: String,
    sent: Vec<String>,
    explorer: bool,
    panel: bool,
    agent: bool,
}

impl Showcase {
    fn new() -> Showcase {
        Showcase {
            icons: None,
            medium: FontId::UI_SEMIBOLD,
            // Everything open but `store` and `tests`.
            open: TREE.iter().map(|n| !matches!(n.name, "store" | "tests")).collect(),
            tab: 0,
            edit: Edit::Pending,
            stream: [Code::new(STREAM), Code::settled(STREAM, true), Code::settled(STREAM, false)],
            others: [Code::new(BACKOFF), Code::new(SIDEBAR)],
            card: Code::new(CARD),
            terminal: terminal_lines(),
            prompt: String::new(),
            sent: Vec::new(),
            explorer: true,
            panel: true,
            agent: true,
        }
    }

    fn code(&self) -> &Code {
        match self.tab {
            0 => match self.edit {
                Edit::Pending => &self.stream[0],
                Edit::Kept => &self.stream[1],
                Edit::Undone => &self.stream[2],
            },
            t => &self.others[t - 1],
        }
    }
}

impl App for Showcase {
    fn init(&mut self, assets: &mut Assets) {
        assets.fonts.set_font(FontId::UI, include_bytes!("assets/dove/Inter-Regular.ttf").to_vec());
        assets.fonts.set_font(FontId::UI_SEMIBOLD, include_bytes!("assets/dove/Inter-SemiBold.ttf").to_vec());
        assets.fonts.set_font(FontId::MONO, include_bytes!("assets/dove/JetBrainsMono-Regular.ttf").to_vec());
        self.medium = assets.fonts.add_font(include_bytes!("assets/dove/Inter-Medium.ttf").to_vec());
        let icon = |name: &str| assets.icons.get(name).unwrap_or_else(|| panic!("missing Lucide icon {name}"));
        self.icons = Some(Icons {
            mark: icon("sparkles"),
            back: icon("arrow-left"),
            forward: icon("arrow-right"),
            search: icon("search"),
            panel_left: icon("panel-left"),
            panel_bottom: icon("panel-bottom"),
            panel_right: icon("panel-right"),
            settings: icon("settings"),
            minimize: icon("minus"),
            maximize: icon("square"),
            close: icon("x"),
            files: icon("copy"),
            git: icon("git-branch"),
            debug: icon("bug"),
            extensions: icon("layout-grid"),
            ellipsis: icon("ellipsis"),
            split: icon("columns-2"),
            plus: icon("plus"),
            history: icon("history"),
            trash: icon("trash-2"),
            read: icon("file-text"),
            terminal: icon("terminal"),
            errors: icon("circle-x"),
            warnings: icon("triangle-alert"),
            bell: icon("bell"),
            sync: icon("refresh-cw"),
            image: icon("image"),
            send: icon("arrow-up"),
        });
    }

    fn ui(&mut self, ui: &mut Ui) {
        if ui.style().bg != BG {
            *ui.style_mut() = Style { bg: BG, panel: EDITOR, ..Style::graphite() };
        }
        let Some(icons) = self.icons else { return };
        let screen = ui.screen_rect();
        ui.painter().rect(screen, 0.0, BG);

        let (title, rest) = screen.split_top(TITLE_H);
        let body = Rect::from_min_max(rest.min, vec2(rest.max.x, rest.max.y - STATUS_H));
        let status = Rect::from_min_max(vec2(rest.min.x, body.max.y), rest.max);

        // Columns: explorer | editor (over the terminal) | agent.
        let explorer_w = if self.explorer { EXPLORER_W } else { 0.0 };
        let agent_w = if self.agent { AGENT_W } else { 0.0 };
        let explorer = Rect::from_min_size(body.min, vec2(explorer_w, body.height()));
        let agent = Rect::from_min_max(vec2(body.max.x - agent_w, body.min.y), body.max);
        let center = Rect::from_min_max(vec2(explorer.max.x, body.min.y), vec2(agent.min.x, body.max.y));
        let terminal_h = if self.panel { TERMINAL_H } else { 0.0 };
        let editor = Rect::from_min_max(center.min, vec2(center.max.x, center.max.y - terminal_h));
        let terminal = Rect::from_min_max(vec2(center.min.x, editor.max.y), center.max);

        title_bar(ui, self, &icons, title);
        if self.explorer {
            explorer_pane(ui, self, &icons, explorer);
        }
        editor_pane(ui, self, &icons, editor);
        if self.panel {
            terminal_pane(ui, self, &icons, terminal);
        }
        if self.agent {
            agent_pane(ui, self, &icons, agent);
        }
        status_bar(ui, self, &icons, status);
        resize_edges(ui, screen);
    }
}

// ---------------------------------------------------------------------------
// Title bar

fn title_bar(ui: &mut Ui, s: &mut Showcase, i: &Icons, r: Rect) {
    // The bar moves the window (registered first: everything on it takes input above it).
    let drag = ui.interact(r, ui.make_id("title_drag"), Sense::CLICK_AND_DRAG);
    if drag.drag_started {
        ui.window_command(WindowCommand::StartDrag);
    }
    if drag.double_clicked {
        ui.window_command(WindowCommand::ToggleMaximize);
    }
    ui.painter().rect(Rect::from_xywh(r.min.x, r.max.y - 1.0, r.width(), 1.0), 0.0, LINE);
    let mid = r.center().y;
    ui.paint_icon(vec2(r.min.x + 22.0, mid), 15.0, i.mark, SILVER);

    // The menus.
    let mut x = r.min.x + 40.0;
    for menu in ["File", "Edit", "Selection", "View", "Go", "Run", "Terminal", "Help"] {
        let w = ui.text_width(menu, FontId::UI, 12.5) + 16.0;
        let cell = Rect::from_xywh(x, mid - 12.0, w, 24.0);
        let hover = hover_fill(ui, cell, ("menu", menu), 5.0);
        ui.paint_text(cell, Align::Center, menu, FontId::UI, 12.5, MUTED.lerp(TEXT, hover));
        x += w;
    }

    // Back, forward and the command center, between the menus and what's on the right (window
    // buttons, settings, layout toggles); left out when there's no room for them.
    let left = x + 8.0 + 2.0 * 26.0 + 8.0;
    let right_edge = r.max.x - 3.0 * 46.0 - 10.0 - 36.0 - 3.0 * 28.0 - 8.0;
    let width = 320.0f32.min(right_edge - left);
    if width >= 160.0 {
        let cx = r.center().x.clamp(left + width * 0.5, right_edge - width * 0.5);
        let search = Rect::from_center_size(vec2(cx, mid), vec2(width, 26.0));
        for (k, icon) in [i.back, i.forward].into_iter().enumerate() {
            let c = vec2(search.min.x - 46.0 + k as f32 * 26.0, mid);
            icon_button(ui, Rect::from_center_size(c, vec2(24.0, 24.0)), icon, 14.0, ("nav", k), MUTED);
        }
        let resp = ui.interact(search, ui.make_id("command_center"), Sense::CLICK);
        let hover = ui.animate_bool("command_center_hover", resp.hovered);
        ui.painter().rect_bordered(search, 7.0, RAISED.lerp(HOVER, hover), 1.0, LINE_STRONG);
        let label = "lumen";
        let w = ui.text_width(label, FontId::UI, 12.5);
        let icon_x = search.center().x - (w + 22.0) * 0.5 + 6.0;
        ui.paint_icon(vec2(icon_x, mid), 13.0, i.search, MUTED);
        ui.paint_text(Rect::from_xywh(icon_x + 14.0, search.min.y, w + 4.0, search.height()), Align::Left, label, FontId::UI, 12.5, SECONDARY);
    }

    // Window buttons, then the layout toggles and settings.
    let mut right = r.max.x;
    for (command, icon, size) in [(WindowCommand::Close, i.close, 16.0), (WindowCommand::ToggleMaximize, i.maximize, 12.0), (WindowCommand::Minimize, i.minimize, 16.0)] {
        let cell = Rect::from_min_max(vec2(right - 46.0, r.min.y), vec2(right, r.max.y - 1.0));
        let id = ui.make_id(("window", icon));
        let resp = ui.interact(cell, id, Sense::CLICK);
        let hover = ui.animate_bool(id, resp.hovered);
        let close = command == WindowCommand::Close;
        if hover > 0.0 {
            ui.painter().rect(cell, 0.0, if close { CLOSE_HOVER } else { HOVER }.with_alpha(hover));
        }
        ui.paint_icon(cell.center(), size, icon, MUTED.lerp(TEXT, hover));
        if resp.clicked {
            ui.window_command(command);
        }
        right -= 46.0;
    }
    right -= 10.0;
    let c = vec2(right - 14.0, mid);
    icon_button(ui, Rect::from_center_size(c, vec2(26.0, 26.0)), i.settings, 15.0, "settings", MUTED);
    right -= 36.0;
    let toggles = [(i.panel_right, &mut s.agent), (i.panel_bottom, &mut s.panel), (i.panel_left, &mut s.explorer)];
    for (k, (icon, on)) in toggles.into_iter().enumerate() {
        let cell = Rect::from_center_size(vec2(right - 14.0 - k as f32 * 28.0, mid), vec2(26.0, 26.0));
        let color = if *on { SECONDARY } else { FAINT };
        if icon_button(ui, cell, icon, 15.0, ("layout", k), color).clicked {
            *on = !*on;
        }
    }
}

// ---------------------------------------------------------------------------
// Explorer

fn explorer_pane(ui: &mut Ui, s: &mut Showcase, i: &Icons, r: Rect) {
    ui.painter().rect(Rect::from_xywh(r.max.x - 1.0, r.min.y, 1.0, r.height()), 0.0, LINE);
    let r = Rect::from_min_max(r.min, vec2(r.max.x - 1.0, r.max.y));

    // The views, as tabs across the top: files, search, source control, debug, extensions.
    let views = [i.files, i.search, i.git, i.debug, i.extensions];
    for (k, icon) in views.into_iter().enumerate() {
        let cell = Rect::from_xywh(r.min.x + 8.0 + k as f32 * 34.0, r.min.y + 6.0, 30.0, 28.0);
        let active = k == 0;
        if active {
            ui.painter().rect(cell, 6.0, HOVER);
        }
        icon_button(ui, cell, icon, 15.0, ("view", k), if active { TEXT } else { MUTED });
        if k == 2 {
            // Source control's count of changed files.
            let badge = Rect::from_center_size(cell.center() + vec2(8.0, 6.0), vec2(13.0, 13.0));
            ui.painter().rect(badge, 6.5, SILVER);
            ui.paint_text(badge, Align::Center, "3", FontId::UI_SEMIBOLD, 8.5, BG);
        }
    }
    let mut y = r.min.y + 40.0;
    ui.painter().rect(Rect::from_xywh(r.min.x, y, r.width(), 1.0), 0.0, LINE);

    let head = Rect::from_xywh(r.min.x, y + 4.0, r.width(), 26.0);
    ui.paint_text(head.translate(vec2(14.0, 0.0)), Align::Left, "EXPLORER", s.medium, 11.0, MUTED);
    icon_button(ui, Rect::from_center_size(vec2(head.max.x - 18.0, head.center().y), vec2(22.0, 22.0)), i.ellipsis, 14.0, "explorer_more", MUTED);
    y = head.max.y;

    let section = Rect::from_xywh(r.min.x, y, r.width(), 24.0);
    ui.paint_glyph(Glyph::ChevronDown, vec2(section.min.x + 14.0, section.center().y), 11.0, SECONDARY);
    ui.paint_text(section.translate(vec2(24.0, 0.0)), Align::Left, "LUMEN", FontId::UI_SEMIBOLD, 11.0, SECONDARY);
    y = section.max.y;

    // The tree, folded folders hiding what's in them.
    let bottom = r.max.y - 2.0 * 26.0;
    let active_file = TABS[s.tab].0;
    let mut hidden_below: Option<u8> = None;
    for (n, node) in TREE.iter().enumerate() {
        if let Some(depth) = hidden_below {
            if node.depth > depth {
                continue;
            }
            hidden_below = None;
        }
        if y + TREE_ROW > bottom {
            break;
        }
        let row = Rect::from_xywh(r.min.x, y, r.width(), TREE_ROW);
        y += TREE_ROW;
        let id = ui.make_id(("tree", n));
        let resp = ui.interact(row, id, Sense::CLICK);
        let selected = node.lang.is_some() && node.name == active_file;
        let hover = ui.animate_bool(id, resp.hovered);
        let fill = if selected { SELECTED } else { HOVER.with_alpha(hover) };
        ui.painter().rect(row, 0.0, fill);
        if selected {
            ui.painter().rect(Rect::from_xywh(row.min.x, row.min.y, 2.0, row.height()), 0.0, SILVER);
        }
        // Indent guides.
        for d in 0..node.depth {
            let gx = row.min.x + 18.0 + d as f32 * 14.0;
            ui.painter().rect(Rect::from_xywh(gx, row.min.y, 1.0, row.height()), 0.0, LINE);
        }
        let x = row.min.x + 12.0 + node.depth as f32 * 14.0;
        let mid = row.center().y;
        let name_color = match node.git {
            Git::Modified => AMBER,
            Git::Untracked => GREEN,
            Git::Clean => SECONDARY,
        };
        match node.lang {
            None => {
                let glyph = if s.open[n] { Glyph::ChevronDown } else { Glyph::ChevronRight };
                ui.paint_glyph(glyph, vec2(x + 6.0, mid), 11.0, MUTED);
                if resp.clicked {
                    s.open[n] = !s.open[n];
                }
                if !s.open[n] {
                    hidden_below = Some(node.depth);
                }
            }
            Some(lang) => {
                let (tag, color) = lang.tag();
                ui.paint_text(Rect::from_xywh(x, row.min.y, 22.0, row.height()), Align::Center, tag, FontId::MONO, 8.5, color);
                if resp.clicked {
                    if let Some(t) = TABS.iter().position(|t| t.0 == node.name) {
                        s.tab = t;
                    }
                }
            }
        }
        let name_x = x + 24.0;
        let right = row.max.x - 26.0;
        ui.paint_text_truncated(Rect::from_min_max(vec2(name_x, row.min.y), vec2(right, row.max.y)), Align::Left, node.name, FontId::UI, 13.0, name_color);
        match (node.lang, node.git.letter()) {
            (Some(_), Some((letter, color))) => {
                ui.paint_text(Rect::from_xywh(right, row.min.y, 16.0, row.height()), Align::Center, letter, FontId::UI_SEMIBOLD, 11.0, color);
            }
            // A folder holding changes: a dot in the change's color.
            (None, Some((_, color))) => {
                ui.painter().rect(Rect::from_center_size(vec2(right + 8.0, mid), vec2(5.0, 5.0)), 2.5, color.with_alpha(0.8));
            }
            _ => {}
        }
    }

    // Folded sections at the bottom.
    for (k, name) in ["OUTLINE", "TIMELINE"].into_iter().enumerate() {
        let row = Rect::from_xywh(r.min.x, bottom + k as f32 * 26.0, r.width(), 26.0);
        ui.painter().rect(Rect::from_xywh(row.min.x, row.min.y, row.width(), 1.0), 0.0, LINE);
        hover_fill(ui, row, ("section", k), 0.0);
        ui.paint_glyph(Glyph::ChevronRight, vec2(row.min.x + 14.0, row.center().y), 11.0, MUTED);
        ui.paint_text(row.translate(vec2(24.0, 0.0)), Align::Left, name, FontId::UI_SEMIBOLD, 11.0, MUTED);
    }
}

// ---------------------------------------------------------------------------
// Editor

fn editor_pane(ui: &mut Ui, s: &mut Showcase, i: &Icons, r: Rect) {
    ui.painter().rect(r, 0.0, EDITOR);

    // Tabs.
    let strip = Rect::from_min_size(r.min, vec2(r.width(), TAB_H));
    ui.painter().rect(strip, 0.0, BG);
    ui.painter().rect(Rect::from_xywh(strip.min.x, strip.max.y - 1.0, strip.width(), 1.0), 0.0, LINE);
    let mut x = strip.min.x;
    for (k, &(name, lang, _)) in TABS.iter().enumerate() {
        let w = 12.0 + 22.0 + ui.text_width(name, FontId::UI, 12.5) + 8.0 + 16.0 + 10.0;
        let tab = Rect::from_xywh(x, strip.min.y, w, TAB_H);
        x += w;
        let active = k == s.tab;
        let id = ui.make_id(("tab", k));
        let resp = ui.interact(tab, id, Sense::CLICK);
        let hover = ui.animate_bool(id, resp.hovered);
        if resp.clicked {
            s.tab = k;
        }
        let fill = if active { EDITOR } else { BG.lerp(RAISED, hover) };
        ui.painter().rect(tab, 0.0, fill);
        if active {
            ui.painter().rect(Rect::from_xywh(tab.min.x, tab.min.y, tab.width(), 1.0), 0.0, SILVER.with_alpha(0.7));
        }
        ui.painter().rect(Rect::from_xywh(tab.max.x - 1.0, tab.min.y, 1.0, tab.height()), 0.0, LINE);
        let (tag, color) = lang.tag();
        ui.paint_text(Rect::from_xywh(tab.min.x + 10.0, tab.min.y, 22.0, TAB_H), Align::Center, tag, FontId::MONO, 8.5, color);
        let text = if active { TEXT } else { MUTED.lerp(SECONDARY, hover) };
        ui.paint_text(Rect::from_min_max(vec2(tab.min.x + 34.0, tab.min.y), tab.max), Align::Left, name, FontId::UI, 12.5, text);
        // The agent's unsaved edit shows as a dot where the close button goes.
        let end = vec2(tab.max.x - 18.0, tab.center().y);
        if k == 0 && s.edit == Edit::Pending && !(active && hover > 0.5) {
            ui.painter().rect(Rect::from_center_size(end, vec2(7.0, 7.0)), 3.5, SECONDARY);
        } else if active || hover > 0.0 {
            ui.paint_glyph(Glyph::Close, end, 11.0, MUTED.with_alpha(if active { 1.0 } else { hover }));
        }
    }
    icon_button(ui, Rect::from_center_size(vec2(strip.max.x - 20.0, strip.center().y), vec2(24.0, 24.0)), i.ellipsis, 14.0, "editor_more", MUTED);
    icon_button(ui, Rect::from_center_size(vec2(strip.max.x - 46.0, strip.center().y), vec2(24.0, 24.0)), i.split, 14.0, "editor_split", MUTED);

    // Breadcrumbs.
    let crumbs = Rect::from_min_size(vec2(r.min.x, strip.max.y), vec2(r.width(), CRUMBS_H));
    let (name, lang, folders) = TABS[s.tab];
    let mut x = crumbs.min.x + 16.0;
    let mid = crumbs.center().y;
    for folder in folders {
        let w = ui.text_width(folder, FontId::UI, 12.0);
        ui.paint_text(Rect::from_xywh(x, crumbs.min.y, w + 2.0, CRUMBS_H), Align::Left, folder, FontId::UI, 12.0, MUTED);
        x += w + 6.0;
        ui.paint_glyph(Glyph::ChevronRight, vec2(x + 4.0, mid), 10.0, FAINT);
        x += 14.0;
    }
    let (tag, color) = lang.tag();
    ui.paint_text(Rect::from_xywh(x - 4.0, crumbs.min.y, 22.0, CRUMBS_H), Align::Center, tag, FontId::MONO, 8.0, color);
    x += 20.0;
    let w = ui.text_width(name, FontId::UI, 12.0);
    ui.paint_text(Rect::from_xywh(x, crumbs.min.y, w + 2.0, CRUMBS_H), Align::Left, name, FontId::UI, 12.0, SECONDARY);
    if s.tab == 0 {
        x += w + 6.0;
        ui.paint_glyph(Glyph::ChevronRight, vec2(x + 4.0, mid), 10.0, FAINT);
        x += 14.0;
        ui.paint_text(Rect::from_xywh(x, crumbs.min.y, 120.0, CRUMBS_H), Align::Left, "watch", FontId::UI, 12.0, SECONDARY);
    }

    // The code.
    let code_rect = Rect::from_min_max(vec2(r.min.x, crumbs.max.y), vec2(r.max.x - MINIMAP_W, r.max.y));
    let code = s.code();
    let view = ui.child_clipped(code_rect, |ui| CodeView::new(code).id(ui.make_id(("code", s.tab))).font_size(12.5).row_height(CODE_ROW).show_rows(ui));
    minimap(ui, code, Rect::from_min_max(vec2(code_rect.max.x, code_rect.min.y), vec2(r.max.x, r.max.y)), code_rect.height());

    // The pending edit: Undo and Keep under its second hunk (they scroll with it, and give
    // way to the review bar), and the review bar.
    if s.tab == 0 && s.edit == Edit::Pending {
        let bar = review_bar_rect(code_rect);
        let hunk_end = view.line_rect(HUNK_END).max.y;
        let undo_w = 58.0 + ui.text_width("Ctrl+N", FontId::UI, 11.0);
        let keep_w = 52.0 + ui.text_width("Ctrl+Y", FontId::UI, 11.0);
        let keep = Rect::from_xywh(code_rect.max.x - 18.0 - keep_w, hunk_end + 2.0, keep_w, 22.0);
        let undo = Rect::from_xywh(keep.min.x - 6.0 - undo_w, keep.min.y, undo_w, 22.0);
        if keep.min.y >= view.clip.min.y && keep.max.y + 6.0 <= bar.min.y {
            if small_button(ui, undo, "Undo", "Ctrl+N", false, "hunk_undo") {
                s.edit = Edit::Undone;
            }
            if small_button(ui, keep, "Keep", "Ctrl+Y", true, "hunk_keep") {
                s.edit = Edit::Kept;
            }
        }
        review_bar(ui, s, bar);
    }
}

/// Where the review bar floats: centered over the bottom of the code.
fn review_bar_rect(code: Rect) -> Rect {
    Rect::from_center_size(vec2(code.center().x, code.max.y - 34.0), vec2(332.0, 34.0))
}

/// The minimap: each line a row of bars as long as its tokens, in their colors, changed lines
/// marked at the edge, and the part in view shaded (`view_h` tall in the editor).
fn minimap(ui: &mut Ui, code: &Code, r: Rect, view_h: f32) {
    const ROW: f32 = 3.0;
    const CHAR: f32 = 1.15;
    let top = r.min.y + 6.0;
    let shown = ((view_h - 6.0) / CODE_ROW).floor() * ROW;
    ui.painter().rect(Rect::from_xywh(r.min.x, top - 2.0, r.width(), shown + 4.0), 0.0, Color::WHITE.with_alpha(0.035));
    for (n, (pieces, mark)) in code.lines.iter().enumerate() {
        let y = top + n as f32 * ROW;
        if y + ROW > r.max.y {
            break;
        }
        match mark {
            Added => ui.painter().rect(Rect::from_xywh(r.min.x + 2.0, y, 2.0, ROW), 0.0, GREEN.with_alpha(0.8)),
            Deleted => ui.painter().rect(Rect::from_xywh(r.min.x + 2.0, y, 2.0, ROW), 0.0, RED.with_alpha(0.8)),
            _ => {}
        }
        let mut x = r.min.x + 8.0;
        for &(text, color) in pieces {
            let w = text.chars().count() as f32 * CHAR;
            if !text.trim().is_empty() && x < r.max.x - 4.0 {
                ui.painter().rect(Rect::from_xywh(x, y + 0.5, w.min(r.max.x - 4.0 - x), 2.0), 0.0, color.with_alpha(0.5));
            }
            x += w;
        }
    }
}

/// The floating bar over the bottom of the editor while an edit waits: which change, and
/// Undo or Keep for the whole file.
fn review_bar(ui: &mut Ui, s: &mut Showcase, bar: Rect) {
    let p = ui.painter();
    p.shadow(bar, 9.0, Color::BLACK.with_alpha(0.45), 22.0, 0.0, vec2(0.0, 8.0));
    p.backdrop_blur(bar, 9.0, 14.0, RAISED.with_alpha(0.82));
    p.rect_bordered(bar, 9.0, Color::TRANSPARENT, 1.0, LINE_STRONG);
    let mid = bar.center().y;
    for (k, glyph) in [Glyph::ChevronUp, Glyph::ChevronDown].into_iter().enumerate() {
        let cell = Rect::from_center_size(vec2(bar.min.x + 18.0 + k as f32 * 22.0, mid), vec2(20.0, 20.0));
        let hover = hover_fill(ui, cell, ("review_step", k), 5.0);
        ui.paint_glyph(glyph, cell.center(), 11.0, MUTED.lerp(TEXT, hover));
    }
    ui.paint_text(Rect::from_xywh(bar.min.x + 58.0, bar.min.y, 60.0, bar.height()), Align::Left, "2 of 2", FontId::UI, 12.0, SECONDARY);
    ui.painter().rect(Rect::from_xywh(bar.min.x + 112.0, mid - 9.0, 1.0, 18.0), 0.0, LINE_STRONG);
    let keep = Rect::from_xywh(bar.max.x - 6.0 - 84.0, mid - 12.0, 84.0, 24.0);
    let undo = Rect::from_xywh(keep.min.x - 6.0 - 96.0, keep.min.y, 96.0, 24.0);
    if small_button(ui, undo, "Undo file", "", false, "file_undo") {
        s.edit = Edit::Undone;
    }
    if small_button(ui, keep, "Keep file", "", true, "file_keep") {
        s.edit = Edit::Kept;
    }
}

// ---------------------------------------------------------------------------
// Terminal

fn terminal_pane(ui: &mut Ui, s: &mut Showcase, i: &Icons, r: Rect) {
    ui.painter().rect(r, 0.0, EDITOR);
    ui.painter().rect(Rect::from_xywh(r.min.x, r.min.y, r.width(), 1.0), 0.0, LINE);
    let tabs = Rect::from_xywh(r.min.x, r.min.y + 1.0, r.width(), 32.0);
    let mid = tabs.center().y;

    // On the right: the shell, new, kill, more. The tabs take what's left.
    let mut right = tabs.max.x - 18.0;
    for (k, icon) in [i.ellipsis, i.trash, i.plus].into_iter().enumerate() {
        icon_button(ui, Rect::from_center_size(vec2(right, mid), vec2(22.0, 22.0)), icon, 13.0, ("panel_icon", k), MUTED);
        right -= 26.0;
    }
    let shell = "pwsh";
    let w = ui.text_width(shell, FontId::UI, 11.5);
    ui.paint_icon(vec2(right - w - 4.0, mid), 13.0, i.terminal, MUTED);
    ui.paint_text(Rect::from_xywh(right - w + 6.0, tabs.min.y, w + 2.0, tabs.height()), Align::Left, shell, FontId::UI, 11.5, MUTED);
    let tabs_end = right - w - 11.0 - 16.0;

    let mut x = tabs.min.x + 16.0;
    for (k, name) in ["PROBLEMS", "OUTPUT", "DEBUG CONSOLE", "TERMINAL", "PORTS"].into_iter().enumerate() {
        let w = ui.text_width(name, s.medium, 11.0);
        if x + w > tabs_end {
            break;
        }
        let cell = Rect::from_xywh(x, tabs.min.y, w, tabs.height());
        let active = k == 3;
        let hover = hover_fill(ui, cell.expand(2.0), ("panel_tab", k), 0.0);
        ui.paint_text(cell, Align::Left, name, s.medium, 11.0, if active { TEXT } else { MUTED.lerp(SECONDARY, hover) });
        if active {
            ui.painter().rect(Rect::from_xywh(cell.min.x, cell.max.y - 2.0, w, 1.0), 0.0, SILVER);
        }
        x += w + 22.0;
    }

    let out = Rect::from_min_max(vec2(r.min.x + 2.0, tabs.max.y), r.max);
    ui.child_clipped(out, |ui| {
        CodeView::new(s.terminal.as_slice()).id(ui.make_id("terminal")).line_numbers(false).font_size(12.0).row_height(18.0).show(ui);
    });
}

// ---------------------------------------------------------------------------
// Agent pane

fn agent_pane(ui: &mut Ui, s: &mut Showcase, i: &Icons, r: Rect) {
    ui.painter().rect(Rect::from_xywh(r.min.x, r.min.y, 1.0, r.height()), 0.0, LINE);
    let r = Rect::from_min_max(vec2(r.min.x + 1.0, r.min.y), r.max);

    // Header: the chat's title, new chat, history, more.
    let head = Rect::from_min_size(r.min, vec2(r.width(), TAB_H));
    ui.painter().rect(Rect::from_xywh(head.min.x, head.max.y - 1.0, head.width(), 1.0), 0.0, LINE);
    let mid = head.center().y;
    let mut right = head.max.x - 18.0;
    for (k, icon) in [i.ellipsis, i.history, i.plus].into_iter().enumerate() {
        icon_button(ui, Rect::from_center_size(vec2(right, mid), vec2(24.0, 24.0)), icon, 14.0, ("agent_icon", k), MUTED);
        right -= 28.0;
    }
    let title = Rect::from_min_max(vec2(head.min.x + PAD, head.min.y), vec2(right - 16.0, head.max.y));
    ui.paint_text_truncated(title, Align::Left, "Fix flaky reconnect in the event stream", s.medium, 12.5, TEXT);

    // The composer at the bottom, the review strip on top of it, the conversation above.
    let composer = Rect::from_min_max(vec2(r.min.x + 12.0, r.max.y - 12.0 - 100.0), vec2(r.max.x - 12.0, r.max.y - 12.0));
    let pending = s.edit == Edit::Pending;
    let convo_bottom = if pending { composer.min.y - 34.0 } else { composer.min.y - 8.0 };
    let convo = Rect::from_min_max(vec2(r.min.x, head.max.y), vec2(r.max.x, convo_bottom));
    ui.child_clipped(convo, |ui| {
        ui.scroll_area("conversation", |ui| conversation(ui, s, i));
    });
    if pending {
        review_strip(ui, s, Rect::from_min_max(vec2(composer.min.x + 10.0, composer.min.y - 30.0), vec2(composer.max.x - 10.0, composer.min.y + 1.0)));
    }
    composer_box(ui, s, i, composer);
}

fn conversation(ui: &mut Ui, s: &mut Showcase, i: &Icons) {
    ui.add_space(14.0);
    user_message(ui, s, ASK);
    ui.add_space(14.0);
    meta_row(ui, s, "Thought for 4s");
    ui.add_space(8.0);
    paragraph(ui, FINDING);
    ui.add_space(10.0);
    tool_row(ui, s, i.read, "Read", "stream.ts", "L1–42", MUTED);
    tool_row(ui, s, i.search, "Grepped", "reconnect", "6 results", MUTED);
    ui.add_space(10.0);
    paragraph(ui, PLAN);
    ui.add_space(10.0);
    edit_card(ui, s);
    ui.add_space(10.0);
    tool_row(ui, s, i.terminal, "Ran", "pnpm test net", "19 passed", GREEN);
    for (k, text) in s.sent.iter().enumerate() {
        ui.add_space(14.0);
        ui.push_id(k, |ui| user_message_plain(ui, text));
    }
    ui.add_space(16.0);
}

/// The user's message: a framed box with the file it's about.
fn user_message(ui: &mut Ui, s: &Showcase, text: &str) {
    let w = ui.available_width();
    let text_w = w - 2.0 * PAD - 24.0;
    let text_h = ui.text_wrapped_height(text, FontId::UI, BODY, BODY_LINE, text_w);
    let r = ui.allocate(vec2(w, 12.0 + 22.0 + 6.0 + text_h + 12.0));
    let card = Rect::from_min_max(vec2(r.min.x + PAD, r.min.y), vec2(r.max.x - PAD, r.max.y));
    ui.painter().rect_bordered(card, 8.0, RAISED, 1.0, LINE_STRONG);
    // The attached file, as a chip.
    let (tag, color) = Lang::Ts.tag();
    let chip_w = 22.0 + ui.text_width("stream.ts", FontId::UI, 11.5) + 10.0;
    let chip = Rect::from_xywh(card.min.x + 12.0, card.min.y + 12.0, chip_w, 22.0);
    ui.painter().rect_bordered(chip, 5.0, HOVER, 1.0, LINE_STRONG);
    ui.paint_text(Rect::from_xywh(chip.min.x + 3.0, chip.min.y, 20.0, chip.height()), Align::Center, tag, FontId::MONO, 8.0, color);
    ui.paint_text(Rect::from_min_max(vec2(chip.min.x + 22.0, chip.min.y), chip.max), Align::Left, "stream.ts", s.medium, 11.5, SECONDARY);
    let body = Rect::from_xywh(card.min.x + 12.0, chip.max.y + 6.0, text_w, text_h);
    ui.child(body, |ui| ui.text_wrapped(text, FontId::UI, BODY, BODY_LINE, TEXT));
}

/// A message sent from the composer: the same box, without attachments.
fn user_message_plain(ui: &mut Ui, text: &str) {
    let w = ui.available_width();
    let text_w = w - 2.0 * PAD - 24.0;
    let text_h = ui.text_wrapped_height(text, FontId::UI, BODY, BODY_LINE, text_w);
    let r = ui.allocate(vec2(w, text_h + 20.0));
    let card = Rect::from_min_max(vec2(r.min.x + PAD, r.min.y), vec2(r.max.x - PAD, r.max.y));
    ui.painter().rect_bordered(card, 8.0, RAISED, 1.0, LINE_STRONG);
    ui.child(Rect::from_xywh(card.min.x + 12.0, card.min.y + 10.0, text_w, text_h), |ui| ui.text_wrapped(text, FontId::UI, BODY, BODY_LINE, TEXT));
}

/// "Thought for 4s ›": folded reasoning.
fn meta_row(ui: &mut Ui, s: &Showcase, text: &str) {
    let r = ui.allocate(vec2(ui.available_width(), 20.0));
    let x = r.min.x + PAD;
    let w = ui.text_width(text, s.medium, 12.5);
    let id = ui.make_id(("meta", text));
    let resp = ui.interact(Rect::from_xywh(x, r.min.y, w + 20.0, r.height()), id, Sense::CLICK);
    let hover = ui.animate_bool(id, resp.hovered);
    let color = MUTED.lerp(SECONDARY, hover);
    ui.paint_text(Rect::from_xywh(x, r.min.y, w + 2.0, r.height()), Align::Left, text, s.medium, 12.5, color);
    ui.paint_glyph(Glyph::ChevronRight, vec2(x + w + 10.0, r.center().y), 10.0, color);
}

/// One tool call: icon, verb, what it worked on, and how it went.
fn tool_row(ui: &mut Ui, s: &Showcase, icon: IconId, verb: &str, target: &str, note: &str, note_color: Color) {
    let r = ui.allocate(vec2(ui.available_width(), 26.0));
    let inner = Rect::from_min_max(vec2(r.min.x + PAD - 6.0, r.min.y + 1.0), vec2(r.max.x - PAD + 6.0, r.max.y - 1.0));
    let hover = hover_fill(ui, inner, ("tool", verb, target), 6.0);
    let mid = r.center().y;
    let mut x = r.min.x + PAD;
    ui.paint_icon(vec2(x + 6.0, mid), 13.0, icon, MUTED.lerp(SECONDARY, hover));
    x += 20.0;
    let w = ui.text_width(verb, FontId::UI, 12.5);
    ui.paint_text(Rect::from_xywh(x, r.min.y, w + 2.0, r.height()), Align::Left, verb, FontId::UI, 12.5, MUTED);
    x += w + 6.0;
    let w = ui.text_width(target, s.medium, 12.5);
    ui.paint_text(Rect::from_xywh(x, r.min.y, w + 2.0, r.height()), Align::Left, target, s.medium, 12.5, SECONDARY);
    let note_rect = Rect::from_min_max(vec2(x + w + 8.0, r.min.y), vec2(r.max.x - PAD, r.max.y));
    ui.paint_text(note_rect, Align::Right, note, FontId::UI, 12.0, note_color);
}

/// The edit in the conversation: the file, its line counts, and the changed lines.
fn edit_card(ui: &mut Ui, s: &Showcase) {
    let rows = s.card.line_count() as f32;
    // The rows and the view's padding, inside the card's border.
    let body_h = rows * 18.0 + 12.0 + 1.0;
    let r = ui.allocate(vec2(ui.available_width(), 34.0 + body_h));
    let card = Rect::from_min_max(vec2(r.min.x + PAD, r.min.y), vec2(r.max.x - PAD, r.max.y));
    ui.painter().rect_bordered(card, 8.0, EDITOR, 1.0, LINE_STRONG);
    let head = Rect::from_min_size(card.min, vec2(card.width(), 34.0));
    ui.painter().rect(Rect::from_xywh(head.min.x + 1.0, head.max.y - 1.0, head.width() - 2.0, 1.0), 0.0, LINE);
    let (tag, color) = Lang::Ts.tag();
    ui.paint_text(Rect::from_xywh(head.min.x + 8.0, head.min.y, 22.0, head.height()), Align::Center, tag, FontId::MONO, 8.5, color);
    let mut x = head.min.x + 34.0;
    let w = ui.text_width("stream.ts", s.medium, 12.5);
    ui.paint_text(Rect::from_xywh(x, head.min.y, w + 2.0, head.height()), Align::Left, "stream.ts", s.medium, 12.5, TEXT);
    x += w + 8.0;
    for (count, color) in [("+7", GREEN), ("−1", RED)] {
        let w = ui.text_width(count, FontId::MONO, 11.5);
        ui.paint_text(Rect::from_xywh(x, head.min.y, w + 2.0, head.height()), Align::Left, count, FontId::MONO, 11.5, color);
        x += w + 6.0;
    }
    let (state, state_color) = match s.edit {
        Edit::Pending => ("Review", MUTED),
        Edit::Kept => ("Kept", GREEN),
        Edit::Undone => ("Undone", MUTED),
    };
    ui.paint_text(Rect::from_min_max(head.min, vec2(head.max.x - 12.0, head.max.y)), Align::Right, state, FontId::UI, 12.0, state_color);
    let body = Rect::from_min_max(vec2(card.min.x + 1.0, head.max.y), vec2(card.max.x - 1.0, card.max.y - 1.0));
    ui.child_clipped(body, |ui| {
        CodeView::new(&s.card).id(ui.make_id("edit_card")).line_numbers(false).font_size(11.5).row_height(18.0).show(ui);
    });
}

/// Over the composer while the edit waits: what changed, Undo all and Keep all.
fn review_strip(ui: &mut Ui, s: &mut Showcase, r: Rect) {
    ui.painter().rect_bordered(r, Corners([8.0, 8.0, 0.0, 0.0]), RAISED, 1.0, LINE_STRONG);
    let mid = r.center().y - 0.5;
    let mut x = r.min.x + 12.0;
    let label = "1 file";
    let w = ui.text_width(label, s.medium, 12.0);
    ui.paint_text(Rect::from_xywh(x, mid - 10.0, w + 2.0, 20.0), Align::Left, label, s.medium, 12.0, SECONDARY);
    x += w + 8.0;
    for (count, color) in [("+7", GREEN), ("−1", RED)] {
        let w = ui.text_width(count, FontId::MONO, 11.5);
        ui.paint_text(Rect::from_xywh(x, mid - 10.0, w + 2.0, 20.0), Align::Left, count, FontId::MONO, 11.5, color);
        x += w + 6.0;
    }
    let keep = Rect::from_xywh(r.max.x - 6.0 - 70.0, mid - 11.0, 70.0, 22.0);
    let undo = Rect::from_xywh(keep.min.x - 4.0 - 70.0, keep.min.y, 70.0, 22.0);
    if small_button(ui, undo, "Undo all", "", false, "all_undo") {
        s.edit = Edit::Undone;
    }
    if small_button(ui, keep, "Keep all", "", true, "all_keep") {
        s.edit = Edit::Kept;
    }
}

fn composer_box(ui: &mut Ui, s: &mut Showcase, i: &Icons, r: Rect) {
    ui.painter().shadow(r, 10.0, Color::BLACK.with_alpha(0.35), 18.0, 0.0, vec2(0.0, 6.0));
    ui.painter().rect_bordered(r, 10.0, RAISED, 1.0, LINE_STRONG);
    let field = Rect::from_min_max(r.min + vec2(12.0, 10.0), vec2(r.max.x - 12.0, r.max.y - 42.0));
    let sent = ui.child_clipped(field, |ui| {
        TextArea::new(&mut s.prompt).hint("Plan, search, build anything").frameless().min_lines(2).max_lines(3).submit_on_enter(true).show(ui).submitted
    });
    if sent && !s.prompt.trim().is_empty() {
        s.sent.push(std::mem::take(&mut s.prompt).trim().to_string());
    }

    // Mode and model on the left, attach and send on the right.
    let row = Rect::from_min_max(vec2(r.min.x + 8.0, r.max.y - 38.0), vec2(r.max.x - 8.0, r.max.y - 8.0));
    let mid = row.center().y;
    let mut x = row.min.x;
    x += pill(ui, s, x, mid, Some("∞"), "Agent", true) + 4.0;
    pill(ui, s, x, mid, None, "opus-5.5", false);
    let send = Rect::from_center_size(vec2(row.max.x - 12.0, mid), vec2(24.0, 24.0));
    let ready = !s.prompt.trim().is_empty();
    let id = ui.make_id("send");
    let resp = ui.interact(send, id, Sense::CLICK);
    let hover = ui.animate_bool(id, resp.hovered);
    let fill = if ready { SILVER } else { HOVER.lerp(LINE_STRONG, hover) };
    ui.painter().rect(send, 12.0, fill);
    ui.paint_icon(send.center(), 13.0, i.send, if ready { BG } else { MUTED });
    if resp.clicked && ready {
        s.sent.push(std::mem::take(&mut s.prompt).trim().to_string());
    }
    icon_button(ui, Rect::from_center_size(vec2(send.min.x - 18.0, mid), vec2(24.0, 24.0)), i.image, 14.0, "attach", MUTED);
}

/// A picker in the composer: an optional lead glyph, the value and a chevron. Returns its width.
fn pill(ui: &mut Ui, s: &Showcase, x: f32, mid: f32, lead: Option<&str>, text: &str, filled: bool) -> f32 {
    let lead_w = lead.map_or(0.0, |l| ui.text_width(l, FontId::UI, 13.0) + 5.0);
    let text_w = ui.text_width(text, s.medium, 12.0);
    let w = 8.0 + lead_w + text_w + 6.0 + 10.0 + 8.0;
    let r = Rect::from_xywh(x, mid - 12.0, w, 24.0);
    let id = ui.make_id(("pill", text));
    let resp = ui.interact(r, id, Sense::CLICK);
    let hover = ui.animate_bool(id, resp.hovered);
    let base = if filled { HOVER } else { RAISED };
    ui.painter().rect(r, 12.0, base.lerp(SELECTED, hover));
    let mut tx = r.min.x + 8.0;
    if let Some(l) = lead {
        ui.paint_text(Rect::from_xywh(tx, r.min.y, lead_w, r.height()), Align::Left, l, FontId::UI, 13.0, SECONDARY);
        tx += lead_w;
    }
    ui.paint_text(Rect::from_xywh(tx, r.min.y, text_w + 2.0, r.height()), Align::Left, text, s.medium, 12.0, SECONDARY);
    ui.paint_glyph(Glyph::ChevronDown, vec2(tx + text_w + 11.0, mid), 9.0, MUTED);
    w
}

/// A paragraph of runs (plain, semibold, inline code) wrapped to the pane.
fn paragraph(ui: &mut Ui, runs: &[Run]) {
    let w = ui.available_width();
    let text_w = w - 2.0 * PAD;
    let h = flow(ui, runs, Vec2::ZERO, text_w, false);
    let r = ui.allocate(vec2(w, h));
    flow(ui, runs, vec2(r.min.x + PAD, r.min.y), text_w, true);
}

/// Lays `runs` out in lines `width` wide from `origin`, painting them when `paint`; returns
/// the height. Words wrap; inline code stays whole, on a chip.
fn flow(ui: &mut Ui, runs: &[Run], origin: Vec2, width: f32, paint: bool) -> f32 {
    let space = ui.text_width(" ", FontId::UI, BODY);
    let (mut x, mut y) = (0.0f32, 0.0f32);
    let mut spaced = false;
    for &run in runs {
        let (text, font, code) = match run {
            Run::Text(t) => (t, FontId::UI, false),
            Run::Strong(t) => (t, FontId::UI_SEMIBOLD, false),
            Run::Code(t) => (t, FontId::MONO, true),
        };
        let (mut whole, mut split) = (std::iter::once(text), text.split(' '));
        let words: &mut dyn Iterator<Item = &str> = if code { &mut whole } else { &mut split };
        for (k, word) in words.enumerate() {
            if k > 0 {
                spaced = true;
            }
            if word.is_empty() {
                continue;
            }
            let w = if code { ui.text_width(word, FontId::MONO, 12.0) + 10.0 } else { ui.text_width(word, font, BODY) };
            let mut lead = if spaced && x > 0.0 { space } else { 0.0 };
            if x > 0.0 && x + lead + w > width {
                x = 0.0;
                y += BODY_LINE;
                lead = 0.0;
            }
            if paint {
                let at = Rect::from_xywh(origin.x + x + lead, origin.y + y, w + 1.0, BODY_LINE);
                if code {
                    let chip = Rect::from_center_size(at.center() - vec2(0.5, 0.0), vec2(w, 18.0));
                    ui.painter().rect_bordered(chip, 4.0, HOVER, 1.0, LINE_STRONG);
                    ui.paint_text(chip, Align::Center, word, FontId::MONO, 12.0, TEXT);
                } else {
                    ui.paint_text(at, Align::Left, word, font, BODY, TEXT);
                }
            }
            x += lead + w;
            spaced = false;
        }
    }
    y + BODY_LINE
}

// ---------------------------------------------------------------------------
// Status bar

fn status_bar(ui: &mut Ui, s: &Showcase, i: &Icons, r: Rect) {
    ui.painter().rect(Rect::from_xywh(r.min.x, r.min.y, r.width(), 1.0), 0.0, LINE);
    let mid = r.center().y + 0.5;
    let mut x = r.min.x + 12.0;
    let item = |ui: &mut Ui, icon: Option<IconId>, text: &str, x: &mut f32| {
        let tw = ui.text_width(text, FontId::UI, 11.5);
        let w = tw + if icon.is_some() { 18.0 } else { 0.0 } + 12.0;
        let cell = Rect::from_xywh(*x, r.min.y + 1.0, w, r.height() - 1.0);
        let hover = hover_fill(ui, cell, ("status", text), 0.0);
        let color = MUTED.lerp(TEXT, hover);
        let mut tx = cell.min.x + 6.0;
        if let Some(icon) = icon {
            ui.paint_icon(vec2(tx + 6.0, mid), 12.0, icon, color);
            tx += 18.0;
        }
        ui.paint_text(Rect::from_xywh(tx, cell.min.y, tw + 2.0, cell.height()), Align::Left, text, FontId::UI, 11.5, color);
        *x += w;
    };
    let branch = if s.edit == Edit::Pending { "fix/stream-reconnect*" } else { "fix/stream-reconnect" };
    item(ui, Some(i.git), branch, &mut x);
    item(ui, Some(i.sync), "", &mut x);
    item(ui, Some(i.errors), "0", &mut x);
    item(ui, Some(i.warnings), "0", &mut x);

    // Right side, from the right edge.
    let right_items = ["TypeScript", "LF", "UTF-8", "Spaces: 2", "Ln 9, Col 41"];
    let mut x = r.max.x - 12.0 - 24.0;
    icon_button(ui, Rect::from_center_size(vec2(r.max.x - 22.0, mid), vec2(22.0, 20.0)), i.bell, 12.0, "bell", MUTED);
    for text in right_items {
        let w = ui.text_width(text, FontId::UI, 11.5) + 12.0;
        x -= w;
        let mut at = x;
        item(ui, None, text, &mut at);
    }
}

// ---------------------------------------------------------------------------
// Shared bits

/// Registers `r` for hover and fills it as the pointer comes; returns the hover amount.
fn hover_fill(ui: &mut Ui, r: Rect, id: impl Hash, radius: f32) -> f32 {
    let id = ui.make_id(id);
    let resp = ui.interact(r, id, Sense::CLICK);
    let hover = ui.animate_bool(id, resp.hovered);
    if hover > 0.0 {
        ui.painter().rect(r, radius, HOVER.with_alpha(hover));
    }
    hover
}

/// An icon that fills on hover.
fn icon_button(ui: &mut Ui, r: Rect, icon: IconId, size: f32, id: impl Hash, color: Color) -> Response {
    let id = ui.make_id(id);
    let resp = ui.interact(r, id, Sense::CLICK);
    let hover = ui.animate_bool(id, resp.hovered);
    if hover > 0.0 {
        ui.painter().rect(r, 6.0, HOVER.with_alpha(hover));
    }
    ui.paint_icon(r.center(), size, icon, color.lerp(TEXT, hover * 0.6));
    resp
}

/// A compact button with an optional shortcut: silver when it's the one to press.
fn small_button(ui: &mut Ui, r: Rect, label: &str, keys: &str, primary: bool, id: impl Hash) -> bool {
    let id = ui.make_id(id);
    let resp = ui.interact(r, id, Sense::CLICK);
    let hover = ui.animate_bool(id, resp.hovered);
    let (fill, text, hint) = if primary {
        (SILVER.lerp(Color::hex(0xdfe3e8), hover), BG, Color::hex(0x55595f))
    } else {
        (HOVER.lerp(SELECTED, hover), TEXT, MUTED)
    };
    ui.painter().rect(r, 6.0, fill);
    let lw = ui.text_width(label, FontId::UI_SEMIBOLD, 11.5);
    let kw = if keys.is_empty() { 0.0 } else { ui.text_width(keys, FontId::UI, 11.0) + 6.0 };
    let x = r.center().x - (lw + kw) * 0.5;
    ui.paint_text(Rect::from_xywh(x, r.min.y, lw + 1.0, r.height()), Align::Left, label, FontId::UI_SEMIBOLD, 11.5, text);
    if !keys.is_empty() {
        ui.paint_text(Rect::from_xywh(x + lw + 6.0, r.min.y, kw, r.height()), Align::Left, keys, FontId::UI, 11.0, hint);
    }
    resp.clicked
}

/// The frameless window's edges and corners resize it.
fn resize_edges(ui: &mut Ui, screen: Rect) {
    const EDGE: f32 = 5.0;
    const CORNER: f32 = 10.0;
    let (min, max) = (screen.min, screen.max);
    let (w, h) = (screen.width(), screen.height());
    let edges = [
        (Rect::from_xywh(min.x + CORNER, min.y, w - 2.0 * CORNER, EDGE), ResizeEdge::North, CursorIcon::ResizeVertical),
        (Rect::from_xywh(min.x + CORNER, max.y - EDGE, w - 2.0 * CORNER, EDGE), ResizeEdge::South, CursorIcon::ResizeVertical),
        (Rect::from_xywh(min.x, min.y + CORNER, EDGE, h - 2.0 * CORNER), ResizeEdge::West, CursorIcon::ResizeHorizontal),
        (Rect::from_xywh(max.x - EDGE, min.y + CORNER, EDGE, h - 2.0 * CORNER), ResizeEdge::East, CursorIcon::ResizeHorizontal),
        (Rect::from_xywh(min.x, min.y, CORNER, CORNER), ResizeEdge::NorthWest, CursorIcon::ResizeNwSe),
        (Rect::from_xywh(max.x - CORNER, max.y - CORNER, CORNER, CORNER), ResizeEdge::SouthEast, CursorIcon::ResizeNwSe),
        (Rect::from_xywh(max.x - CORNER, min.y, CORNER, CORNER), ResizeEdge::NorthEast, CursorIcon::ResizeNeSw),
        (Rect::from_xywh(min.x, max.y - CORNER, CORNER, CORNER), ResizeEdge::SouthWest, CursorIcon::ResizeNeSw),
    ];
    for (k, (rect, edge, cursor)) in edges.into_iter().enumerate() {
        let resp = ui.interact(rect, ui.make_id(("resize", k)), Sense::DRAG);
        if resp.hovered {
            ui.set_cursor(cursor);
        }
        if resp.drag_started {
            ui.window_command(WindowCommand::StartResize(edge));
        }
    }
}

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let mut args = std::env::args().skip(1);
    if let Some(flag) = args.next() {
        if flag != "--snapshot" {
            return Err(format!("unknown argument {flag}; expected --snapshot <file.png> [width height]").into());
        }
        let path = args.next().ok_or("--snapshot needs a file path")?;
        let size = match (args.next(), args.next()) {
            (Some(w), Some(h)) => (w.parse()?, h.parse()?),
            _ => WINDOW_SIZE,
        };
        headless::snapshot(&mut Showcase::new(), size, 2.0, BG, &path)?;
        println!("wrote {path}");
        return Ok(());
    }
    run(
        AppConfig { title: "lumen — plume".into(), size: WINDOW_SIZE, clear_color: BG, decorations: false, ..AppConfig::default() },
        Showcase::new(),
    )
}
