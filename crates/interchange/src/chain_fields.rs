//! The critical chain in Microsoft Project's files: focused and safe durations and buffers go in
//! custom fields of ProjectCraft's naming, which Project shows and keeps. A plan read with them has
//! them back as its own, and its critical chain is on again.

use std::borrow::Cow;

use crate::model::{BufferKind, CustomField, Date, DurationUnit, Estimates, FieldKind, FieldValue, Moment, Project, TaskId, parse_clock};

const FOCUSED: &str = "ProjectCraft Focused Duration";
const SAFE: &str = "ProjectCraft Safe Duration";
const BUFFER: &str = "ProjectCraft Buffer";

/// The last field of `kind` the plan doesn't use.
fn free(p: &Project, kind: FieldKind) -> Option<CustomField> {
    // A formula can read a field nothing else uses, by the name every plan has for it.
    let formulas: String = p.task_fields.values().map(|s| s.formula.to_lowercase()).collect::<Vec<_>>().join(" ").split_whitespace().collect();
    let read = |f: &CustomField| formulas.contains(&format!("[{}]", f.name().to_lowercase().replace(' ', "")));
    let used =
        |f: &CustomField| read(f) || p.task_fields.contains_key(f) || p.custom_values(crate::model::FieldTable::Task).any(|c| c.contains_key(f));
    (1..=kind.count()).rev().filter_map(|n| CustomField::new(kind, n)).find(|f| !used(f))
}

/// Which of the fields called `base` this name is: `base` itself, `base 2` and so on. The last is ours,
/// so a plan's own field with such a name stays its own.
pub(crate) fn number(name: &str, base: &str) -> Option<u32> {
    let rest = name.get(..base.len()).filter(|n| n.eq_ignore_ascii_case(base)).and_then(|_| name.get(base.len()..))?;
    if rest.is_empty() { Some(1) } else { rest.strip_prefix(' ')?.parse().ok().filter(|n| *n > 1) }
}

fn moment_text(m: Moment) -> String {
    format!("{} {}", m.date, crate::model::clock(m.minute))
}

fn moment_of(day: &str, time: &str) -> Option<Moment> {
    Some(Moment { date: day.parse::<Date>().ok()?, minute: parse_clock(time).ok()? })
}

/// `p` with what its tasks hold for the critical chain in custom fields; `p` itself when they hold none.
pub(crate) fn shown(p: &Project) -> Cow<'_, Project> {
    if p.tasks.iter().all(|t| t.chain.is_empty()) {
        return Cow::Borrowed(p);
    }
    let mut out = p.clone();
    for (name, kind) in [(FOCUSED, FieldKind::Duration), (SAFE, FieldKind::Duration), (BUFFER, FieldKind::Text)] {
        let value = |id: TaskId, e: &Estimates, unit: DurationUnit| match name {
            FOCUSED => e.focused.map(|n| FieldValue::Duration(n, unit)),
            SAFE => e.safe.map(|n| FieldValue::Duration(n, unit)),
            _ => {
                let kind = e.buffer?;
                let b = p.chain_plan().and_then(|c| c.buffers.iter().find(|b| b.task == id));
                let planned = b.map(|b| format!(" {} {} {}", b.size, moment_text(b.start), moment_text(b.end))).unwrap_or_default();
                Some(FieldValue::Text(format!("{}{planned}", kind.name())))
            }
        };
        let values: Vec<_> = p.tasks.iter().map(|t| value(t.id, &t.chain, t.duration_unit)).collect();
        // Every one in use: the export's report says what isn't in the file.
        let Some(field) = free(&out, kind).filter(|_| values.iter().any(Option::is_some)) else { continue };
        let last = p.task_fields.values().filter_map(|s| number(&s.name, name)).max();
        let alias = last.map_or_else(|| name.to_owned(), |n| format!("{name} {}", n.saturating_add(1)));
        out.task_fields.entry(field).or_default().name = alias;
        for (t, v) in out.tasks.iter_mut().zip(values) {
            t.details.custom.extend(v.map(|v| (field, v)));
        }
    }
    Cow::Owned(out)
}

/// Those custom fields back in the tasks, and out of the plan's own. What each buffer was planned as.
pub(crate) fn take(p: &mut Project) -> Vec<(TaskId, i64, Moment, Moment)> {
    let mut planned = Vec::new();
    for (name, kind) in [(FOCUSED, FieldKind::Duration), (SAFE, FieldKind::Duration), (BUFFER, FieldKind::Text)] {
        let ours = p.task_fields.iter().filter(|(f, _)| f.kind() == kind).filter_map(|(f, s)| Some((number(&s.name, name)?, *f)));
        let Some((_, field)) = ours.max() else { continue };
        p.task_fields.remove(&field);
        for t in &mut p.tasks {
            match t.details.custom.remove(&field) {
                Some(FieldValue::Duration(n, _)) if name == FOCUSED => t.chain.focused = Some(n),
                Some(FieldValue::Duration(n, _)) => t.chain.safe = Some(n),
                Some(FieldValue::Text(text)) => {
                    let words: Vec<&str> = text.split(' ').collect();
                    t.chain.buffer = words.first().and_then(|w| BufferKind::from_name(w));
                    if let [_, size, a, at, b, by] = words.as_slice()
                        && let (Ok(size), Some(from), Some(to)) = (size.parse(), moment_of(a, at), moment_of(b, by))
                    {
                        planned.push((t.id, size, from, to));
                    }
                }
                _ => {}
            }
        }
    }
    for t in &mut p.tasks {
        // Typed over in Microsoft Project.
        if t.chain.check().is_err() {
            t.chain.safe = t.chain.focused;
        }
    }
    planned
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::{ChainSettings, Link, LinkKind, schedule};
    use crate::{Format, export, import};

    fn plan() -> Project {
        let mut p = Project::new("t", "2026-01-05".parse().unwrap());
        let ids: Vec<_> = [("Dig", 4), ("Pour", 6), ("Fence", 4), ("Open", 0)].map(|(n, d)| p.add_task(n, d * 480).unwrap()).into();
        for (to, from) in [(1, vec![0]), (3, vec![1, 2])] {
            let link = |i: usize| Link { pred: ids[i], kind: LinkKind::FS, lag: 0, lag_unit: DurationUnit::Days };
            p.set_preds(ids[to], from.into_iter().map(link).collect()).unwrap();
        }
        p.start_chain(ChainSettings::default()).unwrap();
        p
    }

    /// Both formats bring back buffers and estimates as fields Project shows, and the critical chain with them.
    #[test]
    fn the_critical_chain_comes_back_from_a_file() {
        let p = plan();
        let s = schedule(&p).unwrap();
        for format in [Format::Mspdi, Format::Mpp] {
            let file = export(format, &p, Some(&s)).unwrap();
            let lost: Vec<_> = file.report.lines.iter().filter(|l| l.outcome.is_loss()).map(|l| l.feature.as_str()).collect();
            assert_eq!(lost, ["Critical chain"], "{}", file.report.text());
            let mut back = import(format, &file.bytes).unwrap().project;
            assert!(back.task_fields.is_empty());
            for (a, b) in p.tasks.iter().zip(&back.tasks) {
                assert_eq!((&a.name, a.duration, a.chain, &a.preds, b.milestone), (&b.name, b.duration, b.chain, &b.preds, a.milestone));
            }
            let (was, now) = (p.chain_plan().unwrap(), back.chain_plan().unwrap());
            for (a, b) in was.buffers.iter().zip(&now.buffers) {
                assert_eq!((a.task, a.kind, a.size, &a.chain, a.start, a.end), (b.task, b.kind, b.size, &b.chain, b.start, b.end));
            }
            assert_eq!((was.buffers.len(), was.focused, was.committed), (now.buffers.len(), now.focused, now.committed));
            // Off again: the tasks as they were typed.
            back.stop_chain().unwrap();
            assert_eq!(back.tasks.iter().map(|t| (t.duration / 480, t.preds.len())).collect::<Vec<_>>(), [(4, 0), (6, 1), (4, 0), (0, 2)]);
        }
        // Microsoft Project shows them by name.
        let xml = export(Format::Mspdi, &p, Some(&s)).unwrap().text();
        assert!(xml.contains("<Alias>ProjectCraft Safe Duration</Alias>") && xml.contains(">Feeding "), "{xml}");
    }

    /// A field of the plan's own with our name, and a formula worked out before ours were added.
    #[test]
    fn the_plans_own_fields_stay_its_own() {
        let mut p = plan();
        let own = CustomField::from_name("Duration1").unwrap();
        p.task_fields.entry(own).or_default().name = format!("{FOCUSED} 9");
        let first = p.tasks[0].id;
        p.set_task_field(first, own, Some(FieldValue::Duration(960, DurationUnit::Days))).unwrap();
        let sum = CustomField::from_name("Number1").unwrap();
        p.task_fields.entry(sum).or_default().formula = "[Duration10] + 1".into();
        let mut s = schedule(&p).unwrap();
        s.fields = Some(p.shown_fields(Some(&s)));
        for format in [Format::Mspdi, Format::Mpp] {
            let back = import(format, &export(format, &p, Some(&s)).unwrap().bytes).unwrap().project;
            assert_eq!(back.task_fields[&own].name, format!("{FOCUSED} 9"), "{format:?}");
            assert_eq!(back.tasks[0].details.custom.get(&own), p.tasks[0].details.custom.get(&own), "{format:?}");
            assert!(back.tasks.iter().zip(&p.tasks).all(|(a, b)| a.chain == b.chain), "{format:?}");
            assert!(back.chain_plan().is_some());
            let shown = |p: &Project| p.shown_fields(schedule(p).ok().as_ref()).rows[&0].get(&sum).cloned();
            assert!(shown(&p).is_some());
            assert_eq!(back.tasks[0].details.custom.get(&sum).cloned().or_else(|| shown(&back)), shown(&p), "{format:?}");
        }
    }

    #[test]
    fn hostile_buffers_are_only_tasks() {
        let p = plan();
        let xml = export(Format::Mspdi, &p, None).unwrap().text();
        for (from, to) in [
            ("Project 1680", "Project -5"),
            ("Project 1680", "Project 9999999999999999999"),
            ("Feeding ", "Nonsense "),
            ("2026-01-", "9999-12-"),
            ("PredecessorUID>", "Nothing>"),
        ] {
            let mut back = import(Format::Mspdi, xml.replace(from, to).as_bytes()).unwrap().project;
            back.check_chain().unwrap();
            back.stop_chain().unwrap();
            schedule(&back).unwrap();
        }
    }

    #[test]
    fn estimates_with_no_field_left_are_said() {
        let mut p = Project::new("t", "2026-01-05".parse().unwrap());
        let a = p.add_task("A", 960).unwrap();
        p.set_estimates(a, Some(Some(480)), Some(Some(960))).unwrap();
        for n in 1..=FieldKind::Duration.count() {
            p.set_field_name(crate::model::FieldTable::Task, CustomField::new(FieldKind::Duration, n).unwrap(), &format!("D{n}")).unwrap();
        }
        for format in [crate::Format::Mspdi, crate::Format::Mpp] {
            let report = crate::export(format, &p, None).unwrap().report;
            assert!(report.lines.iter().any(|l| l.place.contains("ID 1")), "{format:?}: {}", report.text());
        }
    }
}
