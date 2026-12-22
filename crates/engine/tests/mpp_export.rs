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
