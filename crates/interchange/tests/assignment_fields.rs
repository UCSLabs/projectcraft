//! The custom fields of assignments, in and out of Microsoft Project XML and an `.mpp`.

use projectcraft_interchange::model::{CustomField, FieldValue, Project, ResourceId, ResourceType, TaskId, schedule};
use projectcraft_interchange::{Format, Outcome, export, import};

fn plan() -> Project {
    let mut p = Project::new("Shed", "2027-01-04".parse().unwrap());
    let task = p.add_task("Paint the wall", 960).unwrap();
    let who = p.add_resource(Some("Alex"), ResourceType::Work, None).unwrap();
    p.assign(task, who, None).unwrap();
    p
}

fn field(name: &str) -> CustomField {
    CustomField::from_name(name).unwrap()
}

#[test]
fn an_assignments_fields_survive_xml_and_an_mpp_says_it_drops_them() {
    let mut p = plan();
    let (task, who) = (TaskId(1), ResourceId(1));
    for (name, value) in [
        ("Text1", "Assigned A & B"),
        ("Number1", "7"),
        ("Flag2", "Yes"),
        ("Cost3", "12.50"),
        ("Duration4", "3h"),
        ("Date5", "2027-02-01"),
        ("Start6", "2027-02-02"),
        ("Finish7", "2027-02-03"),
    ] {
        let value = p.parse_field(field(name), value).unwrap();
        p.set_assignment_field(task, who, field(name), value).unwrap();
    }
    p.set_task_field(task, field("Text1"), Some(FieldValue::Text("Task A".into()))).unwrap();
    p.set_roll_down(field("Text2"), true).unwrap();
    assert!(p.set_assignment_field(task, who, field("Outline Code1"), Some(FieldValue::Text("A".into()))).is_err());
    let s = schedule(&p).unwrap();
    let out = export(Format::Mspdi, &p, Some(&s)).unwrap();
    assert!(!out.report.lines.iter().any(|l| l.feature.to_lowercase().contains("custom")), "{}", out.report.text());
    let xml = out.text();
    assert!(xml.contains("<SecondaryPID>255869028</SecondaryPID>") && xml.contains("<f404064>Assigned A &amp; B</f404064>"), "{xml}");
    let back = import(Format::Mspdi, xml.as_bytes()).unwrap().project;
    assert_eq!((&back.assignments[0].custom, &back.task_fields), (&p.assignments[0].custom, &p.task_fields));
    assert_eq!(back.tasks[0].details.custom, p.tasks[0].details.custom);

    let out = export(Format::Mpp, &p, Some(&s)).unwrap();
    assert!(out.report.lines.iter().any(|l| l.outcome == Outcome::Dropped && l.feature == "Assignment custom fields"), "{}", out.report.text());
}

/// Microsoft Project writes a text twice over; the task's own number is read too, and an enterprise field is said to be dropped.
#[test]
fn an_assignments_fields_are_read_as_project_writes_them() {
    let xml = export(Format::Mspdi, &plan(), None).unwrap().text();
    let told = |inside: &str| import(Format::Mspdi, xml.replace("</Assignment>", &format!("{inside}</Assignment>")).as_bytes()).unwrap();
    let one = |tag: &str, id: &str, value: &str| format!("<{tag}><FieldID>{id}</FieldID><Value>{value}</Value></{tag}>");
    let twice = one("EnterpriseExtendedAttribute", "255869028", "Mine").repeat(2) + &one("ExtendedAttribute", "188743767", "7");
    let i = told(&twice);
    let held: Vec<_> = i.project.assignments[0].custom.iter().map(|(f, v)| (f.name(), i.project.field_text(v))).collect();
    assert_eq!(held, [("Text1", "Mine".to_owned()), ("Number1", "7".to_owned())]);
    let dropped = |i: &projectcraft_interchange::Import| i.report.lines.iter().any(|l| l.feature == "Assignment custom fields");
    assert!(!dropped(&i));
    let i = told(&one("EnterpriseExtendedAttribute", "190873600", "Theirs"));
    assert!(i.project.assignments[0].custom.is_empty() && dropped(&i));
}
