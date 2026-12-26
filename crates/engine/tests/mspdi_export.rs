//! Microsoft Project XML export round trips: export → import → export is byte for byte the same,
//! and import → export → import gives the same project, over generated projects (every field
//! the export writes, with hostile text) and the import fixtures.

mod common;

use common::generated;
use projectcraft_engine::Session;
use projectcraft_engine::interchange::{self, Format, Outcome};
use projectcraft_engine::model::{Column, Columns, Date, DurationUnit, Link, LinkKind, Outline, Project, ResourceType, UnitsFormat};
use proptest::prelude::*;
use proptest::test_runner::RngSeed;

/// The stretches of an assignment's days typed, those at the same rate as one.
fn one_rate(a: &projectcraft_engine::model::Assignment) -> Option<Vec<(i64, i64)>> {
    let mut out: Vec<(i64, i64)> = Vec::new();
    for &(length, work) in a.shape.as_ref()?.parts() {
        match out.last_mut().filter(|l| (l.1 * length - work * l.0).abs() <= length + l.0) {
            Some(last) => *last = (last.0 + length, last.1 + work),
            None => out.push((length, work)),
        }
    }
    Some(out)
}

/// What an export → import keeps of `like`: everything but the counters the file has no place
/// for, with names trimmed of spaces at their ends, as the importer reads every name.
fn comparable(mut p: Project, like: &Project) -> Project {
    for (t, l) in p.tasks.iter_mut().zip(&like.tasks) {
        if t.name == l.name.trim() {
            t.name = l.name.clone();
        }
    }
    // A project without a name is written with the name an import gives one.
    if p.name == like.name.trim() || (like.name.trim().is_empty() && p.name == "Imported project") {
        p.name = like.name.clone();
    }
    // MSPDI holds an assignment's work and units, not how long it lasts: that is worked out again
    // as work ÷ units (or the task's duration when the work fits it), which can be a minute from
    // what the project held when its work was rounded to the minute.
    for (a, l) in p.assignments.iter_mut().zip(&like.assignments) {
        if a.units == l.units && a.work == l.work && (a.duration - l.duration).abs() <= 1 {
            a.duration = l.duration;
        }
        // A contour goes out as its days once work has begun, which the report says.
        let begun = like.task(l.task).is_ok_and(|t| t.actual_start.is_some());
        if begun && !l.contour.is_flat() && l.shape.is_none() && a.shape.is_some() {
            (a.contour, a.shape) = (l.contour, None);
        }
        // The work done by anyone on it is said, where the days would round it to another minute.
        if begun && like.assignments.iter().any(|x| x.task == l.task && !x.contour.is_flat()) {
            a.actual_work = l.actual_work;
        }
        // Two stretches of days typed at one rate, where the work done ends between them, are one.
        if a.shape != l.shape && one_rate(a) == one_rate(l) {
            a.shape = l.shape.clone();
        }
    }
    // A resource's own weekday the same as the project's reads back as following the project's.
    for (r, l) in p.resources.iter_mut().zip(&like.resources) {
        for (i, (day, want)) in r.calendar.week.iter_mut().zip(&l.calendar.week).enumerate() {
            if day.is_none() && want.as_deref() == Some(like.calendar.weekday_times(i)) {
                *day = want.clone();
            }
        }
    }
    // MSPDI's Milestone flag is yes or no: a mark that says what the duration does already
    // reads back as unset, and a summary has none.
    let outline = Outline::of(like);
    for (row, (t, l)) in p.tasks.iter_mut().zip(&like.tasks).enumerate() {
        let auto = l.duration == 0;
        if t.milestone.is_none() && (l.milestone == Some(auto) || outline.is_summary(row)) {
            t.milestone = l.milestone;
        }
        // A value a roll-up hides isn't written.
        if outline.is_summary(row) {
            t.details.custom.extend(l.details.custom.iter().filter(|(f, _)| like.rollup(**f).is_some()).map(|(f, v)| (*f, v.clone())));
        }
    }
    // An exception every few weeks takes the file's one first day of the week.
    p.options.periods.week_start = like.options.periods.week_start;
    // The schema has no field for when a baseline was saved.
    p.baselines_saved = like.baselines_saved.clone();
    // The view settings ride on the tasks: a plan without tasks has nowhere for them.
    if like.tasks.is_empty() {
        p.columns = like.columns.clone();
        p.options.units_format = like.options.units_format;
    }
    p.next_id = like.next_id;
    p.next_resource_id = like.next_resource_id;
    p
}

/// The first part of two projects that differs, to read a failure by.
fn difference(a: &Project, b: &Project) -> String {
    let parts = |p: &Project| -> Vec<String> {
        let mut v = vec![format!("{:?} {:?} {:?} {:?}", p.name, p.start, p.options, p.currency), format!("{:?}", p.calendar)];
        v.extend(p.tasks.iter().map(|t| format!("{t:?}")));
        v.extend(p.resources.iter().map(|r| format!("{r:?}")));
        v.extend(p.assignments.iter().map(|x| format!("{x:?}")));
        v
    };
    let (pa, pb) = (parts(a), parts(b));
    pa.iter()
        .zip(&pb)
        .find(|(x, y)| x != y)
        .map_or_else(|| format!("{} parts vs {}", pa.len(), pb.len()), |(x, y)| format!("\n  got  {x}\n  want {y}"))
}

/// The first line two files differ on, with the lines before it.
fn first_line_difference(a: &str, b: &str) -> String {
    let (la, lb): (Vec<&str>, Vec<&str>) = (a.lines().collect(), b.lines().collect());
    let i = la.iter().zip(&lb).position(|(x, y)| x != y).unwrap_or(la.len().min(lb.len()));
    let from = i.saturating_sub(12);
    format!("line {}:\n{}\n  got  {:?}\n  want {:?}", i + 1, lb[from..i].join("\n"), la.get(i), lb.get(i))
}

fn round_trip(s0: &Session) -> Result<(), TestCaseError> {
    // A break a late predecessor gives a task in progress goes out as its own.
    let mut whole = s0.schedule.as_ref().map_or_else(|_| s0.project.clone(), |s| s0.project.with_waits(s).into_owned());
    // Work typed by day goes out as its duration has since stretched it.
    whole.assignments.iter_mut().for_each(projectcraft_engine::model::Assignment::settle_shape);
    let mut moved = false;
    if let Ok(s) = &s0.schedule {
        whole = whole.with_elapsed_delays(Some(s)).into_owned();
        // A summary held to a finish holds its tasks where the first of them gets there: with a
        // delay in calendar time, minutes from where one of working time did.
        moved = projectcraft_engine::model::schedule(&whole).is_ok_and(|now| now.tasks != s.tasks);
        whole.settle_actual_work(s);
    }
    let e = interchange::export(Format::Mspdi, &s0.project, s0.schedule.as_ref().ok()).unwrap();
    let changed: Vec<_> = e.report.lines.iter().filter(|l| l.outcome == Outcome::ChangedOnExport).collect();
    prop_assert!(changed.is_empty(), "the export check explains every difference:\n{}", e.report.text());
    if moved {
        return Ok(());
    }
    // Said to come back otherwise: a minute of work out, which a part-time one's duration, and a
    // summary's over it, show; or days typed on a split task
    // whose work has begun, spread evenly.
    // Or the start of a plan worked back from its finish, by delays now in calendar time.
    // lean: exact once the breaks are parted where the work done ends too.
    if e.report
        .lines
        .iter()
        .any(|l| ["Assignment durations", "Work typed by day", "Days without work", "Project start"].contains(&l.feature.as_str()))
    {
        return Ok(());
    }
    let x0 = s0.export(Format::Mspdi).unwrap();
    let s1 = Session::import(Format::Mspdi, x0.as_bytes()).unwrap();
    let report = s1.import_report().unwrap();
    // Dates and actual costs the export says are worked out otherwise are said again.
    let known = |l: &interchange::ReportLine| match l.feature.as_str() {
        "Start and finish" => e.report.lines.iter().any(|x| x.feature == l.feature),
        "Actual cost" | "Assignment actual cost" => e.report.lines.contains(l),
        _ => false,
    };
    prop_assert!(report.lines.iter().all(known), "{}\n{x0}", report.text());
    let mut back = comparable(s1.project.clone(), &whole);
    // Its days have room made for the overtime left, which the report says: as long, and as much work.
    if e.report.lines.iter().any(|l| l.feature == "Overtime by day") {
        for (a, l) in back.assignments.iter_mut().zip(&whole.assignments).filter(|(a, _)| a.overtime > 0) {
            if a.shape.as_ref().map(|x| x.minutes()) == l.shape.as_ref().map(|x| x.minutes()) {
                // What was done may then be what its days say, or not: the second export has it the same.
                (a.shape, a.actual_work) = (l.shape.clone(), l.actual_work);
            }
        }
    }
    prop_assert!(back == whole, "export → import is the same project: {}\n{x0}", difference(&back, &whole));
    // Said to be worked out otherwise: dates a minute's rounding moves, and what a contour's days
    // cost, or its overtime's, where a rate changes among them.
    if e.report.lines.iter().any(|l| ["Start and finish", "Work contour", "Overtime by day"].contains(&l.feature.as_str())) {
        return Ok(());
    }
    let x1 = s1.export(Format::Mspdi).unwrap();
    prop_assert!(x1 == x0, "export → import → export is byte for byte the same; first difference: {}", first_line_difference(&x1, &x0));
    let s2 = Session::import(Format::Mspdi, x1.as_bytes()).unwrap();
    prop_assert_eq!(&s2.project, &s1.project, "import → export → import is the same project");
    Ok(())
}

proptest! {
    // The same plans each time, so a change is what fails it; `many_more_plans_round_trip` looks for others.
    #![proptest_config(ProptestConfig { cases: 500, rng_seed: RngSeed::Fixed(20_261_226), ..ProptestConfig::default() })]

    #[test]
    fn generated_projects_round_trip_exactly(seed in any::<u64>(), shown in proptest::collection::vec(any::<bool>(), Column::ALL.len()), decimal in any::<bool>()) {
        let mut s = generated(seed);
        // The view settings ride in ProjectCraft's own field: any columns, either units format.
        s.project.columns = Columns::new(Column::ALL.into_iter().zip(&shown).filter(|(_, on)| **on).map(|(c, _)| c));
        s.project.options.units_format = if decimal { UnitsFormat::Decimal } else { UnitsFormat::Percentage };
        round_trip(&s)?;
    }
}

/// Sixty thousand plans, minutes of work: `cargo test --release -p projectcraft-engine --test
/// mspdi_export -- --ignored`. The few that fail lose a minute's rounding, which the export says.
#[test]
#[ignore = "a wide search, not a gate"]
fn many_more_plans_round_trip() {
    let seed = |i: u64| i.wrapping_mul(0x9E37_79B9_7F4A_7C15) ^ 0x5DEE_CE66;
    let failed: Vec<(u64, String)> = std::thread::scope(|s| {
        let part = |k: u64| (0..5_000).filter_map(move |n| round_trip(&generated(seed(n * 12 + k))).err().map(|e| (seed(n * 12 + k), e.to_string())));
        let parts: Vec<_> = (0..12).map(|k| s.spawn(move || part(k).collect::<Vec<_>>())).collect();
        parts.into_iter().flat_map(|p| p.join().unwrap()).collect()
    });
    assert!(failed.is_empty(), "{} failed: {failed:#?}", failed.len());
}

/// Plans that once didn't come back, or did without the export saying how.
#[test]
fn plans_that_failed_once_round_trip() {
    let seeds = [
        // A contour across a change of rate, begun: its days cost otherwise in the file.
        9697215679664331505,
        // Work done that ends a minute into a stretch of a day.
        9238300971890356343,
        // Typed days on a split task, begun.
        3258338567460135033,
    ];
    for seed in seeds {
        round_trip(&generated(seed)).unwrap_or_else(|e| panic!("{seed}: {e}"));
    }
}

/// A task of another plan stays one through Microsoft Project XML, with its link; and a file that
/// links to it as its own plan's, by the plan's name, is read the same.
#[test]
fn a_task_of_another_plan_is_kept() {
    let mut s = projectcraft_engine::sample();
    let other = projectcraft_engine::sample();
    let path = std::env::temp_dir().join(format!("projectcraft-xml-linked-{}.projectcraft", std::process::id()));
    std::fs::write(&path, other.save_json().unwrap()).unwrap();
    let done = s.run("task.linkExternal", &serde_json::json!({"id": 3, "path": path.display().to_string(), "predecessor": 5}));
    std::fs::remove_file(&path).unwrap();
    done.unwrap();
    let ghost = s.project.tasks.iter().find(|t| t.is_external()).unwrap().id;
    let xml = std::env::temp_dir().join(format!("projectcraft-xml-linked-{}.xml", std::process::id()));
    s.run("file.export", &serde_json::json!({"format": "mspdi", "path": xml.display().to_string()})).unwrap();
    let text = std::fs::read_to_string(&xml).unwrap();
    let plan = path.file_name().unwrap().to_string_lossy();
    let own = format!("<PredecessorUID>{}</PredecessorUID>", ghost.0);
    assert_eq!(text.matches(&own).count(), 1);
    let at = text.find(&own).unwrap();
    let (before, after) = text.split_at(at);
    let theirs = after.replacen(&own, "<PredecessorUID>-65535</PredecessorUID>", 1).replacen(
        "<CrossProject>0</CrossProject>",
        &format!("<CrossProject>1</CrossProject><CrossProjectName>{plan}\\5</CrossProjectName>"),
        1,
    );
    for text in [text.clone(), format!("{before}{theirs}")] {
        std::fs::write(&xml, text).unwrap();
        let back = projectcraft_engine::Session::import_file(&xml, None).unwrap();
        let t = back.project.task(ghost).unwrap();
        assert_eq!(t.details.external.as_ref().unwrap().plan, plan);
        assert_eq!(
            back.project.task(projectcraft_engine::model::TaskId(3)).unwrap().preds,
            s.project.task(projectcraft_engine::model::TaskId(3)).unwrap().preds
        );
        assert_eq!(back.schedule.as_ref().unwrap().finish, s.schedule.as_ref().unwrap().finish);
    }
    std::fs::remove_file(&xml).unwrap();
}

/// An inserted plan's tasks go as the plan's own, with the same dates and cost.
#[test]
fn an_inserted_plan_is_exported_as_tasks() {
    let mut s = projectcraft_engine::sample();
    let file = |kind: &str| std::env::temp_dir().join(format!("projectcraft-xml-inserted-{}.{kind}", std::process::id()));
    let (path, xml) = (file("projectcraft"), file("xml"));
    std::fs::write(&path, s.save_json().unwrap()).unwrap();
    s.run("project.insertProject", &serde_json::json!({"path": path.display().to_string(), "before": 4})).unwrap();
    std::fs::remove_file(&path).unwrap();
    let again = projectcraft_engine::Session::load_json(&s.save_json().unwrap()).unwrap();
    assert_eq!(again.project, s.project);
    s.run("file.export", &serde_json::json!({"format": "mspdi", "path": xml.display().to_string()})).unwrap();
    let back = projectcraft_engine::Session::import_file(&xml, None).unwrap();
    std::fs::remove_file(&xml).unwrap();
    assert!(back.project.tasks.len() == 17 && back.project.tasks.iter().all(|t| !t.is_external()));
    let (a, b) = (s.schedule.as_ref().unwrap(), back.schedule.as_ref().unwrap());
    assert_eq!((a.finish, a.totals.cost), (b.finish, b.totals.cost));
}

/// So does one that follows a task here, which still moves nothing.
#[test]
fn a_follower_in_another_plan_is_kept() {
    let dir = std::env::temp_dir();
    let file = |what: &str, kind: &str| dir.join(format!("projectcraft-xml-{what}-{}.{kind}", std::process::id()));
    let (own, theirs, xml) = (file("own", "projectcraft"), file("follows", "projectcraft"), file("follower", "xml"));
    let (mut s, mut other) = (projectcraft_engine::sample(), projectcraft_engine::sample());
    let finish = s.schedule.as_ref().unwrap().finish;
    std::fs::write(&own, s.save_json().unwrap()).unwrap();
    other.run("task.linkExternal", &serde_json::json!({"id": 3, "path": own.display().to_string(), "predecessor": 8, "lag": "3d"})).unwrap();
    std::fs::write(&theirs, other.save_json().unwrap()).unwrap();
    let name = own.file_name().unwrap().to_string_lossy();
    s.run("project.showFollowers", &serde_json::json!({"path": theirs.display().to_string(), "name": name})).unwrap();
    s.run("file.export", &serde_json::json!({"format": "mspdi", "path": xml.display().to_string()})).unwrap();
    let back = projectcraft_engine::Session::import_file(&xml, None).unwrap();
    for f in [own, theirs, xml] {
        std::fs::remove_file(f).unwrap();
    }
    let row = |s: &Session| s.project.tasks.iter().find(|t| t.is_external()).unwrap().clone();
    let (was, now) = (row(&s), row(&back));
    assert_eq!((was.preds.len(), &was.preds, was.manual), (1, &now.preds, now.manual));
    for s in [&s, &back] {
        let sch = s.schedule.as_ref().unwrap();
        assert!(sch.finish == finish && sch.tasks[&was.id].finish > finish);
    }
}

/// Work typed by day comes back from Microsoft Project XML as it was; on a task split as a whole
/// too, on the same days, with the day off before it part of the break. Once work has begun, the report says
/// it is evened out.
#[test]
fn typed_days_on_a_split_task_come_back() {
    let mut s = projectcraft_engine::sample();
    let day = |s: &mut Session, date: &str, work: u32| {
        s.run("assignment.setDayWork", &serde_json::json!({"task": 5, "resource": 2, "date": date, "work": work})).unwrap();
    };
    day(&mut s, "2026-11-10", 0);
    day(&mut s, "2026-11-12", 7);
    let text = s.export(Format::Mspdi).unwrap();
    assert!(text.contains("<WorkContour>8</WorkContour>"));
    let back = Session::import(Format::Mspdi, text.as_bytes()).unwrap();
    let cabling = |s: &Session| s.project.assignments.iter().find(|a| a.task.0 == 5).cloned();
    assert!(cabling(&s).unwrap().shape.is_some());
    assert_eq!(cabling(&back), cabling(&s));

    s.run("task.split", &serde_json::json!({"id": 5, "stop": "2026-11-11", "resume": "2026-11-12"})).unwrap();
    let e = s.exported(Format::Mspdi, None).unwrap();
    let said = |e: &interchange::Export, what: &str| e.report.lines.iter().any(|l| l.feature == what);
    assert!(said(&e, "Days without work") && !said(&e, "Work typed by day"), "{}", e.report.text());
    assert!(e.report.lines.iter().all(|l| l.outcome != Outcome::ChangedOnExport), "{}", e.report.text());
    let days = |s: &Session| s.usage().unwrap().resources.iter().flat_map(|r| r.assignments.clone()).collect::<Vec<_>>();
    let back = Session::import(Format::Mspdi, &e.bytes).unwrap();
    assert_eq!((days(&back), back.project.tasks[4].splits.len()), (days(&s), 1));

    s.run("task.setProgress", &serde_json::json!({"id": 5, "percent": 20})).unwrap();
    let e = s.exported(Format::Mspdi, None).unwrap();
    assert!(said(&e, "Work typed by day"), "{}", e.report.text());
}

/// Day by day, every plan's costs and work done add up to its amounts exactly.
#[test]
fn days_add_up_to_the_amounts() {
    for seed in 0..400 {
        let s = generated(seed);
        let (Ok(all), Ok(days)) = (s.schedule.as_ref(), s.day_amounts()) else { continue };
        let sum = |d: &std::collections::BTreeMap<_, i64>| d.values().sum::<i64>();
        for (key, d) in &days.assignments {
            let a = all.assignment_amounts.get(key).copied().unwrap();
            assert_eq!((sum(&d.cost), sum(&d.actual_cost)), (a.cost, a.actual_cost), "seed {seed} {key:?}");
            let work =
                matches!(s.project.assignments_of(key.0).find(|x| x.resource == key.1).unwrap().units, projectcraft_engine::model::Units::Work(_));
            assert!(!work || sum(&d.actual_work) == a.actual_work, "seed {seed} {key:?}");
        }
        let total: i64 = days.assignments.values().chain(days.fixed.values()).map(|d| sum(&d.cost)).sum();
        assert_eq!(total, all.totals.cost, "seed {seed}");
    }
}

/// Plans that once didn't round trip: an assignment's duration a minute from its work ÷ units
/// (53 minutes at 50%; an effort-driven Fixed Work task's work shared out rounded), material
/// and cost resources, and every kind of text; work typed by day, since stretched, over a change of rate.
#[test]
fn plans_that_once_failed_round_trip() {
    for seed in
        [12171069806144644276, 12171255513429957426, 16235999543351105870, 2118350416455198788, 9653999539, 5239053456218871172, 5070594058828440244]
    {
        round_trip(&generated(seed)).unwrap();
    }
}

/// A resource weekday set to the project's own times (Saturday off, when the project has
/// Saturdays off) is written as following the project calendar, as the importer reads one: the
/// resource has no calendar of its own after the round trip, and from then on the project
/// imports and exports unchanged.
#[test]
fn a_resource_weekday_like_the_project_s() {
    let mut p = Project::new("Weekdays", Date::from_ymd(2026, 3, 2).unwrap());
    let t = p.add_task("Build", 960).unwrap();
    let r = p.add_resource(Some("Ann"), ResourceType::Work, None).unwrap();
    p.set_resource_weekday_times(r, 5, Some(vec![])).unwrap();
    p.assign(t, r, None).unwrap();
    let s0 = Session::new(p);
    let x0 = s0.export(Format::Mspdi).unwrap();
    assert!(!x0.contains("<CalendarUID>2</CalendarUID>"), "{x0}");
    let s1 = Session::import(Format::Mspdi, x0.as_bytes()).unwrap();
    assert!(s1.project.resources[0].calendar.is_empty());
    let x1 = s1.export(Format::Mspdi).unwrap();
    let s2 = Session::import(Format::Mspdi, x1.as_bytes()).unwrap();
    assert_eq!(s2.project, s1.project);
    assert_eq!(s2.export(Format::Mspdi).unwrap(), x1);
}

#[test]
fn the_import_fixtures_round_trip() {
    let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../interchange/tests/fixtures");
    let mut seen = 0;
    let entries = std::fs::read_dir(&dir).unwrap().chain(std::fs::read_dir(dir.join("parity")).unwrap());
    for entry in entries {
        let path = entry.unwrap().path();
        if path.extension().is_none_or(|e| e != "xml") {
            continue;
        }
        seen += 1;
        let s1 = Session::import_file(&path, None).unwrap();
        let x1 = s1.export(Format::Mspdi).unwrap();
        let s2 = Session::import(Format::Mspdi, x1.as_bytes()).unwrap();
        assert_eq!(s2.project, s1.project, "{}: import → export → import", path.display());
        assert!(s2.import_report().unwrap().lines.is_empty(), "{}: {}", path.display(), s2.import_report().unwrap().text());
        assert_eq!(s2.export(Format::Mspdi).unwrap(), x1, "{}: export → import → export", path.display());
    }
    assert!(seen >= 5, "the fixtures, and the parity fixtures, were found");
}

#[test]
fn a_project_that_cannot_be_scheduled_still_exports_without_dates() {
    let mut p = Project::new("Loop", Date::from_ymd(2026, 3, 2).unwrap());
    let a = p.add_task("A", 480).unwrap();
    let b = p.add_task("B", 480).unwrap();
    p.set_preds(b, vec![Link { pred: a, kind: LinkKind::FS, lag: 0, lag_unit: DurationUnit::Days }]).unwrap();
    // A loop only a damaged file could hold.
    p.task_mut(a).unwrap().preds.push(Link { pred: b, kind: LinkKind::FS, lag: 0, lag_unit: DurationUnit::Days });
    let s = Session::new(p);
    assert!(s.schedule.is_err());
    let x = s.export(Format::Mspdi).unwrap();
    assert!(!x.contains("<Start>") && !x.contains("<TotalSlack>"), "{x}");
    assert!(x.contains("<PredecessorUID>2</PredecessorUID>"));
}

/// The generated plans the round trips run over hold tracking: progress, baselines of tasks and
/// assignments, Milestone marks and a status date.
#[test]
fn generated_plans_hold_tracking() {
    let (mut started, mut complete, mut baselines, mut assignment_baselines, mut marks, mut status) = (0, 0, 0, 0, 0, 0);
    for seed in 0..200 {
        let p = generated(seed).project;
        started += p.tasks.iter().filter(|t| t.actual_start.is_some()).count();
        complete += p.tasks.iter().filter(|t| t.actual_finish.is_some()).count();
        baselines += p.tasks.iter().map(|t| t.baselines.len()).sum::<usize>();
        assignment_baselines += p.assignments.iter().map(|a| a.baselines.len()).sum::<usize>();
        marks += p.tasks.iter().filter(|t| t.milestone.is_some()).count();
        status += usize::from(p.status_date.is_some());
    }
    for (what, n) in [
        ("started", started),
        ("complete", complete),
        ("baselines", baselines),
        ("assignment baselines", assignment_baselines),
        ("marks", marks),
        ("status dates", status),
    ] {
        assert!(n >= 20, "{what}: {n}");
    }
}

/// A break a late predecessor gives a task in progress, once it is the task's own, is waited for no
/// more. The first plans have a predecessor held to a latest start it can't start at: it was put
/// later, the project with it, and so on for years.
#[test]
fn a_wait_is_waited_for_once() {
    for seed in [18327, 29229, 30737, 53590, 56893].into_iter().chain(0..300) {
        let s = generated(seed);
        let Ok(first) = &s.schedule else { continue };
        let again = projectcraft_engine::model::schedule(&s.project.with_waits(first)).unwrap();
        assert_eq!((again.finish, &again.waits), (first.finish, &Default::default()), "seed {seed}, which waited {:?}", first.waits);
    }
}

/// Work done by day is written as done, what is left as left, and an assignment with its own dates;
/// one at no units keeps its task's duration, whatever its dates are.
#[test]
fn work_done_by_day_and_an_assignments_dates_go_out() {
    use projectcraft_engine::model::{TaskId, Units};
    let mut s = projectcraft_engine::sample();
    for (date, work) in [("2026-11-09", 3), ("2026-11-10", 1)] {
        s.run("assignment.setDayActualWork", &serde_json::json!({"task": 5, "resource": 2, "date": date, "work": work})).unwrap();
    }
    s.run("assignment.setUnits", &serde_json::json!({"task": 1, "resource": 1, "units": "0%"})).unwrap();
    let xml = s.export(Format::Mspdi).unwrap();
    let tom = xml.split("<Assignment>").find(|a| a.contains("<TaskUID>5</TaskUID>")).unwrap();
    // The hours of each period, by whether they are done (2) or left (1).
    let hours = |kind: u8| -> Vec<i64> {
        let periods = tom.split("<TimephasedData>").filter(|p| p.contains(&format!("<Type>{kind}</Type>")));
        periods.map(|p| p.split("<Value>PT").nth(1).unwrap().split('H').next().unwrap().parse().unwrap()).collect()
    };
    assert_eq!((hours(2), hours(1).iter().sum::<i64>()), (vec![3, 1], 16));
    assert!(tom.contains("<Start>2026-11-09T08:00:00</Start>") && tom.contains("<Finish>2026-11-16T17:00:00</Finish>"));
    let back = Session::import(Format::Mspdi, xml.as_bytes()).unwrap();
    let held = |s: &Session| {
        let done = &s.schedule.as_ref().unwrap().assignment_amounts;
        let staff = s.project.assignments.iter().filter(|a| matches!(a.units, Units::Work(_)));
        staff.map(|a| (a.units, a.work, a.duration, a.shape.clone(), done.get(&(a.task, a.resource)).unwrap().actual_work)).collect::<Vec<_>>()
    };
    assert_eq!(held(&back), held(&s));
    assert!(back.project.assignments.iter().any(|a| a.task == TaskId(1) && a.units == Units::Work(0) && a.duration == 960));
}

/// So do they once work has begun, before the break or after it, or is done.
#[test]
fn typed_days_on_a_split_task_under_way_come_back() {
    let mut s = projectcraft_engine::sample();
    // Network cabling, from Monday 9 November: a short Tuesday, and a break from Wednesday.
    s.run("assignment.setDayWork", &serde_json::json!({"task": 5, "resource": 2, "date": "2026-11-10", "work": 1})).unwrap();
    s.run("task.split", &serde_json::json!({"id": 5, "stop": "2026-11-11", "resume": "2026-11-13"})).unwrap();
    let held = |s: &Session| {
        let days = s.usage().unwrap().resources.iter().flat_map(|r| r.assignments.clone()).collect::<Vec<_>>();
        let done = s.schedule.as_ref().unwrap().assignment_amounts.iter().map(|(k, a)| (*k, a.actual_work, a.actual_cost)).collect::<Vec<_>>();
        (days, done, s.project.tasks[4].splits.clone(), s.project.tasks[4].actual_duration)
    };
    for percent in [10, 30, 70, 100] {
        s.run("task.setProgress", &serde_json::json!({"id": 5, "percent": percent})).unwrap();
        let e = s.exported(Format::Mspdi, None).unwrap();
        assert!(!e.report.text().contains("typed") && !e.report.text().contains("Changed"), "{percent}: {}", e.report.text());
        assert_eq!(held(&Session::import(Format::Mspdi, &e.bytes).unwrap()), held(&s), "{percent}");
    }
}

/// Work under way is told as what is done (2) and what is left (1), as Microsoft Project spreads it
/// afresh otherwise: round a break, along a contour, and with overtime.
#[test]
fn work_under_way_is_written_as_done_and_left() {
    use projectcraft_engine::model::{Contour, Moment, Progress, ResourceType, schedule};
    let at = |day: &str, minute: u16| Moment { date: day.parse().unwrap(), minute };
    let written = |split: bool, contour, overtime, percent| {
        let mut p = Project::new("Fit-out", "2026-01-05".parse().unwrap());
        let t = p.add_task("Wire", 5 * 480).unwrap();
        let ann = p.add_resource(Some("Ann"), ResourceType::Work, None).unwrap();
        p.assign(t, ann, None).unwrap();
        p.set_contour(t, ann, contour).unwrap();
        if split {
            p.split_task(t, at("2026-01-07", 480), at("2026-01-09", 480)).unwrap();
        }
        p.assignments[0].overtime = overtime;
        p.set_progress(t, &Progress { percent: Some(percent), ..Default::default() }).unwrap();
        let s = schedule(&p).unwrap();
        let text = interchange::export(Format::Mspdi, &p, Some(&s)).unwrap().text();
        assert!(text.contains("<ProjectExternallyEdited>0<"));
        let field = |x: &str, name: &str| x.split(&format!("<{name}>")).nth(1).unwrap().split('<').next().unwrap().to_owned();
        let periods: Vec<String> = text
            .split("<TimephasedData>")
            .skip(1)
            .map(|x| format!("{} {} {}", field(x, "Type"), &field(x, "Start")[8..13], field(x, "Value")))
            .collect();
        (periods, text.contains("<WorkContour>8<"))
    };
    let (split, typed) = written(true, Contour::Flat, 0, 40);
    assert_eq!((split.as_slice(), typed), (["2 05T08 PT16H0M0S", "1 09T08 PT24H0M0S"].map(String::from).as_slice(), false));
    let (split, _) = written(true, Contour::Flat, 0, 60);
    assert_eq!(split, ["2 05T08 PT16H0M0S", "2 09T08 PT8H0M0S", "1 12T08 PT16H0M0S"]);
    let (overtime, _) = written(false, Contour::Flat, 60, 40);
    assert_eq!(overtime, ["3 05T08 PT0H24M0S", "2 05T08 PT16H0M0S", "1 07T08 PT23H24M0S"]);
    // Done beside all that is done, and left out of what is left, whatever the work's days are.
    let (split, _) = written(true, Contour::Flat, 60, 60);
    assert_eq!(split, ["3 05T08 PT0H24M0S", "2 05T08 PT16H0M0S", "3 09T08 PT0H12M0S", "2 09T08 PT8H0M0S", "1 12T08 PT15H36M0S"]);
    assert_eq!(written(false, Contour::Flat, 60, 100).0, ["3 05T08 PT1H0M0S", "2 05T08 PT40H0M0S"]);
    assert_eq!(written(false, Contour::Flat, 60, 0).0, [""; 0]);
    // A contour has a stretch a day, each without an even share of what is left.
    let (bell, typed) = written(false, Contour::Bell, 60, 50);
    let left: Vec<&str> = bell.iter().filter(|x| x.starts_with('1')).map(|x| &x[2..]).collect();
    assert!(typed && left == ["12T08 PT7H54M0S", "13T08 PT6H18M0S", "14T08 PT3H6M0S", "15T08 PT1H30M0S", "16T08 PT0H42M0S"], "{bell:?}");
    let (bell, typed) = written(false, Contour::Bell, 0, 50);
    assert!(typed && bell.first().unwrap().starts_with('2') && bell.last().unwrap().starts_with('1'), "{bell:?}");
    // Not begun, a contour is itself.
    assert_eq!(written(false, Contour::Bell, 0, 0), (Vec::new(), false));
}

/// A lag rounded to a whole percent is said to be, and costs a contour under way none of its days.
#[test]
fn a_rounded_lag_leaves_a_contours_days() {
    use projectcraft_engine::model::{Contour, DurationUnit, Link, LinkKind, Progress, ResourceType, schedule};
    let mut p = Project::new("Fit-out", "2026-01-05".parse().unwrap());
    let t = p.add_task("Wire", 5 * 480).unwrap();
    let after = p.add_task("Test", 480).unwrap();
    let ann = p.add_resource(Some("Ann"), ResourceType::Work, None).unwrap();
    p.assign(t, ann, None).unwrap();
    p.set_contour(t, ann, Contour::Bell).unwrap();
    p.set_progress(t, &Progress { percent: Some(50), ..Default::default() }).unwrap();
    p.set_preds(after, vec![Link { pred: t, kind: LinkKind::FS, lag: 125, lag_unit: DurationUnit::Percent }]).unwrap();
    let s = schedule(&p).unwrap();
    let e = interchange::export(Format::Mspdi, &p, Some(&s)).unwrap();
    assert!(e.report.lines.iter().any(|l| l.feature == "Percentage lags"), "{}", e.report.text());
    assert!(e.text().contains("<WorkContour>8<"));
}

/// A day with less work than its even share of the overtime left has the rest from the others: the
/// report says so, and the plan has the same work, dates and cost after.
#[test]
fn a_thin_day_makes_room_for_overtime() {
    use projectcraft_engine::model::{Contour, Progress, ResourceType, schedule};
    let mut p = Project::new("Fit-out", "2026-01-05".parse().unwrap());
    let t = p.add_task("Wire", 5 * 480).unwrap();
    let ann = p.add_resource(Some("Ann"), ResourceType::Work, None).unwrap();
    p.resources[0].standard_rate = 3_000;
    p.assign(t, ann, None).unwrap();
    p.set_overtime(t, ann, 1_100).unwrap();
    p.set_contour(t, ann, Contour::Bell).unwrap();
    p.set_progress(t, &Progress { percent: Some(50), ..Default::default() }).unwrap();
    let s = schedule(&p).unwrap();
    let e = interchange::export(Format::Mspdi, &p, Some(&s)).unwrap();
    let said: Vec<&str> = e.report.lines.iter().map(|l| l.feature.as_str()).collect();
    assert_eq!(said, ["Work contour", "Overtime by day"]);
    let back = interchange::import(Format::Mspdi, &e.bytes).unwrap();
    assert!(back.report.lines.is_empty(), "{}", back.report.text());
    let now = schedule(&back.project).unwrap();
    let told = |p: &Project, s: &projectcraft_engine::model::Schedule| {
        (s.tasks[&t].finish_at, p.assignments[0].work, p.assignment_cost(&p.assignments[0], Some(s)))
    };
    assert_eq!(told(&back.project, &now), told(&p, &s));
}

/// Amounts no plan can have are brought within it, and don't stop the import.
#[test]
fn absurd_overtime_is_read_without_a_crash() {
    use projectcraft_engine::model::{Progress, ResourceType, schedule};
    let mut p = Project::new("Fit-out", "2026-01-05".parse().unwrap());
    let t = p.add_task("Wire", 5 * 480).unwrap();
    let ann = p.add_resource(Some("Ann"), ResourceType::Work, None).unwrap();
    p.assign(t, ann, None).unwrap();
    p.set_overtime(t, ann, 60).unwrap();
    p.set_progress(t, &Progress { percent: Some(40), ..Default::default() }).unwrap();
    let text = interchange::export(Format::Mspdi, &p, Some(&schedule(&p).unwrap())).unwrap().text();
    let done = text.split("<TimephasedData>").find(|x| x.contains("<Type>2<")).unwrap().split("<Type>1<").next().unwrap();
    let piece = format!("<TimephasedData>{done}");
    let huge = format!("PT{}M", i64::MAX);
    let mut hostile = text.replacen(&piece, &piece.repeat(3), 1).replace("PT16H0M0S", &huge);
    for name in ["ActualOvertimeWork", "RemainingOvertimeWork"] {
        let from = hostile.find(&format!("<{name}>")).unwrap() + name.len() + 2;
        let to = from + hostile[from..].find('<').unwrap();
        hostile.replace_range(from..to, &huge);
    }
    assert!(hostile.matches(&huge).count() >= 5);
    let back = interchange::import(Format::Mspdi, hostile.as_bytes()).unwrap();
    assert!(!back.report.lines.is_empty());
}

/// A plan's own field called as ProjectCraft's is stays the plan's, whatever else is in the file.
#[test]
fn a_field_called_as_ours_stays_the_plans() {
    use projectcraft_engine::model::{CustomField, FieldKind, FieldTable, FieldValue};
    let text = |n| CustomField::new(FieldKind::Text, n).unwrap();
    let plan = |name: &str, used: u8| {
        let mut p = Project::new("Fit-out", "2026-01-05".parse().unwrap());
        let t = p.add_task("Wire", 480).unwrap();
        p.task_mut(t).unwrap().milestone = Some(true);
        p.set_field_name(FieldTable::Task, text(1), name).unwrap();
        for n in 1..=used {
            p.tasks[0].details.custom.insert(text(n), FieldValue::Text(format!("ask {n}")));
        }
        p
    };
    for (name, used) in [
        ("ProjectCraft", 1),
        ("ProjectCraft 2", 1),
        ("ProjectCraft 2", 30),
        ("ProjectCraft", 30),
        ("ProjectCraft 4294967295", 1),
        ("ProjectCraft 7", 0),
    ] {
        let p = plan(name, used);
        for format in [Format::Mspdi, Format::Mpp] {
            let e = interchange::export(format, &p, None).unwrap();
            let back = interchange::import(format, &e.bytes).unwrap().project;
            assert_eq!(back.task_fields.get(&text(1)).map(|f| f.name.as_str()), Some(name), "{name} {used} {format:?}");
            assert_eq!(back.tasks[0].details.custom, p.tasks[0].details.custom, "{name} {used} {format:?}");
            assert_eq!(back.tasks[0].milestone, Some(true), "{name} {used} {format:?}");
        }
    }
    // Half of it could be ours.
    let mut p = plan("ProjectCraft 2", 30);
    p.tasks[0].details.custom.insert(text(1), FieldValue::Text("milestone=yes; approval=Blue".into()));
    let e = interchange::export(Format::Mspdi, &p, None).unwrap();
    assert_eq!(interchange::import(Format::Mspdi, &e.bytes).unwrap().project.tasks[0].details.custom, p.tasks[0].details.custom);
    // As it was written before ours had a number.
    let mut p = plan("Team", 0);
    p.set_field_name(FieldTable::Task, text(1), "ProjectCraft 3").unwrap();
    p.tasks[0].details.custom.insert(text(1), FieldValue::Text("Blue".into()));
    let old = interchange::export(Format::Mspdi, &p, None).unwrap().text().replace("<Alias>ProjectCraft 4<", "<Alias>ProjectCraft<");
    let back = interchange::import(Format::Mspdi, old.as_bytes()).unwrap().project;
    assert_eq!((back.tasks[0].milestone, back.tasks[0].details.custom.len()), (Some(true), 1));
}
