//! The field map: what happens to each element of Microsoft Project XML that says something about a
//! project, a task, a resource or an assignment
//! (<https://learn.microsoft.com/office-project/xml-data-interchange/project-element>). Each is put
//! in a small plan with a value of its own, and is kept, in the report, or silent for the reason
//! written beside it. One that is kept is still there, or in the report, after an export.
//!
//! Collections (calendars, rates, baselines, links, custom fields) have tests of their own.

use projectcraft_interchange::{Format, ReportLine, export, import};
use projectcraft_model as model;

struct Map {
    /// Where the elements go.
    at: &'static str,
    kept: &'static [&'static str],
    reported: &'static [&'static str],
    /// Why nothing is said, and the elements.
    silent: &'static [(&'static str, &'static [&'static str])],
}

const MAPS: [Map; 4] = [
    Map {
        at: "project",
        kept: &[
            "Category=Garden",
            "Company=Acme",
            "Manager=Ann",
            "Author=Bob",
            "Subject=Sheds",
            "StartDate=2026-02-02T08:00:00",
            "Title=Shed plan",
            "FYStartDate=4",
            "CriticalSlackLimit=3",
            "CurrencyDigits=0",
            "CurrencySymbol=$",
            "CurrencyCode=EUR",
            "CalendarUID=2",
            "MinutesPerDay=450",
            "MinutesPerWeek=2250",
            "DaysPerMonth=22",
            "DefaultTaskType=1",
            "HonorConstraints=0",
            "MultipleCriticalPaths=1",
            "NewTasksEffortDriven=1",
            "NewTasksEstimated=1",
            "FiscalYearStart=1",
            "WeekStartDay=3",
            "BaselineForEarnedValue=2",
            "StatusDate=2026-01-08T17:00:00",
            "Autolink=1",
            "NewTaskStartDate=1",
            "DefaultTaskEVMethod=1",
            "NewTasksAreManual=1",
        ],
        reported: &[
            "AdminProject=1",
            "CurrencySymbolPosition=1",
            "DefaultFixedCostAccrual=1",
            "DefaultOvertimeRate=15",
            "DefaultStandardRate=12",
            "EditableActualCosts=1",
            "MoveCompletedEndsBack=1",
            "MoveCompletedEndsForward=1",
            "MoveRemainingStartsBack=1",
            "MoveRemainingStartsForward=1",
            "SplitsInProgressTasks=0",
            "SpreadActualCost=1",
            "SpreadPercentComplete=1",
            "TaskUpdatesResource=0",
        ],
        silent: &[
            (
                "About the file, not the plan",
                &["CreationDate=2025-01-01T08:00:00", "CurrentDate=2026-01-08T17:00:00", "LastSaved=2025-01-01T08:00:00", "Revision=7"],
            ),
            ("The project calendar's working day", &["DefaultFinishTime=18:00:00", "DefaultStartTime=09:00:00"]),
            ("How an amount of time is shown", &["DurationFormat=5", "WorkFormat=7"]),
            ("Said with something else: ScheduleFromStart", &["FinishDate=2026-03-02T17:00:00"]),
            ("Replaced by DefaultTaskEVMethod", &["EarnedValueMethod=1"]),
            (
                "Project Server, boards and sprints",
                &["AutoAddNewResourcesAndTasks=0", "MicrosoftProjectServerURL=1", "AgileMode=1", "SprintLength=2"],
            ),
            (
                "Nothing to apply it to: no inserted projects, and links and dates are worked out one way",
                &[
                    "InsertedProjectsLikeSummary=1",
                    "KeepTaskOnNearestWorkingTimeWhenMadeAutoScheduled=1",
                    "UpdateManuallyScheduledTasksWhenEditingLinks=0",
                ],
            ),
            (
                "Worked out by ProjectCraft, or how the file was made",
                &[
                    "ActualsInSync=1",
                    "BuildNumber=1",
                    "ExtendedCreationDate=1",
                    "GUID=1",
                    "ProjectExternallyEdited=1",
                    "RemoveFileProperties=1",
                    "SaveVersion=1",
                    "UID=1",
                ],
            ),
        ],
    },
    Map {
        at: "task",
        kept: &[
            "FixedCostAccrual=1",
            "HideBar=1",
            "Contact=Cy",
            "Type=1",
            "IsNull=1",
            "WBS=X.9",
            "OutlineLevel=2",
            "Priority=700",
            "DurationFormat=5",
            "EffortDriven=1",
            "Milestone=1",
            "FixedCost=100",
            "PercentComplete=50",
            "ActualStart=2026-01-06T08:00:00",
            "ActualFinish=2026-01-06T17:00:00",
            "ActualDuration=PT8H0M0S",
            "CalendarUID=2",
            "Deadline=2026-02-02T17:00:00",
            "LevelingDelay=4800",
            "Hyperlink=Site",
            "HyperlinkAddress=https://example.com",
            "HyperlinkSubAddress=top",
            "Notes=Dig deep",
            "PhysicalPercentComplete=30",
            "EarnedValueMethod=1",
            "Active=0",
            "Manual=1",
        ],
        reported: &[
            "ActualOvertimeCost=1",
            "ActualWork=1",
            "ActualCost=50",
            "ExternalTask=1",
            "IsSubproject=1",
            "LevelAssignments=0",
            "LevelingCanSplit=0",
            "Recurring=1",
        ],
        silent: &[
            (
                "Said with something else: DurationFormat, CalendarUID, IsSubproject, ExternalTask",
                &["Estimated=1", "IgnoreResourceCalendar=1", "SubprojectName=x.mpp", "ExternalTaskProject=x.mpp"],
            ),
            ("Worked out", &["PercentWorkComplete=50", "PreLeveledStart=2026-01-05T08:00:00"]),
            ("About the file, not the plan", &["CreateDate=2025-01-01T08:00:00", "NoteContainsObjects=1"]),
            ("Where a view draws it", &["DisplayAsSummary=1", "DisplayOnTimeline=1", "Rollup=1"]),
            (
                "Project Server, boards and sprints",
                &["BoardColumnUID=3", "CommitmentStart=2026-01-05T08:00:00", "CommitmentType=1", "IsPublished=0", "SprintUID=2", "StatusManager=Ann"],
            ),
            (
                "Worked out by ProjectCraft, or how the file was made",
                &[
                    "ACWP=1",
                    "ActualOvertimeWork=1",
                    "ActualOvertimeWorkProtected=1",
                    "ActualWorkProtected=1",
                    "BCWP=1",
                    "BCWS=1",
                    "CV=1",
                    "Critical=1",
                    "EarlyFinish=1",
                    "EarlyStart=1",
                    "FinishVariance=1",
                    "FreeSlack=1",
                    "GUID=1",
                    "LateFinish=1",
                    "LateStart=1",
                    "OutlineNumber=1",
                    "OverAllocated=1",
                    "OvertimeCost=1",
                    "OvertimeWork=1",
                    "PreLeveledFinish=1",
                    "RegularWork=1",
                    "RemainingCost=1",
                    "RemainingOvertimeCost=1",
                    "RemainingOvertimeWork=1",
                    "RemainingWork=1",
                    "ResumeValid=1",
                    "StartVariance=1",
                    "Summary=1",
                    "TotalSlack=1",
                    "WBSLevel=1",
                    "Work=1",
                    "WorkVariance=1",
                ],
            ),
        ],
    },
    Map {
        at: "resource",
        kept: &[
            "CanLevel=0",
            "Type=0",
            "IsNull=1",
            "Initials=ZZ",
            "MaterialLabel=bag",
            "Code=C9",
            "Group=Crew",
            "EmailAddress=ann@example.com",
            "Hyperlink=Site",
            "HyperlinkAddress=https://example.com",
            "HyperlinkSubAddress=top",
            "MaxUnits=2",
            "AccrueAt=1",
            "StandardRate=9",
            "OvertimeRate=11",
            "CostPerUse=500",
            "CalendarUID=2",
            "Notes=Tall",
            "IsGeneric=1",
            "IsInactive=1",
            "BookingType=1",
            "IsCostResource=1",
            "IsBudget=1",
        ],
        reported: &["NTAccount=ACME/ann", "Phonetics=an"],
        silent: &[
            ("The current row of AvailabilityPeriods", &["AvailableFrom=2026-01-07T08:00:00", "AvailableTo=2026-02-07T08:00:00"]),
            ("How a rate is shown", &["OvertimeRateFormat=3", "StandardRateFormat=3"]),
            ("Project Server", &["AssnOwner=Bob", "IsEnterprise=1", "WorkGroup=1"]),
            ("Pictures in a note, which the file only says there are", &["NoteContainsObjects=1"]),
            (
                "Worked out by ProjectCraft, or how the file was made",
                &[
                    "ACWP=1",
                    "ActualCost=1",
                    "ActualOvertimeCost=1",
                    "ActualWork=1",
                    "BCWP=1",
                    "BCWS=1",
                    "CV=1",
                    "Cost=1",
                    "CostVariance=1",
                    "GUID=1",
                    "OverAllocated=1",
                    "OvertimeCost=1",
                    "OvertimeWork=1",
                    "PeakUnits=1",
                    "PercentWorkComplete=1",
                    "RegularWork=1",
                    "RemainingCost=1",
                    "RemainingWork=1",
                    "SV=1",
                    "Work=1",
                    "WorkVariance=1",
                ],
            ),
        ],
    },
    Map {
        at: "assignment",
        kept: &[
            "CostRateTable=1",
            "Delay=4800",
            "LevelingDelay=4800",
            "Notes=Boots",
            "OvertimeWork=PT2H0M0S",
            "Units=0.5",
            "Work=PT4H0M0S",
            "WorkContour=1",
        ],
        reported: &[
            "ActualCost=40",
            "ActualOvertimeWork=PT1H0M0S",
            "ActualWork=PT4H0M0S",
            "BudgetCost=100",
            "BudgetWork=PT9H0M0S",
            "HyperlinkAddress=https://example.com",
            "Hyperlink=Site",
        ],
        silent: &[
            (
                "Worked out from the task",
                &["ActualFinish=2026-01-06T17:00:00", "ActualStart=2026-01-06T08:00:00", "PercentWorkComplete=50", "BookingType=1"],
            ),
            ("Said with something else: a material", &["FixedMaterial=0"]),
            ("Project Server", &["AssnOwner=Bob", "Confirmed=1", "ResponsePending=1", "UpdateNeeded=1"]),
            ("Links to other programs, and pictures in a note, which the file only says there are", &["LinkedFields=1", "NoteContainsObjects=1"]),
            (
                "Worked out by ProjectCraft, or how the file was made",
                &[
                    "ACWP=1",
                    "BCWP=1",
                    "BCWS=1",
                    "CV=1",
                    "CostVariance=1",
                    "FinishVariance=1",
                    "GUID=1",
                    "OverAllocated=1",
                    "OvertimeCost=1",
                    "RegularWork=1",
                    "RemainingCost=1",
                    "RemainingOvertimeCost=1",
                    "RemainingOvertimeWork=1",
                    "SV=1",
                    "StartVariance=1",
                    "VAC=1",
                    "WorkVariance=1",
                ],
            ),
        ],
    },
];

/// A phase and Dig under it, with Ann on it; `extra` is in the `at` one instead of the usual value.
fn plan(at: &str, name: &str, extra: &str) -> String {
    let fields = |place: &str, usual: &[(&str, &str)]| {
        let own = place == at;
        let mut out: String = usual.iter().filter(|(n, _)| !(own && *n == name)).map(|(n, v)| format!("<{n}>{v}</{n}>")).collect();
        if own {
            out += extra;
        }
        out
    };
    let calendar = |id: u8| {
        let week = format!("<WeekDays><WeekDay><DayType>{}</DayType><DayWorking>0</DayWorking></WeekDay></WeekDays>", id + 1);
        format!("<Calendar><UID>{id}</UID><Name>Week {id}</Name><IsBaseCalendar>1</IsBaseCalendar>{week}</Calendar>")
    };
    let project = fields("project", &[("Name", "Shed"), ("StartDate", "2026-01-05T08:00:00"), ("CalendarUID", "1")]);
    let phase = "<Task><UID>1</UID><ID>1</ID><Name>Plan</Name><OutlineLevel>1</OutlineLevel><Duration>PT8H0M0S</Duration></Task>";
    let task = fields("task", &[("UID", "2"), ("ID", "2"), ("Name", "Dig"), ("OutlineLevel", "1"), ("Duration", "PT8H0M0S")]);
    let resource = fields("resource", &[("UID", "1"), ("ID", "1"), ("Name", "Ann"), ("Type", "1")]);
    let assignment = fields("assignment", &[("UID", "1"), ("TaskUID", "2"), ("ResourceUID", "1"), ("Units", "1"), ("Work", "PT8H0M0S")]);
    format!(
        "<Project xmlns=\"http://schemas.microsoft.com/project\">{project}<Calendars>{}{}</Calendars><Tasks>{phase}<Task>{task}</Task></Tasks>\
         <Resources><Resource>{resource}</Resource></Resources><Assignments><Assignment>{assignment}</Assignment></Assignments></Project>",
        calendar(1),
        calendar(2)
    )
}

fn read(xml: &[u8]) -> (model::Project, Vec<ReportLine>) {
    let i = import(Format::Mspdi, xml).unwrap();
    (i.project, i.report.lines)
}

#[test]
fn every_field_is_kept_reported_or_silent_for_a_reason() {
    let same = |a: &model::Project, b: &model::Project| serde_json::to_value(a).unwrap() == serde_json::to_value(b).unwrap();
    let (usual, none) = read(plan("", "", "").as_bytes());
    assert!(none.is_empty(), "{none:?}");
    let mut wrong = Vec::new();
    for m in MAPS {
        let silent = m.silent.iter().flat_map(|(_, names)| names.iter().map(|n| ("silent", n)));
        for (want, element) in m.kept.iter().map(|n| ("kept", n)).chain(m.reported.iter().map(|n| ("reported", n))).chain(silent) {
            let (name, value) = element.split_once('=').unwrap();
            let (p, lines) = read(plan(m.at, name, &format!("<{name}>{value}</{name}>")).as_bytes());
            let got = match (same(&p, &usual), lines.is_empty()) {
                (false, _) => "kept",
                (true, false) => "reported",
                (true, true) => "silent",
            };
            if got != want {
                wrong.push(format!("{} {element}: {got}, not {want}", m.at));
            }
            if got == "kept" {
                let e = export(Format::Mspdi, &p, model::schedule(&p).ok().as_ref()).unwrap();
                if e.report.lines.is_empty() && !same(&read(&e.bytes).0, &p) {
                    wrong.push(format!("{} {element}: lost on export without a line", m.at));
                }
            }
        }
    }
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
}
