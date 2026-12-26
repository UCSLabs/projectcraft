//! Tables and views of one's own, saved with the project under a name.

use serde::{Deserialize, Serialize};

use crate::{Arrangement, GanttFormat, ModelError, Project};

/// Most tables, and most views, a project keeps.
pub const MAX_SAVED: usize = 100;
/// Most columns a saved table has.
pub const MAX_TABLE_COLUMNS: usize = 200;
const MAX_SAVED_NAME: usize = 60;

/// A table of the task sheet: its columns after ID and Task Name, by heading. One that a version
/// doesn't know is passed over where the table shows, and kept.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct SavedTable {
    pub name: String,
    pub columns: Vec<String>,
}

/// What a view shows and how, as Project's views keep it: which view, its table by name, its
/// filter, sort and group, and its bars.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct SavedView {
    pub name: String,
    /// One of [`SavedView::KINDS`].
    pub view: String,
    pub table: String,
    pub arrangement: Arrangement,
    pub gantt: GanttFormat,
}

impl SavedView {
    /// The views there are, by name.
    pub const KINDS: [&'static str; 15] = [
        "Gantt Chart",
        "Tracking Gantt",
        "Calendar",
        "Network Diagram",
        "Task Usage",
        "Resource Sheet",
        "Resource Usage",
        "Resource Graph",
        "Team Planner",
        "Fever Chart",
        "Leveling Gantt",
        "Multiple Baselines Gantt",
        "Task Sheet",
        "Descriptive Network Diagram",
        "Relationship Diagram",
    ];
}

/// A name for a table or view, cleaned.
fn checked_name(text: &str) -> Result<String, ModelError> {
    let name = crate::details::one_line(text);
    if name.is_empty() || name.chars().count() > MAX_SAVED_NAME {
        return Err(ModelError::Invalid(format!("a table or view needs a name of at most {MAX_SAVED_NAME} characters")));
    }
    Ok(name)
}

fn same(a: &str, b: &str) -> bool {
    a.trim().to_lowercase() == b.trim().to_lowercase()
}

/// `item` in place of the one of its name in `list`, else after them.
fn put<T>(list: &mut Vec<T>, item: T, name: impl Fn(&T) -> &str) -> Result<(), ModelError> {
    match list.iter().position(|x| same(name(x), name(&item))) {
        Some(at) => {
            if let Some(slot) = list.get_mut(at) {
                *slot = item;
            }
        }
        None if list.len() >= MAX_SAVED => return Err(ModelError::Invalid(format!("a project keeps at most {MAX_SAVED} of these"))),
        None => list.push(item),
    }
    Ok(())
}

fn take<T>(list: &mut Vec<T>, name: &str, of: impl Fn(&T) -> &str) -> Result<(), ModelError> {
    let before = list.len();
    list.retain(|x| !same(of(x), name));
    if list.len() == before {
        Err(ModelError::Invalid(format!("nothing is saved as {:?}", name.chars().take(60).collect::<String>())))
    } else {
        Ok(())
    }
}

impl Project {
    pub fn saved_table(&self, name: &str) -> Option<usize> {
        self.saved_tables.iter().position(|t| same(&t.name, name))
    }

    /// Keeps a table, in place of the one of its name.
    pub fn save_table(&mut self, mut table: SavedTable) -> Result<(), ModelError> {
        table.name = checked_name(&table.name)?;
        if table.columns.len() > MAX_TABLE_COLUMNS {
            return Err(ModelError::Invalid(format!("a table has at most {MAX_TABLE_COLUMNS} columns")));
        }
        put(&mut self.saved_tables, table, |t| &t.name)
    }

    pub fn delete_table(&mut self, name: &str) -> Result<(), ModelError> {
        take(&mut self.saved_tables, name, |t| &t.name)
    }

    /// Keeps the way the project shows now as a view, in place of the one of its name. Which summaries
    /// are folded isn't part of it.
    pub fn save_view(&mut self, name: &str, view: &str, table: &str) -> Result<(), ModelError> {
        let kind = SavedView::KINDS.into_iter().find(|k| same(k, view));
        let view = kind.ok_or_else(|| ModelError::Invalid(format!("a view is one of {}", SavedView::KINDS.join(", "))))?.to_owned();
        let arrangement = Arrangement { collapsed: Default::default(), ..self.arrangement.clone() };
        let saved = SavedView { name: checked_name(name)?, view, table: checked_name(table)?, arrangement, gantt: self.gantt };
        put(&mut self.saved_views, saved, |v| &v.name)
    }

    /// Shows the project as a saved view does; which view and table that is, is the window's part.
    pub fn use_view(&mut self, name: &str) -> Result<(), ModelError> {
        let found = self.saved_views.iter().find(|v| same(&v.name, name)).cloned();
        let v = found.ok_or_else(|| ModelError::Invalid(format!("no view is saved as {:?}", name.chars().take(60).collect::<String>())))?;
        self.set_arrangement(Arrangement { collapsed: self.arrangement.collapsed.clone(), ..v.arrangement })?;
        self.gantt = v.gantt;
        Ok(())
    }

    pub fn delete_view(&mut self, name: &str) -> Result<(), ModelError> {
        take(&mut self.saved_views, name, |v| &v.name)
    }

    /// Refuses saved tables and views no command could have made: for a loaded file.
    pub(crate) fn check_saved(&self) -> Result<(), ModelError> {
        let names = [self.saved_tables.iter().map(|t| &t.name).collect::<Vec<_>>(), self.saved_views.iter().map(|v| &v.name).collect()];
        for list in names {
            let unique: std::collections::BTreeSet<String> = list.iter().map(|n| n.trim().to_lowercase()).collect();
            if list.len() > MAX_SAVED || unique.len() != list.len() || list.iter().any(|n| checked_name(n).as_ref() != Ok(*n)) {
                return Err(ModelError::Invalid("the saved tables and views need names of their own".into()));
            }
        }
        if self.saved_tables.iter().any(|t| t.columns.len() > MAX_TABLE_COLUMNS) {
            return Err(ModelError::Invalid(format!("a table has at most {MAX_TABLE_COLUMNS} columns")));
        }
        self.saved_views.iter().try_for_each(|v| v.arrangement.check())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{RowField, RowKey, TaskId};

    #[test]
    fn a_view_brings_back_the_filter_sort_group_and_bars() {
        let mut p = Project::new("t", "2026-01-05".parse().unwrap());
        p.add_task("A", 480).unwrap();
        let key = |field| RowKey { field, descending: false };
        p.arrangement = Arrangement { group: vec![key(RowField::Critical)], collapsed: [TaskId(1)].into(), ..Default::default() };
        p.gantt.slack = true;
        p.save_view(" Critical ", "gantt chart", "Cost").unwrap();
        assert_eq!((p.saved_views[0].name.as_str(), p.saved_views[0].view.as_str()), ("Critical", "Gantt Chart"));
        let folded = p.arrangement.collapsed.clone();
        (p.arrangement.group, p.gantt) = (Vec::new(), GanttFormat::default());
        p.use_view("critical").unwrap();
        assert_eq!((p.arrangement.group.len(), p.gantt.slack, &p.arrangement.collapsed), (1, true, &folded));
        // Saved again under its name, it is the one view.
        p.gantt.slack = false;
        p.save_view("CRITICAL", "Calendar", "Entry").unwrap();
        assert_eq!((p.saved_views.len(), p.saved_views[0].gantt.slack), (1, false));
        assert!(p.save_view("x", "Kanban", "Entry").is_err() && p.save_view(" ", "Calendar", "Entry").is_err() && p.use_view("y").is_err());
        p.check_saved().unwrap();
        p.delete_view("critical").unwrap();
        assert!(p.delete_view("critical").is_err());
    }

    #[test]
    fn tables_are_kept_by_name_and_a_bad_file_s_are_refused() {
        let mut p = Project::new("t", "2026-01-05".parse().unwrap());
        let table = |name: &str, n: usize| SavedTable { name: name.into(), columns: vec!["Cost".into(); n] };
        p.save_table(table("Mine", 2)).unwrap();
        p.save_table(table("mine", 3)).unwrap();
        assert_eq!((p.saved_tables.len(), p.saved_tables[0].columns.len(), p.saved_table(" MINE ")), (1, 3, Some(0)));
        assert!(p.save_table(table("", 1)).is_err() && p.save_table(table("x", MAX_TABLE_COLUMNS + 1)).is_err());
        for i in 1..MAX_SAVED {
            p.save_table(table(&format!("T{i}"), 1)).unwrap();
        }
        assert!(p.save_table(table("one more", 1)).is_err());
        p.check_saved().unwrap();
        p.saved_tables[1].name = "MINE".into();
        assert!(p.check_saved().is_err());
        p.saved_tables = vec![table("a\nb", 1)];
        assert!(p.check_saved().is_err());
    }
}
