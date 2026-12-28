//! The fields a formula reads, as Microsoft Project's files name them: `[MSPJ` and the field's
//! `FieldID` for each `[name]`. The numbers are those of its published list of fields (PjField).

use crate::custom::{field_id, field_of};
use crate::model::{BASELINE_SLOTS, FieldTable, Project, formula_fields};

const MARK: &str = "MSPJ";

/// A task's start, finish and duration are the ones that can hold a manual task's text, first.
const TASK: [(&str, u32); 48] = [
    ("Name", 14),
    ("Task Name", 14),
    ("ID", 23),
    ("Unique ID", 86),
    ("Outline Level", 85),
    ("Notes", 15),
    ("WBS", 16),
    ("Start", 1285),
    ("Finish", 1286),
    ("Duration", 1287),
    ("Start", 35),
    ("Finish", 36),
    ("Duration", 29),
    ("Work", 0),
    ("Cost", 5),
    ("Fixed Cost", 8),
    ("Actual Start", 41),
    ("Actual Finish", 42),
    ("Actual Duration", 28),
    ("Actual Work", 2),
    ("Actual Cost", 7),
    ("Remaining Duration", 31),
    ("Remaining Work", 4),
    ("Remaining Cost", 10),
    ("% Complete", 32),
    ("% Work Complete", 33),
    ("Free Slack", 21),
    ("Total Slack", 22),
    ("Late Start", 39),
    ("Late Finish", 40),
    ("Critical", 19),
    ("Milestone", 24),
    ("Summary", 92),
    ("Active", 1279),
    ("Task Mode", 1280),
    ("Estimated", 396),
    ("Deadline", 437),
    ("Effort Driven", 132),
    ("Priority", 25),
    ("Leveling Delay", 20),
    ("Predecessors", 47),
    ("Resource Names", 49),
    ("Type", 128),
    ("Start Variance", 45),
    ("Finish Variance", 46),
    ("Duration Variance", 30),
    ("Work Variance", 3),
    ("Cost Variance", 9),
];

const RESOURCE: [(&str, u32); 28] = [
    ("ID", 0),
    ("Name", 1),
    ("Unique ID", 27),
    ("Initials", 2),
    ("Group", 3),
    ("Type", 300),
    ("Material Label", 299),
    ("Notes", 20),
    ("Max Units", 4),
    ("Standard Rate", 6),
    ("Overtime Rate", 7),
    ("Cost Per Use", 18),
    ("% Work Complete", 29),
    ("Work", 13),
    ("Overtime Work", 16),
    ("Baseline Work", 15),
    ("Work Variance", 23),
    ("Actual Work", 14),
    ("Remaining Work", 22),
    ("Cost", 12),
    ("Baseline Cost", 17),
    ("Cost Variance", 24),
    ("Actual Cost", 11),
    ("Remaining Cost", 21),
    ("Budget Work", 753),
    ("Budget Cost", 754),
    ("Baseline Budget Work", 756),
    ("Baseline Budget Cost", 757),
];

/// The project's own, in the formulas of tasks and of resources.
const PROJECT: [(&str, u32); 6] =
    [("Status Date", 69), ("Current Date", 99), ("Project Start", 2), ("Project Finish", 3), ("Minutes Per Day", 29), ("Minutes Per Week", 30)];
const PROJECT_BASE: i64 = 0x0240_0000;

/// A task's baseline: the figure, its number in Baseline, and its place from the first of Baseline1's.
const BASELINE: [(&str, u32, u32); 5] = [("Start", 43, 0), ("Finish", 44, 1), ("Cost", 6, 2), ("Work", 1, 3), ("Duration", 27, 5)];

/// The number of the first field of Baseline1 to Baseline10, eleven apart but for a gap in the middle.
fn slot_at(slot: u32) -> u32 {
    if slot <= 5 { 471 + 11 * slot } else { 478 + 11 * slot }
}

fn own(table: FieldTable) -> &'static [(&'static str, u32)] {
    if table == FieldTable::Task { &TASK } else { &RESOURCE }
}

fn base(table: FieldTable) -> i64 {
    if table == FieldTable::Task { crate::custom::TASK } else { crate::custom::RESOURCE }
}

/// The `FieldID` of the field a formula calls `name`; none for one with no number, such as Days Per Month.
fn number(p: &Project, table: FieldTable, name: &str) -> Option<i64> {
    let name = name.split_whitespace().collect::<Vec<_>>().join(" ");
    // As a kept formula looks them up: a custom field by the name it was given, last.
    let original = crate::model::CustomField::from_name(&name).map(|f| field_id(table, f));
    // One of the task's own that has no number isn't a custom field of the same name.
    let named = || p.field_named(table, &name).ok().filter(|_| !formula_fields(table).iter().any(|f| f.eq_ignore_ascii_case(&name)));
    original.or_else(|| built_in(table, &name)).or_else(|| named().map(|f| field_id(table, f)))
}

fn built_in(table: FieldTable, name: &str) -> Option<i64> {
    if let Some((_, n)) = own(table).iter().find(|(own, _)| own.eq_ignore_ascii_case(name)) {
        return Some(base(table) + i64::from(*n));
    }
    if let Some((_, n)) = PROJECT.iter().find(|(own, _)| own.eq_ignore_ascii_case(name)) {
        return Some(PROJECT_BASE + i64::from(*n));
    }
    let (slot, figure) = name.split_once(' ').filter(|_| table == FieldTable::Task)?;
    let slot = slot.get(8..).filter(|_| slot.get(..8).is_some_and(|b| b.eq_ignore_ascii_case("Baseline")))?;
    let (_, first, place) = BASELINE.iter().find(|(own, ..)| own.eq_ignore_ascii_case(figure))?;
    let n = match slot {
        "" => *first,
        _ => slot_at(slot.parse().ok().filter(|s| (1..u32::from(BASELINE_SLOTS)).contains(s))?) + place,
    };
    Some(base(table) + i64::from(n))
}

/// By its original name: how a formula is kept, so a field can be renamed.
fn name(id: i64) -> Option<String> {
    if let Some((_, f)) = field_of(id) {
        return Some(f.to_string());
    }
    if let Some((name, _)) = PROJECT.iter().find(|(_, n)| id == PROJECT_BASE + i64::from(*n)) {
        return Some((*name).to_owned());
    }
    let find = |table| {
        let n = u32::try_from(id.checked_sub(base(table))?).ok()?;
        if let Some((name, _)) = own(table).iter().find(|(_, own)| *own == n) {
            return Some((*name).to_owned());
        }
        let of = |slot: u32| {
            BASELINE.iter().find(|(_, first, place)| n == if slot == 0 { *first } else { slot_at(slot) + place }).map(|(f, ..)| (slot, f))
        };
        let (slot, figure) = (0..u32::from(BASELINE_SLOTS)).filter(|_| table == FieldTable::Task).find_map(of)?;
        Some(if slot == 0 { format!("Baseline {figure}") } else { format!("Baseline{slot} {figure}") })
    };
    // Resources' numbers are past every task's.
    find(FieldTable::Resource).or_else(|| find(FieldTable::Task))
}

/// Every `[field]` of a formula outside its quoted texts, as `with` gives it.
fn fields(text: &str, with: impl Fn(&str) -> Option<String>) -> String {
    let (mut out, mut rest) = (String::with_capacity(text.len()), text);
    while let Some(at) = rest.find(['"', '[']) {
        let (before, from) = rest.split_at(at);
        out.push_str(before);
        let quoted = from.starts_with('"');
        // A text with a quote in it, two together, reads as two texts: the same here.
        let Some(end) = from.get(1..).and_then(|f| f.find(if quoted { '"' } else { ']' })) else {
            out.push_str(from);
            return out;
        };
        let (part, after) = from.split_at(end + 2);
        match part.get(1..end + 1).filter(|_| !quoted).and_then(&with) {
            Some(field) => out.extend(["[", &field, "]"]),
            None => out.push_str(part),
        }
        rest = after;
    }
    out.push_str(rest);
    out
}

/// A formula of `table`'s as a file has it.
/// lean: a field with no number, such as Days Per Month, goes by its name.
pub(crate) fn to_file(p: &Project, table: FieldTable, text: &str) -> String {
    fields(text, |field| Some(format!("{MARK}{}", number(p, table, field)?)))
}

/// Whether every field it reads has a number.
pub(crate) fn numbered(p: &Project, table: FieldTable, text: &str) -> bool {
    let all = std::cell::Cell::new(true);
    fields(text, |field| {
        all.set(all.get() && number(p, table, field).is_some());
        None
    });
    all.get()
}

/// A file's formula with its fields' names.
pub(crate) fn from_file(text: &str) -> String {
    fields(text, |field| name(field.strip_prefix(MARK)?.parse().ok()?))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::CustomField;

    #[test]
    fn fields_go_by_number_and_come_back_by_name() {
        let mut p = Project::new("t", "2026-01-05".parse().unwrap());
        p.set_field_name(FieldTable::Task, CustomField::from_name("Number3").unwrap(), "Crew").unwrap();
        let text = "[duration]/480 & \"[Name] \"\"x\"\"\" & [Crew] + [Baseline10 Work] - [status date] * [Days Per Month]";
        let file = "[MSPJ188744967]/480 & \"[Name] \"\"x\"\"\" & [MSPJ188743769] + [MSPJ188744271] - [MSPJ37748805] * [Days Per Month]";
        assert_eq!(to_file(&p, FieldTable::Task, text), file);
        assert_eq!(
            from_file(file),
            text.replace("[duration]", "[Duration]").replace("[Crew]", "[Number3]").replace("[status date]", "[Status Date]")
        );
        // A custom field called as one of the task's own isn't it, with a number or without.
        let mut named = p.clone();
        for (field, name) in [("Number4", "Duration"), ("Number5", "Days Per Month")] {
            named.set_field_name(FieldTable::Task, CustomField::from_name(field).unwrap(), name).unwrap();
        }
        assert_eq!(to_file(&named, FieldTable::Task, text), file);
        assert_eq!(to_file(&p, FieldTable::Resource, "[Max Units]"), "[MSPJ205520900]");
        // The plain start, a field of no number known, and what isn't whole.
        assert_eq!(
            from_file("[MSPJ188743715] [MSPJ1] [MSPJ] [MSPJ99999999999999999999] [a \"b"),
            "[Start] [MSPJ1] [MSPJ] [MSPJ99999999999999999999] [a \"b"
        );
        // Every field a formula can read has one, but one Project hasn't either.
        for table in [FieldTable::Task, FieldTable::Resource] {
            let without: Vec<String> = formula_fields(table).into_iter().filter(|f| number(&p, table, f).is_none()).collect();
            assert_eq!(without, ["Days Per Month"]);
            for f in formula_fields(table).iter().filter(|f| !without.contains(f)) {
                assert_eq!(from_file(&to_file(&p, table, &format!("[{f}]"))), format!("[{f}]"));
            }
        }
    }
}
