//! The tools an assistant calls: the list of commands, running one, reading the plan, saving it.

use std::path::Path;

use projectcraft_engine::model::{Outline, duration_text, preds_text};
use projectcraft_engine::{Effect, Others, commands, library};
use serde_json::{Value, json};

use crate::{Allow, Plan, files};

/// Rows of a page: unless asked for, and at most.
const PAGE: usize = 200;
const MAX_PAGE: usize = 1_000;

pub(crate) fn definitions() -> Value {
    let none = json!({"type": "object", "properties": {}, "additionalProperties": false});
    let page = json!({"type": "object", "properties": {
        "from": {"type": "integer", "minimum": 0, "description": "rows to pass over; `next` of the last page"},
        "count": {"type": "integer", "minimum": 1, "maximum": MAX_PAGE, "description": "rows wanted; 200 if absent"},
    }, "additionalProperties": false});
    let reads = json!({"readOnlyHint": true, "openWorldHint": false});
    json!([
        {
            "name": "list_commands",
            "description": "The commands that change or read the plan: id, label, effect (read, edit, destructive, file) and params as JSON Schema. Give `find` to see only those whose id or label has it, such as `baseline`; without it only ids, labels and effects are listed.",
            "inputSchema": {"type": "object", "properties": {"find": {"type": "string"}}, "additionalProperties": false},
            "annotations": reads,
        },
        {
            "name": "run_command",
            "description": "Runs one command. One that fails leaves the plan as it was. edit.undo and edit.redo are commands too.",
            "inputSchema": {"type": "object", "properties": {
                "command": {"type": "string", "description": "its id, such as task.add"},
                "params": {"type": "object", "description": "as its schema in list_commands says"},
            }, "required": ["command"], "additionalProperties": false},
            "annotations": {"readOnlyHint": false, "destructiveHint": true, "openWorldHint": false},
        },
        {"name": "get_project", "description": "The plan as a whole: name, dates, status date, totals.", "inputSchema": none, "annotations": reads},
        {"name": "get_tasks", "description": "The tasks in order with their worked-out dates. `id` is the Unique ID that commands take; `row` is what the window shows as ID.", "inputSchema": page, "annotations": reads},
        {"name": "get_resources", "description": "The resources and which of them have too much to do.", "inputSchema": page, "annotations": reads},
        {
            "name": "get_report",
            "description": "One of the plan's own reports: its objects as the report. commands take them, where each came out (in points; a table is as tall as its rows) and what it couldn't show. A page at a time, with `next` when there are more. With `fields`, the names of the fields its charts and tables can show too.",
            "inputSchema": {"type": "object", "properties": {"name": {"type": "string"}, "fields": {"type": "boolean"}, "from": {"type": "integer", "minimum": 0}, "count": {"type": "integer", "minimum": 1, "maximum": MAX_PAGE}}, "required": ["name"], "additionalProperties": false},
            "annotations": reads,
        },
        {
            "name": "save",
            "description": "Saves the plan to its file, if the owner allowed it; with `copy`, to a new .projectcraft file in the folder the owner gave, and with `includePictures` the pictures its reports link to are stored in the copy.",
            "inputSchema": {"type": "object", "properties": {"copy": {"type": "string"}, "includePictures": {"type": "boolean"}}, "additionalProperties": false},
            "annotations": {"readOnlyHint": false, "destructiveHint": true, "openWorldHint": false},
        },
    ])
}

fn text<'a>(args: &'a Value, key: &str) -> Option<&'a str> {
    args.get(key).and_then(Value::as_str)
}

fn page<T>(all: &[T], args: &Value, row: impl Fn(usize, &T) -> Value, name: &str) -> Value {
    let n = |key: &str| args.get(key).and_then(Value::as_u64).and_then(|n| usize::try_from(n).ok());
    let (from, count) = (n("from").unwrap_or(0), n("count").unwrap_or(PAGE).clamp(1, MAX_PAGE));
    let rows: Vec<Value> = all.iter().enumerate().skip(from).take(count).map(|(i, x)| row(i, x)).collect();
    let next = from.saturating_add(count);
    json!({"total": all.len(), name: rows, "next": (next < all.len()).then_some(next)})
}

impl Plan {
    /// The answer of tool `name`, or why there is none.
    pub(crate) fn call(&mut self, name: &str, args: &Value) -> Result<Value, String> {
        if name == "get_project" {
            self.another = false;
        } else if self.another {
            return Err("nothing was done: the owner has opened another plan in the window since. Read it with get_project first, and its tasks: the numbers you know are of the one before".into());
        }
        match name {
            "list_commands" => Ok(list(text(args, "find"))),
            "run_command" => {
                let none = json!({});
                let params = args.get("params").filter(|p| !p.is_null()).unwrap_or(&none);
                self.run(text(args, "command").ok_or("`command` is missing")?, params)
            }
            "get_project" => Ok(self.project()),
            "get_tasks" => Ok(self.tasks(args)),
            "get_resources" => Ok(self.resources(args)),
            // Its linked pictures too are only from the folder the owner gave.
            "get_report" => {
                let before = self.session.hold_to(self.others());
                let report = self.report(args);
                self.session.hold_to(before);
                report
            }
            "save" => {
                // One misread would write over the plan in place of a copy.
                let none = serde_json::Map::new();
                let args = if args.is_null() { &none } else { args.as_object().ok_or("save's `arguments` must be an object: nothing was saved")? };
                let known = |(k, v): (&String, &Value)| {
                    (k == "copy" && v.is_string()) || (k == "includePictures" && v.is_boolean() && args.contains_key("copy"))
                };
                if !args.iter().all(known) {
                    return Err("save takes only `copy`, the name of a new file, and with it `includePictures`: nothing was saved".into());
                }
                let include = args.get("includePictures").and_then(Value::as_bool).unwrap_or(false);
                self.save(args.get("copy").and_then(Value::as_str), include).map(|to| json!({"saved": to.display().to_string()}))
            }
            _ => Err("there is no such tool".into()),
        }
    }

    /// Runs a command if the owner allows what it does. What decides is the command's own effect and
    /// whether it takes a path, whatever it does with the file.
    fn run(&mut self, id: &str, params: &Value) -> Result<Value, String> {
        let spec = commands().iter().find(|c| c.id == id).ok_or("there is no such command: list_commands has them")?;
        let params = params.clone();
        let names_file = (spec.schema)().pointer("/properties/path").is_some();
        let effect = self.session.effect(id, &params).unwrap_or(spec.effect);
        if self.in_window && id == "file.import" {
            return Err("the plan is open in its owner's window: they open another there".into());
        }
        // These put the plan, or another one's file, out of undo's reach.
        if effect == Effect::Destructive || id == "file.import" {
            self.may(Allow::Destructive, id)?;
        }
        if id == "project.saveInserted" {
            if self.in_window {
                return Err("the plan is open in its owner's window: they save it, and those inserted in it, there".into());
            }
            self.may(Allow::Save, id)?;
        }
        if matches!(id, "project.updatePool" | "project.leavePool") {
            if self.in_window {
                return Err("the plan is open in its owner's window: they update its resource pool there".into());
            }
            self.may(Allow::Save, id)?;
            let mark = self.own.as_ref().and_then(|own| projectcraft_engine::file_mark(&own.path).map(|mark| (own.path.clone(), mark)));
            self.session.set_own_file(mark);
            if id == "project.updatePool" && !self.is_saved()? {
                return Err("save the plan first, with the save tool: the pool is given the work that is in its file, under the ID there".into());
            }
        }
        // The owner's library is outside the plan and undo, and holds reports of their other plans.
        if id.starts_with("library.") {
            self.may(Allow::Save, id)?;
        }
        // A task of an inserted plan is changed in a copy read from that plan's own file.
        let before = self.session.hold_to(self.others());
        let plan_id = self.session.project.plan_id;
        let ran = self.run_held(id, params, effect, names_file);
        self.session.hold_to(before);
        // A copy was saved with an ID of its own, whatever became of the pool.
        if id == "project.updatePool"
            && self.session.project.plan_id != plan_id
            && let Some(own) = &mut self.own
        {
            own.held = crate::fingerprint(self.session.save_json().map_err(|e| e.to_string())?.as_bytes());
        }
        ran?;
        let s = &self.session;
        let report = match id {
            "file.import" => {
                // Another plan now: never saved over this one's file.
                self.own = None;
                s.import_report().map(|r| r.text())
            }
            "file.export" | "file.exportCheck" => s.export_report().map(|r| r.text()),
            "library.use" | "report.openFile" | "report.copyFrom" => s.brought().map(library::Brought::text).filter(|t| !t.is_empty()),
            "library.save" | "report.saveFile" => s.left_linked_text(),
            "app.checkForUpdates" => Some("The window is checking, and tells its owner what it finds.".into()),
            "project.checkSpelling" => Some(s.misspelt_text()),
            "project.level" => s.level_report().map(|r| r.text(&s.project)),
            "chain.start" => Some(s.chain_text()),
            "chain.simulate" => s.simulated().map(|r| r.text(&s.project)),
            "project.shareResources" | "project.refreshPool" => s.pool_refresh().map(|r| r.text()),
            "project.checkPool" | "project.updatePool" => s.pool_change().map(|c| c.text()),
            "file.compare" => s.comparison().map(projectcraft_engine::model::compare_text),
            "edit.copy" | "edit.cut" => s.clipboard_text().map(str::to_owned),
            _ => None,
        };
        let levelled = s.auto_levelled().map(|r| r.text(&s.project));
        let report = [report, levelled].into_iter().flatten().reduce(|a, b| format!("{a}\n{b}"));
        let finish = s.schedule.as_ref().map(|d| d.finish.to_string());
        Ok(match finish {
            Ok(finish) => json!({"done": id, "report": report, "projectFinish": finish}),
            Err(e) => json!({"done": id, "report": report, "cannotSchedule": e.to_string()}),
        })
    }

    /// Runs a command allowed so far, on a file only where files are allowed.
    fn run_held(&mut self, id: &str, mut params: Value, effect: Effect, names_file: bool) -> Result<(), String> {
        if names_file {
            let files = files::folder(self.policy.files.as_ref())?;
            let given = text(&params, "path").ok_or("say which file with `path`")?.to_owned();
            let session = &mut self.session;
            let mut run = |path: &Path| {
                let path = path.to_str().ok_or("the folder's name can't be used")?;
                if let Some(all) = params.as_object_mut() {
                    all.insert("path".into(), json!(path));
                }
                session.run(id, &params).map_err(|e| e.to_string())
            };
            match id {
                "file.export" | "report.saveFile" => files.new_file(&given, run),
                // It writes nothing, so it needs only a name that could be written.
                "file.exportCheck" => run(&files.new_path(&given)?),
                _ => run(&files.existing(&given)?),
            }
        } else if effect == Effect::File && !id.starts_with("library.") {
            Err(format!("{id} isn't for assistants: the owner does it in the window"))
        } else {
            self.session.run(id, &params).map_err(|e| e.to_string())
        }
    }

    /// Which other files an assistant's call may read.
    fn others(&self) -> Others {
        self.policy.files.as_ref().map_or(Others::None, |f| Others::In(f.root().to_path_buf()))
    }

    fn report(&self, args: &Value) -> Result<Value, String> {
        use projectcraft_engine::interchange::report_data::field_names;
        use projectcraft_engine::model::ReportBy;
        let r = self.session.project.report(text(args, "name").ok_or("`name` is missing")?).map_err(|e| e.to_string())?;
        let drawn = self.session.report_canvas(&r.name, Default::default());
        let drawn = drawn.as_deref().map(Vec::as_slice).unwrap_or_default();
        let place = |id: u32| {
            let d = drawn.iter().find(|d| d.id == id)?;
            Some(json!({ "x": d.x, "y": d.y, "width": d.width, "height": d.height, "warnings": d.warnings, "cutInPrint": d.cut}))
        };
        let mut out = page(&r.objects, args, |_, o| json!({"object": o, "drawn": place(o.id)}), "objects");
        out["name"] = json!(r.name);
        out["theme"] = json!(r.theme);
        if args.get("fields").and_then(Value::as_bool) == Some(true) {
            out["fields"] = json!({
                "Tasks": field_names(ReportBy::Tasks, false),
                "Resources": field_names(ReportBy::Resources, false),
                "Time": field_names(ReportBy::Time, true),
                "Project": field_names(ReportBy::Project, false),
            });
        }
        Ok(out)
    }

    fn project(&self) -> Value {
        let (p, s) = (&self.session.project, self.session.schedule.as_ref());
        let money = |n| p.currency.format(n);
        json!({
            "name": p.name,
            "start": p.start.to_string(),
            "scheduledFrom": if p.finish.is_some() { "finish" } else { "start" },
            "finish": s.ok().map(|s| s.finish.to_string()),
            "statusDate": p.status_date.map(|d| d.to_string()),
            "reports": p.reports.iter().map(|r| json!({"name": r.name, "objects": r.objects.len()})).collect::<Vec<_>>(),
            "progressRecords": p.records().map(|r| json!({
                "statusDate": r.date.to_string(),
                "percentComplete": r.total.percent_complete,
                "finish": r.total.finish.date.to_string(),
                "cost": money(r.total.cost),
                "actualCost": money(r.total.actual_cost),
                "plannedValue": money(r.total.planned_value),
                "earnedValue": money(r.total.earned_value),
            })).collect::<Vec<_>>(),
            "tasks": p.tasks.len(),
            "resources": p.resources.len(),
            "cost": money(p.total_cost(s.ok())),
            "actualCost": s.ok().map(|s| money(s.totals.actual_cost)),
            "cannotSchedule": s.err().map(ToString::to_string),
            "canUndo": self.session.can_undo(),
            "canRedo": self.session.can_redo(),
            "file": self.own.as_ref().and_then(|o| o.path.file_name()).map(|n| n.to_string_lossy().into_owned()),
        })
    }

    fn tasks(&self, args: &Value) -> Value {
        let p = &self.session.project;
        let s = self.session.schedule.as_ref().ok();
        let outline = Outline::of(p);
        let row = |i: usize, t: &projectcraft_engine::model::Task| {
            let d = s.and_then(|s| s.tasks.get(&t.id));
            let length = d.filter(|_| outline.is_summary(i)).map_or(t.duration, |d| d.actual_duration.saturating_add(d.remaining_duration));
            json!({
                "id": t.id.0,
                "row": i + 1,
                "name": t.name,
                "level": outline.levels.get(i),
                "summary": outline.is_summary(i),
                "duration": duration_text(length, t.duration_unit, &p.options),
                "start": d.map(|d| d.start.to_string()),
                "finish": d.map(|d| d.finish.to_string()),
                "percentComplete": d.map(|d| d.percent_complete),
                "critical": d.map(|d| d.critical),
                "deadlineMissed": d.map(|d| d.deadline_missed),
                "inactive": d.map(|d| d.inactive),
                "predecessors": preds_text(&t.preds, &p.options),
                "resources": p.resource_names(t.id),
                "cost": d.map(|d| p.currency.format(d.amounts.cost)),
            })
        };
        page(&p.tasks, args, row, "tasks")
    }

    fn resources(&self, args: &Value) -> Value {
        let p = &self.session.project;
        let usage = self.session.usage().ok();
        let row = |_: usize, r: &projectcraft_engine::model::Resource| {
            json!({
                "id": r.id.0,
                "name": r.name,
                "type": r.kind.name(),
                "group": r.group,
                "maxUnitsPercent": f64::from(p.max_units(r)) / 100.0,
                "standardRate": p.currency.format(r.standard_rate),
                "overallocated": usage.map(|u| u.is_overallocated(r.id)),
            })
        };
        page(&p.resources, args, row, "resources")
    }
}

fn list(find: Option<&str>) -> Value {
    let find = find.map(str::to_lowercase).filter(|f| !f.trim().is_empty());
    let wanted = |c: &&projectcraft_engine::CommandSpec| {
        find.as_ref().is_none_or(|f| c.id.to_lowercase().contains(f.trim()) || c.label.to_lowercase().contains(f.trim()))
    };
    let each = commands().iter().filter(wanted).map(|c| {
        let mut one = json!({"id": c.id, "label": c.label, "effect": c.effect.as_str()});
        if let (Some(_), Some(o)) = (&find, one.as_object_mut()) {
            o.insert("params".into(), (c.schema)());
        }
        one
    });
    json!({"commands": each.collect::<Vec<_>>()})
}
