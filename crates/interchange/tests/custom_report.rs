//! Custom reports: what their charts and tables show, and where it goes on the canvas and its pages.
use projectcraft_interchange::canvas::{self, Drawn};
use projectcraft_interchange::page::Mark;
use projectcraft_interchange::report_data::{Line, Measure, Source, field_names};
use projectcraft_model::*;

fn d(t: &str) -> Date {
    t.parse().unwrap()
}

/// Two phases of invented tasks from Monday 5 January 2026: Dig (2 days, Ann) and Pour (3 days, Bob)
/// in Ground; Roof (1 day, Ann) in Top.
fn plan() -> Project {
    let mut p = Project::new("Shed", d("2026-01-05"));
    let [ground, dig, pour, top, roof] =
        [("Ground", 480), ("Dig", 960), ("Pour", 1440), ("Top", 480), ("Roof", 480)].map(|(n, m)| p.add_task(n, m).unwrap());
    for id in [dig, pour, roof] {
        p.indent(&[id]).unwrap();
    }
    let _ = (ground, top);
    let ann = p.add_resource(Some("Ann"), ResourceType::Work, None).unwrap();
    let bob = p.add_resource(Some("Bob"), ResourceType::Work, None).unwrap();
    p.set_resource(ann, &[ResourceField::StandardRate(1_000)]).unwrap();
    p.set_resource(bob, &[ResourceField::StandardRate(2_000)]).unwrap();
    p.assign(dig, ann, None).unwrap();
    p.assign(pour, bob, None).unwrap();
    p.assign(roof, ann, None).unwrap();
    p
}

fn data(by: ReportBy, fields: &[&str]) -> ReportData {
    ReportData { by, fields: fields.iter().map(|f| (*f).to_owned()).collect(), ..ReportData::default() }
}

fn test(field: &str, compare: Compare, value: &str) -> ReportTest {
    ReportTest { field: field.into(), compare, value: value.into() }
}

fn object(y: i32, height: i32, kind: ObjectKind) -> ReportObject {
    ReportObject { id: 0, x: 0, y, width: 4_000, height, title: "Title".into(), alt: String::new(), clear: 0, effects: Default::default(), kind }
}

fn table(data: ReportData) -> ObjectKind {
    ObjectKind::Table(ReportTable { data, cards: false })
}

fn draw(p: &Project, r: &CustomReport) -> Vec<Drawn> {
    canvas::draw(r, p, &schedule(p).unwrap(), DateFormat::Iso)
}

#[test]
fn every_field_offered_can_be_shown() {
    let p = plan();
    let s = schedule(&p).unwrap();
    let source = Source::new(&p, &s, DateFormat::Iso);
    for by in [ReportBy::Tasks, ReportBy::Resources, ReportBy::Project] {
        let names = field_names(by, false);
        let grid = source.table(&data(by, &names));
        assert_eq!((grid.headings.len(), grid.warnings.len()), (names.len(), 0), "{by:?} {:?}", grid.warnings);
    }
    for by in [ReportBy::Tasks, ReportBy::Resources] {
        let names = field_names(by, true);
        assert_eq!(source.plot(&data(by, &names)).series.len(), names.len(), "{by:?}");
    }
    for name in field_names(ReportBy::Time, true) {
        let plot = source.plot(&data(ReportBy::Time, &[name]));
        assert!(!plot.warnings.iter().any(|w| w.starts_with("there is no field")), "{name}: {:?}", plot.warnings);
    }
}

#[test]
fn a_chart_filters_sorts_and_groups_its_own_rows() {
    let p = plan();
    let s = schedule(&p).unwrap();
    let source = Source::new(&p, &s, DateFormat::Iso);
    let mut by = data(ReportBy::Tasks, &["Work", "Nonsense"]);
    by.sort = vec![ReportKey { field: "Work".into(), descending: true }];
    let plot = source.plot(&by);
    assert_eq!(plot.labels, ["Pour", "Dig", "Roof"]);
    assert_eq!((plot.series.len(), plot.series[0].measure, plot.warnings.len()), (1, Measure::Work, 1));
    assert_eq!(plot.series[0].points, [Some(1440), Some(960), Some(480)]);
    by.filter = vec![
        vec![test("Work", Compare::IsAtLeast, "16h"), test("Task Name", Compare::DoesNotEqual, "pour")],
        vec![test("Task Name", Compare::Equals, "Roof")],
    ];
    assert_eq!(source.plot(&by).labels, ["Dig", "Roof"], "any list, all of its tests");
    by.filter = vec![vec![test("Work", Compare::IsAtLeast, "lots")]];
    let plot = source.plot(&by);
    assert!(plot.labels.is_empty() && plot.warnings.iter().any(|w| w.contains("can't be read")), "{:?}", plot.warnings);
    // By the first level, each phase once, with its subtasks'.
    let level = ReportData { level: Some(1), ..data(ReportBy::Tasks, &["Work"]) };
    let plot = source.plot(&level);
    assert_eq!((plot.labels, &plot.series[0].points), (vec!["Ground".to_owned(), "Top".to_owned()], &vec![Some(2400), Some(480)]));
    // Resources, with a filter of their own, and a group that adds up what can be.
    let people = ReportData { filter: vec![vec![test("Std. Rate", Compare::IsGreaterThan, "10")]], ..data(ReportBy::Resources, &["Work", "Cost"]) };
    let plot = source.plot(&people);
    assert_eq!((plot.labels, &plot.series[1].points), (vec!["Bob".to_owned()], &vec![Some(48_000)]));
    let grouped =
        ReportData { group: vec![ReportKey { field: "Type".into(), descending: false }], ..data(ReportBy::Resources, &["Cost", "Max. Units"]) };
    let plot = source.plot(&grouped);
    assert_eq!((plot.labels, plot.series.len(), &plot.series[0].points), (vec!["Work".to_owned()], 1, &vec![Some(72_000)]));
    assert!(plot.warnings[0].contains("Max. Units"));
    let grid = source.table(&grouped);
    assert!(
        matches!(&grid.lines[0], Line::Group { title, cells, .. } if title == "Type: Work" && cells[1].is_empty() && !cells[0].is_empty()),
        "{grid:?}"
    );
}

#[test]
fn a_chart_over_time_adds_up_to_the_plan() {
    let mut p = plan();
    let dig = p.tasks[1].id;
    p.set_progress(dig, &Progress { percent: Some(50), ..Progress::default() }).unwrap();
    p.status_date = Some(d("2026-01-05"));
    let s = schedule(&p).unwrap();
    let source = Source::new(&p, &s, DateFormat::Iso);
    let days = ReportData {
        period: Some(ReportPeriod::Days),
        ..data(ReportBy::Time, &["Work", "Cumulative Actual Work", "Remaining Tasks", "Baseline Remaining Work"])
    };
    let plot = source.plot(&days);
    assert_eq!(plot.series[0].points, [Some(1440), Some(960), Some(480)], "all start on Monday");
    assert_eq!(plot.series[1].points, [Some(480), None, None], "up to the status date");
    assert_eq!(plot.series[2].points, [Some(2), Some(1), Some(0)]);
    assert_eq!((plot.series.len(), plot.warnings.len()), (3, 1), "no baseline");
    // Only Dig's.
    let one = ReportData { filter: vec![vec![test("Task Name", Compare::Equals, "Dig")]], ..days };
    assert_eq!(source.plot(&one).series[0].points, [Some(480), Some(480), Some(0)]);
    // As recorded.
    let recorded = ReportData { recorded: true, ..data(ReportBy::Time, &["% Complete", "Finish"]) };
    assert!(source.plot(&recorded).warnings[0].contains("Nothing is recorded"));
    p.record_progress().unwrap();
    let plot = Source::new(&p, &s, DateFormat::Iso).plot(&recorded);
    assert_eq!((plot.labels, plot.series.len()), (vec!["2026-01-05".to_owned()], 2));
}

#[test]
fn a_chart_of_what_is_earned_goes_on_to_the_status_date() {
    let mut p = plan();
    p.set_baseline(&schedule(&p).unwrap(), 0, None, None).unwrap();
    p.status_date = Some(d("2026-01-14"));
    let s = schedule(&p).unwrap();
    let days = |field: &str| Source::new(&p, &s, DateFormat::Iso).plot(&data(ReportBy::Time, &[field])).labels.len();
    assert_eq!((days("Cost"), days("Planned Value")), (3, 10), "to Wednesday 7 January, and to the 14th");
    // Dig left out: its baseline isn't Ground's own.
    let but_dig =
        ReportData { filter: vec![vec![test("Task Name", Compare::DoesNotEqual, "Dig")]], ..data(ReportBy::Time, &["Baseline Cumulative Work"]) };
    let plot = Source::new(&p, &s, DateFormat::Iso).plot(&but_dig);
    assert_eq!(plot.series[0].points.last(), Some(&Some(1440 + 480)));
}

#[test]
fn a_table_grows_and_moves_what_is_below_it() {
    let mut p = plan();
    for n in 0..100 {
        p.add_task(format!("Task {n}"), 480).unwrap();
    }
    let mut r = CustomReport::new("Long");
    r.add(object(0, 500, table(data(ReportBy::Tasks, &["Task Name", "Work"])))).unwrap();
    r.add(object(600, 500, ObjectKind::Shape(ReportShape::default()))).unwrap();
    r.add(ReportObject { x: 4_200, width: 500, ..object(0, 9_000, ObjectKind::Shape(ReportShape::default())) }).unwrap();
    let drawn = draw(&p, &r);
    let (_, tall) = canvas::paper(&p);
    assert!(drawn[0].height > 100.0 * 14.0 && (drawn[1].y - drawn[0].height - 10.0).abs() < 0.1, "{} {}", drawn[0].height, drawn[1].y);
    assert_eq!((drawn[2].y, drawn[0].cut, drawn[2].cut), (0.0, false, true), "a shape over the end of a page is said, a table isn't cut");
    // Each page of the table begins with its headings, and no row is over an end.
    let heads = drawn[0].marks.iter().filter(|m| matches!(m, Mark::Text { text, .. } if text == "Task Name")).count();
    assert_eq!(heads, (drawn[0].height / tall).ceil() as usize);
    for m in &drawn[0].marks {
        if let Mark::Text { y, .. } = m {
            assert!((y / tall).floor() == ((y - 8.0) / tall).floor(), "{y}");
        }
    }
}

#[test]
fn what_cannot_be_shown_is_said() {
    let p = plan();
    let mut r = CustomReport::new("Odd");
    r.add(object(0, 1_000, table(data(ReportBy::Tasks, &["Gone"])))).unwrap();
    r.add(object(2_000, 1_000, ObjectKind::Chart(ReportChart::default()))).unwrap();
    let none = ReportData { filter: vec![vec![test("Task Name", Compare::Equals, "Nobody")]], ..data(ReportBy::Tasks, &["Work"]) };
    r.add(object(4_000, 1_000, table(none))).unwrap();
    let text = |d: &Drawn| {
        d.marks.iter().filter_map(|m| if let Mark::Text { text, .. } = m { Some(text.clone()) } else { None }).collect::<Vec<_>>().join("|")
    };
    let drawn = draw(&p, &r);
    assert!(text(&drawn[0]).contains("there is no field \"Gone\"") && drawn[0].warnings.len() == 1, "{}", text(&drawn[0]));
    assert!(text(&drawn[1]).contains("Choose a field to show") && text(&drawn[2]).contains("No task passes its filter"));
}

proptest::proptest! {
    /// Any kind of chart at any size, of a plan with what it asks for and without.
    #[test]
    fn no_size_or_kind_is_too_much(
        kind in 0usize..13, x in 0i32..20_000, y in 0i32..200_000, width in 10i32..20_000, height in 10i32..50_000,
        by in 0u8..3, stack in 1usize..6, labels: bool, size in 4u8..=200, period in 0usize..5,
    ) {
        let mut p = plan();
        p.status_date = Some(d("2026-01-06"));
        let by = [ReportBy::Tasks, ReportBy::Resources, ReportBy::Time][usize::from(by)];
        let fields: Vec<&str> = field_names(by, true).into_iter().step_by(stack).collect();
        let period = Some([ReportPeriod::Days, ReportPeriod::Weeks, ReportPeriod::Months, ReportPeriod::Quarters, ReportPeriod::Years][period]);
        let data = ReportData { period, ..data(by, &fields[..fields.len().min(50)]) };
        let mut r = CustomReport::new("Any");
        let place = |kind| ReportObject { x, y, width, height, ..object(0, 10, kind) };
        r.add(place(ObjectKind::Chart(ReportChart { chart: ChartKind::ALL[kind], data: data.clone(), legend: true, labels, solid: labels }))).unwrap();
        r.add(place(ObjectKind::Text(ReportText { text: "[Project] one two\nthree".into(), size, ..ReportText::default() }))).unwrap();
        r.add(place(ObjectKind::Shape(ReportShape { shape: ShapeKind::Arrow, ..ReportShape::default() }))).unwrap();
        if by != ReportBy::Time {
            r.add(place(table(data))).unwrap();
        }
        for d in draw(&p, &r) {
            for m in d.marks {
                if let Mark::Fill { points, .. } | Mark::Line { points, .. } = m {
                    proptest::prop_assert!(points.iter().all(|(x, y)| x.is_finite() && y.is_finite()));
                }
            }
        }
    }
}

/// Ground's own fixed cost counts in a chart that leaves nothing out, as in one without a filter.
#[test]
fn a_filtered_chart_of_what_is_earned_has_the_summaries_own_costs() {
    let mut p = plan();
    p.set_fixed_cost(p.tasks[0].id, 100_000).unwrap();
    p.set_baseline(&schedule(&p).unwrap(), 0, None, None).unwrap();
    p.status_date = Some(d("2026-01-07"));
    let s = schedule(&p).unwrap();
    let last = |filter: Vec<Vec<ReportTest>>| {
        let plot = Source::new(&p, &s, DateFormat::Iso).plot(&ReportData { filter, ..data(ReportBy::Time, &["Planned Value"]) });
        plot.series[0].points.last().copied().flatten().unwrap()
    };
    let all = last(vec![]);
    let named = |compare, name| vec![vec![test("Task Name", compare, name)]];
    assert_eq!(last(named(Compare::DoesNotEqual, "x")), all);
    assert_eq!((last(named(Compare::Equals, "Ground")), last(named(Compare::DoesNotEqual, "Ground"))), (100_000, all - 100_000));
}

#[test]
fn groups_are_told_apart_without_case_and_rates_are_not_added_up() {
    let mut p = plan();
    let cat = p.add_resource(Some("Cat"), ResourceType::Work, None).unwrap();
    let ids: Vec<_> = p.resources.iter().map(|r| r.id).collect();
    for (id, group) in ids.iter().zip(["Dev", "dev", "Dev"]) {
        p.set_resource(*id, &[ResourceField::Group(group.into())]).unwrap();
    }
    let _ = cat;
    let s = schedule(&p).unwrap();
    let group = vec![ReportKey { field: "Group".into(), descending: false }];
    let of = ReportData { group, ..data(ReportBy::Resources, &["Work", "Std. Rate"]) };
    let source = Source::new(&p, &s, DateFormat::Iso);
    let grid = source.table(&of);
    let groups: Vec<_> = grid.lines.iter().filter_map(|l| if let Line::Group { cells, .. } = l { Some(cells.clone()) } else { None }).collect();
    assert!(groups.len() == 1 && !groups[0][0].is_empty() && groups[0][1].is_empty(), "{groups:?}");
    let plot = source.plot(&of);
    assert_eq!((plot.labels.len(), plot.series.len(), plot.warnings.len()), (1, 1, 1));
}

/// Figures near the end of a page go to the next whole, their title with them; what is past the last page is said.
#[test]
fn nothing_is_cut_by_a_page_or_left_out_unsaid() {
    let mut p = plan();
    let (_, tall) = canvas::paper(&p);
    let mut r = CustomReport::new("R");
    let cards = ObjectKind::Table(ReportTable { data: data(ReportBy::Project, &["Work", "Cost"]), cards: true });
    r.add(object((tall * 10.0) as i32 - 200, 100, cards)).unwrap();
    r.add(object((tall * 10.0) as i32 - 200, 100, table(data(ReportBy::Tasks, &["Task Name"])))).unwrap();
    for x in draw(&p, &r) {
        for m in &x.marks {
            let (top, foot) = match m {
                Mark::Fill { points, .. } => (points[0].1, points[2].1),
                Mark::Text { y, size, .. } => (y - size, *y),
                _ => continue,
            };
            assert!(top >= tall - 0.1 && foot <= 2.0 * tall, "{m:?}");
        }
    }
    for n in 0..8_000 {
        p.add_task(format!("T{n}"), 480).unwrap();
    }
    let mut long = CustomReport::new("Long");
    for _ in 0..6 {
        long.add(object(0, 300, table(data(ReportBy::Tasks, &["Task Name"])))).unwrap();
        long.objects.last_mut().unwrap().y = long.objects.len() as i32 * 1_000;
    }
    p.add_report(long).unwrap();
    let s = schedule(&p).unwrap();
    let e = projectcraft_interchange::export_pdf(&p, Some(&s), projectcraft_interchange::Printout::Own(0), &[], &[], DateFormat::Iso, None);
    assert!(e.report.lines.iter().any(|l| l.feature == "Pages" && l.why.contains("aren't printed")), "{:?}", e.report.lines);
}

/// What a report can't show is said: columns there is no room for, amounts past what is drawn, and
/// cards are for the whole plan's one row only.
#[test]
fn what_is_left_out_is_said() {
    let p = plan();
    let mut r = CustomReport::new("Much");
    r.add(ReportObject { width: 300, ..object(0, 1_000, table(data(ReportBy::Tasks, &["Task Name", "Start", "Finish", "Cost"]))) }).unwrap();
    let ObjectKind::Table(cards) = table(data(ReportBy::Tasks, &["Task Name"])) else { panic!("a table") };
    r.add(object(3_000, 1_000, ObjectKind::Table(ReportTable { cards: true, ..cards }))).unwrap();
    // A hair of a line at the top of a page.
    r.add(ReportObject {
        height: 0,
        ..object(0, 10, ObjectKind::Shape(ReportShape { shape: ShapeKind::Line, weight: 1, ..ReportShape::default() }))
    })
    .unwrap();
    let drawn = draw(&p, &r);
    assert!(drawn[0].warnings[0].starts_with("No room for") && drawn[0].warnings[0].contains("Cost"), "{:?}", drawn[0].warnings);
    for name in ["Dig", "Pour", "Roof"] {
        assert!(drawn[1].marks.iter().any(|m| matches!(m, Mark::Text { text, .. } if text.contains(name))), "{name}");
    }
    let s = schedule(&p).unwrap();
    let mut with = p.clone();
    with.add_report(r).unwrap();
    let pages =
        projectcraft_interchange::report::pages(&with, Some(&s), projectcraft_interchange::Printout::Own(0), &[], &[], DateFormat::Iso, None).pages;
    assert!(pages[0].marks.iter().any(|m| matches!(m, Mark::Line { width, .. } if *width < 0.11)));
    let mut p = plan();
    for n in 0..1_000 {
        let id = p.add_task(format!("T{n}"), 480).unwrap();
        p.set_fixed_cost(id, 100).unwrap();
    }
    let mut r = CustomReport::new("Charts");
    for _ in 0..8 {
        let chart = ReportChart { data: data(ReportBy::Tasks, &["Cost"; 50]), ..ReportChart::default() };
        r.add(object(0, 2_000, ObjectKind::Chart(chart))).unwrap();
    }
    let drawn = draw(&p, &r);
    assert!(drawn.iter().map(|d| d.marks.len()).sum::<usize>() < 210_000);
    assert!(drawn[0].warnings.iter().all(|w| !w.contains("more amounts")) && drawn[7].warnings.iter().any(|w| w.contains("more amounts")));
}

/// More pages than were asked for lose nothing.
#[test]
fn too_few_pages_asked_for_is_no_loss() {
    let mut p = plan();
    for n in 0..1_000 {
        let id = p.add_task(format!("T{n}"), 480).unwrap();
        p.set_fixed_cost(id, 100).unwrap();
    }
    p.page.fit = Some(1);
    let s = schedule(&p).unwrap();
    let e = projectcraft_interchange::export_pdf(&p, Some(&s), projectcraft_interchange::Printout::TaskCosts, &[], &[], DateFormat::Iso, None);
    assert!(e.report.lines.iter().any(|l| l.feature == "Scale" && l.why.contains("on 1 pages")), "{:?}", e.report.lines);
    assert!(!e.report.has_loss() && e.report.lines.iter().all(|l| l.feature != "Pages"));
}

/// Names are read in any case, and what is earned goes on to a status date after the finish.
#[test]
fn an_earned_field_in_any_case_covers_the_same_days() {
    let mut p = plan();
    p.set_baseline(&schedule(&p).unwrap(), 0, None, None).unwrap();
    p.status_date = Some(d("2026-01-14"));
    let s = schedule(&p).unwrap();
    let days = |name: &str| Source::new(&p, &s, DateFormat::Iso).plot(&data(ReportBy::Time, &[name])).labels.len();
    assert_eq!(days("planned value"), days("Planned Value"));
}

proptest::proptest! {
    #![proptest_config(proptest::prelude::ProptestConfig::with_cases(48))] // each makes pictures
    /// Any shape, however bent and turned, with any effects: every mark is somewhere, and the PDF is written.
    #[test]
    fn no_shape_or_effect_is_too_much(
        kind in 0usize..19, width in 10i32..20_000, height in 10i32..20_000, weight in 0u16..=1_000, clear in 0u8..=100,
        points in proptest::collection::vec((-20_000i32..=20_000, -20_000i32..=20_000), 2..40), curved: bool, closed: bool,
        far in proptest::array::uniform4(0u8..=50), reflection in 0u8..=100, moved in proptest::array::uniform2(-50i8..=50),
        turn in (-80i16..=80, -80i16..=80, -180i16..=180), copies in 1usize..4,
    ) {
        let p = plan();
        let shape = ShapeKind::ALL[kind];
        let (low, high) = (*SHAPE_REACH.start(), *SHAPE_REACH.end());
        let points = points.into_iter().map(|(x, y)| (x.clamp(low, high), y.clamp(low, high))).collect();
        let effects = ReportEffects {
            shadow: Some(ReportShadow { blur: far[0], right: moved[0], down: moved[1], ..ReportShadow::default() }),
            glow: Some(ReportGlow { size: far[1], ..ReportGlow::default() }),
            soft: far[2],
            reflection,
            bevel: far[3],
            turn: [turn.0, turn.1, turn.2],
        };
        let mut r = CustomReport::new("Any");
        for _ in 0..copies {
            let kind = ObjectKind::Shape(ReportShape { shape, weight, points: Vec::clone(&points), curved, closed, fill_to: Some(ReportColour::Theme(1)), ..ReportShape::default() });
            r.add(ReportObject { width, height, clear, effects: effects.clone(), ..object(0, 10, kind) }).unwrap();
        }
        let text = ReportText { text: "One\nTwo".into(), size: 30, colour_to: Some(ReportColour::Theme(2)), outline: Some(ReportColour::Theme(3)), ..ReportText::default() };
        r.add(ReportObject { effects: ReportEffects { shadow: effects.shadow.clone(), glow: effects.glow.clone(), ..ReportEffects::default() }, ..object(0, 2_000, ObjectKind::Text(text)) }).unwrap();
        for d in draw(&p, &r) {
            for m in d.marks {
                match m {
                    Mark::Fill { points, .. } | Mark::Line { points, .. } | Mark::Blend { points, .. } => {
                        proptest::prop_assert!(points.iter().all(|(x, y)| x.is_finite() && y.is_finite()));
                    }
                    Mark::Picture { x, y, width, height, .. } => proptest::prop_assert!([x, y, width, height].iter().all(|n| n.is_finite())),
                    _ => {}
                }
            }
        }
    }
}

/// A callout's tail over the end of a page goes on to the next, inside the margins; a clip that is
/// all below a page is empty there, not upside down.
#[test]
fn what_reaches_out_of_its_box_is_paged_and_clipped() {
    let p = plan();
    let tall = (canvas::paper(&p).1 * 10.0) as i32;
    let mut r = CustomReport::new("Out");
    let callout = ReportShape { shape: ShapeKind::Callout, points: vec![(500, 2_500)], ..ReportShape::default() };
    r.add(object(tall - 600, 500, ObjectKind::Shape(callout))).unwrap();
    let text = ReportText { text: "Big".into(), size: 100, colour_to: Some(ReportColour::Theme(2)), ..ReportText::default() };
    r.add(object(tall - 500, 1_500, ObjectKind::Text(text))).unwrap();
    assert!(draw(&p, &r).iter().all(|d| d.cut));
    let s = schedule(&p).unwrap();
    let mut p = p;
    p.add_report(r).unwrap();
    let pages =
        projectcraft_interchange::report::pages(&p, Some(&s), projectcraft_interchange::Printout::Own(0), &[], &[], DateFormat::Iso, None).pages;
    assert_eq!(pages.len(), 2);
    for m in pages.iter().flat_map(|p| &p.marks) {
        if let Mark::Clip(Some((x0, y0, x1, y1))) = m {
            assert!(x0 <= x1 && y0 <= y1, "{m:?}");
        }
    }
}

/// A shadow that falls on the next page is there; a radar too small to draw says so in its box, and
/// labels stay in theirs; a shape up and down a very tall box many times is drawn without what it hasn't room for.
#[test]
fn effects_and_charts_keep_to_the_room_they_have() {
    let p = plan();
    let tall = (canvas::paper(&p).1 * 10.0) as i32;
    let mut r = CustomReport::new("Room");
    let text = ReportText { text: "Late".into(), size: 30, ..ReportText::default() };
    let shadow = Some(ReportShadow { blur: 0, right: 0, down: 50, ..ReportShadow::default() });
    r.add(ReportObject { effects: ReportEffects { shadow, ..ReportEffects::default() }, ..object(tall - 400, 400, ObjectKind::Text(text)) }).unwrap();
    let s = schedule(&p).unwrap();
    let mut with = p.clone();
    with.add_report(r).unwrap();
    let pages =
        projectcraft_interchange::report::pages(&with, Some(&s), projectcraft_interchange::Printout::Own(0), &[], &[], DateFormat::Iso, None).pages;
    assert!(pages.len() == 2 && pages[1].marks.iter().any(|m| matches!(m, Mark::Text { text, .. } if text == "Late")));
    for (chart, height) in [(ChartKind::Radar, 400), (ChartKind::Surface, 1_500)] {
        let mut r = CustomReport::new("Small");
        let fields = data(ReportBy::Tasks, &["Work", "Actual Work", "Remaining Work"]);
        r.add(object(1_000, height, ObjectKind::Chart(ReportChart { chart, data: fields, legend: true, ..ReportChart::default() }))).unwrap();
        let d = &draw(&p, &r)[0];
        assert_eq!(d.reach(), (d.x, d.y, d.x + d.width, d.y + d.height), "{chart:?}");
    }
    let mut r = CustomReport::new("Up and down");
    let points = (0..500).map(|n| if n % 2 == 0 { (0, 0) } else { (1_000, 1_000) }).collect();
    let shape =
        ReportShape { shape: ShapeKind::Freeform, points, closed: true, fill: Some(ReportColour::Theme(1)), outline: None, ..ReportShape::default() };
    let effects = ReportEffects { soft: 1, ..ReportEffects::default() };
    r.add(ReportObject { width: 10, effects, ..object(0, 1_600_000, ObjectKind::Shape(shape)) }).unwrap();
    let d = &draw(&p, &r)[0];
    assert!(d.warnings.iter().any(|w| w.contains("without its effects")), "{:?} {:?}", d.warnings, d.marks.len());
}

/// A task with no baseline is a gap in a radar and a hole in a surface, not a nought.
#[test]
fn a_missing_figure_is_not_a_nought() {
    let mut p = plan();
    p.set_baseline(&schedule(&p).unwrap(), 0, None, None).unwrap();
    let fills = |p: &Project, chart| {
        let mut r = CustomReport::new("Gaps");
        let fields = data(ReportBy::Tasks, &["Work", "Baseline Work"]);
        r.add(object(0, 3_000, ObjectKind::Chart(ReportChart { chart, data: fields, legend: false, ..ReportChart::default() }))).unwrap();
        let marks = draw(p, &r).remove(0).marks;
        let round = |m: &&Mark| matches!(m, Mark::Line { points, width, .. } if *width == 1.4 && points.first() == points.iter().nth_back(1));
        (marks.iter().filter(|m| matches!(m, Mark::Fill { .. })).count(), marks.iter().filter(round).count())
    };
    let whole = [ChartKind::Radar, ChartKind::Surface].map(|c| fills(&p, c));
    p.add_task("Paint", 480).unwrap();
    let gap = [ChartKind::Radar, ChartKind::Surface].map(|c| fills(&p, c));
    assert_eq!((whole[0].1, gap[0].1), (2, 1), "the baseline's line isn't joined up");
    assert_eq!(gap[1].0, whole[1].0, "no cell to the new task");
}

/// Decorated text and pictures read for effects are held to what a report may take.
#[test]
fn effects_and_decoration_run_out() {
    let p = plan();
    let mut r = CustomReport::new("Much");
    let text = ReportText {
        text: "a\n".repeat(5_000),
        size: 4,
        colour_to: Some(ReportColour::Theme(2)),
        outline: Some(ReportColour::Theme(1)),
        ..ReportText::default()
    };
    r.add(object(0, 1_500_000, ObjectKind::Text(text))).unwrap();
    let drawn = draw(&p, &r);
    assert!(drawn[0].marks.len() <= 5_000 && drawn[0].warnings.len() == 1, "{}", drawn[0].marks.len());
    let mut r = CustomReport::new("Bevel");
    let bevel = |shape| ReportObject {
        effects: ReportEffects { bevel: 5, ..ReportEffects::default() },
        ..object(0, 500, ObjectKind::Shape(ReportShape { shape, fill: None, ..ReportShape::default() }))
    };
    r.add(bevel(ShapeKind::Rectangle)).unwrap();
    r.add(bevel(ShapeKind::Arrow)).unwrap();
    let drawn = draw(&p, &r);
    assert!(drawn[0].marks.len() > 8 && drawn[0].warnings.is_empty() && drawn[1].warnings.len() == 1);
    let mut r = CustomReport::new("Stock");
    let fields = data(ReportBy::Tasks, &["Work", "Actual Work", "Remaining Work", "Baseline Work", "Cost"]);
    r.add(object(0, 2_000, ObjectKind::Chart(ReportChart { chart: ChartKind::Stock, data: fields, ..ReportChart::default() }))).unwrap();
    assert!(draw(&p, &r)[0].warnings.iter().any(|w| w.starts_with("Cost left out")));
}
