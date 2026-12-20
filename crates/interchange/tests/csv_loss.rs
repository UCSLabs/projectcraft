//! M4b.2: the CSV export check lists exactly what each table's CSV drops, and only what the plan
//! holds. Checked against the CSV import: export, import, compare.

use projectcraft_interchange::model::{Date, Project, Task, TaskType};
use projectcraft_interchange::{Format, Import, Table, export_csv, import};

fn fixtures() -> Vec<(String, Project)> {
    let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures");
    let mut out = Vec::new();
    for name in ["garden-studio.xml", "patio-costs.xml", "kitchen-refit.csv", "parity/garden-drainage.xml"] {
        let format = if name.ends_with(".csv") { Format::Csv } else { Format::Mspdi };
        out.push((name.to_owned(), import(format, &std::fs::read(dir.join(name)).unwrap()).unwrap().project));
    }
    // What none of the fixtures hold, on the last one's leaf tasks.
    let mut p = out.last().unwrap().1.clone();
    let leaf = p.tasks.len() - 1;
    p.tasks[leaf].task_type = TaskType::FixedDuration;
    p.tasks[leaf].leveling_delay = 480;
    out.push(("tweaked".into(), p));
    out
}

/// Each task feature the check reports, and the part of a task it is.
type Part = fn(&Task) -> String;
const FEATURES: [(&str, Part); 9] = [
    ("Links", |t| format!("{:?}", t.preds.iter().map(|l| (l.kind, l.lag)).collect::<Vec<_>>())),
    ("Constraints", |t| format!("{:?}", t.constraint)),
    ("Deadlines", |t| format!("{:?}", t.deadline)),
    ("Fixed cost", |t| t.fixed_cost.to_string()),
    ("Task type", |t| format!("{:?}", t.task_type)),
    ("Priority", |t| t.priority.to_string()),
    ("Leveling delay", |t| t.leveling_delay.to_string()),
    ("Progress", |t| format!("{:?}", (t.actual_start.is_some(), t.actual_finish.is_some()))),
    ("Milestone mark", |t| format!("{:?}", t.milestone)),
];

#[test]
fn each_table_reports_exactly_the_task_features_its_csv_drops() {
    let mut seen = std::collections::BTreeSet::new();
    for (name, p) in fixtures() {
        for table in Table::ALL {
            let e = export_csv(&p, None, &table.columns(&p));
            let back: Import = import(Format::Csv, e.text.as_bytes()).unwrap();
            assert_eq!(back.project.tasks.len(), p.tasks.len(), "{name} {table:?}");
            for (feature, part) in FEATURES {
                let lost = p.tasks.iter().zip(&back.project.tasks).any(|(a, b)| part(a) != part(b));
                let reported = e.report.lines.iter().any(|l| l.feature == feature);
                assert_eq!(reported, lost, "{name} {table:?} {feature}:\n{}", e.report.text());
                if lost {
                    seen.insert(feature);
                }
            }
        }
    }
    let unseen: Vec<_> = FEATURES.iter().map(|f| f.0).filter(|f| !seen.contains(f)).collect();
    assert!(unseen.is_empty(), "no fixture holds {unseen:?}");
}

#[test]
fn an_empty_plan_loses_nothing() {
    let p = Project::new("Empty", Date::from_ymd(2026, 3, 2).unwrap());
    for table in Table::ALL {
        let e = export_csv(&p, None, &table.columns(&p));
        assert!(e.report.lines.is_empty(), "{table:?}: {}", e.report.text());
    }
}

#[test]
fn lines_name_the_tasks_and_are_losses() {
    let (_, p) = fixtures().remove(3);
    let e = export_csv(&p, None, &Table::Tracking.columns(&p));
    assert!(e.report.has_loss());
    let links = e.report.lines.iter().find(|l| l.feature == "Links").unwrap();
    assert!(links.place.starts_with("ID "), "{}", links.place);
    assert!(e.report.lines.iter().all(|l| l.outcome == projectcraft_interchange::Outcome::Dropped));
}

/// A column that is written doesn't always carry its field: Baseline Finish holds a date and no
/// time, an unknown currency symbol makes a cost unreadable, Start is empty without a schedule,
/// and Actual and Remaining Duration rebuild a duration. Each line is there exactly when the
/// import lost it, with and without a schedule.
#[test]
fn written_columns_report_what_they_do_not_carry_exactly() {
    use projectcraft_interchange::model::{self, Baseline, Currency, Moment, Outline};
    let (_, mut p) = fixtures().remove(3);
    let leaf = p.tasks.len() - 1;
    let day = Moment { date: Date::from_ymd(2026, 3, 2).unwrap(), minute: 8 * 60 };
    let noon = Moment { minute: 12 * 60, ..day };
    p.tasks[leaf].baselines = vec![Baseline { slot: 0, start: day, finish: noon, duration: 240, work: 0, cost: 0 }];
    p.tasks[leaf].fixed_cost = 1250;
    p.currency = Currency::new("USD", Some("US$"), None).unwrap();
    let s = model::schedule(&p).unwrap();
    let outline = Outline::of(&p);
    for schedule in [None, Some(&s)] {
        for table in Table::ALL {
            let e = export_csv(&p, schedule, &table.columns(&p));
            let back = import(Format::Csv, e.text.as_bytes()).unwrap().project;
            let pairs = || p.tasks.iter().zip(&back.tasks).enumerate();
            let lost = [
                ("Durations", pairs().any(|(r, (a, b))| !outline.is_summary(r) && a.duration != b.duration)),
                ("Baselines", pairs().any(|(_, (a, b))| a.baselines != b.baselines)),
                ("Fixed cost", pairs().any(|(_, (a, b))| a.fixed_cost != b.fixed_cost)),
                ("Project start", back.start != p.start),
                ("Currency", back.currency != p.currency),
            ];
            for (feature, lost) in lost {
                let reported = e.report.lines.iter().any(|l| l.feature == feature);
                assert_eq!(reported, lost, "{table:?} schedule {} {feature}:\n{}", schedule.is_some(), e.report.text());
            }
        }
    }
}
