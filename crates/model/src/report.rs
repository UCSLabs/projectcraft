//! Custom reports: canvases of charts, tables, text, pictures and shapes, saved with the plan. What
//! a report holds is what to show and where, never the figures: those are worked out where it is
//! drawn. Lengths are tenths of a point from the top left of the canvas, which is what a page has
//! inside its margins and runs on over as many pages as it needs.
//!
//! Fields are kept by their English names, custom fields by their original ones (`Text1`), so a
//! report means the same whatever a plan calls them. A name a version doesn't know is kept, and said
//! where the report shows.

use serde::{Deserialize, Serialize};

use crate::details::one_line;
use crate::{Compare, Date, ModelError, Project};

/// Most reports a plan keeps.
pub const MAX_REPORTS: usize = 100;
/// Most objects on one.
pub const MAX_REPORT_OBJECTS: usize = 500;
/// Most characters in a text box.
pub const MAX_REPORT_TEXT: usize = 10_000;
/// Most fields a chart or table shows.
pub const MAX_REPORT_FIELDS: usize = 50;
/// The furthest an object reaches, in tenths of a point: about 200 pages down.
pub const MAX_REPORT_SPAN: i32 = 1_600_000;
/// The least an object measures, in tenths of a point.
pub const MIN_REPORT_SIZE: i32 = 10;
const MAX_REPORT_NAME: usize = 60;
/// Most bytes in the name of a linked picture's file.
/// The longest link to a picture, in bytes.
pub const MAX_PICTURE_LINK: usize = 1_000;
const MAX_REPORT_TITLE: usize = 255;
const MAX_REPORT_TESTS: usize = 50;
const MAX_REPORT_KEYS: usize = 3;

/// The colours a report's own are picked from.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub enum ReportTheme {
    #[default]
    Harbour,
    Meadow,
    Ember,
    Slate,
}

impl ReportTheme {
    pub const ALL: [ReportTheme; 4] = [ReportTheme::Harbour, ReportTheme::Meadow, ReportTheme::Ember, ReportTheme::Slate];
    pub const NAMES: [&'static str; 4] = ["Harbour", "Meadow", "Ember", "Slate"];

    pub fn name(self) -> &'static str {
        ReportTheme::NAMES.get(self as usize).copied().unwrap_or("Harbour")
    }

    /// Its six colours, by which charts tell their fields apart.
    pub fn colours(self) -> [(u8, u8, u8); 6] {
        match self {
            ReportTheme::Harbour => [(33, 102, 172), (230, 126, 34), (39, 139, 120), (142, 92, 163), (196, 61, 75), (108, 117, 125)],
            ReportTheme::Meadow => [(62, 128, 62), (201, 148, 33), (52, 116, 143), (155, 89, 60), (120, 144, 60), (104, 112, 104)],
            ReportTheme::Ember => [(178, 62, 38), (224, 149, 38), (92, 74, 114), (46, 125, 132), (150, 40, 80), (122, 110, 104)],
            ReportTheme::Slate => [(44, 62, 80), (127, 140, 141), (84, 110, 138), (170, 178, 184), (99, 84, 110), (60, 90, 84)],
        }
    }
}

/// A colour on a report: one of its theme's, or one of its own. Written `Theme 1` or `#1A2B3C`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(try_from = "String", into = "String")]
pub enum ReportColour {
    /// 0 to 5.
    Theme(u8),
    Rgb(u8, u8, u8),
}

impl ReportColour {
    pub fn from_text(text: &str) -> Option<ReportColour> {
        let t = text.trim();
        if let Some(n) = t.to_ascii_lowercase().strip_prefix("theme ") {
            return n.parse::<u8>().ok().filter(|n| (1..=6).contains(n)).map(|n| ReportColour::Theme(n.saturating_sub(1)));
        }
        let hex = t.strip_prefix('#').filter(|h| h.len() == 6 && h.bytes().all(|b| b.is_ascii_hexdigit()))?;
        let [_, r, g, b] = u32::from_str_radix(hex, 16).ok()?.to_be_bytes();
        Some(ReportColour::Rgb(r, g, b))
    }

    pub fn rgb(self, theme: ReportTheme) -> (u8, u8, u8) {
        match self {
            ReportColour::Theme(n) => theme.colours().get(usize::from(n)).copied().unwrap_or((0, 0, 0)),
            ReportColour::Rgb(r, g, b) => (r, g, b),
        }
    }
}

impl From<ReportColour> for String {
    fn from(c: ReportColour) -> String {
        match c {
            ReportColour::Theme(n) => format!("Theme {}", n.saturating_add(1)),
            ReportColour::Rgb(r, g, b) => format!("#{r:02X}{g:02X}{b:02X}"),
        }
    }
}

impl TryFrom<String> for ReportColour {
    type Error = String;

    fn try_from(text: String) -> Result<ReportColour, String> {
        ReportColour::from_text(&text).ok_or_else(|| "a report's colour is `Theme 1` to `Theme 6` or `#RRGGBB`".to_owned())
    }
}

/// What the rows of a table, or the bars of a chart, are.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub enum ReportBy {
    #[default]
    Tasks,
    Resources,
    /// Days, weeks, months, quarters or years: a chart's only.
    Time,
    /// The one row of the whole plan.
    Project,
}

impl ReportBy {
    pub const NAMES: [&'static str; 4] = ["Tasks", "Resources", "Time", "Project"];
}

/// One test of a chart's or table's filter.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ReportTest {
    pub field: String,
    pub compare: Compare,
    /// As typed; empty for a row with no value there.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub value: String,
}

/// A field to sort or group by.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ReportKey {
    pub field: String,
    #[serde(default, skip_serializing_if = "crate::is_false")]
    pub descending: bool,
}

/// How long each period of a chart over time is.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum ReportPeriod {
    Days,
    Weeks,
    Months,
    Quarters,
    Years,
}

impl ReportPeriod {
    pub const NAMES: [&'static str; 5] = ["Days", "Weeks", "Months", "Quarters", "Years"];
}

/// What a chart or table shows. Its own: no view's filter, sort or group touches it.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct ReportData {
    pub by: ReportBy,
    pub fields: Vec<String>,
    /// Rows that pass every test of any one of the lists.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub filter: Vec<Vec<ReportTest>>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub sort: Vec<ReportKey>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub group: Vec<ReportKey>,
    /// Tasks down to this outline level, a summary there standing for its subtasks; none: every task
    /// that isn't a summary.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub level: Option<u8>,
    /// Over time: how long a period is; none: the shortest that fits.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub period: Option<ReportPeriod>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub from: Option<Date>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub to: Option<Date>,
    /// Over time: as the progress records have it, not by the days the work was done.
    #[serde(skip_serializing_if = "crate::is_false")]
    pub recorded: bool,
}

/// The kinds of chart.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub enum ChartKind {
    #[default]
    Column,
    #[serde(rename = "Stacked Column")]
    StackedColumn,
    Bar,
    #[serde(rename = "Stacked Bar")]
    StackedBar,
    Line,
    Area,
    #[serde(rename = "Stacked Area")]
    StackedArea,
    Pie,
    Doughnut,
}

impl ChartKind {
    pub const ALL: [ChartKind; 9] = [
        ChartKind::Column,
        ChartKind::StackedColumn,
        ChartKind::Bar,
        ChartKind::StackedBar,
        ChartKind::Line,
        ChartKind::Area,
        ChartKind::StackedArea,
        ChartKind::Pie,
        ChartKind::Doughnut,
    ];
    pub const NAMES: [&'static str; 9] = ["Column", "Stacked Column", "Bar", "Stacked Bar", "Line", "Area", "Stacked Area", "Pie", "Doughnut"];

    pub fn name(self) -> &'static str {
        ChartKind::NAMES.get(self as usize).copied().unwrap_or("Column")
    }

    pub fn is_stacked(self) -> bool {
        matches!(self, ChartKind::StackedColumn | ChartKind::StackedBar | ChartKind::StackedArea)
    }

    /// Slices of a whole: one field's.
    pub fn is_round(self) -> bool {
        matches!(self, ChartKind::Pie | ChartKind::Doughnut)
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct ReportChart {
    pub chart: ChartKind,
    #[serde(flatten)]
    pub data: ReportData,
    /// Which colour is which field.
    pub legend: bool,
    /// Each value beside its bar, point or slice.
    pub labels: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct ReportTable {
    #[serde(flatten)]
    pub data: ReportData,
    /// Each value large under its name, not in rows: for the whole plan's figures.
    #[serde(skip_serializing_if = "crate::is_false")]
    pub cards: bool,
}

/// Where the text of a text box sits.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub enum ReportAlign {
    #[default]
    Left,
    Centre,
    Right,
}

impl ReportAlign {
    pub const NAMES: [&'static str; 3] = ["Left", "Centre", "Right"];
}

/// A text box. `[Project]`, `[Start]`, `[Finish]`, `[Status Date]` and `[Report]` in it are filled in.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct ReportText {
    pub text: String,
    /// In points.
    pub size: u8,
    #[serde(skip_serializing_if = "crate::is_false")]
    pub bold: bool,
    #[serde(skip_serializing_if = "crate::is_false")]
    pub italic: bool,
    #[serde(skip_serializing_if = "crate::is_false")]
    pub underline: bool,
    pub align: ReportAlign,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub colour: Option<ReportColour>,
}

impl Default for ReportText {
    fn default() -> Self {
        ReportText { text: String::new(), size: 11, bold: false, italic: false, underline: false, align: ReportAlign::Left, colour: None }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub enum ShapeKind {
    #[default]
    Rectangle,
    Ellipse,
    Line,
    Arrow,
}

impl ShapeKind {
    pub const NAMES: [&'static str; 4] = ["Rectangle", "Ellipse", "Line", "Arrow"];

    pub fn is_line(self) -> bool {
        matches!(self, ShapeKind::Line | ShapeKind::Arrow)
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct ReportShape {
    pub shape: ShapeKind,
    /// What it is filled with; a line has none.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub fill: Option<ReportColour>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub outline: Option<ReportColour>,
    /// Its line's width, in tenths of a point.
    pub weight: u16,
    /// Which way a line goes in its box: from the bottom to the top, and from the right to the left.
    #[serde(skip_serializing_if = "crate::is_false")]
    pub up: bool,
    #[serde(skip_serializing_if = "crate::is_false")]
    pub back: bool,
}

impl Default for ReportShape {
    fn default() -> Self {
        let outline = Some(ReportColour::Theme(0));
        ReportShape { shape: ShapeKind::Rectangle, fill: None, outline, weight: 10, up: false, back: false }
    }
}

/// A picture: one stored in the plan, or one linked to, which is read from its own file each time.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct ReportPicture {
    /// What a stored one is known by ([`Project::add_picture`]).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub picture: Option<String>,
    /// The file a linked one is in: from the plan's folder, with `/`, or in full.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub link: Option<String>,
    /// Fills its box, whatever that does to its shape.
    #[serde(skip_serializing_if = "crate::is_false")]
    pub stretch: bool,
    /// Why a linked one couldn't be read: only in a plan about to be drawn.
    #[serde(skip)]
    pub missing: Option<String>,
}

/// What an object is.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "type")]
pub enum ObjectKind {
    Chart(ReportChart),
    Table(ReportTable),
    Text(ReportText),
    Shape(ReportShape),
    Picture(ReportPicture),
}

impl ObjectKind {
    pub const NAMES: [&'static str; 5] = ["Chart", "Table", "Text", "Shape", "Picture"];

    pub fn name(&self) -> &'static str {
        match self {
            ObjectKind::Chart(_) => "Chart",
            ObjectKind::Table(_) => "Table",
            ObjectKind::Text(_) => "Text",
            ObjectKind::Shape(_) => "Shape",
            ObjectKind::Picture(_) => "Picture",
        }
    }

    pub fn data(&self) -> Option<&ReportData> {
        match self {
            ObjectKind::Chart(c) => Some(&c.data),
            ObjectKind::Table(t) => Some(&t.data),
            _ => None,
        }
    }
}

/// One thing on a report.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ReportObject {
    /// Its own on its report, never used again there.
    pub id: u32,
    pub x: i32,
    pub y: i32,
    pub width: i32,
    pub height: i32,
    /// Over a chart or table; what any other object is called.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub title: String,
    /// What it shows, for somebody who can't see it; empty: its title and kind say.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub alt: String,
    #[serde(flatten)]
    pub kind: ObjectKind,
}

impl ReportObject {
    /// What it is called to somebody who can't see it.
    pub fn described(&self) -> String {
        let text = match &self.kind {
            _ if !self.alt.is_empty() => return self.alt.clone(),
            ObjectKind::Text(t) if self.title.is_empty() => one_line(&t.text),
            _ => self.title.clone(),
        };
        let text: String = text.chars().take(MAX_REPORT_TITLE).collect();
        if text.is_empty() { format!("{} {}", self.kind.name(), self.id) } else { format!("{}: {text}", self.kind.name()) }
    }

    pub fn check(&self) -> Result<(), ModelError> {
        let bad = |what: String| Err(ModelError::Invalid(format!("object {}: {what}", self.id)));
        let edges = [self.x, self.y, self.x.saturating_add(self.width), self.y.saturating_add(self.height)];
        if edges.iter().any(|n| !(0..=MAX_REPORT_SPAN).contains(n)) {
            return bad(format!("it must lie from 0 to {} points across and down", MAX_REPORT_SPAN / 10));
        }
        let line = matches!(&self.kind, ObjectKind::Shape(s) if s.shape.is_line());
        if [self.width, self.height].iter().any(|n| *n < if line { 0 } else { MIN_REPORT_SIZE }) {
            return bad("it must be at least a point wide and high".into());
        }
        for (what, text) in [("title", &self.title), ("description", &self.alt)] {
            if text.chars().count() > MAX_REPORT_TITLE || one_line(text) != *text {
                return bad(format!("its {what} is one line of at most {MAX_REPORT_TITLE} characters"));
            }
        }
        match &self.kind {
            ObjectKind::Text(t) => {
                if t.text.chars().count() > MAX_REPORT_TEXT {
                    return bad(format!("a text box holds at most {MAX_REPORT_TEXT} characters"));
                }
                if !(4..=200).contains(&t.size) {
                    return bad("text is from 4 to 200 points".into());
                }
            }
            ObjectKind::Shape(s) => {
                if s.weight > 1_000 {
                    return bad("a line is at most 100 points wide".into());
                }
            }
            ObjectKind::Picture(p) => {
                if p.picture.is_some() == p.link.is_some() {
                    return bad("a picture is one stored in the plan, or a link to a file".into());
                }
                if p.picture.as_ref().or(p.link.as_ref()).is_some_and(|t| t.is_empty() || t.len() > MAX_PICTURE_LINK || one_line(t) != *t) {
                    return bad("a picture's file name is missing or too long".into());
                }
            }
            ObjectKind::Chart(c) if c.data.by == ReportBy::Project => return bad("a chart is by tasks, resources or time".into()),
            ObjectKind::Table(t) if t.data.by == ReportBy::Time => return bad("a table is by tasks, resources or the project".into()),
            _ => {}
        }
        if let Some(d) = self.kind.data() {
            let fields = d.fields.iter().chain(d.sort.iter().chain(&d.group).map(|k| &k.field)).chain(d.filter.iter().flatten().map(|t| &t.field));
            if d.fields.len() > MAX_REPORT_FIELDS || d.sort.len() > MAX_REPORT_KEYS || d.group.len() > MAX_REPORT_KEYS {
                return bad(format!("it shows at most {MAX_REPORT_FIELDS} fields, sorted and grouped by at most {MAX_REPORT_KEYS}"));
            }
            if fields.into_iter().any(|f| f.is_empty() || f.chars().count() > MAX_REPORT_NAME || one_line(f) != *f) {
                return bad("a field's name is missing or too long".into());
            }
            let tests = d.filter.iter().fold(0usize, |n, list| n.saturating_add(list.len().max(1)));
            if tests > MAX_REPORT_TESTS || d.filter.iter().flatten().any(|t| t.value.chars().count() > crate::custom::MAX_FIELD_TEXT) {
                return bad(format!("its filter has at most {MAX_REPORT_TESTS} tests, of values no longer than a field's"));
            }
            if d.level.is_some_and(|n| n == 0 || u32::from(n) > crate::outline::MAX_OUTLINE_LEVEL) {
                return bad("an outline level is from 1".into());
            }
            if d.from.zip(d.to).is_some_and(|(from, to)| from > to) {
                return bad("its last day is before its first".into());
            }
        }
        Ok(())
    }
}

/// A report of the owner's own.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct CustomReport {
    pub name: String,
    pub theme: ReportTheme,
    /// From the back to the front.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub objects: Vec<ReportObject>,
    /// The next object's number.
    pub next_id: u32,
}

/// Where objects go among the others.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ReportOrder {
    Front,
    Forward,
    Backward,
    Back,
}

impl ReportOrder {
    pub const ALL: [ReportOrder; 4] = [ReportOrder::Front, ReportOrder::Forward, ReportOrder::Backward, ReportOrder::Back];
    pub const NAMES: [&'static str; 4] = ["Front", "Forward", "Backward", "Back"];
}

/// The edge or middle objects are lined up by.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ReportEdge {
    Left,
    Centre,
    Right,
    Top,
    Middle,
    Bottom,
}

impl ReportEdge {
    pub const ALL: [ReportEdge; 6] =
        [ReportEdge::Left, ReportEdge::Centre, ReportEdge::Right, ReportEdge::Top, ReportEdge::Middle, ReportEdge::Bottom];
    pub const NAMES: [&'static str; 6] = ["Left", "Centre", "Right", "Top", "Middle", "Bottom"];
}

impl CustomReport {
    pub fn new(name: &str) -> CustomReport {
        CustomReport { name: name.to_owned(), next_id: 1, ..CustomReport::default() }
    }

    pub fn object(&self, id: u32) -> Result<&ReportObject, ModelError> {
        self.objects.iter().find(|o| o.id == id).ok_or_else(|| ModelError::Invalid(format!("there is no object {id} on {}", self.name)))
    }

    /// Adds an object in front of the others, with a number of its own; returns it.
    pub fn add(&mut self, mut object: ReportObject) -> Result<u32, ModelError> {
        if self.objects.len() >= MAX_REPORT_OBJECTS {
            return Err(ModelError::Invalid(format!("a report holds at most {MAX_REPORT_OBJECTS} objects")));
        }
        object.id = self.next_id.max(1);
        object.check()?;
        self.next_id = object.id.checked_add(1).ok_or_else(|| ModelError::Invalid("the report has no object numbers left".into()))?;
        let id = object.id;
        self.objects.push(object);
        Ok(id)
    }

    /// Puts `object` in the place of the one of its number.
    pub fn replace(&mut self, object: ReportObject) -> Result<(), ModelError> {
        object.check()?;
        self.object(object.id)?;
        if let Some(o) = self.objects.iter_mut().find(|o| o.id == object.id) {
            *o = object;
        }
        Ok(())
    }

    fn all_there(&self, ids: &[u32]) -> Result<(), ModelError> {
        ids.iter().try_for_each(|id| self.object(*id).map(|_| ()))
    }

    pub fn remove(&mut self, ids: &[u32]) -> Result<(), ModelError> {
        self.all_there(ids)?;
        self.objects.retain(|o| !ids.contains(&o.id));
        Ok(())
    }

    /// Moves objects together, as far as they all stay on the canvas.
    pub fn shift(&mut self, ids: &[u32], dx: i32, dy: i32) -> Result<(), ModelError> {
        self.all_there(ids)?;
        let on: Vec<&ReportObject> = self.objects.iter().filter(|o| ids.contains(&o.id)).collect();
        let held = |by: i32, near: &dyn Fn(&ReportObject) -> i32, far: &dyn Fn(&ReportObject) -> i32| {
            let least = on.iter().map(|o| near(o)).min().unwrap_or(0);
            let most = on.iter().map(|o| far(o)).max().unwrap_or(0);
            by.max(least.saturating_neg()).min(MAX_REPORT_SPAN.saturating_sub(most))
        };
        let dx = held(dx, &|o| o.x, &|o| o.x.saturating_add(o.width));
        let dy = held(dy, &|o| o.y, &|o| o.y.saturating_add(o.height));
        for o in self.objects.iter_mut().filter(|o| ids.contains(&o.id)) {
            (o.x, o.y) = (o.x.saturating_add(dx), o.y.saturating_add(dy));
        }
        Ok(())
    }

    /// Lines objects up by an edge or middle of the space they take together.
    pub fn line_up(&mut self, ids: &[u32], by: ReportEdge) -> Result<(), ModelError> {
        self.all_there(ids)?;
        let on = || self.objects.iter().filter(|o| ids.contains(&o.id));
        let left = on().map(|o| o.x).min().unwrap_or(0);
        let right = on().map(|o| o.x.saturating_add(o.width)).max().unwrap_or(0);
        let top = on().map(|o| o.y).min().unwrap_or(0);
        let bottom = on().map(|o| o.y.saturating_add(o.height)).max().unwrap_or(0);
        for o in self.objects.iter_mut().filter(|o| ids.contains(&o.id)) {
            match by {
                ReportEdge::Left => o.x = left,
                ReportEdge::Centre => o.x = left.saturating_add(right.saturating_sub(left).saturating_sub(o.width) / 2),
                ReportEdge::Right => o.x = right.saturating_sub(o.width),
                ReportEdge::Top => o.y = top,
                ReportEdge::Middle => o.y = top.saturating_add(bottom.saturating_sub(top).saturating_sub(o.height) / 2),
                ReportEdge::Bottom => o.y = bottom.saturating_sub(o.height),
            }
        }
        Ok(())
    }

    /// Moves objects in front of or behind others, keeping their order among themselves.
    pub fn order(&mut self, ids: &[u32], to: ReportOrder) -> Result<(), ModelError> {
        self.all_there(ids)?;
        let on = |o: &ReportObject| ids.contains(&o.id);
        match to {
            ReportOrder::Front => self.objects.sort_by_key(|o| on(o)),
            ReportOrder::Back => self.objects.sort_by_key(|o| !on(o)),
            ReportOrder::Forward => {
                for i in (1..self.objects.len()).rev() {
                    if let Some([a, b]) = self.objects.get_mut(i.saturating_sub(1)..=i)
                        && on(a)
                        && !on(b)
                    {
                        std::mem::swap(a, b);
                    }
                }
            }
            ReportOrder::Backward => {
                for i in 1..self.objects.len() {
                    if let Some([a, b]) = self.objects.get_mut(i.saturating_sub(1)..=i)
                        && !on(a)
                        && on(b)
                    {
                        std::mem::swap(a, b);
                    }
                }
            }
        }
        Ok(())
    }

    /// Refuses a report no command could have made.
    pub fn check(&self) -> Result<(), ModelError> {
        report_name(&self.name).and_then(|n| if n == self.name { Ok(()) } else { Err(ModelError::Invalid("a report's name is one line".into())) })?;
        if self.objects.len() > MAX_REPORT_OBJECTS {
            return Err(ModelError::Invalid(format!("the report {} holds more than {MAX_REPORT_OBJECTS} objects", self.name)));
        }
        let ids: std::collections::BTreeSet<u32> = self.objects.iter().map(|o| o.id).collect();
        if ids.len() != self.objects.len() || ids.contains(&0) || ids.last().is_some_and(|id| *id >= self.next_id) {
            return Err(ModelError::Invalid(format!("the report {} has objects without numbers of their own", self.name)));
        }
        self.objects.iter().try_for_each(|o| o.check().map_err(|e| ModelError::Invalid(format!("the report {}: {e}", self.name))))
    }
}

/// A report's name, cleaned.
pub fn report_name(text: &str) -> Result<String, ModelError> {
    let name = one_line(text);
    if name.is_empty() || name.chars().count() > MAX_REPORT_NAME {
        return Err(ModelError::Invalid(format!("a report needs a name of at most {MAX_REPORT_NAME} characters")));
    }
    Ok(name)
}

fn same(a: &str, b: &str) -> bool {
    a.trim().to_lowercase() == b.trim().to_lowercase()
}

impl Project {
    /// A report's place, by its name in any case.
    pub fn report_at(&self, name: &str) -> Result<usize, ModelError> {
        let found = self.reports.iter().position(|r| same(&r.name, name));
        found.ok_or_else(|| ModelError::Invalid(format!("the plan has no report {:?}", name.chars().take(60).collect::<String>())))
    }

    pub fn report(&self, name: &str) -> Result<&CustomReport, ModelError> {
        let at = self.report_at(name)?;
        self.reports.get(at).ok_or_else(|| ModelError::Invalid("the plan has no such report".into()))
    }

    pub fn report_mut(&mut self, name: &str) -> Result<&mut CustomReport, ModelError> {
        let at = self.report_at(name)?;
        self.reports.get_mut(at).ok_or_else(|| ModelError::Invalid("the plan has no such report".into()))
    }

    /// Keeps a new report, under a name no other has.
    pub fn add_report(&mut self, mut report: CustomReport) -> Result<(), ModelError> {
        report.name = report_name(&report.name)?;
        if self.reports.len() >= MAX_REPORTS {
            return Err(ModelError::Invalid(format!("a plan keeps at most {MAX_REPORTS} reports")));
        }
        if self.report_at(&report.name).is_ok() {
            return Err(ModelError::Invalid(format!("the plan has a report {:?} already", report.name)));
        }
        report.check()?;
        self.reports.push(report);
        Ok(())
    }

    pub fn rename_report(&mut self, name: &str, to: &str) -> Result<(), ModelError> {
        let (at, to) = (self.report_at(name)?, report_name(to)?);
        if self.report_at(&to).is_ok_and(|other| other != at) {
            return Err(ModelError::Invalid(format!("the plan has a report {to:?} already")));
        }
        if let Some(r) = self.reports.get_mut(at) {
            r.name = to;
        }
        Ok(())
    }

    pub fn delete_report(&mut self, name: &str) -> Result<(), ModelError> {
        let at = self.report_at(name)?;
        self.reports.remove(at);
        Ok(())
    }

    /// `name`, or `name 2` and so on: the first no report has.
    pub fn free_report_name(&self, name: &str) -> String {
        let base: String = one_line(name).chars().take(MAX_REPORT_NAME.saturating_sub(4)).collect();
        let base = if base.trim().is_empty() { "Report".to_owned() } else { base.trim().to_owned() };
        let numbered = (2..=MAX_REPORTS.saturating_add(1)).map(|n| format!("{base} {n}"));
        std::iter::once(base.clone()).chain(numbered).find(|n| self.report_at(n).is_err()).unwrap_or(base)
    }

    /// Refuses reports no command could have made: for a loaded file.
    pub(crate) fn check_reports(&self) -> Result<(), ModelError> {
        let names: std::collections::BTreeSet<String> = self.reports.iter().map(|r| r.name.trim().to_lowercase()).collect();
        if self.reports.len() > MAX_REPORTS || names.len() != self.reports.len() {
            return Err(ModelError::Invalid(format!("a plan keeps at most {MAX_REPORTS} reports, each with a name of its own")));
        }
        self.reports.iter().try_for_each(CustomReport::check)?;
        self.check_pictures()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn object(kind: ObjectKind) -> ReportObject {
        ReportObject { id: 0, x: 0, y: 0, width: 1_000, height: 500, title: String::new(), alt: String::new(), kind }
    }

    fn shape() -> ReportObject {
        object(ObjectKind::Shape(ReportShape::default()))
    }

    /// Three shapes, 10 points apart down and across.
    fn report() -> CustomReport {
        let mut r = CustomReport::new("Weekly");
        for n in 0..3 {
            let o = ReportObject { x: n * 100, y: n * 100, ..shape() };
            assert_eq!(r.add(o).unwrap(), n as u32 + 1);
        }
        r
    }

    fn ids(r: &CustomReport) -> Vec<u32> {
        r.objects.iter().map(|o| o.id).collect()
    }

    #[test]
    fn objects_of_every_kind_are_kept() {
        let mut r = report();
        let data = ReportData {
            by: ReportBy::Resources,
            fields: vec!["Work".into(), "Text1".into(), "Not known yet".into()],
            filter: vec![vec![ReportTest { field: "Type".into(), compare: Compare::Equals, value: "Work".into() }]],
            sort: vec![ReportKey { field: "Work".into(), descending: true }],
            ..ReportData::default()
        };
        r.add(object(ObjectKind::Chart(ReportChart { chart: ChartKind::StackedBar, data: data.clone(), legend: true, labels: false }))).unwrap();
        r.add(object(ObjectKind::Table(ReportTable { data, cards: false }))).unwrap();
        r.add(object(ObjectKind::Text(ReportText {
            text: "Hello\n[Project]".into(),
            colour: Some(ReportColour::Rgb(1, 2, 255)),
            ..Default::default()
        })))
        .unwrap();
        r.check().unwrap();
        assert!(r.objects.iter().all(|o| !o.described().is_empty()));
    }

    #[test]
    fn objects_are_moved_lined_up_and_ordered() {
        let mut r = report();
        r.shift(&[2, 3], -500, 50).unwrap();
        assert_eq!(r.objects.iter().map(|o| (o.x, o.y)).collect::<Vec<_>>(), [(0, 0), (0, 150), (100, 250)], "together, no further than the edge");
        r.line_up(&[1, 3], ReportEdge::Right).unwrap();
        assert_eq!(r.objects.iter().map(|o| o.x).collect::<Vec<_>>(), [100, 0, 100]);
        for (to, want) in [
            (ReportOrder::Forward, [2, 1, 3]),
            (ReportOrder::Front, [2, 3, 1]),
            (ReportOrder::Backward, [2, 1, 3]),
            (ReportOrder::Back, [1, 2, 3]),
            (ReportOrder::Backward, [1, 2, 3]),
        ] {
            r.order(&[1], to).unwrap();
            assert_eq!(ids(&r), want, "{to:?}");
        }
        r.remove(&[2]).unwrap();
        assert_eq!((r.add(shape()).unwrap(), ids(&r)), (4, vec![1, 3, 4]), "a number isn't used again");
        assert!(r.remove(&[2]).is_err() && r.shift(&[9], 1, 1).is_err());
    }

    #[test]
    fn reports_have_names_of_their_own() {
        let mut p = Project::new("t", "2026-01-05".parse().unwrap());
        p.add_report(CustomReport::new(" Weekly\n")).unwrap();
        assert!(p.add_report(CustomReport::new("weekly")).is_err() && p.add_report(CustomReport::new(" ")).is_err());
        assert_eq!((p.free_report_name("Weekly"), p.free_report_name("")), ("Weekly 2".into(), "Report".into()));
        p.add_report(CustomReport::new("Other")).unwrap();
        assert!(p.rename_report("Other", "WEEKLY").is_err());
        p.rename_report("weekly", "WEEKLY").unwrap();
        p.delete_report("other").unwrap();
        assert_eq!(p.reports.iter().map(|r| r.name.as_str()).collect::<Vec<_>>(), ["WEEKLY"]);
        p.check_reports().unwrap();
    }

    #[test]
    fn a_report_no_command_made_is_refused() {
        let bad = |f: &dyn Fn(&mut CustomReport)| {
            let mut r = report();
            f(&mut r);
            r.check().is_err()
        };
        assert!(report().check().is_ok());
        assert!(bad(&|r| r.objects[0].id = 2) && bad(&|r| r.objects[0].id = 0) && bad(&|r| r.next_id = 3));
        assert!(bad(&|r| r.objects[0].x = -1) && bad(&|r| r.objects[0].width = i32::MAX) && bad(&|r| r.objects[0].height = 0));
        assert!(bad(&|r| r.name = "a\nb".into()) && bad(&|r| r.objects[1].title = "x".repeat(256)));
        let data = |d: ReportData| object(ObjectKind::Table(ReportTable { data: d, cards: false })).check().is_err();
        assert!(!data(ReportData::default()) && data(ReportData { by: ReportBy::Time, ..Default::default() }));
        assert!(data(ReportData { fields: vec![String::new()], ..Default::default() }));
        assert!(data(ReportData { filter: vec![vec![]; 51], ..Default::default() }) && data(ReportData { level: Some(0), ..Default::default() }));
        assert!(["Theme 0", "Theme 7", "#12345", "#GGGGGG", "", "red"].iter().all(|t| ReportColour::from_text(t).is_none()));
        assert_eq!(ReportColour::from_text("theme 6"), Some(ReportColour::Theme(5)));
    }
}
