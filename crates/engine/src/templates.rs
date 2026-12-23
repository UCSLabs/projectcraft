//! Plans to start from: our own, of invented work, done by roles rather than people.

use projectcraft_time::Date;
use serde_json::json;

use crate::model::{FULL_TIME, Units};
use crate::{CmdError, Session};

/// A plan to start a new project from.
pub struct Template {
    pub name: &'static str,
    pub about: &'static str,
    /// Each task: its outline level, name, days, predecessors by row (as task.setPredecessors
    /// takes them) and resources (as task.setResourceNames). A summary's days are its subtasks'.
    rows: &'static [Row],
}

type Row = (u32, &'static str, i64, &'static str, &'static str);

pub const TEMPLATES: [Template; 5] = [
    Template {
        name: "Software Release",
        about: "From scope to support, tested in two rounds",
        rows: &[
            (1, "Plan", 0, "", ""),
            (2, "Agree the scope", 3, "", "Product owner"),
            (2, "Write the requirements", 5, "2", "Product owner, Analyst"),
            (2, "Requirements agreed", 0, "3", ""),
            (1, "Design", 0, "", ""),
            (2, "Design the screens", 5, "4", "Designer"),
            (2, "Design the data and services", 4, "4", "Lead developer"),
            (1, "Build", 0, "", ""),
            (2, "Build the services", 15, "7", "Lead developer, Developer"),
            (2, "Build the screens", 12, "6, 7", "Developer"),
            (2, "Write the user guide", 6, "10SS+5", "Analyst"),
            (1, "Test", 0, "", ""),
            (2, "Write the test cases", 5, "4", "Tester"),
            (2, "First round of tests", 5, "9, 10, 13", "Tester"),
            (2, "Fix what was found", 5, "14SS+2", "Developer"),
            (2, "Second round of tests", 3, "14, 15", "Tester"),
            (1, "Release", 0, "", ""),
            (2, "Put it live", 1, "11, 16", "Lead developer"),
            (2, "Released", 0, "18", ""),
            (2, "Early support", 10, "19", "Developer[50%]"),
        ],
    },
    Template {
        name: "House Extension",
        about: "Permission, groundworks, shell and finishes",
        rows: &[
            (1, "Before work starts", 0, "", ""),
            (2, "Draw the plans", 10, "", "Architect"),
            (2, "Get permission", 40, "2", ""),
            (2, "Choose the builder", 10, "3", "Owner"),
            (1, "Groundworks", 0, "", ""),
            (2, "Clear the site", 2, "4", "Labourer[200%]"),
            (2, "Dig the foundations", 3, "6", "Labourer[200%]"),
            (2, "Pour the foundations", 1, "7", "Builder"),
            (2, "Concrete cures", 5, "8", ""),
            (1, "Shell", 0, "", ""),
            (2, "Build the walls", 10, "9", "Bricklayer[200%]"),
            (2, "Put on the roof", 6, "11", "Roofer"),
            (2, "Fit the windows and doors", 2, "11", "Joiner"),
            (2, "Weathertight", 0, "12, 13", ""),
            (1, "Inside", 0, "", ""),
            (2, "First fix electrics", 3, "14", "Electrician"),
            (2, "First fix plumbing", 3, "14", "Plumber"),
            (2, "Plaster", 4, "16, 17", "Plasterer"),
            (2, "Plaster dries", 5, "18", ""),
            (2, "Second fix", 4, "19", "Electrician, Plumber, Joiner"),
            (2, "Decorate", 5, "20", "Decorator"),
            (1, "Final inspection", 1, "21", "Owner, Builder"),
            (1, "Finished", 0, "22", ""),
        ],
    },
    Template {
        name: "Product Launch",
        about: "Research, messages, materials and the launch itself",
        rows: &[
            (1, "Research", 0, "", ""),
            (2, "Talk to customers", 10, "", "Market researcher"),
            (2, "Look at the alternatives", 5, "", "Market researcher[50%]"),
            (2, "Choose who it is for", 2, "2, 3", "Product manager"),
            (1, "Prepare", 0, "", ""),
            (2, "Set the price", 3, "4", "Product manager"),
            (2, "Write the messages", 5, "4", "Writer"),
            (2, "Make the website pages", 8, "7", "Designer, Writer[50%]"),
            (2, "Make the sales materials", 6, "6, 7", "Designer[50%]"),
            (2, "Train the sales team", 3, "9", "Sales manager"),
            (1, "Launch", 0, "", ""),
            (2, "Invite the press", 5, "7", "Press officer"),
            (2, "Final check", 1, "8, 10, 12", "Product manager, Sales manager"),
            (2, "Launch day", 0, "13", ""),
            (2, "Follow up", 10, "14", "Sales manager"),
            (2, "Review what was learned", 2, "15", "Product manager"),
        ],
    },
    Template {
        name: "Conference",
        about: "Venue, programme, bookings and the day",
        rows: &[
            (1, "Set up", 0, "", ""),
            (2, "Agree the aims and budget", 3, "", "Organiser"),
            (2, "Find and book the venue", 10, "2", "Organiser"),
            (1, "Programme", 0, "", ""),
            (2, "Choose the themes", 3, "2", "Programme lead"),
            (2, "Invite the speakers", 15, "3, 5", "Programme lead"),
            (2, "Publish the programme", 2, "6", "Programme lead, Publicist"),
            (1, "Bookings", 0, "", ""),
            (2, "Set up online booking", 3, "3", "Booking clerk"),
            (2, "Promote it", 30, "7", "Publicist[50%]"),
            (2, "Take bookings", 30, "7, 9", "Booking clerk[50%]"),
            (1, "The day", 0, "", ""),
            (2, "Order the catering", 2, "11", "Organiser"),
            (2, "Print badges and signs", 3, "11", "Booking clerk"),
            (2, "Set out the rooms", 1, "13, 14", "Organiser, Helper[400%]"),
            (2, "Conference", 1, "15", "Organiser, Programme lead, Helper[400%]"),
            (1, "Thank everyone and settle up", 5, "16", "Organiser"),
        ],
    },
    Template {
        name: "Process Improvement",
        about: "Measure, find the cause, try a change and keep it",
        rows: &[
            (1, "Define", 0, "", ""),
            (2, "State the problem and the aim", 2, "", "Project lead"),
            (2, "Map the process as it is", 4, "2", "Project lead, Process owner"),
            (1, "Measure", 0, "", ""),
            (2, "Decide what to measure", 2, "3", "Analyst"),
            (2, "Collect the figures", 10, "5", "Analyst[50%]"),
            (1, "Find the causes", 0, "", ""),
            (2, "Look for patterns", 4, "6", "Analyst"),
            (2, "Agree the main causes", 1, "8", "Project lead, Process owner, Analyst"),
            (1, "Improve", 0, "", ""),
            (2, "Choose a change", 3, "9", "Project lead, Process owner"),
            (2, "Try it on a small scale", 10, "11", "Process owner[50%]"),
            (2, "Compare the results", 2, "12", "Analyst"),
            (1, "Keep it", 0, "", ""),
            (2, "Write the new procedure", 4, "13", "Process owner"),
            (2, "Train the people who use it", 5, "15", "Process owner"),
            (2, "Handed over", 0, "16", ""),
        ],
    },
];

impl Template {
    /// A new project of it, starting on `start`, with nothing to undo.
    pub fn start(&self, start: Date) -> Result<Session, CmdError> {
        let mut s = Session::new(crate::model::Project::new(self.name, start));
        for (level, name, days, ..) in self.rows {
            s.run("task.add", &json!({"name": name, "duration": days}))?;
            let task = s.project.tasks.last_mut().ok_or_else(|| CmdError::Params("no task was added".into()))?;
            task.outline_level = *level;
        }
        for ((.., preds, who), id) in self.rows.iter().zip(1u32..) {
            if !preds.is_empty() {
                s.run("task.setPredecessors", &json!({"id": id, "text": preds}))?;
            }
            if !who.is_empty() {
                s.run("task.setResourceNames", &json!({"id": id, "text": who}))?;
            }
        }
        // A role has as many people as its largest task needs.
        let mut roles: std::collections::BTreeMap<u32, u32> = s.project.resources.iter().map(|r| (r.id.0, FULL_TIME)).collect();
        for a in &s.project.assignments {
            if let (Some(most), Units::Work(n)) = (roles.get_mut(&a.resource.0), a.units) {
                *most = n.max(*most);
            }
        }
        for (id, most) in roles {
            s.run("resource.set", &json!({"id": id, "generic": true, "maxUnits": most.saturating_mul(100) / FULL_TIME}))?;
        }
        Ok(Session::new(s.project))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Each makes a plan that schedules and saves; nobody has too much to do that levelling can't
    /// settle, and every task but the first leads on from another.
    #[test]
    fn every_template_is_a_sound_plan() {
        let start = Date::from_ymd(2026, 11, 2).unwrap();
        for t in &TEMPLATES {
            let mut s = t.start(start).unwrap();
            assert_eq!(s.project.tasks.len(), t.rows.len(), "{}", t.name);
            assert!(s.schedule.as_ref().unwrap().finish > start && !s.can_undo());
            let outline = crate::model::Outline::of(&s.project);
            for (row, task) in s.project.tasks.iter().enumerate() {
                assert!(outline.is_summary(row) || task.duration > 0 || !task.preds.is_empty(), "{}: {}", t.name, task.name);
                assert!(!outline.is_summary(row) || s.project.assignments_of(task.id).next().is_none(), "{}: {}", t.name, task.name);
            }
            crate::Session::load_json(&s.save_json().unwrap()).unwrap();
            s.run("project.level", &json!({})).unwrap();
            assert!(s.level_report().unwrap().still_over.is_empty(), "{}", t.name);
        }
    }
}
