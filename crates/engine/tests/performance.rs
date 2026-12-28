//! Rescheduling speed on a realistic plan, from a deterministic generator: summaries three levels
//! deep, all four link types with lag and lead, constraints of every type, deadlines, and a
//! calendar with holidays and working Saturdays.
//!
//! The gate (`reschedule_200_tasks_under_10_ms`) is `#[ignore]`d because timings mean nothing in
//! a debug build; `cargo xtask ci` runs it in release (`cargo xtask perf`). It also gates the
//! 200-task plan staffed with 30 resources on calendars of their own and 300 assignments, and a
//! 2,000-task plan with a baseline and half its tasks in progress or complete, under the same 10 ms. A 2,000-task plan, and the staffed plan's resource usage, are timed and reported,
//! not gated. Typing a long Resource Names text into a large plan is gated too
//! (`resource_names_on_a_large_plan_stay_fast`), and so is the resource usage of a plan at the
//! assignment cap. Level All is gated too (`levelling_a_staffed_plan_stays_bounded`): the staffed
//! plan under 2 s, and plans of 20,000 and 1,000,000 assignments within their round caps.
//! Importing a 2,000-task Microsoft Project XML file is gated under 1 s
//! (`importing_a_large_mspdi_file_is_gated`), and exporting it as Microsoft Project XML or CSV.

use std::time::{Duration, Instant};

use projectcraft_engine::interchange::{Format, import};
use projectcraft_engine::model::{Assignment, Constraint, Date, Link, LinkKind, Project, ResourceId, ResourceType, TaskId, Units};
use projectcraft_engine::{Session, model};
use serde_json::json;

/// The gate: the median reschedule of the 200-task plan, in release.
const GATE: Duration = Duration::from_millis(10);
/// Timed runs per plan; the median is reported.
const RUNS: usize = 31;
/// The most a hostile plan's finish-type hold search may cost a reschedule, in release. The search
/// is bounded by its step budget, not by this ceiling: about 190 ms on a developer machine and
/// 310 ms on a shared Windows CI runner. The ceiling still catches a budget raised far enough to
/// make every edit of a hostile file take seconds.
const HOSTILE_GATE: Duration = Duration::from_secs(1);
/// The most working out the resource usage of a plan at the assignment cap may take, in release:
/// about 0.4 s on a developer machine. The UI works it out once per change, not every frame.
const USAGE_GATE: Duration = Duration::from_secs(2);

/// A day of duration at the default 8 hours, in working minutes.
const DAY: i64 = 480;

/// A small linear congruential generator (Knuth's MMIX constants): the same seed, the same plan.
struct Lcg(u64);

impl Lcg {
    fn next(&mut self) -> u64 {
        self.0 = self.0.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407);
        self.0 >> 33
    }

    /// A number in `0..n`.
    fn below(&mut self, n: u64) -> u64 {
        self.next() % n.max(1)
    }

    fn chance(&mut self, percent: u64) -> bool {
        self.below(100) < percent
    }
}

fn date(s: &str) -> Date {
    s.parse().unwrap()
}

/// A plan of `n` tasks. Phases (level 1) hold 3 work packages (level 2), each holding 3 groups
/// (level 3) of 8 tasks (level 4). Tasks run 0–10 days (some milestones) and link to 1–2 of the
/// previous 15 tasks with any link type and a lag of −2 to +3 days; work packages are chained FS
/// to the one before. Every 9th task has a constraint, every 11th a deadline, and about one group
/// in four must finish no earlier than a date. The calendar has
/// about one holiday a month and a few working Saturdays.
fn plan(n: usize, seed: u64) -> Project {
    let start = date("2026-01-05");
    let mut rng = Lcg(seed);
    let mut p = Project::new(format!("Generated {n}"), start);
    for k in 0..(n as i64 / 8).max(12) {
        let d = start.add_days(k * 31 + rng.below(28) as i64).unwrap();
        p.calendar.add_exception(d, false).unwrap();
    }
    for k in 0..6 {
        // A Saturday: 2026-01-10 is one.
        let sat = date("2026-01-10").add_days(7 * (5 + 9 * k)).unwrap();
        p.calendar.add_exception(sat, true).unwrap();
    }

    let mut leaves: Vec<TaskId> = Vec::new();
    let mut prev_package: Option<TaskId> = None;
    'all: for phase in 1.. {
        for (level, name) in phase_rows(phase) {
            if p.tasks.len() >= n {
                break 'all;
            }
            let id = p.add_task(name, DAY).unwrap();
            p.task_mut(id).unwrap().outline_level = level;
            match level {
                2 => {
                    if let Some(prev) = prev_package {
                        p.set_preds(id, vec![Link { pred: prev, kind: LinkKind::FS, lag: 0, lag_unit: Default::default() }]).unwrap();
                    }
                    prev_package = Some(id);
                }
                3 if rng.chance(25) => {
                    // A group that must finish no earlier than a date: a finish-type summary hold.
                    let d = start.add_days(leaves.len() as i64 * 2 + 10 + rng.below(30) as i64).unwrap();
                    p.task_mut(id).unwrap().constraint = Constraint::FinishNoEarlierThan(d.into());
                }
                4 => {
                    let k = leaves.len();
                    let t = p.task_mut(id).unwrap();
                    t.duration = if rng.chance(8) { 0 } else { (1 + rng.below(10) as i64) * DAY };
                    let near = |rng: &mut Lcg| start.add_days(k as i64 * 2 + rng.below(40) as i64).unwrap();
                    if k % 9 == 4 {
                        let d = near(&mut rng);
                        t.constraint = match rng.below(6) {
                            0 => Constraint::StartNoEarlierThan(d.into()),
                            1 => Constraint::FinishNoEarlierThan(d.into()),
                            2 => Constraint::StartNoLaterThan(d.into()),
                            3 => Constraint::FinishNoLaterThan(d.into()),
                            4 => Constraint::MustStartOn(d.into()),
                            _ => Constraint::MustFinishOn(d.into()),
                        };
                    }
                    if k % 11 == 7 {
                        t.deadline = Some(near(&mut rng).add_days(20).unwrap());
                    }
                    let mut links = Vec::new();
                    if k > 0 && rng.chance(90) {
                        for _ in 0..1 + rng.below(2) {
                            let back = 1 + rng.below(15.min(k as u64)) as usize;
                            let pred = leaves[k - back];
                            if links.iter().any(|l: &Link| l.pred == pred) {
                                continue;
                            }
                            let kind = match rng.below(20) {
                                0..12 => LinkKind::FS,
                                12..15 => LinkKind::SS,
                                15..18 => LinkKind::FF,
                                _ => LinkKind::SF,
                            };
                            links.push(Link { pred, kind, lag: (rng.below(6) as i64 - 2) * DAY, lag_unit: Default::default() });
                        }
                    }
                    p.set_preds(id, links).unwrap();
                    leaves.push(id);
                }
                _ => {}
            }
        }
    }
    p
}

/// Resources and assignments on the staffed plan.
const STAFF: usize = 30;
const STAFFED_ASSIGNMENTS: usize = 300;

/// `plan` staffed: 30 work resources, each with about a week's leave a quarter and every third
/// one part time (Fridays off), and 300 assignments: one of them on each task with duration, then
/// a second (and, on a plan short of tasks, a third) in turn until there are 300.
fn staffed(n: usize, seed: u64) -> Project {
    let mut p = plan(n, seed);
    let mut rng = Lcg(seed ^ 0x5eed);
    let people: Vec<ResourceId> = (0..STAFF).map(|k| p.add_resource(Some(&format!("Person {k}")), ResourceType::Work, None).unwrap()).collect();
    for (k, r) in people.iter().enumerate() {
        for q in 0..4 {
            let first = date("2026-01-05").add_days(q * 91 + rng.below(80) as i64).unwrap();
            for d in 0..5 {
                p.set_resource_exception(*r, first.add_days(d).unwrap(), vec![]).unwrap();
            }
        }
        if k % 3 == 0 {
            p.set_resource_weekday_times(*r, 4, Some(vec![])).unwrap();
        }
    }
    let tasks: Vec<TaskId> = p.tasks.iter().filter(|t| t.outline_level == 4 && t.duration > 0).map(|t| t.id).collect();
    'all: for _round in 0..STAFF {
        for &t in &tasks {
            if p.assignments.len() >= STAFFED_ASSIGNMENTS {
                break 'all;
            }
            // Someone not on the task yet: a resource can be on a task once.
            let first = rng.below(STAFF as u64) as usize;
            if let Some(r) = (0..STAFF).map(|k| people[(first + k) % STAFF]).find(|r| !p.assignments.iter().any(|a| a.task == t && a.resource == *r))
            {
                p.assign(t, r, None).unwrap();
            }
        }
    }
    p
}

/// `staffed` on ten base calendars, each with a work week and three recurring exceptions: every
/// third person is based on one, and every fourth task has one as its calendar.
fn on_ten_calendars(n: usize, seed: u64) -> Project {
    let mut s = Session::new(staffed(n, seed));
    for k in 0..10u32 {
        s.run("calendar.add", &json!({"name": format!("Calendar {k}")})).unwrap();
        let id = s.project.calendars.last().unwrap().id.0;
        for (name, recurrence) in [
            ("Stocktake", json!({"type": "monthly", "every": 1, "nth": "last", "item": "Fri"})),
            ("Safety day", json!({"type": "yearly", "month": 6, "day": 1 + k})),
            ("Deliveries", json!({"type": "weekly", "every": 4, "days": ["Tue"]})),
        ] {
            let params = json!({"calendar": id, "name": name, "date": "2026-01-01", "finish": "2030-12-31", "recurrence": recurrence});
            s.run("calendar.addException", &params).unwrap();
        }
        let summer =
            json!([{"name": "Summer", "start": "2026-06-01", "finish": "2026-08-31", "days": {"Mon": ["7:00-15:00"], "Fri": ["7:00-12:00"]}}]);
        s.run("calendar.setWorkWeeks", &json!({"calendar": id, "weeks": summer})).unwrap();
    }
    let mut p = s.project;
    let ids: Vec<_> = p.calendars.iter().map(|c| c.id).collect();
    let people: Vec<_> = p.resources.iter().map(|r| r.id).step_by(3).collect();
    people.into_iter().zip(ids.iter().cycle()).for_each(|(r, c)| p.set_resource_base(r, *c).unwrap());
    let tasks: Vec<_> = p.tasks.iter().filter(|t| t.outline_level == 4).map(|t| t.id).step_by(4).collect();
    tasks.into_iter().zip(ids.iter().cycle()).for_each(|(t, c)| p.set_task_calendar(t, Some(*c), false).unwrap());
    p
}

/// The most a reschedule of the staffed 200-task plan on ten base calendars may take, in release:
/// about 6 ms on a developer machine (105 combinations of resource and task calendar).
const CALENDARS_GATE: Duration = Duration::from_millis(20);

/// The speed gate for calendars.
#[test]
#[ignore = "timed in release by cargo xtask perf"]
fn reschedule_on_ten_calendars_under_20_ms() {
    let mut s = Session::new(on_ten_calendars(200, 19));
    let t = median_reschedule(&mut s, RUNS);
    println!("perf (median of {RUNS}): reschedule the staffed 200-task plan on ten base calendars {t:.2?} (gate: under {CALENDARS_GATE:?})");
    if !cfg!(debug_assertions) {
        assert!(t < CALENDARS_GATE, "the ten-calendar reschedule took {t:.2?}, over the {CALENDARS_GATE:?} gate");
    }
}

/// One phase's rows: (outline level, name).
fn phase_rows(phase: usize) -> Vec<(u32, String)> {
    let mut rows = vec![(1, format!("Phase {phase}"))];
    for w in 1..=3 {
        rows.push((2, format!("Package {phase}.{w}")));
        for g in 1..=3 {
            rows.push((3, format!("Group {phase}.{w}.{g}")));
            rows.extend((1..=8).map(|t| (4, format!("Task {phase}.{w}.{g}.{t}"))));
        }
    }
    rows
}

/// The median time of a reschedule after an edit: one task's duration changes back and forth,
/// through the command the task sheet uses, so the time includes the undo snapshot and roll-up.
fn median_reschedule(s: &mut Session, runs: usize) -> Duration {
    let id = s.project.tasks.iter().find(|t| t.outline_level == 4 && t.duration > 0).map(|t| t.id).unwrap();
    let mut times: Vec<Duration> = (0..runs + 3)
        .map(|k| {
            let t0 = Instant::now();
            s.run("task.setDuration", &json!({"id": id.0, "duration": 2 + k % 2})).unwrap();
            t0.elapsed()
        })
        .skip(3) // warm-up
        .collect();
    assert!(s.schedule.is_ok());
    times.sort();
    times[times.len() / 2]
}

/// The generated plans have what they claim, schedule, and give the same dates every time.
#[test]
fn the_generated_plan_is_realistic_and_schedules_deterministically() {
    let p = plan(200, 19);
    assert_eq!(p.tasks.len(), 200);
    assert_eq!(p, plan(200, 19), "same seed, same plan");
    for level in 1..=4 {
        assert!(p.tasks.iter().any(|t| t.outline_level == level), "level {level}");
    }
    let links: Vec<&Link> = p.tasks.iter().flat_map(|t| &t.preds).collect();
    for kind in [LinkKind::FS, LinkKind::SS, LinkKind::FF, LinkKind::SF] {
        assert!(links.iter().any(|l| l.kind == kind), "{kind:?}");
    }
    assert!(links.iter().any(|l| l.lag > 0) && links.iter().any(|l| l.lag < 0));
    assert!(p.tasks.iter().filter(|t| !t.constraint.is_asap()).count() >= 10);
    assert!(p.tasks.iter().any(|t| t.outline_level == 3 && !t.constraint.is_asap()), "a summary with a finish-type hold");
    assert!(p.tasks.iter().filter(|t| t.deadline.is_some()).count() >= 10);
    assert!(p.calendar.exceptions.values().any(|w| *w) && p.calendar.exceptions.values().any(|w| !*w));

    let a = Session::new(p.clone());
    let b = Session::new(p);
    assert_eq!(a.schedule.as_ref().unwrap(), b.schedule.as_ref().unwrap());
    // The saved file schedules to the same dates.
    let c = Session::load_json(&a.save_json().unwrap()).unwrap();
    assert_eq!(a.schedule.as_ref().unwrap(), c.schedule.as_ref().unwrap());
    assert!(Session::new(plan(2_000, 19)).schedule.is_ok());
    // Staffed, on resource calendars: the same dates every time, and some tasks moved by them.
    let staffed_plan = staffed(200, 19);
    assert_eq!((staffed_plan.tasks.len(), staffed_plan.resources.len(), staffed_plan.assignments.len()), (200, STAFF, STAFFED_ASSIGNMENTS));
    assert_eq!(staffed_plan, staffed(200, 19), "same seed, same staffed plan");
    let (a, b) = (Session::new(staffed_plan.clone()), Session::new(staffed_plan.clone()));
    assert_eq!(a.schedule.as_ref().unwrap(), b.schedule.as_ref().unwrap());
    let mut bare = staffed_plan;
    for r in &mut bare.resources {
        r.calendar = Default::default();
    }
    assert_ne!(a.schedule.as_ref().unwrap().tasks, Session::new(bare).schedule.unwrap().tasks, "leave moves tasks");
}

/// The gate: a 200-task plan reschedules in under 10 ms in release (median of 31 edits), bare and
/// staffed with 30 resources on their own calendars and 300 assignments. Also times and prints a
/// 2,000-task plan and the staffed plan's resource usage, not gated. In a debug build it only
/// reports.
/// `plan(n, seed)` in progress, through the commands the Tracking table uses: a baseline in slot 0,
/// then the first 40% of the leaf tasks complete and the next 10% half done. The task
/// [`median_reschedule`] edits is left untouched, so its duration can go back and forth.
fn tracked(n: usize, seed: u64) -> Session {
    let mut s = Session::new(plan(n, seed));
    s.run("baseline.set", &json!({"slot": 0})).unwrap();
    let edited = s.project.tasks.iter().find(|t| t.outline_level == 4 && t.duration > 0).map(|t| t.id).unwrap();
    let outline = projectcraft_engine::model::Outline::of(&s.project);
    let leaves: Vec<_> =
        s.project.tasks.iter().enumerate().filter(|&(row, t)| t.id != edited && !outline.is_summary(row)).map(|(_, t)| t.id).collect();
    let (done, half) = (leaves.len() * 4 / 10, leaves.len() / 2);
    for (i, id) in leaves.iter().enumerate().take(half) {
        // A milestone with no duration is done or not: 100.
        let milestone = s.project.task(*id).is_ok_and(|t| t.duration == 0);
        s.run("task.setProgress", &json!({"id": id.0, "percent": if i < done || milestone { 100 } else { 50 }})).unwrap();
    }
    s
}

#[test]
fn a_tracked_plan_reschedules_with_its_actuals_held() {
    let mut s = tracked(200, 19);
    let before = s.schedule.clone().unwrap();
    let held: Vec<_> = s.project.tasks.iter().filter(|t| t.actual_start.is_some()).map(|t| (t.id, before.tasks[&t.id].start_at)).collect();
    assert!(held.len() >= 60, "{} tasks in progress or complete", held.len());
    median_reschedule(&mut s, 3);
    let after = s.schedule.as_ref().unwrap();
    for (id, start) in held {
        assert_eq!(after.tasks[&id].start_at, start, "task {id:?}: an actual start never moves");
    }
}

/// Breaks for work that waits are put in the plan itself for a while: the dates are those worked out
/// from a copy, and the plan is as it was.
#[test]
fn scheduling_in_place_gives_the_same_dates_and_leaves_the_plan() {
    let as_it_was = tracked(600, 19).project;
    let mut own = as_it_was.clone();
    let dated = model::schedule_own(&mut own).unwrap();
    assert!(!dated.waits.is_empty(), "some work in progress waits");
    assert_eq!(dated, model::schedule(&as_it_was).unwrap());
    assert_eq!(own, as_it_was);
}

#[test]
#[ignore = "timing; run in release by `cargo xtask perf`"]
fn reschedule_200_tasks_under_10_ms() {
    let mut small = Session::new(plan(200, 19));
    let t200 = median_reschedule(&mut small, RUNS);
    let mut large = Session::new(plan(2_000, 19));
    let t2000 = median_reschedule(&mut large, RUNS);
    let build = if cfg!(debug_assertions) { "debug" } else { "release" };
    let mut crewed = Session::new(staffed(200, 19));
    let t_crewed = median_reschedule(&mut crewed, RUNS);
    let crewed_schedule = crewed.schedule.clone().unwrap();
    let t0 = Instant::now();
    let u = projectcraft_engine::model::usage(&crewed.project, &crewed_schedule);
    let t_usage = t0.elapsed();
    assert!(u.is_ok());
    let mut in_progress = tracked(2_000, 19);
    let t_tracked = median_reschedule(&mut in_progress, RUNS);
    println!("perf ({build}, median of {RUNS}): reschedule 200 tasks {t200:.2?}, 2,000 tasks {t2000:.2?} (gate: 200 under {GATE:?})");
    println!(
        "perf ({build}, median of {RUNS}): reschedule 2,000 tasks with a baseline and half of them in progress or complete {t_tracked:.2?} (gate: under {GATE:?})"
    );
    println!(
        "perf ({build}, median of {RUNS}): reschedule 200 tasks with {STAFF} resources on their own calendars and {STAFFED_ASSIGNMENTS} assignments {t_crewed:.2?} (gate: under {GATE:?}), their usage {t_usage:.2?} (reported)"
    );
    if !cfg!(debug_assertions) {
        assert!(t200 < GATE, "200-task reschedule took {t200:.2?}, over the {GATE:?} gate");
        assert!(t_tracked < GATE, "2,000-task tracked reschedule took {t_tracked:.2?}, over the {GATE:?} gate");
        assert!(
            t_crewed < GATE,
            "200-task reschedule with {STAFF} resources and {STAFFED_ASSIGNMENTS} assignments took {t_crewed:.2?}, over the {GATE:?} gate"
        );
    }
}

/// The most exporting the 2,000-task staffed plan as Microsoft Project XML may take, in release:
/// a generous ceiling over what is reported (a few milliseconds), to catch a quadratic export.
const EXPORT_GATE: Duration = Duration::from_secs(1);

/// The most the Microsoft Project XML export check of the 2,000-task tracked plan may take, in
/// release: export, import again and compare field by field. Measured at about 70 ms (2026-12-20);
/// a generous ceiling, to catch a quadratic compare.
const EXPORT_CHECK_GATE: Duration = Duration::from_millis(500);

/// The export check of a 2,000-task tracked plan (a baseline, half its tasks with progress): the
/// median of 9 runs is gated by [`EXPORT_CHECK_GATE`], and nothing is changed on export.
#[test]
#[ignore = "timing; run in release by `cargo xtask perf`"]
fn the_export_check_of_a_large_tracked_plan_is_gated() {
    use projectcraft_engine::interchange::{self, Format, Outcome};
    let s = tracked(2_000, 23);
    let mut times = Vec::new();
    let mut report = None;
    for _ in 0..9 {
        let t0 = Instant::now();
        report = Some(interchange::export(Format::Mspdi, &s.project, s.schedule.as_ref().ok()).unwrap().report);
        times.push(t0.elapsed());
    }
    times.sort();
    let t = times[times.len() / 2];
    let report = report.unwrap();
    assert!(!report.lines.iter().any(|l| l.outcome == Outcome::ChangedOnExport), "{}", report.text());
    let build = if cfg!(debug_assertions) { "debug" } else { "release" };
    println!("perf ({build}): export check of 2,000 tracked tasks as Microsoft Project XML {t:.2?} (median of 9; gate: under {EXPORT_CHECK_GATE:?})");
    if !cfg!(debug_assertions) {
        assert!(t < EXPORT_CHECK_GATE, "the export check of 2,000 tasks took {t:.2?}, over the {EXPORT_CHECK_GATE:?} gate");
    }
}

/// The most importing a 2,000-task Microsoft Project XML file may take, in release, as Open does
/// it: read, checked, scheduled and compared with the file's dates for the report, then scheduled
/// again for the new session.
const IMPORT_GATE: Duration = Duration::from_secs(1);

/// Exporting a 2,000-task plan with 30 resources and 300 assignments as Microsoft Project XML,
/// and importing that file again, are timed and reported; the export is gated by
/// [`EXPORT_GATE`] (the import has its own gate, `importing_a_large_mspdi_file_is_gated`). The
/// round trip is checked too: the file imports as the same plan.
#[test]
#[ignore = "timing; run in release by `cargo xtask perf`"]
fn exporting_a_large_plan_is_reported() {
    use projectcraft_engine::interchange::Format;
    let s = Session::new(staffed(2_000, 19));
    let mut times = Vec::new();
    let mut xml = String::new();
    for _ in 0..9 {
        let t0 = Instant::now();
        xml = s.export(Format::Mspdi).unwrap();
        times.push(t0.elapsed());
    }
    times.sort();
    let t_export = times[times.len() / 2];
    let t0 = Instant::now();
    let back = Session::import(Format::Mspdi, xml.as_bytes()).unwrap();
    let t_import = t0.elapsed();
    assert_eq!(back.export(Format::Mspdi).unwrap(), xml, "export → import → export is the same file");
    let build = if cfg!(debug_assertions) { "debug" } else { "release" };
    println!(
        "perf ({build}): export 2,000 tasks, {STAFF} resources, {STAFFED_ASSIGNMENTS} assignments as Microsoft Project XML ({} KB) {t_export:.2?} (median of 9; gate: under {EXPORT_GATE:?}), import it again {t_import:.2?} (reported)",
        xml.len() / 1024
    );
    if !cfg!(debug_assertions) {
        assert!(t_export < EXPORT_GATE, "exporting 2,000 tasks took {t_export:.2?}, over the {EXPORT_GATE:?} gate");
    }
}

/// A large plan as a Microsoft Project file, and back, within the gates of its XML.
#[test]
#[ignore = "timing; run in release by `cargo xtask perf`"]
fn a_large_mpp_file_is_gated() {
    use projectcraft_engine::interchange::Format;
    let s = Session::new(staffed(2_000, 19));
    let t0 = Instant::now();
    let file = s.exported(Format::Mpp, None).unwrap().bytes;
    let t_export = t0.elapsed();
    let t0 = Instant::now();
    let back = Session::import(Format::Mpp, &file).unwrap();
    let t_import = t0.elapsed();
    assert_eq!(back.project.tasks.len(), 2_000);
    println!(
        "perf: 2,000 tasks as a Microsoft Project file ({} KB) {t_export:.2?}, import it again {t_import:.2?} (gate: under 1s each)",
        file.len() / 1024
    );
    if !cfg!(debug_assertions) {
        assert!(t_export < EXPORT_GATE && t_import < EXPORT_GATE, "export {t_export:.2?}, import {t_import:.2?}");
    }
}

/// Importing a 2,000-task Microsoft Project XML file (the staffed plan: summaries three levels
/// deep, all four link types with lags and leads, every constraint type, deadlines, a calendar
/// with holidays and working Saturdays, 30 resources on their own calendars and 300 assignments)
/// into a new session, as Open does: the median of 9 runs is gated by [`IMPORT_GATE`].
#[test]
#[ignore = "timing; run in release by `cargo xtask perf`"]
fn importing_a_large_mspdi_file_is_gated() {
    use projectcraft_engine::interchange::Format;
    let plan = staffed(2_000, 19);
    let xml = Session::new(plan.clone()).export(Format::Mspdi).unwrap();
    let mut times = Vec::new();
    let mut last = None;
    for _ in 0..9 {
        let t0 = Instant::now();
        let s = Session::import(Format::Mspdi, xml.as_bytes()).unwrap();
        times.push(t0.elapsed());
        last = Some(s);
    }
    times.sort();
    let t_import = times[times.len() / 2];
    let s = last.unwrap();
    assert_eq!(s.project.tasks.len(), 2_000);
    assert_eq!((s.project.resources.len(), s.project.assignments.len()), (plan.resources.len(), plan.assignments.len()));
    assert!(s.schedule.is_ok());
    assert!(
        s.import_report().unwrap().lines.iter().all(|l| l.outcome != projectcraft_engine::interchange::Outcome::DatesDiffer),
        "the file's own dates are ProjectCraft's: {}",
        s.import_report().unwrap().text()
    );
    let build = if cfg!(debug_assertions) { "debug" } else { "release" };
    println!(
        "perf ({build}): import a 2,000-task Microsoft Project XML file ({} KB, {STAFF} resources, {STAFFED_ASSIGNMENTS} assignments) {t_import:.2?} (median of 9; gate: under {IMPORT_GATE:?})",
        xml.len() / 1024
    );
    if !cfg!(debug_assertions) {
        assert!(t_import < IMPORT_GATE, "importing 2,000 tasks took {t_import:.2?}, over the {IMPORT_GATE:?} gate");
    }
}

/// Exporting the 2,000-task staffed plan's task sheet as CSV, every column shown, and importing
/// it again, are timed and reported; the export is gated by [`EXPORT_GATE`] (it reads the sheet in
/// one pass, so a search per cell would show here). So is a 20,000-task plan, reported only.
#[test]
#[ignore = "timing; run in release by `cargo xtask perf`"]
fn exporting_a_large_plan_as_csv_is_reported() {
    use projectcraft_engine::interchange::Format;
    use projectcraft_engine::model::Columns;
    let median = |p: &Project| {
        let mut p = p.clone();
        p.columns = Columns::all();
        let s = Session::new(p);
        let mut times = Vec::new();
        let mut csv = String::new();
        for _ in 0..9 {
            let t0 = Instant::now();
            csv = s.export(Format::Csv).unwrap();
            times.push(t0.elapsed());
        }
        times.sort();
        (times[times.len() / 2], csv)
    };
    let plan = staffed(2_000, 19);
    let (t_export, csv) = median(&plan);
    let t0 = Instant::now();
    let back = Session::import(Format::Csv, csv.as_bytes()).unwrap();
    let t_import = t0.elapsed();
    assert_eq!(back.project.tasks.len(), 2_000);
    let (t_big, big) = median(&staffed(20_000, 19));
    let build = if cfg!(debug_assertions) { "debug" } else { "release" };
    println!(
        "perf ({build}): export 2,000 tasks, {STAFF} resources, {STAFFED_ASSIGNMENTS} assignments as CSV ({} KB) {t_export:.2?} (median of 9; gate: under {EXPORT_GATE:?}), import it again {t_import:.2?}; 20,000 tasks ({} KB) {t_big:.2?} (reported)",
        csv.len() / 1024,
        big.len() / 1024
    );
    if !cfg!(debug_assertions) {
        assert!(t_export < EXPORT_GATE, "exporting 2,000 tasks as CSV took {t_export:.2?}, over the {EXPORT_GATE:?} gate");
    }
}

/// A hostile plan for the finish-type hold search: one summary over everything, Finish No
/// Earlier Than a far date, holding blocks of `depth` nested summaries with the same constraint,
/// each over two subtasks the hold can't move (Must Start On and Start No Later Than the project
/// start). No hold ever reaches its date, so every search runs to its bounds, and the outer one
/// reschedules the whole plan at each try. The worst shape found within the search's bounds.
fn hostile(n: usize, depth: u32) -> Project {
    let start = date("2026-01-05");
    let far = date("9000-01-01");
    let mut p = Project::new("Hostile", start);
    let add = |p: &mut Project, level: u32, duration: i64, c: Constraint| {
        let id = p.add_task("T", duration * DAY).unwrap();
        let t = p.task_mut(id).unwrap();
        t.outline_level = level;
        t.constraint = c;
    };
    add(&mut p, 1, 1, Constraint::FinishNoEarlierThan(far.into()));
    while p.tasks.len() + depth as usize + 2 <= n {
        for l in 1..=depth {
            add(&mut p, 1 + l, 1, Constraint::FinishNoEarlierThan(far.into()));
        }
        add(&mut p, depth + 2, 2, Constraint::MustStartOn(start.into()));
        add(&mut p, depth + 2, 2, Constraint::StartNoLaterThan(start.into()));
    }
    p
}

/// [`hostile`] staffed: 10 people with a day's leave each on every subtask, and a project
/// calendar of 2,000 exceptions, so every hold-search step also walks resource calendars.
fn hostile_staffed() -> Project {
    let mut p = hostile(projectcraft_engine::model::MAX_TASKS, 9);
    let start = date("2026-01-05");
    for k in 0..2_000 {
        p.calendar.add_exception(start.add_days(k).unwrap(), k % 7 != 5).unwrap();
    }
    let people: Vec<ResourceId> = (0..10).map(|k| p.add_resource(Some(&format!("P{k}")), ResourceType::Work, None).unwrap()).collect();
    for r in &people {
        p.set_resource_exception(*r, date("2026-02-02"), vec![]).unwrap();
    }
    let deepest = p.tasks.iter().map(|t| t.outline_level).max().unwrap_or(1);
    let leaves: Vec<(TaskId, i64)> = p.tasks.iter().filter(|t| t.outline_level == deepest).map(|t| (t.id, t.duration)).collect();
    for (t, d) in leaves {
        for r in &people {
            p.assignments.push(Assignment {
                task: t,
                resource: *r,
                units: Units::Work(10_000),
                work: d,
                duration: d,
                baselines: Vec::new(),
                rate_table: 0,
                contour: Default::default(),
                shape: None,
                delay: 0,
                leveling_delay: 0,
                overtime: 0,
                notes: String::new(),
                hyperlink: Default::default(),
                actual_cost: None,
                actual_work: None,
                custom: Default::default(),
                actual_cost_days: Default::default(),
            });
        }
    }
    p
}

/// The most assignments a plan holds, on resource calendars: 100,000 one-day tasks, each with all
/// 10 people (each with a day's leave) on it, so 1,000,000 assignments, and a project calendar of
/// 2,000 exceptions. No links: the cost is walking every assignment on its calendar.
fn staffed_to_the_cap() -> Project {
    let mut p = Project::new("Capped", date("2026-01-05"));
    let start = date("2026-01-05");
    for k in 0..2_000 {
        p.calendar.add_exception(start.add_days(k).unwrap(), k % 7 != 5).unwrap();
    }
    for k in 0..projectcraft_engine::model::MAX_TASKS {
        p.add_task(format!("T{k}"), DAY).unwrap();
    }
    let people: Vec<ResourceId> = (0..10).map(|k| p.add_resource(Some(&format!("P{k}")), ResourceType::Work, None).unwrap()).collect();
    for r in &people {
        p.set_resource_exception(*r, date("2026-02-02"), vec![]).unwrap();
    }
    let tasks: Vec<TaskId> = p.tasks.iter().map(|t| t.id).collect();
    for t in tasks {
        for r in &people {
            p.assignments.push(Assignment {
                task: t,
                resource: *r,
                units: Units::Work(10_000),
                work: DAY,
                duration: DAY,
                baselines: Vec::new(),
                rate_table: 0,
                contour: Default::default(),
                shape: None,
                delay: 0,
                leveling_delay: 0,
                overtime: 0,
                notes: String::new(),
                hyperlink: Default::default(),
                actual_cost: None,
                actual_work: None,
                custom: Default::default(),
                actual_cost_days: Default::default(),
            });
        }
    }
    p
}

/// The worst case the finish-type hold search allows: a full-size hostile plan (`MAX_TASKS`
/// tasks) schedules within [`HOSTILE_GATE`] in release (median of 3), the same dates every time.
#[test]
#[ignore = "timing; run in release by `cargo xtask perf`"]
fn hostile_finish_holds_stay_bounded() {
    let p = hostile(projectcraft_engine::model::MAX_TASKS, 9);
    let mut times = Vec::new();
    let mut last = None;
    for _ in 0..3 {
        let t0 = Instant::now();
        let s = projectcraft_engine::model::schedule(&p);
        times.push(t0.elapsed());
        assert!(s.is_ok());
        if let Some(prev) = &last {
            assert_eq!(prev, &s, "same dates every time");
        }
        last = Some(s);
    }
    times.sort();
    let t = times[1];
    let build = if cfg!(debug_assertions) { "debug" } else { "release" };
    println!("perf ({build}, median of 3): hostile finish holds, {} tasks {t:.2?} (gate: under {HOSTILE_GATE:?})", p.tasks.len());
    if !cfg!(debug_assertions) {
        assert!(t < HOSTILE_GATE, "hostile schedule took {t:.2?}, over the {HOSTILE_GATE:?} gate");
    }
    // Staffed on resource calendars: the hold searches' budget counts the calendar walks too.
    let p = hostile_staffed();
    let t0 = Instant::now();
    let s = projectcraft_engine::model::schedule(&p);
    let t = t0.elapsed();
    assert!(s.is_ok());
    assert_eq!(s, projectcraft_engine::model::schedule(&p), "same dates every time");
    println!(
        "perf ({build}): hostile finish holds staffed on resource calendars, {} tasks, {} assignments, 2,000 exceptions {t:.2?} (gate: under {HOSTILE_GATE:?})",
        p.tasks.len(),
        p.assignments.len()
    );
    if !cfg!(debug_assertions) {
        assert!(t < HOSTILE_GATE, "staffed hostile schedule took {t:.2?}, over the {HOSTILE_GATE:?} gate");
    }
    // As many assignments as a plan holds, every one walked on its resource's calendar.
    let p = staffed_to_the_cap();
    // The middle of three, as above: one slow moment of the machine isn't a slow schedule.
    let mut runs = [(); 3].map(|()| {
        let t0 = Instant::now();
        let s = projectcraft_engine::model::schedule(&p);
        (t0.elapsed(), s)
    });
    runs.sort_by_key(|r| r.0);
    let [_, (t, s), _] = runs;
    assert!(s.is_ok());
    println!(
        "perf ({build}, median of 3): {} tasks with {} assignments on resource calendars, 2,000 exceptions {t:.2?} (gate: under {HOSTILE_GATE:?})",
        p.tasks.len(),
        p.assignments.len()
    );
    if !cfg!(debug_assertions) {
        assert!(t < HOSTILE_GATE, "a schedule at the assignment cap took {t:.2?}, over the {HOSTILE_GATE:?} gate");
    }
    // Its resource usage, day by day: every assignment walked once more.
    let s = s.unwrap();
    let t0 = Instant::now();
    let u = projectcraft_engine::model::usage(&p, &s);
    let t = t0.elapsed();
    assert!(u.is_ok());
    println!("perf ({build}): resource usage of {} assignments {t:.2?} (gate: under {USAGE_GATE:?})", p.assignments.len());
    if !cfg!(debug_assertions) {
        assert!(t < USAGE_GATE, "usage at the assignment cap took {t:.2?}, over the {USAGE_GATE:?} gate");
    }
    // The same two with one person working Saturdays the project doesn't: every task is walked,
    // those without resources on the project calendar, and lags count there.
    for (what, p) in [("hostile finish holds staffed", hostile_staffed()), ("the assignment cap", staffed_to_the_cap())] {
        let p = works_saturdays(p);
        let t0 = Instant::now();
        let s = projectcraft_engine::model::schedule(&p);
        let t = t0.elapsed();
        assert!(s.is_ok());
        assert_eq!(s, projectcraft_engine::model::schedule(&p), "same dates every time");
        println!("perf ({build}): {what}, one person working Saturdays outside the project's time {t:.2?} (gate: under {HOSTILE_GATE:?})");
        if !cfg!(debug_assertions) {
            assert!(t < HOSTILE_GATE, "{what} with Saturdays took {t:.2?}, over the {HOSTILE_GATE:?} gate");
        }
    }
}

/// `p` with its first person working the first 50 Saturdays, which the project calendar doesn't.
fn works_saturdays(mut p: Project) -> Project {
    let first = p.resources[0].id;
    for k in 0..50 {
        let sat = date("2026-01-10").add_days(7 * k).unwrap();
        p.set_resource_exception(first, sat, projectcraft_engine::model::DEFAULT_WORKING_TIMES.to_vec()).unwrap();
    }
    p
}

/// The most typing 1,000 names into Resource Names on the large plan may take, in release,
/// undo snapshot and reschedule included: it was about half a second when each step copied the
/// whole project. Windows CI runners take about 70 ms and swing past 100 ms (local runs are
/// about 25 ms), so there it is 150 ms.
const NAMES_GATE: Duration = Duration::from_millis(if cfg!(windows) { 150 } else { 100 });

/// A plan of 5,000 one-day tasks and 1,000 work resources, each task with 4 of them at 100%:
/// 20,000 assignments.
fn crowded() -> Project {
    let mut p = Project::new("Crowded", date("2026-01-05"));
    for k in 0..5_000 {
        p.add_task(format!("Task {k}"), DAY).unwrap();
    }
    let people: Vec<ResourceId> = (0..1_000).map(|k| p.add_resource(Some(&format!("R{k}")), ResourceType::Work, None).unwrap()).collect();
    let tasks: Vec<TaskId> = p.tasks.iter().map(|t| t.id).collect();
    for (k, t) in tasks.iter().enumerate() {
        for j in 0..4 {
            let resource = people[(k * 4 + j) % people.len()];
            p.assignments.push(Assignment {
                task: *t,
                resource,
                units: Units::Work(10_000),
                work: DAY,
                duration: DAY,
                baselines: Vec::new(),
                rate_table: 0,
                contour: Default::default(),
                shape: None,
                delay: 0,
                leveling_delay: 0,
                overtime: 0,
                notes: String::new(),
                hyperlink: Default::default(),
                actual_cost: None,
                actual_work: None,
                custom: Default::default(),
                actual_cost_days: Default::default(),
            });
        }
    }
    p
}

/// Resource Names with 1,000 names (the most a task takes), typed into a 5,000-task plan with
/// 20,000 assignments, then replaced by 1,000 others: each a single command, under
/// [`NAMES_GATE`] in release (median of 5).
#[test]
#[ignore = "timing; run in release by `cargo xtask perf`"]
fn resource_names_on_a_large_plan_stay_fast() {
    let names = |from: usize| (from..from + 1_000).map(|k| format!("R{}", k % 1_000)).collect::<Vec<_>>().join(", ");
    let (first, second) = (names(0), names(500));
    let mut times = Vec::new();
    for _ in 0..5 {
        let mut s = Session::new(crowded());
        let id = s.project.tasks[2_500].id.0;
        for text in [&first, &second] {
            let t0 = Instant::now();
            s.run("task.setResourceNames", &json!({"id": id, "text": text})).unwrap();
            times.push(t0.elapsed());
        }
        assert_eq!(s.project.assignments_of(TaskId(id)).count(), 1_000);
    }
    times.sort();
    let t = times[times.len() / 2];
    let build = if cfg!(debug_assertions) { "debug" } else { "release" };
    println!(
        "perf ({build}, median of {}): Resource Names with 1,000 names on 5,000 tasks and 20,000 assignments {t:.2?} (gate: under {NAMES_GATE:?})",
        times.len()
    );
    if !cfg!(debug_assertions) {
        assert!(t < NAMES_GATE, "Resource Names took {t:.2?}, over the {NAMES_GATE:?} gate");
    }
}

/// An Excel workbook of 5,000 tasks and 20,000 assignments, under a second in release.
#[test]
#[ignore = "timing; run in release by `cargo xtask perf`"]
fn exporting_a_large_workbook_is_gated() {
    let s = Session::new(crowded());
    let t0 = Instant::now();
    let bytes = s.exported(projectcraft_engine::interchange::Format::Xlsx, None).unwrap().bytes;
    let t = t0.elapsed();
    let build = if cfg!(debug_assertions) { "debug" } else { "release" };
    println!("perf ({build}): export 5,000 tasks and 20,000 assignments as an Excel workbook ({} KB) {t:.2?} (gate: under 1s)", bytes.len() / 1024);
    if !cfg!(debug_assertions) {
        assert!(t < Duration::from_secs(1), "the workbook took {t:.2?}, over the 1 s gate");
    }
}

/// A PDF of 5,000 tasks and 20,000 assignments, under a second in release: the Print dialog lays
/// the pages out again at each change.
#[test]
#[ignore = "timing; run in release by `cargo xtask perf`"]
fn printing_a_large_plan_is_gated() {
    let s = Session::new(crowded());
    let t0 = Instant::now();
    let bytes = s.exported(projectcraft_engine::interchange::Format::Pdf, None).unwrap().bytes;
    let t = t0.elapsed();
    let build = if cfg!(debug_assertions) { "debug" } else { "release" };
    println!("perf ({build}): print 5,000 tasks and 20,000 assignments as a PDF ({} KB) {t:.2?} (gate: under 1s)", bytes.len() / 1024);
    if !cfg!(debug_assertions) {
        assert!(t < Duration::from_secs(1), "the PDF took {t:.2?}, over the 1 s gate");
    }
}

/// Earned value at 24 points of a 2,000-task plan with half its tasks under way, and a progress record
/// of it kept beside 100 others.
#[test]
#[ignore = "timing; run in release by `cargo xtask perf`"]
fn progress_over_time_on_a_large_plan_is_gated() {
    let mut s = tracked(2_000, 19);
    let start = s.project.start;
    let days: Vec<Date> = (0..24).filter_map(|n| start.add_days(n * 14)).collect();
    let status = days[20];
    s.project.status_date = Some(status);
    let schedule = model::schedule(&s.project).unwrap();
    let t = Instant::now();
    assert_eq!(s.project.earned_through(&schedule, &days, status).unwrap().len(), 24);
    let over_time = t.elapsed();
    for n in 0..100 {
        s.project.status_date = start.add_days(n);
        s.project.record_progress().unwrap();
    }
    let t = Instant::now();
    s.project.status_date = Some(status);
    s.project.record_progress().unwrap();
    let record = t.elapsed();
    println!("perf: earned value over time, 2,000 tasks, 24 points {over_time:.2?}; a progress record {record:.2?} (gate: under 100 ms each)");
    if !cfg!(debug_assertions) {
        let gate = Duration::from_millis(100);
        assert!(over_time < gate && record < gate, "{over_time:.2?} and {record:.2?}, over {gate:?}");
    }
}

/// A report of 20 charts and tables over a 2,000-task plan, laid out.
#[test]
#[ignore = "timing; run in release by `cargo xtask perf`"]
fn a_full_report_on_a_large_plan_is_gated() {
    let mut s = tracked(2_000, 19);
    s.project.status_date = s.project.start.add_days(280);
    let objects: Vec<_> = (0..20)
        .map(|n| match n % 4 {
            0 => json!({"type": "Table", "by": "Tasks", "fields": ["Task Name", "Work", "Cost", "Finish"], "sort": [{"field": "Cost"}], "y": n * 1_000}),
            1 => json!({"type": "Chart", "by": "Resources", "chart": "Bar", "fields": ["Work", "Cost"], "y": n * 1_000}),
            2 => json!({"type": "Chart", "by": "Time", "chart": "Line", "fields": ["Remaining Work", "Remaining Tasks", "Earned Value"], "y": n * 1_000}),
            _ => json!({"type": "Chart", "by": "Tasks", "fields": ["Work"], "filter": [[{"field": "Critical", "compare": "equals", "value": "Yes"}]], "y": n * 1_000}),
        })
        .collect();
    s.run("report.create", &json!({"name": "Full"})).unwrap();
    s.run("report.addObjects", &json!({"report": "Full", "objects": objects})).unwrap();
    let mut times = Vec::new();
    for theme in ["Harbour", "Slate", "Harbour", "Slate", "Harbour"] {
        // A change, for it to be laid out again.
        s.run("report.set", &json!({"report": "Full", "theme": theme})).unwrap();
        let t = Instant::now();
        assert_eq!(s.report_canvas("Full", model::DateFormat::Iso).unwrap().len(), 20);
        times.push(t.elapsed());
    }
    times.sort();
    let took = times[times.len() / 2];
    println!("perf (median of 5): a report of 20 charts and tables, 2,000 tasks {took:.2?} (gate: under 200 ms)");
    if !cfg!(debug_assertions) {
        assert!(took < Duration::from_millis(200), "the report took {took:.2?}, over the 200 ms gate");
    }
}

/// A report of 40 shapes with every effect, whose blurred ones are pictures made as it is laid out.
#[test]
#[ignore = "timing; run in release by `cargo xtask perf`"]
fn a_report_full_of_effects_is_gated() {
    let mut s = projectcraft_engine::sample();
    let effects = json!({"shadow": {"blur": 10}, "glow": {"size": 10}, "soft": 8, "reflection": 50, "bevel": 8, "turn": [20, 30, 10]});
    let place = |n: i32| json!({"type": "Shape", "shape": "Star", "x": n % 5 * 1_400, "y": n / 5 * 1_400, "width": 1_200, "height": 1_200, "effects": effects});
    s.run("report.create", &json!({"name": "Effects"})).unwrap();
    s.run("report.addObjects", &json!({"report": "Effects", "objects": (0..40).map(place).collect::<Vec<_>>()})).unwrap();
    let t = Instant::now();
    assert_eq!(s.report_canvas("Effects", model::DateFormat::Iso).unwrap().len(), 40);
    let took = t.elapsed();
    println!("perf: a report of 40 shapes with every effect {took:.2?} (gate: under 1.5 s)");
    if !cfg!(debug_assertions) {
        assert!(took < Duration::from_millis(1_500), "the report took {took:.2?}, over the 1.5 s gate");
    }
}

/// The most working out the rows to show may take on a large plan, in release: once per change.
const ROWS_GATE: Duration = Duration::from_millis(250);

/// A 5,000-task plan with 20,000 assignments, filtered, then sorted and grouped by three fields:
/// its rows under [`ROWS_GATE`] in release, and its groups' totals as well (median of 5).
#[test]
#[ignore = "timing; run in release by `cargo xtask perf`"]
fn arranging_a_large_plan_stays_fast() {
    let mut s = Session::new(crowded());
    s.run("view.setFilter", &json!({"any": [[{"field": "Duration", "test": "is greater than", "value": "0d"}, {"field": "Resource Names", "test": "contains", "value": "r"}]]}))
        .unwrap();
    s.run("view.setSort", &json!({"by": [{"field": "Finish"}, {"field": "Resource Names", "descending": true}, {"field": "Cost"}]})).unwrap();
    s.run("view.setGroup", &json!({"by": [{"field": "Critical"}, {"field": "Duration"}, {"field": "Resource Names"}]})).unwrap();
    let mut times = Vec::new();
    for _ in 0..5 {
        let t0 = Instant::now();
        let rows = model::SheetText::new(&s.project, s.schedule.as_ref().ok()).rows();
        times.push(t0.elapsed());
        assert!(rows.tasks().count() > 1_000);
    }
    times.sort();
    let t = times[times.len() / 2];
    let build = if cfg!(debug_assertions) { "debug" } else { "release" };
    println!("perf ({build}, median of 5): the rows of 5,000 tasks filtered, sorted and grouped {t:.2?} (gate: under {ROWS_GATE:?})");
    if !cfg!(debug_assertions) {
        assert!(t < ROWS_GATE, "arranging took {t:.2?}, over the {ROWS_GATE:?} gate");
    }
    let shown = s.rows().clone();
    let mut times: Vec<Duration> = (0..5)
        .map(|_| {
            let t0 = Instant::now();
            assert!(model::GroupTotals::new(&s.project, s.schedule.as_ref().unwrap(), &shown).is_some());
            t0.elapsed()
        })
        .collect();
    times.sort();
    let t = times[times.len() / 2];
    println!("perf ({build}, median of 5): the totals of its groups {t:.2?} (gate: under {ROWS_GATE:?})");
    if !cfg!(debug_assertions) {
        assert!(t < ROWS_GATE, "the groups' totals took {t:.2?}, over the {ROWS_GATE:?} gate");
    }
}

/// The most Level All on the staffed 200-task plan may take, in release, rounds and all.
const LEVEL_GATE: Duration = Duration::from_secs(2);
/// The most Level All on a large staffed plan may take, in release: its rounds are capped by the
/// plan's size, so this bounds the worst a big plan costs.
const LEVEL_LARGE_GATE: Duration = Duration::from_secs(20);

/// The most one edit may take when it levels by itself, in release: up to 1.25 s on CI's machines.
const AUTO_GATE: Duration = Duration::from_secs(3);

/// Level All on the staffed 200-task plan (30 people on their own calendars, 300 assignments)
/// through the command, under [`LEVEL_GATE`] in release (median of 3), the same result every
/// time; on the crowded 5,000-task plan with 20,000 assignments and on the plan at the
/// assignment cap, under [`LEVEL_LARGE_GATE`], ending however far it got with a report.
#[test]
#[ignore = "timing; run in release by `cargo xtask perf`"]
fn levelling_a_staffed_plan_stays_bounded() {
    let build = if cfg!(debug_assertions) { "debug" } else { "release" };
    let mut times = Vec::new();
    let mut last: Option<Project> = None;
    for _ in 0..3 {
        let mut s = Session::new(staffed(200, 19));
        let t0 = Instant::now();
        s.run("project.level", &json!({})).unwrap();
        times.push(t0.elapsed());
        if let Some(prev) = &last {
            assert_eq!(prev, &s.project, "same plan, same levelling");
        }
        last = Some(s.project.clone());
        let r = s.level_report().unwrap();
        if times.len() == 1 {
            // Overallocated person-days before and after: what is left is held by Must Start/Finish
            // On dates and the generator's finish-type summary holds.
            let over_days = |s: &Session| s.usage().unwrap().resources.iter().map(|r| r.over.len()).sum::<usize>();
            let before = over_days(&Session::new(staffed(200, 19)));
            let after = over_days(&s);
            println!(
                "perf ({build}): levelled the staffed 200-task plan in {} rounds, overallocated person-days {before} → {after}: {}",
                r.rounds,
                r.text(&s.project)
            );
            assert!(!r.stopped && after * 5 < before, "{before} → {after}");
        }
    }
    times.sort();
    let t = times[1];
    println!(
        "perf ({build}, median of 3): Level All, 200 tasks, {STAFF} resources, {STAFFED_ASSIGNMENTS} assignments {t:.2?} (gate: under {LEVEL_GATE:?})"
    );
    if !cfg!(debug_assertions) {
        assert!(t < LEVEL_GATE, "Level All took {t:.2?}, over the {LEVEL_GATE:?} gate");
    }
    // By the week or month a task moves a day at a time, so it takes more rounds.
    for (what, p, options) in [
        ("5,000 tasks with 20,000 assignments", crowded(), json!({})),
        ("the same by the week", crowded(), json!({"basis": "Week by Week"})),
        ("the same by the month, within slack", crowded(), json!({"basis": "Month by Month", "withinSlack": true})),
        ("the same by the minute", crowded(), json!({"basis": "Minute by Minute"})),
        ("the assignment cap", staffed_to_the_cap(), json!({})),
        ("the assignment cap by the minute", staffed_to_the_cap(), json!({"basis": "Minute by Minute"})),
        ("the assignment cap by the month", staffed_to_the_cap(), json!({"basis": "Month by Month"})),
    ] {
        let mut s = Session::new(p);
        let t0 = Instant::now();
        s.run("project.level", &options).unwrap();
        let t = t0.elapsed();
        let r = s.level_report().unwrap();
        println!(
            "perf ({build}): Level All, {what}: {} rounds, stopped {}, {} delayed, {t:.2?} (gate: under {LEVEL_LARGE_GATE:?})",
            r.rounds,
            r.stopped,
            r.delayed.len()
        );
        if !cfg!(debug_assertions) {
            assert!(t < LEVEL_LARGE_GATE, "Level All on {what} took {t:.2?}, over the {LEVEL_LARGE_GATE:?} gate");
        }
    }
}

/// An edit with Automatic levelling on (`project.setLeveling`), which levels again: on the staffed
/// 200-task plan and on the crowded 5,000-task plan, where rounds run out before all is settled,
/// under [`AUTO_GATE`] in release (median of 5).
#[test]
#[ignore = "timing; run in release by `cargo xtask perf`"]
fn an_edit_that_levels_by_itself_stays_bounded() {
    let build = if cfg!(debug_assertions) { "debug" } else { "release" };
    for (what, p) in [("200 tasks", staffed(200, 19)), ("5,000 tasks with 20,000 assignments", crowded())] {
        let id = p.assignments[0].task.0;
        let mut s = Session::new(p);
        s.run("project.setLeveling", &json!({"automatic": true})).unwrap();
        let mut times: Vec<Duration> = (0..5)
            .map(|i| {
                let t0 = Instant::now();
                s.run("task.setDuration", &json!({"id": id, "duration": 11 + i})).unwrap();
                t0.elapsed()
            })
            .collect();
        assert!(s.auto_levelled().is_some(), "{what}: it levelled");
        times.sort();
        let t = times[times.len() / 2];
        println!("perf ({build}, median of 5): an edit that levels by itself, {what} {t:.2?} (gate: under {AUTO_GATE:?})");
        if !cfg!(debug_assertions) {
            assert!(t < AUTO_GATE, "an edit that levels {what} took {t:.2?}, over the {AUTO_GATE:?} gate");
        }
    }
}

/// The most importing a file may take whose tasks have ten thousand outline codes that no table
/// lists: each is a change to its field's list.
const CODES_GATE: Duration = Duration::from_secs(5);

#[test]
#[ignore = "timing; run in release by `cargo xtask perf`"]
fn unlisted_outline_codes_import_in_bounded_time() {
    let mut xml = String::from("<Project xmlns=\"http://schemas.microsoft.com/project\"><StartDate>2026-03-02T08:00:00</StartDate><Tasks>");
    for i in 1..=20_000 {
        xml.push_str(&format!("<Task><UID>{i}</UID><ID>{i}</ID><Name>T</Name><OutlineLevel>1</OutlineLevel><Duration>PT8H0M0S</Duration>"));
        for k in 0..10 {
            xml.push_str(&format!(
                "<ExtendedAttribute><FieldID>{}</FieldID><Value>A{}.B{i}</Value></ExtendedAttribute>",
                188_744_096 + 2 * k,
                i % 40
            ));
        }
        xml.push_str("</Task>");
    }
    xml.push_str("</Tasks></Project>");
    let t0 = Instant::now();
    let i = import(Format::Mspdi, xml.as_bytes()).unwrap();
    let t = t0.elapsed();
    println!("perf: importing 200,000 unlisted outline codes {t:.2?} (gate: under {CODES_GATE:?})");
    assert!(i.project.task_fields.values().all(|s| s.lookup.values.len() <= model::MAX_LOOKUP));
    if !cfg!(debug_assertions) {
        assert!(t < CODES_GATE, "took {t:.2?}, over the {CODES_GATE:?} gate");
    }
}

/// The most rolling up every field that can be may take, on a plan of ten thousand tasks: the
/// sheet does it again whenever it is drawn, for the fields that have one.
const ROLLUP_GATE: Duration = Duration::from_secs(1);

#[test]
#[ignore = "timing; run in release by `cargo xtask perf`"]
fn rolling_up_every_field_stays_bounded() {
    let mut p = Project::new("Rolled up", "2026-03-02".parse().unwrap());
    let fields: Vec<_> = model::CustomField::all().filter(|f| !model::Rollup::of(f.kind()).is_empty()).collect();
    for i in 0..10_000u32 {
        let id = p.add_task("T", 480).unwrap();
        let t = p.task_mut(id).unwrap();
        t.outline_level = 1 + i % 5;
        t.details.custom =
            fields.iter().filter(|f| f.kind() == model::FieldKind::Number).map(|f| (*f, model::FieldValue::Number(i64::from(i)))).collect();
    }
    for f in &fields {
        p.set_rollup(*f, model::Rollup::of(f.kind()).last().copied()).unwrap();
    }
    let t0 = Instant::now();
    let rolled = p.shown_fields(None).rows;
    let t = t0.elapsed();
    println!("perf: rolling up {} fields over 10,000 tasks {t:.2?} (gate: under {ROLLUP_GATE:?})", fields.len());
    assert_eq!(rolled.len(), 8_000);
    if !cfg!(debug_assertions) {
        assert!(t < ROLLUP_GATE, "took {t:.2?}, over the {ROLLUP_GATE:?} gate");
    }
}

/// Ten formulas over a large plan, worked out after every edit.
#[test]
#[ignore = "timing; run in release by `cargo xtask perf`"]
fn formulas_stay_bounded() {
    let mut p = Project::new("Worked out", "2026-03-02".parse().unwrap());
    for i in 0..10_000u32 {
        let id = p.add_task("T", 480).unwrap();
        p.task_mut(id).unwrap().outline_level = 1 + i % 5;
    }
    let s = model::schedule(&p).unwrap();
    for n in 1..=10 {
        let formula =
            "IIf([Finish Variance] > 0, \"Late by \" & ProjDurConv([Finish Variance], pjDays), ProjDateDiff([Start], [Finish]) / 60 & \"h\")";
        p.set_formula(model::CustomField::new(model::FieldKind::Text, n).unwrap(), formula, true).unwrap();
    }
    let t0 = Instant::now();
    let shown = p.shown_fields(Some(&s));
    let t = t0.elapsed();
    println!("perf: 10 formulas over 10,000 tasks {t:.2?} (gate: under {ROLLUP_GATE:?})");
    assert!(shown.errors.is_empty() && shown.rows.len() == 10_000);
    if !cfg!(debug_assertions) {
        assert!(t < ROLLUP_GATE, "took {t:.2?}, over the {ROLLUP_GATE:?} gate");
    }
}

/// Working out the start of a plan scheduled from its finish, which every edit of one does: many
/// trial schedules. A plan of an ordinary large size stays quick; the largest a file can hold is
/// slow but ends.
const FINISH_GATE: Duration = Duration::from_millis(250);
const FINISH_HOSTILE_GATE: Duration = Duration::from_secs(5);

#[test]
#[ignore = "timing; run in release by `cargo xtask perf`"]
fn scheduling_from_the_finish_stays_bounded() {
    let build = if cfg!(debug_assertions) { "debug" } else { "release" };
    // No fixed dates: one near the start would end the search at its first trial.
    let mut large = plan(2_000, 19);
    large.tasks.iter_mut().for_each(|t| t.constraint = Constraint::Asap);
    // 1,000 chains of 100 days, linked here: `set_preds` looks for a loop each time.
    let mut cap = Project::new("Cap", date("2026-01-05"));
    for i in 0..projectcraft_engine::model::MAX_TASKS {
        let id = cap.add_task("T", DAY).unwrap();
        if i % 100 > 0 {
            let link = Link { pred: TaskId(id.0 - 1), kind: LinkKind::FS, lag: 0, lag_unit: Default::default() };
            cap.tasks.last_mut().unwrap().preds.push(link);
        }
    }
    for (what, mut p, gate) in [("2,000 tasks", large, FINISH_GATE), ("as many as a plan holds", cap, FINISH_HOSTILE_GATE)] {
        let finish = projectcraft_engine::model::schedule(&p).unwrap().finish;
        p.schedule_from_finish(Some(finish)).unwrap();
        let t0 = Instant::now();
        p.settle_start().unwrap();
        let t = t0.elapsed();
        assert!(projectcraft_engine::model::schedule(&p).unwrap().finish <= finish, "{what}: finishes in time");
        println!("perf ({build}): start worked out from the finish, {what} {t:.2?} (gate: under {gate:?})");
        if !cfg!(debug_assertions) {
            assert!(t < gate, "{what}: {t:.2?}, over the {gate:?} gate");
        }
    }
}
