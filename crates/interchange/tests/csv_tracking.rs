//! CSV Tracking and Variance tables: written as a table's columns, read back as progress, a
//! baseline and the milestone mark.

use projectcraft_interchange::model::{self, Date, DurationUnit, Moment, TaskId};
use projectcraft_interchange::{Format, Import, SheetColumn, Table, TrackingColumn, export, export_csv, import};

fn drainage() -> Import {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/parity/garden-drainage.xml");
    import(Format::Mspdi, &std::fs::read(path).unwrap()).unwrap()
}

/// The import, without the project start and currency lines every CSV gets.
fn csv(text: &str) -> Import {
    let mut i = import(Format::Csv, text.as_bytes()).unwrap();
    i.report.lines.retain(|l| l.feature != "Project start" && l.feature != "Currency");
    i
}

fn at(y: i32, m: u32, d: u32, h: u16) -> Moment {
    Moment { date: Date::from_ymd(y, m, d).unwrap(), minute: h * 60 }
}

/// Every column: the Entry table's, then each tracking column once.
fn all_columns(p: &model::Project) -> Vec<SheetColumn> {
    let mut c = Table::Entry.file_columns(p);
    // Earned value is worked out again, never read.
    c.extend(TrackingColumn::ALL.into_iter().filter(|c| !matches!(c, TrackingColumn::Earned(_))).map(SheetColumn::Tracking));
    c
}

#[test]
fn tables_name_their_columns_as_project_does() {
    let p = drainage().project;
    let names = |t: Table| t.columns(&p).iter().map(|c| c.name()).collect::<Vec<_>>();
    assert_eq!(
        names(Table::Tracking),
        ["Actual Start", "Actual Finish", "% Complete", "Actual Duration", "Remaining Duration", "Actual Cost", "Actual Work"]
    );
    assert_eq!(
        names(Table::Variance),
        [
            "Start",
            "Finish",
            "Baseline Start",
            "Baseline Finish",
            "Start Variance",
            "Finish Variance",
            "Duration Variance",
            "Work Variance",
            "Cost Variance"
        ]
    );
    assert_eq!(Table::from_name(" tracking "), Some(Table::Tracking));
    assert_eq!(TrackingColumn::from_name("% complete"), Some(TrackingColumn::PercentComplete));
}

#[test]
fn the_entry_table_is_the_plain_export() {
    let i = drainage();
    let s = model::schedule(&i.project).unwrap();
    let entry = Table::Entry.file_columns(&i.project);
    assert_eq!(export_csv(&i.project, Some(&s), &entry).text(), export(Format::Csv, &i.project, Some(&s)).unwrap().text());
}

#[test]
fn the_tracking_and_variance_tables_show_the_schedule() {
    let i = drainage();
    let s = model::schedule(&i.project).unwrap();
    let text = export_csv(&i.project, Some(&s), &Table::Tracking.columns(&i.project)).text();
    let rows: Vec<&str> = text.trim_start_matches('\u{feff}').lines().collect();
    assert_eq!(
        rows[0],
        "ID,Task Name,Actual Start,Actual Finish,% Complete,Actual Duration,Remaining Duration,Actual Cost,Actual Work,Outline Level"
    );
    assert_eq!(rows[3], "3,Dig the trenches,2026-03-06,,50%,2d,2d,£480.00,16h,2", "{text}");
    let text = export_csv(&i.project, Some(&s), &Table::Variance.columns(&i.project)).text();
    let dig = text.lines().nth(3).unwrap();
    assert!(dig.starts_with("3,Dig the trenches,"), "{dig}");
    assert!(dig.contains(",2d,"), "finish variance two days: {dig}");
    let header: Vec<&str> = text.trim_start_matches('\u{feff}').lines().next().unwrap().split(',').collect();
    let at = header.iter().position(|h| *h == "Duration Variance").unwrap();
    assert_eq!(dig.split(',').nth(at), Some("0d"), "moved, not longer: {text}");
    let milestone = export_csv(&i.project, Some(&s), &[SheetColumn::Tracking(TrackingColumn::Milestone)]).text();
    let marks: Vec<&str> = milestone.lines().skip(1).map(|l| l.split(',').nth(2).unwrap()).collect();
    assert_eq!(marks, ["No", "No", "No", "No", "Yes", "No", "Yes"]);
}

#[test]
fn every_column_comes_back_and_goes_out_the_same() {
    let i = drainage();
    let s = model::schedule(&i.project).unwrap();
    let first = export_csv(&i.project, Some(&s), &all_columns(&i.project)).text();
    let back = csv(&first);
    let p = &back.project;
    let lines: Vec<String> = back.report.lines.iter().map(|l| format!("{} | {} | {}", l.feature, l.place, l.why)).collect();
    // The worked-out columns aren't read; nothing else is a line.
    for line in &lines {
        assert!(line.contains(" column |") && line.contains("works"), "{line}");
    }
    let dig = p.task(TaskId(3)).unwrap();
    assert_eq!((dig.actual_start, dig.actual_duration, dig.percent_complete()), (Some(at(2026, 3, 6, 8)), 960, 50));
    let b = &dig.baselines[0];
    assert_eq!((b.slot, b.start, b.finish, b.duration), (0, at(2026, 3, 4, 8), at(2026, 3, 9, 17), 1920));
    let survey = p.task(TaskId(2)).unwrap();
    assert_eq!((survey.actual_start, survey.actual_finish), (Some(at(2026, 3, 2, 8)), Some(at(2026, 3, 4, 17))));
    assert_eq!(p.task(TaskId(7)).unwrap().milestone, Some(true));
    // A CSV holds no resource rates, so the costs differ from the first; from then on it's stable.
    let s2 = model::schedule(p).unwrap();
    let second = export_csv(p, Some(&s2), &all_columns(p)).text();
    let without_costs = |text: &str| text.replace("£960.00", "£0.00").replace("£480.00", "£0.00");
    assert_eq!(second, without_costs(&first));
    let again = csv(&second).project;
    let s3 = model::schedule(&again).unwrap();
    assert_eq!(export_csv(&again, Some(&s3), &all_columns(&again)).text(), second);
}

#[test]
fn progress_cells_are_read_as_typed() {
    let i = csv("Task Name,Duration,Actual Start,% Complete,Remaining Duration,Milestone\n\
        Dig,4d,2026-11-02,50%,,\n\
        Fill,2d,,,1d,\n\
        Sign off,3d,,,,Yes\n\
        Handover,0d,,,,No\n");
    assert!(i.report.lines.is_empty(), "{}", i.report.text());
    let t = &i.project.tasks;
    assert_eq!((t[0].actual_start, t[0].actual_duration), (Some(at(2026, 11, 2, 8)), 960));
    assert_eq!((t[1].actual_duration, t[1].remaining_duration()), (480, 480), "remaining 1d of 2d: 1d done");
    assert_eq!((t[2].milestone, t[3].milestone), (Some(true), Some(false)));
    assert_eq!(t[3].duration_unit, DurationUnit::Days);
}

#[test]
fn remaining_without_a_duration_sets_it() {
    let i = csv("Task Name,Actual Duration,Remaining Duration\nDig,1d,3d\n");
    let t = &i.project.tasks[0];
    assert_eq!((t.duration, t.actual_duration), (1920, 480));
}

#[test]
fn a_baseline_takes_its_amounts_from_the_variance() {
    let i = csv("Task Name,Duration,Fixed Cost,Baseline Start,Baseline Finish,Work Variance,Cost Variance\n\
        Paint,2d,$500.00,2026-11-02,2026-11-02,,-$100.00\n");
    assert!(i.report.lines.is_empty(), "{}", i.report.text());
    let b = &i.project.tasks[0].baselines[0];
    assert_eq!((b.start, b.finish, b.duration, b.work, b.cost), (at(2026, 11, 2, 8), at(2026, 11, 2, 17), 480, 0, 60_000));
}

#[test]
fn hostile_tracking_cells_are_left_out_with_a_line() {
    let i = csv(
        "Task Name,Duration,Actual Start,Actual Finish,% Complete,Actual Duration,Milestone,Baseline Start,Baseline Finish,Cost Variance,Actual Cost,Start Variance\n\
        Far,1d,2900-01-01,,,,,,,,,\n\
        Backwards,1d,2026-11-04,2026-11-02,,,,,,,,\n\
        Odd,1d,,,250%,,,,,,,\n\
        Junk,1d,soon,never,lots,ages,maybe,2026-11-05,2026-11-02,x,£9,3d\n\
        Long,1d,,,,99999d,,2026-11-02,,,,\n\
        Huge,1d,,,,,,2026-11-02,2026-11-02,-99999999999999999,,\n",
    );
    let text = i.report.text();
    for feature in [
        "Actual dates",
        "Actual finish",
        "% Complete",
        "Actual Start or Actual Finish",
        "Actual or Remaining Duration",
        "Milestone",
        "Baseline Start and Baseline Finish",
        "Baseline work and cost",
        "Actual Cost column",
        "Start Variance column",
    ] {
        assert!(i.report.lines.iter().any(|l| l.feature == feature), "no {feature}: {text}");
    }
    let t = &i.project.tasks;
    assert_eq!((t[0].actual_start, t[1].actual_finish, t[2].percent_complete()), (None, None, 0));
    assert!(t[3].baselines.is_empty() && t[4].baselines.is_empty());
    assert_eq!(t[4].actual_duration, 480, "cut to the duration");
    assert!((0..=model::MAX_MONEY).contains(&t[5].baselines[0].cost));
    model::check_baselines(&i.project).unwrap();
    model::schedule(&i.project).unwrap();
}

#[test]
fn variance_columns_without_baseline_dates_are_not_read() {
    let i = csv("Task Name,Duration,Work Variance\nPaint,2d,8h\n");
    assert!(i.project.tasks[0].baselines.is_empty());
    assert_eq!(i.report.lines.len(), 1, "{}", i.report.text());
    assert_eq!(i.report.lines[0].feature, "Work Variance column");
}

proptest::proptest! {
    #![proptest_config(proptest::prelude::ProptestConfig::with_cases(256))]

    #[test]
    fn arbitrary_tracking_cells_never_panic(cells in proptest::collection::vec("[-0-9a-zA-Z%.,: $£]{0,14}", 9)) {
        let row: Vec<String> = cells.iter().map(|c| format!("\"{c}\"")).collect();
        let text = format!(
            "Task Name,Duration,Actual Start,Actual Finish,% Complete,Actual Duration,Remaining Duration,Baseline Start,Baseline Finish,Cost Variance\nA,{}\nB,1d,,,,,,,,\n",
            row.join(",")
        );
        if let Ok(i) = import(Format::Csv, text.as_bytes()) {
            model::check_baselines(&i.project).unwrap();
            let s = model::schedule(&i.project).ok();
            let _ = export_csv(&i.project, s.as_ref(), &all_columns(&i.project));
        }
    }
}
