//! A project written as a Microsoft Project file and read back is the same project, but for what
//! the report names.

mod common;

use projectcraft_engine::interchange::{Format, Outcome};

#[test]
fn generated_plans_come_back_from_an_mpp_with_nothing_changed_unsaid() {
    let mut failed = Vec::new();
    for seed in 0..400 {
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
    assert!(failed.is_empty(), "{} of 400\n{}", failed.len(), failed.iter().take(6).cloned().collect::<Vec<_>>().join("\n"));
}

/// A contour, a break, and both together come back from an `.mpp`, and nothing is said of them; work
/// begun is still evened out, with a line.
#[test]
fn contours_and_splits_of_work_not_begun_are_kept() {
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
    for (contour, split) in [(Contour::Bell, false), (Contour::Flat, true), (Contour::BackLoaded, true)] {
        let s = projectcraft_engine::Session::new(plan(contour, split));
        let e = s.exported(Format::Mpp, None).unwrap();
        // Only that it is experimental.
        assert_eq!(e.report.lines.len(), 1, "{contour:?} {split}: {}", e.report.text());
        let back = projectcraft_engine::Session::import(Format::Mpp, &e.bytes).unwrap();
        assert_eq!((&back.project.tasks, &back.project.assignments), (&s.project.tasks, &s.project.assignments));
        assert_eq!(back.schedule.unwrap().finish, s.schedule.as_ref().unwrap().finish);
    }
    let mut p = plan(Contour::Bell, true);
    let id = p.tasks[0].id;
    p.set_progress(id, &projectcraft_engine::model::Progress { percent: Some(25), ..Default::default() }).unwrap();
    let said = projectcraft_engine::Session::new(p).exported(Format::Mpp, None).unwrap().report.text();
    assert!(said.contains("Split tasks") && said.contains("Work contours"), "{said}");
}
