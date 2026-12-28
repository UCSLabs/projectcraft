//! M4b.1: the Microsoft Project XML export check, a worked example a rule. The generated plans'
//! sweep (no "Changed on export" line) is in the engine's `tests/mspdi_export.rs`.

use projectcraft_interchange::model::{Column, Columns, Date, Project, UnitsFormat, schedule};
use projectcraft_interchange::{Format, Report, export, import};

fn plan() -> Project {
    let mut p = Project::new("Shed", Date::from_ymd(2026, 3, 2).unwrap());
    p.add_task("Base", 480).unwrap();
    p.add_task("Walls", 960).unwrap();
    p
}

fn report(p: &Project) -> Report {
    export(Format::Mspdi, p, None).unwrap().report
}

/// The report's lines as `outcome | feature | place`.
fn lines(p: &Project) -> Vec<String> {
    report(p).lines.iter().map(|l| format!("{} | {} | {}", l.outcome.label(), l.feature, l.place)).collect()
}

#[test]
fn a_fully_modelled_plan_loses_nothing() {
    assert!(lines(&plan()).is_empty());
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/parity/garden-drainage.xml");
    let tracked = import(Format::Mspdi, &std::fs::read(path).unwrap()).unwrap().project;
    let r = report(&tracked);
    assert!(r.lines.is_empty() && !r.has_loss(), "{}", r.text());
}

#[test]
fn spaces_at_the_ends_of_names_are_converted() {
    let mut p = plan();
    p.tasks[1].name = " Walls ".into();
    p.name = "  ".into();
    assert_eq!(lines(&p), ["Converted | Task names | ID 2  Walls ", "Converted | Project name | Project"]);
    assert!(!report(&p).has_loss(), "a change alone doesn't ask");
}

#[test]
fn a_summary_s_milestone_mark_is_dropped_and_a_mark_that_matches_the_duration_is_not() {
    let mut p = plan();
    let walls = p.tasks[1].id;
    p.indent(&[walls]).unwrap();
    p.tasks[0].milestone = Some(true);
    assert_eq!(lines(&p), ["Dropped | Milestone mark | ID 1 Base"]);
    let mut q = plan();
    q.tasks[1].milestone = Some(false);
    assert!(lines(&q).is_empty(), "the mark says what the duration does");
}

#[test]
fn view_settings_ride_on_the_tasks_and_a_plan_without_tasks_drops_them() {
    let mut p = plan();
    p.columns = Columns::default().with(Column::Priority, true);
    p.options.units_format = UnitsFormat::Decimal;
    assert!(lines(&p).is_empty(), "carried in ProjectCraft's own field: {:?}", lines(&p));
    let back = import(Format::Mspdi, export(Format::Mspdi, &p, None).unwrap().text().as_bytes()).unwrap().project;
    assert_eq!((back.columns, back.options.units_format), (p.columns.clone(), UnitsFormat::Decimal));
    let mut empty = Project::new("Empty", Date::from_ymd(2026, 3, 2).unwrap());
    empty.columns = p.columns.clone();
    empty.options.units_format = UnitsFormat::Decimal;
    assert_eq!(lines(&empty), ["Dropped | Task sheet columns | Project", "Dropped | Units format | Project"]);
    assert!(report(&empty).has_loss());
}

/// Another program is told durations as time, so only what a person reads has the labels.
#[test]
fn unit_labels_stay_out_of_files() {
    let mut p = plan();
    let short = [Format::Csv, Format::Mspdi].map(|f| export(f, &p, None).unwrap().text());
    p.options.labels = projectcraft_interchange::model::UnitLabels { hours: 1, days: 2, space: true, ..Default::default() };
    assert_eq!(lines(&p), ["Dropped | Unit labels | Project"]);
    assert_eq!([Format::Csv, Format::Mspdi].map(|f| export(f, &p, None).unwrap().text()), short);
}

#[test]
fn saved_dates_are_kept_while_a_task_holds_the_baseline() {
    let mut p = plan();
    p.baselines_saved.insert(0, Date::from_ymd(2026, 3, 1).unwrap());
    assert_eq!(lines(&p), ["Converted | Baseline saved dates | Project"], "no task holds Baseline");
    let s = schedule(&p).unwrap();
    p.set_baseline(&s, 0, None, Date::from_ymd(2026, 3, 1)).unwrap();
    assert!(lines(&p).is_empty(), "the first task carries them: {:?}", lines(&p));
    let mut empty = Project::new("Empty", Date::from_ymd(2026, 3, 2).unwrap());
    empty.baselines_saved.insert(0, Date::from_ymd(2026, 3, 1).unwrap());
    assert_eq!(lines(&empty), ["Converted | Baseline saved dates | Project"]);
}

/// How the plan is levelled is ours alone: its own line, once, and nothing else is said to have changed.
#[test]
fn leveling_options_are_dropped_and_said_so() {
    let mut p = plan();
    let before = lines(&p);
    p.leveling.automatic = true;
    let mut after = lines(&p);
    let i = after.iter().position(|l| l.contains("Leveling options")).unwrap();
    after.remove(i);
    assert_eq!(after, before);
}

#[test]
fn hostile_text_never_panics_the_check() {
    let mut p = plan();
    p.tasks[0].name = "<&>\"'\u{0}\u{FEFF} ]]>".into();
    p.name = "\u{202E}".repeat(300);
    let _ = report(&p);
}
