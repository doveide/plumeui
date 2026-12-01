//! dove's main window in the Graphite theme: the frameless window chrome and the
//! workspace's panes.
//!
//! - Top strip: the dove mark (click it for the app menu), the project tiles
//!   (click one to switch, right-click to recolour, rename (F2), reveal, copy
//!   the path of or remove it; the active one has a silver ring, a working one a
//!   silver dot), the breadcrumb of the open file, the branch chip,
//!   notifications and the window buttons. Drag the strip to move the window,
//!   double-click it to maximize, drag any edge or corner to resize.
//! - Flock (`flock.rs`): the conversation with the agents and the composer, with
//!   the model & effort picker and the context meter, card and details.
//! - Editor and checks (`panes.rs`): the agent's edit to keep or undo, the test
//!   run (rerun it) and the terminal.
//! - Dock: the floating bar at the bottom with the open blocks (click one to
//!   move the highlight; Flock reopens its pane), the agent prompt and its shortcut.
//!
//! Port of the FigCraft frames "Dove · Base window · Graphite" and "Dove · Agent chat
//! (Flock) v2". Fonts (Inter, JetBrains Mono; SIL OFL 1.1), the dove mark and the sample
//! screenshot are bundled in `examples/assets/dove`.
//!
//! Run with `cargo run --release --example dove_base_window`.
//! `-- --snapshot <file.png> [width height]` renders headlessly at 2x instead (at the
//! design's 1440×900 unless a size is given).

use std::hash::Hash;
use std::path::{Path, PathBuf};

use plumeui::app::{run, App, AppConfig};
use plumeui::headless;
use plumeui::input::{CursorIcon, Key, PointerButton, ResizeEdge, WindowCommand};
use plumeui::text::FontId;
use plumeui::anim::{Easing, Motion};
use plumeui::paint::Stops;
use plumeui::{vec2, Assets, Color, Corners, Fill, IconId, ImageId, Rect, Transform, Vec2};
use plumeui::ui::{Align, Id, Sense, Style, TextEdit, Ui};

mod flock;
mod panes;

use flock::Flock;
use panes::{pane_frame, pane_header, Workspace};

/// The Anthropic mark (Simple Icons, CC0), the provider logo in the model pill.
const ANTHROPIC_SVG: &str = r#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24"><path fill="currentColor" d="M13.827 3.52h3.603L24 20h-3.603l-6.57-16.48zm-7.258 0h3.767L16.906 20h-3.674l-1.343-3.461H5.017l-1.344 3.46H0L6.57 3.522zm4.132 9.959L8.453 7.687 6.205 13.48H10.7z"/></svg>"#;

/// The design's frame size, used for `--snapshot` so it compares 1:1 with FigCraft.
const DESIGN_SIZE: (f32, f32) = (1440.0, 900.0);
/// Initial window size: fits a 1536x960 (logical) laptop screen with room around it.
const WINDOW_SIZE: (f32, f32) = (1200.0, 760.0);

// Tokens of the Graphite palette that `Style` doesn't name.
//
// The design's translucent tokens (white at 5%, Menu at 85%...) are blended in sRGB, as in
// browsers and design tools; plume blends in linear light, where a little white over a dark
// gray comes out much brighter. So translucent fills over a known background are composited
// here in sRGB with `over` and painted opaque.
/// Window background (`Window`, opaque here).
const BG: Color = Color::hex(0x151515);
/// Menus and floating bars (`Menu`, #202020 at 85% over the window).
const DOCK_BG: Color = over(BG, Color::hex(0x202020), 0.85);
const MENU_BORDER: Color = Color::hex(0x3a3a3a);
/// Window close button on hover (`CloseHover`, #d94a4a at 92%).
const CLOSE_HOVER: Color = over(BG, Color::hex(0xd94a4a), 0.92);
/// Hover fill of chrome buttons (`TabHover` / `MenuHover`).
const HOVER: Color = Color::hex(0x2c2c2c);
const SECONDARY: Color = Color::hex(0xc8c8c8);
/// Destructive actions (`Danger`).
const DANGER: Color = Color::hex(0xff6b6b);

/// What `color` at `alpha` looks like over `backdrop` in the design (blended in sRGB), as a
/// translucent color for plume, which blends in linear light: the same result over that
/// backdrop, still see-through where the backdrop differs (the window's glass).
fn glass(color: Color, alpha: f32, backdrop: Color) -> Color {
    let lin = |s: f32| if s <= 0.04045 { s / 12.92 } else { ((s + 0.055) / 1.055).powf(2.4) };
    // One alpha for all channels, from the channel that changes the most.
    let (c, b) = [(color.r, backdrop.r), (color.g, backdrop.g), (color.b, backdrop.b)]
        .into_iter()
        .max_by(|x, y| (x.0 - x.1).abs().total_cmp(&(y.0 - y.1).abs()))
        .unwrap_or((color.r, backdrop.r));
    let (lc, lb) = (lin(c), lin(b));
    let a = if (lc - lb).abs() < 1e-5 { alpha } else { ((lin(b + (c - b) * alpha) - lb) / (lc - lb)).clamp(0.0, 1.0) };
    color.with_alpha(a)
}

/// `color` at `alpha` over the opaque `base`, blended in sRGB like the design.
const fn over(base: Color, color: Color, alpha: f32) -> Color {
    Color::rgba(
        base.r + (color.r - base.r) * alpha,
        base.g + (color.g - base.g) * alpha,
        base.b + (color.b - base.b) * alpha,
        1.0,
    )
}

const STRIP_HEIGHT: f32 = 40.0;
const TILE: f32 = 22.0;
/// The shimmer when a project becomes active: one even sweep of the band.
const SHIMMER: Motion = Motion::Tween { duration: 0.8, easing: Easing::InOutCubic, delay: 0.0 };
/// Half the width of the shimmer band, along the sweep.
const SHIMMER_WIDTH: f32 = 7.0;
const DOCK_SIZE: Vec2 = vec2(840.0, 56.0);
const DOCK_BOTTOM: f32 = 18.0;
const BLOCK_HEIGHT: f32 = 36.0;

/// The fonts beyond the three built-in slots.
#[derive(Clone, Copy, Default)]
struct Fonts {
    medium: FontId,
}

#[derive(Clone, Copy)]
struct Icons {
    chevron_right: IconId,
    plus: IconId,
    git_branch: IconId,
    bell: IconId,
    minus: IconId,
    square: IconId,
    x: IconId,
    bot: IconId,
    flask: IconId,
    workflow: IconId,
    sparkles: IconId,
    chevrons_up_down: IconId,
    folder_open: IconId,
    app_window: IconId,
    history: IconId,
    layers: IconId,
    plug: IconId,
    settings: IconId,
    keyboard: IconId,
    contrast: IconId,
    refresh: IconId,
    book_open: IconId,
    message: IconId,
    power: IconId,
    pencil: IconId,
    copy: IconId,
    smile: IconId,
    image: IconId,
    cube: IconId,
    pipette: IconId,
    ellipsis: IconId,
    external_link: IconId,
    arrow_up: IconId,
    mic: IconId,
    paperclip: IconId,
    user: IconId,
    list_checks: IconId,
    terminal: IconId,
    wrench: IconId,
    search: IconId,
    gauge: IconId,
    file_code: IconId,
    /// The provider's mark in the model pill.
    anthropic: IconId,
}

struct Project {
    /// Stable across renames and removals: keys the tile's animations and its menu.
    id: u32,
    name: String,
    initials: String,
    color: Color,
    working: bool,
    /// Where it lives (`~` is the home folder).
    path: &'static str,
    branch: Option<&'static str>,
}

impl Project {
    fn new(id: u32, name: &str, initials: &str, color: u32, path: &'static str) -> Project {
        Project {
            id,
            name: name.to_string(),
            initials: initials.to_string(),
            color: Color::hex(color),
            working: false,
            path,
            branch: None,
        }
    }

    /// The path, with the branch if there is one.
    fn location(&self) -> String {
        match self.branch {
            Some(branch) => format!("{} · {branch}", self.path),
            None => self.path.to_string(),
        }
    }
}

fn initial_projects() -> Vec<Project> {
    vec![
        Project::new(0, "spotzero", "SP", 0x4f6b5e, "~/code/spotzero"),
        Project::new(1, "bluelink", "B", 0x7a6640, "~/orca/Bluelink-3.0"),
        Project { branch: Some("feat/gutter-debounce"), ..Project::new(2, "dove", "D", 0x4e6a8a, "~/code/dove") },
        Project { working: true, ..Project::new(3, "new", "N", 0x4a7471, "~/Desktop/new") },
    ]
}

/// Tile initials for a project called `name`: the first letters of its first two words
/// ("plume engine" → "PE"), or of the name ("dove" → "D").
fn initials_of(name: &str) -> String {
    name.split(|c: char| !c.is_alphanumeric())
        .filter(|word| !word.is_empty())
        .take(2)
        .filter_map(|word| word.chars().next())
        .flat_map(char::to_uppercase)
        .collect()
}

/// A block in the dock: what it shows and how wide it is.
#[derive(Clone, Copy, PartialEq)]
enum Block {
    Flock,
    File,
    Tests,
    Git,
    Flows,
}

const BLOCKS: [Block; 5] = [Block::Flock, Block::File, Block::Tests, Block::Git, Block::Flows];

struct BaseWindow {
    icons: Option<Icons>,
    mark: Option<ImageId>,
    fonts: Fonts,
    projects: Vec<Project>,
    /// Index into `projects`.
    active_project: usize,
    /// How many times the active project changed: keys the switch animation.
    switches: u32,
    menu: OpenMenu,
    /// The project whose menu is open, or was last (it fades out after closing).
    project_menu_for: u32,
    /// The new name being typed, while renaming the project of the open menu.
    renaming: Option<String>,
    active_block: usize,
    flock: Flock,
    /// The Flock pane is shown (its close button hides it; the dock's Flock block brings it back).
    flock_open: bool,
    workspace: Workspace,
    /// The Graphite style has been installed in the UI context.
    styled: bool,
}

impl BaseWindow {
    fn new() -> BaseWindow {
        BaseWindow {
            icons: None,
            mark: None,
            fonts: Fonts::default(),
            styled: false,
            projects: initial_projects(),
            active_project: 2,
            switches: 0,
            menu: OpenMenu::None,
            project_menu_for: 0,
            renaming: None,
            active_block: 0,
            flock: Flock::new(),
            flock_open: true,
            workspace: Workspace::new(),
        }
    }
}

impl App for BaseWindow {
    fn init(&mut self, assets: &mut Assets) {
        assets.fonts.set_font(FontId::UI, include_bytes!("../assets/dove/Inter-Regular.ttf").to_vec());
        assets.fonts.set_font(FontId::UI_SEMIBOLD, include_bytes!("../assets/dove/Inter-SemiBold.ttf").to_vec());
        assets.fonts.set_font(FontId::MONO, include_bytes!("../assets/dove/JetBrainsMono-Regular.ttf").to_vec());
        self.fonts.medium = assets.fonts.add_font(include_bytes!("../assets/dove/Inter-Medium.ttf").to_vec());
        self.mark = assets.images.add_png(include_bytes!("../assets/dove/dove-mark-ink.png")).ok();
        self.flock.init(assets);
        let anthropic = assets.icons.add_svg("anthropic", ANTHROPIC_SVG).expect("valid Anthropic mark");
        let icon = |name: &str| assets.icons.get(name).unwrap_or_else(|| panic!("missing Lucide icon {name}"));
        self.icons = Some(Icons {
            chevron_right: icon("chevron-right"),
            plus: icon("plus"),
            git_branch: icon("git-branch"),
            bell: icon("bell"),
            minus: icon("minus"),
            square: icon("square"),
            x: icon("x"),
            bot: icon("bot"),
            flask: icon("flask-conical"),
            workflow: icon("workflow"),
            sparkles: icon("sparkles"),
            chevrons_up_down: icon("chevrons-up-down"),
            folder_open: icon("folder-open"),
            app_window: icon("app-window"),
            history: icon("history"),
            layers: icon("layers"),
            plug: icon("plug"),
            settings: icon("sliders-horizontal"),
            keyboard: icon("keyboard"),
            contrast: icon("contrast"),
            refresh: icon("refresh-cw"),
            book_open: icon("book-open"),
            message: icon("message-square"),
            power: icon("power"),
            pencil: icon("pencil"),
            copy: icon("copy"),
            smile: icon("smile"),
            image: icon("image"),
            cube: icon("box"),
            pipette: icon("pipette"),
            ellipsis: icon("ellipsis"),
            external_link: icon("external-link"),
            arrow_up: icon("arrow-up"),
            mic: icon("mic"),
            paperclip: icon("paperclip"),
            user: icon("user"),
            list_checks: icon("list-checks"),
            terminal: icon("terminal"),
            wrench: icon("wrench"),
            search: icon("search"),
            gauge: icon("gauge"),
            file_code: icon("file-code"),
            anthropic,
        });
    }

    fn ui(&mut self, ui: &mut Ui) {
        if !self.styled {
            *ui.style_mut() = Style::graphite();
            self.styled = true;
        }
        let Some(icons) = self.icons else { return };
        let screen = ui.screen_rect();
        let radius = window_frame(ui, screen);
        let strip = Rect::from_min_size(screen.min, vec2(screen.width(), STRIP_HEIGHT));
        // F2 renames the active project, in its menu.
        if self.renaming.is_none() && !ui.wants_keyboard() && ui.input().key_pressed(Key::F2) {
            let id = match self.menu {
                OpenMenu::Project(id) => id,
                _ => self.projects[self.active_project].id,
            };
            self.open_project_menu(id);
            self.start_rename(ui);
        }
        self.top_strip(ui, &icons, strip, radius);
        self.app_menu(ui, &icons, strip);
        self.project_menu(ui, &icons, strip);
        let dock = Rect::from_center_size(
            vec2(screen.center().x, screen.max.y - DOCK_BOTTOM - DOCK_SIZE.y * 0.5),
            DOCK_SIZE,
        );
        let work = Rect::from_min_max(vec2(screen.min.x + 10.0, strip.max.y), vec2(screen.max.x - 10.0, dock.min.y - 12.0));
        self.panes(ui, &icons, work);
        self.dock(ui, &icons, dock);
        resize_border(ui, screen);
    }
}

impl BaseWindow {
    /// The workspace: Flock on the left (unless closed), the editor over the checks on the
    /// right, as in the design's 860 / 552 split.
    fn panes(&mut self, ui: &mut Ui, icons: &Icons, work: Rect) {
        const GAP: f32 = 8.0;
        let right_x = if self.flock_open {
            let left = Rect::from_min_size(work.min, vec2(((work.width() - GAP) * 0.61).round(), work.height()));
            if self.flock.show(ui, icons, left) {
                self.flock_open = false;
            }
            left.max.x + GAP
        } else {
            work.min.x
        };
        let right = Rect::from_min_max(vec2(right_x, work.min.y), work.max);
        let editor_h = ((right.height() - GAP) * 0.56).round();
        let editor = Rect::from_min_size(right.min, vec2(right.width(), editor_h));
        let checks = Rect::from_min_max(vec2(right.min.x, editor.max.y + GAP), right.max);
        self.workspace.editor(ui, icons, editor);
        self.workspace.checks(ui, icons, checks);
    }
}

/// Corner radius of the window in the design.
const WINDOW_RADIUS: f32 = 14.0;
/// Corner radius Windows 11 gives rounded windows.
const SYSTEM_RADIUS: f32 = 8.0;

/// Paints the window's background and edge as the platform allows (see `WindowState`) and
/// returns the radius of the window's corners.
///
/// - Windows 11: the system rounds the corners and draws the edge and shadow; from 22H2
///   it also blurs the desktop behind (acrylic), and the background is the design's glass,
///   `Window` #151515 at 85%.
/// - Elsewhere (Windows 10, no blur), a see-through window gets the design's 14px corners
///   painted here, opaque: translucent pixels would show the desktop sharp.
/// - Opaque or maximized windows are plain rectangles.
fn window_frame(ui: &mut Ui, screen: Rect) -> f32 {
    let w = ui.input().window;
    let radius = if w.maximized {
        0.0
    } else if w.system_rounded {
        SYSTEM_RADIUS
    } else if w.transparent {
        WINDOW_RADIUS
    } else {
        0.0
    };
    let fill = if w.blur_behind { BG.with_alpha(0.85) } else { BG };
    let painted = if w.system_rounded { 0.0 } else { radius };
    let p = ui.painter();
    p.rect(screen, painted, fill);
    if painted > 0.0 {
        p.rect_bordered(screen, painted, Color::TRANSPARENT, 1.0, Color::WHITE.with_alpha(0.11));
    }
    radius
}

/// Invisible resize handles along the edges of the frameless window (registered last, so
/// they win over the title strip and its buttons).
fn resize_border(ui: &mut Ui, screen: Rect) {
    const EDGE: f32 = 5.0;
    const CORNER: f32 = 12.0;
    let (min, max) = (screen.min, screen.max);
    let (w, h) = (screen.width(), screen.height());
    let zones = [
        (Rect::from_xywh(min.x + CORNER, min.y, w - 2.0 * CORNER, EDGE), ResizeEdge::North, CursorIcon::ResizeVertical),
        (Rect::from_xywh(min.x + CORNER, max.y - EDGE, w - 2.0 * CORNER, EDGE), ResizeEdge::South, CursorIcon::ResizeVertical),
        (Rect::from_xywh(min.x, min.y + CORNER, EDGE, h - 2.0 * CORNER), ResizeEdge::West, CursorIcon::ResizeHorizontal),
        (Rect::from_xywh(max.x - EDGE, min.y + CORNER, EDGE, h - 2.0 * CORNER), ResizeEdge::East, CursorIcon::ResizeHorizontal),
        (Rect::from_xywh(min.x, min.y, CORNER, CORNER), ResizeEdge::NorthWest, CursorIcon::ResizeNwSe),
        (Rect::from_xywh(max.x - CORNER, max.y - CORNER, CORNER, CORNER), ResizeEdge::SouthEast, CursorIcon::ResizeNwSe),
        (Rect::from_xywh(max.x - CORNER, min.y, CORNER, CORNER), ResizeEdge::NorthEast, CursorIcon::ResizeNeSw),
        (Rect::from_xywh(min.x, max.y - CORNER, CORNER, CORNER), ResizeEdge::SouthWest, CursorIcon::ResizeNeSw),
    ];
    for (i, (rect, edge, cursor)) in zones.into_iter().enumerate() {
        // A press is enough: the platform takes over the resize from there.
        let resp = ui.interact(rect, ui.make_id(("resize", i)), Sense::CLICK_AND_DRAG);
        if resp.hovered || resp.pressed {
            ui.set_cursor(cursor);
        }
        if resp.pressed {
            ui.window_command(WindowCommand::StartResize(edge));
        }
    }
}

// ---------------------------------------------------------------------------
// Top strip

impl BaseWindow {
    fn top_strip(&mut self, ui: &mut Ui, icons: &Icons, strip: Rect, radius: f32) {
        let st = ui.style().clone();
        let mid = strip.center().y;

        // The strip itself moves the window; everything drawn on it is above and takes its own input.
        let drag = ui.interact(strip, ui.make_id("strip"), Sense::CLICK_AND_DRAG);
        if drag.drag_started {
            ui.window_command(WindowCommand::StartDrag);
        }
        if drag.double_clicked {
            ui.window_command(WindowCommand::ToggleMaximize);
        }

        // The dove mark: a light tile that opens the app menu (lit while the menu is open).
        let slot = Rect::from_xywh(strip.min.x + 16.0, mid - 10.0, 20.0, 20.0);
        let resp = ui.interact(slot.expand(4.0), ui.make_id("mark"), Sense::CLICK);
        if resp.clicked {
            self.menu = if self.menu == OpenMenu::App { OpenMenu::None } else { OpenMenu::App };
        }
        let lit = ui.animate_bool("mark_hover", resp.hovered || self.menu == OpenMenu::App);
        if lit > 0.0 {
            ui.painter().rect(slot.expand(4.0), 8.0, over(BG, Color::WHITE, 0.10).with_alpha(lit));
        }
        ui.painter().rect(slot, 6.0, st.text);
        if let Some(mark) = self.mark {
            let m = Rect::from_center_size(slot.center(), vec2(14.0, 13.2));
            ui.painter().image(m, mark, 0.0, Color::WHITE);
        }

        // Project tiles (click to switch, right-click to customise), then the add tile and
        // a divider.
        let (mut switch_to, mut customise) = (None, None);
        for (i, project) in self.projects.iter().enumerate() {
            let tile = tile_rect(strip, i);
            let resp = ui.interact(tile, ui.make_id(("project", project.id)), Sense::CLICK);
            if resp.clicked && self.active_project != i {
                switch_to = Some(i);
            }
            if resp.secondary_clicked {
                customise = Some(project.id);
            }
            let is_active = self.active_project == i;
            let active = ui.animate_bool(("project_active", project.id), is_active);
            let hover = ui.animate_bool(("project_hover", project.id), resp.hovered);
            // A new colour from the tile's menu blends in.
            let color = ui.animate(("project_color", project.id), project.color, Motion::NORMAL);
            // Switching to a project: the tile pops in and a light band sweeps across it.
            // Keyed by the switch, so every switch replays it (none on startup).
            let switched = is_active && self.switches > 0;
            let (sweep, pop) = if switched {
                let key = (project.id, self.switches);
                let sweep = ui.animate_from(("project_shimmer", key), 0.0f32, 1.0, SHIMMER);
                let pop = ui.animate_from(("project_pop", key), 0.86f32, 1.0, Motion::BOUNCY);
                (sweep, pop)
            } else {
                (1.0, 1.0)
            };
            let p = ui.painter();
            p.push_transform(Transform::scale_around(tile.center(), pop));
            if sweep < 1.0 {
                // A soft silver glow that fades as the band passes.
                p.glow(tile, 6.0, st.accent.with_alpha(0.45 * (1.0 - sweep)), 10.0);
            }
            if active > 0.0 {
                // Silver ring just outside the tile.
                p.rect_bordered(tile.expand(1.5), 7.5, Color::TRANSPARENT, 1.5, st.accent.with_alpha(active));
            }
            p.rect(tile, 6.0, color.lerp(Color::WHITE, 0.08 * hover));
            let size = if project.initials.chars().count() > 1 { 9.5 } else { 10.5 };
            ui.paint_text(tile, Align::Center, &project.initials, FontId::UI_SEMIBOLD, size, over(color, st.text, 0.92));
            if sweep < 1.0 {
                ui.painter().rect(tile, 6.0, shimmer_band(tile, sweep));
            }
            ui.painter().pop_transform();
            if project.working {
                let dot = Rect::from_center_size(vec2(tile.max.x - 2.0, tile.min.y + 1.0), vec2(8.0, 8.0));
                let p = ui.painter();
                p.rect(dot.expand(2.0), 6.0, st.bg);
                p.rect(dot, 4.0, st.accent);
            }
        }
        if let Some(i) = switch_to {
            self.active_project = i;
            self.switches += 1;
        }
        if let Some(id) = customise {
            self.open_project_menu(id);
        }
        let mut x = tile_rect(strip, self.projects.len()).min.x;
        let add = Rect::from_xywh(x, mid - TILE * 0.5, TILE, TILE);
        let resp = ui.interact(add, ui.make_id("project_add"), Sense::CLICK);
        let hover = ui.animate_bool("project_add_hover", resp.hovered);
        ui.painter().rect_bordered(add, 6.0, HOVER.with_alpha(hover), 1.0, MENU_BORDER);
        ui.paint_icon(add.center(), 12.0, icons.plus, st.text_muted.lerp(st.text, hover));
        x = add.max.x + 6.0;
        ui.painter().rect(Rect::from_xywh(x, mid - 8.0, 1.0, 16.0), 0.0, over(BG, Color::WHITE, 0.10));
        x += 9.0;

        // Breadcrumb of the open file: folders muted, the file itself bright.
        let crumbs = ["dove", "crates", "dove-git", "src", "gutter.rs"];
        for (i, crumb) in crumbs.iter().enumerate() {
            let last = i + 1 == crumbs.len();
            let font = if last { self.fonts.medium } else { FontId::UI };
            let w = ui.text_width(crumb, font, 12.5);
            let r = Rect::from_xywh(x, mid - 10.0, w, 20.0);
            let resp = ui.interact(r, ui.make_id(("crumb", i)), Sense::CLICK);
            let hover = ui.animate_bool(("crumb_hover", i), resp.hovered);
            let color = if last { st.text } else { st.text_muted.lerp(st.text, hover) };
            ui.paint_text(r, Align::Left, crumb, font, 12.5, color);
            x = r.max.x;
            if !last {
                ui.paint_icon(vec2(x + 14.0, mid), 12.0, icons.chevron_right, st.text_faint);
                x += 28.0;
            }
        }

        // Right side, from the right edge: close, maximize, minimize, bell, branch.
        let mut right = strip.max.x;
        let buttons = [
            (WindowCommand::Close, icons.x, 16.0),
            (WindowCommand::ToggleMaximize, icons.square, 13.0),
            (WindowCommand::Minimize, icons.minus, 16.0),
        ];
        for (i, (command, icon, size)) in buttons.into_iter().enumerate() {
            let r = Rect::from_xywh(right - 46.0, strip.min.y, 46.0, STRIP_HEIGHT);
            let resp = ui.interact(r, ui.make_id(("window", i)), Sense::CLICK);
            let hover = ui.animate_bool(("window_hover", i), resp.hovered);
            let close = command == WindowCommand::Close;
            let fill = if close { CLOSE_HOVER } else { HOVER };
            if hover > 0.0 {
                // The close button meets the window's top-right corner.
                let corners = if close { Corners([0.0, radius, 0.0, 0.0]) } else { Corners::ZERO };
                ui.painter().rect(r, corners, fill.with_alpha(hover));
            }
            let color = if close { SECONDARY.lerp(Color::WHITE, hover) } else { SECONDARY.lerp(st.text, hover) };
            ui.paint_icon(r.center(), size, icon, color);
            if resp.clicked {
                ui.window_command(command);
            }
            right = r.min.x - 8.0;
        }

        let bell = Rect::from_xywh(right - 12.0 - 26.0, mid - 13.0, 26.0, 26.0);
        let resp = ui.interact(bell, ui.make_id("bell"), Sense::CLICK);
        let hover = ui.animate_bool("bell_hover", resp.hovered);
        ui.painter().rect(bell, 7.0, HOVER.with_alpha(hover));
        ui.paint_icon(bell.center(), 15.0, icons.bell, SECONDARY.lerp(st.text, hover));

        let branch = "feat/gutter-debounce";
        let tw = ui.text_width(branch, FontId::UI, 12.5);
        let chip_w = 10.0 + 13.0 + 6.0 + tw + 10.0;
        let chip = Rect::from_xywh(bell.min.x - 20.0 - chip_w, mid - 11.5, chip_w, 23.0);
        let resp = ui.interact(chip, ui.make_id("branch"), Sense::CLICK);
        let hover = ui.animate_bool("branch_hover", resp.hovered);
        ui.painter().rect(chip, 9.0, over(BG, Color::WHITE, 0.05 + 0.04 * hover));
        ui.paint_icon(vec2(chip.min.x + 10.0 + 6.5, mid), 13.0, icons.git_branch, SECONDARY);
        let text = Rect::from_min_max(vec2(chip.min.x + 29.0, chip.min.y), chip.max);
        ui.paint_text(text, Align::Left, branch, FontId::UI, 12.5, SECONDARY.lerp(st.text, hover));
    }
}

/// Where the strip's project tiles start, after the dove mark.
const TILES_X: f32 = 58.0;

/// The `index`th project tile of `strip` (one past the last is the add tile).
fn tile_rect(strip: Rect, index: usize) -> Rect {
    let x = strip.min.x + TILES_X + index as f32 * (TILE + 6.0);
    Rect::from_xywh(x, strip.center().y - TILE * 0.5, TILE, TILE)
}

// ---------------------------------------------------------------------------
// Menus

/// Which menu is open: one at a time.
#[derive(Clone, Copy, PartialEq)]
enum OpenMenu {
    None,
    /// The app menu, under the dove mark.
    App,
    /// A project tile's menu, by project id.
    Project(u32),
}

const MENU_RADIUS: f32 = 12.0;
/// From a menu's edge to its rows: the 1px border and 6px of padding.
const MENU_INSET: f32 = 7.0;
const MENU_ROW: f32 = 30.0;
const MENU_SEPARATOR: f32 = 9.0;
/// Menus rise in from slightly smaller, anchored at their top-left corner.
const MENU_MOTION: Motion = Motion::Tween { duration: 0.14, easing: Easing::OutCubic, delay: 0.0 };

/// Paints a menu's panel at `rect` (the design's `Menu` glass with its border and shadow),
/// `shown` of the way into its entrance, and keeps clicks on it from reaching what's below.
/// Call in the menu's overlay, then `end_menu_panel` after its contents.
fn begin_menu_panel(ui: &mut Ui, rect: Rect, shown: f32) {
    let p = ui.painter();
    p.push_opacity(shown);
    p.push_transform(Transform::scale_around(rect.min, 0.96 + 0.04 * shown));
    p.shadow(rect, MENU_RADIUS, Color::BLACK.with_alpha(0.5), 36.0, 0.0, vec2(0.0, 14.0));
    p.backdrop_blur(rect, MENU_RADIUS, 24.0, DOCK_BG);
    p.rect_bordered(rect, MENU_RADIUS, Color::TRANSPARENT, 1.0, MENU_BORDER);
    ui.interact(rect, ui.make_id("menu_panel"), Sense::CLICK);
}

fn end_menu_panel(ui: &mut Ui) {
    let p = ui.painter();
    p.pop_transform();
    p.pop_opacity();
}

/// A mouse button went down outside `menu` and `anchor` (what opened it, which handles
/// its own clicks).
fn pressed_outside(ui: &Ui, menu: Rect, anchor: Rect) -> bool {
    let input = ui.input();
    [PointerButton::Primary, PointerButton::Secondary]
        .into_iter()
        .filter_map(|button| input.button_pressed(button))
        .any(|p| !menu.contains(p) && !anchor.contains(p))
}

/// A separator line across a menu, in the `MENU_SEPARATOR` band starting at `y`.
fn menu_separator(ui: &mut Ui, x: f32, y: f32, width: f32) {
    let line = Rect::from_xywh(x + 6.0, y + 4.0, width - 12.0, 1.0);
    ui.painter().rect(line, 0.0, over(DOCK_BG, Color::WHITE, 0.08));
}

/// What a menu row shows at its right edge.
#[derive(Clone, Copy)]
enum Trailing {
    None,
    /// A keyboard shortcut, in the mono font.
    Shortcut(&'static str),
    /// A current value ("Graphite", "2 running").
    Value(&'static str),
    /// Opens a submenu.
    More,
    /// A value and a submenu.
    ValueMore(&'static str),
}

#[derive(Clone, Copy, PartialEq)]
enum Tone {
    Normal,
    /// Destructive: red.
    Danger,
    /// Not possible right now: dimmed, and ignores the pointer.
    Disabled,
}

struct RowLook<'a> {
    icon: IconId,
    label: &'a str,
    trailing: Trailing,
    tone: Tone,
}

/// A 30px menu row: icon, label and trailing detail, highlighted under the pointer while
/// the menu is `open`. Returns whether it was clicked.
fn menu_row(ui: &mut Ui, icons: &Icons, row: Rect, id: impl Hash, open: bool, look: RowLook) -> bool {
    let (text, muted, faint) = {
        let st = ui.style();
        (st.text, st.text_muted, st.text_faint)
    };
    let id = ui.make_id(id);
    // Disabled rows aren't registered: the panel below takes their clicks.
    let resp = (look.tone != Tone::Disabled).then(|| ui.interact(row, id, Sense::CLICK));
    let hover = ui.animate_bool(id, open && resp.is_some_and(|r| r.hovered));
    if hover > 0.0 {
        ui.painter().rect(row, 7.0, HOVER.with_alpha(hover));
    }
    let (icon_color, label_color) = match look.tone {
        Tone::Normal => (SECONDARY.lerp(text, hover), text),
        Tone::Danger => (DANGER, DANGER),
        Tone::Disabled => (faint, muted),
    };
    ui.paint_icon(vec2(row.min.x + 17.0, row.center().y), 14.0, look.icon, icon_color);
    let label = Rect::from_min_max(vec2(row.min.x + 34.0, row.min.y), row.max);
    ui.paint_text(label, Align::Left, look.label, FontId::UI, 13.0, label_color);
    let right = Rect::from_min_max(row.min, vec2(row.max.x - 10.0, row.max.y));
    let before_chevron = Rect::from_min_max(row.min, vec2(row.max.x - 34.0, row.max.y));
    match look.trailing {
        Trailing::None | Trailing::More => {}
        Trailing::Shortcut(keys) => ui.paint_text(right, Align::Right, keys, FontId::MONO, 11.0, muted),
        Trailing::Value(value) => ui.paint_text(right, Align::Right, value, FontId::UI, 12.5, muted),
        Trailing::ValueMore(value) => ui.paint_text(before_chevron, Align::Right, value, FontId::UI, 12.5, muted),
    }
    if matches!(look.trailing, Trailing::More | Trailing::ValueMore(_)) {
        ui.paint_icon(vec2(row.max.x - 17.0, row.center().y), 14.0, icons.chevron_right, muted);
    }
    open && resp.is_some_and(|r| r.clicked)
}

// ---------------------------------------------------------------------------
// App menu

#[derive(Clone, Copy, PartialEq)]
enum MenuAction {
    /// Nothing wired up in this example yet: the menu just closes.
    Close,
    /// Opens a submenu (not in this example): the menu stays open.
    Submenu,
    Quit,
}

enum MenuEntry {
    Row { icon: fn(&Icons) -> IconId, label: &'static str, trailing: Trailing, action: MenuAction },
    Separator,
}

/// The app menu, as in the FigCraft frame "Dove · App menu (click the mark) · Graphite".
const APP_MENU: &[MenuEntry] = &[
    MenuEntry::Row { icon: |i| i.folder_open, label: "Open folder…", trailing: Trailing::Shortcut("Ctrl+O"), action: MenuAction::Close },
    MenuEntry::Row { icon: |i| i.app_window, label: "New window", trailing: Trailing::Shortcut("Ctrl+Shift+N"), action: MenuAction::Close },
    MenuEntry::Row { icon: |i| i.history, label: "Recent projects", trailing: Trailing::More, action: MenuAction::Submenu },
    MenuEntry::Separator,
    MenuEntry::Row { icon: |i| i.bot, label: "Agents", trailing: Trailing::Value("2 running"), action: MenuAction::Close },
    MenuEntry::Row { icon: |i| i.layers, label: "Models & providers", trailing: Trailing::None, action: MenuAction::Close },
    MenuEntry::Row { icon: |i| i.plug, label: "MCP servers", trailing: Trailing::None, action: MenuAction::Close },
    MenuEntry::Separator,
    MenuEntry::Row { icon: |i| i.settings, label: "Settings", trailing: Trailing::Shortcut("Ctrl+,"), action: MenuAction::Close },
    MenuEntry::Row { icon: |i| i.keyboard, label: "Keyboard shortcuts", trailing: Trailing::Shortcut("Ctrl+K Ctrl+S"), action: MenuAction::Close },
    MenuEntry::Row { icon: |i| i.contrast, label: "Theme", trailing: Trailing::ValueMore("Graphite"), action: MenuAction::Submenu },
    MenuEntry::Separator,
    MenuEntry::Row { icon: |i| i.refresh, label: "Check for updates", trailing: Trailing::Value("0.1.4"), action: MenuAction::Close },
    MenuEntry::Row { icon: |i| i.book_open, label: "Docs", trailing: Trailing::None, action: MenuAction::Close },
    MenuEntry::Row { icon: |i| i.message, label: "Send feedback", trailing: Trailing::None, action: MenuAction::Close },
    MenuEntry::Separator,
    MenuEntry::Row { icon: |i| i.power, label: "Quit dove", trailing: Trailing::Shortcut("Ctrl+Q"), action: MenuAction::Quit },
];

const APP_MENU_WIDTH: f32 = 288.0;
const APP_MENU_HEADER: f32 = 48.0;

impl BaseWindow {
    /// The app menu, under the dove mark. Closes on a row click, Escape or a press
    /// anywhere else.
    fn app_menu(&mut self, ui: &mut Ui, icons: &Icons, strip: Rect) {
        let rows: f32 = APP_MENU.iter().map(|e| if matches!(e, MenuEntry::Separator) { MENU_SEPARATOR } else { MENU_ROW }).sum();
        let height = 2.0 * MENU_INSET + APP_MENU_HEADER + MENU_SEPARATOR + rows;
        let menu = Rect::from_xywh(strip.min.x + 8.0, strip.max.y + 2.0, APP_MENU_WIDTH, height);
        if self.menu == OpenMenu::App {
            let mark = Rect::from_min_size(strip.min, vec2(TILES_X - 10.0, STRIP_HEIGHT));
            if ui.input().key_pressed(Key::Escape) || pressed_outside(ui, menu, mark) {
                self.menu = OpenMenu::None;
            }
        }
        let open = self.menu == OpenMenu::App;
        let Some(shown) = ui.presence("app_menu", open, MENU_MOTION) else { return };
        let st = ui.style().clone();
        let project = &self.projects[self.active_project];
        let mut action = None;
        ui.overlay("app_menu", |ui| {
            begin_menu_panel(ui, menu, shown);
            let inner_x = menu.min.x + MENU_INSET;
            let inner_w = APP_MENU_WIDTH - 2.0 * MENU_INSET;
            let mut y = menu.min.y + MENU_INSET;

            // Header: the current project, then a separator.
            let header = Rect::from_xywh(inner_x, y, inner_w, APP_MENU_HEADER);
            let tile = Rect::from_xywh(header.min.x + 8.0, header.center().y - 15.0, 30.0, 30.0);
            ui.painter().rect(tile, 8.0, project.color);
            ui.paint_text(tile, Align::Center, &project.initials, FontId::UI_SEMIBOLD, 14.0, over(project.color, st.text, 0.92));
            let text_x = tile.max.x + 10.0;
            let name = Rect::from_xywh(text_x, header.center().y - 16.0, header.max.x - 26.0 - text_x, 16.0);
            ui.paint_text_truncated(name, Align::Left, &project.name, FontId::UI_SEMIBOLD, 13.0, st.text);
            let location = name.translate(vec2(0.0, 18.0));
            ui.paint_text_truncated(location, Align::Left, &project.location(), FontId::UI, 11.5, st.text_muted);
            ui.paint_icon(vec2(header.max.x - 17.0, header.center().y), 14.0, icons.chevrons_up_down, st.text_muted);
            y += APP_MENU_HEADER;
            menu_separator(ui, inner_x, y, inner_w);
            y += MENU_SEPARATOR;

            for (i, entry) in APP_MENU.iter().enumerate() {
                let MenuEntry::Row { icon, label, trailing, action: row_action } = *entry else {
                    menu_separator(ui, inner_x, y, inner_w);
                    y += MENU_SEPARATOR;
                    continue;
                };
                let row = Rect::from_xywh(inner_x, y, inner_w, MENU_ROW);
                y += MENU_ROW;
                let look = RowLook { icon: icon(icons), label, trailing, tone: Tone::Normal };
                if menu_row(ui, icons, row, ("app_menu_row", i), open, look) {
                    action = Some(row_action);
                }
            }
            end_menu_panel(ui);
        });
        match action {
            Some(MenuAction::Close) => self.menu = OpenMenu::None,
            Some(MenuAction::Quit) => ui.window_command(WindowCommand::Close),
            Some(MenuAction::Submenu) | None => {}
        }
    }
}

// ---------------------------------------------------------------------------
// Project menu

const PROJECT_MENU_WIDTH: f32 = 300.0;
const PROJECT_HEADER: f32 = 52.0;
/// A small section title ("Colour", "Icon").
const SECTION_LABEL: f32 = 21.0;
const SWATCH_ROW: f32 = 32.0;
const SWATCH: f32 = 20.0;
/// From one swatch to the next: the nine (with the custom one) spread over the row.
const SWATCH_STEP: f32 = 30.75;
const ICON_ROW: f32 = 68.0;
const ICON_OPTION: Vec2 = vec2(62.0, 56.0);
/// The tile colours on offer: Graphite, Slate, Steel, Teal, Sage, Ochre, Clay, Plum.
const SWATCHES: [Color; 8] = [
    Color::hex(0x3a3a3a),
    Color::hex(0x5b6472),
    Color::hex(0x4e6a8a),
    Color::hex(0x4a7471),
    Color::hex(0x4f6b5e),
    Color::hex(0x7a6640),
    Color::hex(0x8a5a4c),
    Color::hex(0x6b5b7e),
];
const REVEAL_LABEL: &str = if cfg!(windows) {
    "Reveal in Explorer"
} else if cfg!(target_os = "macos") {
    "Reveal in Finder"
} else {
    "Show in folder"
};

#[derive(Clone, Copy)]
enum ProjectAction {
    Color(Color),
    Rename,
    /// plume has one window per app so far: the menu just closes.
    OpenInNewWindow,
    Reveal,
    CopyPath,
    Remove,
}

/// The text field renaming a project, in its menu's header.
fn rename_field_id() -> Id {
    Id::new("project_rename")
}

impl BaseWindow {
    fn open_project_menu(&mut self, id: u32) {
        self.menu = OpenMenu::Project(id);
        self.project_menu_for = id;
        self.renaming = None;
    }

    /// Starts renaming the project of the open menu: its name becomes a text field.
    fn start_rename(&mut self, ui: &mut Ui) {
        if let Some(project) = self.projects.iter().find(|p| p.id == self.project_menu_for) {
            self.renaming = Some(project.name.clone());
            ui.request_focus(rename_field_id());
        }
    }

    fn remove_project(&mut self, index: usize) {
        self.projects.remove(index);
        self.menu = OpenMenu::None;
        if index < self.active_project {
            self.active_project -= 1;
        } else if index == self.active_project {
            // Its neighbour takes over: the next one, or the previous at the end.
            self.active_project = index.min(self.projects.len() - 1);
            self.switches += 1;
        }
    }

    /// A project tile's menu (right-click the tile), as in the FigCraft frame "Dove ·
    /// Project tile · right-click to customise · Graphite": the tile's colour and icon,
    /// then what to do with the project.
    fn project_menu(&mut self, ui: &mut Ui, icons: &Icons, strip: Rect) {
        let target = self.project_menu_for;
        let Some(index) = self.projects.iter().position(|p| p.id == target) else { return };
        let tile = tile_rect(strip, index);
        let height = 2.0 * MENU_INSET
            + PROJECT_HEADER
            + 3.0 * MENU_SEPARATOR
            + 2.0 * SECTION_LABEL
            + SWATCH_ROW
            + ICON_ROW
            + 5.0 * MENU_ROW;
        let x = tile.min.x.min(ui.screen_rect().max.x - PROJECT_MENU_WIDTH - 8.0);
        let menu = Rect::from_xywh(x, strip.max.y, PROJECT_MENU_WIDTH, height);
        if self.menu == OpenMenu::Project(target) {
            // While renaming, Escape belongs to the name field.
            let escape = self.renaming.is_none() && ui.input().key_pressed(Key::Escape);
            if escape || pressed_outside(ui, menu, tile) {
                self.menu = OpenMenu::None;
            }
        }
        let open = self.menu == OpenMenu::Project(target);
        let Some(shown) = ui.presence("project_menu", open, MENU_MOTION) else {
            self.renaming = None;
            return;
        };
        let st = ui.style().clone();
        let medium = self.fonts.medium;
        let project = &self.projects[index];
        let path = expand_home(project.path);
        let can_reveal = path.exists();
        let can_remove = self.projects.len() > 1;
        let renaming = &mut self.renaming;
        let mut action = None;
        // Some(true) to keep the new name, Some(false) to drop it.
        let mut rename_done = None;
        ui.overlay("project_menu", |ui| {
            begin_menu_panel(ui, menu, shown);
            let ix = menu.min.x + MENU_INSET;
            let iw = PROJECT_MENU_WIDTH - 2.0 * MENU_INSET;
            let mut y = menu.min.y + MENU_INSET;
            let section_label = |ui: &mut Ui, y: f32, text: &str| {
                let r = Rect::from_xywh(ix + 10.0, y + 6.0, iw - 20.0, 13.0);
                ui.paint_text(r, Align::Left, text, medium, 11.0, st.text_muted);
            };

            // Header: the tile, then the name (or the field renaming it) and where it lives.
            let big_tile = Rect::from_xywh(ix + 8.0, y + 9.0, 34.0, 34.0);
            ui.painter().rect(big_tile, 9.0, project.color);
            ui.paint_text(big_tile, Align::Center, &project.initials, FontId::UI_SEMIBOLD, 15.0, over(project.color, st.text, 0.92));
            let text_x = big_tile.max.x + 10.0;
            let text_w = ix + iw - 10.0 - text_x;
            if let Some(draft) = renaming.as_mut() {
                // The field's text lines up with the name it replaces.
                let field = Rect::from_xywh(text_x - 6.0, big_tile.center().y - 16.0, text_w + 6.0, 32.0);
                let id = rename_field_id();
                let resp = ui.child(field, |ui| TextEdit::new(draft).id(id).padding_left(6.0).width(field.width()).show(ui));
                if resp.submitted {
                    rename_done = Some(true);
                } else if !ui.has_focus(id) {
                    // Escape drops the new name; clicking elsewhere keeps it.
                    rename_done = Some(!ui.input().key_pressed(Key::Escape));
                }
            } else {
                let name = Rect::from_xywh(text_x, y + 10.0, text_w, 16.0);
                ui.paint_text_truncated(name, Align::Left, &project.name, FontId::UI_SEMIBOLD, 13.0, st.text);
                let mut meta = project.location();
                if project.working {
                    meta.push_str(" · 1 agent working");
                }
                let meta_rect = Rect::from_xywh(text_x, y + 28.0, text_w, 14.0);
                ui.paint_text_truncated(meta_rect, Align::Left, &meta, FontId::UI, 11.5, st.text_muted);
            }
            y += PROJECT_HEADER;
            menu_separator(ui, ix, y, iw);
            y += MENU_SEPARATOR;

            // Colour: the swatches, then the custom one (its picker isn't designed yet, so
            // it's shown but not interactive).
            section_label(ui, y, "Colour");
            y += SECTION_LABEL;
            for (k, &color) in SWATCHES.iter().enumerate() {
                let r = Rect::from_xywh(ix + 10.0 + k as f32 * SWATCH_STEP, y + 4.0, SWATCH, SWATCH);
                let resp = ui.interact(r, ui.make_id(("swatch", k)), Sense::CLICK);
                let hover = ui.animate_bool(("swatch_hover", k), open && resp.hovered);
                let border = if project.color == color { st.accent } else { over(color, Color::WHITE, 0.06 + 0.24 * hover) };
                ui.painter().rect_bordered(r, 6.0, color, 1.0, border);
                if open && resp.clicked {
                    action = Some(ProjectAction::Color(color));
                }
            }
            let custom = Rect::from_xywh(ix + 10.0 + SWATCHES.len() as f32 * SWATCH_STEP, y + 4.0, SWATCH, SWATCH);
            ui.painter().rect_bordered(custom, 6.0, Color::TRANSPARENT, 1.0, MENU_BORDER);
            ui.paint_icon(custom.center(), 12.0, icons.pipette, st.text_muted);
            y += SWATCH_ROW;

            // Icon: letters (the one in use). Emoji, image and the repo's logo need pickers
            // that aren't designed yet, so they're shown but not interactive.
            section_label(ui, y, "Icon");
            y += SECTION_LABEL;
            let options = [("Letters", None), ("Emoji", Some(icons.smile)), ("Image…", Some(icons.image)), ("From repo", Some(icons.cube))];
            for (k, (label, icon)) in options.into_iter().enumerate() {
                let r = Rect::from_min_size(vec2(ix + 10.0 + k as f32 * (ICON_OPTION.x + 6.0), y + 4.0), ICON_OPTION);
                let selected = icon.is_none();
                let (fill, border) = if selected {
                    (HOVER, over(HOVER, st.accent, 0.5))
                } else {
                    (Color::TRANSPARENT, over(DOCK_BG, Color::WHITE, 0.06))
                };
                ui.painter().rect_bordered(r, 8.0, fill, 1.0, border);
                let preview = Rect::from_xywh(r.min.x + 19.0, r.min.y + 7.5, 24.0, 24.0);
                match icon {
                    None => {
                        ui.painter().rect(preview, 6.0, project.color);
                        let ink = over(project.color, st.text, 0.92);
                        ui.paint_text(preview, Align::Center, &project.initials, FontId::UI_SEMIBOLD, 11.0, ink);
                    }
                    Some(icon) => ui.paint_icon(preview.center(), 14.0, icon, SECONDARY),
                }
                let label_rect = Rect::from_xywh(r.min.x, r.min.y + 36.5, r.width(), 13.0);
                let color = if selected { st.text } else { st.text_muted };
                ui.paint_text(label_rect, Align::Center, label, FontId::UI, 11.0, color);
            }
            y += ICON_ROW;
            menu_separator(ui, ix, y, iw);
            y += MENU_SEPARATOR;

            let reveal_tone = if can_reveal { Tone::Normal } else { Tone::Disabled };
            let rows = [
                (icons.pencil, "Rename…", Trailing::Shortcut("F2"), Tone::Normal, ProjectAction::Rename),
                (icons.app_window, "Open in new window", Trailing::None, Tone::Normal, ProjectAction::OpenInNewWindow),
                (icons.folder_open, REVEAL_LABEL, Trailing::None, reveal_tone, ProjectAction::Reveal),
                (icons.copy, "Copy path", Trailing::None, Tone::Normal, ProjectAction::CopyPath),
            ];
            for (k, (icon, label, trailing, tone, row_action)) in rows.into_iter().enumerate() {
                let row = Rect::from_xywh(ix, y, iw, MENU_ROW);
                y += MENU_ROW;
                if menu_row(ui, icons, row, ("project_menu_row", k), open, RowLook { icon, label, trailing, tone }) {
                    action = Some(row_action);
                }
            }
            menu_separator(ui, ix, y, iw);
            y += MENU_SEPARATOR;
            // The strip keeps at least one project.
            let tone = if can_remove { Tone::Danger } else { Tone::Disabled };
            let remove = RowLook { icon: icons.x, label: "Remove from strip", trailing: Trailing::None, tone };
            if menu_row(ui, icons, Rect::from_xywh(ix, y, iw, MENU_ROW), "project_menu_remove", open, remove) {
                action = Some(ProjectAction::Remove);
            }
            end_menu_panel(ui);
        });

        if let Some(keep) = rename_done {
            let draft = self.renaming.take().unwrap_or_default();
            let name = draft.trim();
            let initials = initials_of(name);
            if keep && !initials.is_empty() {
                let project = &mut self.projects[index];
                project.name = name.to_string();
                project.initials = initials;
            }
        }
        match action {
            None => {}
            Some(ProjectAction::Color(color)) => self.projects[index].color = color,
            Some(ProjectAction::Rename) => self.start_rename(ui),
            Some(ProjectAction::OpenInNewWindow) => self.menu = OpenMenu::None,
            Some(ProjectAction::Reveal) => {
                reveal(&path);
                self.menu = OpenMenu::None;
            }
            Some(ProjectAction::CopyPath) => {
                ui.copy_text(path.display().to_string());
                self.menu = OpenMenu::None;
            }
            Some(ProjectAction::Remove) => self.remove_project(index),
        }
    }
}

/// `path` with a leading `~/` expanded to the home folder.
fn expand_home(path: &str) -> PathBuf {
    let home = std::env::var_os(if cfg!(windows) { "USERPROFILE" } else { "HOME" });
    match (path.strip_prefix("~/"), home) {
        (Some(rest), Some(home)) => rest.split('/').fold(PathBuf::from(home), |p, part| p.join(part)),
        _ => PathBuf::from(path),
    }
}

/// Opens the system's file manager at `path`.
fn reveal(path: &Path) {
    let program = if cfg!(windows) {
        "explorer"
    } else if cfg!(target_os = "macos") {
        "open"
    } else {
        "xdg-open"
    };
    if let Err(err) = std::process::Command::new(program).arg(path).spawn() {
        eprintln!("dove: can't open {}: {err}", path.display());
    }
}

// ---------------------------------------------------------------------------
// Dock

impl BaseWindow {
    fn block_width(&self, ui: &mut Ui, block: Block) -> f32 {
        match block {
            Block::Flock => 8.0 + 17.0 + 7.0 + ui.text_width("Flock", self.fonts.medium, 12.5) + 12.0,
            Block::File => 8.0 + 17.0 + 7.0 + ui.text_width("gutter.rs", self.fonts.medium, 12.5) + 12.0,
            Block::Git => 8.0 + 17.0 + 6.0 + 16.0 + 8.0,
            Block::Tests | Block::Flows => 8.0 + 17.0 + 8.0,
        }
    }

    fn dock(&mut self, ui: &mut Ui, icons: &Icons, bar: Rect) {
        let st = ui.style().clone();
        let p = ui.painter();
        p.shadow(bar, 18.0, Color::BLACK.with_alpha(0.5), 36.0, 0.0, vec2(0.0, 14.0));
        // The design's frosted glass: blur what's behind, then the Menu tint. The workspace
        // behind is the flat window background, so the result is the opaque composite.
        p.backdrop_blur(bar, 18.0, 30.0, DOCK_BG);
        p.rect_bordered(bar, 18.0, Color::TRANSPARENT, 1.0, MENU_BORDER);
        // Clicks on the bar's background don't fall through to the workspace.
        ui.interact(bar, ui.make_id("dock"), Sense::HOVER);

        let mid = bar.center().y;
        let mut x = bar.min.x + 11.0;
        let mut rects = [Rect::ZERO; BLOCKS.len()];
        for (i, block) in BLOCKS.iter().enumerate() {
            let w = self.block_width(ui, *block);
            rects[i] = Rect::from_xywh(x, mid - BLOCK_HEIGHT * 0.5, w, BLOCK_HEIGHT);
            x += w + 4.0;
        }

        // The active block's highlight slides between blocks.
        let target = rects[self.active_block];
        let motion = st.motion_spring;
        let min_x = ui.animate("dock_active_x", target.min.x, motion);
        let width = ui.animate("dock_active_w", target.width(), motion);
        let active = Rect::from_xywh(min_x, target.min.y, width, BLOCK_HEIGHT);
        let p = ui.painter();
        p.shadow(active, 11.0, Color::BLACK.with_alpha(0.13), 6.0, 0.0, vec2(0.0, 2.0));
        p.rect(active, 11.0, over(DOCK_BG, Color::WHITE, 0.08));

        for (i, block) in BLOCKS.iter().enumerate() {
            let r = rects[i];
            let resp = ui.interact(r, ui.make_id(("block", i)), Sense::CLICK);
            if resp.clicked {
                self.active_block = i;
                if *block == Block::Flock {
                    self.flock_open = true;
                }
            }
            let hover = ui.animate_bool(("block_hover", i), resp.hovered && self.active_block != i);
            if hover > 0.0 {
                ui.painter().rect(r, 11.0, over(DOCK_BG, Color::WHITE, 0.05).with_alpha(hover));
            }
            let icon_center = vec2(r.min.x + 8.0 + 8.5, mid);
            let label = Rect::from_min_max(vec2(r.min.x + 32.0, r.min.y), r.max);
            match block {
                Block::Flock => {
                    ui.paint_icon(icon_center, 17.0, icons.bot, st.accent);
                    ui.paint_text(label, Align::Left, "Flock", self.fonts.medium, 12.5, st.text);
                }
                Block::File => {
                    file_tag(ui, Rect::from_center_size(icon_center, vec2(17.0, 17.0)), "rs");
                    ui.paint_text(label, Align::Left, "gutter.rs", self.fonts.medium, 12.5, st.text);
                }
                Block::Tests => ui.paint_icon(icon_center, 17.0, icons.flask, st.green),
                Block::Git => {
                    ui.paint_icon(icon_center, 17.0, icons.git_branch, SECONDARY);
                    let badge = Rect::from_xywh(r.min.x + 31.0, mid - 8.0, 16.0, 16.0);
                    ui.painter().rect(badge, 8.0, st.accent);
                    ui.paint_text(badge, Align::Center, "2", FontId::UI_SEMIBOLD, 9.5, st.on_accent);
                }
                Block::Flows => ui.paint_icon(icon_center, 17.0, icons.workflow, SECONDARY),
            }
        }
        x = rects[BLOCKS.len() - 1].max.x + 4.0;
        ui.painter().rect(Rect::from_xywh(x, mid - 12.0, 1.0, 24.0), 0.0, over(DOCK_BG, Color::WHITE, 0.13));
        x += 15.0;

        // The prompt: everything right of the divider.
        let prompt = Rect::from_min_max(vec2(x - 6.0, mid - 16.0), vec2(bar.max.x - 8.0, mid + 16.0));
        let resp = ui.interact(prompt, ui.make_id("prompt"), Sense::CLICK);
        if resp.hovered {
            ui.set_cursor(CursorIcon::Text);
        }
        let hover = ui.animate_bool("prompt_hover", resp.hovered);
        ui.paint_icon(vec2(x + 8.5, mid), 17.0, icons.sparkles, st.accent);
        let text = Rect::from_min_max(vec2(x + 29.0, prompt.min.y), prompt.max);
        ui.paint_text(text, Align::Left, "Ask, run or open anything…", FontId::UI, 14.0, st.text_muted.lerp(SECONDARY, hover));

        // Ctrl K, right-aligned.
        let mut kx = bar.max.x - 17.0;
        for key in ["K", "Ctrl"] {
            let w = ui.text_width(key, FontId::MONO, 10.5) + 14.0;
            let k = Rect::from_xywh(kx - w, mid - 9.0, w, 18.0);
            ui.painter().rect_bordered(k, 5.0, HOVER, 1.0, over(HOVER, Color::WHITE, 0.13));
            ui.paint_text(k, Align::Center, key, FontId::MONO, 10.5, SECONDARY);
            kx = k.min.x - 4.0;
        }
    }
}

/// The light band that sweeps across a project tile when it becomes active, `t` 0..1 of
/// the sweep: a soft diagonal gradient (top-left to bottom-right), drawn as the tile's own
/// rounded rect so it never leaves the tile.
fn shimmer_band(tile: Rect, t: f32) -> Fill {
    let dir = vec2(std::f32::consts::FRAC_1_SQRT_2, std::f32::consts::FRAC_1_SQRT_2);
    let diagonal = tile.width() * std::f32::consts::SQRT_2;
    // Start fully before the tile and end fully past it, so the band enters and leaves.
    let center = tile.min + dir * ((-0.4 + 1.8 * t) * diagonal);
    let half = dir * SHIMMER_WIDTH;
    let peak = Color::WHITE.with_alpha(0.55 * (1.0 - 0.5 * t));
    let clear = Color::WHITE.with_alpha(0.0);
    Fill::Linear { from: center - half, to: center + half, stops: Stops::new(&[(0.0, clear), (0.5, peak), (1.0, clear)]) }
}

/// A file type as a small gray tag (`rs`), in place of a colored file icon.
fn file_tag(ui: &mut Ui, rect: Rect, ext: &str) {
    let fill = HOVER;
    let color = ui.style().text_muted;
    ui.painter().rect(rect, 4.0, fill);
    ui.paint_text(rect, Align::Center, ext, FontId::MONO, 9.0, color);
}

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let mut args = std::env::args().skip(1);
    if let Some(flag) = args.next() {
        if flag != "--snapshot" {
            return Err(format!("unknown argument {flag}; expected --snapshot <file.png> [width height]").into());
        }
        let path = args.next().ok_or("--snapshot needs a file path")?;
        // The design's size unless another (logical) size follows.
        let size = match (args.next(), args.next()) {
            (Some(w), Some(h)) => (w.parse()?, h.parse()?),
            _ => DESIGN_SIZE,
        };
        let mut app = BaseWindow::new();
        let style = Style::graphite();
        headless::snapshot(&mut app, size, 2.0, style.bg, &path)?;
        println!("wrote {path}");
        return Ok(());
    }
    run(
        AppConfig {
            title: "dove".into(),
            size: WINDOW_SIZE,
            clear_color: Color::TRANSPARENT,
            decorations: false,
            transparent: true,
            blur_behind: true,
            dark: true,
        },
        BaseWindow::new(),
    )
}
