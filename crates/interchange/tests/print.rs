//! Printed pages: every row once, everything within the page, whatever a plan holds.

use projectcraft_interchange::page::Mark;
use projectcraft_interchange::{Format, ImportError, Table, export, import, model, print};

fn texts(page: &projectcraft_interchange::page::Page) -> Vec<&str> {
    page.marks.iter().filter_map(|m| if let Mark::Text { text, .. } = m { Some(text.as_str()) } else { None }).collect()
}

fn plan(n: usize) -> model::Project {
    let mut p = model::Project::new("Fit-out", "2026-01-05".parse().unwrap());
    for i in 0..n {
        let id = p.add_task(format!("Task number {i}"), if i % 7 == 6 { 0 } else { 960 }).unwrap();
        if i > 0 {
            let pred = p.tasks[i - 1].id;
            p.set_preds(id, vec![serde_json::from_value(serde_json::json!({"pred": pred})).unwrap()]).unwrap();
        }
    }
    p
}

#[test]
fn every_row_prints_once_with_headings_on_every_page() {
    let p = plan(100);
    let s = model::schedule(&p).unwrap();
    let pages = print::sheet(&p, Some(&s), &Table::Entry.columns(&p)).pages;
    assert!(pages.len() > 2);
    for i in 0..100 {
        let name = format!("Task number {i}");
        assert_eq!(pages.iter().flat_map(texts).filter(|t| **t == name).count(), 1, "{name}");
    }
    for (i, page) in pages.iter().enumerate() {
        let t = texts(page);
        assert!(t.contains(&"Task Name") && t.contains(&"Fit-out"));
        assert!(t.contains(&format!("Page {} of {}", i + 1, pages.len()).as_str()));
    }
}

#[test]
fn nothing_is_drawn_off_the_page_however_far_the_dates_run() {
    let mut p = plan(12);
    p.gantt = model::GanttFormat { slack: true, late: true, baseline: true, ..Default::default() };
    p.tasks[3].deadline = Some("9999-12-31".parse().unwrap());
    p.tasks[4].deadline = Some("2026-01-20".parse().unwrap());
    p.tasks[11].constraint = model::Constraint::from_code("SNET", Some("2140-03-01".parse().unwrap())).unwrap();
    for (from, to) in [(None, None), (Some("2026-01-10"), Some("2026-01-20")), (Some("0001-01-01"), Some("9999-12-31")), (Some("3000-01-01"), None)] {
        for paper in model::Paper::ALL {
            for margin in [0, 50] {
                let day = |d: Option<&str>| d.map(|d| d.parse().unwrap());
                p.page = model::PageSetup { paper, margin, landscape: margin == 0, chart: true, from: day(from), to: day(to) };
                let s = model::schedule(&p).unwrap();
                for table in [Table::Entry, Table::Cost] {
                    for page in print::sheet(&p, Some(&s), &table.columns(&p)).pages {
                        for m in &page.marks {
                            let points = match m {
                                Mark::Fill { points, .. } | Mark::Line { points, .. } => points.clone(),
                                Mark::Text { x, y, size, bold, text, .. } => {
                                    vec![(*x, *y), (x + projectcraft_interchange::page::text_width(text, *size, *bold), y - size)]
                                }
                            };
                            // A link steps out up to 9 points round a bar at the edge.
                            let ok = |v: f32, max: f32| v.is_finite() && (-12.0..=max + 12.0).contains(&v);
                            assert!(points.iter().all(|(x, y)| ok(*x, page.width) && ok(*y, page.height)), "{m:?}");
                        }
                    }
                }
            }
        }
    }
}

#[test]
fn a_pdf_says_what_it_left_off_and_isn_t_a_plan() {
    let mut p = plan(2);
    p.add_task("任务", 480).unwrap();
    let e = export(Format::Pdf, &p, model::schedule(&p).ok().as_ref()).unwrap();
    assert!(e.bytes.starts_with(b"%PDF-1.4") && e.bytes.ends_with(b"%%EOF\n"));
    let report = e.report.text();
    assert!(report.contains("didn't fit across the page") && report.contains("2 printed as `?`"), "{report}");
    assert_eq!(import(Format::Pdf, &e.bytes).unwrap_err(), ImportError::Pages);
    // No tasks, and a plan that can't be scheduled, still print.
    assert!(export(Format::Pdf, &model::Project::new("", "2026-01-05".parse().unwrap()), None).is_ok());
}
