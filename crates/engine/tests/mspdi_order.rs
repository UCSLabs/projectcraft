//! Microsoft Project reads its XML wrongly when an element isn't where the published schema has it:
//! assignments came in with no work, and links went.

mod common;

use projectcraft_engine::interchange::Format;

/// The children of a task and of an assignment in the published schema's order (mspdi_pj12.xsd), and
/// where Microsoft Project itself writes those the schema hasn't.
const TASK: &str = "UID ID Name Active Manual Type IsNull CreateDate Contact WBS OutlineNumber OutlineLevel Priority Start Finish Duration \
    ManualStart ManualFinish ManualDuration DurationFormat Work Stop Resume ResumeValid EffortDriven Recurring OverAllocated Estimated Milestone \
    Summary Critical IsSubproject IsSubprojectReadOnly SubprojectName ExternalTask ExternalTaskProject FreeSlack TotalSlack FixedCost \
    FixedCostAccrual PercentComplete PercentWorkComplete Cost OvertimeCost OvertimeWork ActualStart ActualFinish ActualDuration ActualCost \
    ActualWork RegularWork RemainingDuration RemainingCost RemainingWork ConstraintType CalendarUID ConstraintDate Deadline LevelAssignments \
    LevelingCanSplit LevelingDelay LevelingDelayFormat Hyperlink HyperlinkAddress HyperlinkSubAddress IgnoreResourceCalendar Notes HideBar Rollup \
    PhysicalPercentComplete EarnedValueMethod PredecessorLink ExtendedAttribute Baseline OutlineCode TimephasedData";
const ASSIGNMENT: &str = "UID TaskUID ResourceUID PercentWorkComplete ActualCost ActualFinish ActualOvertimeCost ActualOvertimeWork ActualStart \
    ActualWork Cost CostRateTable Delay Finish HasFixedRateUnits FixedMaterial Hyperlink HyperlinkAddress HyperlinkSubAddress LevelingDelay \
    LevelingDelayFormat Notes OvertimeCost OvertimeWork RegularWork RemainingCost RemainingOvertimeCost RemainingOvertimeWork RemainingWork Start \
    Stop Resume Units Work WorkContour BookingType BudgetCost BudgetWork ExtendedAttribute Baseline TimephasedData";

/// The names of the children of each `element`, by how deep its lines are.
fn children(xml: &str, element: &str) -> Vec<Vec<String>> {
    let (open, close) = (format!("<{element}>"), format!("</{element}>"));
    let bodies = xml.split(&open).skip(1).filter_map(|b| b.split(&close).next());
    let names = |body: &str| {
        let (mut depth, mut out) = (0, Vec::new());
        for tag in body.split('<').skip(1).filter_map(|t| t.split('>').next()) {
            if tag.starts_with('/') {
                depth -= 1;
            } else if !tag.ends_with('/') {
                if depth == 0 {
                    out.push(tag.to_owned());
                }
                depth += 1;
            }
        }
        out
    };
    bodies.map(names).collect()
}

#[test]
fn elements_are_in_the_published_order() {
    for seed in 0..200u64 {
        let e = common::generated(seed).exported(Format::Mspdi, None).unwrap();
        let xml = String::from_utf8(e.bytes).unwrap();
        for (element, order) in [("Task", TASK), ("Assignment", ASSIGNMENT)] {
            let order: Vec<&str> = order.split_whitespace().collect();
            for names in children(&xml, element) {
                let places: Vec<usize> =
                    names.iter().map(|n| order.iter().position(|o| o == n).unwrap_or_else(|| panic!("seed {seed}: {element} has a {n}"))).collect();
                assert!(places.is_sorted(), "seed {seed}: {element} {names:?}");
            }
        }
        // An assignment with work says what is left of it, or it comes in with none.
        for a in children(&xml, "Assignment").iter().filter(|a| a.iter().any(|n| n == "Work")) {
            assert!(a.iter().any(|n| n == "RemainingWork"), "seed {seed}");
        }
    }
}

/// Without these Microsoft Project makes a cost resource a person, and a material's quantity none.
#[test]
fn costs_and_materials_are_told_as_microsoft_project_tells_them() {
    let xml = String::from_utf8(projectcraft_engine::sample().exported(Format::Mspdi, None).unwrap().bytes).unwrap();
    let of = |element: &str, has: &str| {
        let (open, close) = (format!("<{element}>"), format!("</{element}>"));
        xml.split(&open).skip(1).filter_map(|b| b.split(&close).next()).find(|b| b.contains(has)).unwrap().to_owned()
    };
    let travel = of("Resource", "<Name>Travel</Name>");
    assert!(travel.contains("<Type>0</Type>") && travel.contains("<IsCostResource>1</IsCostResource>"));
    let trip = of("Assignment", "<ResourceUID>5</ResourceUID>");
    for part in ["<Cost>15000<", "<RemainingCost>15000<", "<RemainingWork>PT0H0M0S<", "<Work>PT0H0M0S<"] {
        assert!(trip.contains(part), "{part} in {trip}");
    }
    let boxes = of("Assignment", "<ResourceUID>4</ResourceUID>");
    for part in ["<FixedMaterial>1<", "<RemainingWork>PT32H0M0S<", "<Units>32<", "<Work>PT32H0M0S<", "<Start>2026-11-18T08:00:00<"] {
        assert!(boxes.contains(part), "{part} in {boxes}");
    }
}
