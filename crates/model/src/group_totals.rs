//! What each group of the task sheet adds up to, as Microsoft Project shows on a group's heading.
//! Each heading is a made-up summary over its rows, in a plan of its own that is never scheduled or
//! kept: so its cells, roll-ups and formulas are those of any summary.

use crate::baseline::{BASELINE_SLOTS, minutes_between};
use crate::tracking::{Share, whole};
use crate::{Amounts, Baseline, EarnedValue, EarnedValues, Outline, Project, Schedule, SheetText, ShownRow, ShownRows, TaskDates, TaskId, Variance};

/// The lines a grouped sheet shows, its headings as summaries.
#[derive(Debug, Clone, PartialEq)]
pub struct GroupTotals {
    /// A task for each line, top to bottom.
    project: Project,
    schedule: Schedule,
}

impl GroupTotals {
    /// Of the rows `shown` of `p`, scheduled as `s`; none when they aren't grouped.
    pub fn new(p: &Project, s: &Schedule, shown: &ShownRows) -> Option<GroupTotals> {
        if !shown.rows.iter().any(|r| matches!(r, ShownRow::Group { .. })) {
            return None;
        }
        // One more than any task's, so that no heading is taken for one.
        let mut next = p.tasks.iter().map(|t| t.id.0).max().unwrap_or(0);
        let mut blank = Project::new("", p.start).new_task(String::new(), 0, 1).ok()?;
        let under = u32::try_from(p.arrangement.group.len()).ok()?.checked_add(1)?;
        let mut tasks = Vec::with_capacity(shown.rows.len());
        for r in &shown.rows {
            tasks.push(match r {
                ShownRow::Task(row) => crate::Task { outline_level: under, ..p.tasks.get(*row)?.clone() },
                ShownRow::Group { level, title, .. } => {
                    next = next.checked_add(1)?;
                    (blank.id, blank.outline_level) = (TaskId(next), u32::try_from(*level).ok()?.checked_add(1)?);
                    blank.name.clone_from(title);
                    blank.clone()
                }
            });
        }
        let mut project = Project { tasks, ..p.clone() };
        let mut schedule = s.clone();
        let off = p.aside_rows();
        for (line, r) in shown.rows.iter().enumerate() {
            let ShownRow::Group { count, .. } = r else { continue };
            let below = shown.rows.get(line.saturating_add(1)..).unwrap_or_default().iter().take(*count);
            let rows: Vec<usize> = below.filter_map(|r| if let ShownRow::Task(row) = r { Some(*row) } else { None }).collect();
            let counted: Vec<usize> = rows.into_iter().filter(|row| off.get(*row) != Some(&true)).collect();
            let Some(head) = project.tasks.get_mut(line) else { continue };
            let Some(d) = total(p, s, &counted, head) else { continue };
            head.duration = d.actual_duration.saturating_add(d.remaining_duration);
            schedule.rolled_up.insert(head.id, head.duration);
            schedule.tasks.insert(head.id, d);
        }
        // A task's own fields are as they were: a formula may read its row or its level.
        let known = SheetText::new(p, Some(s));
        let fields = shown.rows.iter().map(|r| match r {
            ShownRow::Task(row) => known.shown_values(*row),
            ShownRow::Group { .. } => Some(Default::default()),
        });
        let fields = fields.map(Option::unwrap_or_default).collect();
        schedule.fields = None;
        schedule.fields = Some(project.shown_fields_above(&schedule, fields));
        Some(GroupTotals { project, schedule })
    }

    /// The lines as a plan: a cell of a heading is that of its line.
    pub fn project(&self) -> &Project {
        &self.project
    }

    pub fn schedule(&self) -> &Schedule {
        &self.schedule
    }

    /// A line's dates and amounts; none for a heading with nothing under it that counts.
    pub fn dates(&self, line: usize) -> Option<&TaskDates> {
        self.schedule.tasks.get(&self.project.tasks.get(line)?.id)
    }

    /// Each line's earned value, a heading's the sum of its tasks', from `known`, the plan's own.
    pub fn earned(&self, known: &EarnedValues) -> EarnedValues {
        let mut out = known.clone();
        let outline = Outline::of(&self.project);
        for (line, t) in self.project.tasks.iter().enumerate().filter(|(line, _)| outline.is_summary(*line)) {
            let under = self.project.tasks.get(line..outline.subtree_end(line)).unwrap_or_default();
            let sum = under.iter().filter_map(|t| known.0.get(&t.id)).fold(EarnedValue::default(), |a, v| a.with(v));
            out.0.insert(t.id, sum);
        }
        out
    }
}

/// What the tasks in `rows` of `p` come to, and the baselines of `head`, their heading.
fn total(p: &Project, s: &Schedule, rows: &[usize], head: &mut crate::Task) -> Option<TaskDates> {
    let tasks = || rows.iter().filter_map(|r| p.tasks.get(*r));
    let dates = || tasks().filter_map(|t| s.tasks.get(&t.id));
    let mut amounts = Amounts::default();
    dates().for_each(|d| amounts.add(&d.amounts));
    let share = tasks().filter(|t| !t.is_external() || t.is_inserted()).map(Share::of_task).fold(Share::NONE, Share::with);
    let mut d = whole(p, dates(), share, amounts)?;
    for slot in 0..BASELINE_SLOTS {
        let saved = || tasks().filter_map(|t| t.baselines.iter().find(|b| b.slot == slot));
        let (Some(start), Some(finish)) = (saved().map(|b| b.start).min(), saved().map(|b| b.finish).max()) else { continue };
        head.baselines.push(Baseline {
            slot,
            start,
            finish,
            duration: minutes_between(&p.calendar, start, finish),
            work: saved().fold(0, |sum, b| sum.saturating_add(b.work)),
            cost: saved().fold(0, |sum, b| sum.saturating_add(b.cost)),
        });
    }
    d.variance = head.baselines.iter().find(|b| b.slot == 0).map(|b| {
        let each = || dates().filter_map(|d| d.variance);
        Variance {
            start: crate::tracking::slip(&p.calendar, b.start, d.start_at),
            finish: crate::tracking::slip(&p.calendar, b.finish, d.finish_at),
            duration: d.actual_duration.saturating_add(d.remaining_duration).saturating_sub(b.duration),
            work: each().fold(0, |sum, v| sum.saturating_add(v.work)),
            cost: each().fold(0, |sum, v| sum.saturating_add(v.cost)),
        }
    });
    Some(d)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        Arrangement, Column, CustomField, FieldTable, FieldValue, Figure, Link, LinkKind, Progress, ResourceType, Rollup, RowField, RowKey, schedule,
    };

    fn f(name: &str) -> CustomField {
        CustomField::from_name(name).unwrap()
    }

    fn key(field: &str) -> RowKey {
        RowKey { field: RowField::from_name(field).unwrap(), descending: false }
    }

    /// Build (Dig 2 days, then Pour 1 day), Paint 3 days: Dig and Pour in group A, Paint in B.
    /// Saved as the baseline, then Pour takes a day more and Dig is half done.
    fn plan() -> Project {
        let mut p = Project::new("t", "2026-01-05".parse().unwrap());
        for (name, days, level, cost, group) in
            [("Build", 0, 1, 7_000, ""), ("Dig", 2, 2, 10_000, "A"), ("Pour", 1, 2, 5_000, "A"), ("Paint", 3, 1, 3_000, "B")]
        {
            let id = p.add_task(name, days * 480).unwrap();
            let t = p.task_mut(id).unwrap();
            (t.outline_level, t.fixed_cost) = (level, cost);
            if !group.is_empty() {
                p.set_task_field(id, f("Text1"), Some(FieldValue::Text(group.into()))).unwrap();
            }
        }
        let [dig, pour] = [p.tasks[1].id, p.tasks[2].id];
        p.set_preds(pour, vec![Link { pred: dig, kind: LinkKind::FS, lag: 0, lag_unit: crate::DurationUnit::Days }]).unwrap();
        let ann = p.add_resource(Some("Ann"), ResourceType::Work, None).unwrap();
        p.resource_mut(ann).unwrap().standard_rate = 1_000;
        p.assign(dig, ann, None).unwrap();
        let s = crate::schedule_own(&mut p).unwrap();
        p.set_baseline(&s, 0, None, None).unwrap();
        p.task_mut(pour).unwrap().duration = 960;
        p.set_progress(dig, &Progress { percent: Some(50), ..Progress::default() }).unwrap();
        p.arrangement = Arrangement { group: vec![key("Text1")], ..Arrangement::default() };
        p
    }

    fn totals(p: &mut Project) -> GroupTotals {
        let s = crate::schedule_own(p).unwrap();
        let shown = SheetText::new(p, Some(&s)).rows();
        GroupTotals::new(p, &s, &shown).unwrap()
    }

    fn line(g: &GroupTotals, name: &str) -> usize {
        g.project().tasks.iter().position(|t| t.name == name).unwrap()
    }

    /// By hand: 5 to 8 January is 4 days, of which Dig has done one; 100.00 and 50.00 fixed, and 16
    /// hours at 10.00. Build's own 70.00 is in neither group.
    #[test]
    fn a_heading_adds_up_its_tasks() {
        let mut p = plan();
        let g = totals(&mut p);
        let names: Vec<&str> = g.project().tasks.iter().map(|t| t.name.as_str()).collect();
        assert_eq!(names, ["Text1: A", "Dig", "Pour", "Text1: B", "Paint"]);
        let d = g.dates(0).unwrap();
        assert_eq!((d.start.to_string(), d.finish.to_string(), d.percent_complete), ("2026-01-05".into(), "2026-01-08".into(), 25));
        assert_eq!((d.actual_duration, d.remaining_duration), (480, 1_440));
        assert_eq!((d.amounts.work, d.amounts.actual_work, d.amounts.remaining_work), (960, 480, 480));
        assert_eq!((d.amounts.cost, d.amounts.actual_cost), (31_000, 13_000));
        assert_eq!(d.variance.unwrap(), Variance { finish: 480, duration: 480, ..Variance::default() });
        let sheet = SheetText::new(g.project(), Some(g.schedule()));
        assert_eq!([Column::Duration, Column::Work, Column::Cost].map(|c| sheet.cell(0, c)), ["4d", "16h", "£310.00"]);
        let figures = [Figure::RemainingCost, Figure::BaselineDuration, Figure::BaselineWork, Figure::BaselineCost, Figure::PercentWorkComplete];
        assert_eq!(figures.map(|x| sheet.figure(Some(0), x)), ["£180.00", "3d", "16h", "£310.00", "50%"]);
        let d = g.dates(3).unwrap();
        assert_eq!((d.finish.to_string(), d.percent_complete, d.amounts.cost), ("2026-01-07".into(), 0, 3_000));
        assert!(schedule(&p).unwrap().tasks.len() == 4 && p.tasks.len() == 4, "the plan is as it was");
    }

    #[test]
    fn a_nested_heading_adds_up_the_tasks_not_the_headings() {
        let mut p = plan();
        p.task_mut(p.tasks[2].id).unwrap().priority = 900;
        p.arrangement.group.push(key("Priority"));
        let g = totals(&mut p);
        let costs: Vec<(u32, i64)> =
            (0..g.project().tasks.len()).map(|i| (g.project().tasks[i].outline_level, g.dates(i).unwrap().amounts.cost)).collect();
        assert_eq!(costs, [(1, 31_000), (2, 26_000), (3, 26_000), (2, 5_000), (3, 5_000), (1, 3_000), (2, 3_000), (3, 3_000)]);
    }

    #[test]
    fn an_inactive_task_counts_for_nothing() {
        let mut p = plan();
        p.task_mut(p.tasks[2].id).unwrap().inactive = true;
        p.task_mut(p.tasks[3].id).unwrap().inactive = true;
        let g = totals(&mut p);
        assert_eq!((g.dates(0).unwrap().amounts.cost, g.dates(0).unwrap().percent_complete), (26_000, 50));
        assert!(g.dates(line(&g, "Text1: B")).is_none());
    }

    /// A roll-up, a formula used on summaries, one that isn't, and one that reads a task's own row.
    #[test]
    fn a_custom_field_has_its_roll_up_or_its_formula() {
        let mut p = plan();
        for (row, n) in [(1, 30_000), (2, 50_000)] {
            p.set_task_field(p.tasks[row].id, f("Number1"), Some(FieldValue::Number(n))).unwrap();
        }
        p.set_rollup(f("Number1"), Some(Rollup::Sum)).unwrap();
        p.set_formula_in(FieldTable::Task, f("Number2"), "[Number1] * 2", true).unwrap();
        p.set_formula_in(FieldTable::Task, f("Number3"), "[Number1] * 2", false).unwrap();
        p.set_formula_in(FieldTable::Task, f("Number4"), "[ID]", false).unwrap();
        p.set_rollup(f("Number4"), Some(Rollup::Sum)).unwrap();
        let g = totals(&mut p);
        let sheet = SheetText::new(g.project(), Some(g.schedule()));
        assert_eq!(["Number1", "Number2", "Number3", "Number4"].map(|n| sheet.cell(0, Column::Custom(f(n)))), ["8", "16", "", "5"]);
        assert_eq!(sheet.cell(0, Column::Custom(f("Text1"))), "");
    }

    #[test]
    fn earned_value_is_added_up_and_its_indices_worked_out() {
        let mut p = plan();
        let g = totals(&mut p);
        let known = p.earned_value(&schedule(&p).unwrap(), "2026-01-30".parse().unwrap());
        let v = g.earned(&known).0[&g.project().tasks[0].id];
        assert_eq!((v.planned, v.budget, v.actual, v.earned), (31_000, 31_000, 13_000, 13_000));
        assert_eq!(v.cost_index(), Some(100));
    }

    #[test]
    fn an_ungrouped_sheet_has_none() {
        let mut p = plan();
        p.arrangement = Arrangement::default();
        let s = crate::schedule_own(&mut p).unwrap();
        assert!(GroupTotals::new(&p, &s, &SheetText::new(&p, Some(&s)).rows()).is_none());
    }
}
