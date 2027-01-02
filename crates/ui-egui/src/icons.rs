//! The icons. The everyday ones are Lucide's (<https://lucide.dev>, ISC): a font of those used here,
//! cut from its own and moved to codes no other font has. Those of scheduling, which it lacks, are
//! ours: each a few lines on a grid of 16, as thick as Lucide's, drawn in code.

use egui::{Align2, Atom, FontId, Pos2, Rect, Shape, Stroke, StrokeKind, Vec2};

#[derive(Clone, Copy, Debug)]
pub(crate) enum Mark {
    Line(&'static [(f32, f32)]),
    /// A filled shape without hollows.
    Fill(&'static [(f32, f32)]),
    /// Left, top, right, bottom.
    Frame(f32, f32, f32, f32),
    Block(f32, f32, f32, f32),
    /// Its middle and radius.
    Ring(f32, f32, f32),
    Dot(f32, f32, f32),
}
use Mark::{Block, Dot, Fill, Frame, Line, Ring};

#[derive(Clone, Copy, Debug)]
pub(crate) enum Icon {
    Lucide(char),
    Own(&'static [Mark], &'static [Mark]),
}

/// Adds the font of Lucide's icons behind those of the text.
pub(crate) fn install(ctx: &egui::Context) {
    use egui::epaint::text::{FontInsert, FontPriority, InsertFontFamily};
    let data = egui::FontData::from_static(include_bytes!("../assets/lucide-subset.ttf"));
    let family = InsertFontFamily { family: egui::FontFamily::Proportional, priority: FontPriority::Lowest };
    ctx.add_font(FontInsert::new("lucide", data, vec![family]));
}

/// Side of an icon, in points.
const SIDE: f32 = 16.0;

const CROSS: [Mark; 2] = [Line(&[(10.0, 10.0), (14.5, 14.5)]), Line(&[(14.5, 10.0), (10.0, 14.5)])];

pub(crate) const PASTE: Icon = Icon::Lucide('\u{F0000}'); // clipboard-paste
pub(crate) const CUT: Icon = Icon::Lucide('\u{F0001}'); // scissors
pub(crate) const COPY: Icon = Icon::Lucide('\u{F0002}'); // copy
pub(crate) const FILL_DOWN: Icon = Icon::Lucide('\u{F0003}'); // arrow-down-to-line
pub(crate) const FIND: Icon = Icon::Lucide('\u{F0004}'); // search
pub(crate) const GO_TO: Icon = Icon::Lucide('\u{F0005}'); // corner-down-right
pub(crate) const TEXT_COLOUR: Icon = Icon::Lucide('\u{F0006}'); // baseline
pub(crate) const HIGHLIGHT: Icon = Icon::Lucide('\u{F0007}'); // highlighter
pub(crate) const BAR_COLOUR: Icon = Icon::Lucide('\u{F0008}'); // paint-bucket
pub(crate) const FONT: Icon = Icon::Lucide('\u{F0009}'); // type
pub(crate) const OTHER_PLAN: Icon = Icon::Lucide('\u{F000A}'); // external-link
pub(crate) const NEW_TASK: Icon = Icon::Lucide('\u{F000B}'); // list-plus
pub(crate) const RECURRING: Icon = Icon::Lucide('\u{F000C}'); // repeat
pub(crate) const INSERT_PLAN: Icon = Icon::Lucide('\u{F000D}'); // file-input
pub(crate) const INFO: Icon = Icon::Lucide('\u{F000E}'); // info
pub(crate) const ASSIGN: Icon = Icon::Lucide('\u{F000F}'); // user-check
pub(crate) const NEW_RESOURCE: Icon = Icon::Lucide('\u{F0010}'); // user-plus
pub(crate) const POOL: Icon = Icon::Lucide('\u{F0011}'); // users
/// Out of the tray, and into it.
pub(crate) const REFRESH_POOL: Icon =
    Icon::Own(&[Frame(1.5, 10.0, 14.5, 14.0)], &[Line(&[(8.0, 8.5), (8.0, 1.5)]), Line(&[(4.5, 5.0), (8.0, 1.5), (11.5, 5.0)])]);
pub(crate) const UPDATE_POOL: Icon =
    Icon::Own(&[Frame(1.5, 10.0, 14.5, 14.0)], &[Line(&[(8.0, 1.5), (8.0, 8.5)]), Line(&[(4.5, 5.0), (8.0, 8.5), (11.5, 5.0)])]);
pub(crate) const COUNTED: Icon = Icon::Lucide('\u{F0012}'); // calculator
pub(crate) const NOT_COUNTED: Icon = Icon::Lucide('\u{F0013}'); // user-x
pub(crate) const OPTIONS: Icon = Icon::Lucide('\u{F0014}'); // sliders-horizontal
pub(crate) const REPORT: Icon = Icon::Lucide('\u{F0015}'); // file-chart-column
pub(crate) const STATISTICS: Icon = Icon::Lucide('\u{F0016}'); // chart-line
pub(crate) const COMPARE: Icon = Icon::Lucide('\u{F0017}'); // file-diff
pub(crate) const PROPERTIES: Icon = Icon::Lucide('\u{F0018}'); // file-text
pub(crate) const BETWEEN: Icon = Icon::Lucide('\u{F0019}'); // link
pub(crate) const SETTINGS: Icon = Icon::Lucide('\u{F001A}'); // settings
pub(crate) const WORKING_TIME: Icon = Icon::Lucide('\u{F001B}'); // calendar-clock
pub(crate) const MOVE_PROJECT: Icon = Icon::Lucide('\u{F001C}'); // calendar-arrow-down
pub(crate) const FIELDS: Icon = Icon::Lucide('\u{F001D}'); // table-properties
pub(crate) const CODES: Icon = Icon::Lucide('\u{F001E}'); // list-ordered
pub(crate) const STATUS_DATE: Icon = Icon::Lucide('\u{F001F}'); // calendar-days
pub(crate) const UPDATE: Icon = Icon::Lucide('\u{F0020}'); // calendar-check
pub(crate) const GANTT: Icon = Icon::Lucide('\u{F0021}'); // chart-gantt
pub(crate) const MONTH: Icon = Icon::Lucide('\u{F0022}'); // calendar
pub(crate) const NETWORK: Icon = Icon::Lucide('\u{F0023}'); // workflow
pub(crate) const PEOPLE_SHEET: Icon = Icon::Lucide('\u{F0024}'); // contact
pub(crate) const GRAPH: Icon = Icon::Lucide('\u{F0025}'); // chart-column
pub(crate) const FILTER: Icon = Icon::Lucide('\u{F0026}'); // funnel
pub(crate) const SORT: Icon = Icon::Lucide('\u{F0027}'); // arrow-up-down
pub(crate) const GROUP: Icon = Icon::Lucide('\u{F0028}'); // layers
pub(crate) const OUTLINE: Icon = Icon::Lucide('\u{F0029}'); // list-tree
pub(crate) const TABLE: Icon = Icon::Lucide('\u{F002A}'); // table
pub(crate) const COLUMNS: Icon = Icon::Lucide('\u{F002B}'); // columns-3
pub(crate) const SAVED_VIEW: Icon = Icon::Lucide('\u{F002C}'); // bookmark
pub(crate) const ZOOM_IN: Icon = Icon::Lucide('\u{F002D}'); // zoom-in
pub(crate) const ZOOM_OUT: Icon = Icon::Lucide('\u{F002E}'); // zoom-out
pub(crate) const TIMESCALE: Icon = Icon::Lucide('\u{F002F}'); // ruler
pub(crate) const PATH: Icon = Icon::Lucide('\u{F0030}'); // route
pub(crate) const UNDO: Icon = Icon::Lucide('\u{F0031}'); // undo-2
pub(crate) const REDO: Icon = Icon::Lucide('\u{F0032}'); // redo-2
pub(crate) const OPEN: Icon = Icon::Lucide('\u{F0033}'); // folder-open
pub(crate) const SAVE: Icon = Icon::Lucide('\u{F0034}'); // save
pub(crate) const NEW: Icon = Icon::Lucide('\u{F0035}'); // file-plus
pub(crate) const TEMPLATE: Icon = Icon::Lucide('\u{F0036}'); // layout-template
pub(crate) const FROM_EXISTING: Icon = Icon::Lucide('\u{F0037}'); // file-symlink
pub(crate) const RECENT: Icon = Icon::Lucide('\u{F0038}'); // history
pub(crate) const NEW_WINDOW: Icon = Icon::Lucide('\u{F0039}'); // app-window
pub(crate) const SAVE_AS: Icon = Icon::Lucide('\u{F003A}'); // file-down
pub(crate) const EXPORT: Icon = Icon::Lucide('\u{F003B}'); // file-output
pub(crate) const PRINT: Icon = Icon::Lucide('\u{F003C}'); // printer
pub(crate) const FOLD: Icon = Icon::Lucide('\u{F003D}'); // chevron-up
pub(crate) const UNFOLD: Icon = Icon::Lucide('\u{F003E}'); // chevron-down

pub(crate) const MODE: Icon = Icon::Own(
    &[Line(&[(2.0, 13.5), (14.0, 13.5)]), Block(4.0, 9.5, 12.0, 12.0)],
    &[Line(&[(8.0, 1.5), (8.0, 7.5)]), Fill(&[(5.0, 5.0), (11.0, 5.0), (8.0, 8.5)])],
);
/// Moved by the schedule: a bar on its way.
pub(crate) const AUTO: Icon =
    Icon::Own(&[Block(1.0, 5.5, 7.0, 10.5)], &[Line(&[(8.5, 8.0), (14.5, 8.0)]), Line(&[(11.5, 5.0), (14.5, 8.0), (11.5, 11.0)])]);
/// Held at its own dates: a bar between two stops.
pub(crate) const MANUAL: Icon = Icon::Own(&[Block(4.0, 5.5, 12.0, 10.5)], &[Line(&[(1.5, 2.0), (1.5, 14.0)]), Line(&[(14.5, 2.0), (14.5, 14.0)])]);
/// A speech bubble with an exclamation mark.
pub(crate) const PROBLEM: Icon = Icon::Own(
    &[Line(&[(6.0, 11.5), (3.5, 14.5), (3.5, 11.5), (1.5, 11.5), (1.5, 2.0), (14.5, 2.0), (14.5, 11.5), (6.0, 11.5)])],
    &[Line(&[(8.0, 4.2), (8.0, 7.2)]), Dot(8.0, 9.3, 0.9)],
);
/// An arrow down into a tray.
pub(crate) const UPDATES: Icon = Icon::Own(
    &[Line(&[(1.5, 9.5), (1.5, 14.0), (14.5, 14.0), (14.5, 9.5)])],
    &[Line(&[(8.0, 1.5), (8.0, 10.5)]), Line(&[(4.5, 7.0), (8.0, 10.5), (11.5, 7.0)])],
);
pub(crate) const ABOUT: Icon = Icon::Own(&[Ring(8.0, 8.0, 6.5)], &[Line(&[(8.0, 7.5), (8.0, 11.5)]), Dot(8.0, 4.9, 0.9)]);
/// A word, and that it is right.
pub(crate) const SPELLING: Icon =
    Icon::Own(&[Line(&[(1.5, 8.0), (4.5, 1.5), (7.5, 8.0)]), Line(&[(2.6, 5.6), (6.4, 5.6)])], &[Line(&[(6.0, 11.0), (9.0, 14.0), (14.5, 7.0)])]);
pub(crate) const LINKS: Icon = Icon::Own(
    &[Block(1.5, 2.5, 7.5, 5.5), Block(8.5, 11.0, 14.5, 14.0)],
    &[Line(&[(7.5, 4.0), (11.5, 4.0), (11.5, 10.0)]), Line(&[(9.5, 8.0), (11.5, 10.0), (13.5, 8.0)])],
);
pub(crate) const INACTIVE: Icon = Icon::Own(&[Frame(1.5, 5.5, 14.5, 10.5)], &[Line(&[(3.0, 13.5), (13.0, 2.5)])]);
pub(crate) const SPLIT: Icon = Icon::Own(&[Block(1.0, 5.5, 5.5, 10.5), Block(10.5, 5.5, 15.0, 10.5)], &[Dot(7.0, 8.0, 0.7), Dot(9.0, 8.0, 0.7)]);
pub(crate) const JOIN: Icon = Icon::Own(&[Block(1.0, 5.5, 15.0, 10.5)], &[Line(&[(8.0, 1.5), (8.0, 4.0)]), Line(&[(8.0, 12.0), (8.0, 14.5)])]);
pub(crate) const ON_TRACK: Icon =
    Icon::Own(&[Frame(1.5, 9.5, 14.5, 14.0)], &[Line(&[(4.5, 4.0), (7.0, 6.5), (12.0, 1.5)]), Block(1.5, 9.5, 9.0, 14.0)]);
pub(crate) const LATER: Icon = Icon::Own(
    &[Line(&[(3.0, 1.5), (3.0, 14.5)]), Frame(6.0, 9.5, 14.5, 13.5)],
    &[Line(&[(5.5, 4.5), (13.0, 4.5)]), Line(&[(10.5, 2.0), (13.0, 4.5), (10.5, 7.0)])],
);
pub(crate) const EARLIER: Icon = Icon::Own(
    &[Line(&[(13.0, 1.5), (13.0, 14.5)]), Block(1.5, 9.5, 10.0, 13.5)],
    &[Line(&[(3.0, 4.5), (10.5, 4.5)]), Line(&[(5.5, 2.0), (3.0, 4.5), (5.5, 7.0)])],
);
pub(crate) const LEVEL: Icon = Icon::Own(
    &[Line(&[(1.5, 14.5), (14.5, 14.5)]), Line(&[(1.5, 5.0), (14.5, 5.0)])],
    &[Block(2.0, 7.0, 5.0, 14.0), Block(6.5, 7.0, 9.5, 14.0), Block(11.0, 7.0, 14.0, 14.0)],
);
pub(crate) const OVERALLOCATED: Icon = Icon::Own(
    &[Line(&[(1.5, 14.5), (14.5, 14.5)]), Line(&[(1.5, 7.0), (14.5, 7.0)]), Block(2.0, 9.0, 5.0, 14.0), Block(11.0, 9.0, 14.0, 14.0)],
    &[Block(6.5, 2.0, 9.5, 14.0)],
);
pub(crate) const CLEAR_LEVEL: Icon = Icon::Own(&[Line(&[(1.5, 14.5), (8.0, 14.5)]), Block(2.0, 7.0, 5.0, 14.0), Block(6.5, 3.0, 9.5, 8.5)], &CROSS);
pub(crate) const INDENT: Icon = Icon::Own(
    &[Line(&[(1.5, 3.0), (14.5, 3.0)]), Line(&[(8.0, 8.0), (14.5, 8.0)]), Line(&[(1.5, 13.0), (14.5, 13.0)])],
    &[Line(&[(1.5, 5.8), (4.5, 8.0), (1.5, 10.2)])],
);
pub(crate) const OUTDENT: Icon = Icon::Own(
    &[Line(&[(1.5, 3.0), (14.5, 3.0)]), Line(&[(8.0, 8.0), (14.5, 8.0)]), Line(&[(1.5, 13.0), (14.5, 13.0)])],
    &[Line(&[(4.5, 5.8), (1.5, 8.0), (4.5, 10.2)])],
);
pub(crate) const LINK: Icon = Icon::Own(
    &[Block(1.0, 2.0, 8.0, 5.0), Block(8.0, 11.0, 15.0, 14.0)],
    &[Line(&[(8.0, 3.5), (11.5, 3.5), (11.5, 9.0)]), Line(&[(9.7, 7.3), (11.5, 9.2), (13.3, 7.3)])],
);
pub(crate) const UNLINK: Icon =
    Icon::Own(&[Block(1.0, 2.0, 8.0, 5.0), Block(1.0, 11.0, 8.0, 14.0)], &[Line(&[(10.0, 6.0), (14.5, 10.5)]), Line(&[(14.5, 6.0), (10.0, 10.5)])]);
pub(crate) const MOVE_TASK: Icon =
    Icon::Own(&[Block(1.0, 5.5, 7.0, 10.5)], &[Line(&[(8.5, 8.0), (14.5, 8.0)]), Line(&[(12.0, 5.5), (14.5, 8.0), (12.0, 10.5)])]);
pub(crate) const SCROLL_TO: Icon = Icon::Own(&[Frame(1.5, 2.0, 14.5, 14.0), Line(&[(1.5, 5.5), (14.5, 5.5)])], &[Block(6.0, 8.0, 10.0, 11.0)]);
pub(crate) const LEVEL_SELECTION: Icon =
    Icon::Own(&[Line(&[(1.5, 5.0), (14.5, 5.0)]), Block(2.0, 7.0, 5.0, 14.0), Block(11.0, 7.0, 14.0, 14.0)], &[Frame(6.3, 7.0, 9.7, 14.0)]);
pub(crate) const LEVEL_RESOURCE: Icon = Icon::Own(
    &[Ring(4.0, 5.0, 2.2), Line(&[(1.5, 13.5), (1.5, 11.0), (6.5, 11.0), (6.5, 13.5)])],
    &[Block(9.0, 7.0, 11.0, 14.0), Block(12.5, 7.0, 14.5, 14.0)],
);
pub(crate) const LEVELING_GANTT: Icon = Icon::Own(
    &[Block(6.0, 2.5, 14.5, 6.5)],
    &[Block(1.5, 9.5, 10.0, 11.5), Line(&[(10.5, 13.8), (14.5, 13.8)]), Line(&[(12.8, 12.2), (14.5, 13.8), (12.8, 15.2)])],
);
pub(crate) const BASELINES: Icon =
    Icon::Own(&[Block(1.5, 2.0, 12.0, 5.5)], &[Block(1.5, 7.5, 11.0, 9.0), Block(3.0, 10.5, 13.0, 12.0), Block(4.5, 13.5, 14.5, 15.0)]);
pub(crate) const SUMMARY: Icon = Icon::Own(
    &[Block(1.5, 2.5, 14.5, 4.5), Fill(&[(1.5, 4.5), (4.0, 4.5), (1.5, 7.0)]), Fill(&[(12.0, 4.5), (14.5, 4.5), (14.5, 7.0)])],
    &[Block(3.0, 8.5, 8.0, 10.5), Block(8.0, 12.0, 13.0, 14.0)],
);
pub(crate) const MILESTONE: Icon = Icon::Own(&[Fill(&[(8.0, 2.0), (14.0, 8.0), (8.0, 14.0), (2.0, 8.0)])], &[]);
pub(crate) const FILL_UP: Icon =
    Icon::Own(&[Line(&[(8.0, 14.5), (8.0, 5.0)]), Line(&[(4.0, 9.0), (8.0, 5.0), (12.0, 9.0)])], &[Line(&[(3.0, 2.0), (13.0, 2.0)])]);
pub(crate) const FORMAT_PAINTER: Icon =
    Icon::Own(&[Frame(2.0, 2.0, 12.0, 6.0), Line(&[(12.0, 4.0), (14.5, 4.0), (14.5, 8.5), (8.0, 8.5), (8.0, 10.5)])], &[Block(6.8, 10.5, 9.2, 15.0)]);
pub(crate) const CLEAR: Icon = Icon::Own(
    &[Line(&[(2.0, 10.0), (9.0, 3.0), (14.0, 8.0), (8.0, 14.0), (6.0, 14.0), (2.0, 10.0)]), Line(&[(5.5, 6.5), (10.5, 11.5)])],
    &[Line(&[(8.0, 14.0), (14.5, 14.0)])],
);
pub(crate) const CHAIN: Icon = Icon::Own(
    &[Block(1.5, 2.5, 6.0, 5.5), Block(4.0, 6.5, 9.0, 9.5)],
    &[Frame(9.5, 10.5, 14.5, 13.5), Line(&[(6.0, 4.0), (7.5, 4.0), (7.5, 6.5)]), Line(&[(9.0, 8.0), (12.0, 8.0), (12.0, 10.5)])],
);
pub(crate) const FEVER: Icon = Icon::Own(
    &[Line(&[(2.0, 1.5), (2.0, 14.0), (14.5, 14.0)]), Line(&[(2.0, 9.5), (14.5, 3.5)])],
    &[Dot(5.0, 11.0, 1.2), Dot(8.5, 9.0, 1.2), Dot(12.0, 6.5, 1.2)],
);
pub(crate) const SIMULATE: Icon = Icon::Own(
    &[Line(&[(1.5, 14.5), (14.5, 14.5)]), Block(2.0, 11.0, 4.0, 14.0), Block(12.0, 10.0, 14.0, 14.0)],
    &[Block(4.5, 6.0, 6.5, 14.0), Block(7.0, 2.0, 9.0, 14.0), Block(9.5, 5.0, 11.5, 14.0)],
);
pub(crate) const BASELINE: Icon = Icon::Own(&[Block(1.5, 3.5, 12.0, 7.5)], &[Frame(3.5, 9.5, 14.5, 12.5)]);
pub(crate) const INTERIM: Icon = Icon::Own(
    &[Block(1.5, 3.5, 12.0, 7.5)],
    &[Line(&[(3.5, 9.0), (3.5, 13.5)]), Line(&[(3.5, 11.2), (14.0, 11.2)]), Line(&[(14.0, 9.0), (14.0, 13.5)])],
);
pub(crate) const CLEAR_BASELINE: Icon = Icon::Own(&[Block(1.5, 3.5, 12.0, 7.5), Line(&[(1.5, 11.0), (7.5, 11.0)])], &CROSS);
pub(crate) const TRACKING: Icon =
    Icon::Own(&[Block(1.5, 2.0, 9.0, 4.5), Block(6.0, 9.0, 13.0, 11.5)], &[Line(&[(2.5, 6.5), (10.0, 6.5)]), Line(&[(7.0, 13.5), (14.5, 13.5)])]);
pub(crate) const USAGE: Icon = Icon::Own(
    &[Frame(1.5, 2.0, 14.5, 14.0), Line(&[(1.5, 6.0), (14.5, 6.0)]), Line(&[(1.5, 10.0), (14.5, 10.0)]), Line(&[(7.0, 2.0), (7.0, 14.0)])],
    &[Block(8.5, 7.2, 13.0, 8.8), Block(8.5, 11.2, 11.0, 12.8)],
);
pub(crate) const TEAM: Icon = Icon::Own(&[Ring(3.5, 4.0, 2.0), Ring(3.5, 11.5, 2.0)], &[Block(7.0, 2.5, 13.0, 5.5), Block(9.0, 10.0, 15.0, 13.0)]);
pub(crate) const TIMELINE: Icon =
    Icon::Own(&[Line(&[(1.0, 8.0), (15.0, 8.0)]), Line(&[(4.0, 8.0), (4.0, 12.5)])], &[Dot(4.0, 8.0, 1.8), Dot(11.0, 8.0, 1.8)]);
pub(crate) const BAR_TEXT: Icon = Icon::Own(&[Line(&[(11.0, 4.0), (15.0, 4.0)]), Line(&[(13.0, 4.0), (13.0, 12.0)])], &[Block(1.0, 5.5, 9.0, 10.5)]);
pub(crate) const BAR_STYLES: Icon = Icon::Own(&[Block(1.5, 2.0, 11.0, 5.0), Frame(5.0, 11.0, 14.5, 14.0)], &[Block(3.0, 6.5, 13.0, 9.5)]);

pub(crate) fn paint(painter: &egui::Painter, rect: Rect, icon: Icon, pen: Stroke) {
    let (some, more) = match icon {
        Icon::Lucide(c) => {
            painter.text(rect.center(), Align2::CENTER_CENTER, c, FontId::proportional(rect.height()), pen.color);
            return;
        }
        Icon::Own(some, more) => (some, more),
    };
    let scale = rect.width() / SIDE;
    let at = |(x, y): (f32, f32)| Pos2::new(x.mul_add(scale, rect.left()), y.mul_add(scale, rect.top()));
    let (stroke, colour) = (Stroke::new(pen.width * scale, pen.color), pen.color);
    for mark in some.iter().chain(more) {
        painter.add(match *mark {
            Line(all) => Shape::line(all.iter().map(|p| at(*p)).collect(), stroke),
            Fill(all) => Shape::convex_polygon(all.iter().map(|p| at(*p)).collect(), colour, Stroke::NONE),
            Frame(l, t, r, b) => Shape::rect_stroke(Rect::from_min_max(at((l, t)), at((r, b))), scale, stroke, StrokeKind::Middle),
            Block(l, t, r, b) => Shape::rect_filled(Rect::from_min_max(at((l, t)), at((r, b))), scale * 0.5, colour),
            Ring(x, y, r) => Shape::circle_stroke(at((x, y)), r * scale, stroke),
            Dot(x, y, r) => Shape::circle_filled(at((x, y)), r * scale, colour),
        });
    }
}

/// `icon` as part of a button, in the colour of its text.
pub(crate) fn atom(icon: Icon) -> Atom<'static> {
    Atom::paint(Vec2::splat(SIDE), move |ui, args| {
        paint(ui.painter(), args.rect, icon, Stroke::new(1.3, args.fallback_text_color));
    })
}

/// The sign of a button that opens a menu.
pub(crate) fn opens() -> Atom<'static> {
    Atom::paint(Vec2::splat(8.0), |ui, args| {
        let at = |x, y| args.rect.center() + Vec2::new(x, y);
        ui.painter().add(Shape::convex_polygon(vec![at(-3.0, -1.5), at(3.0, -1.5), at(0.0, 2.0)], args.fallback_text_color, Stroke::NONE));
    })
}

#[cfg(test)]
mod tests {
    /// Every icon named here is in the font, or it would show as an empty box.
    #[test]
    fn the_font_has_every_icon() {
        let ctx = egui::Context::default();
        super::install(&ctx);
        ctx.run_ui(egui::RawInput::default(), |_| {}).textures_delta.clear();
        let named: Vec<char> = include_str!("icons.rs")
            .split("Icon::Lucide('\\u{")
            .skip(1)
            .filter_map(|s| char::from_u32(u32::from_str_radix(s.split('}').next()?, 16).ok()?))
            .collect();
        assert!(named.len() > 50);
        let font = egui::FontId::proportional(16.0);
        let missing: Vec<char> = named.into_iter().filter(|c| !ctx.fonts_mut(|f| f.has_glyph(&font, *c))).collect();
        assert!(missing.is_empty(), "{missing:?}");
    }
}
