//! A project written as a Microsoft Project file and read back is the same project, but for what
//! the report names.

mod common;

use projectcraft_engine::interchange::{Format, Outcome};

#[test]
fn generated_plans_come_back_from_an_mpp_with_nothing_changed_unsaid() {
    let mut failed = Vec::new();
    // The first six have a break already past, and then wait for a late predecessor.
    for seed in [8824, 10986, 12676, 13335, 13961, 14689].into_iter().chain(0..400) {
        let s = common::generated(seed);
        match s.exported(Format::Mpp, None) {
            Ok(e) => {
                let changed: Vec<_> = e.report.lines.iter().filter(|l| l.outcome == Outcome::ChangedOnExport).collect();
                if !changed.is_empty() {
                    failed.push(format!("seed {seed}: {changed:#?}"));
                }
            }
            Err(e) => failed.push(format!("seed {seed}: {e}")),
        }
    }
    assert!(failed.is_empty(), "{} of 406\n{}", failed.len(), failed.iter().take(6).cloned().collect::<Vec<_>>().join("\n"));
}

/// A contour, a break, and both together come back from an `.mpp`, and nothing is said of them,
/// under way or not, or done, and whether a break is past or still to come.
#[test]
fn contours_and_splits_are_kept() {
    use projectcraft_engine::model::{Contour, Moment, Project, ResourceType};
    let at = |day: &str, minute: u16| Moment { date: day.parse().unwrap(), minute };
    let plan = |contour, split: bool| {
        let mut p = Project::new("Fit-out", "2026-01-05".parse().unwrap());
        let t = p.add_task("Wire", 4 * 480).unwrap();
        let ann = p.add_resource(Some("Ann"), ResourceType::Work, None).unwrap();
        p.assign(t, ann, None).unwrap();
        p.set_contour(t, ann, contour).unwrap();
        if split {
            p.split_task(t, at("2026-01-07", 9 * 60), at("2026-01-09", 480)).unwrap();
        }
        p
    };
    // Worked up to its break, and no further.
    const STOPPED: i64 = 53;
    let done = |mut p: Project, percent| {
        let id = p.tasks[0].id;
        if percent == STOPPED {
            let worked = Some(p.tasks[0].splits[0].after);
            p.set_progress(id, &projectcraft_engine::model::Progress { actual_duration: worked, ..Default::default() }).unwrap();
            return p;
        }
        p.set_progress(id, &projectcraft_engine::model::Progress { percent: Some(percent), ..Default::default() }).unwrap();
        p
    };
    let all = [(Contour::Bell, false), (Contour::Flat, true), (Contour::BackLoaded, true)];
    // At 75% of the flat one's work, or half of the contoured one's longer time, the break is past.
    let all = all.into_iter().flat_map(|(c, s)| [0, 25].map(|percent| (c, s, percent)));
    let all = all.chain([(Contour::Bell, false, 90), (Contour::Flat, true, 50), (Contour::Flat, true, STOPPED)]);
    let all = all.chain([(Contour::Flat, true, 75), (Contour::Flat, true, 100), (Contour::Bell, true, 75), (Contour::Bell, true, 100)]);
    for (contour, split, percent) in all {
        let s = projectcraft_engine::Session::new(if percent > 0 { done(plan(contour, split), percent) } else { plan(contour, split) });
        let e = s.exported(Format::Mpp, None).unwrap();
        // Only that it is experimental.
        assert_eq!(e.report.lines.len(), 1, "{contour:?} {split} {percent}: {}", e.report.text());
        let back = projectcraft_engine::Session::import(Format::Mpp, &e.bytes).unwrap();
        assert_eq!((&back.project.tasks, &back.project.assignments), (&s.project.tasks, &s.project.assignments));
        assert_eq!(back.schedule.unwrap().finish, s.schedule.as_ref().unwrap().finish);
    }
    // One break past, and one to come; or the work stopped at the second.
    for worked in [900, 1_440] {
        let mut p = plan(Contour::Flat, true);
        let id = p.tasks[0].id;
        p.split_task(id, at("2026-01-12", 480), at("2026-01-14", 480)).unwrap();
        assert_eq!(p.tasks[0].splits.len(), 2);
        p.set_progress(id, &projectcraft_engine::model::Progress { actual_duration: Some(worked), ..Default::default() }).unwrap();
        let s = projectcraft_engine::Session::new(p);
        let e = s.exported(Format::Mpp, None).unwrap();
        assert_eq!(e.report.lines.len(), 1, "{worked}: {}", e.report.text());
        let back = projectcraft_engine::Session::import(Format::Mpp, &e.bytes).unwrap();
        assert_eq!(back.project.tasks, s.project.tasks, "{worked}");
    }
}

/// Work typed by day comes back as typed, whether work has begun or is done.
#[test]
fn days_typed_are_kept() {
    let mut s = projectcraft_engine::sample();
    // Network cabling, Tom at 50%, from Monday 9 November: a long day, a day off, and a short one.
    for (date, work) in [("2026-11-09", 7), ("2026-11-10", 0), ("2026-11-12", 1)] {
        s.run("assignment.setDayWork", &serde_json::json!({"task": 5, "resource": 2, "date": date, "work": work})).unwrap();
    }
    assert!(s.project.assignments.iter().any(|a| a.shape.is_some()));
    let e = s.exported(Format::Mpp, None).unwrap();
    assert!(!e.report.text().contains("ontour") && !e.report.text().contains("Remaining"), "{}", e.report.text());
    let back = projectcraft_engine::Session::import(Format::Mpp, &e.bytes).unwrap();
    let days = |s: &projectcraft_engine::Session| s.usage().unwrap().resources.iter().flat_map(|r| r.assignments.clone()).collect::<Vec<_>>();
    assert_eq!(days(&back), days(&s));
    let typed = |s: &projectcraft_engine::Session| s.project.assignments.iter().map(|a| (a.shape.clone(), a.work, a.duration)).collect::<Vec<_>>();
    // The day off is a break of the task, till work has begun.
    let parts = |s: &projectcraft_engine::Session| s.project.assignments.iter().find_map(|a| Some(a.shape.as_ref()?.parts().to_vec())).unwrap();
    assert_eq!((parts(&back), back.project.tasks[4].splits.len()), (vec![(480, 420), (480, 240), (480, 60), (480, 240)], 1));
    for percent in [20, 50, 100] {
        s.run("task.setProgress", &serde_json::json!({"id": 5, "percent": percent})).unwrap();
        let e = s.exported(Format::Mpp, None).unwrap();
        assert!(!e.report.text().contains("ontour") && !e.report.text().contains("typed"), "{}", e.report.text());
        let back = projectcraft_engine::Session::import(Format::Mpp, &e.bytes).unwrap();
        assert_eq!((typed(&back), days(&back)), (typed(&s), days(&s)), "{percent}");
    }
}

/// What was spent as typed by day comes back on each day, with a day between that cost nothing.
#[test]
fn costs_by_day_are_kept() {
    let mut s = projectcraft_engine::sample();
    s.run("task.setProgress", &serde_json::json!({"id": 5, "percent": 100})).unwrap();
    for (date, cost) in [("2026-11-09", 200), ("2026-11-10", 0), ("2026-11-11", 500)] {
        s.run("assignment.setDayActualCost", &serde_json::json!({"task": 5, "resource": 2, "date": date, "cost": cost})).unwrap();
    }
    let typed =
        |s: &projectcraft_engine::Session| s.project.assignments.iter().map(|a| (a.actual_cost, a.actual_cost_days.clone())).collect::<Vec<_>>();
    assert!(typed(&s).iter().any(|(_, days)| days.len() > 1));
    let e = s.exported(Format::Mpp, None).unwrap();
    assert!(!e.report.text().contains("by day") && e.report.lines.iter().all(|l| l.outcome != Outcome::ChangedOnExport), "{}", e.report.text());
    assert_eq!(typed(&projectcraft_engine::Session::import(Format::Mpp, &e.bytes).unwrap()), typed(&s));
}

/// So does the work done as typed by day, on each day.
#[test]
fn work_done_by_day_is_kept() {
    let mut s = projectcraft_engine::sample();
    for (date, work) in [("2026-11-09", 3), ("2026-11-10", 1)] {
        s.run("assignment.setDayActualWork", &serde_json::json!({"task": 5, "resource": 2, "date": date, "work": work})).unwrap();
    }
    let e = s.exported(Format::Mpp, None).unwrap();
    assert!(e.report.lines.iter().all(|l| l.outcome != Outcome::ChangedOnExport), "{}", e.report.text());
    let back = projectcraft_engine::Session::import(Format::Mpp, &e.bytes).unwrap();
    let done = |s: &projectcraft_engine::Session| {
        let by_day = projectcraft_engine::model::day_amounts(&s.project, s.schedule.as_ref().unwrap()).unwrap();
        by_day.assignments.into_iter().map(|(k, d)| (k, d.cost, d.actual_work)).collect::<Vec<_>>()
    };
    assert_eq!(done(&back), done(&s));
    let tom = done(&s).into_iter().find(|(k, ..)| (k.0.0, k.1.0) == (5, 2)).unwrap();
    assert_eq!(tom.2.values().copied().collect::<Vec<_>>(), [180, 60]);
}

/// A day off typed on the only resource isn't in the duration a `.mpp` has, as Microsoft Project
/// counts it: it comes back as a break of the task, among days all alike or not.
#[test]
fn a_day_typed_as_none_comes_back() {
    for last in [2, 4] {
        let mut s = projectcraft_engine::sample();
        for (date, work) in [("2026-11-10", 0), ("2026-11-12", last)] {
            s.run("assignment.setDayWork", &serde_json::json!({"task": 5, "resource": 2, "date": date, "work": work})).unwrap();
        }
        let e = s.exported(Format::Mpp, None).unwrap();
        assert!(e.report.lines.iter().all(|l| l.outcome != Outcome::ChangedOnExport), "{}", e.report.text());
        let back = projectcraft_engine::Session::import(Format::Mpp, &e.bytes).unwrap();
        assert!(e.report.text().contains("Days without work"), "{}", e.report.text());
        // A break of the task, as Project has it: Monday, then from Wednesday.
        let t = &back.project.tasks[4];
        assert_eq!((t.duration, t.splits.as_slice()), (1_920, [projectcraft_engine::model::Split::new(480, 480)].as_slice()), "{last}");
        let days = |s: &projectcraft_engine::Session| s.usage().unwrap().resources.iter().flat_map(|r| r.assignments.clone()).collect::<Vec<_>>();
        assert_eq!(days(&back), days(&s), "{last}");
    }
}

/// Overtime, and an assignment that waits, by its own delay or leveling's, come back with the same
/// dates and cost.
#[test]
fn overtime_and_assignment_delays_are_kept() {
    use projectcraft_engine::model::{Project, ResourceField, ResourceType, schedule};
    let mut p = Project::new("Fit-out", "2026-01-05".parse().unwrap());
    let t = p.add_task("Wire", 3 * 480).unwrap();
    let [ann, bob] = ["Ann", "Bob"].map(|name| {
        let id = p.add_resource(Some(name), ResourceType::Work, None).unwrap();
        p.set_resource(id, &[ResourceField::StandardRate(2_000), ResourceField::OvertimeRate(3_000)]).unwrap();
        p.assign(t, id, None).unwrap();
        id
    });
    p.set_overtime(t, ann, 240).unwrap();
    p.set_assignment_delay(t, bob, Some(300), Some(180)).unwrap();
    // As planned, with Bob's work back loaded, and each half done and complete.
    for (bent, percent) in [(false, 0), (true, 0), (false, 50), (true, 50), (false, 100), (true, 100)] {
        let mut p = p.clone();
        if bent {
            p.set_contour(t, bob, projectcraft_engine::model::Contour::BackLoaded).unwrap();
        }
        p.set_progress(t, &projectcraft_engine::model::Progress { percent: Some(percent), ..Default::default() }).unwrap();
        let s = schedule(&p).unwrap();
        let e = projectcraft_engine::interchange::export(Format::Mpp, &p, Some(&s)).unwrap();
        let said: Vec<_> = e.report.lines.iter().map(|l| l.feature.as_str()).filter(|f| *f != "Microsoft Project file").collect();
        assert!(said.is_empty(), "{bent} {percent}: {said:?}");
        let back = projectcraft_engine::interchange::import(Format::Mpp, &e.bytes).unwrap().project;
        let of = |p: &Project| {
            p.assignments.iter().map(|a| (a.work, a.overtime, a.delay, a.leveling_delay, a.duration, a.contour, a.actual_work)).collect::<Vec<_>>()
        };
        assert_eq!(of(&back), of(&p), "{bent} {percent}");
        let again = schedule(&back).unwrap();
        assert_eq!(
            (again.assignments, again.tasks[&t].finish_at, again.assignment_amounts),
            (s.assignments, s.tasks[&t].finish_at, s.assignment_amounts)
        );
    }
}

/// A task that follows one of another plan still does, by its Unique ID there; so do more, of that
/// plan and of others.
#[test]
fn a_link_to_another_plan_is_kept() {
    use projectcraft_engine::model::{DurationUnit, LinkKind, TaskId};
    let other = projectcraft_engine::sample();
    let link = |s: &mut projectcraft_engine::Session, theirs, ours| {
        let link = (LinkKind::FS, 0, DurationUnit::Days);
        s.project.link_external("C:\\plans\\Fit-out.projectcraft", (&other.project, other.schedule.as_ref().unwrap()), theirs, ours, link).unwrap();
    };
    let mut s = projectcraft_engine::sample();
    link(&mut s, TaskId(1), TaskId(3));
    let mut s = projectcraft_engine::Session::new(s.project);
    let e = s.exported(Format::Mpp, None).unwrap();
    assert!(
        e.report.text().contains("Tasks of other plans") && e.report.lines.iter().all(|l| l.outcome != Outcome::ChangedOnExport),
        "{}",
        e.report.text()
    );
    let back = projectcraft_engine::Session::import(Format::Mpp, &e.bytes).unwrap();
    let held = |s: &projectcraft_engine::Session| {
        let t = s.project.tasks.iter().find(|t| t.is_external()).unwrap();
        (t.details.external.as_ref().map(|x| (x.plan.clone(), x.task)), t.manual, s.schedule.as_ref().unwrap().tasks[&TaskId(3)].start_at)
    };
    let (theirs, ours) = (held(&back), held(&s));
    assert_eq!(theirs.0, Some(("C:\\plans\\Fit-out.mpp".to_owned(), Some(TaskId(1)))));
    assert_eq!((theirs.1, theirs.2), (ours.1, ours.2));
    link(&mut s, TaskId(2), TaskId(4));
    for plan in ["D:\\Annexe.mpp", "Car park"] {
        let link = (LinkKind::FS, 0, DurationUnit::Days);
        s.project.link_external(plan, (&other.project, other.schedule.as_ref().unwrap()), TaskId(5), TaskId(7), link).unwrap();
    }
    // Plans inserted without their tasks go beside them, one of them linked to as well.
    let dates = other.schedule.as_ref().unwrap().tasks[&TaskId(2)];
    for plan in ["C:\\plans\\Fit-out.projectcraft", "E:\\Garden.mpp"] {
        let id = s.project.add_task("Inserted", 3 * 480).unwrap();
        let t = s.project.task_mut(id).unwrap();
        t.details.external = Some(projectcraft_engine::model::External::new(plan, None, true));
        t.manual = Some(projectcraft_engine::model::Manual { start: Some(dates.start_at), finish: Some(dates.finish_at) });
    }
    let s = projectcraft_engine::Session::new(s.project);
    let e = s.exported(Format::Mpp, None).unwrap();
    assert!(
        !e.report.text().contains("Links to other plans") && e.report.lines.iter().all(|l| l.outcome != Outcome::ChangedOnExport),
        "{}",
        e.report.text()
    );
    let back = projectcraft_engine::Session::import(Format::Mpp, &e.bytes).unwrap().project;
    let mut found: Vec<_> = back.tasks.iter().filter_map(|t| t.details.external.as_ref()).map(|x| (x.plan.as_str(), x.task.map(|t| t.0))).collect();
    found.sort();
    let fit = "C:\\plans\\Fit-out.mpp";
    let garden = "E:\\Garden.mpp";
    assert_eq!(found, [(fit, None), (fit, Some(1)), (fit, Some(2)), ("Car park.mpp", Some(5)), ("D:\\Annexe.mpp", Some(5)), (garden, None)]);
    let inserted: Vec<_> = back.tasks.iter().filter(|t| t.is_inserted_project()).map(|t| (t.name.as_str(), t.manual)).collect();
    let dates = projectcraft_engine::model::Manual { start: Some(dates.start_at), finish: Some(dates.finish_at) };
    assert_eq!(inserted, [("Inserted", Some(dates)); 2]);
}

/// One who starts a day late on a split task: the break is where it is on the task, though a file
/// counts it from when they start, in either kind; so are days typed, and one of them off.
#[test]
fn breaks_and_days_of_one_who_starts_late_are_kept() {
    use projectcraft_engine::Session;
    use projectcraft_engine::model::{Project, ResourceType, Split, schedule};
    for (split, typed) in [(true, false), (false, true), (true, true)] {
        let mut p = Project::new("Fit-out", "2026-01-05".parse().unwrap());
        let t = p.add_task("Wire", 5 * 480).unwrap();
        let r = p.add_resource(Some("Ann"), ResourceType::Work, None).unwrap();
        p.assign(t, r, None).unwrap();
        let mut s = Session::new(p);
        s.run("assignment.set", &serde_json::json!({"task": 1, "resource": 1, "delay": "1d"})).unwrap();
        if typed {
            s.run("assignment.setDayWork", &serde_json::json!({"task": 1, "resource": 1, "date": "2026-01-07", "work": 3})).unwrap();
        }
        let mut p = s.project;
        if split {
            p.tasks[0].splits = vec![Split::new(3 * 480, 960)];
        }
        let days = |p: &Project| {
            let s = schedule(p).unwrap();
            let a = &p.assignments[0];
            (p.tasks[0].splits.clone(), a.offset(), p.assignment_span(&s, a).unwrap(), p.shape_periods(&s, a), s.segments.get(&t).cloned())
        };
        for format in [Format::Mpp, Format::Mspdi] {
            let e = Session::new(p.clone()).exported(format, None).unwrap();
            assert!(!e.report.text().contains("Split tasks") && !e.report.text().contains("contours"), "{}", e.report.text());
            let back = Session::import(format, &e.bytes).unwrap().project;
            assert_eq!(days(&back), days(&p), "{format:?} split {split} typed {typed}");
        }
    }
}

/// Overtime on a split or contoured task is still overtime, at its rate, and the break stays.
#[test]
fn overtime_beside_a_break_or_a_contour_is_kept() {
    use projectcraft_engine::Session;
    use projectcraft_engine::model::Split;
    for (split, contour, done) in [(true, "Flat", 0), (false, "Bell", 0), (true, "Back Loaded", 0), (true, "Flat", 50)] {
        let mut s = projectcraft_engine::sample();
        s.run("assignment.set", &serde_json::json!({"task": 5, "resource": 2, "overtime": 4})).unwrap();
        s.run("assignment.setContour", &serde_json::json!({"task": 5, "resource": 2, "contour": contour})).unwrap();
        if split {
            s.project.tasks[4].splits = vec![Split::new(960, 960)];
        }
        let mut s = Session::new(s.project);
        s.run("task.setProgress", &serde_json::json!({"id": 5, "percent": done})).unwrap();
        for format in [Format::Mpp, Format::Mspdi] {
            let e = s.exported(format, None).unwrap();
            assert!(!e.report.text().contains("Overtime") && !e.report.text().contains("Split"), "{}", e.report.text());
            let back = Session::import(format, &e.bytes).unwrap();
            let of = |s: &Session| {
                let a = s.project.assignments.iter().find(|a| a.task.0 == 5).unwrap().clone();
                let d = s.schedule.as_ref().unwrap().tasks[&a.task];
                (a.work, a.overtime, a.contour, a.shape, s.project.tasks[4].splits.clone(), d.finish_at, d.amounts)
            };
            assert_eq!(of(&back), of(&s), "{format:?} {split} {contour} {done}");
        }
    }
}

/// Days typed on a task with a break come back with both, in either kind of file: one resource's
/// alone, or among others who work evenly or have a day off of their own besides.
#[test]
fn days_typed_on_a_split_task_are_kept() {
    use projectcraft_engine::Session;
    use projectcraft_engine::model::{Project, ResourceType, Split, schedule};
    for (typed, evenly) in [(1, 0), (1, 1), (2, 0), (2, 1)] {
        let mut p = Project::new("Fit-out", "2026-01-05".parse().unwrap());
        let t = p.add_task("Wire", 4 * 480).unwrap();
        for n in 0..typed + evenly {
            let r = p.add_resource(Some(&format!("R{n}")), ResourceType::Work, None).unwrap();
            p.assign(t, r, None).unwrap();
        }
        let mut s = Session::new(p);
        for r in 1..=typed {
            // Short on the Tuesday; and the first has the Wednesday off, if there is another.
            let off = (r == 1 && typed + evenly > 1).then_some(("2026-01-07", 0));
            for (date, work) in [("2026-01-06", 3)].into_iter().chain(off) {
                s.run("assignment.setDayWork", &serde_json::json!({"task": 1, "resource": r, "date": date, "work": work})).unwrap();
            }
        }
        // Tuesday at noon to Friday at one.
        let mut p = s.project.clone();
        p.tasks[0].splits = vec![Split::new(720, 1_440)];
        schedule(&p).unwrap();
        let s = Session::new(p);
        let days = |s: &Session| s.usage().unwrap().resources.iter().flat_map(|r| r.assignments.clone()).collect::<Vec<_>>();
        for format in [Format::Mspdi, Format::Mpp] {
            let e = s.exported(format, None).unwrap();
            assert!(!e.report.text().contains("Split") && !e.report.text().contains("typed"), "{typed} {evenly}: {}", e.report.text());
            let back = Session::import(format, &e.bytes).unwrap();
            assert_eq!((&back.project.tasks, &back.project.assignments), (&s.project.tasks, &s.project.assignments), "{typed} {evenly} {format:?}");
            assert_eq!(days(&back), days(&s));
        }
    }
}

/// What a project says of itself, its resources and assignments that isn't a figure: WBS codes and
/// lists with their rules, a finish to work back from, a fiscal year, flags, leveling, hyperlinks.
#[test]
fn settings_of_the_project_and_its_rows_are_kept() {
    use projectcraft_engine::model::FieldValue;
    let mut s = projectcraft_engine::sample();
    let level = |kind, length, separator| serde_json::json!({"type": kind, "length": length, "separator": separator});
    for (id, v) in [
        ("project.setFinish", serde_json::json!({"date": "2026-11-30"})),
        ("project.setWbsCodes", serde_json::json!({"prefix": "OFFICE-", "mask": [level("Upper", 2, "-"), level("Numbers", 0, ".")], "unique": true})),
        (
            "project.setFieldList",
            serde_json::json!({"field": "Outline Code1", "onlyListed": true, "leafOnly": true, "mask": [level("Upper", 2, "-"), level("Numbers", 0, ".")],
                "values": [{"value": "AB"}, {"value": "1", "level": 2, "description": "First"}]}),
        ),
    ] {
        s.run(id, &v).unwrap_or_else(|e| panic!("{id}: {e}"));
    }
    for (table, field, values, chosen) in [
        ("Task", "Text2", ["Red", "Amber"], "Amber"),
        ("Task", "Number2", ["1.5", "-2"], "-2"),
        ("Task", "Date2", ["2026-11-02", "2026-11-03"], "2026-11-03"),
        ("Task", "Cost2", ["10", "20.5"], "20.5"),
        ("Task", "Duration2", ["1d", "2.5d"], "2.5d"),
        ("Task", "Start2", ["2026-11-02", "2026-11-03"], "2026-11-03"),
        ("Task", "Finish2", ["2026-11-02", "2026-11-03"], "2026-11-03"),
        ("Resource", "Text2", ["Own", "Hired"], "Hired"),
    ] {
        let values = values.map(|v| serde_json::json!({"value": v, "description": format!("{v} it is")}));
        s.run("project.setFieldList", &serde_json::json!({"table": table, "field": field, "values": values, "onlyListed": field == "Text2"}))
            .unwrap();
        let (id, on) = if table == "Task" { ("task.setField", "ids") } else { ("resource.setField", "id") };
        let to = if table == "Task" { serde_json::json!([1]) } else { serde_json::json!(1) };
        s.run(id, &serde_json::json!({on: to, "field": field, "value": chosen})).unwrap();
    }
    let p = &mut s.project;
    p.options.periods.fiscal_month = 4;
    p.options.periods.fiscal_by_start = true;
    p.resources[0].details.no_leveling = true;
    for (r, f) in [(0, 1), (0, 9), (0, 10), (1, 11), (1, 20)] {
        let flag =
            projectcraft_engine::model::CustomField::all().filter(|f| f.kind() == projectcraft_engine::model::FieldKind::Flag).nth(f - 1).unwrap();
        p.resources[r].details.custom.insert(flag, FieldValue::Yes);
    }
    p.assignments[4].hyperlink =
        projectcraft_engine::model::Hyperlink { text: "Plan".into(), address: "https://example.org/plan".into(), sub_address: String::new() };
    let e = projectcraft_engine::Session::new(p.clone()).exported(Format::Mpp, None).unwrap();
    let dropped: Vec<_> = e.report.lines.iter().filter(|l| l.outcome != projectcraft_engine::interchange::Outcome::Converted).collect();
    assert!(dropped.is_empty(), "{dropped:?}");
    let back = projectcraft_engine::interchange::import(Format::Mpp, &e.bytes).unwrap().project;
    let of = |p: &projectcraft_engine::model::Project| {
        let rows: Vec<_> = p.resources.iter().map(|r| (r.details.no_leveling, r.details.custom.clone())).collect();
        (
            p.finish,
            p.wbs.clone(),
            p.options.periods,
            p.task_fields.clone(),
            rows,
            p.assignments.iter().map(|a| a.hyperlink.clone()).collect::<Vec<_>>(),
        )
    };
    assert_eq!(of(&back), of(p));
}

/// Tests of every kind of value mark the same values after a `.mpp`, and formulas can read the
/// project's own dates and hours.
#[test]
fn marks_of_every_kind_and_the_projects_own_names_are_kept() {
    use projectcraft_engine::model::{CustomField, FieldTable};
    let mut s = projectcraft_engine::sample();
    let mut run = |id: &str, v: serde_json::Value| s.run(id, &v).unwrap_or_else(|e| panic!("{id}: {e}"));
    for (field, value, tests) in [
        ("Text1", "cab", vec![("equals", "a"), ("contains", "b")]),
        ("Cost1", "20", vec![("is greater than", "£10.00")]),
        ("Duration1", "2d", vec![("is less than", "1w"), ("equals", "2.5h")]),
        ("Date1", "2026-11-05", vec![("is less than", "2026-11-05"), ("is less than or equal to", "2026-11-05")]),
        ("Start1", "2026-11-05", vec![("is greater than", "2026-11-05"), ("equals", "2026-11-05")]),
        ("Finish1", "2026-11-05", vec![("is greater than or equal to", "2026-11-05")]),
        ("Flag1", "Yes", vec![("equals", "No"), ("equals", "Yes")]),
        ("Number1", "2", vec![("equals", "1"), ("does not equal", "3.5")]),
        ("Number3", "2", vec![("is not within", "2; 5"), ("is within", "3,1")]),
        ("Duration3", "2d", vec![("is within", "1d; 3d")]),
        ("Date3", "2026-11-05", vec![("is not within", "2026-11-01; 2026-11-05"), ("is within", "2026-11-05; 2026-11-05")]),
        ("Text3", "cab", vec![("is within", "a; d")]),
    ] {
        run("task.setField", serde_json::json!({"ids": [1], "field": field, "value": value}));
        let test = |(i, (compare, value)): (usize, &(&str, &str))| serde_json::json!({"test": compare, "value": value, "mark": "Circle", "colour": if i == 0 { "Green" } else { "Red" }});
        let tests: Vec<_> = tests.iter().enumerate().map(test).collect();
        run("project.setFieldIndicators", serde_json::json!({"field": field, "tests": tests}));
    }
    run(
        "project.setFieldFormula",
        serde_json::json!({"field": "Number2", "formula": "([Project Finish] - [project start]) * [Minutes Per Day] / [Minutes Per Week]"}),
    );
    let e = s.exported(Format::Mpp, None).unwrap();
    assert!(!e.report.text().contains("indicators") && !e.report.text().contains("Formulas"), "{}", e.report.text());
    let back = projectcraft_engine::Session::import(Format::Mpp, &e.bytes).unwrap();
    let marks = |s: &projectcraft_engine::Session| s.project.shown_fields(s.schedule.as_ref().ok()).marks;
    assert_eq!(marks(&back), marks(&s));
    assert_eq!(marks(&back).len(), 12 + 2 * 7, "the first task's twelve, and Number1 and Flag1 on the others: {:?}", marks(&back));
    let number2 = CustomField::from_name("Number2").unwrap();
    let formula = |s: &projectcraft_engine::Session| s.project.fields(FieldTable::Task)[&number2].formula.to_lowercase();
    assert_eq!(formula(&back), formula(&s));
    // Summary tasks have marks of their own, or none.
    for summaries in [serde_json::json!([{"test": "is within", "value": "1; 90", "mark": "Cross", "colour": "Red"}]), serde_json::json!([])] {
        s.run("task.indent", &serde_json::json!({"ids": [2]})).ok();
        let tests = serde_json::json!([{"test": "does not equal", "value": "3", "mark": "Circle", "colour": "Green"}]);
        s.run("project.setFieldIndicators", &serde_json::json!({"field": "Number3", "tests": tests, "summaryTests": summaries})).unwrap();
        let back = projectcraft_engine::Session::import(Format::Mpp, &s.exported(Format::Mpp, None).unwrap().bytes).unwrap();
        let number3 = CustomField::from_name("Number3").unwrap();
        assert_eq!(back.project.task_fields[&number3], s.project.task_fields[&number3]);
    }
    // What it has no room for is said.
    s.run(
        "project.setFieldIndicators",
        &serde_json::json!({"field": "Cost1", "tests": [{"test": "contains", "value": "2", "mark": "Flag", "colour": "Red"}]}),
    )
    .unwrap();
    assert!(s.exported(Format::Mpp, None).unwrap().report.text().contains("indicators"));
}

/// WBS codes by a definition go out by their parts, as Microsoft Project keeps them, and come back
/// whole: under summary tasks, typed ones, and one that doesn't fit, which the report names.
#[test]
fn wbs_codes_by_a_definition_are_kept() {
    let mut s = projectcraft_engine::sample();
    let level = |kind, length, separator| serde_json::json!({"type": kind, "length": length, "separator": separator});
    let mask = [level("Upper", 2, "-"), level("Numbers", 0, "."), level("Lower", 1, ".")];
    for (id, v) in [
        ("task.insert", serde_json::json!({"name": "Phase", "before": 5})),
        ("task.indent", serde_json::json!({"ids": [5]})),
        ("project.setWbsCodes", serde_json::json!({"prefix": "OFF-", "mask": mask})),
        ("task.setWbs", serde_json::json!({"id": 5, "code": "OFF-AE-7"})),
        ("task.setWbs", serde_json::json!({"id": 6, "code": "Mine"})),
    ] {
        s.run(id, &v).unwrap_or_else(|e| panic!("{id}: {e}"));
    }
    let codes = s.project.wbs_codes();
    assert_eq!(codes[3..], ["OFF-AD", "OFF-AE", "OFF-AE-7", "Mine", "OFF-AG", "OFF-AH"]);
    for format in [Format::Mpp, Format::Mspdi] {
        let e = s.exported(format, None).unwrap();
        assert_eq!(e.report.text().contains("WBS codes (ID 7"), format == Format::Mpp, "{}", e.report.text());
        let back = projectcraft_engine::Session::import(format, &e.bytes).unwrap().project;
        assert_eq!((back.wbs_codes(), &back.wbs), (codes.clone(), &s.project.wbs), "{format:?}");
    }
}

/// Formulas, what summary tasks show and the marks of values go out and come back, and the values
/// they gave are on the rows for Microsoft Project to show.
#[test]
fn formulas_roll_ups_and_marks_are_kept() {
    use projectcraft_engine::interchange::{Outcome, import};
    use projectcraft_engine::model::{CustomField, Rollup};
    let mut s = projectcraft_engine::sample();
    let mut run = |id: &str, v: serde_json::Value| {
        s.run(id, &v).unwrap_or_else(|e| panic!("{id}: {e}"));
    };
    run("project.setFieldName", serde_json::json!({"field": "Number3", "name": "Crew"}));
    run("project.setFieldFormula", serde_json::json!({"field": "Number1", "formula": "[duration]/480 + [Crew]"}));
    run("project.setFieldFormula", serde_json::json!({"field": "Text1", "formula": "[Name] & \"[Name]\""}));
    run("project.setFieldFormula", serde_json::json!({"field": "Date1", "formula": "[Baseline2 Finish]+1", "onSummaries": true}));
    run("project.setFieldFormula", serde_json::json!({"table": "Resource", "field": "Cost1", "formula": "[Cost]*2"}));
    for (n, r) in (4..).zip(Rollup::ALL) {
        run("project.setFieldRollup", serde_json::json!({"field": format!("Number{n}"), "rollup": r.name()}));
    }
    run("project.setFieldRollup", serde_json::json!({"field": "Number1", "rollup": "Sum"}));
    let test =
        |compare: &str, value: &str, mark: &str, colour: &str| serde_json::json!({"test": compare, "value": value, "mark": mark, "colour": colour});
    let tests = [test("equals", "1", "Circle", "Green"), test("is greater than", "-2.5", "Flag", "Red"), test("is less than", "0", "Cross", "Red")];
    run("project.setFieldIndicators", serde_json::json!({"field": "Number1", "tests": tests}));
    let p = s.project.clone();
    let e = s.exported(Format::Mpp, None).unwrap();
    assert!(e.report.lines.iter().all(|l| l.outcome == Outcome::Converted && !l.feature.contains("ormula")), "{:?}", e.report.lines);
    let back = import(Format::Mpp, &e.bytes).unwrap();
    let odd = |f: &str| ["Formulas", "Roll-ups", "Graphical indicators"].contains(&f);
    assert!(!back.report.lines.iter().any(|l| odd(&l.feature)), "{:?}", back.report.lines);
    let number1 = CustomField::from_name("Number1").unwrap();
    let mut want = p.task_fields.clone();
    want.get_mut(&number1).unwrap().formula = "[Duration]/480 + [Number3]".into();
    assert_eq!((back.project.task_fields, back.project.resource_fields), (want, p.resource_fields.clone()));
    // What can't go is said, and its values stay.
    let mut run = |id: &str, v: serde_json::Value| {
        s.run(id, &v).unwrap_or_else(|e| panic!("{id}: {e}"));
    };
    run("project.setFieldFormula", serde_json::json!({"field": "Number1", "formula": "[Days Per Month] * 24"}));
    run("project.setFieldIndicators", serde_json::json!({"field": "Cost1", "tests": [test("contains", "Dig", "Tick", "Green")]}));
    run("project.setFieldIndicators", serde_json::json!({"field": "Number5", "tests": [test("equals", "2", "Square", "Blue")]}));
    let e = s.exported(Format::Mpp, None).unwrap();
    let said = |feature: &str| e.report.lines.iter().filter(|l| l.feature == feature).count();
    assert_eq!((said("Formulas"), said("Graphical indicators")), (1, 2), "{:?}", e.report.lines);
    assert!(e.report.lines.iter().all(|l| l.outcome != Outcome::ChangedOnExport), "{:?}", e.report.lines);
    let back = import(Format::Mpp, &e.bytes).unwrap().project;
    assert_eq!(back.field_text(&back.tasks[0].details.custom[&number1]), "480");
}

/// Each baseline keeps the budgets it saved, a budget of money with its days, whatever is budgeted now.
#[test]
fn budgets_saved_by_baselines_are_kept() {
    let mut s = projectcraft_engine::sample();
    let run = |s: &mut projectcraft_engine::Session, id: &str, v: serde_json::Value| s.run(id, &v).unwrap_or_else(|e| panic!("{id}: {e}"));
    let mut ids = Vec::new();
    for (name, kind, amount) in [("Money", "Cost", "£9,000"), ("Fees", "Cost", "£1,234.56"), ("Hours", "Work", "100h"), ("Sand", "Material", "5.5")]
    {
        run(&mut s, "resource.add", serde_json::json!({"name": name, "type": kind}));
        let id = s.project.resources.last().unwrap().id;
        run(&mut s, "resource.set", serde_json::json!({"id": id.0, "budget": true, "budgetAmount": amount}));
        ids.push(id);
    }
    run(&mut s, "baseline.set", serde_json::json!({"slot": 0}));
    run(&mut s, "resource.setDayBudget", serde_json::json!({"resource": ids[0].0, "date": "2026-11-07", "amount": "£50"}));
    run(&mut s, "baseline.set", serde_json::json!({"slot": 10}));
    // Nothing is budgeted for the fees now, but it was.
    run(&mut s, "resource.set", serde_json::json!({"id": ids[1].0, "budgetAmount": ""}));
    let e = s.exported(Format::Mpp, None).unwrap();
    assert!(
        !e.report.lines.iter().any(|l| l.feature == "Baseline budgets") && e.report.text().contains("Baseline budgets by day"),
        "{}",
        e.report.text()
    );
    let back = projectcraft_engine::Session::import(Format::Mpp, &e.bytes).unwrap();
    let saved = |s: &projectcraft_engine::Session, i: usize| s.project.resource(ids[i]).unwrap().details.budget_baselines.clone();
    for i in 0..4 {
        let mut want = saved(&s, i);
        assert_eq!(want.len(), 2, "{i}");
        // Only a budget of money keeps its days.
        want.values_mut().filter(|_| i > 1).for_each(|b| b.days.clear());
        assert_eq!(saved(&back, i), want, "{i}");
    }
    assert_eq!(back.project.resource(ids[1]).unwrap().details.budget_amount, 0);
}
