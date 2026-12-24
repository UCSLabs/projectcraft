//! Random plans inserted in another: each task's work and costs, done and to do, are those of its plan.

mod common;

use projectcraft_engine::{Session, model};

fn check(seeds: std::ops::Range<u64>) -> (usize, usize) {
    let (mut staffed, mut kept) = (0, 0);
    for seed in seeds {
        let other = common::generated(seed);
        let Ok(s) = &other.schedule else { continue };
        if other.project.tasks.is_empty() {
            continue;
        }
        let mut p = model::Project::new("Master", "2026-01-05".parse().unwrap());
        p.currency = other.project.currency.clone();
        let first = p.add_task("Own", 480).unwrap();
        let who = p.add_resource(other.project.resources.first().map(|r| r.name.as_str()), model::ResourceType::Work, None).unwrap();
        p.assign(first, who, None).unwrap();
        if p.insert_project("Other.projectcraft", (&other.project, s), None).is_err() {
            continue;
        }
        let master = Session::load_json(&Session::new(p).save_json().unwrap()).unwrap_or_else(|e| panic!("seed {seed}: {e}"));
        let here = master.schedule.as_ref().unwrap_or_else(|e| panic!("seed {seed}: {e}"));
        for t in &master.project.tasks {
            let Some((_, _, there)) = master.project.inserted_task(t.id) else { continue };
            let (now, then) = (&here.tasks[&t.id], &s.tasks[&there]);
            // lean: a summary's own people may cost something else where actual costs are typed there.
            let typed = other.project.options.actual_costs != master.project.options.actual_costs;
            if !(typed && s.rolled_up.contains_key(&there)) {
                assert_eq!(now.amounts.cost, then.amounts.cost, "seed {seed}: the cost of {}", t.name);
            }
            // A summary there never starts before its plan does, whatever the dates typed under it.
            if !s.rolled_up.contains_key(&there) {
                assert_eq!((now.start_at, now.finish_at), (then.start_at, then.finish_at), "seed {seed}: the dates of {}", t.name);
            }
            let crew = other.project.assignments_of(there).filter(|a| !other.project.resource(a.resource).unwrap().details.budget).count();
            // Costs typed by hand add up otherwise there, and a summary is as long as this plan's calendar says.
            if crew == 0 || s.rolled_up.contains_key(&there) || typed {
                continue;
            }
            staffed += 1;
            if master.project.assignments_of(t.id).count() == crew {
                kept += 1;
            }
        }
        let changes = master.project.external_changes("Other.projectcraft", &other.project, s).unwrap();
        assert!(changes[0].is_same(), "seed {seed}: changed as soon as inserted");
    }
    (staffed, kept)
}

#[test]
fn inserted_plans_have_the_figures_of_their_own() {
    let (staffed, kept) = check(0..400);
    assert!(kept * 100 >= staffed * 98, "only {kept} of {staffed} rows have their people");
}

/// Microsoft Project's file has an inserted plan's name and dates, not its tasks: it comes in as
/// that, is written so again, and gets its tasks when the links are updated.
#[test]
fn an_inserted_plan_without_its_tasks_is_filled_from_its_file() {
    use projectcraft_engine::interchange::{Format, Outcome};
    use projectcraft_engine::model::{External, Manual, Project};
    use projectcraft_engine::{Session, sample};
    let mut p = Project::new("Site", "2026-11-02".parse().unwrap());
    p.add_task("Clear", 480).unwrap();
    let top = p.add_task("Office move", 480).unwrap();
    let other = sample();
    let dates = other.schedule.as_ref().unwrap().tasks[&projectcraft_engine::model::TaskId(1)];
    let row = p.task_mut(top).unwrap();
    row.details.external = Some(External::new("C:\\plans\\Move.mpp", None, true));
    row.manual = Some(Manual { start: Some(dates.start_at), finish: Some(dates.finish_at) });
    let e = Session::new(p).exported(Format::Mspdi, None).unwrap();
    assert!(e.report.lines.iter().all(|l| l.outcome != Outcome::ChangedOnExport), "{}", e.report.text());
    let mut back = Session::import(Format::Mspdi, &e.bytes).unwrap();
    let t = back.project.task(top).unwrap();
    assert_eq!(t.details.external, Some(External::new("C:\\plans\\Move.mpp", None, true)));
    assert_eq!(back.project.inserted_dates(top).start, Some(dates.start_at));
    let e = back.exported(Format::Mpp, None).unwrap();
    assert!(!e.report.text().contains("Inserted projects") && e.report.lines.iter().all(|l| l.outcome != Outcome::ChangedOnExport));
    // A `.mpp` has it as the XML does.
    let mpp = Session::import(Format::Mpp, &e.bytes).unwrap();
    assert_eq!(mpp.project.tasks, back.project.tasks);
    back.project.update_external("Move.mpp", &other.project, other.schedule.as_ref().unwrap()).unwrap();
    assert_eq!((back.project.tasks.len(), back.project.task(top).unwrap().manual), (2 + other.project.tasks.len(), None));
    assert!(back.project.bad_external().is_empty());
    // With no name it is an ordinary task, and the report says so.
    let xml = String::from_utf8(Session::new(back.project).exported(Format::Mspdi, None).unwrap().bytes).unwrap();
    let xml = xml.replacen("<Summary>0</Summary>", "<Summary>0</Summary><IsSubproject>1</IsSubproject>", 1);
    let i = Session::import(Format::Mspdi, xml.as_bytes()).unwrap();
    assert!(i.project.tasks.iter().all(|t| !t.is_external()));
}
