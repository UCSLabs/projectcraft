//! The built-in reports that are definitions, as the plan's own reports are: they are drawn by the
//! same code, and a copy of one is a report to change. The others have a table for each period of a
//! chart, or pick their tasks in ways a filter can't, and stay as [`crate::report`] draws them.

use crate::model::{ChartKind, Compare, CustomReport, ObjectKind, Project, ReportBy, ReportChart, ReportData, ReportObject, ReportTable, ReportTest};
use crate::report::Printout;

const COSTS: [&str; 5] = ["Cost", "Baseline Cost", "Cost Variance", "Actual Cost", "Remaining Cost"];

/// Objects one under another. A table's height is the least: it grows with its rows.
struct Down {
    report: CustomReport,
    width: i32,
    most: i32,
    y: i32,
}

impl Down {
    fn put(&mut self, title: &str, height: i32, kind: ObjectKind) {
        let (width, y) = (self.width, self.y);
        let object =
            ReportObject { id: 0, x: 0, y, width, height, title: title.to_owned(), alt: String::new(), clear: 0, effects: Default::default(), kind };
        // Its fields and sizes are ours, so it is never refused.
        if self.report.add(object).is_ok() {
            self.y = self.y.saturating_add(height).saturating_add(120);
        }
    }

    fn table(&mut self, title: &str, by: ReportBy, first: &[&str], fields: &[&str], more: impl FnOnce(&mut ReportData)) {
        let mut data = ReportData { by, fields: first.iter().chain(fields).map(|f| (*f).to_owned()).collect(), ..ReportData::default() };
        more(&mut data);
        self.put(title, 310, ObjectKind::Table(ReportTable { data, cards: false }));
    }

    fn tasks(&mut self, title: &str, fields: &[&str], more: impl FnOnce(&mut ReportData)) {
        self.table(title, ReportBy::Tasks, &["ID", "Task Name"], fields, more);
    }

    fn resources(&mut self, title: &str, fields: &[&str]) {
        self.table(title, ReportBy::Resources, &["Resource Name", "Type"], fields, |_| {});
    }

    fn cards(&mut self, fields: &[&str]) {
        let data = ReportData { by: ReportBy::Project, fields: fields.iter().map(|f| (*f).to_owned()).collect(), ..ReportData::default() };
        self.put("", 440, ObjectKind::Table(ReportTable { data, cards: true }));
    }

    /// Bars of all of something and of what is done of it, `count` of them, no taller than a page:
    /// the table under it has every figure.
    fn bars(&mut self, title: &str, by: ReportBy, fields: [&str; 2], filter: ReportTest, count: usize) {
        let count = i32::try_from(count).unwrap_or(i32::MAX);
        let height = count.saturating_mul(200).saturating_add(500).min(self.most.saturating_sub(self.y)).max(1_500);
        let level = (by == ReportBy::Tasks).then_some(1);
        let data = ReportData { by, fields: fields.map(str::to_owned).to_vec(), filter: vec![vec![filter]], level, ..ReportData::default() };
        self.put(title, height, ObjectKind::Chart(ReportChart { chart: ChartKind::Bar, data, legend: true, labels: true, solid: false }));
    }
}

fn test(field: &str, compare: Compare, value: &str) -> ReportTest {
    ReportTest { field: field.to_owned(), compare, value: value.to_owned() }
}

/// A built-in report as a definition; none for one that isn't.
pub fn definition(what: Printout, p: &Project) -> Option<CustomReport> {
    let (width, tall) = crate::canvas::paper(p);
    let mut d = Down { report: CustomReport::new(what.name()), width: (width * 10.0) as i32, most: (tall * 10.0) as i32, y: 0 };
    let outline = crate::model::Outline::of(p);
    let top = || (0..p.tasks.len()).filter(|row| outline.level(*row) == 1).count();
    let people = p.resources.len();
    match what {
        Printout::ResourceOverview => {
            d.bars("Work by resource", ReportBy::Resources, ["Work", "Actual Work"], test("Type", Compare::Equals, "Work"), people);
            d.resources("Resources", &["% Complete", "Work", "Overtime", "Actual Work", "Remaining Work", "Cost"]);
        }
        Printout::ResourceCosts => {
            d.cards(&COSTS);
            d.bars("Cost by resource", ReportBy::Resources, ["Cost", "Actual Cost"], test("Cost", Compare::IsGreaterThan, "0"), people);
            d.resources("Resources", &["Work", "Cost", "Baseline Cost", "Cost Variance", "Actual Cost", "Remaining Cost"]);
        }
        Printout::CostOverview | Printout::TaskCosts => {
            d.cards(&COSTS);
            d.bars("Cost by task", ReportBy::Tasks, ["Cost", "Actual Cost"], test("Cost", Compare::IsGreaterThan, "0"), top());
            if what == Printout::CostOverview {
                d.tasks("Tasks", &COSTS, |x| x.level = Some(1));
                d.resources("Resources", &COSTS);
            } else {
                let fields: Vec<&str> = std::iter::once("Fixed Cost").chain(COSTS).collect();
                d.tasks("Every task", &fields, |x| x.level = u8::try_from(crate::model::MAX_OUTLINE_LEVEL).ok());
            }
        }
        Printout::CriticalTasks => {
            d.tasks("A delay to any of these delays the finish", &["Duration", "Start", "Finish", "% Complete", "Resource Names"], |x| {
                x.filter = vec![vec![test("Critical", Compare::Equals, "Yes"), test("% Complete", Compare::IsLessThan, "100")]];
            });
        }
        Printout::Milestones => {
            d.tasks("", &["Finish", "Deadline", "Finish Variance", "% Complete"], |x| {
                x.filter = vec![vec![test("Milestone", Compare::Equals, "Yes")]];
                x.level = u8::try_from(crate::model::MAX_OUTLINE_LEVEL).ok();
            });
        }
        _ => return None,
    }
    Some(d.report)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_definition_is_whole_and_has_only_fields_there_are() {
        let mut p = Project::new("t", "2026-01-05".parse().unwrap());
        let dig = p.add_task("Dig", 960).unwrap();
        let ann = p.add_resource(Some("Ann"), crate::model::ResourceType::Work, None).unwrap();
        p.assign(dig, ann, None).unwrap();
        let s = crate::model::schedule(&p).unwrap();
        let all: Vec<CustomReport> = Printout::ALL.into_iter().filter_map(|w| definition(w, &p)).collect();
        assert_eq!(all.len(), 6);
        for r in all {
            r.check().unwrap();
            let drawn = crate::canvas::draw(&r, &p, &s, crate::model::DateFormat::Iso);
            assert!(!drawn.is_empty() && drawn.iter().all(|d| d.warnings.is_empty() && !d.cut), "{}: {drawn:?}", r.name);
        }
    }
}
