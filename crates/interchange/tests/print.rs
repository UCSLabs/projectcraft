//! Printed pages: every row once, everything within the page, whatever a plan holds.

use projectcraft_interchange::page::Mark;
use projectcraft_interchange::{Format, ImportError, Printout, Table, export, import, model};

fn pages(
    p: &model::Project,
    s: Option<&model::Schedule>,
    what: Printout,
    columns: &[projectcraft_interchange::SheetColumn],
) -> projectcraft_interchange::print::Printed {
    projectcraft_interchange::report::pages(p, s, what, columns, &[], model::DateFormat::Iso, None)
}

fn texts(page: &projectcraft_interchange::page::Page) -> Vec<&str> {
    page.marks.iter().filter_map(|m| if let Mark::Text { text, .. } = m { Some(text.as_str()) } else { None }).collect()
}

fn plan(n: usize) -> model::Project {
    let mut p = model::Project::new("Fit-out", "2026-01-05".parse().unwrap());
    for i in 0..n {
        let id = p.add_task(format!("Task number {i}"), if i % 7 == 6 { 0 } else { 960 }).unwrap();
        if i > 0 {
            let pred = p.tasks[i - 1].id;
            p.set_preds(id, vec![serde_json::from_value(serde_json::json!({"pred": pred})).unwrap()]).unwrap();
        }
    }
    p
}

#[test]
fn every_row_prints_once_with_headings_on_every_page() {
    let p = plan(100);
    let s = model::schedule(&p).unwrap();
    let pages = pages(&p, Some(&s), Printout::Tasks, &Table::Entry.columns(&p)).pages;
    assert!(pages.len() > 2);
    for i in 0..100 {
        let name = format!("Task number {i}");
        assert_eq!(pages.iter().flat_map(texts).filter(|t| **t == name).count(), 1, "{name}");
    }
    for (i, page) in pages.iter().enumerate() {
        let t = texts(page);
        assert!(t.contains(&"Task Name") && t.contains(&"Fit-out"));
        assert!(t.contains(&format!("Page {} of {}", i + 1, pages.len()).as_str()));
    }
}

#[test]
fn nothing_is_drawn_off_the_page_however_far_the_dates_run() {
    let mut p = plan(12);
    p.add_resource(Some(&"A very long name ".repeat(40)), model::ResourceType::Work, None).unwrap();
    p.status_date = Some("2026-01-14".parse().unwrap());
    p.gantt = model::GanttFormat { slack: true, late: true, baseline: true, ..Default::default() };
    p.tasks[3].deadline = Some("9999-12-31".parse().unwrap());
    p.tasks[4].deadline = Some("2026-01-20".parse().unwrap());
    p.tasks[11].constraint = model::Constraint::from_code("SNET", Some("2140-03-01".parse().unwrap())).unwrap();
    p.set_baseline(&model::schedule(&p).unwrap(), 0, None, None).unwrap();
    for (from, to) in [(None, None), (Some("2026-01-10"), Some("2026-01-20")), (Some("0001-01-01"), Some("9999-12-31")), (Some("3000-01-01"), None)] {
        for paper in model::Paper::ALL {
            for (margin, landscape, scale) in [(0, true, 60), (50, false, 130), (50, true, 200), (50, false, 200)] {
                let day = |d: Option<&str>| d.map(|d| d.parse().unwrap());
                p.page = model::PageSetup { paper, margin, landscape, from: day(from), to: day(to), scale, ..Default::default() };
                let s = model::schedule(&p).unwrap();
                for what in Printout::ALL {
                    for page in pages(&p, Some(&s), what, &Table::Cost.columns(&p)).pages {
                        for m in &page.marks {
                            let points = match m {
                                Mark::Fill { points, .. } | Mark::Line { points, .. } | Mark::Blend { points, .. } => points.clone(),
                                Mark::Solid(_) => vec![],
                                Mark::Text { x, y, size, bold, text, .. } => {
                                    vec![(*x, *y), (x + projectcraft_interchange::page::text_width(text, *size, *bold), y - size)]
                                }
                                Mark::Picture { x, y, width, height, .. } => vec![(*x, *y), (x + width, y + height)],
                                Mark::Clip(area) => area.map(|(x0, y0, x1, y1)| vec![(x0, y0), (x1, y1)]).unwrap_or_default(),
                            };
                            // A link steps out up to 9 points round a bar at the edge.
                            let ok = |v: f32, max: f32| v.is_finite() && (-12.0..=max + 12.0).contains(&v);
                            assert!(points.iter().all(|(x, y)| ok(*x, page.width) && ok(*y, page.height)), "{what:?} {m:?}");
                        }
                    }
                }
            }
        }
    }
}

#[test]
fn a_plan_is_scaled_or_fitted_and_carries_its_own_headers() {
    let mut p = plan(200);
    let s = model::schedule(&p).unwrap();
    let print = |p: &model::Project| pages(p, Some(&s), Printout::Tasks, &Table::Entry.columns(p));
    let whole = print(&p).pages.len();
    assert!(whole > 4);
    for fit in [1, 3, 300] {
        p.page.fit = Some(fit);
        let got = print(&p);
        let paper = (got.pages[0].width - 841.89).abs() < 0.1;
        // 200 rows are too many for one page however small.
        let (fits, said) = (got.pages.len() <= usize::from(fit), got.left_off.iter().any(|t| t == "everything on 1 pages"));
        assert!(paper && fits != said && (fit == 1) == said, "{fit}: {}", got.pages.len());
        let rows = got.pages.iter().flat_map(texts).filter(|t| t.starts_with("Task number")).count();
        assert_eq!(rows, 200);
    }
    (p.page.fit, p.page.scale) = (None, 200);
    assert!(print(&p).pages.len() > whole);
    p.page.scale = 100;
    p.status_date = Some("2026-01-14".parse().unwrap());
    p.page_text.header = ["Issue 2 [draft]", "[Page]/[Pages]", "[Start] to [Finish"].map(str::to_owned);
    let first = print(&p).pages.remove(0);
    let t = texts(&first);
    for want in ["Issue 2 [draft]".to_owned(), format!("1/{whole}"), "2026-01-05 to [Finish".to_owned(), "Status date 2026-01-14".to_owned()] {
        assert!(t.contains(&want.as_str()), "{want}: {t:?}");
    }
    // The same page with its dates another way.
    let format = model::DateFormat::DayMonth;
    let page = projectcraft_interchange::report::pages(&p, Some(&s), Printout::Tasks, &Table::Entry.columns(&p), &[], format, None).pages.remove(0);
    let t = texts(&page);
    assert!(t.contains(&"Status date 14 Jan 2026") && t.contains(&"5 Jan 2026 to [Finish"), "{t:?}");
    assert!(!t.iter().any(|t| t.contains("2026-0")), "{t:?}");
}

/// Two tasks a day each for Ann, on the same day: 16 hours, twice what she can do.
#[test]
fn the_usage_views_print_work_in_columns_that_fit() {
    let mut p = model::Project::new("Fit-out", "2026-01-05".parse().unwrap());
    let ann = p.add_resource(Some("Ann"), model::ResourceType::Work, None).unwrap();
    for name in ["Strip", "Paint"] {
        let t = p.add_task(name, 480).unwrap();
        p.assign(t, ann, None).unwrap();
    }
    let shown = |p: &model::Project, what| {
        let all = pages(p, Some(&model::schedule(p).unwrap()), what, &Table::Entry.columns(p));
        assert!(all.left_off.is_empty(), "{:?}", all.left_off);
        all.pages.iter().flat_map(texts).map(str::to_owned).collect::<Vec<_>>()
    };
    let has = |all: &[String], want: &[&str]| want.iter().for_each(|w| assert!(all.iter().any(|t| t == w), "{w}: {all:?}"));
    has(&shown(&p, Printout::ResourceUsage), &["Resource Usage", "Ann", "Strip", "Paint", "16h", "8h", "5"]);
    has(&shown(&p, Printout::TaskUsage), &["Task Name", "Strip", "Ann", "8h"]);
    has(&shown(&p, Printout::ResourceGraph), &["Ann", "Peak 200%", "200%"]);
    // Three years of work: by the quarter, and nothing lost.
    p.tasks[0].duration = 480 * 750;
    p.set_assignment_work(p.tasks[0].id, ann, 480 * 750).unwrap();
    has(&shown(&p, Printout::ResourceUsage), &["Q1", "Q4", "2028", "6008h"]);
}

#[test]
fn the_legend_names_what_the_bars_show_and_the_project_has_its_row() {
    let mut p = plan(8);
    let names = |p: &model::Project| {
        let page = pages(p, Some(&model::schedule(p).unwrap()), Printout::Tasks, &Table::Entry.columns(p)).pages.remove(0);
        texts(&page).iter().map(|t| (*t).to_owned()).collect::<Vec<_>>()
    };
    let has = |p: &model::Project, name: &str| names(p).iter().any(|t| t == name);
    assert!(has(&p, "Critical") && has(&p, "Milestone") && !has(&p, "Slack") && !has(&p, "Summary") && !has(&p, "Deadline"));
    p.gantt.slack = true;
    p.show_summary = true;
    assert!(has(&p, "Slack") && has(&p, "Summary") && has(&p, "0"));
    assert_eq!(names(&p).iter().filter(|t| *t == "Fit-out").count(), 2, "the heading and its row");
    p.page.legend = false;
    assert!(!has(&p, "Slack"));
}

#[test]
fn a_pdf_says_what_it_left_off_and_isn_t_a_plan() {
    let mut p = plan(2);
    p.add_task("任务", 480).unwrap();
    let e = export(Format::Pdf, &p, model::schedule(&p).ok().as_ref()).unwrap();
    assert!(e.bytes.starts_with(b"%PDF-1.4") && e.bytes.ends_with(b"%%EOF\n"));
    let report = e.report.text();
    assert!(report.contains("didn't fit across the page") && report.contains("2 printed as `?`"), "{report}");
    assert_eq!(import(Format::Pdf, &e.bytes).unwrap_err(), ImportError::Pages);
    // No tasks, and a plan that can't be scheduled, still print.
    assert!(export(Format::Pdf, &model::Project::new("", "2026-01-05".parse().unwrap()), None).is_ok());
}

#[test]
fn reports_pick_the_tasks_they_say() {
    let mut p = plan(20);
    let shown = |p: &model::Project, what| {
        let s = model::schedule(p).unwrap();
        let pages = pages(p, Some(&s), what, &[]).pages;
        let names: Vec<String> = pages.iter().flat_map(texts).filter(|t| t.starts_with("Task number")).map(|t| t[12..].to_owned()).collect();
        names.join(" ")
    };
    // Two days each, one after another, from Monday 5 January; every seventh a milestone.
    assert_eq!(shown(&p, Printout::Milestones), "6 13");
    assert_eq!(shown(&p, Printout::LateTasks), "", "nothing is late without a status date");
    p.status_date = Some("2026-01-08".parse().unwrap());
    p.set_progress(p.tasks[0].id, &model::Progress { percent: Some(100), ..Default::default() }).unwrap();
    assert_eq!(shown(&p, Printout::LateTasks), "1");
    // To 5 February: task 12 starts on the 4th, and the milestone after it is on the 5th.
    assert_eq!(shown(&p, Printout::UpcomingTasks), "2 3 4 5 6 7 8 9 10 11 12 13");
    assert!(!shown(&p, Printout::CriticalTasks).starts_with("0 "), "a finished task can't delay anything");
    for what in Printout::ALL {
        assert_eq!(Printout::from_name(what.name()).unwrap(), what);
        assert!(!pages(&model::Project::new("", "2026-01-05".parse().unwrap()), None, what, &[]).pages.is_empty(), "{what:?}");
    }
}

/// Three tasks of two days from Monday 5 January, Ann on each at 10.00 an hour, with a baseline.
/// The first took a day longer than planned.
#[test]
fn charts_count_down_and_up_a_day_at_a_time() {
    use model::{ResourceField, ResourceType};
    let mut p = plan(3);
    let ann = p.add_resource(Some("Ann"), ResourceType::Work, None).unwrap();
    p.set_resource(ann, &[ResourceField::StandardRate(1_000)]).unwrap();
    let tasks: Vec<_> = p.tasks.iter().map(|t| t.id).collect();
    tasks.iter().for_each(|t| p.assign(*t, ann, None).unwrap());
    let shown = |p: &model::Project, what| {
        let printed = pages(p, Some(&model::schedule(p).unwrap()), what, &[]);
        printed.pages.iter().flat_map(texts).collect::<Vec<_>>().join("|")
    };
    let has = |text: &str, wanted: &str| assert!(text.contains(wanted), "{wanted} not in {text}");
    for what in [Printout::CostOverruns, Printout::EarnedValue] {
        has(&shown(&p, what), if what == Printout::EarnedValue { "Set a status date" } else { "Save a baseline" });
    }
    p.set_baseline(&model::schedule(&p).unwrap(), 0, None, None).unwrap();
    has(&shown(&p, Printout::CostOverruns), "None");
    has(&shown(&p, Printout::SlippingTasks), "None");
    p.set_duration(tasks[0], 1_440, model::DurationUnit::Days).unwrap();
    p.set_progress(tasks[0], &model::Progress { percent: Some(100), ..Default::default() }).unwrap();
    p.status_date = Some("2026-01-08".parse().unwrap());
    // Six days of work become seven: 56 hours; the baseline's 48 were over on the 12th.
    let burndown = shown(&p, Printout::Burndown);
    has(&burndown, "Up to|Planned|Actual|Baseline|2026-01-05|48h|48h|40h|");
    has(&burndown, "|32h|32h|24h|");
    has(&burndown, "|2|2|2|");
    // The least room there is: the chart with its title and key on one page, above the page's foot.
    let mut small = p.clone();
    small.page = model::PageSetup { margin: 50, scale: 200, ..Default::default() };
    let first = pages(&small, Some(&model::schedule(&small).unwrap()), Printout::Burndown, &[]).pages.remove(0);
    assert!(["Work left", "Planned", "Baseline"].iter().all(|t| texts(&first).contains(t)), "{:?}", texts(&first));
    // More years than there is room for: it says so.
    let mut long = p.clone();
    long.add_task("Far off", 480).unwrap();
    long.tasks[3].constraint = model::Constraint::from_code("SNET", Some("2060-03-01".parse().unwrap())).unwrap();
    has(&shown(&long, Printout::CashFlow), "only what is up to 2049-12-31 is shown");
    let cash = shown(&p, Printout::CashFlow);
    has(&cash, "Cost so far at the end of each day");
    has(&cash, &["80.00", "80.00", "80.00"].map(|n| p.currency.symbol.clone() + n).join("|"));
    has(&cash, &["240.00", "240.00", "240.00"].map(|n| p.currency.symbol.clone() + n).join("|"));
    has(&shown(&p, Printout::CostOverruns), "Task number 0");
    let slipping = shown(&p, Printout::SlippingTasks);
    assert!(slipping.contains("Task number 1") && !slipping.contains("Task number 0"), "done is done: {slipping}");
    has(&shown(&p, Printout::EarnedValue), "160.00");
    // The first task's three days earn its two of baseline: 53.33 a day.
    let earned = shown(&p, Printout::EarnedValue);
    has(&earned, "Up to|Planned Value|Earned Value|Actual Cost|2026-01-05|");
    has(&earned, &["80.00", "53.33", "80.00"].map(|n| p.currency.symbol.clone() + n).join("|"));
    // Two at once is too much for her.
    p.set_preds(tasks[2], vec![]).unwrap();
    has(&shown(&p, Printout::OverallocatedResources), "Ann|100%|200%|2|2026-01-05|2026-01-06");
}

/// The chart goes on to a status date after the finish, and a period the status date is in is up to it.
#[test]
fn earned_value_is_charted_up_to_the_status_date() {
    let shown = |days: i64, status: &str| {
        let mut p = model::Project::new("t", "2026-01-05".parse().unwrap());
        let dig = p.add_task("Dig", days * 480).unwrap();
        p.set_fixed_cost(dig, 10_000).unwrap();
        p.set_baseline(&model::schedule(&p).unwrap(), 0, None, None).unwrap();
        p.set_earned_by_physical(dig, true).unwrap();
        p.set_physical_percent(dig, 50).unwrap();
        p.status_date = Some(status.parse().unwrap());
        pages(&p, Some(&model::schedule(&p).unwrap()), Printout::EarnedValue, &[]).pages.iter().flat_map(texts).collect::<Vec<_>>().join("|")
    };
    let late = shown(1, "2026-01-12");
    assert!(late.contains("|2026-01-12|£100.00|£50.00|"), "{late}");
    // Thirty days, so weeks: the first is up to Wednesday, three days of the thirty.
    let part = shown(30, "2026-01-07");
    assert!(part.contains("|2026-01-07|£10.00|£50.00|") && !part.contains("|2026-01-11|"), "{part}");
}

/// Dig, two days of Ann at 10.00 an hour and 40.00 of fixed cost: a line for each figure, the
/// money with its days, and materials listed once there is money to show for them.
#[test]
fn usage_prints_the_figures_chosen() {
    use model::{DayFigure, ResourceField, ResourceType};
    let mut p = model::Project::new("t", "2026-01-05".parse().unwrap());
    let dig = p.add_task("Dig", 960).unwrap();
    let ann = p.add_resource(Some("Ann"), ResourceType::Work, None).unwrap();
    let sand = p.add_resource(Some("Sand"), ResourceType::Material, None).unwrap();
    p.set_resource(ann, &[ResourceField::StandardRate(1_000)]).unwrap();
    p.set_resource(sand, &[ResourceField::StandardRate(500)]).unwrap();
    p.assign(dig, ann, None).unwrap();
    p.assign(dig, sand, None).unwrap();
    p.set_fixed_cost(dig, 4_000).unwrap();
    let s = model::schedule(&p).unwrap();
    let print = |what, figures: &[DayFigure]| {
        let pages = projectcraft_interchange::report::pages(&p, Some(&s), what, &[], figures, model::DateFormat::Iso, None).pages;
        texts(&pages[0]).into_iter().map(str::to_owned).collect::<Vec<_>>()
    };
    let count = |t: &[String], x: &str| t.iter().filter(|y| *y == x).count();
    let money = |n: i64| p.currency.format(n);
    let work = print(Printout::TaskUsage, &[]);
    assert_eq!((count(&work, "Sand"), count(&work, "Details"), count(&work, "8h")), (0, 0, 4));
    let both = print(Printout::TaskUsage, &[DayFigure::Work, DayFigure::Cost]);
    assert_eq!((count(&both, "Dig"), count(&both, "Sand"), count(&both, "Work"), count(&both, "Cost")), (1, 1, 3, 3));
    // 80.00 of Ann a day, and with the sand and fixed cost 102.50.
    assert_eq!((count(&both, &money(8_000)), count(&both, &money(10_250)), count(&both, &money(20_500))), (2, 2, 1));
    let running = print(Printout::ResourceUsage, &[DayFigure::CumulativeCost]);
    assert_eq!((count(&running, &money(8_000)), count(&running, &money(16_000))), (2, 4), "Ann, and her one task");
}

/// A task's font prints: the PDF has a face for each, and an underline is a line under the text.
#[test]
fn text_prints_in_bold_italics_and_underlined() {
    let mut p = plan(3);
    let font = model::Font { bold: true, italic: true, underline: true };
    let id = p.tasks[1].id;
    let s = model::schedule(&p).unwrap();
    let lines = |p: &model::Project| {
        let page = pages(p, Some(&s), Printout::Tasks, &[]).pages.remove(0);
        // Long names are cut to their column.
        let name: String = p.tasks[1].name.chars().take(13).collect();
        let faces = page.marks.iter().filter_map(|m| match m {
            Mark::Text { text, bold, italic, .. } if text.starts_with(&name) => Some((*bold, *italic)),
            _ => None,
        });
        (faces.collect::<Vec<_>>(), page.marks.iter().filter(|m| matches!(m, Mark::Line { .. })).count())
    };
    let (_, before) = lines(&p);
    p.task_mut(id).unwrap().details.text_font = Some(font);
    let (faces, after) = lines(&p);
    assert_eq!(faces.first(), Some(&(true, true)));
    assert!(after > before);
    let pdf = projectcraft_interchange::export_pdf(&p, Some(&s), Printout::Tasks, &[], &[], model::DateFormat::Iso, None);
    let text = String::from_utf8_lossy(&pdf.bytes).into_owned();
    assert!(text.contains("/BaseFont /Helvetica-BoldOblique") && text.contains("BT /F4 "));
}

/// The bars of a task's path are coloured as its parts, and the legend names those shown.
#[test]
fn a_task_path_colours_its_bars_and_the_legend_says_so() {
    use projectcraft_interchange::page::Rgb;
    let mut p = plan(4);
    p.page.legend = true;
    let s = model::schedule(&p).unwrap();
    let path = p.task_path(&s, p.tasks[2].id);
    let print = |shown| {
        let path = Some((&path, shown));
        let columns = Table::Entry.columns(&p);
        projectcraft_interchange::report::pages(&p, Some(&s), Printout::Tasks, &columns, &[], model::DateFormat::Iso, path).pages.remove(0)
    };
    let driving = Rgb(184, 92, 0);
    let bars = |page: &projectcraft_interchange::page::Page| {
        let of = |m: &&Mark| matches!(m, Mark::Fill { colour, .. } if *colour == driving);
        page.marks.iter().filter(of).count()
    };
    let shown = print([false, true, false, false]);
    // Two before it, and the legend's.
    assert_eq!(bars(&shown), 3);
    assert!(texts(&shown).contains(&"Driving Predecessors") && !texts(&shown).contains(&"Successors"));
    let none = print([false; 4]);
    assert_eq!(bars(&none), 0);
    assert!(!texts(&none).contains(&"Driving Predecessors"));
}

/// Each group's heading prints its tasks' totals: in the columns that have one, and by period in the usage views.
#[test]
fn a_group_s_heading_prints_its_totals() {
    let mut p = model::Project::new("t", "2026-01-05".parse().unwrap());
    let ann = p.add_resource(Some("Ann"), model::ResourceType::Work, None).unwrap();
    for (name, days, cost, priority) in [("Dig", 2, 1_000, 500), ("Pour", 1, 2_000, 500), ("Paint", 1, 4_000, 700)] {
        let id = p.add_task(name, days * 480).unwrap();
        p.set_fixed_cost(id, cost).unwrap();
        p.task_mut(id).unwrap().priority = priority;
        p.assign(id, ann, None).unwrap();
    }
    let group = vec![model::RowKey { field: model::RowField::from_name("Priority").unwrap(), descending: false }];
    p.arrangement = model::Arrangement { group, ..Default::default() };
    p.status_date = Some("2026-01-09".parse().unwrap());
    let s = model::schedule_own(&mut p).unwrap();
    p.set_baseline(&s, 0, None, None).unwrap();
    let s = model::schedule_own(&mut p).unwrap();
    let print = |what, table: Table| {
        let pages = pages(&p, Some(&s), what, &table.columns(&p)).pages;
        texts(&pages[0]).into_iter().map(str::to_owned).collect::<Vec<_>>()
    };
    let after = |t: &[String], x: &str, n: usize| {
        let at = t.iter().position(|y| y == x).unwrap_or_else(|| panic!("no {x} in {t:?}"));
        t[at + 1..at + 1 + n].to_vec()
    };
    let cost = print(Printout::Tasks, Table::Cost);
    assert!(after(&cost, "Priority: 500", 6).contains(&"£30.00".to_owned()), "{cost:?}");
    assert!(after(&cost, "Priority: 700", 6).contains(&"£40.00".to_owned()), "{cost:?}");
    let earned = print(Printout::Tasks, Table::EarnedValue);
    assert!(after(&earned, "Priority: 500", 2).contains(&"£30.00".to_owned()), "{earned:?}");
    // Dig and Pour both on Monday, then Dig alone.
    let usage = print(Printout::TaskUsage, Table::Usage);
    let at = usage.iter().position(|t| t == "Priority: 500").unwrap();
    assert_eq!((&usage[at - 2..at], &usage[at + 1]), (&["16h".to_owned(), "8h".to_owned()][..], &"24h".to_owned()), "{usage:?}");
}
