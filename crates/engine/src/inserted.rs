//! Changing an inserted plan from the plan it is in, as Microsoft Project's inserted projects: a
//! command that names only its rows runs on the plan itself, held here until `project.saveInserted`
//! writes it to its own file.

use std::collections::HashMap;
use std::path::{Path, PathBuf};

use serde_json::{Value, json};

use crate::model::{self, Held, TaskId};
use crate::{CmdError, Session};

/// What runs there: what [`model::Project::keep_external`] would refuse here, and what the next
/// update would lose. The rest, such as a row's colours and notes, is this plan's own.
/// lean: not work moved from one resource to another; that is done in the plan's own window.
const THERE: [&str; 39] = [
    "task.rename",
    "task.setDuration",
    "task.setProgress",
    "task.setMilestone",
    "task.setWork",
    "task.setType",
    "task.setPredecessors",
    "task.link",
    "task.unlink",
    "task.shift",
    "task.setPercent",
    "task.setConstraint",
    "task.setActive",
    "task.setMode",
    "task.setDates",
    "task.respectLinks",
    "task.split",
    "task.removeSplits",
    "task.insert",
    "task.insertSummary",
    "task.insertRecurring",
    "task.indent",
    "task.outdent",
    "task.move",
    "task.delete",
    "task.moveToStatusDate",
    "task.setFixedCost",
    "task.setActualCost",
    "task.setDayActualCost",
    "task.setResourceNames",
    "assignment.set",
    "assignment.setContour",
    "assignment.setRateTable",
    "assignment.setUnits",
    "assignment.setWork",
    "assignment.setDayActualWork",
    "assignment.setDayActualCost",
    "assignment.setDayWork",
    "assignment.remove",
];

/// What runs there on one of its resources.
/// lean: not its base calendar, whose number is another there, nor adding or deleting one.
const RESOURCE_THERE: [&str; 9] = [
    "resource.rename",
    "resource.set",
    "resource.setAvailability",
    "resource.setRates",
    "calendar.setWorking",
    "calendar.setWorkingTimes",
    "calendar.addException",
    "calendar.removeException",
    "calendar.setWorkWeeks",
];

/// The most text of inserted plans held here at once, so that the plan saved with them still opens.
const MAX_HELD: usize = 16 * 1024 * 1024;

/// Tells versions of a plan apart (FNV-1a): the same in every build, as it is kept in files.
fn fingerprint(text: &str) -> u64 {
    text.bytes().fold(0xcbf2_9ce4_8422_2325, |h, b| (h ^ u64::from(b)).wrapping_mul(0x0100_0000_01b3))
}

/// The plan at `path`, one that can be written back, and which version it is.
fn read(path: &Path) -> Result<(Session, u64), CmdError> {
    if !path.extension().and_then(|e| e.to_str()).is_some_and(|e| e.eq_ignore_ascii_case(crate::file::EXTENSION)) {
        let name = path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
        return Err(CmdError::Params(format!(
            "{name} can't be changed from here: save it as a .{} file and insert that instead",
            crate::file::EXTENSION
        )));
    }
    let s = Session::open(path)?;
    let base = fingerprint(&s.save_json()?);
    Ok((s, base))
}

/// Which files of the plans inserted here a command may read, though it names only their tasks.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub enum Others {
    /// Any, as for the plan's owner.
    #[default]
    Any,
    None,
    /// Those that lie in this folder, with every link followed.
    In(PathBuf),
}

impl Others {
    fn check(&self, path: &Path) -> Result<(), CmdError> {
        let may = match self {
            Others::Any => true,
            Others::None => false,
            Others::In(folder) => folder.canonicalize().ok().zip(path.canonicalize().ok()).is_some_and(|(folder, path)| path.starts_with(folder)),
        };
        may.then_some(())
            .ok_or_else(|| CmdError::Params("that is in an inserted plan whose file isn't in a folder the owner gave (`--files`)".into()))
    }
}

impl Session {
    /// Holds the files read for inserted plans, and for those inserted in them, to `others`; what it
    /// was before is given back.
    pub fn hold_to(&mut self, others: Others) -> Others {
        // A report drawn for one shows links the other may not read.
        if self.others != others && self.project.report_pictures().any(|q| q.link.is_some()) {
            self.forget_reports();
        }
        std::mem::replace(&mut self.others, others)
    }

    /// The folder this plan is in, where the plans inserted in it are looked for.
    pub fn set_folder(&mut self, folder: Option<&Path>) {
        if self.folder.as_deref() != folder {
            self.folder = folder.map(Path::to_path_buf);
        }
    }

    /// The plan at `path` was looked at: it is there that it is changed.
    pub(crate) fn found(&mut self, path: &Path) {
        if let Some(name) = path.file_name() {
            self.found.insert(name.to_string_lossy().to_lowercase(), path.to_path_buf());
        }
    }

    /// Where the file of an inserted plan is: where it was last looked at, else beside this one.
    pub fn plan_path(&self, plan: &str) -> Option<PathBuf> {
        let name = model::file_name(plan);
        // A name from a file: never a way out of the folder.
        if matches!(name, "" | "." | "..") {
            return None;
        }
        self.found.get(&name.to_lowercase()).cloned().or_else(|| Some(self.folder.as_ref()?.join(name))).filter(|p| crate::disk::is_file(p))
    }

    /// The inserted plan a resource given as a param is of, by its summary task, and its Unique ID there.
    fn resource_there(&self, v: &Value) -> Option<(TaskId, u32)> {
        let from = self.project.inserted_resource(model::ResourceId(u32::try_from(v.as_u64()?).ok()?))?;
        Some((self.project.inserted_plan(&from.plan)?.0, from.id.0))
    }

    /// Runs a command that names only tasks of one inserted plan, or a resource of one, on that
    /// plan. None when it is one for this plan.
    pub(crate) fn run_there(&mut self, id: &str, params: &Value) -> Option<Result<(), CmdError>> {
        if RESOURCE_THERE.contains(&id) {
            let mut theirs = params.clone();
            let who = theirs.get_mut(if id.starts_with("calendar.") { "resource" } else { "id" })?;
            let (top, there) = self.resource_there(who)?;
            *who = json!(there);
            return Some(self.change_there(top, id, params, theirs));
        }
        if !THERE.contains(&id) {
            return None;
        }
        if matches!(id, "task.link" | "task.unlink")
            && let Some(e) = self.links_of_two_plans(params)
        {
            return Some(Err(e));
        }
        let (mut theirs, mut at) = (params.clone(), None);
        for (_, v) in theirs.as_object_mut()?.iter_mut().filter(|(k, _)| matches!(k.as_str(), "id" | "ids" | "before" | "to" | "task" | "tasks")) {
            let each = match v {
                Value::Array(all) => all.as_mut_slice(),
                one => std::slice::from_mut(one),
            };
            for n in each {
                let (top, _, task) = self.project.inserted_task(TaskId(u32::try_from(n.as_u64()?).ok()?))?;
                if *at.get_or_insert(top) != top {
                    return None;
                }
                *n = json!(task.0);
            }
        }
        let top = at?;
        if let Some(v) = theirs.get_mut("resource") {
            // One of this plan's own can't work there, and the command says so.
            let (of, who) = self.resource_there(v)?;
            if of != top {
                return None;
            }
            *v = json!(who);
        }
        Some(self.change_there(top, id, params, theirs))
    }

    /// Links between two tasks of an inserted plan are in it, and those to other tasks here: a
    /// selection with both would be changed in only one of them.
    fn links_of_two_plans(&self, params: &Value) -> Option<CmdError> {
        let ids = crate::ids_param(params).ok()?;
        // Looked up once: a selection can be the whole plan.
        let plan = |t: &model::Task| t.details.external.as_ref().filter(|x| x.inserted && x.task.is_some()).map(|x| x.plan.clone());
        let theirs: HashMap<TaskId, String> = self.project.tasks.iter().filter_map(|t| Some((t.id, plan(t)?))).collect();
        // Each plan's summary once, when a task of it is selected.
        let mut tops: HashMap<&str, Option<TaskId>> = HashMap::new();
        let mut top = |id: &TaskId| {
            let plan = theirs.get(id)?.as_str();
            *tops.entry(plan).or_insert_with(|| self.project.inserted_plan(plan).map(|(top, _)| top))
        };
        let of: Vec<Option<TaskId>> = ids.iter().map(&mut top).collect();
        let first = of.first()?;
        if of.iter().all(|top| top == first) {
            return None;
        }
        let mut seen = std::collections::BTreeSet::new();
        let twice = of.iter().flatten().find(|top| !seen.insert(**top))?;
        let name = self.project.task(*twice).map(|t| t.name.clone()).unwrap_or_default();
        Some(CmdError::Params(format!("select tasks of {name} alone, or one of them with tasks outside it")))
    }

    fn change_there(&mut self, top: TaskId, id: &str, params: &Value, mut theirs: Value) -> Result<(), CmdError> {
        let from = self.project.task(top)?.details.external.clone().ok_or(model::ModelError::NoTask(top))?;
        let (mut there, base) = match &from.held {
            Some(h) => (Session::load_json(&h.text)?, h.base),
            None => {
                let path = self.plan_path(&from.plan).ok_or_else(|| {
                    CmdError::Params(format!(
                        "{} isn't beside this plan: choose it in Project ▸ Links Between Projects to change its tasks here",
                        model::file_name(&from.plan)
                    ))
                })?;
                self.others.check(&path)?;
                read(&path)?
            }
        };
        there.others = self.others.clone();
        if id.ends_with("Cost") && there.project.currency != self.project.currency {
            let (a, b) = (&there.project.currency.code, &self.project.currency.code);
            return Err(CmdError::Params(format!("its costs are in {a} and this plan's in {b}: change them in its own file")));
        }
        if let Some(Value::String(text)) = theirs.get_mut("text").filter(|_| id == "task.setResourceNames") {
            *text = self.project.names_there(&from.plan, &there.project, text);
        }
        let theirs = &theirs;
        there.set_today(self.today);
        let was = there.project.clone();
        let mut follows = None;
        if id == "task.setPredecessors" {
            // Links from tasks of the same plan are there, those from this plan's own here.
            let links = model::parse_preds(crate::str_param(params, "text")?, &self.project.options)?;
            let inner = |l: &model::Link| {
                let (at, _, pred) = self.project.inserted_task(l.pred)?;
                (at == top).then_some(model::Link { pred, ..*l })
            };
            let inside: Vec<model::Link> = links.iter().filter_map(inner).collect();
            let task = crate::id_param(theirs)?;
            // What it follows there of yet other plans isn't said here.
            let kept = |l: &&model::Link| there.project.task(l.pred).is_ok_and(model::Task::is_external);
            let kept: Vec<model::Link> = there.project.task(task)?.preds.iter().filter(kept).copied().collect();
            there.apply(id, |p| Ok(p.set_preds(task, kept.into_iter().chain(inside).collect())?))?;
            follows = Some((crate::id_param(params)?, links));
        } else {
            there.run(id, theirs).or_else(|e| match dated(&there, id, theirs) {
                Some(constraint) => there.run("task.setConstraint", &constraint),
                None => Err(e),
            })?;
        }
        let held = match there.project == was {
            true => from.held,
            false => Some(Held { text: there.save_json()?.into(), base }),
        };
        let others = self.project.tasks.iter().filter(|t| t.id != top).filter_map(|t| t.details.external.as_ref()?.held.as_ref());
        if others.chain(&held).map(|h| h.text.len()).fold(0, usize::saturating_add) > MAX_HELD {
            return Err(CmdError::Params("too much to hold here: save the inserted projects first, or change them in their own files".into()));
        }
        let s = there.schedule.as_ref().map_err(|e| CmdError::Params(e.to_string()))?;
        self.apply_to(id, None, |p| {
            p.change_inserted(top, (&there.project, s), held)?;
            if let Some((task, links)) = follows {
                p.set_preds(task, links)?;
            }
            // One alone loses its links with this plan's own tasks too.
            // lean: a link another inserted plan's own file has comes back when that plan is read again.
            if let ("task.unlink", Ok([one])) = (id, crate::ids_param(params).as_deref()) {
                p.unlink_tasks(&[*one])?;
            }
            Ok(())
        })
    }

    /// `project.saveInserted`: writes the inserted plan `name`, as changed here, to its own file. Not
    /// an edit to undo; what undo goes back to counts from the file as it is now.
    pub(crate) fn save_inserted_command(&mut self, params: &Value) -> Result<(), CmdError> {
        let name = crate::str_param(params, "name")?;
        let short = model::file_name(name).chars().take(100).collect::<String>();
        let (top, held) = self.project.inserted_plan(name).ok_or_else(|| CmdError::Params(format!("{short} isn't inserted here")))?;
        let held = held.cloned().ok_or_else(|| CmdError::Params(format!("nothing of {short} has been changed here")))?;
        let plan = self.project.task(top)?.details.external.as_ref().map(|x| x.plan.clone()).unwrap_or_default();
        let path = match params.get("path").and_then(Value::as_str) {
            Some(p) => PathBuf::from(p),
            None => self.plan_path(&plan).ok_or_else(|| CmdError::Params(format!("{short} isn't beside this plan: say where it is")))?,
        };
        let (now, new) = (read(&path)?.1, Session::load_json(&held.text)?);
        let saved = fingerprint(&new.save_json()?);
        if now != held.base && now != saved {
            return Err(CmdError::Params(format!("{short} has been changed in its own file since: nothing was written there")));
        }
        if now != saved {
            new.save_to(&path)?;
        }
        self.found(&path);
        for p in self.undo.iter_mut().chain(&mut self.redo).map(|(_, p)| p).chain([&mut self.project]) {
            let of = |x: &&mut model::External| x.held.is_some() && x.plan == plan;
            for x in p.tasks.iter_mut().filter_map(|t| t.details.external.as_mut()).filter(of) {
                x.held.iter_mut().for_each(|h| h.base = saved);
            }
        }
        if let Some(x) = self.project.task_mut(top)?.details.external.as_mut() {
            x.held = None;
        }
        self.rows = std::cell::OnceCell::new();
        Ok(())
    }
}

/// A date typed for a task that is scheduled automatically there, as the constraint typing it on
/// such a task sets. Here every row of an inserted plan is held at its dates.
fn dated(there: &Session, id: &str, params: &Value) -> Option<Value> {
    let task = there.project.task(crate::id_param(params).ok()?).ok().filter(|t| id == "task.setDates" && t.manual.is_none())?;
    let (key, kind) = if params.get("start").is_some() { ("start", "SNET") } else { ("finish", "FNET") };
    let day = params.get(key)?.as_str()?.split_whitespace().next()?;
    Some(json!({"id": task.id.0, "type": kind, "date": day}))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A plan of two tasks, with Frame (Steel 2 days, then Bolts 1 day) inserted after the first, in
    /// a folder of their own.
    fn master(name: &str) -> (Session, PathBuf) {
        let dir = std::env::temp_dir().join(format!("projectcraft-held-{}-{name}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("Frame.projectcraft");
        let new = |name: &str| Session::new(model::Project::new(name, "2026-01-05".parse().unwrap()));
        let mut frame = new("Frame");
        for (n, d) in [("Steel", 2), ("Bolts", 1)] {
            frame.run("task.add", &json!({"name": n, "duration": d})).unwrap();
        }
        frame.run("task.setPredecessors", &json!({"id": 2, "text": "1"})).unwrap();
        frame.save_to(&path).unwrap();
        let mut s = new("House");
        for n in ["Order", "Clad"] {
            s.run("task.add", &json!({"name": n, "duration": 1})).unwrap();
        }
        s.run("project.insertProject", &json!({"path": path, "before": 2})).unwrap();
        (s, path)
    }

    fn id(s: &Session, name: &str) -> u32 {
        s.project.tasks.iter().find(|t| t.name == name).unwrap().id.0
    }

    fn finish(s: &Session, name: &str) -> String {
        s.schedule.as_ref().unwrap().tasks[&TaskId(id(s, name))].finish.to_string()
    }

    fn names(s: &Session) -> Vec<&str> {
        s.project.tasks.iter().map(|t| t.name.as_str()).collect()
    }

    const SAVE: &str = "project.saveInserted";

    #[test]
    fn a_summary_goes_over_an_inserted_plans_tasks_there() {
        let (mut s, _) = master("summary");
        s.run("task.insertSummary", &json!({"ids": [id(&s, "Steel"), id(&s, "Bolts")], "name": "Frame up"})).unwrap();
        assert_eq!(names(&s), ["Order", "Frame", "Frame up", "Steel", "Bolts", "Clad"]);
        assert_eq!(s.project.held_plans(), ["Frame.projectcraft"]);
    }

    #[test]
    fn an_inserted_plans_tasks_are_unlinked_moved_and_done_there() {
        let (mut s, _) = master("several");
        let both = [id(&s, "Steel"), id(&s, "Bolts")];
        s.run("task.unlink", &json!({"ids": both})).unwrap();
        assert_eq!(finish(&s, "Bolts"), "2026-01-05");
        s.run("task.shift", &json!({"ids": [both[1]], "weeks": 1})).unwrap();
        assert_eq!(finish(&s, "Bolts"), "2026-01-12");
        s.run("task.link", &json!({"ids": both})).unwrap();
        s.run("task.setPercent", &json!({"ids": [both[0]], "percent": 50})).unwrap();
        assert_eq!(s.project.task(TaskId(both[0])).unwrap().actual_duration, 480);
        // With one of this plan's own: one of theirs, or none is changed.
        let clad = id(&s, "Clad");
        let before = s.project.clone();
        for command in ["task.link", "task.unlink"] {
            let e = s.run(command, &json!({"ids": [both[0], both[1], clad]})).unwrap_err().to_string();
            assert!(e.contains("Frame") && s.project == before, "{e}");
        }
        s.run("task.link", &json!({"ids": [both[1], clad]})).unwrap();
        assert_eq!(s.project.task(TaskId(clad)).unwrap().preds.len(), 1);
        s.run("task.unlink", &json!({"ids": [both[1]]})).unwrap();
        assert!([both[1], clad].iter().all(|t| s.project.task(TaskId(*t)).unwrap().preds.is_empty()));
        assert_eq!(s.project.held_plans(), ["Frame.projectcraft"]);
    }

    #[test]
    fn an_inserted_plan_is_changed_here_and_saved_to_its_file() {
        let (mut s, path) = master("save");
        let clad = id(&s, "Clad");
        s.run("task.setPredecessors", &json!({"id": clad, "text": id(&s, "Bolts").to_string()})).unwrap();
        assert_eq!((finish(&s, "Bolts"), finish(&s, "Clad")), ("2026-01-07".into(), "2026-01-08".into()));
        let before = s.project.clone();
        s.run("task.setDuration", &json!({"id": id(&s, "Steel"), "duration": 4})).unwrap();
        // Bolts follows there, Clad here; the file isn't touched.
        assert_eq!((finish(&s, "Bolts"), finish(&s, "Clad")), ("2026-01-09".into(), "2026-01-12".into()));
        assert_eq!((s.project.held_plans(), id(&s, "Clad")), (vec!["Frame.projectcraft"], clad));
        assert_eq!(finish(&Session::open(&path).unwrap(), "Bolts"), "2026-01-07");
        s.run("edit.undo", &json!({})).unwrap();
        assert_eq!(s.project, before);
        s.run("edit.redo", &json!({})).unwrap();
        // Kept with this plan until it is saved there.
        let mut again = Session::load_json(&s.save_json().unwrap()).unwrap();
        assert_eq!(again.project, s.project);
        assert!(again.run(SAVE, &json!({"name": "Frame.projectcraft"})).is_err(), "not known where it is");
        again.set_folder(path.parent());
        for s in [&mut s, &mut again] {
            s.run(SAVE, &json!({"name": "Frame.projectcraft"})).unwrap();
            assert!(s.project.held_plans().is_empty());
            assert!(s.external_changes(&path).unwrap()[0].is_same());
        }
        assert_eq!(finish(&Session::open(&path).unwrap(), "Bolts"), "2026-01-09");
        assert!(s.run(SAVE, &json!({"name": "Frame.projectcraft"})).is_err(), "nothing is changed");
    }

    #[test]
    fn what_undo_goes_back_to_can_be_saved_again() {
        let (mut s, path) = master("undo");
        for d in [3, 4] {
            s.run("task.setDuration", &json!({"id": id(&s, "Steel"), "duration": d})).unwrap();
        }
        s.run(SAVE, &json!({"name": "Frame.projectcraft"})).unwrap();
        s.run("edit.undo", &json!({})).unwrap();
        s.run(SAVE, &json!({"name": "Frame.projectcraft"})).unwrap();
        assert_eq!(finish(&Session::open(&path).unwrap(), "Bolts"), "2026-01-08");
    }

    #[test]
    fn a_change_made_there_meanwhile_is_never_written_over() {
        let (mut s, path) = master("meanwhile");
        s.run("task.rename", &json!({"id": id(&s, "Steel"), "name": "Mine"})).unwrap();
        let mut there = Session::open(&path).unwrap();
        there.run("task.rename", &json!({"id": 1, "name": "Theirs"})).unwrap();
        there.save_to(&path).unwrap();
        let e = s.run(SAVE, &json!({"name": "Frame.projectcraft"})).unwrap_err().to_string();
        assert!(e.contains("since"), "{e}");
        // Nor are the changes here dropped unasked.
        assert!(s.run("project.updateExternal", &json!({"path": path})).is_err());
        assert!(names(&s).contains(&"Mine"));
        s.run("project.updateExternal", &json!({"path": path, "dropChanges": true})).unwrap();
        assert!(names(&s).contains(&"Theirs") && s.project.held_plans().is_empty());
    }

    #[test]
    fn tasks_come_and_go_and_links_go_where_they_belong() {
        let (mut s, path) = master("rows");
        s.run("task.insert", &json!({"before": id(&s, "Bolts"), "name": "Crane"})).unwrap();
        assert_eq!(names(&s), ["Order", "Frame", "Steel", "Crane", "Bolts", "Clad"]);
        let text = format!("{}, {}", id(&s, "Crane"), id(&s, "Order"));
        s.run("task.setPredecessors", &json!({"id": id(&s, "Bolts"), "text": text})).unwrap();
        let bolts = s.project.task(TaskId(id(&s, "Bolts"))).unwrap();
        assert_eq!(bolts.preds.len(), 2);
        s.run("task.delete", &json!({"ids": [id(&s, "Steel")]})).unwrap();
        // A typed start is a constraint on a task scheduled automatically there.
        s.run("task.setDates", &json!({"id": id(&s, "Crane"), "start": "2026-01-14"})).unwrap();
        assert_eq!(finish(&s, "Bolts"), "2026-01-15");
        s.run(SAVE, &json!({"name": "Frame.projectcraft"})).unwrap();
        let there = Session::open(&path).unwrap();
        assert_eq!(names(&there), ["Crane", "Bolts"]);
        assert_eq!(there.project.tasks[1].preds.len(), 1);
        // Not all of them, nor with this plan's own.
        for ids in [vec![id(&s, "Crane"), id(&s, "Bolts")], vec![id(&s, "Crane"), id(&s, "Clad")]] {
            let before = s.project.clone();
            assert!(s.run("task.delete", &json!({"ids": ids})).is_err());
            assert_eq!(s.project, before);
        }
    }

    #[test]
    fn its_people_and_costs_come_with_it_and_are_changed_there() {
        let (mut s, path) = master("people");
        let mut frame = Session::open(&path).unwrap();
        for (id, params) in [
            ("resource.add", json!({"name": "Ann"})),
            ("resource.set", json!({"id": 1, "standardRate": 1000})),
            ("assignment.add", json!({"task": 1, "resource": 1})),
            ("task.setFixedCost", json!({"id": 1, "amount": 500})),
            ("calendar.addException", json!({"date": "2026-01-06"})),
        ] {
            frame.run(id, &params).unwrap();
        }
        frame.save_to(&path).unwrap();
        s.run("resource.add", &json!({"name": "Ann"})).unwrap();
        s.run("project.updateExternal", &json!({"path": path})).unwrap();
        let steel = id(&s, "Steel");
        let cost = |s: &Session, id: u32| s.schedule.as_ref().unwrap().tasks[&TaskId(id)].amounts.cost;
        assert_eq!((s.project.resource_names(TaskId(steel)).as_str(), cost(&s, steel)), ("Ann (Frame)", 16_500));
        assert_eq!(s.project.calendars.iter().map(|c| c.name.as_str()).collect::<Vec<_>>(), ["Standard (Frame)"]);
        assert!(s.external_changes(&path).unwrap()[0].is_same());
        // A holiday here moves nobody there.
        s.run("calendar.addException", &json!({"date": "2026-01-07"})).unwrap();
        assert_eq!((finish(&s, "Steel"), cost(&s, steel)), ("2026-01-07".into(), 16_500));

        let who = s.project.resources[1].id.0;
        s.run("assignment.setUnits", &json!({"task": steel, "resource": who, "units": "50%"})).unwrap();
        s.run("task.setFixedCost", &json!({"id": steel, "amount": 700})).unwrap();
        s.run("task.setResourceNames", &json!({"id": id(&s, "Bolts"), "text": "Ann (Frame)[25%]"})).unwrap();
        assert_eq!(s.project.resources.len(), 2, "the same Ann");
        let before = s.project.clone();
        for (cmd, params) in [
            ("resource.setBaseCalendar", json!({"id": who})),
            ("resource.delete", json!({"ids": [who]})),
            ("assignment.add", json!({"task": id(&s, "Clad"), "resource": who})),
            ("assignment.add", json!({"task": steel, "resource": 1})),
        ] {
            assert!(s.run(cmd, &params).is_err(), "{cmd}");
            assert_eq!(s.project, before, "{cmd}");
        }
        // So are they themselves: a rate, a day off and a name.
        let was = cost(&s, steel);
        s.run("resource.set", &json!({"id": who, "standardRate": 2000})).unwrap();
        assert_eq!(cost(&s, steel), 2 * was - 700);
        s.run("calendar.addException", &json!({"date": "2026-01-05", "resource": who})).unwrap();
        // Four days at half time, with the 6th off there already.
        assert_eq!(finish(&s, "Steel"), "2026-01-12");
        s.run("resource.rename", &json!({"id": who, "name": "Anna"})).unwrap();
        assert_eq!(s.project.resources[1].name, "Anna");
        s.run("baseline.set", &json!({"slot": 0})).unwrap();
        s.run(SAVE, &json!({"name": "Frame.projectcraft"})).unwrap();
        let there = Session::open(&path).unwrap();
        assert_eq!((cost(&there, 1), cost(&there, 2)), (cost(&s, steel), cost(&s, id(&s, "Bolts"))));
        assert_eq!(there.project.resource_names(TaskId(2)), "Anna[25%]");
        s.run("project.updateExternal", &json!({"path": path})).unwrap();
        assert!(s.project.assignments.iter().all(|a| !a.baselines.is_empty()), "what is saved here stays");
        assert!(Session::load_json(&s.save_json().unwrap()).is_ok_and(|again| again.project == s.project));
        // One of another inserted plan isn't taken for the one of its number there.
        let roof = path.with_file_name("Roof.projectcraft");
        there.save_to(&roof).unwrap();
        s.run("project.insertProject", &json!({"path": roof})).unwrap();
        let other = s.project.resources.last().unwrap().id.0;
        let before = s.project.clone();
        assert!(other != who && s.run("assignment.setUnits", &json!({"task": steel, "resource": other, "units": "10%"})).is_err());
        assert_eq!(s.project, before);
        s.run("edit.undo", &json!({})).unwrap();
        // They go with it.
        s.run("task.delete", &json!({"ids": [id(&s, "Frame")]})).unwrap();
        assert_eq!((s.project.resources.len(), s.project.calendars.len(), s.project.assignments.len()), (1, 0, 0));
    }

    #[test]
    fn what_is_held_is_checked_as_a_file_is() {
        let (mut s, _) = master("hostile");
        let top = TaskId(id(&s, "Frame"));
        let steel = json!({"id": id(&s, "Steel"), "name": "x"});
        for text in ["", "{", "{\"tasks\": 3}", "{\"format_version\": 99}"] {
            s.project.task_mut(top).unwrap().details.external.as_mut().unwrap().held = Some(Held { text: text.into(), base: 0 });
            let before = s.project.clone();
            assert!(s.run("task.rename", &steel).is_err() && s.run(SAVE, &json!({"name": "Frame.projectcraft"})).is_err());
            assert_eq!(s.project, before);
        }
        for plan in ["../Frame.projectcraft/..", "..", ""] {
            assert_eq!(s.plan_path(plan), None);
        }
    }
}
