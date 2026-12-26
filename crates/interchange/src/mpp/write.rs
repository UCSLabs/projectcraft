//! Writes an `.mpp` file (MPP14, Project 2010 and later) from scratch: the project as Microsoft
//! Project XML ([`crate::mspdi_export`]), its elements put into the tables the clean-room layout
//! description gives (ADR 0010). The reading side ([`super::xml_out`]) is its mirror.
//!
//! Project trusts what a file stores and doesn't reschedule it, so the dates, work, costs and
//! slack written are ProjectCraft's own. Nothing comes from the clock: GUIDs are made from the
//! Unique IDs. What isn't in the layout description is left at zero.

use std::collections::{BTreeMap, HashMap, HashSet};

use super::fields::Fields;
use super::lists::{DEFINITION, guid_bytes};
use super::xml_out::{FLAGS, RESOURCE_FLAGS};
use super::{container, layout};
use crate::custom::field_of;
use crate::model::{FieldKind, Moment};
use crate::mspdi::duration_ms;
use crate::mspdi_export::date_time;
use crate::xml::{self, Visitor};
use crate::{ExportError, ImportError};

const TASK: u32 = 0x0B40_0000;
const RESOURCE: u32 = 0x0C40_0000;
const CALENDAR: u32 = 0x0D40_0000;
const ASSIGNMENT: u32 = 0x0F40_0000;
const CODE: u32 = 0x1640_0000;
/// No date, no duration, or no such row.
const NA: [u8; 4] = [0xFF; 4];
/// The class of a Project document.
const CLASS: [u8; 16] = [0x3A, 0x8F, 0xB7, 0x74, 0xC8, 0xC8, 0xD1, 0x11, 0xBE, 0x11, 0x00, 0xC0, 0x4F, 0xB6, 0xFA, 0xF1];
/// The setting that names the tables, and the ones every file has.
const TABLES: u32 = 0x0240_03E8;
const TABLE_NAMES: &str = "TBkndTask,TBkndRsc,TBkndAssn,TBkndCons,TBkndCal";
/// The resource of a task without any.
const UNASSIGNED: i32 = -65535;

/// An element of the XML ProjectCraft wrote.
#[derive(Debug, Default)]
struct Node {
    name: String,
    text: String,
    children: Vec<Node>,
}

impl Node {
    fn all<'a, 'n>(&'a self, name: &'n str) -> impl Iterator<Item = &'a Node> + use<'a, 'n> {
        self.children.iter().filter(move |c| c.name == name)
    }
    /// The children called `item` of the collection `list`.
    fn list<'a, 'n>(&'a self, list: &'n str, item: &'n str) -> impl Iterator<Item = &'a Node> + use<'a, 'n> {
        self.all(list).flat_map(move |l| l.all(item))
    }
    fn text(&self, name: &str) -> Option<&str> {
        self.children.iter().find(|c| c.name == name).map(|n| n.text.as_str())
    }
    fn num<T: std::str::FromStr>(&self, name: &str) -> Option<T> {
        self.text(name)?.trim().parse().ok()
    }
    fn yes(&self, name: &str) -> bool {
        self.text(name) == Some("1")
    }
    fn float(&self, name: &str) -> f64 {
        self.num(name).unwrap_or(0.0)
    }
    /// A task's cost; a manual one's is told by its parts alone.
    fn cost(&self) -> f64 {
        self.num("Cost").unwrap_or_else(|| self.float("ActualCost") + self.float("RemainingCost"))
    }
    /// A span in thousandths of a minute, as work is stored.
    fn work(&self, name: &str) -> f64 {
        // Whole milliseconds; well inside what an f64 holds exactly.
        self.text(name).and_then(duration_ms).map_or(0.0, |ms| ms as f64 / 60.0)
    }
    /// A span in tenths of a minute, as durations are stored.
    fn tenths(&self, name: &str) -> Option<u32> {
        self.text(name).and_then(duration_ms).and_then(|ms| u32::try_from(ms / 6000).ok())
    }
}

#[derive(Default)]
struct Tree(Vec<Node>);

impl Visitor for Tree {
    fn open(&mut self, path: &[String]) -> Result<(), ImportError> {
        self.0.push(Node { name: path.last().cloned().unwrap_or_default(), ..Node::default() });
        Ok(())
    }
    fn close(&mut self, _: &[String], text: &str) -> Result<(), ImportError> {
        if self.0.len() > 1
            && let Some(mut n) = self.0.pop()
        {
            if n.children.is_empty() {
                n.text = text.to_string();
            }
            if let Some(parent) = self.0.last_mut() {
                parent.children.push(n);
            }
        }
        Ok(())
    }
}

/// A record of a fixed size, filled field by field.
struct Record(Vec<u8>);

impl Record {
    fn new(size: usize) -> Record {
        Record(vec![0; size])
    }
    fn put(&mut self, at: usize, v: &[u8]) {
        self.0.iter_mut().skip(at).zip(v).for_each(|(b, v)| *b = *v);
    }
    fn u16(&mut self, at: usize, v: u16) {
        self.put(at, &v.to_le_bytes());
    }
    fn u32(&mut self, at: usize, v: u32) {
        self.put(at, &v.to_le_bytes());
    }
    fn f64(&mut self, at: usize, v: f64) {
        self.put(at, &v.to_le_bytes());
    }
    fn bit(&mut self, (at, bit): (usize, u8), on: bool) {
        if on && let Some(b) = self.0.get_mut(at) {
            *b |= 1 << bit;
        }
    }
}

/// Reads dates into their stored form, remembering one the format can't hold.
#[derive(Default)]
struct Dates {
    outside: bool,
}

impl Dates {
    /// `2027-01-04T08:00:00` as tenths of a minute since midnight and the day (1 is 1984-01-01).
    fn stamp(&mut self, text: Option<&str>) -> [u8; 4] {
        let Some(text) = text else { return NA };
        let (date, time) = text.split_once('T').unwrap_or((text, "00:00:00"));
        match day_number(date) {
            Some(day) => {
                // Midnight at the end of a day is the start of the next, as Project has it.
                let (day, time) = match clock(time) {
                    14_400.. => (day.saturating_add(1), 0),
                    t => (day, u16::try_from(t).unwrap_or(0)),
                };
                let [a, b] = time.to_le_bytes();
                let [c, d] = day.to_le_bytes();
                [a, b, c, d]
            }
            None => {
                self.outside = true;
                NA
            }
        }
    }
    /// A date whose day is what counts (a deadline, a constraint): never the next day's midnight.
    fn on_day(&mut self, text: Option<&str>) -> [u8; 4] {
        self.stamp(text.map(|t| t.replace("T24:00", "T23:59")).as_deref())
    }
    fn day(&mut self, text: Option<&str>) -> u16 {
        let [.., c, d] = self.stamp(text);
        u16::from_le_bytes([c, d])
    }
}

/// [`Dates::stamp`] as a number; none for one outside Project's bounds.
pub(crate) fn date_number(text: &str) -> Option<u32> {
    let mut dates = Dates::default();
    let stamp = dates.stamp(Some(text));
    (!dates.outside).then(|| u32::from_le_bytes(stamp))
}

/// The day number of `YYYY-MM-DD`, between Project's own bounds: 1984-01-01 to 2149-12-31.
fn day_number(date: &str) -> Option<u16> {
    let mut parts = date.split('-').map(|p| p.parse::<i64>().ok());
    let (y, m, d) = (parts.next()??, parts.next()??, parts.next()??);
    if !(1984..=2149).contains(&y) {
        return None;
    }
    // Howard Hinnant's days-from-civil, from 1983-12-31.
    let y0 = if m <= 2 { y - 1 } else { y };
    let era = y0.div_euclid(400);
    let yoe = y0 - era * 400;
    let doy = (153 * (if m > 2 { m - 3 } else { m + 9 }) + 2) / 5 + d - 1;
    let days = era * 146_097 + yoe * 365 + yoe / 4 - yoe / 100 + doy - 719_468;
    u16::try_from(days - 5112).ok()
}

/// `HH:MM:SS` in tenths of a minute.
fn clock(time: &str) -> u32 {
    let mut parts = time.split(':').map(|p| p.parse::<u32>().unwrap_or(0));
    let (h, m, s) = (parts.next().unwrap_or(0), parts.next().unwrap_or(0), parts.next().unwrap_or(0));
    (h * 600 + m * 10 + s / 6).min(14_400)
}

pub(super) fn utf16(s: &str) -> Vec<u8> {
    s.encode_utf16().chain([0]).flat_map(u16::to_le_bytes).collect()
}

pub(super) fn u32s(v: &[u32]) -> Vec<u8> {
    v.iter().flat_map(|x| x.to_le_bytes()).collect()
}

/// A GUID that is the same each time for the same thing: a version 8 (made up by its writer).
fn guid(table: u32, uid: u32) -> [u8; 16] {
    let mut g = [0u8; 16];
    let parts = [b"PCft".as_slice(), &table.to_be_bytes()[..2], &[0, 0x80, 0x80, 0, 0, 0], &uid.to_be_bytes()];
    g.iter_mut().zip(parts.concat()).for_each(|(g, v)| *g = v);
    g
}

/// The state of an index item whose record is an empty one: a row in use has 0.
const PLACEHOLDER: u32 = 4;

/// How a table's records are.
struct Shape {
    /// The size of its second record.
    second: usize,
    /// The empty 16-byte records a table starts with.
    placeholders: u32,
    /// Where a record keeps its Unique ID.
    uid_at: usize,
}

struct Row {
    fixed: Record,
    /// The first 8 bytes of its index items, then its flags where the format's description has them
    /// ([`layout::List::bits`] puts them where the file's own list does).
    meta: Record,
    meta2: Record,
    second: Record,
}

struct Table {
    shape: Shape,
    rows: Vec<Row>,
    var: Vec<(u32, u32, Vec<u8>)>,
}

impl Table {
    fn new(shape: Shape) -> Table {
        let mut t = Table { shape, rows: Vec::new(), var: Vec::new() };
        for n in 0..t.shape.placeholders {
            let mut r = t.row(16);
            r.fixed.put(0, &u32s(&[0xFFFF_0000 | n]));
            r.meta.u32(0, PLACEHOLDER);
            t.rows.push(r);
        }
        t
    }
    fn row(&self, size: usize) -> Row {
        let s = &self.shape;
        Row { fixed: Record::new(size), meta: Record::new(layout::FLAG_BYTES), meta2: Record::new(layout::FLAG_BYTES), second: Record::new(s.second) }
    }
    fn text(&mut self, uid: u32, field: u32, v: Option<&str>) {
        if let Some(v) = v.filter(|v| !v.is_empty()) {
            self.var.push((uid, field, utf16(v)));
        }
    }
    fn streams(mut self, name: &str, out: &mut Vec<(String, Vec<u8>)>) {
        const MAGIC: u32 = 0xFADF_ADBA;
        let len = |b: &[u8]| u32::try_from(b.len()).unwrap_or(u32::MAX);
        let (mut meta, mut data, mut meta2, mut data2) = (Vec::new(), Vec::new(), Vec::new(), Vec::new());
        let count = u32::try_from(self.rows.len()).unwrap_or(0);
        let mut values_of: HashMap<u32, u16> = HashMap::new();
        for (uid, ..) in &self.var {
            values_of.entry(*uid).and_modify(|n| *n = n.saturating_add(1)).or_insert(1);
        }
        let list = layout::List::of(name, &self.var.iter().map(|(_, field, _)| *field).collect());
        let held: HashSet<(u32, u32)> = self.var.iter().map(|(uid, field, _)| (*uid, *field)).collect();
        for (i, mut r) in (0u32..).zip(self.rows) {
            let empty = i < self.shape.placeholders;
            let uid = r.fixed.0.get(self.shape.uid_at..).and_then(|b| b.first_chunk()).map(|b| u32::from_le_bytes(*b));
            if !empty {
                // How many values of varying length the row has: without it, Project looks for none.
                r.meta.u16(2, uid.and_then(|u| values_of.get(&u)).copied().unwrap_or(0));
            }
            r.meta.u32(4, len(&data));
            r.meta2.u32(4, len(&data2));
            let has = |field: u32| uid.is_some_and(|uid| held.contains(&(uid, field)));
            let [first, second] = list.as_ref().map_or_else(Default::default, |l| l.bits(empty, [&r.meta.0, &r.meta2.0], &has));
            meta.extend(r.meta.0.into_iter().take(8).chain(first));
            meta2.extend(r.meta2.0.into_iter().take(8).chain(second));
            data.extend(r.fixed.0);
            data2.extend(r.second.0);
        }
        let (mut index, mut values) = (Vec::new(), Vec::new());
        let items = u32::try_from(self.var.len()).unwrap_or(0);
        // In order of Unique ID, then field.
        self.var.sort_by_key(|(uid, field, _)| (*uid, field & 0xFFFF));
        for (uid, field, v) in self.var {
            index.extend(u32s(&[uid, len(&values), field]));
            values.extend(len(&v).to_le_bytes());
            values.extend(v);
        }
        for (part, bytes) in [
            ("FixedMeta", [u32s(&[MAGIC, 4, count, len(&data)]), meta].concat()),
            ("FixedData", data),
            ("Fixed2Meta", [u32s(&[MAGIC, 4, count, len(&data2)]), meta2].concat()),
            ("Fixed2Data", data2),
            ("VarMeta", [u32s(&[MAGIC, 0, items, 0, 0, len(&values)]), index].concat()),
            ("Var2Data", values),
        ] {
            out.push((format!("   114/{name}/{part}"), bytes));
        }
    }
}

/// A property list; `true` marks a value of fixed size, whose size its entry repeats. Values pad to
/// an even length.
pub(super) fn props(entries: &[(u32, bool, Vec<u8>)]) -> Vec<u8> {
    let mut b = Vec::new();
    for (key, fixed, v) in entries {
        let len = u32::try_from(v.len()).unwrap_or(0);
        b.extend(u32s(&[len, *key, if *fixed { len } else { 0 }]));
        b.extend(v);
        b.resize(b.len().next_multiple_of(2), 0);
    }
    let total = u32::try_from(b.len() + 12).unwrap_or(0);
    [u32s(&[total, total, 0x0001_0000, u32::try_from(entries.len()).unwrap_or(0)]), b].concat()
}

/// The `.mpp` file of a project's Microsoft Project XML.
/// `length`: the whole project's working minutes, which the XML hasn't.
/// `stops`: where the work done on each task under way ends, and where the rest starts.
pub(crate) fn write(
    mspdi: &str,
    length: i64,
    uneven: &Uneven,
    stops: &Stops,
    own: &OwnDates,
    linked: &Linked,
    (fields, saved, own_costs): (&Fields, &SavedBudgets, &OwnCosts),
) -> Result<Vec<u8>, ExportError> {
    let mut tree = Tree::default();
    xml::walk(mspdi, &mut tree).map_err(|e| ExportError::Mpp(e.to_string()))?;
    let mut root = tree.0.pop().unwrap_or_default();
    let mut budgets = take_budgets(&mut root);
    // One a baseline saved is on the project too, when nothing is budgeted now.
    for r in saved.keys() {
        budgets.entry(*r).or_default();
    }
    let mut dates = Dates::default();
    let mut out = Vec::new();
    let calendars = calendar_uids(&root);
    tasks(&root, length, (uneven, &budgets, saved), (stops, linked), &mut dates, &mut out);
    definitions_of(&root, TASK, "TBkndTask", &fields.ids, &mut out);
    links(&root).streams("TBkndCons", &mut out);
    resources(&root, &calendars, (&budgets, saved), &mut dates).streams("TBkndRsc", &mut out);
    definitions_of(&root, RESOURCE, "TBkndRsc", &fields.ids, &mut out);
    assignments(&root, (uneven, &budgets, saved), (stops, own), (own_costs, linked), &mut dates).streams("TBkndAssn", &mut out);
    calendar_table(&root, &calendars, &mut dates).streams("TBkndCal", &mut out);
    let mut settings = project(&root, &mut dates);
    if !linked.plans.is_empty() {
        let table = linked.table().ok_or_else(|| ExportError::Mpp("links to more tasks of other plans than a file holds".into()))?;
        let count = |n: usize| u32s(&[u32::try_from(n).unwrap_or(0)]);
        let inserted = linked.inserted.len();
        for entry in [
            (0x0240_0084, true, count(inserted)),
            (0x0240_00A2, false, table),
            (0x0240_00A4, true, count(linked.plans.len().saturating_sub(inserted))),
        ] {
            let at = settings.iter().position(|e| e.0 > entry.0).unwrap_or(settings.len());
            settings.insert(at, entry);
        }
    }
    let codes = codes(&root, &mut dates, &mut out);
    if let Some(rules) = list_rules(&root) {
        let at = settings.iter().position(|e| e.0 > super::lists::RULES).unwrap_or(settings.len());
        settings.insert(at, (super::lists::RULES, false, rules));
    }
    for (key, rules) in [super::lists::WBS, super::lists::WBS_PREFIX].into_iter().zip(wbs_rules(&root).into_iter().flatten()) {
        let at = settings.iter().position(|e| e.0 > key).unwrap_or(settings.len());
        settings.insert(at, (key, false, rules));
    }
    if !fields.ids.is_empty() {
        for (key, inline, value) in [(super::fields::FIELDS, false, fields.block.clone()), (super::fields::ANY, true, vec![1, 0])] {
            settings.retain(|e| e.0 != key);
            let at = settings.iter().position(|e| e.0 > key).unwrap_or(settings.len());
            settings.insert(at, (key, inline, value));
        }
    }
    if !codes.is_empty() {
        settings.iter_mut().filter(|e| e.0 == TABLES).for_each(|e| e.2 = utf16(&format!("{TABLE_NAMES},TBkndOutlCode")));
    }
    settings.extend(layout::entries(&out));
    out.extend(layout::empty_streams(&out));
    out.extend([("Props14".to_string(), props(&[])), ("   114/Props".to_string(), props(&settings))]);
    out.push(("\u{1}CompObj".to_string(), layout::document_type(CLASS)));
    out.extend(layout::summary(&|name| root.text(name).unwrap_or("")));
    if dates.outside {
        return Err(ExportError::DatesOutside);
    }
    Ok(container::write(CLASS, out, &[layout::MACROS]))
}

/// The project's settings.
fn project(root: &Node, dates: &mut Dates) -> Vec<(u32, bool, Vec<u8>)> {
    let calendar =
        root.list("Calendars", "Calendar").find(|c| c.text("UID") == root.text("CalendarUID")).and_then(|c| c.text("Name")).unwrap_or("Standard");
    let short = |key: u32, v: u16| (key, true, v.to_le_bytes().to_vec());
    let named = |key: u32, name: &str, default: u16| short(key, root.num(name).unwrap_or(default));
    let long = |key: u32, name: &str, default: i32| (key, true, root.num(name).unwrap_or(default).to_le_bytes().to_vec());
    let mut date = |key: u32, name: &str| (key, true, dates.on_day(root.text(name)).to_vec());
    let text = |key: u32, v: &str| (key, false, utf16(v));
    let flag = |key: u32, name: &str| short(key, u16::from(root.yes(name)));
    let rate = |key: u32, name: &str| (key, true, root.float(name).to_le_bytes().to_vec());
    let slack = root.num::<i32>("CriticalSlackLimit").unwrap_or(0);
    // Baseline is 1, and Baseline 1 to 10 are 12 to 21.
    let earned = root.num::<u16>("BaselineForEarnedValue").unwrap_or(0).saturating_add(11);
    // Only when chosen: a file without them has Project's own defaults.
    let chosen = [
        (root.yes("Autolink"), flag(0x0240_001B, "Autolink")),
        (root.yes("FiscalYearStart"), flag(0x0240_0041, "FiscalYearStart")),
        (root.yes("MultipleCriticalPaths"), flag(0x0240_0039, "MultipleCriticalPaths")),
        (root.text("DefaultTaskEVMethod") == Some("1"), short(0x0240_13A9, 1)),
        (root.float("DefaultStandardRate") > 0.0, rate(0x0240_001F, "DefaultStandardRate")),
        (root.float("DefaultOvertimeRate") > 0.0, rate(0x0240_0020, "DefaultOvertimeRate")),
        (root.yes("MoveCompletedEndsBack"), short(0x0240_13A0, 1)),
        (root.yes("MoveRemainingStartsBack"), short(0x0240_13A1, 1)),
        (root.yes("MoveRemainingStartsForward"), short(0x0240_13A2, 1)),
        (root.yes("MoveCompletedEndsForward"), short(0x0240_13A3, 1)),
        (earned > 11, short(0x0240_13AE, earned)),
    ];
    let mut out = vec![
        date(0x0240_0002, "StartDate"),
        date(0x0240_0003, "FinishDate"),
        short(0x0240_0004, u16::from(root.text("ScheduleFromStart") != Some("0"))),
        date(0x0240_0006, "StartDate"),
        text(0x0240_0008, root.text("Title").unwrap_or("")),
        text(0x0240_000E, calendar),
        text(0x0240_0010, root.text("CurrencySymbol").unwrap_or("")),
        named(0x0240_0011, "CurrencySymbolPosition", 0),
        named(0x0240_0012, "CurrencyDigits", 2),
        (0x0240_0014, true, slack.to_le_bytes().to_vec()),
        named(0x0240_0015, "DurationFormat", 7),
        // Minutes to months are 1 to 5 here, as in the XML: 2 is hours.
        named(0x0240_0016, "WorkFormat", 2),
        named(0x0240_0017, "NewTaskStartDate", 0),
        named(0x0240_001A, "SplitsInProgressTasks", 1),
        short(0x0240_001C, 4800),
        long(0x0240_001D, "MinutesPerDay", 480),
        long(0x0240_001E, "MinutesPerWeek", 2400),
        short(0x0240_0021, 10_200),
        named(0x0240_0025, "WeekStartDay", 1),
        named(0x0240_002C, "FYStartDate", 1),
        named(0x0240_0031, "DefaultTaskType", 0),
        named(0x0240_0032, "NewTasksEffortDriven", 0),
        named(0x0240_003A, "HonorConstraints", 0),
        named(0x0240_0042, "EditableActualCosts", 0),
        named(0x0240_0043, "SpreadPercentComplete", 0),
        named(0x0240_0044, "SpreadActualCost", 0),
        date(0x0240_0045, "StatusDate"),
        named(0x0240_0047, "DefaultFixedCostAccrual", 3),
        flag(0x0240_138A, "NewTasksEstimated"),
        named(0x0240_138F, "DaysPerMonth", 20),
        text(0x0240_13BB, root.text("CurrencyCode").unwrap_or("")),
        named(0x0240_13C8, "NewTasksAreManual", 0),
        text(TABLES, TABLE_NAMES),
    ];
    for (_, entry) in chosen.into_iter().filter(|(on, _)| *on) {
        let at = out.iter().position(|e| e.0 > entry.0).unwrap_or(out.len());
        out.insert(at, entry);
    }
    out
}

/// Work, actual work and actual cost of a task's work assignments, rolled up to its summaries.
fn work_by_task(root: &Node, tasks: &[&Node]) -> Vec<(f64, f64)> {
    let staff: HashSet<&str> = root
        .list("Resources", "Resource")
        .filter(|r| r.text("Type") == Some("1") && !r.yes("IsCostResource"))
        .filter_map(|r| r.text("UID"))
        .collect();
    let mut own: HashMap<&str, (f64, f64)> = HashMap::new();
    for a in root.list("Assignments", "Assignment").filter(|a| a.text("ResourceUID").is_some_and(|r| staff.contains(r))) {
        let sum = own.entry(a.text("TaskUID").unwrap_or("")).or_default();
        sum.0 += a.work("Work");
        sum.1 += a.work("ActualWork");
    }
    let mut out: Vec<(f64, f64)> = tasks.iter().map(|t| t.text("UID").and_then(|u| own.get(u)).copied().unwrap_or_default()).collect();
    // The rows above that are still open, by outline level.
    let mut open: Vec<(u32, usize)> = Vec::new();
    for (row, t) in tasks.iter().enumerate() {
        let level = t.num("OutlineLevel").unwrap_or(1);
        while open.last().is_some_and(|(l, _)| *l >= level) {
            open.pop();
        }
        let mine = t.text("UID").and_then(|u| own.get(u)).copied().unwrap_or_default();
        for (_, above) in &open {
            if let Some(sum) = out.get_mut(*above) {
                sum.0 += mine.0;
                sum.1 += mine.1;
            }
        }
        open.push((level, row));
    }
    out
}

/// The tasks here that are other plans'.
#[derive(Default)]
pub(crate) struct Linked {
    /// Those plans' files, with their folders when they are known.
    pub plans: Vec<String>,
    /// By Unique ID, which of the plans each is of, and its Unique ID there.
    pub tasks: BTreeMap<u32, (u32, u32)>,
    /// The tasks here they follow.
    pub before: HashSet<u32>,
    /// By Unique ID, the rows that are plans inserted here without their tasks, and which each is.
    pub inserted: BTreeMap<u32, u32>,
}

/// Unique IDs there have room for this many; the plan's number is above them, from 2.
pub(crate) const THEIRS: u32 = 0x40_0000;
/// Most plans linked to: the places in the table, two numbers of 16 bits, have room for no more.
pub(crate) const MAX_PLANS: usize = 100;

impl Linked {
    /// The plans linked to: how many, and of each what it is, the tasks here, and its file's place
    /// twice, whole and beside this one. None if the places run out of room.
    fn table(&self) -> Option<Vec<u8>> {
        let mut data = vec![(0u32, u32s(&[u32::try_from(self.plans.len()).ok()?]))];
        for (n, path) in (0u32..).zip(&self.plans) {
            let tasks: Vec<u32> = self.tasks.iter().filter(|(_, (plan, _))| *plan == n).map(|(uid, _)| *uid).collect();
            let row = self.inserted.iter().find(|(_, plan)| **plan == n).map(|(uid, _)| *uid);
            let at = n * 0x40;
            let (kind, rows) = row.map_or((0x0008_0008, (at + 0x18, u32s(&tasks))), |uid| (0x0001_0001, (at + 0x10, u32s(&[uid, 0]))));
            data.extend([
                (at + 0x08, [vec![0; 16], u32s(&[kind])].concat()),
                rows,
                (at + 0x20, moniker(0, path, true)),
                (at + 0x38, moniker(1, crate::model::file_name(path), false)),
            ]);
        }
        let mut at = 8 + 4 * data.len();
        let mut ends = Vec::new();
        for (key, part) in &data {
            ends.push(u32::from(u16::try_from(at).ok()?) | key << 16);
            at += part.len();
        }
        let head = [u32::try_from(at).ok()?, u32::try_from(data.len()).ok()?];
        Some([u32s(&head), u32s(&ends), data.into_iter().flat_map(|(_, part)| part).collect()].concat())
    }
}

/// A file moniker ([MS-OSHARED] 2.3.7.8).
fn moniker(up: u16, path: &str, unicode: bool) -> Vec<u8> {
    let mut b = super::xml_out::FILE_MONIKER.to_vec();
    let ansi: Vec<u8> = path.chars().map(|c| u8::try_from(c).unwrap_or(b'_')).chain([0]).collect();
    b.extend(up.to_le_bytes());
    b.extend(u32s(&[u32::try_from(ansi.len()).unwrap_or(0)]));
    b.extend(ansi);
    b.extend([0xFF, 0xFF, 0xAD, 0xDE]);
    b.extend([0; 20]);
    let wide: Vec<u8> = if unicode { path.encode_utf16().flat_map(u16::to_le_bytes).collect() } else { Vec::new() };
    let size = u32::try_from(wide.len()).unwrap_or(0);
    b.extend(u32s(&[if unicode { size + 6 } else { 0 }]));
    if unicode {
        b.extend(u32s(&[size]));
        b.extend([3, 0]);
        b.extend(wide);
    }
    b
}

/// By the resource's Unique ID, the budget work and cost on the project as a whole.
type Budgets = BTreeMap<u32, (f64, f64)>;

/// The whole of something, and what of it each day has when that is known.
type ByDay = (f64, BTreeMap<crate::model::Date, f64>);

/// A budget as a baseline saved it, in the file's own units.
#[derive(Default)]
pub(crate) struct SavedBudget {
    pub slot: u8,
    pub work: ByDay,
    pub cost: ByDay,
}

/// By the resource's Unique ID, its budget as each baseline saved it.
pub(crate) type SavedBudgets = BTreeMap<u32, Vec<SavedBudget>>;

/// Writes saved budgets on `uid`: from the field `first`, `step` further on for each baseline, are its
/// work, its cost, the work by day and the cost by day.
fn put_saved<'a>(table: &mut Table, (uid, first, step): (u32, u32, u32), saved: impl IntoIterator<Item = &'a SavedBudget>) {
    for b in saved {
        let at = first + step * u32::from(b.slot);
        table.var.push((uid, at, b.work.0.to_le_bytes().to_vec()));
        table.var.push((uid, at + 1, b.cost.0.to_le_bytes().to_vec()));
        table.var.extend(work_curve(&b.work.1).map(|b| (uid, at + 2, b)));
        table.var.extend(day_curve(&b.cost.1).map(|b| (uid, at + 3, b)));
    }
}

/// Work by day as a baseline keeps it: all of it and its working time, then rows of when a stretch
/// starts, the work up to its end, its working time, and whether nothing is done in it.
fn work_curve(days: &BTreeMap<crate::model::Date, f64>) -> Option<Vec<u8>> {
    // lean: eight hours for any day; the day's own once Project is seen to go by it.
    const DAY: u32 = 4_800;
    let rows = stretches(&whole_days(days));
    let count = u16::try_from(rows.len() + 1).ok().filter(|n| *n > 1)?;
    let long = |gap: u32| if gap == 0 { DAY } else { 0 };
    let all: u32 = rows.iter().map(|r| long(r.1)).sum();
    let mut b = [count.to_le_bytes(), [0x10, 0]].concat();
    b.extend(u32s(&[0x1C]));
    b.extend(rows.last()?.2.to_le_bytes());
    b.extend(u32s(&[0, all, 0]));
    b.extend(NO_AMOUNT);
    b.extend(u32s(&[0, 1]));
    for (at, gap, so_far) in rows {
        b.extend(at.to_le_bytes());
        b.extend(so_far.to_le_bytes());
        b.extend(u32s(&[long(gap), gap]));
    }
    b.extend(LIST_END.to_le_bytes());
    Some(b)
}

/// By Unique ID, what a task without resources cost each day.
pub(crate) type OwnCosts = BTreeMap<u32, BTreeMap<crate::model::Date, f64>>;

/// [`cost_curve`] of whole days.
fn day_curve(days: &BTreeMap<crate::model::Date, f64>) -> Option<Vec<u8>> {
    cost_curve(&whole_days(days))
}

/// Days from midnight to midnight, in tenths of a minute.
fn whole_days(days: &BTreeMap<crate::model::Date, f64>) -> Vec<(u32, u32, f64)> {
    let day = |d: &crate::model::Date| tenths_from(&format!("{d}T00:00:00"));
    days.iter().map(|(d, n)| (day(d), day(d).saturating_add(14_400), *n)).collect()
}

/// Takes the project's own row, there for the budgets on it, out of the tasks, and those of the
/// assignments: a `.mpp` has the row in any case.
fn take_budgets(root: &mut Node) -> Budgets {
    let mut out = Budgets::new();
    for list in &mut root.children {
        let own = |n: &Node, key: &str| n.text(key) == Some("0");
        match list.name.as_str() {
            "Tasks" => list.children.retain(|t| !own(t, "UID")),
            "Assignments" => list.children.retain(|a| {
                let mine = own(a, "TaskUID");
                if let Some(resource) = a.num("ResourceUID").filter(|_| mine) {
                    out.insert(resource, (a.work("BudgetWork"), a.float("BudgetCost")));
                }
                !mine
            }),
            _ => {}
        }
    }
    out
}

/// By Unique ID, the tasks whose work stops and goes on again, that of all the resources on it; with
/// the tenths of a minute their duration counts that Project's doesn't: days one resource, the only
/// one, was typed no work on once work had begun: before, they are breaks of the task's.
fn split_tasks(root: &Node, uneven: &Uneven) -> HashMap<u32, u32> {
    let workers: HashSet<&str> = root.list("Resources", "Resource").filter(|r| r.text("Type") == Some("1")).filter_map(|r| r.text("UID")).collect();
    let mut out: HashMap<u32, Option<u32>> = HashMap::new();
    for a in root.list("Assignments", "Assignment").filter(|a| a.text("ResourceUID").is_some_and(|r| workers.contains(r))) {
        let Some(key) = a.num("TaskUID").zip(a.num("ResourceUID")) else { continue };
        // All at one rate but for the gap, it would come back as a split of the task: the gap stays in.
        let typed = |s: &Spread| s.left.iter().filter(|p| s.under_way && s.contour == TYPED && s.varies() && p.1 == 0.0).map(|p| p.0).sum::<i64>();
        let idle = uneven.get(&key).filter(|s| s.has_gap()).and_then(|s| u32::try_from(typed(s)).ok());
        // Of several, days typed alike on all of them stay in the duration.
        out.entry(key.0).and_modify(|x| *x = x.and(idle).map(|_| 0)).or_insert(idle);
    }
    out.into_iter().filter_map(|(task, idle)| Some((task, idle?))).collect()
}

fn tasks(
    root: &Node,
    length: i64,
    (uneven, budgets, saved): (&Uneven, &Budgets, &SavedBudgets),
    (stops, linked): (&Stops, &Linked),
    dates: &mut Dates,
    out: &mut Vec<(String, Vec<u8>)>,
) {
    let mut table = Table::new(Shape { second: 64, placeholders: 3, uid_at: 4 });
    let tasks: Vec<&Node> = root.list("Tasks", "Task").collect();
    let work = work_by_task(root, &tasks);
    let listed = listed_values(root);
    let worked = worked_tasks(root);
    let above = above(&tasks, &worked);
    let split = split_tasks(root, uneven);
    let overtime = overtime_by_task(root, &tasks);

    for (uid, part) in last_parts(&tasks) {
        table.text(uid, super::lists::WBS_LAST, Some(part));
    }

    // Row 0 is the project itself, a fixed-duration summary of everything.
    let top = |f: &dyn Fn(&(&&Node, &(f64, f64))) -> f64| -> f64 {
        tasks.iter().zip(&work).filter(|(t, _)| t.num::<u32>("OutlineLevel").unwrap_or(1) <= 1).map(|p| f(&p)).sum()
    };
    let mut r = table.row(202);
    let total = (top(&|(_, w)| w.0), top(&|(_, w)| w.1));
    let cost = (top(&|(t, _)| t.cost()), top(&|(t, _)| t.float("ActualCost")));
    amounts(&mut r.fixed, total, cost, 0.0);
    r.fixed.u16(0x4E, 500);
    let (start, finish) = (dates.stamp(root.text("StartDate")), dates.stamp(root.text("FinishDate").or_else(|| root.text("StartDate"))));
    let length = u32::try_from(length.saturating_mul(10)).unwrap_or(0);
    span(&mut r.fixed, [start, finish], [0, length, length], [NA; 2]);
    r.fixed.u16(0x8C, 1);
    r.fixed.u16(0xA4, 7);
    for flag in [(0x0C, 3), (0x10, 1), (0x10, 2)] {
        r.meta.bit(flag, true);
    }
    r.second.u16(0x3E, 7);
    r.meta.bit((0x10, 4), !worked.is_empty());
    finish_task(&mut table, r, 0, 0, None, None, true, None, [NA; 3], overtime.get(&0).copied().unwrap_or(0.0));
    table.text(0, TASK | 0x0E, root.text("Title"));
    if !budgets.is_empty() {
        let sum = budgets.values().fold((0.0, 0.0), |a, b| (a.0 + b.0, a.1 + b.1));
        for (field, v) in [(0x493, sum.0), (0x494, sum.1)] {
            table.var.push((0, TASK | field, v.to_le_bytes().to_vec()));
        }
    }
    let mut all: BTreeMap<u8, SavedBudget> = BTreeMap::new();
    for b in saved.values().flatten() {
        let sum = all.entry(b.slot).or_insert_with(|| SavedBudget { slot: b.slot, ..Default::default() });
        for (sum, one) in [(&mut sum.work, &b.work), (&mut sum.cost, &b.cost)] {
            sum.0 += one.0;
            one.1.iter().for_each(|(d, n)| *sum.1.entry(*d).or_default() += n);
        }
    }
    // By day only when all that is in it is.
    let whole = |s: &ByDay| (s.1.values().sum::<f64>() - s.0).abs() <= 0.5;
    all.values_mut().flat_map(|s| [&mut s.work, &mut s.cost]).filter(|s| !whole(s)).for_each(|s| s.1.clear());
    put_saved(&mut table, (0, TASK | 0x498, 7), all.values());

    let mut open: Vec<(u32, u32)> = Vec::new();
    for (t, w) in tasks.iter().zip(&work) {
        let (uid, id) = (t.num("UID").unwrap_or(0), t.num("ID").unwrap_or(0));
        let mut r = table.row(202);
        // Another plan's task has work, or Project would take it for a milestone; none here has it.
        let theirs = linked.tasks.get(&uid);
        let inserted = linked.inserted.get(&uid);
        let w = &theirs.map_or(*w, |_| (f64::from(t.tenths("Duration").unwrap_or(0)) * 100.0, 0.0));
        r.meta.bit((0x0F, 6), theirs.is_some());
        amounts(&mut r.fixed, *w, (t.cost(), t.float("ActualCost")), t.float("FixedCost"));
        r.fixed.u16(0x40, t.num("ConstraintType").unwrap_or(0));
        // A finish at the day's end stays on its day; a start then is the next day's midnight.
        let at = t.text("ConstraintDate");
        let begins = matches!(t.num("ConstraintType"), Some(2 | 4 | 5));
        r.fixed.put(0x42, &if begins { dates.stamp(at) } else { dates.on_day(at) });
        // Project counts a leveling delay in elapsed time: a working day of it is a day.
        let per_day = root.num::<i64>("MinutesPerDay").unwrap_or(480).max(1);
        let delay = t.num::<i64>("LevelingDelay").unwrap_or(0).saturating_mul(1440) / per_day;
        r.fixed.u32(0x46, u32::try_from(delay).unwrap_or(0));
        let slack = t.num::<i32>("TotalSlack").unwrap_or(0).to_le_bytes();
        for at in [0x4A, 0xBA, 0xBE] {
            r.fixed.put(at, &slack);
        }
        r.fixed.u16(0x4E, t.num("Priority").unwrap_or(500));
        r.fixed.u16(0x5C, t.num("PercentComplete").unwrap_or(0));
        if w.0 > 0.0 {
            // A share between 0 and 100.
            r.fixed.u16(0x5E, (w.1 / w.0 * 100.0).clamp(0.0, 100.0) as u16);
        }
        let ends = [dates.stamp(t.text("Start")), dates.stamp(t.text("Finish"))];
        let mut spans = ["ActualDuration", "Duration", "RemainingDuration"].map(|n| t.tenths(n).unwrap_or(0));
        for length in spans.iter_mut().skip(1) {
            *length = length.saturating_sub(split.get(&uid).copied().unwrap_or(0));
        }
        let actual = [dates.stamp(t.text("ActualStart")), dates.stamp(t.text("ActualFinish"))];
        span(&mut r.fixed, ends, spans, actual);
        r.fixed.u16(0x8C, t.num("Type").unwrap_or(0));
        r.fixed.u16(0xA6, t.num("FixedCostAccrual").unwrap_or(3));
        r.fixed.u16(0xA4, t.num("DurationFormat").unwrap_or(7));
        r.fixed.put(0xB6, &dates.on_day(t.text("Deadline")));
        let level = t.num("OutlineLevel").unwrap_or(1);
        r.fixed.u16(0xAC, level);
        // The format of a typed duration, which every task has.
        r.second.u16(0x3E, if t.yes("Manual") { t.num("DurationFormat").unwrap_or(7) } else { 7 });
        for (flag, name) in [
            ((0x09, 6), "Critical"),
            ((0x0A, 1), "Milestone"),
            ((0x0C, 3), "Summary"),
            ((0x0C, 7), "HideBar"),
            ((0x0D, 3), "EffortDriven"),
            ((0x11, 5), "IgnoreResourceCalendar"),
        ] {
            r.meta.bit(flag, t.yes(name));
        }
        // Leveling may split it and move its assignments one by one, unless it says not.
        r.meta.bit((0x10, 1), t.text("LevelingCanSplit") != Some("0"));
        r.meta.bit((0x10, 2), t.text("LevelAssignments") != Some("0"));
        let level = u32::from(level);
        while open.last().is_some_and(|(l, _)| *l >= level) {
            open.pop();
        }
        let parent = open.last().map(|(_, uid)| *uid);
        open.push((level, uid));
        r.meta.bit((0x10, 7), worked.contains(&uid));
        if split.contains_key(&uid) {
            r.meta.bit((0x12, 5), true);
            // Project has its fixed cost here too, then.
            r.fixed.f64(0x9A, t.float("FixedCost"));
        }
        r.meta.bit((0x10, 4), worked.contains(&uid) || above.contains(&uid));
        if let Some(plan) = inserted {
            // A summary, of tasks that are in its own file.
            for flag in [(0x0C, 2), (0x0C, 3), (0x0D, 2), (0x0F, 1), (0x10, 4), (0x11, 0), (0x12, 5)] {
                r.meta.bit(flag, true);
            }
            let [start, finish] = ends;
            let nothing = [NO_AMOUNT.as_slice(), NO_AMOUNT.as_slice(), &[0; 8]].concat();
            for (field, v) in [
                (0x7C, u32s(&[4800, 7, 0])),
                (0x175, nothing),
                (0x188, start.to_vec()),
                (0x189, finish.to_vec()),
                (0x1CA, u32s(&[(plan + 2) * THEIRS])),
            ] {
                table.var.push((uid, TASK | field, v));
            }
        }
        // Work under way stops, and resumes, where what is done of it ends; a summary at its start.
        let [begun, _] = actual;
        let stop = match stops.get(&uid) {
            _ if inserted.is_some() => [NA, NA, dates.stamp(t.text("Start"))],
            _ if begun == NA => [NA; 3],
            Some((stop, resume)) if !t.yes("Summary") => [dates.stamp(Some(&date_time(*resume))), dates.stamp(Some(&date_time(*stop))), begun],
            _ => [begun, begun, if t.yes("Summary") { NA } else { begun }],
        };
        let calendar = t.num::<u32>("CalendarUID");
        let manual = (t.yes("Manual") && theirs.is_none() && inserted.is_none()).then(|| {
            let length = t.tenths("ManualDuration").map_or(NA, u32::to_le_bytes);
            [dates.stamp(t.text("ManualStart")), dates.stamp(t.text("ManualFinish")), length]
        });
        for a in t.all("ExtendedAttribute").filter(|a| a.text("Value") == Some("1")) {
            if let Some((_, byte, bit)) = FLAGS.iter().find(|(n, _, _)| a.num("FieldID") == Some(TASK | n)) {
                r.meta.bit((*byte, *bit), true);
            }
        }
        let extra = overtime.get(&uid).copied().unwrap_or(0.0);
        finish_task(&mut table, r, uid, id, parent, calendar, t.text("Active") != Some("0"), manual, stop, extra);
        if let Some(c) = calendar {
            table.var.push((uid, TASK | 0x0478, guid(CALENDAR, c).to_vec()));
        }
        if let Some((plan, theirs)) = theirs {
            // lean: the second is its row there, which isn't known here; Project looks it up by the Unique ID.
            table.var.push((uid, TASK | 0xF2, u32s(&[theirs | ((plan + 2) * THEIRS)])));
            table.var.push((uid, TASK | 0xFF, u32s(&[*theirs])));
        }
        let after = |p: &Node| p.num("PredecessorUID").is_some_and(|u| linked.tasks.contains_key(&u));
        if theirs.is_some() || linked.before.contains(&uid) || t.all("PredecessorLink").any(after) {
            table.var.push((uid, TASK | 0xF4, u32s(&[1])));
        }
        table.text(uid, TASK | 0x0E, t.text("Name"));
        // By a definition a code is its own part, and Project puts it together; else it is whole.
        let part = t.text("WBSLevel");
        table.text(
            uid,
            if part.is_some() { super::lists::WBS_PART } else { TASK | 0x10 },
            part.or_else(|| t.text("WBS").filter(|_| inserted.is_none())),
        );
        if let Some(notes) = t.text("Notes") {
            table.var.push((uid, TASK | 0x0F, rtf(notes)));
        }
        if let Some(contact) = t.text("Contact") {
            table.var.push((uid, TASK | 0x70, utf16(contact)));
        }
        if let Some(percent) = t.num::<u16>("PhysicalPercentComplete").filter(|p| *p > 0) {
            table.var.push((uid, TASK | 0x045F, percent.to_le_bytes().to_vec()));
        }
        // A summary without one has the project's.
        let method = t.num::<u16>("EarnedValueMethod").unwrap_or(0);
        if method > 0 || (t.yes("Summary") && root.text("DefaultTaskEVMethod") == Some("1")) {
            table.var.push((uid, TASK | 0x0462, method.to_le_bytes().to_vec()));
        }
        if let Some(link) = hyperlink(t) {
            table.var.push((uid, TASK | 0xD7, link));
        }
        custom_values(&mut table, dates, uid, t, &listed);
        for b in t.all("Baseline") {
            let [start, finish, cost, work, duration, format] = super::xml_out::baseline_fields(b.num("Number").unwrap_or(0));
            for (field, v) in [
                (start, dates.stamp(b.text("Start")).to_vec()),
                (finish, dates.stamp(b.text("Finish")).to_vec()),
                (cost, b.float("Cost").to_le_bytes().to_vec()),
                (work, b.work("Work").to_le_bytes().to_vec()),
                (duration, b.tenths("Duration").unwrap_or(0).to_le_bytes().to_vec()),
                (format, b.num::<u16>("DurationFormat").unwrap_or(7).to_le_bytes().to_vec()),
            ] {
                table.var.push((uid, TASK | field, v));
            }
        }
    }
    table.streams("TBkndTask", out);
}

/// Under each summary task, and the project itself (0), the last part of a WBS code given.
fn last_parts<'a>(tasks: &[&'a Node]) -> std::collections::BTreeMap<u32, &'a str> {
    let (mut open, mut out) = (Vec::<(u32, u32)>::new(), std::collections::BTreeMap::new());
    for t in tasks {
        let (level, uid) = (t.num("OutlineLevel").unwrap_or(1), t.num("UID").unwrap_or(0));
        while open.last().is_some_and(|(l, _)| *l >= level) {
            open.pop();
        }
        if let Some(part) = t.text("WBSLevel") {
            out.insert(open.last().map_or(0, |(_, uid)| *uid), part);
        }
        open.push((level, uid));
    }
    out
}

/// The definitions of a table's custom fields that have a name or a list, if any.
fn definitions_of(root: &Node, table: u32, name: &str, set: &[u32], out: &mut Vec<(String, Vec<u8>)>) {
    let its = |d: &&Node| {
        let id = d.num::<u32>("FieldID").unwrap_or(0);
        id & 0xFFFF_0000 == table && (d.text("Alias").is_some() || d.text("Ltuid").is_some() || set.contains(&id))
    };
    let mut named: Vec<&Node> = root.list("ExtendedAttributes", "ExtendedAttribute").filter(its).collect();
    // Microsoft Project finds none of the names when they are out of order.
    named.sort_by_key(|f| f.num::<u32>("FieldID"));
    if !named.is_empty() {
        out.push((format!("   114/{name}/Props"), props(&[(0x0440_0001, false, definitions(&named))])));
    }
}

/// The number of each value of the outline codes' lists, by its GUID.
fn listed_values(root: &Node) -> HashMap<&str, u32> {
    let values = root.list("OutlineCodes", "OutlineCode").flat_map(|l| l.list("Values", "Value"));
    values.filter_map(|v| Some((v.text("FieldGUID")?, v.num("ValueID")?))).collect()
}

/// A task's or resource's custom fields but its flags, each as its kind is stored.
fn custom_values(table: &mut Table, dates: &mut Dates, uid: u32, n: &Node, listed: &HashMap<&str, u32>) {
    for a in n.all("ExtendedAttribute") {
        let Some((id, (_, field))) = a.num::<u32>("FieldID").and_then(|id| Some((id, field_of(i64::from(id))?))) else { continue };
        // By the listed value it is, as one picked from the list in Project: its number and its GUID.
        // A code's is beside the code's own field.
        let code = field.kind() == FieldKind::OutlineCode;
        if let Some((number, value)) = a.text("ValueGUID").and_then(|v| Some((listed.get(v)?, guid_bytes(v)?))) {
            table.var.push((uid, id + u32::from(code), [&[1, 7][..], &number.to_le_bytes(), &value, &[0; 4]].concat()));
            continue;
        }
        let bytes = match field.kind() {
            FieldKind::Text => {
                table.text(uid, id, a.text("Value"));
                continue;
            }
            FieldKind::Flag | FieldKind::OutlineCode => continue,
            FieldKind::Number | FieldKind::Cost => a.float("Value").to_le_bytes().to_vec(),
            FieldKind::Duration => a.tenths("Value").unwrap_or(0).to_le_bytes().to_vec(),
            FieldKind::Date | FieldKind::Start | FieldKind::Finish => dates.stamp(a.text("Value")).to_vec(),
        };
        table.var.push((uid, id, bytes));
    }
}

/// A note as RTF: plain text, characters outside ASCII as UTF-16 units.
fn rtf(text: &str) -> Vec<u8> {
    let mut out = String::from("{\\rtf1\\ansi ");
    for c in text.chars() {
        match c {
            '\\' | '{' | '}' => out.extend(['\\', c]),
            '\n' => out.push_str("\\par "),
            '\t' => out.push_str("\\tab "),
            c if c.is_ascii() => out.push(c),
            c => {
                for unit in c.encode_utf16(&mut [0; 2]) {
                    out.push_str(&format!("\\u{}?", i32::from(*unit) - if *unit >= 0x8000 { 0x1_0000 } else { 0 }));
                }
            }
        }
    }
    out.push_str("}\0");
    out.into_bytes()
}

/// A hyperlink blob, as [`super::xml_out`] reads it: its size and how many parts, then the text,
/// address, sub-address and screen tip. Project shows none without the first two.
fn hyperlink(t: &Node) -> Option<Vec<u8>> {
    let parts = ["Hyperlink", "HyperlinkAddress", "HyperlinkSubAddress", ""].map(|n| t.text(n).unwrap_or(""));
    if parts.iter().all(|p| p.is_empty()) {
        return None;
    }
    let size = 0x0C + parts.iter().map(|p| 0x0C + utf16(p).len()).sum::<usize>();
    let mut out = u32s(&[u32::try_from(size).unwrap_or(0), 0x1_0000, 4]);
    for (index, part) in (0u32..).zip(parts) {
        let text = utf16(part);
        for n in [u32::try_from(text.len()).unwrap_or(0), index, 0x0C] {
            out.extend(n.to_le_bytes());
        }
        out.extend(text);
    }
    Some(out)
}

/// Work, cost and what remains of each, on a task record.
fn amounts(f: &mut Record, work: (f64, f64), cost: (f64, f64), fixed_cost: f64) {
    f.f64(0x08, work.0);
    f.f64(0x10, work.1);
    f.f64(0x18, work.0 - work.1);
    f.f64(0x20, cost.0);
    f.f64(0x28, cost.1);
    f.f64(0x30, fixed_cost);
    f.f64(0x38, cost.0 - cost.1);
}

/// A task's dates and its actual, whole and remaining durations.
fn span(f: &mut Record, [start, finish]: [[u8; 4]; 2], [actual, whole, left]: [u32; 3], [actual_start, actual_finish]: [[u8; 4]; 2]) {
    f.u32(0x50, actual);
    f.u32(0x54, whole);
    f.u32(0x58, left);
    // Scheduled, early and late; ProjectCraft's slack is written beside them.
    for (at, v) in [(0x60, start), (0x64, finish), (0x68, start), (0x6C, finish), (0x70, start), (0x74, finish)] {
        f.put(at, &v);
    }
    // Zero is a date, 31 December 1983: an unfinished task must say it has none.
    f.put(0x78, &actual_start);
    f.put(0x7C, &actual_finish);
}

/// The summaries over any of the tasks `worked`, by Unique ID.
fn above(tasks: &[&Node], worked: &HashSet<u32>) -> HashSet<u32> {
    let (mut open, mut out) = (Vec::<(u32, u32)>::new(), HashSet::new());
    for t in tasks {
        let (level, uid) = (t.num("OutlineLevel").unwrap_or(1), t.num("UID").unwrap_or(0));
        while open.last().is_some_and(|(l, _)| *l >= level) {
            open.pop();
        }
        if worked.contains(&uid) {
            // Up to the first already known: so are all over it.
            out.extend(open.iter().rev().map(|(_, uid)| *uid).take_while(|uid| !out.contains(uid)).collect::<Vec<_>>());
        }
        open.push((level, uid));
    }
    out
}

/// By Unique ID, the overtime work on each task and under it; 0 is the project's.
fn overtime_by_task(root: &Node, tasks: &[&Node]) -> HashMap<u32, f64> {
    let mut own: HashMap<u32, f64> = HashMap::new();
    for a in root.list("Assignments", "Assignment") {
        let extra = a.work("OvertimeWork");
        if extra > 0.0 {
            *own.entry(a.num("TaskUID").unwrap_or(0)).or_default() += extra;
        }
    }
    let mut all = own.clone();
    let mut open: Vec<(u32, u32)> = vec![(0, 0)];
    for t in tasks {
        let (level, uid) = (t.num("OutlineLevel").unwrap_or(1).max(1), t.num("UID").unwrap_or(0));
        open.retain(|(l, _)| *l < level);
        if let Some(extra) = own.get(&uid) {
            open.iter().for_each(|(_, above)| *all.entry(*above).or_default() += extra);
        }
        open.push((level, uid));
    }
    all
}

/// The fields every task record has.
fn finish_task(
    table: &mut Table,
    mut r: Row,
    uid: u32,
    id: u32,
    parent: Option<u32>,
    calendar: Option<u32>,
    active: bool,
    manual: Option<[[u8; 4]; 3]>,
    // Where the rest of the work resumes, where what is done stops, and its actual start.
    stop: [[u8; 4]; 3],
    overtime: f64,
) {
    r.fixed.put(0, &u32s(&[id, uid]));
    if uid == 0 {
        for at in [0x42, 0xB6] {
            r.fixed.put(at, &NA);
        }
        r.fixed.u16(0xA6, 3);
    }
    // No split.
    r.fixed.put(0x80, &NA);
    for (at, v) in [0x84, 0x88, 0xAE].into_iter().zip(stop) {
        r.fixed.put(at, &v);
    }
    // Its overtime, zeros, and dates that only an inactive task has: every row keeps them.
    for (field, v) in [(0xA4, 0.0), (0xA5, overtime), (0xA8, 0.0), (0xA9, 0.0), (0xAA, 0.0)] {
        table.var.push((uid, TASK | field, v.to_le_bytes().to_vec()));
    }
    for field in [0x563, 0x564] {
        table.var.push((uid, TASK | field, NA.to_vec()));
    }
    r.fixed.u32(0xB2, calendar.unwrap_or(u32::MAX));
    r.fixed.u16(0xA2, 8);
    // The project itself is under nothing.
    r.fixed.u32(0x8E, if uid == 0 { u32::MAX } else { parent.unwrap_or(0) });
    r.second.put(0x2E, &NA);
    r.meta2.bit((0x08, 6), active);
    r.second.put(0, &guid(TASK, uid));
    r.second.f64(0x10, f64::from(id) + 1.0);
    // A task that names no parent isn't in the plan Project opens; the top level's is the project.
    if uid != 0 {
        r.second.put(0x18, &guid(TASK, parent.unwrap_or(0)));
    }
    r.second.u16(0x28, 3);
    r.meta2.bit((0x08, 7), manual.is_some());
    for (at, v) in [0x32, 0x36, 0x3A].into_iter().zip(manual.unwrap_or([NA; 3])) {
        r.second.put(at, &v);
    }
    table.rows.push(r);
}

/// The custom field definitions (layout §12): the aliases, two empty blocks, then a record a field.
fn definitions(fields: &[&Node]) -> Vec<u8> {
    let named: Vec<(u32, &str)> = fields.iter().filter_map(|f| Some((f.num("FieldID")?, f.text("Alias")?))).collect();
    let (mut index, mut names, mut records) = (Vec::new(), Vec::new(), Vec::new());
    // Places are from the end of the block's length.
    let base = 8 + 8 * named.len();
    for (field, alias) in &named {
        index.extend(u32s(&[*field, u32::try_from(base + names.len()).unwrap_or(0)]));
        names.extend(utf16(alias));
    }
    for f in fields {
        let field: u32 = f.num("FieldID").unwrap_or(0);
        let Some((_, custom)) = field_of(i64::from(field)) else { continue };
        // Its kind as Project XML numbers them, after how its value is kept.
        let (kept, kind) = match custom.kind() {
            FieldKind::Cost => (0x05, 0),
            FieldKind::Date => (0x13, 1),
            FieldKind::Duration => (0x03, 2),
            FieldKind::Finish => (0x13, 3),
            FieldKind::Flag => (0x0B, 4),
            FieldKind::Number => (0x05, 5),
            FieldKind::Start => (0x13, 6),
            FieldKind::Text | FieldKind::OutlineCode => (0x08, 7),
        };
        let mut r = Record::new(DEFINITION);
        r.put(0, &u32s(&[field, kept, u32::MAX, kind]));
        r.put(0x14, &guid(0x0440_0000, field));
        if let Some(list) = f.text("Ltuid").and_then(guid_bytes) {
            r.put(super::lists::LIST_AT, &list);
            // It has a list: without this Project shows an empty one. A code always has.
            r.put(0x10, &u32s(&[u32::from(custom.kind() != FieldKind::OutlineCode)]));
        }
        records.extend(r.0);
    }
    let count = |n: usize| u32::try_from(n).unwrap_or(0);
    let length = count(base + names.len());
    [
        u32s(&[length, length, count(named.len())]),
        index,
        names,
        u32s(&[8, 8, 0, 8, 8, 0, count(records.len() / DEFINITION), count(records.len())]),
        records,
    ]
    .concat()
}

/// The outline codes' values (layout §12b), after a row for the table itself. Gives back the fields
/// they are for.
fn codes(root: &Node, dates: &mut Dates, out: &mut Vec<(String, Vec<u8>)>) -> Vec<u32> {
    let mut table = Table::new(Shape { second: 34, placeholders: 3, uid_at: 0 });
    let values = root.list("OutlineCodes", "OutlineCode").flat_map(|l| l.list("Values", "Value"));
    let parents: HashSet<u32> = values.filter_map(|v| v.num("ParentValueID")).filter(|id| *id > 0).collect();
    let mut add = |id: u32, level: u16, parent: i32, value: [u8; 16], kind: u16, list: [u8; 16], n: Option<&Node>| {
        let mut r = table.row(14);
        r.fixed.put(0, &u32s(&[id, id]));
        r.fixed.u16(8, level);
        r.fixed.put(10, &parent.to_le_bytes());
        r.second.put(0, &value);
        r.second.u16(0x10, kind);
        r.second.put(0x12, &list);
        r.meta.bit((0x08, 3), parents.contains(&id));
        r.meta.bit((0x08, 6), n.is_some());
        table.rows.push(r);
        table.var.push((id, CODE | 0x17, f64::from(id).to_le_bytes().to_vec()));
        if let Some(n) = n {
            table.text(id, CODE | 0x08, n.text("Description"));
            match n.text("Value").filter(|_| kind != 21) {
                // As its field's own values are.
                Some(v) => {
                    let value = match kind {
                        // A date is that number already, unless it is outside Project's bounds.
                        4 | 27 => v.parse::<u32>().map_or_else(|_| dates.stamp(Some(v)), u32::to_le_bytes).to_vec(),
                        // lean: shown in days, as the XML says no unit.
                        6 => [&v.parse::<u32>().unwrap_or(0).to_le_bytes()[..], &[7, 0]].concat(),
                        _ => n.float("Value").to_le_bytes().to_vec(),
                    };
                    table.var.push((id, CODE | 0x16, value));
                }
                None => table.text(id, CODE | 0x16, n.text("Value")),
            }
        }
    };
    add(0, 0, -1, guid(CODE, 0), 0, super::lists::NO_LIST, None);
    let mut levels: HashMap<u32, u16> = HashMap::new();
    for l in root.list("OutlineCodes", "OutlineCode") {
        let Some(list) = l.text("Guid").and_then(guid_bytes) else { continue };
        for v in l.list("Values", "Value") {
            let (id, parent) = (v.num("ValueID").unwrap_or(0), v.num("ParentValueID").unwrap_or(0));
            let level = levels.get(&parent).map_or(1, |l| l.saturating_add(1));
            levels.insert(id, level);
            let kind = v.num("Type").unwrap_or(0);
            add(id, level, i32::try_from(parent).unwrap_or(0), v.text("FieldGUID").and_then(guid_bytes).unwrap_or_default(), kind, list, Some(v));
        }
    }
    let listed = root.list("ExtendedAttributes", "ExtendedAttribute").filter(|d| d.text("Ltuid").is_some());
    let fields: Vec<u32> = listed.filter_map(|d| d.num::<u32>("FieldID")?.checked_add(1)).collect();
    if !fields.is_empty() {
        table.streams("TBkndOutlCode", out);
    }
    fields
}

/// Each level of a code after their count: its kind of characters, how many, and what comes after it.
fn mask_levels<'a>(masks: impl Iterator<Item = &'a Node>) -> Vec<u8> {
    let levels: Vec<[u32; 3]> = masks
        .map(|m| {
            let [kind, length] = ["Type", "Length"].map(|n| m.num::<u32>(n).unwrap_or(0).min(0xFFFF));
            [kind | length << 16, m.text("Separator").and_then(|s| s.chars().next()).map_or(0, u32::from), 0]
        })
        .collect();
    [u32s(&[u32::try_from(levels.len()).unwrap_or(0)]), u32s(levels.as_flattened())].concat()
}

/// How WBS codes are made, if in a way of the project's own: the levels and marks with the prefix
/// after them, and the prefix by itself.
fn wbs_rules(root: &Node) -> Option<[Vec<u8>; 2]> {
    use super::lists::{WBS_KNOWN, WBS_MADE, WBS_UNIQUE};
    let rules = root.all("WBSMasks").next()?;
    let marks = WBS_KNOWN | if rules.yes("GenerateCodes") { WBS_MADE } else { 0 } | if rules.yes("VerifyUniqueCodes") { WBS_UNIQUE } else { 0 };
    let prefix = utf16(rules.text("Prefix").unwrap_or(""));
    Some([[mask_levels(rules.list("Masks", "WBSMask")), u32s(&[marks]), prefix.clone(), vec![0; 2]].concat(), prefix])
}

/// How each list's codes are made, and which are allowed.
fn list_rules(root: &Node) -> Option<Vec<u8>> {
    use super::lists::{LEAF_ONLY, LISTED, ONLY_LISTED, RULED};
    let mut lists = Vec::new();
    let mut n = 1;
    for l in root.list("OutlineCodes", "OutlineCode") {
        let Some(list) = l.text("Guid").and_then(guid_bytes) else { continue };
        n += 1;
        lists.extend(list);
        lists.extend(mask_levels(l.list("Masks", "Mask")));
        let only = if l.yes("OnlyTableValuesAllowed") { ONLY_LISTED | RULED } else { 0 };
        let leaf = if l.yes("LeafOnly") { LEAF_ONLY | RULED } else { 0 };
        lists.extend(u32s(&[LISTED | only | leaf]));
        lists.extend([0; 2]);
    }
    (n > 1).then(|| [u32s(&[n]), lists, super::lists::NO_LIST.to_vec(), vec![0; 4]].concat())
}

fn links(root: &Node) -> Table {
    let mut table = Table::new(Shape { second: 48, placeholders: 0, uid_at: 0 });
    let mut uid = 0;
    for t in root.list("Tasks", "Task") {
        for l in t.all("PredecessorLink") {
            uid += 1;
            let mut r = table.row(20);
            let (pred, succ) = (l.num("PredecessorUID").unwrap_or(0), t.num("UID").unwrap_or(0));
            r.fixed.put(0, &u32s(&[uid, pred, succ]));
            r.second.put(0x10, &guid(TASK, pred));
            r.second.put(0x20, &guid(TASK, succ));
            r.fixed.u16(0x0C, l.num("Type").unwrap_or(1));
            r.fixed.put(0x0E, &l.num::<i32>("LinkLag").unwrap_or(0).to_le_bytes());
            r.fixed.u16(0x12, l.num("LagFormat").unwrap_or(7));
            r.second.put(0, &guid(0x1000_0000, uid));
            table.rows.push(r);
        }
    }
    table
}

/// Each resource's calendar UID: its own, or a new one that follows the project calendar.
fn calendar_uids(root: &Node) -> BTreeMap<u32, u32> {
    let mut next = root.list("Calendars", "Calendar").filter_map(|c| c.num::<u32>("UID")).max().unwrap_or(1);
    root.list("Resources", "Resource")
        .filter_map(|r| {
            let calendar = r.num("CalendarUID").unwrap_or_else(|| {
                next = next.saturating_add(1);
                next
            });
            Some((r.num("UID")?, calendar))
        })
        .collect()
}

fn resources(root: &Node, calendars: &BTreeMap<u32, u32>, (budgets, saved): (&Budgets, &SavedBudgets), dates: &mut Dates) -> Table {
    let mut table = Table::new(Shape { second: 40, placeholders: 3, uid_at: 0 });
    let listed = listed_values(root);
    let material: HashSet<&str> = root
        .list("Resources", "Resource")
        .filter(|r| r.text("Type") == Some("0") && !r.yes("IsCostResource"))
        .filter_map(|r| r.text("UID"))
        .collect();
    // Cost, work and actual work by resource.
    let mut totals: HashMap<&str, [f64; 3]> = HashMap::new();
    for a in root.list("Assignments", "Assignment") {
        let sum = totals.entry(a.text("ResourceUID").unwrap_or("")).or_default();
        // A material's is its quantity, an hour each, as its assignments have it.
        let work = if material.contains(a.text("ResourceUID").unwrap_or("")) { a.float("Units") * 60_000.0 } else { a.work("Work") };
        for (s, v) in sum.iter_mut().zip([a.float("Cost"), work, a.work("ActualWork")]) {
            *s += v;
        }
    }
    for n in root.list("Resources", "Resource") {
        let uid = n.num("UID").unwrap_or(0);
        let mut r = table.row(172);
        r.fixed.put(0, &u32s(&[n.num("ID").unwrap_or(0), uid]));
        r.fixed.f64(0x08, n.float("MaxUnits") * 10_000.0);
        r.fixed.f64(0x10, n.float("StandardRate"));
        r.fixed.f64(0x18, n.float("OvertimeRate"));
        let [cost, work, done] = n.text("UID").and_then(|u| totals.get(u)).copied().unwrap_or_default();
        r.fixed.f64(0x28, cost);
        r.fixed.f64(0x30, work);
        r.fixed.f64(0x38, done);
        r.fixed.f64(0x48, n.float("CostPerUse"));
        r.fixed.u16(0x50, n.num("AccrueAt").unwrap_or(3));
        r.fixed.u32(0x9A, calendars.get(&uid).copied().unwrap_or(0));
        r.fixed.u16(0xA6, n.num("StandardRateFormat").unwrap_or(2));
        r.fixed.u16(0xA8, 2);
        for at in [0x9E, 0xA2] {
            r.fixed.put(at, &NA);
        }
        let cost_resource = n.yes("IsCostResource");
        let works = n.yes("Type") && !cost_resource;
        r.meta.bit((0x0C, 2), works && n.text("CanLevel") != Some("0"));
        r.meta.bit((0x0C, 4), works);
        r.meta.bit((0x0C, 6), true);
        for a in n.all("ExtendedAttribute").filter(|a| a.text("Value") == Some("1")) {
            if let Some((_, byte, bit)) = RESOURCE_FLAGS.iter().find(|(n, _, _)| a.num("FieldID") == Some(RESOURCE | n)) {
                r.meta.bit((*byte, *bit), true);
            }
        }
        r.meta2.bit((0x08, 4), cost_resource);
        if cost_resource {
            r.fixed.f64(0x52, cost);
        }
        r.meta2.bit((0x08, 6), n.yes("IsBudget"));
        if let Some((work, cost)) = budgets.get(&uid) {
            let (field, v) = if cost_resource { (0x2F2, cost) } else { (0x2F1, work) };
            table.var.push((uid, RESOURCE | field, v.to_le_bytes().to_vec()));
        }
        put_saved(&mut table, (uid, RESOURCE | 0x2F4, 4), saved.get(&uid).into_iter().flatten());
        r.meta2.bit((0x23, 7), n.yes("IsGeneric"));
        r.meta2.bit((0x31, 7), n.yes("IsInactive"));
        r.second.put(0, &guid(RESOURCE, uid));
        r.second.f64(0x10, n.float("ID") + 1.0);
        r.second.put(0x18, &guid(RESOURCE, uid));
        table.rows.push(r);
        for (field, name) in [(0x01, "Name"), (0x03, "Group"), (0x0A, "Code"), (0x23, "EmailAddress"), (0x012B, "MaterialLabel")] {
            table.text(uid, RESOURCE | field, n.text(name));
        }
        let periods: Vec<&Node> = n.list("AvailabilityPeriods", "AvailabilityPeriod").collect();
        if !periods.is_empty() {
            table.var.push((uid, RESOURCE | 0x0114, availability(&periods)));
        }
        for (t, field) in (0u32..5).zip(0x3Du32..) {
            let rows: Vec<&Node> = n.list("Rates", "Rate").filter(|r| r.num("RateTable") == Some(t)).collect();
            if !rows.is_empty() {
                table.var.push((uid, RESOURCE | field, rate_rows(&rows)));
            }
        }
        if n.yes("BookingType") {
            table.var.push((uid, RESOURCE | 0x02BB, 1u16.to_le_bytes().to_vec()));
        }
        if let Some(notes) = n.text("Notes") {
            table.var.push((uid, RESOURCE | 0x14, rtf(notes)));
        }
        if let Some(link) = hyperlink(n) {
            table.var.push((uid, RESOURCE | 0x88, link));
        }
        custom_values(&mut table, dates, uid, n, &listed);
        // Written when empty too: a resource without any gets its name's first letter.
        table.var.push((uid, RESOURCE | 0x02, utf16(n.text("Initials").unwrap_or(""))));
    }
    table
}

/// Tenths of a minute since the start of 1983-12-31, as rates and availability have dates.
fn tenths_from(text: &str) -> u32 {
    let (date, time) = text.split_once('T').unwrap_or((text, ""));
    day_number(date).map_or(0, |d| u32::from(d) * 14_400 + clock(time))
}

/// A list's rows between its count and its end mark.
fn list_blob(rows: &[Record]) -> Vec<u8> {
    let mut b = u16::try_from(rows.len()).unwrap_or(0).to_le_bytes().to_vec();
    b.extend([4, 0]);
    b.extend(u32s(&[0x10, 0]));
    rows.iter().for_each(|r| b.extend(&r.0));
    b.extend([0xF7, 0x75, 0x0A, 0x34]);
    b
}

/// When a resource is available: rows of 20 bytes, each from its date to the next's, with the units and
/// whether it is available at all. Before, between and after the periods it isn't.
fn availability(periods: &[&Node]) -> Vec<u8> {
    let row = |from: u32, units: Option<f64>| {
        let mut r = Record::new(20);
        r.u32(0, from);
        r.f64(4, units.unwrap_or(0.0) * 10_000.0);
        r.put(0x0C, &[if units.is_some() { 0xFF } else { 0xFE }]);
        r
    };
    let mut rows = Vec::new();
    let mut at = 0u32;
    for n in periods {
        let from = n.text("AvailableFrom").filter(|t| !t.starts_with("1984-01-01")).map_or(0, tenths_from);
        if from > at {
            rows.push(row(at, None));
        }
        rows.push(row(from, Some(n.float("AvailableUnits"))));
        // To the last minute of a day is to the start of the next.
        at = n.text("AvailableTo").filter(|t| !t.starts_with("2149")).map_or(u32::MAX, |t| tenths_from(t).saturating_add(10));
    }
    if at != u32::MAX {
        rows.push(row(at, None));
    }
    list_blob(&rows)
}

/// A cost rate table: rows of 44 bytes, each from its date (tenths of a minute; 0 from the
/// beginning) with the rates an hour and the cost per use.
fn rate_rows(rows: &[&Node]) -> Vec<u8> {
    let row = |(i, n): (usize, &&Node)| {
        let mut r = Record::new(44);
        r.u32(0, if i == 0 { 0 } else { n.text("RatesFrom").map_or(0, tenths_from) });
        r.f64(4, n.float("StandardRate"));
        r.u16(0x0C, n.num("StandardRateFormat").unwrap_or(2));
        r.f64(0x14, n.float("OvertimeRate"));
        r.u16(0x1C, 2);
        r.f64(0x24, n.float("CostPerUse"));
        r
    };
    list_blob(&rows.iter().enumerate().map(row).collect::<Vec<_>>())
}

/// By Unique ID of the task, for those with work done.
pub(crate) type Stops = HashMap<u32, (Moment, Moment)>;

/// By the task's and the resource's Unique ID, when a work assignment starts, if it waits, and finishes.
pub(crate) type OwnDates = HashMap<(u32, u32), (Option<Moment>, Moment)>;

/// By the task's and the resource's Unique ID, the assignments whose work isn't an even stretch.
pub(crate) type Uneven = HashMap<(u32, u32), Spread>;

/// One after the other, tenths of a working minute and the percentage of its units, 0 in a break.
#[derive(Default)]
pub(crate) struct Spread {
    /// Its contour's code.
    pub contour: u8,
    /// Of work under way: what is done, and then what is left.
    pub under_way: bool,
    pub done: Vec<(i64, f64)>,
    pub left: Vec<(i64, f64)>,
}

/// The code of a contour typed by day.
pub(crate) const TYPED: u8 = 8;

impl Spread {
    /// Whether what is left goes at more than one rate, apart from its gaps.
    fn varies(&self) -> bool {
        let mut rates = self.left.iter().map(|p| p.1).filter(|r| *r > 0.0);
        rates.next().is_some_and(|first| rates.any(|r| (r - first).abs() >= first * 1e-6))
    }

    fn has_gap(&self) -> bool {
        self.done.iter().chain(&self.left).any(|p| p.1 == 0.0)
    }
}

/// The remaining work of an assignment (layout §9.4): a row a stretch, from its start in 1/80 of a
/// working minute, with the work done by its end and its rate.
pub(super) fn timephased(units: f64, work: f64, contour: u8, pieces: &[(i64, f64)]) -> Vec<u8> {
    let peak = units * 160_000.0;
    let area = |(length, share): &(i64, f64)| *length as f64 * share;
    let whole: f64 = pieces.iter().map(area).sum();
    let (mut at, mut done, mut rows) = (0i64, 0.0, Vec::<u8>::new());
    for piece in pieces {
        done += area(piece);
        let mut r = Record::new(28);
        r.u32(0, u32::try_from(at * 8).unwrap_or(u32::MAX));
        r.f64(4, if whole > 0.0 { work * done / whole } else { 0.0 });
        r.f64(12, peak * piece.1 / 100.0);
        rows.extend(r.0);
        at += piece.0;
    }
    let total = u32::try_from(at * 8).unwrap_or(u32::MAX);
    // The most it is worked at in what is left.
    let most = pieces.iter().map(|p| p.1).reduce(f64::max).unwrap_or(100.0);
    let mut b = Record::new(0x28);
    b.u16(0, u16::try_from(pieces.len()).unwrap_or(0));
    b.u16(2, 32);
    b.u32(4, 0x2C);
    b.f64(8, peak * (most / 100.0));
    b.f64(0x10, work);
    b.u32(0x18, total);
    b.put(0x1C, &[contour]);
    [b.0, rows, total.to_le_bytes().to_vec()].concat()
}

/// [`timephased`] of an even stretch: `length` in 1/80 minutes. Its one row isn't counted, unless
/// it is what is left of work under way.
fn even(units: f64, left: f64, length: f64, under_way: bool) -> Vec<u8> {
    // The rate it is worked at, by the time it takes: a material's isn't its units.
    let peak = if length > 0.0 { left / length * 12_800.0 } else { units * 160_000.0 };
    let total = length.round().clamp(0.0, u32::MAX.into()) as u32;
    let mut b = Record::new(0x48);
    b.u16(0, u16::from(under_way));
    b.u16(2, 32);
    b.u32(4, 0x2C);
    b.f64(8, peak);
    b.f64(0x10, left);
    b.u32(0x18, total);
    b.u32(0x20, u32::from(!under_way));
    if left > 0.0 {
        b.f64(0x2C, left);
        b.f64(0x34, peak);
    }
    b.u32(0x44, total);
    b.0
}

/// The work done of an assignment: a row a stretch, from its start in 1/80 of a working minute, with
/// the work done by its end and its rate.
fn worked_so_far(done: f64, pieces: &[(i64, f64)]) -> Vec<u8> {
    let ends = |tenths: i64| u32::try_from(tenths.saturating_mul(8)).unwrap_or(u32::MAX);
    let area = |(length, share): &(i64, f64)| *length as f64 * share.max(0.0);
    let worked: f64 = pieces.iter().map(area).sum();
    // At all of its units.
    let rate = if worked > 0.0 { done / worked * 100.0 } else { 0.0 };
    let last = pieces.iter().rposition(|p| p.1 > 0.0).unwrap_or(0);
    let most = pieces.iter().map(|p| p.1).fold(0.0, f64::max);
    let (mut at, mut so_far, mut rows) = (0i64, 0.0, Vec::<u8>::new());
    for (i, piece) in pieces.iter().enumerate() {
        let (length, share) = piece;
        so_far += area(piece);
        let mut r = Record::new(20);
        r.u32(0, ends(at));
        // The last exactly.
        r.f64(4, if i >= last { done } else { done * so_far / worked.max(1.0) });
        r.f64(12, rate * share.max(0.0));
        rows.extend(r.0);
        at += length;
    }
    let mut b = Record::new(0x20);
    b.u16(0, u16::try_from(pieces.len()).unwrap_or(0));
    b.u16(2, 24);
    b.u32(4, 0x24);
    b.f64(8, rate * most);
    b.f64(0x10, done);
    b.u32(0x18, ends(at));
    [b.0, rows, ends(at).to_le_bytes().to_vec()].concat()
}

/// What an assignment cost by day, as typed: a row a stretch, from when it starts, with the cost up
/// to its end, and whether it is a gap.
fn costs_by_day(a: &Node) -> Option<Vec<u8>> {
    let moment = |t: &Node, name: &str| t.text(name).map(tenths_from).filter(|m| *m > 0);
    let typed = a.all("TimephasedData").filter(|t| t.text("Type") == Some("6"));
    let days: Vec<(u32, u32, f64)> = typed.filter_map(|t| Some((moment(t, "Start")?, moment(t, "Finish")?, t.float("Value")))).collect();
    cost_curve(&days)
}

/// Costs from one moment to another, in tenths of a minute, as rows of the cost up to the end of each.
fn cost_curve(days: &[(u32, u32, f64)]) -> Option<Vec<u8>> {
    let rows = stretches(days);
    if rows.is_empty() {
        return None;
    }
    let mut b = u16::try_from(rows.len() + 1).unwrap_or(0).to_le_bytes().to_vec();
    b.extend([4, 0]);
    b.extend(u32s(&[0x10, 0, 0, 1, 0]));
    b.extend(NO_AMOUNT);
    for (at, gap, cost) in rows {
        b.extend(u32s(&[at, gap, 0]));
        b.extend(f64::to_le_bytes(cost));
    }
    b.extend(LIST_END.to_le_bytes());
    Some(b)
}

/// Stretches as rows: when one starts, whether it is a gap after one, and what there is up to its end.
fn stretches(days: &[(u32, u32, f64)]) -> Vec<(u32, u32, f64)> {
    let (mut rows, mut so_far) = (Vec::new(), 0.0);
    for (i, (from, to, n)) in days.iter().enumerate() {
        so_far += n;
        rows.push((*from, 0, so_far));
        if days.get(i + 1).is_none_or(|next| next.0 > *to) {
            rows.push((*to, 1, so_far));
        }
    }
    rows
}

/// How the cost of a cost resource is spread, as Project keeps one typed on the assignment: with
/// anything in the first of its rows, it takes the cost for none.
const TYPED_COST: [u32; 15] = [0x0004_0001, 0x10, 0, 0, 0, 0, 2, 0, 0, 0, 2, 0, 0, 0, LIST_END];
/// What ends such a list, and an amount in it that there is none of.
const LIST_END: u32 = 0x340A_75F7;
const NO_AMOUNT: [u8; 8] = [0x8D, 0xED, 0xB5, 0xA0, 0xF7, 0xC6, 0xB0, 0xBE];

/// The tasks work resources, materials and costs are assigned to, by Unique ID.
fn worked_tasks(root: &Node) -> HashSet<u32> {
    let assigned = root.list("Assignments", "Assignment").filter(|a| a.num::<i32>("ResourceUID").is_some_and(|r| r > 0));
    assigned.filter_map(|a| a.num("TaskUID")).collect()
}

fn assignments(
    root: &Node,
    (uneven, budgets, saved): (&Uneven, &Budgets, &SavedBudgets),
    (stops, own): (&Stops, &OwnDates),
    (own_costs, linked): (&OwnCosts, &Linked),
    dates: &mut Dates,
) -> Table {
    let mut table = Table::new(Shape { second: 48, placeholders: 0, uid_at: 0 });
    let by_uid: HashMap<&str, &Node> = root.list("Tasks", "Task").filter_map(|t| Some((t.text("UID")?, t))).collect();
    let material: HashSet<&str> = root
        .list("Resources", "Resource")
        .filter(|r| r.text("Type") == Some("0") && !r.yes("IsCostResource"))
        .filter_map(|r| r.text("UID"))
        .collect();
    let costs: HashSet<i32> = root.list("Resources", "Resource").filter(|r| r.yes("IsCostResource")).filter_map(|r| r.num("UID")).collect();
    let empty = Node::default();
    let mut uid = 0u32;
    let mut assigned: HashSet<&str> = HashSet::new();
    let mut add = |table: &mut Table, task: &Node, resource: i32, a: &Node, is_material: bool| {
        uid += 1;
        let mut r = table.row(110);
        r.fixed.put(0, &u32s(&[uid, task.num("UID").unwrap_or(0)]));
        r.fixed.put(0x08, &resource.to_le_bytes());
        let units = if resource == UNASSIGNED { 1.0 } else { a.float("Units") };
        r.fixed.f64(0x0C, units * 10_000.0);
        // A material's work is its quantity, an hour each.
        // Nobody's work is the task's duration: Project shows a task of none as a milestone.
        let nobody = resource == UNASSIGNED;
        let tenths = |name: &str| f64::from(task.tenths(name).unwrap_or(0));
        let work = match () {
            () if is_material => units * 60_000.0,
            () if nobody => tenths("Duration") * 100.0,
            () => a.work("Work"),
        };
        let done = if nobody { tenths("ActualDuration") * 100.0 } else { a.work("ActualWork") };
        // Done outside the working time, on top of the regular work.
        let extra = a.work("OvertimeWork");
        let extra_done = if work > 0.0 { extra * done / work } else { 0.0 };
        for (at, v) in [(0x14, work), (0x1C, done), (0x24, work - extra), (0x2C, work - done)] {
            r.fixed.f64(at, v);
        }
        let cost_resource = costs.contains(&resource);
        r.fixed.put(0x34, &dates.stamp(task.text("Start")));
        // A cost takes no time, as in plans made in Project.
        // lean: whether this is why Project makes ours 0 waits for a check there.
        r.fixed.put(0x38, &dates.stamp(task.text(if cost_resource { "Start" } else { "Finish" })));
        let own_days = task.num("UID").filter(|_| nobody).and_then(|t: u32| own_costs.get(&t));
        let own_cost = own_days.map_or(0.0, |d| d.values().sum());
        let (cost, spent) = (a.float("Cost") + own_cost, a.float("ActualCost") + own_cost);
        for (at, v) in [(0x44, cost), (0x4C, spent), (0x54, cost - spent)] {
            r.fixed.f64(at, v);
        }
        r.fixed.u16(0x5C, 7);
        r.fixed.u16(0x5E, a.num("CostRateTable").unwrap_or(0));
        // Where what is done stops and the rest starts: at its start, before there is any.
        let start = dates.stamp(task.text("Start"));
        let (stop, resume) = stops
            .get(&task.num("UID").unwrap_or(0))
            .map_or((start, start), |(stop, resume)| (dates.stamp(Some(&date_time(*stop))), dates.stamp(Some(&date_time(*resume)))));
        r.fixed.put(0x68, &stop);
        r.fixed.put(0x3C, &resume);
        let key = task.num("UID").zip(u32::try_from(resource).ok());
        let own = key.and_then(|k| own.get(&k));
        if let Some((_, finish)) = own {
            r.fixed.put(0x38, &dates.stamp(Some(&date_time(*finish))));
        }
        let late = own.and_then(|o| o.0);
        if let Some(start) = late {
            let start = dates.stamp(Some(&date_time(start)));
            r.fixed.put(0x34, &start);
            // Nor has any of it been done before it starts.
            if done <= 0.0 {
                r.fixed.put(0x3C, &start);
                r.fixed.put(0x68, &start);
            }
        }
        // By how long, in tenths of a minute: without it, Project starts the work with the task.
        let [delay, leveling] = ["Delay", "LevelingDelay"].map(|name| late.and_then(|_| a.num::<u32>(name)).unwrap_or(0));
        r.fixed.u32(0x40, delay);
        r.fixed.u32(0x64, leveling);
        r.meta.bit((0x0C, 2), leveling > 0);
        r.fixed.u32(0x60, if delay > 0 { 0x1000 } else { 0 } | if extra > 0.0 { 4 } else { 0 });
        r.meta.bit((0x0A, 3), done > 0.0);
        let link = hyperlink(a);
        r.meta.bit((0x0C, 1), link.is_some());
        if let Some(link) = link {
            table.var.push((uid, ASSIGNMENT | 0x96, link));
        }
        let by_day = own_days.map_or_else(|| costs_by_day(a), day_curve);
        r.meta.bit((0x0A, 4), by_day.is_some());
        r.meta2.bit((0x09, 3), !nobody);
        r.meta2.bit((0x08, 4), cost_resource);
        let spread = key.and_then(|k| uneven.get(&k));
        // Its work has a break or days typed, and Project calls it Contoured: without this, it draws
        // no gap in the bar.
        r.meta.bit((0x0A, 2), spread.is_some_and(|s| s.contour == TYPED || s.has_gap()));
        let blob = if let Some(spread) = spread.filter(|s| !s.left.is_empty()) {
            let (mut units, mut left) = (units, work - extra);
            if spread.under_way {
                // The work left over the time left: the done part is the task's share, not the
                // contour's.
                left = (work - extra - (done - extra_done)).max(0.0);
                let area: f64 = spread.left.iter().map(|(length, share)| *length as f64 * share).sum();
                units = left / area.max(1.0);
            }
            timephased(units, left, spread.contour % TYPED, &spread.left)
        } else {
            let left = (work - extra - (done - extra_done)).max(0.0);
            // A material, and nobody, take what is left of the task.
            let length = if is_material || nobody {
                tenths("RemainingDuration") * 8.0
            } else if units > 0.0 {
                left * 0.08 / units
            } else {
                0.0
            };
            let mut b = even(units, left, length, done > 0.0 && left > 0.0);
            // All done, and so with nothing left to say how.
            if let (Some(spread), Some(x)) = (spread, b.get_mut(0x1C)) {
                *x = spread.contour;
            }
            b
        };
        r.second.put(0, &guid(ASSIGNMENT, uid));
        r.second.put(0x10, &guid(TASK, task.num("UID").unwrap_or(0)));
        // Nobody's, for one without a resource.
        if let Ok(resource) = u32::try_from(resource) {
            r.second.put(0x20, &guid(RESOURCE, resource));
        }
        table.rows.push(r);
        for b in a.all("Baseline") {
            let Some([work, cost, start, finish]) = b.num::<usize>("Number").and_then(|n| super::xml_out::ASSIGNMENT_BASELINES.get(n)) else {
                continue;
            };
            table.var.push((uid, ASSIGNMENT | work, b.work("Work").to_le_bytes().to_vec()));
            table.var.push((uid, ASSIGNMENT | cost, b.float("Cost").to_le_bytes().to_vec()));
            table.var.push((uid, ASSIGNMENT | start, dates.stamp(b.text("Start")).to_vec()));
            table.var.push((uid, ASSIGNMENT | finish, dates.stamp(b.text("Finish")).to_vec()));
        }
        if extra > 0.0 {
            // All of it, done and left, and what those two cost, which Project works out from the rate.
            for (field, v) in [(0x09, extra), (0x0D, extra_done), (0x0E, extra - extra_done), (0x1E, 0.0), (0x1F, 0.0)] {
                table.var.push((uid, ASSIGNMENT | field, v.to_le_bytes().to_vec()));
            }
        }
        table.var.push((uid, ASSIGNMENT | 0x31, blob));
        if done > 0.0 {
            // A resource's own time at its units, which can be less than the task's.
            let regular = done - extra_done;
            let length = if is_material || nobody || units <= 0.0 {
                i64::from(task.tenths("ActualDuration").unwrap_or(0))
            } else {
                (regular / units / 100.0).round() as i64
            };
            let whole = [(length, 100.0)];
            let pieces = spread.map(|s| &*s.done).filter(|d| !d.is_empty()).unwrap_or(&whole);
            table.var.push((uid, ASSIGNMENT | 0x32, worked_so_far(regular, pieces)));
            if extra_done > 0.0 {
                table.var.push((uid, ASSIGNMENT | 0x33, worked_so_far(extra_done, pieces)));
            }
        }
        if let Some(b) = by_day {
            table.var.push((uid, ASSIGNMENT | 0x90, b));
        }
        if cost_resource {
            table.var.push((uid, ASSIGNMENT | 0x28C, u32s(&TYPED_COST)));
        }
        table.var.push((uid, ASSIGNMENT | 0x299, vec![0; 16]));
        if let Some(notes) = a.text("Notes") {
            table.var.push((uid, ASSIGNMENT | 0x47, rtf(notes)));
        }
    };
    for a in root.list("Assignments", "Assignment") {
        let Some((key, task)) = a.text("TaskUID").and_then(|t| by_uid.get_key_value(t)) else { continue };
        assigned.insert(key);
        let resource = a.num("ResourceUID").unwrap_or(UNASSIGNED);
        add(&mut table, task, resource, a, a.text("ResourceUID").is_some_and(|r| material.contains(r)));
    }
    let inserted = |t: &Node| t.num("UID").is_some_and(|u: u32| linked.inserted.contains_key(&u));
    for t in root.list("Tasks", "Task").filter(|t| !t.yes("Summary") && !inserted(t) && t.text("UID").is_some_and(|u| !assigned.contains(u))) {
        add(&mut table, t, UNASSIGNED, &empty, false);
    }
    // On the project itself: no work or cost but the budget's.
    for (resource, (work, cost)) in budgets {
        uid += 1;
        let mut r = table.row(110);
        r.fixed.put(0, &u32s(&[uid, 0, *resource]));
        r.fixed.f64(0x0C, 10_000.0);
        let start = dates.stamp(root.text("StartDate"));
        for (at, v) in [(0x34, start), (0x38, start), (0x3C, NA)] {
            r.fixed.put(at, &v);
        }
        r.fixed.u16(0x5C, 7);
        r.fixed.put(0x68, &NA);
        r.meta2.bit((0x09, 3), true);
        r.second.put(0, &guid(ASSIGNMENT, uid));
        r.second.put(0x10, &guid(TASK, 0));
        r.second.put(0x20, &guid(RESOURCE, *resource));
        table.rows.push(r);
        let mut none = Record(even(0.0, 0.0, 0.0, false));
        none.u32(0x20, 0);
        table.var.push((uid, ASSIGNMENT | 0x31, none.0));
        table.var.push((uid, ASSIGNMENT | 0x299, vec![0; 16]));
        let (field, v) = if *cost > 0.0 { (0x29E, cost) } else { (0x29D, work) };
        table.var.push((uid, ASSIGNMENT | field, v.to_le_bytes().to_vec()));
        put_saved(&mut table, (uid, ASSIGNMENT | 0x2A1, 4), saved.get(resource).into_iter().flatten());
    }
    table
}

/// A 60-byte day block; `None` follows the calendar it is based on.
fn day_block(day: Option<&Node>) -> Vec<u8> {
    let mut b = Record::new(60);
    let Some(day) = day else {
        b.u16(0, 1);
        return b.0;
    };
    let mut total = 0;
    let mut n = 0u16;
    // The format holds five periods a day.
    for (i, t) in day.list("WorkingTimes", "WorkingTime").take(5).enumerate() {
        let from = clock(t.text("FromTime").unwrap_or(""));
        // Midnight at the end of the day.
        let to = Some(clock(t.text("ToTime").unwrap_or(""))).filter(|&t| t > 0).unwrap_or(14_400);
        let length = to.saturating_sub(from);
        total += length;
        n += 1;
        b.u16(8 + 2 * i, u16::try_from(from).unwrap_or(0));
        b.u32(0x14 + 4 * i, length);
        b.u32(0x28 + 4 * i, total);
    }
    b.u16(2, n);
    b.u32(4, total);
    b.0
}

/// Adds a record and its name (UTF-16 with its end, its length at `at`), padded to 4 bytes.
fn put_name(blob: &mut Vec<u8>, mut r: Record, at: usize, name: Option<&str>) {
    let name: Vec<u8> = name.unwrap_or("").encode_utf16().chain([0]).flat_map(u16::to_le_bytes).collect();
    r.u32(at, u32::try_from(name.len()).unwrap_or(0));
    blob.extend(r.0);
    let padding = name.len().next_multiple_of(4) - name.len();
    blob.extend(name);
    blob.extend(std::iter::repeat_n(0u8, padding));
}

fn calendar_table(root: &Node, resources: &BTreeMap<u32, u32>, dates: &mut Dates) -> Table {
    let mut table = Table::new(Shape { second: 48, placeholders: 4, uid_at: 8 });
    let project: u32 = root.num("CalendarUID").unwrap_or(1);
    let written: HashMap<u32, &Node> = root.list("Calendars", "Calendar").filter_map(|c| Some((c.num("UID")?, c))).collect();
    // The base calendars, the project calendar first, then each resource's.
    let bases = root.list("Calendars", "Calendar").filter(|c| c.yes("IsBaseCalendar")).filter_map(|c| c.num("UID")).filter(|u| *u != project);
    let bases = std::iter::once(project).chain(bases).map(|u| (u, None));
    let owners = resources.iter().map(|(resource, calendar)| (*calendar, Some(*resource)));
    let mut exception = 0u32;
    for (uid, resource) in bases.chain(owners) {
        let node = written.get(&uid);
        let mut r = table.row(12);
        let (base, owner) = match resource {
            Some(resource) => (node.and_then(|c| c.num("BaseCalendarUID")).unwrap_or(project), resource),
            None => (u32::MAX, u32::MAX),
        };
        r.fixed.put(0, &u32s(&[base, owner, uid]));
        r.meta.bit((0x08, 0), resource.is_none());
        // A resource's calendar goes by the resource's own GUID, and names it and its base.
        match resource {
            Some(resource) => {
                r.second.put(0, &guid(RESOURCE, resource));
                r.second.put(0x10, &guid(RESOURCE, resource));
                r.second.put(0x20, &guid(CALENDAR, base));
            }
            None => r.second.put(0, &guid(CALENDAR, uid)),
        }
        table.rows.push(r);
        if resource.is_none() {
            table.text(uid, CALENDAR | 0x01, node.and_then(|c| c.text("Name")));
        }
        let Some(c) = node else { continue };
        let mut blob: Vec<u8> =
            (1..=7u32).flat_map(|d| day_block(c.list("WeekDays", "WeekDay").find(|w| w.num::<u32>("DayType") == Some(d)))).collect();
        let list: Vec<&Node> = c.list("Exceptions", "Exception").collect();
        blob.extend(u32::try_from(list.len()).unwrap_or(0).to_le_bytes());
        for e in list {
            exception += 1;
            let mut r = Record::new(0x5C);
            if let Some(period) = e.all("TimePeriod").next() {
                r.u16(0, dates.day(period.text("FromDate")));
                r.u16(2, dates.day(period.text("ToDate")));
            }
            r.u32(4, e.num("Occurrences").unwrap_or(1));
            r.u32(8, u32::from(e.yes("EnteredByOccurrences")));
            r.put(0x0C, &day_block(Some(e)));
            let kind = e.num("Type").unwrap_or(1u32);
            r.u32(0x48, kind);
            // Two bytes and a word, by type.
            let fields = match kind {
                2 => ["Month", "MonthDay", ""],
                3 => ["Month", "MonthPosition", "MonthItem"],
                4 => ["MonthDay", "", "Period"],
                5 => ["MonthPosition", "MonthItem", "Period"],
                6 => ["DaysOfWeek", "", "Period"],
                _ => [""; 3],
            };
            let [a, b, c] = fields.map(|f| e.num::<u32>(f).unwrap_or(0));
            r.put(0x4C, &a.to_le_bytes()[..1]);
            r.put(0x4D, &b.to_le_bytes()[..1]);
            r.u16(0x4E, u16::try_from(c).unwrap_or(u16::MAX));
            r.u32(0x50, exception);
            put_name(&mut blob, r, 0x58, e.text("Name"));
        }
        let weeks: Vec<&Node> = c.list("WorkWeeks", "WorkWeek").collect();
        blob.extend(u32::try_from(weeks.len()).unwrap_or(0).to_le_bytes());
        for w in weeks {
            let mut r = Record::new(436);
            for d in 1..=7u32 {
                let day = w.list("WeekDays", "WeekDay").find(|x| x.num::<u32>("DayType") == Some(d));
                r.put(60 * (d as usize - 1), &day_block(day));
            }
            if let Some(period) = w.all("TimePeriod").next() {
                r.u16(420, dates.day(period.text("FromDate")));
                r.u16(422, dates.day(period.text("ToDate")));
            }
            put_name(&mut blob, r, 432, w.text("Name"));
        }
        table.var.push((uid, CALENDAR | 0x08, blob));
    }
    table
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A link begins with its size and its count of parts, and a listed field's definition says it
    /// has a list, as the files of Microsoft Project do: it shows none otherwise.
    #[test]
    fn links_and_lists_are_told_as_microsoft_project_tells_them() {
        let mut tree = Tree::default();
        let xml = "<P><HyperlinkAddress>https://x.org</HyperlinkAddress><A><FieldID>188743734</FieldID>\
                   <Ltuid>0B400036-5043-8000-8000-000000000000</Ltuid></A><A><FieldID>188743731</FieldID><Alias>a</Alias></A></P>";
        xml::walk(xml, &mut tree).unwrap();
        let root = tree.0.pop().unwrap();
        let link = hyperlink(&root).unwrap();
        assert_eq!(link[..12], u32s(&[u32::try_from(link.len()).unwrap(), 0x1_0000, 4])[..]);
        assert_eq!(link[link.len() - 14..], [2, 0, 0, 0, 3, 0, 0, 0, 12, 0, 0, 0, 0, 0]);
        let fields: Vec<&Node> = root.all("A").collect();
        let all = definitions(&fields);
        let of = |n: usize| all[all.len() - n * DEFINITION..][0x10..0x14].to_vec();
        assert_eq!((of(2), of(1)), (vec![1, 0, 0, 0], vec![0; 4]));
        assert_eq!(date_number("2026-11-02T08:00:00"), Some(1_025_446_592));
        assert_eq!(date_number("1950-01-01T08:00:00"), None);
    }

    #[test]
    fn named_fields_are_in_order() {
        let mut tree = Tree::default();
        let field = |id: u32| format!("<ExtendedAttribute><FieldID>{id}</FieldID><Alias>a{id}</Alias></ExtendedAttribute>");
        let (text, duration) = (0x0B40_014F, 0x0B40_0118);
        let xml = format!("<P><ExtendedAttributes>{}{}</ExtendedAttributes></P>", field(text), field(duration));
        xml::walk(&xml, &mut tree).unwrap();
        let mut out = Vec::new();
        definitions_of(&tree.0.pop().unwrap(), 0x0B40_0000, "TBkndTask", &[], &mut out);
        let at = |id: u32| out[0].1.windows(4).position(|w| w == id.to_le_bytes()).unwrap();
        assert!(at(duration) < at(text));
    }

    #[test]
    fn dates_are_the_readers_backwards() {
        let mut d = Dates::default();
        for text in ["1984-01-01T00:00:00", "2000-02-29T17:00:00", "2027-01-04T08:00:00", "2149-12-31T23:59:00"] {
            let b = d.stamp(Some(text));
            assert_eq!(super::super::bin::stamp_at(&b, 0).map(super::super::bin::Stamp::iso).as_deref(), Some(text));
        }
        assert!(!d.outside && d.stamp(None) == NA && !d.outside);
        assert!(d.stamp(Some("1983-12-31T08:00:00")) == NA && d.outside);
    }

    /// One resource's day off among others' work doesn't split the task; a break of them all does.
    #[test]
    fn a_task_is_split_when_all_its_resources_stop() {
        let xml = "<Project><Resources><Resource><UID>1</UID><Type>1</Type></Resource><Resource><UID>2</UID><Type>1</Type></Resource>\
            <Resource><UID>3</UID><Type>0</Type></Resource></Resources><Assignments>\
            <Assignment><TaskUID>7</TaskUID><ResourceUID>1</ResourceUID></Assignment><Assignment><TaskUID>7</TaskUID><ResourceUID>2</ResourceUID></Assignment>\
            <Assignment><TaskUID>7</TaskUID><ResourceUID>3</ResourceUID></Assignment><Assignment><TaskUID>8</TaskUID><ResourceUID>1</ResourceUID></Assignment>\
            </Assignments></Project>";
        let mut tree = Tree::default();
        xml::walk(xml, &mut tree).map_err(|e| ExportError::Mpp(e.to_string())).unwrap();
        let root = tree.0.pop().unwrap();
        let stops = || Spread { left: vec![(4_800, 100.0), (4_800, 0.0), (4_800, 100.0)], ..Spread::default() };
        assert!(split_tasks(&root, &HashMap::from([((7, 1), stops())])).is_empty());
        assert_eq!(split_tasks(&root, &HashMap::from([((7, 1), stops()), ((7, 2), stops())])), HashMap::from([(7, 0)]));
        // The only one's day typed as none isn't in the duration.
        let typed = Spread { contour: TYPED, under_way: true, left: vec![(4_800, 100.0), (4_800, 0.0), (4_800, 50.0)], ..Spread::default() };
        assert_eq!(split_tasks(&root, &HashMap::from([((8, 1), typed)])), HashMap::from([(8, 4_800)]));
    }

    /// An odd-length value is padded, and the entry after it still reads.
    #[test]
    fn property_lists_pad_odd_values() {
        let b = props(&[(1, true, vec![7]), (2, true, vec![8, 0])]);
        assert_eq!(b.get(8..12), Some([0, 0, 1, 0].as_slice()));
        let back = super::super::bin::props(&b);
        assert_eq!((back.get(&1), back.get(&2)), (Some(&vec![7]), Some(&vec![8, 0])));
    }
}
