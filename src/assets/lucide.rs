//! Bundled [Lucide](https://lucide.dev) icons (ISC license, see `lucide/LICENSE`), embedded as
//! SVG source. [`crate::assets::Assets::new`] registers all of [`LUCIDE`] (and [`ALIASES`])
//! under their Lucide names; use the constants with [`crate::assets::Icons::add_svg`] to
//! register a selection yourself.
//!
//! All icons are 24×24 viewBox, `stroke="currentColor"`, stroke width 2, round caps/joins.

pub const APP_WINDOW: &str = include_str!("lucide/app-window.svg");
pub const ARROW_DOWN: &str = include_str!("lucide/arrow-down.svg");
pub const ARROW_LEFT: &str = include_str!("lucide/arrow-left.svg");
pub const ARROW_RIGHT: &str = include_str!("lucide/arrow-right.svg");
pub const ARROW_UP: &str = include_str!("lucide/arrow-up.svg");
pub const BELL: &str = include_str!("lucide/bell.svg");
pub const BOOK_OPEN: &str = include_str!("lucide/book-open.svg");
pub const BOOKMARK: &str = include_str!("lucide/bookmark.svg");
pub const BOT: &str = include_str!("lucide/bot.svg");
pub const BOX: &str = include_str!("lucide/box.svg");
pub const BUG: &str = include_str!("lucide/bug.svg");
pub const CALENDAR: &str = include_str!("lucide/calendar.svg");
pub const CHECK: &str = include_str!("lucide/check.svg");
pub const CHEVRON_DOWN: &str = include_str!("lucide/chevron-down.svg");
pub const CHEVRON_LEFT: &str = include_str!("lucide/chevron-left.svg");
pub const CHEVRON_RIGHT: &str = include_str!("lucide/chevron-right.svg");
pub const CHEVRON_UP: &str = include_str!("lucide/chevron-up.svg");
pub const CHEVRONS_UP_DOWN: &str = include_str!("lucide/chevrons-up-down.svg");
pub const CIRCLE_ALERT: &str = include_str!("lucide/circle-alert.svg");
pub const CIRCLE_CHECK: &str = include_str!("lucide/circle-check.svg");
pub const CIRCLE_X: &str = include_str!("lucide/circle-x.svg");
pub const CIRCLE: &str = include_str!("lucide/circle.svg");
pub const CLIPBOARD: &str = include_str!("lucide/clipboard.svg");
pub const CLOCK: &str = include_str!("lucide/clock.svg");
pub const CLOUD: &str = include_str!("lucide/cloud.svg");
pub const CODE: &str = include_str!("lucide/code.svg");
pub const COLUMNS_2: &str = include_str!("lucide/columns-2.svg");
pub const CONTRAST: &str = include_str!("lucide/contrast.svg");
pub const COPY: &str = include_str!("lucide/copy.svg");
pub const CPU: &str = include_str!("lucide/cpu.svg");
pub const DATABASE: &str = include_str!("lucide/database.svg");
pub const DOWNLOAD: &str = include_str!("lucide/download.svg");
pub const ELLIPSIS_VERTICAL: &str = include_str!("lucide/ellipsis-vertical.svg");
pub const ELLIPSIS: &str = include_str!("lucide/ellipsis.svg");
pub const EXTERNAL_LINK: &str = include_str!("lucide/external-link.svg");
pub const EYE_OFF: &str = include_str!("lucide/eye-off.svg");
pub const EYE: &str = include_str!("lucide/eye.svg");
pub const FILE_CODE: &str = include_str!("lucide/file-code.svg");
pub const FILE_TEXT: &str = include_str!("lucide/file-text.svg");
pub const FILE: &str = include_str!("lucide/file.svg");
pub const FILTER: &str = include_str!("lucide/filter.svg");
pub const FLAG: &str = include_str!("lucide/flag.svg");
pub const FLASK_CONICAL: &str = include_str!("lucide/flask-conical.svg");
pub const FOLDER_OPEN: &str = include_str!("lucide/folder-open.svg");
pub const FOLDER: &str = include_str!("lucide/folder.svg");
pub const GAUGE: &str = include_str!("lucide/gauge.svg");
pub const GIT_BRANCH: &str = include_str!("lucide/git-branch.svg");
pub const GIT_COMMIT_HORIZONTAL: &str = include_str!("lucide/git-commit-horizontal.svg");
pub const GIT_MERGE: &str = include_str!("lucide/git-merge.svg");
pub const GIT_PULL_REQUEST: &str = include_str!("lucide/git-pull-request.svg");
pub const GLOBE: &str = include_str!("lucide/globe.svg");
pub const GRIP_VERTICAL: &str = include_str!("lucide/grip-vertical.svg");
pub const HAMMER: &str = include_str!("lucide/hammer.svg");
pub const HAND: &str = include_str!("lucide/hand.svg");
pub const HEART: &str = include_str!("lucide/heart.svg");
pub const HISTORY: &str = include_str!("lucide/history.svg");
pub const HOUSE: &str = include_str!("lucide/house.svg");
pub const IMAGE: &str = include_str!("lucide/image.svg");
pub const INFO: &str = include_str!("lucide/info.svg");
pub const KEYBOARD: &str = include_str!("lucide/keyboard.svg");
pub const LAYERS: &str = include_str!("lucide/layers.svg");
pub const LAYOUT_GRID: &str = include_str!("lucide/layout-grid.svg");
pub const LINK: &str = include_str!("lucide/link.svg");
pub const LIST_CHECKS: &str = include_str!("lucide/list-checks.svg");
pub const LIST: &str = include_str!("lucide/list.svg");
pub const LOADER_CIRCLE: &str = include_str!("lucide/loader-circle.svg");
pub const LOCK_OPEN: &str = include_str!("lucide/lock-open.svg");
pub const LOCK: &str = include_str!("lucide/lock.svg");
pub const MAIL: &str = include_str!("lucide/mail.svg");
pub const MAXIMIZE_2: &str = include_str!("lucide/maximize-2.svg");
pub const MENU: &str = include_str!("lucide/menu.svg");
pub const MERGE: &str = include_str!("lucide/merge.svg");
pub const MESSAGE_SQUARE: &str = include_str!("lucide/message-square.svg");
pub const MIC: &str = include_str!("lucide/mic.svg");
pub const MINIMIZE_2: &str = include_str!("lucide/minimize-2.svg");
pub const MINUS: &str = include_str!("lucide/minus.svg");
pub const MONITOR: &str = include_str!("lucide/monitor.svg");
pub const MOON: &str = include_str!("lucide/moon.svg");
pub const MOUSE_POINTER_2: &str = include_str!("lucide/mouse-pointer-2.svg");
pub const MOVE: &str = include_str!("lucide/move.svg");
pub const PALETTE: &str = include_str!("lucide/palette.svg");
pub const PANEL_BOTTOM: &str = include_str!("lucide/panel-bottom.svg");
pub const PANEL_LEFT: &str = include_str!("lucide/panel-left.svg");
pub const PANEL_RIGHT: &str = include_str!("lucide/panel-right.svg");
pub const PAPERCLIP: &str = include_str!("lucide/paperclip.svg");
pub const PAUSE: &str = include_str!("lucide/pause.svg");
pub const PEN_LINE: &str = include_str!("lucide/pen-line.svg");
pub const PENCIL: &str = include_str!("lucide/pencil.svg");
pub const PIPETTE: &str = include_str!("lucide/pipette.svg");
pub const PLAY: &str = include_str!("lucide/play.svg");
pub const PLUG: &str = include_str!("lucide/plug.svg");
pub const PLUS: &str = include_str!("lucide/plus.svg");
pub const POWER: &str = include_str!("lucide/power.svg");
pub const REDO_2: &str = include_str!("lucide/redo-2.svg");
pub const REFRESH_CW: &str = include_str!("lucide/refresh-cw.svg");
pub const REPEAT: &str = include_str!("lucide/repeat.svg");
pub const ROTATE_CCW: &str = include_str!("lucide/rotate-ccw.svg");
pub const ROWS_2: &str = include_str!("lucide/rows-2.svg");
pub const SAVE: &str = include_str!("lucide/save.svg");
pub const SEARCH: &str = include_str!("lucide/search.svg");
pub const SEND: &str = include_str!("lucide/send.svg");
pub const SERVER: &str = include_str!("lucide/server.svg");
pub const SETTINGS: &str = include_str!("lucide/settings.svg");
pub const SHIELD_CHECK: &str = include_str!("lucide/shield-check.svg");
pub const SLIDERS_HORIZONTAL: &str = include_str!("lucide/sliders-horizontal.svg");
pub const SMILE: &str = include_str!("lucide/smile.svg");
pub const SPARKLES: &str = include_str!("lucide/sparkles.svg");
pub const SPLIT: &str = include_str!("lucide/split.svg");
pub const SQUARE: &str = include_str!("lucide/square.svg");
pub const STAR: &str = include_str!("lucide/star.svg");
pub const SUN: &str = include_str!("lucide/sun.svg");
pub const TAG: &str = include_str!("lucide/tag.svg");
pub const TERMINAL: &str = include_str!("lucide/terminal.svg");
pub const TRASH_2: &str = include_str!("lucide/trash-2.svg");
pub const TRIANGLE_ALERT: &str = include_str!("lucide/triangle-alert.svg");
pub const UNDO_2: &str = include_str!("lucide/undo-2.svg");
pub const UPLOAD: &str = include_str!("lucide/upload.svg");
pub const USER: &str = include_str!("lucide/user.svg");
pub const USERS: &str = include_str!("lucide/users.svg");
pub const WAND_SPARKLES: &str = include_str!("lucide/wand-sparkles.svg");
pub const WORKFLOW: &str = include_str!("lucide/workflow.svg");
pub const WRENCH: &str = include_str!("lucide/wrench.svg");
pub const X: &str = include_str!("lucide/x.svg");
pub const ZAP: &str = include_str!("lucide/zap.svg");

/// Every bundled icon as (Lucide name, SVG source).
pub const LUCIDE: &[(&str, &str)] = &[
    ("app-window", APP_WINDOW),
    ("arrow-down", ARROW_DOWN),
    ("arrow-left", ARROW_LEFT),
    ("arrow-right", ARROW_RIGHT),
    ("arrow-up", ARROW_UP),
    ("bell", BELL),
    ("book-open", BOOK_OPEN),
    ("bookmark", BOOKMARK),
    ("bot", BOT),
    ("box", BOX),
    ("bug", BUG),
    ("calendar", CALENDAR),
    ("check", CHECK),
    ("chevron-down", CHEVRON_DOWN),
    ("chevron-left", CHEVRON_LEFT),
    ("chevron-right", CHEVRON_RIGHT),
    ("chevron-up", CHEVRON_UP),
    ("chevrons-up-down", CHEVRONS_UP_DOWN),
    ("circle-alert", CIRCLE_ALERT),
    ("circle-check", CIRCLE_CHECK),
    ("circle-x", CIRCLE_X),
    ("circle", CIRCLE),
    ("clipboard", CLIPBOARD),
    ("clock", CLOCK),
    ("cloud", CLOUD),
    ("code", CODE),
    ("columns-2", COLUMNS_2),
    ("contrast", CONTRAST),
    ("copy", COPY),
    ("cpu", CPU),
    ("database", DATABASE),
    ("download", DOWNLOAD),
    ("ellipsis-vertical", ELLIPSIS_VERTICAL),
    ("ellipsis", ELLIPSIS),
    ("external-link", EXTERNAL_LINK),
    ("eye-off", EYE_OFF),
    ("eye", EYE),
    ("file-code", FILE_CODE),
    ("file-text", FILE_TEXT),
    ("file", FILE),
    ("filter", FILTER),
    ("flag", FLAG),
    ("flask-conical", FLASK_CONICAL),
    ("folder-open", FOLDER_OPEN),
    ("folder", FOLDER),
    ("gauge", GAUGE),
    ("git-branch", GIT_BRANCH),
    ("git-commit-horizontal", GIT_COMMIT_HORIZONTAL),
    ("git-merge", GIT_MERGE),
    ("git-pull-request", GIT_PULL_REQUEST),
    ("globe", GLOBE),
    ("grip-vertical", GRIP_VERTICAL),
    ("hammer", HAMMER),
    ("hand", HAND),
    ("heart", HEART),
    ("history", HISTORY),
    ("house", HOUSE),
    ("image", IMAGE),
    ("info", INFO),
    ("keyboard", KEYBOARD),
    ("layers", LAYERS),
    ("layout-grid", LAYOUT_GRID),
    ("link", LINK),
    ("list-checks", LIST_CHECKS),
    ("list", LIST),
    ("loader-circle", LOADER_CIRCLE),
    ("lock-open", LOCK_OPEN),
    ("lock", LOCK),
    ("mail", MAIL),
    ("maximize-2", MAXIMIZE_2),
    ("menu", MENU),
    ("merge", MERGE),
    ("message-square", MESSAGE_SQUARE),
    ("mic", MIC),
    ("minimize-2", MINIMIZE_2),
    ("minus", MINUS),
    ("monitor", MONITOR),
    ("moon", MOON),
    ("mouse-pointer-2", MOUSE_POINTER_2),
    ("move", MOVE),
    ("palette", PALETTE),
    ("panel-bottom", PANEL_BOTTOM),
    ("panel-left", PANEL_LEFT),
    ("panel-right", PANEL_RIGHT),
    ("paperclip", PAPERCLIP),
    ("pause", PAUSE),
    ("pen-line", PEN_LINE),
    ("pencil", PENCIL),
    ("pipette", PIPETTE),
    ("play", PLAY),
    ("plug", PLUG),
    ("plus", PLUS),
    ("power", POWER),
    ("redo-2", REDO_2),
    ("refresh-cw", REFRESH_CW),
    ("repeat", REPEAT),
    ("rotate-ccw", ROTATE_CCW),
    ("rows-2", ROWS_2),
    ("save", SAVE),
    ("search", SEARCH),
    ("send", SEND),
    ("server", SERVER),
    ("settings", SETTINGS),
    ("shield-check", SHIELD_CHECK),
    ("sliders-horizontal", SLIDERS_HORIZONTAL),
    ("smile", SMILE),
    ("sparkles", SPARKLES),
    ("split", SPLIT),
    ("square", SQUARE),
    ("star", STAR),
    ("sun", SUN),
    ("tag", TAG),
    ("terminal", TERMINAL),
    ("trash-2", TRASH_2),
    ("triangle-alert", TRIANGLE_ALERT),
    ("undo-2", UNDO_2),
    ("upload", UPLOAD),
    ("user", USER),
    ("users", USERS),
    ("wand-sparkles", WAND_SPARKLES),
    ("workflow", WORKFLOW),
    ("wrench", WRENCH),
    ("x", X),
    ("zap", ZAP),
];

/// Older / alternative Lucide names, as (alias, name in [`LUCIDE`]). Registered by
/// [`crate::assets::Assets::new`] so either name resolves to the same icon.
pub const ALIASES: &[(&str, &str)] = &[
    ("home", "house"),
    ("more-horizontal", "ellipsis"),
    ("more-vertical", "ellipsis-vertical"),
    ("alert-triangle", "triangle-alert"),
    ("alert-circle", "circle-alert"),
    ("check-circle", "circle-check"),
    ("x-circle", "circle-x"),
    ("loader-2", "loader-circle"),
    ("edit-3", "pen-line"),
    ("unlock", "lock-open"),
    ("git-commit", "git-commit-horizontal"),
];
