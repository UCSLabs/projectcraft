//! The commands that make and change custom reports. None of them touches the tasks, so none
//! schedules the plan again.

use std::panic::{AssertUnwindSafe, catch_unwind};

use serde_json::{Map, Value, json};

use crate::model::{
    ChartKind, Compare, CustomReport, MAX_REPORT_OBJECTS, MAX_REPORT_SPAN, ObjectKind, Project, ReportBy, ReportChart, ReportData, ReportEdge,
    ReportObject, ReportOrder, ReportTable, ReportTheme,
};
use crate::{CmdError, CommandSpec, Session, object, opt_str_param, str_param};

/// What a new report starts with.
pub const TEMPLATES: [&str; 4] = ["Blank", "Chart", "Table", "Comparison"];

impl Session {
    /// [`Session::apply`] for a report: the plan keeps the schedule it has.
    pub(crate) fn report_command(&mut self, spec: &CommandSpec, params: &Value) -> Result<(), CmdError> {
        match spec.id {
            "report.addPicture" => self.add_picture_command(spec, params),
            "report.includeLinks" => self.include_links_command(spec),
            _ => self.report_step(spec, |p| (spec.run)(p, params)),
        }
    }

    pub(crate) fn report_step(&mut self, spec: &CommandSpec, change: impl FnOnce(&mut Project) -> Result<(), CmdError>) -> Result<(), CmdError> {
        let before = self.project.clone();
        let result = catch_unwind(AssertUnwindSafe(|| change(&mut self.project)))
            .unwrap_or_else(|_| Err(CmdError::Params(format!("{} failed unexpectedly; nothing was changed", spec.id))));
        if result.is_ok() {
            // First: a line moved off what it joins goes back, and nothing has changed.
            self.project.reports.iter_mut().for_each(CustomReport::settle);
        }
        if result.is_err() {
            self.project = before;
        } else if self.project.reports != before.reports {
            self.project.drop_unused_pictures();
            self.forget_reports();
            self.keep_step(spec.label, before);
            self.redo.clear();
        }
        result
    }
}

pub(crate) fn named(more: Value, required: &[&str]) -> Value {
    let mut all = json!({"report": {"type": "string", "description": "one of the plan's own reports, by its name in any case"}});
    if let (Some(all), Value::Object(more)) = (all.as_object_mut(), more) {
        all.extend(more);
    }
    let required: Vec<&str> = std::iter::once("report").chain(required.iter().copied()).collect();
    object(all, &required)
}

pub(crate) fn create_schema() -> Value {
    object(
        json!({
            "name": {"type": "string", "description": "what to call it: one line of up to 60 characters, that no other report of the plan has"},
            "template": {"type": "string", "enum": TEMPLATES, "description": "what it starts with; Blank if absent, Comparison is two charts side by side"},
        }),
        &["name"],
    )
}

pub(crate) fn create(p: &mut Project, v: &Value) -> Result<(), CmdError> {
    let mut r = CustomReport::new(str_param(v, "name")?);
    let (wide, tall) = crate::interchange::canvas::paper(p);
    let (wide, tall) = ((wide * 10.0) as i32, (tall * 10.0) as i32);
    let data = || ReportData { by: ReportBy::Tasks, fields: vec!["Work".into(), "Actual Work".into()], level: Some(1), ..ReportData::default() };
    let at = |x: i32, width: i32, title: &str, kind: ObjectKind| ReportObject {
        id: 0,
        x,
        y: 0,
        width,
        clear: 0,
        effects: Default::default(),
        height: 2_600.min(tall),
        title: title.to_owned(),
        alt: String::new(),
        kind,
    };
    let chart = |data| ObjectKind::Chart(ReportChart { chart: ChartKind::Column, data, legend: true, labels: false, solid: false });
    match opt_str_param(v, "template") {
        Some("Chart") => {
            r.add(at(0, wide, "Work", chart(data())))?;
        }
        Some("Table") => {
            let fields = ["Task Name", "Start", "Finish", "% Complete", "Work"].map(str::to_owned).to_vec();
            let table = ReportTable { data: ReportData { fields, level: Some(2), ..data() }, cards: false };
            r.add(at(0, wide, "Tasks", ObjectKind::Table(table)))?;
        }
        Some("Comparison") => {
            let half = wide.saturating_sub(150) / 2;
            r.add(at(0, half, "Work", chart(data())))?;
            let cost = ReportData { fields: vec!["Cost".into(), "Actual Cost".into()], ..data() };
            r.add(at(wide.saturating_sub(half), half, "Cost", chart(cost)))?;
        }
        _ => {}
    }
    Ok(p.add_report(r)?)
}

pub(crate) fn copy_schema() -> Value {
    use crate::interchange::Printout;
    let built_in = [
        Printout::ResourceOverview,
        Printout::ResourceCosts,
        Printout::CostOverview,
        Printout::TaskCosts,
        Printout::CriticalTasks,
        Printout::Milestones,
    ];
    let of = format!("one of the plan's own reports, by its name in any case, or a built-in one: {}", built_in.map(Printout::name).join(", "));
    object(
        json!({
            "report": {"type": "string", "description": of},
            "builtIn": {"type": "boolean", "description": "true: the built-in one, though the plan has one of its own by that name; default false"},
            "name": {"type": "string", "description": "what to call the copy; its name, with a number if there is one, if absent"},
        }),
        &["report"],
    )
}

pub(crate) fn copy(p: &mut Project, v: &Value) -> Result<(), CmdError> {
    use crate::interchange::{Printout, builtin};
    let of = str_param(v, "report")?;
    let own = p.report(of).cloned();
    let built_in = v.get("builtIn").and_then(Value::as_bool).unwrap_or(false);
    let mut r = match own {
        Ok(r) if !built_in => r,
        // One built in, when it is a definition.
        own => match Printout::from_name(of).ok().and_then(|what| builtin::definition(what, p)) {
            Some(r) => r,
            None => return Err(own.map_or_else(CmdError::from, |_| CmdError::Params("there is no such built-in report to copy".into()))),
        },
    };
    r.name = opt_str_param(v, "name").map_or_else(|| p.free_report_name(&r.name), str::to_owned);
    Ok(p.add_report(r)?)
}

pub(crate) fn set_schema() -> Value {
    named(
        json!({
            "name": {"type": "string", "description": "its new name: one line of up to 60 characters, that no other report of the plan has"},
            "theme": {"type": "string", "enum": ReportTheme::NAMES, "description": "the six colours its charts and shapes use"},
        }),
        &[],
    )
}

pub(crate) fn set(p: &mut Project, v: &Value) -> Result<(), CmdError> {
    let mut name = str_param(v, "report")?.to_owned();
    if let Some(to) = opt_str_param(v, "name") {
        p.rename_report(&name, to)?;
        to.clone_into(&mut name);
    }
    if let Some(theme) = opt_str_param(v, "theme") {
        let theme = ReportTheme::ALL.into_iter().find(|t| t.name() == theme).ok_or_else(|| CmdError::Params("there is no such theme".into()))?;
        // As the model keeps it: a name is cleaned.
        p.report_mut(&crate::model::report_name(&name)?)?.theme = theme;
    }
    Ok(())
}

pub(crate) fn delete_schema() -> Value {
    named(json!({}), &[])
}

pub(crate) fn delete(p: &mut Project, v: &Value) -> Result<(), CmdError> {
    Ok(p.delete_report(str_param(v, "report")?)?)
}

const PLACE: &str = "x, y, width and height are in tenths of a point from the top left inside the page's margins (72 points an inch), and the canvas runs on down over as many pages as it needs. title is written over a chart or table; alt describes any object for somebody who can't see it; clear is how far what is behind shows through it, 0 to 100 percent. effects is {shadow: {colour, blur, right, down, clear}, glow: {colour, size}, soft, reflection, bevel, turn}, with lengths in points up to 50, reflection the percent of it shown under it, and turn three degrees: back at the top, away at the right, and round; a Shape or a Picture has any of them, a Text only shadow and glow, a Chart or a Table none, and what is set replaces all it had. ";
const KINDS: &str = "type is Chart, Table, Text, Shape or Picture. A Chart has chart (Column, Stacked Column, Bar, Stacked Bar, Line, Area, Stacked Area, Pie, Doughnut, Radar, Filled Radar, Stock, which takes four fields: open, high, low and close, or Surface, which takes two fields or more), legend, labels and solid (true or false; solid is with depth, for columns, bars, lines, areas and pies), and what it shows; a Table has what it shows, and cards (true: each figure large under its name, for by Project). What they show: by (Tasks, Resources, Time for a chart, Project for a table), fields (a list of names, custom fields by their first ones such as Text1), filter (a list of lists of {field, compare, value}, where compare is a test as view.setFilter has them, such as is greater than: a row passes when it passes every test of any one list), sort and group (lists of up to three {field, descending}), level (tasks down to this outline level; absent: every task that isn't a summary), and over Time period (Days, Weeks, Months, Quarters or Years; absent: what fits), from and to (YYYY-MM-DD) and recorded (true: from the progress records, not by day). A Text has text, size in points, bold, italic, underline, align (Left, Centre or Right), colour, colourTo (what the colour runs to, down each line) and outline (the colour of a line round each letter). A Shape has shape (Rectangle, Ellipse, Line, Arrow, Rounded Rectangle, Triangle, Right Triangle, Diamond, Parallelogram, Trapezoid, Pentagon, Hexagon, Octagon, Star, Cross, Chevron, Block Arrow, Callout or Freeform), fill, fillTo (the colour the fill runs to) at an angle (0 to 359 degrees, 0 from left to right), outline, weight (tenths of a point), up and back (a line goes from the bottom, from the right; any other is turned over that way), and points, each [across, down] in thousandths of its box: where a Callout's tail ends, or what a Freeform goes through, with curved and closed. A Line or Arrow with joinFrom and joinTo, the ids of objects that aren't lines, runs between them wherever they go; when it is added, -1 is the first of the objects added with it, -2 the second. A Picture has picture (what one stored in the plan is known by) or link (where its file is), only when it is added: report.addPicture adds one from a file; and stretch (true: it fills its box whatever its shape). A colour is Theme 1 to Theme 6 or #RRGGBB.";

pub(crate) fn add_schema() -> Value {
    named(
        json!({"objects": {"type": "array", "items": {"type": "object"}, "maxItems": MAX_REPORT_OBJECTS, "description": format!("the objects to put in front of the others; each gets an id of its own. {PLACE}{KINDS}")},
            "pictures": {"type": "array", "items": {"type": "object"}, "maxItems": MAX_REPORT_OBJECTS, "description": "the stored pictures of objects copied from another plan, as its file has them: `id` and `bytes` in base64. To add one from a file, use report.addPicture"}}),
        &["objects"],
    )
}

/// The keys an object of each type has, past those they all have.
fn keys(kind: &str) -> &'static [&'static str] {
    match kind {
        "Chart" => &["chart", "legend", "labels", "solid", "by", "fields", "filter", "sort", "group", "level", "period", "from", "to", "recorded"],
        "Table" => &["cards", "by", "fields", "filter", "sort", "group", "level"],
        "Text" => &["text", "size", "bold", "italic", "underline", "align", "colour", "colourTo", "outline"],
        "Shape" => &["shape", "fill", "fillTo", "angle", "outline", "weight", "up", "back", "points", "curved", "closed", "joinFrom", "joinTo"],
        "Picture" => &["picture", "link", "stretch"],
        _ => &[],
    }
}

/// An object as it is with what is given changed; null puts a setting back to none.
fn changed(from: Value, given: &Map<String, Value>) -> Result<ReportObject, CmdError> {
    let Value::Object(mut all) = from else { return Err(CmdError::Params("an object is a JSON object".into())) };
    let kind = all.get("type").or_else(|| given.get("type")).and_then(Value::as_str).unwrap_or("").to_owned();
    if !ObjectKind::NAMES.contains(&kind.as_str()) || given.get("type").is_some_and(|t| t.as_str() != Some(&kind)) {
        return Err(CmdError::Params(format!("an object's `type` is one of {}, and stays as it was added", ObjectKind::NAMES.join(", "))));
    }
    let every = ["type", "x", "y", "width", "height", "title", "alt", "clear", "effects"];
    for (k, v) in given {
        if !every.contains(&k.as_str()) && !keys(&kind).contains(&k.as_str()) {
            let known: Vec<&str> = every.iter().chain(keys(&kind)).copied().collect();
            let k: String = k.chars().take(60).collect();
            return Err(CmdError::Params(format!("a {kind} has no `{k}`; it has {}", known.join(", "))));
        }
        if v.is_null() {
            all.remove(k);
        } else {
            let mut v = v.clone();
            // A test by the name the filters show it by.
            let tests = (k == "filter").then(|| v.as_array_mut()).flatten().into_iter().flatten();
            for test in tests.filter_map(Value::as_array_mut).flatten().filter_map(|t| t.get_mut("compare")) {
                if let Some(Ok(c)) = test.as_str().map(Compare::from_name) {
                    *test = json!(c);
                }
            }
            all.insert(k.clone(), v);
        }
    }
    let read = serde_json::from_value(Value::Object(all));
    read.map_err(|e| CmdError::Params(format!("the object can't be read: {}", e.to_string().chars().take(200).collect::<String>())))
}

pub(crate) fn add(p: &mut Project, v: &Value) -> Result<(), CmdError> {
    // Those that came with the objects, by the names they had there.
    let mut brought = std::collections::BTreeMap::new();
    for given in v.get("pictures").and_then(Value::as_array).into_iter().flatten().take(MAX_REPORT_OBJECTS) {
        let bad =
            |e: serde_json::Error| CmdError::Params(format!("a picture can't be read: {}", e.to_string().chars().take(200).collect::<String>()));
        let q = serde_json::from_value::<crate::model::Picture>(given.clone()).map_err(bad)?;
        brought.insert(q.id, p.add_picture(&q.bytes)?);
    }
    let stored: Vec<String> = p.pictures.iter().map(|q| q.id.clone()).collect();
    let r = p.report_mut(str_param(v, "report")?)?;
    let list = v.get("objects").and_then(Value::as_array).filter(|l| !l.is_empty());
    let first = u64::from(r.next_id.max(1));
    let mut added = Vec::new();
    for given in list.ok_or_else(|| CmdError::Params("`objects` lists at least one object".into()))? {
        let mut given = given.as_object().cloned().ok_or_else(|| CmdError::Params("each of `objects` is a JSON object".into()))?;
        for end in ["joinFrom", "joinTo"] {
            if let Some(n) = given.get(end).and_then(Value::as_i64).filter(|n| *n < 0) {
                given.insert(end.to_owned(), json!(first.saturating_add(n.unsigned_abs()).saturating_sub(1)));
            }
        }
        let mut new = changed(json!({"id": 0, "x": 0, "y": 0, "width": 3_000, "height": 2_000}), &given)?;
        if let ObjectKind::Picture(q) = &mut new.kind
            && let Some(id) = q.picture.as_mut()
            && let Some(here) = brought.get(id)
        {
            id.clone_from(here);
        }
        if matches!(&new.kind, ObjectKind::Picture(q) if q.picture.as_ref().is_some_and(|id| !stored.contains(id))) {
            return Err(CmdError::Params("the picture isn't in this plan: add it from its file with report.addPicture".into()));
        }
        added.push(r.add(new)?);
    }
    added.into_iter().try_for_each(|id| joins(r, id))?;
    if !brought.is_empty() {
        p.drop_unused_pictures();
    }
    Ok(())
}

/// Refuses a line joined to what isn't there, is a line itself, or is one thing at both ends.
fn joins(r: &CustomReport, id: u32) -> Result<(), CmdError> {
    let ObjectKind::Shape(s) = &r.object(id)?.kind else { return Ok(()) };
    let line = |id: u32| r.object(id).map(|o| matches!(&o.kind, ObjectKind::Shape(s) if s.shape.is_line()));
    for to in [s.join_from, s.join_to].into_iter().flatten() {
        if !s.shape.is_line() || line(to)? {
            return Err(CmdError::Params("joinFrom and joinTo are a Line's or an Arrow's, and name objects that aren't lines".into()));
        }
    }
    if s.join_from.is_some() && s.join_from == s.join_to {
        return Err(CmdError::Params("joinFrom and joinTo are two objects".into()));
    }
    Ok(())
}

pub(crate) fn change_schema() -> Value {
    named(
        json!({
            "object": {"type": "integer", "minimum": 1, "maximum": u32::MAX, "description": "the object's id on the report"},
            "set": {"type": "object", "description": format!("what to change of it; the rest stays, and null puts a setting back to none. {PLACE}{KINDS}")},
        }),
        &["object", "set"],
    )
}

pub(crate) fn change(p: &mut Project, v: &Value) -> Result<(), CmdError> {
    let r = p.report_mut(str_param(v, "report")?)?;
    let id = v.get("object").and_then(Value::as_u64).and_then(|n| u32::try_from(n).ok()).unwrap_or(0);
    let given = v.get("set").and_then(Value::as_object).ok_or_else(|| CmdError::Params("`set` (a JSON object) is required".into()))?;
    if given.contains_key("picture") || given.contains_key("link") {
        return Err(CmdError::Params("a picture isn't changed to another: add that one, and delete this".into()));
    }
    let now = serde_json::to_value(r.object(id)?).map_err(|e| CmdError::Params(e.to_string()))?;
    r.replace(changed(now, given)?)?;
    joins(r, id)
}

fn ids_schema() -> Value {
    json!({"type": "array", "items": {"type": "integer"}, "minItems": 1, "maxItems": MAX_REPORT_OBJECTS, "description": "the objects' ids on the report"})
}

fn ids(v: &Value) -> Result<Vec<u32>, CmdError> {
    let list = v.get("objects").and_then(Value::as_array).filter(|l| !l.is_empty() && l.len() <= MAX_REPORT_OBJECTS);
    let read = |v: &Value| v.as_u64().and_then(|n| u32::try_from(n).ok());
    list.and_then(|l| l.iter().map(read).collect()).ok_or_else(|| CmdError::Params("`objects` lists the ids of objects on the report".into()))
}

pub(crate) fn arrange_schema() -> Value {
    let by = |way: &str| json!({"type": "integer", "minimum": -MAX_REPORT_SPAN, "maximum": MAX_REPORT_SPAN, "description": format!("moves them this many tenths of a point {way}, together, no further than the canvas goes")});
    named(
        json!({
            "objects": ids_schema(),
            "dx": by("right, or left if negative"),
            "dy": by("down, or up if negative"),
            "align": {"type": "string", "enum": ReportEdge::NAMES, "description": "lines them up by this edge or middle of the space they take together"},
            "order": {"type": "string", "enum": ReportOrder::NAMES, "description": "Front and Back: before or behind all the others; Forward and Backward: by one"},
        }),
        &["objects"],
    )
}

pub(crate) fn arrange(p: &mut Project, v: &Value) -> Result<(), CmdError> {
    let r = p.report_mut(str_param(v, "report")?)?;
    let ids = ids(v)?;
    let by = |k: &str| v.get(k).and_then(Value::as_i64).and_then(|n| i32::try_from(n).ok()).unwrap_or(0);
    r.shift(&ids, by("dx"), by("dy"))?;
    if let Some(to) = opt_str_param(v, "align") {
        let edge = ReportEdge::NAMES.iter().position(|n| *n == to).and_then(|i| ReportEdge::ALL.get(i));
        r.line_up(&ids, *edge.ok_or_else(|| CmdError::Params("there is no such edge".into()))?)?;
    }
    if let Some(to) = opt_str_param(v, "order") {
        let order = ReportOrder::NAMES.iter().position(|n| *n == to).and_then(|i| ReportOrder::ALL.get(i));
        r.order(&ids, *order.ok_or_else(|| CmdError::Params("there is no such place".into()))?)?;
    }
    Ok(())
}

pub(crate) fn remove_schema() -> Value {
    named(json!({"objects": ids_schema()}), &["objects"])
}

pub(crate) fn remove(p: &mut Project, v: &Value) -> Result<(), CmdError> {
    Ok(p.report_mut(str_param(v, "report")?)?.remove(&ids(v)?)?)
}
