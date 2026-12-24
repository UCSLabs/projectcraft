//! M4b.0: one report type for both directions; export returns its text and a report.

use projectcraft_interchange::{Direction, Format, Outcome, Report, ReportLine, Table, export, export_csv, import};

fn fixture(name: &str) -> Vec<u8> {
    std::fs::read(format!("{}/tests/fixtures/{name}", env!("CARGO_MANIFEST_DIR"))).unwrap()
}

#[test]
fn import_report_says_import() {
    let i = import(Format::Mspdi, &fixture("garden-studio.xml")).unwrap();
    assert_eq!(i.report.direction, Direction::Import);
    assert!(i.report.text().starts_with("Imported "), "{}", i.report.text());
}

#[test]
fn export_returns_text_and_an_export_report() {
    let i = import(Format::Mspdi, &fixture("garden-studio.xml")).unwrap();
    for format in Format::EXPORTS {
        let e = export(format, &i.project, None).unwrap();
        assert!(!e.text().is_empty());
        assert_eq!(e.report.direction, Direction::Export);
        assert_eq!(e.report.format, format);
        assert_eq!(e.report.tasks, i.project.tasks.len());
        assert!(e.report.text().starts_with(&format!("Exported {} tasks to {}.", i.project.tasks.len(), format.name())));
    }
    let e = export_csv(&i.project, None, &Table::Tracking.columns(&i.project));
    assert_eq!((e.report.direction, e.report.format), (Direction::Export, Format::Csv));
}

#[test]
fn losses_are_dropped_and_not_yet_lines() {
    let line = |outcome| ReportLine { outcome, feature: "F".into(), place: "Project".into(), why: "W".into() };
    let mut r = Report { direction: Direction::Export, format: Format::Csv, tasks: 0, lines: vec![] };
    assert!(!r.has_loss());
    r.lines = vec![line(Outcome::Converted), line(Outcome::DatesDiffer)];
    assert!(!r.has_loss(), "changes alone aren't a loss");
    for loss in [Outcome::Dropped, Outcome::NotYetImported, Outcome::ChangedOnExport] {
        r.lines = vec![line(loss)];
        assert!(r.has_loss(), "{loss:?}");
    }
}

#[test]
fn report_round_trips_through_serde() {
    let i = import(Format::Csv, &fixture("kitchen-refit.csv")).unwrap();
    let mut r = i.report;
    r.lines.push(ReportLine { outcome: Outcome::NotYetImported, feature: "Links".into(), place: "ID 4".into(), why: "later".into() });
    let json = serde_json::to_string(&r).unwrap();
    assert!(json.contains("\"direction\":\"import\"") && json.contains("\"format\":\"csv\""), "{json}");
    assert_eq!(serde_json::from_str::<Report>(&json).unwrap(), r);
}
