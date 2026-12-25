//! MSPDI tracking in: actual start and finish, actual and remaining duration, % complete, the
//! status date, the Milestone flag, task and assignment baselines (numbers 0–10), and actual work
//! and cost compared with ProjectCraft's. Imported actuals pin the schedule as typed ones do.
//! Hand-written files from Microsoft's published schema docs
//! (<https://learn.microsoft.com/office-project/xml-data-interchange/task-element>); the plans are
//! invented. Standard calendar: Monday to Friday, 8:00–12:00 and 13:00–17:00.

use projectcraft_interchange::model::{self, AssignmentBaseline, Baseline, Date, Driver, Moment, TaskId, check_baselines};
use projectcraft_interchange::{Format, Import, Outcome, ReportLine, import};

fn mspdi(text: &str) -> Import {
    import(Format::Mspdi, text.as_bytes()).unwrap()
}

fn d(y: i32, m: u32, day: u32) -> Date {
    Date::from_ymd(y, m, day).unwrap()
}

fn at(y: i32, m: u32, day: u32, hour: u16) -> Moment {
    Moment { date: d(y, m, day), minute: hour * 60 }
}

/// Tasks of `hours` working hours, `inside` each, after `extra` project fields; start Monday
/// 2026-03-02.
fn plan_with(extra: &str, tasks: &[(i64, &str, u32, &str)], after: &str) -> String {
    let mut s = format!(
        "<Project xmlns=\"http://schemas.microsoft.com/project\"><StartDate>2026-03-02T08:00:00</StartDate><MinutesPerDay>480</MinutesPerDay>{extra}<Tasks>"
    );
    for (uid, name, hours, inside) in tasks {
        s.push_str(&format!(
            "<Task><UID>{uid}</UID><ID>{uid}</ID><Name>{name}</Name><OutlineLevel>1</OutlineLevel><Duration>PT{hours}H0M0S</Duration>\
<DurationFormat>7</DurationFormat>{inside}</Task>"
        ));
    }
    s.push_str("</Tasks>");
    s.push_str(after);
    s.push_str("</Project>");
    s
}

fn plan(tasks: &[(i64, &str, u32, &str)]) -> String {
    plan_with("", tasks, "")
}

/// The report's lines but the one every file without a calendar has.
fn others(i: &Import) -> Vec<&ReportLine> {
    i.report.lines.iter().filter(|l| l.feature != "Project calendar").collect()
}

fn find<'a>(i: &'a Import, feature: &str) -> &'a ReportLine {
    let found: Vec<&ReportLine> = i.report.lines.iter().filter(|l| l.feature == feature).collect();
    assert_eq!(found.len(), 1, "one `{feature}` line in {:#?}", i.report.lines);
    found[0]
}

#[test]
fn actuals_are_imported_and_pin_the_schedule() {
    // Dig started a day late, half done; Survey finished; Lay not started.
    let i = mspdi(&plan(&[
        (
            1,
            "Survey",
            16,
            "<PercentComplete>100</PercentComplete><ActualStart>2026-03-03T08:00:00</ActualStart><ActualFinish>2026-03-04T17:00:00</ActualFinish>\
<ActualDuration>PT16H0M0S</ActualDuration><RemainingDuration>PT0H0M0S</RemainingDuration>",
        ),
        (
            2,
            "Dig",
            32,
            "<PredecessorLink><PredecessorUID>1</PredecessorUID></PredecessorLink><PercentComplete>50</PercentComplete>\
<ActualStart>2026-03-09T08:00:00</ActualStart><ActualDuration>PT16H0M0S</ActualDuration><RemainingDuration>PT16H0M0S</RemainingDuration>",
        ),
        (3, "Lay", 16, "<PredecessorLink><PredecessorUID>2</PredecessorUID></PredecessorLink><PercentComplete>0</PercentComplete>"),
    ]));
    assert!(others(&i).is_empty(), "{:#?}", others(&i));
    let t = &i.project.tasks;
    assert_eq!((t[0].actual_start, t[0].actual_finish, t[0].actual_duration), (Some(at(2026, 3, 3, 8)), Some(at(2026, 3, 4, 17)), 960));
    assert_eq!((t[1].actual_start, t[1].actual_finish, t[1].actual_duration), (Some(at(2026, 3, 9, 8)), None, 960));
    assert_eq!((t[2].actual_start, t[2].actual_duration), (None, 0));
    assert_eq!((t[0].percent_complete(), t[1].percent_complete(), t[1].remaining_duration()), (100, 50, 960));
    let s = model::schedule(&i.project).unwrap();
    let dates = |uid| (s.tasks[&TaskId(uid)].start, s.tasks[&TaskId(uid)].finish);
    assert_eq!(dates(1), (d(2026, 3, 3), d(2026, 3, 4)));
    assert_eq!(dates(2), (d(2026, 3, 9), d(2026, 3, 12)), "pinned at its actual start, not the link's Thursday");
    assert_eq!(s.tasks[&TaskId(2)].driver, Driver::ActualStart);
    assert_eq!(dates(3), (d(2026, 3, 13), d(2026, 3, 16)));
}

#[test]
fn percent_complete_alone_starts_the_task_at_its_scheduled_start() {
    // As typing 25% does: a quarter of the duration done, started where it is scheduled; 100%
    // finishes it at the scheduled finish.
    let i = mspdi(&plan(&[
        (1, "Order", 8, ""),
        (2, "Paint", 32, "<PredecessorLink><PredecessorUID>1</PredecessorUID></PredecessorLink><PercentComplete>25</PercentComplete>"),
        (3, "Clean", 16, "<PercentComplete>100</PercentComplete>"),
        (4, "Lunch", 0, "<PercentComplete>100</PercentComplete>"),
    ]));
    assert!(others(&i).is_empty(), "{:#?}", others(&i));
    let t = &i.project.tasks;
    assert_eq!((t[1].actual_start, t[1].actual_duration, t[1].actual_finish), (Some(at(2026, 3, 3, 8)), 480, None));
    assert_eq!((t[2].actual_start, t[2].actual_finish, t[2].actual_duration), (Some(at(2026, 3, 2, 8)), Some(at(2026, 3, 3, 17)), 960));
    assert_eq!((t[3].actual_start, t[3].actual_finish), (Some(at(2026, 3, 2, 8)), Some(at(2026, 3, 2, 8))), "a milestone done at its date");
}

#[test]
fn a_percent_or_remaining_that_disagrees_with_the_durations_is_reported() {
    // Import trusts the durations: 2 of 4 days done is 50%, whatever the file says.
    let i = mspdi(&plan(&[(
        1,
        "Dig",
        32,
        "<PercentComplete>40</PercentComplete><ActualStart>2026-03-02T08:00:00</ActualStart><ActualDuration>PT16H0M0S</ActualDuration>\
<RemainingDuration>PT8H0M0S</RemainingDuration>",
    )]));
    assert_eq!((i.project.tasks[0].actual_duration, i.project.tasks[0].duration), (960, 1920));
    for feature in ["% complete", "Remaining duration"] {
        let l = find(&i, feature);
        assert_eq!((l.outcome, l.place.as_str()), (Outcome::Converted, "ID 1 Dig"), "{feature}");
    }
}

#[test]
fn hostile_actuals_are_left_out_or_brought_in_with_a_line() {
    let i = mspdi(&plan(&[
        (1, "Far", 16, "<ActualStart>2500-01-01T08:00:00</ActualStart>"),
        (2, "Backwards", 16, "<ActualStart>2026-03-04T08:00:00</ActualStart><ActualFinish>2026-03-02T17:00:00</ActualFinish>"),
        (3, "Long", 16, "<ActualStart>2026-03-02T08:00:00</ActualStart><ActualDuration>PT99999H0M0S</ActualDuration>"),
        (4, "Odd", 16, "<PercentComplete>250</PercentComplete>"),
        (5, "Junk", 16, "<ActualStart>soon</ActualStart><ActualDuration>a while</ActualDuration><PercentComplete>lots</PercentComplete>"),
        (6, "Finish only", 16, "<ActualFinish>2026-03-02T12:00:00</ActualFinish>"),
    ]));
    let place = |f: &str| find(&i, f).place.clone();
    assert_eq!(place("Actual dates"), "ID 1 Far");
    assert_eq!(place("Actual finish"), "ID 2 Backwards");
    assert_eq!(place("Actual duration"), "ID 3 Long");
    assert_eq!(place("% complete"), "ID 4 Odd");
    assert_eq!(place("Progress"), "ID 5 Junk");
    let t = &i.project.tasks;
    assert_eq!((t[0].actual_start, t[1].actual_finish), (None, None));
    assert_eq!((t[2].actual_duration, t[2].actual_finish.is_some()), (960, true), "cut to the duration: complete");
    // An actual finish alone starts the task at its scheduled start, never after the finish.
    assert_eq!((t[5].actual_start, t[5].actual_finish), (Some(at(2026, 3, 2, 8)), Some(at(2026, 3, 2, 12))));
    check_baselines(&i.project).unwrap();
    model::schedule(&i.project).unwrap();
}

#[test]
fn status_date_and_milestone_flags_are_imported() {
    let i = mspdi(&plan_with(
        "<StatusDate>2026-03-10T17:00:00</StatusDate>",
        &[
            (1, "Review", 8, "<Milestone>1</Milestone>"),
            (2, "Handover", 0, "<Milestone>0</Milestone>"),
            (3, "Sign-off", 0, "<Milestone>1</Milestone>"),
            (4, "Build", 16, "<Milestone>0</Milestone>"),
        ],
        "",
    ));
    assert_eq!(i.project.status_date, Some(d(2026, 3, 10)));
    let marks: Vec<Option<bool>> = i.project.tasks.iter().map(|t| t.milestone).collect();
    assert_eq!(marks, [Some(true), Some(false), None, None], "a flag that says what the duration does is no mark");
    // A summary flagged as a milestone: the flag is dropped with a line.
    let s = plan(&[(1, "Phase", 0, "<Milestone>1</Milestone>"), (2, "Inside", 8, "")]).replacen(
        "<OutlineLevel>1</OutlineLevel><Duration>PT8H",
        "<OutlineLevel>2</OutlineLevel><Duration>PT8H",
        1,
    );
    let i = mspdi(&s);
    assert_eq!(i.project.tasks[0].milestone, None);
    let l = find(&i, "Milestone");
    assert_eq!((l.outcome, l.place.as_str()), (Outcome::Dropped, "ID 1 Phase"));
}

#[test]
fn task_and_assignment_baselines_are_imported() {
    let baseline = |n: &str, rest: &str| format!("<Baseline><Number>{n}</Number>{rest}</Baseline>");
    let task = [
        baseline(
            "0",
            "<Start>2026-03-02T08:00:00</Start><Finish>2026-03-04T17:00:00</Finish><Duration>PT24H0M0S</Duration><Work>PT24H0M0S</Work><Cost>72050</Cost>",
        ),
        baseline("10", "<Start>2026-03-09T08:00:00</Start><Finish>2026-03-09T24:00:00</Finish>"),
        baseline("3", "<Start>2026-03-09T08:00:00</Start><Finish>2026-03-09T17:00:00</Finish><Work>-PT8H0M0S</Work>"),
        baseline("0", "<Start>2026-03-10T08:00:00</Start><Finish>2026-03-10T17:00:00</Finish>"),
        baseline("11", "<Start>2026-03-10T08:00:00</Start><Finish>2026-03-10T17:00:00</Finish>"),
        baseline("2", "<Interim>1</Interim><Start>2026-03-10T08:00:00</Start><Finish>2026-03-10T17:00:00</Finish>"),
        baseline("4", "<Start>2026-03-10T08:00:00</Start>"),
        baseline("5", "<Start>2026-03-10T08:00:00</Start><Finish>2026-03-09T17:00:00</Finish>"),
        baseline(
            "6",
            "<TimephasedData><Type>1</Type></TimephasedData><Start>2026-03-10T08:00:00</Start><Finish>2026-03-10T17:00:00</Finish>",
        ),
    ]
    .concat();
    let after = "<Resources><Resource><UID>1</UID><ID>1</ID><Name>Ada Quill</Name><Type>1</Type><StandardRate>30</StandardRate></Resource>\
<Resource><UID>2</UID><ID>2</ID><Name>Gravel</Name><Type>0</Type><MaterialLabel>t</MaterialLabel></Resource></Resources>\
<Assignments><Assignment><UID>1</UID><TaskUID>1</TaskUID><ResourceUID>1</ResourceUID><Units>1</Units><Work>PT24H0M0S</Work>\
<Baseline><Number>0</Number><Start>2026-03-02T08:00:00</Start><Finish>2026-03-04T17:00:00</Finish><Work>PT24H0M0S</Work><Cost>72000</Cost></Baseline>\
<Baseline><Number>99</Number></Baseline></Assignment>\
<Assignment><UID>2</UID><TaskUID>1</TaskUID><ResourceUID>2</ResourceUID><Units>2.5</Units>\
<Baseline><Number>1</Number><Start>2026-03-02T08:00:00</Start><Finish>2026-03-04T17:00:00</Finish><Work>PT2H30M0S</Work><Cost>0</Cost></Baseline>\
</Assignment></Assignments>";
    let i = mspdi(&plan_with("", &[(1, "Lay the base", 24, &task)], after));
    let t = &i.project.tasks[0];
    assert_eq!(
        *t.baselines,
        [
            Baseline { slot: 0, start: at(2026, 3, 2, 8), finish: at(2026, 3, 4, 17), duration: 1440, work: 1440, cost: 72_050 },
            Baseline { slot: 3, start: at(2026, 3, 9, 8), finish: at(2026, 3, 9, 17), duration: 0, work: 0, cost: 0 },
            Baseline { slot: 6, start: at(2026, 3, 10, 8), finish: at(2026, 3, 10, 17), duration: 0, work: 0, cost: 0 },
            Baseline { slot: 10, start: at(2026, 3, 9, 8), finish: at(2026, 3, 9, 24), duration: 0, work: 0, cost: 0 },
        ]
    );
    let a = &i.project.assignments;
    assert_eq!(a[0].baselines, [AssignmentBaseline { slot: 0, start: at(2026, 3, 2, 8), finish: at(2026, 3, 4, 17), work: 1440, cost: 72_000 }]);
    assert_eq!(
        a[1].baselines,
        [AssignmentBaseline { slot: 1, start: at(2026, 3, 2, 8), finish: at(2026, 3, 4, 17), work: 250, cost: 0 }],
        "a material's baseline work is its quantity, written as hours"
    );
    for (why, place) in [
        ("the same baseline number twice; the first is kept", "ID 1 Lay the base"),
        ("a baseline numbered outside 0 to 10, or an interim plan; dropped", "ID 1 Lay the base"),
        ("a baseline without a start and finish that can be read in order; dropped", "ID 1 Lay the base"),
    ] {
        assert!(i.report.lines.iter().any(|l| l.feature == "Baselines" && l.why == why && l.place == place), "{why}: {:#?}", i.report.lines);
    }
    assert_eq!(find(&i, "Timephased baselines").outcome, Outcome::Dropped);
    assert_eq!(find(&i, "Assignment baselines").place, "Ada Quill on ID 1 Lay the base");
    check_baselines(&i.project).unwrap();
}

#[test]
fn actual_work_and_cost_are_compared_with_ours() {
    // Half of 4 days at £30/h, by the task; its one assignment has 20h done, which is kept, and is
    // £600. The task's 16h and £500 and the assignment's £480 aren't that.
    let after = "<Resources><Resource><UID>1</UID><ID>1</ID><Name>Ada Quill</Name><Type>1</Type><StandardRate>30</StandardRate></Resource></Resources>\
<Assignments><Assignment><UID>1</UID><TaskUID>1</TaskUID><ResourceUID>1</ResourceUID><ActualCost>48000</ActualCost><ActualWork>PT20H0M0S</ActualWork>\
<Units>1</Units><Work>PT32H0M0S</Work></Assignment></Assignments>";
    let inside = "<PercentComplete>50</PercentComplete><ActualStart>2026-03-02T08:00:00</ActualStart><ActualDuration>PT16H0M0S</ActualDuration>\
<ActualWork>PT16H0M0S</ActualWork><ActualCost>50000</ActualCost>";
    let i = mspdi(&plan_with("", &[(1, "Dig", 32, inside)], after));
    let l = find(&i, "Actual cost");
    assert_eq!((l.outcome, l.place.as_str()), (Outcome::Converted, "ID 1 Dig"));
    assert_eq!(i.project.assignments[0].actual_work, Some(1_200));
    assert_eq!(find(&i, "Actual work").place, "ID 1 Dig");
    assert!(!i.report.lines.iter().any(|l| l.feature == "Assignment actual work"));
    assert_eq!(find(&i, "Assignment actual cost").place, "1 assignment");
}

#[test]
fn timephased_actuals_and_actual_overtime_are_dropped_reported() {
    let i = mspdi(&plan(&[(
        1,
        "Dig",
        16,
        "<ActualOvertimeWork>PT2H0M0S</ActualOvertimeWork><TimephasedData><Type>2</Type><UID>1</UID><Value>PT8H0M0S</Value></TimephasedData>",
    )]));
    assert_eq!(find(&i, "Actual overtime").outcome, Outcome::Dropped);
    assert!(find(&i, "Timephased data").why.contains("actual"), "the line says actuals go with it");
}

proptest::proptest! {
    #![proptest_config(proptest::prelude::ProptestConfig::with_cases(256))]

    /// Arbitrary text in every tracking field never panics, and what comes in passes the model's
    /// own checks and schedules or says why.
    #[test]
    fn arbitrary_tracking_fields_never_panic(values in proptest::collection::vec("\\PC{0,24}|-?[0-9]{1,12}|PT[0-9]{1,9}H|[0-9]{4}-[0-9]{2}-[0-9]{2}T[0-9]{2}:[0-9]{2}:00", 16)) {
        let v = |k: usize| values[k].replace(['<', '&'], "");
        let fields = ["ActualStart", "ActualFinish", "ActualDuration", "RemainingDuration", "PercentComplete", "ActualWork", "ActualCost", "Milestone", "PhysicalPercentComplete"];
        let mut inside = String::new();
        for (k, f) in fields.iter().enumerate() {
            inside.push_str(&format!("<{f}>{}</{f}>", v(k)));
        }
        inside.push_str(&format!(
            "<Baseline><Number>{}</Number><Start>{}</Start><Finish>{}</Finish><Duration>{}</Duration><Work>{}</Work><Cost>{}</Cost></Baseline>",
            v(9), v(10), v(11), v(12), v(13), v(14)
        ));
        let after = format!("<Resources><Resource><UID>1</UID><ID>1</ID><Name>Ada</Name><Type>0</Type></Resource></Resources>\
<Assignments><Assignment><UID>1</UID><TaskUID>2</TaskUID><ResourceUID>1</ResourceUID><ActualWork>{}</ActualWork><ActualCost>{}</ActualCost>\
<Baseline><Number>{}</Number><Start>{}</Start><Finish>{}</Finish><Work>{}</Work></Baseline></Assignment></Assignments>",
            v(15), v(14), v(9), v(10), v(11), v(13));
        let text = plan_with(&format!("<StatusDate>{}</StatusDate>", v(15)), &[(1, "A", 16, ""), (2, "B", 8, &inside)], &after);
        if let Ok(i) = import(Format::Mspdi, text.as_bytes()) {
            proptest::prop_assert!(check_baselines(&i.project).is_ok(), "{text}");
            let _ = model::schedule(&i.project);
        }
    }
}

/// The tracked parity fixture comes in whole: nothing in its report, its actuals, baselines,
/// status date and marked milestone as written. Its dates are checked by `parity.rs`.
#[test]
fn the_tracked_parity_fixture_imports_without_a_line() {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/parity/garden-drainage.xml");
    let i = import(Format::Mspdi, &std::fs::read(path).unwrap()).unwrap();
    assert!(i.report.lines.is_empty(), "{}", i.report.text());
    let p = &i.project;
    assert_eq!(p.status_date, Some(d(2026, 3, 10)));
    let dig = p.task(TaskId(3)).unwrap();
    assert_eq!((dig.actual_start, dig.actual_duration, dig.percent_complete()), (Some(at(2026, 3, 6, 8)), 960, 50));
    assert_eq!(dig.baselines.iter().map(|b| b.slot).collect::<Vec<_>>(), [0, 1]);
    assert_eq!(p.assignments[0].baselines.len(), 2);
    assert_eq!(p.task(TaskId(7)).unwrap().milestone, Some(true));
    let s = model::schedule(p).unwrap();
    let dig = &s.tasks[&TaskId(3)];
    assert_eq!((dig.amounts.actual_work, dig.amounts.actual_cost, dig.variance.map(|v| v.finish)), (960, 48_000, Some(960)), "two days late");
    assert_eq!(s.tasks[&TaskId(1)].percent_complete, 56);
}

/// What MSPDI has no field for round-trips through ProjectCraft's own custom field (the last
/// text field not in use, aliased `ProjectCraft`): Milestone marks the flag can't tell from the duration, and when each
/// baseline was saved. Other custom fields stay; a file without the definition (as one from Microsoft
/// Project) reads the field as any other.
#[test]
fn milestone_marks_and_baseline_saved_dates_round_trip_through_our_own_field() {
    let mut p = mspdi(&plan(&[(1, "Review", 8, ""), (2, "Handover", 0, ""), (3, "Build", 16, "")])).project;
    p.tasks[0].milestone = Some(false);
    p.tasks[1].milestone = Some(true);
    let s = model::schedule(&p).unwrap();
    p.set_baseline(&s, 0, None, Some(d(2026, 2, 27))).unwrap();
    p.set_baseline(&s, 3, None, Some(d(2026, 3, 1))).unwrap();
    let xml = projectcraft_interchange::export(Format::Mspdi, &p, Some(&s)).unwrap().text();
    assert!(xml.contains("<Alias>ProjectCraft</Alias>"));
    assert!(xml.contains("<Value>milestone=no; baseline=2026-02-27; baseline3=2026-03-01</Value>"));
    let back = mspdi(&xml);
    let marks: Vec<Option<bool>> = back.project.tasks.iter().map(|t| t.milestone).collect();
    assert_eq!(marks, [Some(false), Some(true), None]);
    assert_eq!(back.project.baselines_saved, p.baselines_saved);
    assert!(back.report.lines.iter().all(|l| !l.feature.starts_with("Custom field")), "{:#?}", back.report.lines);
    assert_eq!(projectcraft_interchange::export(Format::Mspdi, &back.project, Some(&s)).unwrap().text(), xml, "byte for byte");

    // Nothing to carry: no definition, no values.
    let plain = mspdi(&plan(&[(1, "Build", 16, "")])).project;
    let xml = projectcraft_interchange::export(Format::Mspdi, &plain, None).unwrap().text();
    assert!(!xml.contains("ExtendedAttribute"));

    // Another field beside ours is kept; ours without its definition is just a field.
    let own = "<ExtendedAttribute><FieldID>188744016</FieldID><Value>milestone=yes</Value></ExtendedAttribute>";
    let other = "<ExtendedAttribute><FieldID>188743731</FieldID><Value>Garden</Value></ExtendedAttribute>";
    let def = "<ExtendedAttributes><ExtendedAttribute><FieldID>188744016</FieldID><FieldName>Text30</FieldName>\
<Alias>ProjectCraft</Alias></ExtendedAttribute></ExtendedAttributes>";
    let i = mspdi(&plan_with(def, &[(1, "Review", 8, &format!("{own}{other}"))], ""));
    assert_eq!(i.project.tasks[0].milestone, Some(true));
    let shown = |i: &projectcraft_interchange::Import| i.project.tasks[0].details.custom.keys().map(ToString::to_string).collect::<Vec<_>>();
    assert_eq!(shown(&i), ["Text1"]);
    let i = mspdi(&plan(&[(1, "Review", 8, own)]));
    assert_eq!(i.project.tasks[0].milestone, None);
    assert_eq!(shown(&i), ["Text30"]);

    // With Text30 in use, ours moves down to the next one free, and both come back.
    let mut p = i.project;
    p.tasks[0].milestone = Some(true);
    p.set_field_name(model::FieldTable::Task, model::CustomField::from_name("Text29").unwrap(), "Site").unwrap();
    let xml = projectcraft_interchange::export(Format::Mspdi, &p, None).unwrap().text();
    assert!(xml.contains("<FieldName>Text28</FieldName>"));
    let back = mspdi(&xml).project;
    assert_eq!((back.tasks[0].milestone, &back.tasks[0].details, &back.task_fields), (Some(true), &p.tasks[0].details, &p.task_fields));
}
