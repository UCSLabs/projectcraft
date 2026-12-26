//! What the export round-trip tests share: projects generated from a seed, with every field the
//! exports write and hostile text.
#![allow(dead_code)]

use projectcraft_engine::Session;
use projectcraft_engine::model::{
    self, AccrueAt, Constraint, ConstraintDate, Currency, Date, DurationUnit, Link, LinkKind, Moment, Outline, Progress, Project, ResourceId,
    ResourceType, TaskId, TaskType, Units, WorkingTime, schedule,
};

/// A small linear congruential generator: the same seed, the same project.
pub struct Lcg(pub u64);

impl Lcg {
    pub fn next(&mut self) -> u64 {
        self.0 = self.0.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407);
        self.0 >> 33
    }

    pub fn below(&mut self, n: u64) -> u64 {
        self.next() % n.max(1)
    }

    pub fn signed(&mut self, n: i64) -> i64 {
        self.below(2 * n as u64 + 1) as i64 - n
    }

    pub fn chance(&mut self, percent: u64) -> bool {
        self.below(100) < percent
    }

    pub fn pick<'a, T>(&mut self, items: &'a [T]) -> &'a T {
        &items[self.below(items.len() as u64) as usize]
    }
}

/// Text with what XML must escape, non-ASCII letters and a character XML can't hold at all.
pub fn text(rng: &mut Lcg) -> String {
    const BITS: [&str; 12] = ["Dig", "&", "<b>", "\"quoted\"", "it's", "café", "Ω", "  ", "\u{1}", "日本", "]]>", "\t"];
    let n = 1 + rng.below(4);
    let s: String = (0..n).map(|_| *rng.pick(&BITS)).collect::<Vec<_>>().join(" ");
    s.chars().filter(|c| !c.is_control()).collect()
}

pub fn times(rng: &mut Lcg) -> Vec<WorkingTime> {
    let wt = |a, b| WorkingTime::new(a, b).unwrap();
    match rng.below(5) {
        0 => vec![],
        1 => vec![wt(480, 720), wt(780, 1020)],
        2 => vec![wt(540, 780)],
        3 => vec![wt(0, 1440)],
        _ => vec![wt(420, 600), wt(660, 900), wt(960, 1200)],
    }
}

/// A project with every field the export writes, built from `seed` through the model's own
/// edits, then saved and loaded so it is exactly what a session holds.
pub fn generated(seed: u64) -> Session {
    let mut rng = Lcg(seed);
    let start = Date::from_ymd(2026, 1, 5).unwrap().add_days(rng.below(400) as i64).unwrap();
    let mut p = Project::new(text(&mut rng), start);
    p.options.minutes_per_day = *rng.pick(&[420, 450, 480, 600]);
    p.options.minutes_per_week = *rng.pick(&[2100, 2250, 2400, 3000]);
    p.options.days_per_month = *rng.pick(&[20, 21, 22]);
    p.options.task_type = *rng.pick(&[TaskType::FixedUnits, TaskType::FixedDuration, TaskType::FixedWork]);
    p.options.effort_driven = rng.chance(50);
    p.options.estimated = p.options.effort_driven && p.options.minutes_per_day == 480;
    // By the seed, so the rest of each plan stays as it was.
    let unit = |n: u64| model::DurationUnit::ENTRY[(n % 5) as usize].0;
    (p.options.duration_unit, p.options.work_unit) = (unit(seed), unit(seed / 5));
    p.currency = rng
        .pick(&[
            Currency::default(),
            Currency::new("USD", None, None).unwrap(),
            Currency::new("JPY", None, None).unwrap(),
            Currency::new("BHD", Some("BD"), Some(3)).unwrap(),
            Currency::new("EUR", Some("€"), None).unwrap(),
        ])
        .clone();
    for i in 0..7 {
        if rng.chance(30) {
            let _ = p.calendar.set_weekday_times(i, times(&mut rng));
        }
    }
    for _ in 0..rng.below(12) {
        let d = start.add_days(rng.signed(60) + 30).unwrap();
        let _ = p.calendar.set_exception(d, times(&mut rng));
        // Runs of the same exception, written as one.
        if rng.chance(30) {
            let t = p.calendar.times_on(d).to_vec();
            for k in 1..=rng.below(4) as i64 {
                let _ = p.calendar.set_exception(d.add_days(k).unwrap(), t.clone());
            }
        }
    }
    calendars(&mut rng, &mut p);
    let n = rng.below(14) as usize;
    let mut levels: Vec<u32> = Vec::new();
    for row in 0..n {
        let level = match levels.last() {
            None => 1,
            Some(&l) => 1 + rng.below(u64::from(l) + 1) as u32,
        };
        levels.push(level);
        let id = p.add_task(text(&mut rng), (rng.below(20) as i64) * 60 * rng.below(9) as i64).unwrap();
        let near = |rng: &mut Lcg| start.add_days(rng.signed(30) + 20).unwrap();
        // Some at a time of day, without another draw: the plans of the seeds stay as they are.
        let timed = |date: Date| ConstraintDate {
            date,
            minute: [None, None, Some(13 * 60), Some(10 * 60 + 30)][date.days_since(start).rem_euclid(4) as usize],
        };
        let constraint = match rng.below(9) {
            0 => Constraint::MustStartOn(timed(near(&mut rng))),
            1 => Constraint::MustFinishOn(timed(near(&mut rng))),
            2 => Constraint::StartNoEarlierThan(timed(near(&mut rng))),
            3 => Constraint::StartNoLaterThan(timed(near(&mut rng))),
            4 => Constraint::FinishNoEarlierThan(timed(near(&mut rng))),
            5 => Constraint::FinishNoLaterThan(timed(near(&mut rng))),
            6 => Constraint::AsLateAsPossible,
            _ => Constraint::Asap,
        };
        let deadline = rng.chance(20).then(|| near(&mut rng));
        let unit = *rng.pick(&[
            DurationUnit::Minutes,
            DurationUnit::Hours,
            DurationUnit::Days,
            DurationUnit::Weeks,
            DurationUnit::Months,
            DurationUnit::ElapsedHours,
            DurationUnit::ElapsedDays,
        ]);
        let fixed_cost = if rng.chance(30) { rng.below(100_000_000) as i64 } else { 0 };
        {
            let t = p.task_mut(id).unwrap();
            t.outline_level = level;
            t.constraint = constraint;
            t.deadline = deadline;
            t.duration_unit = unit;
            t.fixed_cost = fixed_cost;
            t.priority = if rng.chance(30) { rng.below(1001) as u32 } else { 500 };
            t.leveling_delay = if rng.chance(20) { rng.below(5_000) as i64 } else { 0 };
            t.estimated = rng.chance(20);
            if t.duration > 120 && rng.chance(15) {
                t.splits = vec![model::Split::new(t.duration / 3, 60 + rng.below(3_000) as i64)];
            }
            t.inactive = rng.chance(12);
            if rng.chance(20) {
                let at = |days: i64, minute: u16| Some(Moment { date: start.add_days(days).unwrap(), minute });
                let (s, f) = (at(rng.signed(20), 540), at(rng.signed(5) + 26, 960));
                t.manual = Some(model::Manual { start: s.filter(|_| rng.chance(70)), finish: f.filter(|_| rng.chance(70)) });
            }
        }
        if rng.chance(20) {
            let notes = format!("{}\n\\{{{}}}\t😀", text(&mut rng), text(&mut rng));
            p.set_notes(id, &notes).unwrap();
            let part = |rng: &mut Lcg| if rng.chance(60) { text(rng) } else { String::new() };
            p.set_hyperlink(id, &model::Hyperlink { text: part(&mut rng), address: part(&mut rng), sub_address: part(&mut rng) }).unwrap();
            p.set_physical_percent(id, rng.below(101) as i64).unwrap();
            p.set_earned_by_physical(id, rng.chance(50)).unwrap();
            let _ = p.set_wbs(id, if rng.chance(50) { "CIV-1" } else { "1.1.x" });
        }
        if rng.chance(20) {
            for (f, v) in custom(&mut rng, start) {
                p.set_task_field(id, f, Some(v)).unwrap();
            }
        }
        let ty = *rng.pick(&[TaskType::FixedUnits, TaskType::FixedDuration, TaskType::FixedWork]);
        let _ = p.set_task_type(id, Some(ty), Some(rng.chance(50)));
        // Links to earlier rows that aren't this row's summaries.
        let outline = Outline { levels: levels.clone() };
        let mut preds: Vec<Link> = Vec::new();
        for _ in 0..rng.below(3) {
            if row == 0 {
                break;
            }
            let j = rng.below(row as u64) as usize;
            if outline.subtree_end(j) > row {
                continue;
            }
            let pred = p.tasks[j].id;
            if preds.iter().any(|l| l.pred == pred) {
                continue;
            }
            let kind = *rng.pick(&[LinkKind::FS, LinkKind::SS, LinkKind::FF, LinkKind::SF]);
            let lag_unit =
                *rng.pick(&[DurationUnit::Minutes, DurationUnit::Hours, DurationUnit::Days, DurationUnit::ElapsedDays, DurationUnit::Percent]);
            let lag = rng.signed(4) * 240 + rng.signed(1) * 7;
            // Whole percents: Microsoft Project's files hold no finer ones.
            let lag = if lag_unit.is_percent() { lag / 10 * 10 } else { lag };
            preds.push(Link { pred, kind, lag, lag_unit });
        }
        let _ = p.set_preds(id, preds);
    }
    // A summary's own mark isn't read or kept: it is inactive when its subtasks are.
    let outline = Outline::of(&p);
    p.tasks.iter_mut().enumerate().filter(|(row, _)| outline.is_summary(*row)).for_each(|(_, t)| t.inactive = false);
    if rng.chance(15) {
        let finish = start.add_days(rng.signed(40) + 60);
        let _ = p.schedule_from_finish(finish);
    }
    if rng.chance(30) {
        let field = |n: &str| model::CustomField::from_name(n).unwrap();
        p.set_field_name(model::FieldTable::Task, field("Text30"), "Site & <gate>").unwrap();
        p.set_field_name(
            model::FieldTable::Task,
            field(if p.tasks.len().is_multiple_of(2) { "Cost4" } else { "Text4" }),
            if rng.chance(20) { "ProjectCraft" } else { "Retention" },
        )
        .unwrap();
        p.set_field_name(model::FieldTable::Resource, field("Flag10"), "Driver").unwrap();
        let v = |level, t: &str| model::LookupValue {
            value: model::FieldValue::Text(t.into()),
            description: if level == 2 { "A & b".into() } else { String::new() },
            level,
        };
        for name in ["Number1", "Cost4", "Duration1", "Date1", "Finish1", "Flag1"].iter().filter(|_| rng.chance(40)).collect::<Vec<_>>() {
            let f = field(name);
            p.set_rollup(f, Some(*rng.pick(model::Rollup::of(f.kind())))).unwrap();
        }
        if rng.chance(50) {
            p.set_formula(field("Text7"), "[Predecessors] & \" <\" & [Cost4] & \"&\" & ProjDateDiff([Start], [Finish])", rng.chance(50)).unwrap();
            p.set_formula(field("Number8"), "[Duration] / [Minutes Per Day]", false).unwrap();
            p.set_rollup(field("Number8"), Some(model::Rollup::Sum)).unwrap();
            p.set_formula_in(model::FieldTable::Resource, field("Text7"), "[Name] & \" <\" & [Cost] & [Work]", false).unwrap();
        }
        let kind = *rng.pick(&model::CodeKind::ALL);
        p.options.earned_baseline = rng.below(11) as u8;
        p.options.earned_physical = rng.chance(50);
        p.options.critical_slack = rng.below(4) as u32;
        p.options.multiple_critical = rng.chance(50);
        p.options.soft_constraints = rng.chance(30);
        p.options.autolink = rng.chance(30);
        p.options.new_on_today = rng.chance(30);
        p.options.periods = model::Periods { week_start: rng.below(7) as u8, fiscal_month: 1 + rng.below(12) as u8, fiscal_by_start: rng.chance(50) };
        if rng.chance(50) {
            let level = |kind, length: u64| model::MaskLevel { kind, length: length as u8, separator: "-".into() };
            let mask = vec![level(kind, rng.below(4)), level(model::CodeKind::Lowercase, rng.below(3))];
            p.set_wbs_codes(model::WbsCodes { prefix: "Pré <1>".into(), mask, unique: rng.chance(50) }).unwrap();
        }
        let mask = vec![model::MaskLevel::default(), model::MaskLevel { kind, length: rng.below(4) as u8, separator: "-<".into() }];
        let list = |field: model::CustomField, values, mask| (field, model::Lookup { values, mask, only_listed: false, leaf_only: false });
        for (f, mut l) in [
            list(field("Text5"), vec![v(1, "Ops"), v(1, "Ops <east> & \"west\" 😀")], vec![]),
            list(field("Outline Code2"), vec![v(1, "Ops"), v(1, "A")], mask),
        ] {
            l.only_listed = rng.chance(50);
            // Codes already in use stay listed, so a list may be refused.
            let _ = p.set_lookup(model::FieldTable::Task, f, l);
        }
    }
    let mut people: Vec<ResourceId> = Vec::new();
    for k in 0..rng.below(6) {
        let kind = *rng.pick(&[ResourceType::Work, ResourceType::Work, ResourceType::Material, ResourceType::Cost]);
        let name = format!("{} {k}", text(&mut rng).replace([',', '[', ']'], ""));
        let Ok(id) = p.add_resource(Some(&name), kind, None) else { continue };
        people.push(id);
        let r = p.resources.iter_mut().find(|r| r.id == id).unwrap();
        r.initials = if rng.chance(20) { String::new() } else { "A&B".into() };
        r.group = if rng.chance(50) { "Ops <east>".into() } else { String::new() };
        r.material_label = if rng.chance(50) { "m³".into() } else { String::new() };
        r.max_units = (rng.below(40) as u32) * 2_500;
        r.standard_rate = rng.below(1_000_000) as i64;
        r.overtime_rate = rng.below(1_000_000) as i64;
        r.cost_per_use = rng.below(100_000) as i64;
        r.accrue_at = *rng.pick(&[AccrueAt::Start, AccrueAt::End, AccrueAt::Prorated]);
        if rng.chance(40) {
            r.details = model::ResourceDetails {
                email: "a&b@example.org".into(),
                code: "<7>".into(),
                proposed: rng.chance(50),
                generic: rng.chance(50),
                budget: rng.chance(20),
                notes: "One & two\n\tthree".into(),
                hyperlink: model::Hyperlink { text: "Site".into(), address: "https://example.org/?a&b".into(), sub_address: "x".into() },
                ..Default::default()
            };
        }
        if rng.chance(30) {
            let values = custom(&mut rng, start);
            for (f, v) in values.into_iter().filter(|(f, _)| p.formula_in(model::FieldTable::Resource, *f).is_none()).collect::<Vec<_>>() {
                p.set_resource_field(id, f, Some(v)).unwrap();
            }
        }
        let r = p.resources.iter_mut().find(|r| r.id == id).unwrap();
        if kind != ResourceType::Cost && rng.chance(30) {
            let row = |rng: &mut Lcg, from: Option<Date>| model::RateRow {
                from,
                standard_rate: rng.below(100_000) as i64,
                cost_per_use: rng.below(9_000) as i64,
                ..Default::default()
            };
            for table in [0, 1 + rng.below(4) as u8] {
                let rows = [row(&mut rng, None), row(&mut rng, start.add_days(5)), row(&mut rng, start.add_days(30))];
                r.set_rate_table(table, &rows).unwrap();
            }
        }
        if kind == ResourceType::Work && rng.chance(25) {
            let day = |n: i64| start.add_days(n);
            r.availability = vec![
                model::Available { from: None, to: day(4), units: (rng.below(8) as u32) * 2_500 },
                model::Available { from: day(5), to: day(9), units: 10_000 },
                model::Available { from: day(12), to: if rng.chance(50) { day(40) } else { None }, units: 5_000 },
            ];
            r.max_units = model::FULL_TIME;
        }
        if kind == ResourceType::Work {
            if rng.chance(40) {
                let bases: Vec<_> = p.calendar_names().map(|(id, _)| id).collect();
                let _ = p.set_resource_base(id, *rng.pick(&bases));
            }
            if rng.chance(20) {
                let e = exception(&mut rng, start);
                p.put_exception(model::CalendarOf::Resource(id), None, e).unwrap();
            }
            for i in 0..7 {
                // A weekday of the resource's own the same as the project's is read back as
                // following the project's (`comparable`); the scheduler can give such a plan other
                // slack, so the generated plans leave it out (see `a_resource_weekday_like_the_project_s`).
                let t = times(&mut rng);
                if rng.chance(20) && t != p.base_of(p.resource(id).unwrap()).weekday_times(i) {
                    let _ = p.set_resource_weekday_times(id, i, Some(t));
                }
            }
            for _ in 0..rng.below(4) {
                let _ = p.set_resource_exception(id, start.add_days(rng.below(60) as i64).unwrap(), times(&mut rng));
            }
        }
    }
    let ids: Vec<TaskId> = p.tasks.iter().map(|t| t.id).collect();
    let bases: Vec<_> = p.calendar_names().map(|(id, _)| id).collect();
    for id in &ids {
        if rng.chance(15) {
            let (c, ignore) = (*rng.pick(&bases), rng.chance(50));
            p.set_task_calendar(*id, Some(c), ignore).unwrap();
        }
    }
    for _ in 0..rng.below(12) {
        if ids.is_empty() || people.is_empty() {
            break;
        }
        let (t, r) = (*rng.pick(&ids), *rng.pick(&people));
        let kind = p.resources.iter().find(|x| x.id == r).map(|x| x.kind).unwrap();
        let units = match kind {
            ResourceType::Work => Units::Work((rng.below(16) as u32) * 2_500),
            ResourceType::Material => Units::Fixed(rng.below(100_000) as i64),
            ResourceType::Cost => Units::Cost(rng.below(10_000_000) as i64),
        };
        if p.assign(t, r, Some(units)).is_ok() && rng.chance(25) {
            let _ = p.set_assignment_rate_table(t, r, rng.below(5) as u8);
            if rng.chance(25) {
                let _ = p.set_assignment_delay(t, r, Some(rng.below(2_000) as i64), Some(rng.below(3) as i64 * 240));
                p.set_assignment_notes(t, r, &text(&mut rng)).unwrap();
                let link = model::Hyperlink { text: "a & b".into(), address: "https://example.org/?x&y".into(), sub_address: "top".into() };
                p.set_assignment_hyperlink(t, r, &link).unwrap();
                let _ = p.set_overtime(t, r, rng.below(3_000) as i64);
            }
            if rng.chance(25) {
                let _ = p.set_contour(t, r, model::Contour::ALL[rng.below(8) as usize]);
            }
            if rng.chance(25)
                && let Ok(s) = model::schedule(&p)
                && let Some(from) = s.tasks.get(&t).map(|d| d.start)
            {
                for _ in 0..3 {
                    let day = from.add_days(rng.below(12) as i64).unwrap();
                    let Ok(s) = model::schedule(&p) else { break };
                    let _ = p.set_day_work(&s, t, r, day, rng.below(3) as i64 * 155);
                }
            }
        }
    }
    track(&mut p, &mut Lcg(seed ^ 0x7ac4));
    // And some work done, by day, of one resource or another.
    let mut rng = Lcg(seed ^ 0xda7e);
    for (t, r) in p.assignments.iter().map(|a| (a.task, a.resource)).collect::<Vec<_>>() {
        if rng.chance(20)
            && let Ok(s) = model::schedule(&p)
            && let Some(from) = s.tasks.get(&t).map(|d| d.start)
        {
            for i in 0..3 {
                let Ok(s) = model::schedule(&p) else { break };
                let before = p.clone();
                if p.set_day_actual_work(&s, t, r, from.add_days(i).unwrap(), rng.below(3) as i64 * 155).is_err() {
                    p = before;
                }
            }
        }
    }
    spend(&mut p, &mut Lcg(seed ^ 0xc057));
    // Work typed by day on a task that is split too, or waits part way, is evened out by a file,
    // whose report says so: `typed_days_on_a_split_task_are_said_to_be_evened`.
    for _ in 0..20 {
        let Ok(s) = model::schedule(&p) else { break };
        let split = |id| s.waits.contains_key(&id) || p.task(id).is_ok_and(|t| !t.splits.is_empty());
        // Nor does work since cut to a few minutes hold the days typed.
        let slight = |a: &model::Assignment| {
            let mut a = a.clone();
            a.settle_shape();
            a.shape.is_none()
        };
        let both: Vec<_> = p.assignments.iter().filter(|a| a.shape.is_some() && (split(a.task) || slight(a))).map(|a| (a.task, a.resource)).collect();
        if both.is_empty() {
            break;
        }
        for (t, r) in both {
            if p.set_contour(t, r, model::Contour::Flat).is_err() {
                p.unassign(t, r).unwrap();
            }
        }
        p.normalize_splits();
        p.normalize_progress();
    }
    // Shortened to what is done of it: not quite, as it has no finish.
    for t in p.tasks.iter_mut().filter(|t| t.actual_finish.is_none() && t.duration > 0 && t.actual_duration >= t.duration) {
        t.actual_duration = t.duration - 1;
    }
    // As an edit leaves it.
    let _ = p.settle_start();
    // A manual finish before the work resumes hides a split; a file can't hold it, and its export
    // report says so.
    let shown = model::schedule(&p).map(|s| s.segments).unwrap_or_default();
    p.tasks.iter_mut().filter(|t| !shown.contains_key(&t.id)).for_each(|t| t.splits.clear());
    p.normalize_splits();
    let _ = p.settle_start();
    // lean: a known fault, in the roadmap under M43; drop this with its fix.
    // Whose calendar a split is on can't be told from a file where the longest are a minute apart.
    let apart = |p: &Project, id| p.assignments_of(id).any(|a| p.task(id).is_ok_and(|t| (t.duration - a.offset() - a.duration) == 1));
    let near: Vec<TaskId> = p.tasks.iter().filter(|t| !t.splits.is_empty() && apart(&p, t.id)).map(|t| t.id).collect();
    if !near.is_empty() {
        p.remove_splits(&near).unwrap();
        let _ = p.settle_start();
    }
    // The time a day alone has is not said, as `task.setConstraint` has it.
    let calendar = p.calendar.clone();
    for t in &mut p.tasks {
        if let Some(ConstraintDate { date, minute: Some(minute) }) = t.constraint.at() {
            let start = !t.constraint.code().contains('F');
            t.constraint = Constraint::from_code(t.constraint.code(), Some(ConstraintDate::of(Moment { date, minute }, start, &calendar))).unwrap();
        }
    }
    let s = Session::new(p);
    Session::load_json(&s.save_json().unwrap()).unwrap()
}

/// Actual costs typed: on some complete tasks, or on any in a plan where they always are.
fn spend(p: &mut Project, rng: &mut Lcg) {
    if rng.chance(40) {
        let _ = p.set_actual_costs_by_hand(true);
        p.options.actual_costs.spread_cost = rng.chance(50);
        p.options.actual_costs.spread_percent = rng.chance(50);
    }
    let ids: Vec<TaskId> = p.tasks.iter().map(|t| t.id).collect();
    for id in ids {
        if rng.chance(30) {
            let _ = p.set_actual_cost(id, Some(rng.below(10_000_000) as i64));
        }
        let r = p.assignments_of(id).next().map(|a| a.resource);
        if let Some(r) = r.filter(|_| rng.chance(30)) {
            let _ = p.set_assignment_actual_cost(id, r, Some(rng.below(10_000_000) as i64));
        }
    }
    // Some of them by day.
    let all: Vec<_> = p.assignments.iter().map(|a| (a.task, a.resource)).collect();
    for (id, r) in all {
        if rng.chance(15)
            && let Ok(s) = model::schedule(p)
        {
            let day = s.tasks.get(&id).map_or(p.start, |t| t.start).add_days(rng.below(9) as i64).unwrap();
            let _ = p.set_day_actual_cost(&s, id, r, day, rng.below(1_000_000) as i64);
        }
    }
}

/// Tracking through the model's own edits, from its own generator so the rest of a seed's plan
/// stays as it was: a status date, Milestone marks, baselines in a few slots, and progress
/// entered as an owner would (% complete, actual dates and durations), some of it out of order.
fn track(p: &mut Project, rng: &mut Lcg) {
    if rng.chance(50) {
        p.status_date = p.start.add_days(rng.below(60) as i64);
    }
    let ids: Vec<TaskId> = p.tasks.iter().map(|t| t.id).collect();
    for &id in &ids {
        if rng.chance(20) {
            let _ = p.set_milestone(id, *rng.pick(&[Some(true), Some(false), None]));
        }
    }
    for _ in 0..rng.below(3) {
        let Ok(s) = schedule(p) else { return };
        let slot = rng.below(11) as u8;
        let saved = rng.chance(70).then(|| p.start.add_days(rng.below(30) as i64)).flatten();
        let some: Vec<TaskId> = ids.iter().copied().filter(|_| rng.chance(50)).collect();
        let scope = if rng.chance(50) || some.is_empty() { None } else { Some(some.as_slice()) };
        let _ = p.set_baseline(&s, slot, scope, saved);
    }
    for &id in &ids {
        if !rng.chance(40) {
            continue;
        }
        let Ok(s) = schedule(p) else { return };
        let Some(d) = s.tasks.get(&id).copied() else { continue };
        let later = |rng: &mut Lcg, m: Moment| Moment { date: m.date.add_days(rng.below(4) as i64).unwrap_or(m.date), minute: m.minute };
        let g = match rng.below(5) {
            0 => Progress { percent: Some(rng.below(101) as i64), ..Progress::default() },
            1 => Progress { actual_start: Some(later(rng, d.start_at)), percent: Some(rng.below(100) as i64), ..Progress::default() },
            2 => Progress { actual_duration: Some(rng.below(3_000) as i64), ..Progress::default() },
            3 => Progress { remaining_duration: Some(rng.below(3_000) as i64), actual_duration: Some(rng.below(600) as i64), ..Progress::default() },
            _ => Progress { actual_start: Some(d.start_at), actual_finish: Some(later(rng, d.finish_at)), ..Progress::default() },
        };
        let before = p.clone();
        if p.set_progress(id, &g).is_err() {
            *p = before;
        }
    }
}

/// A named exception of any recurrence, about the start.
pub fn exception(rng: &mut Lcg, start: Date) -> model::CalendarException {
    use model::{DayItem, Nth, Recurrence};
    let every = 1 + rng.below(3) as u32;
    let nth = *rng.pick(&[Nth::First, Nth::Second, Nth::Third, Nth::Fourth, Nth::Last]);
    let item = *rng.pick(&[DayItem::Day, DayItem::Weekday, DayItem::WeekendDay, DayItem::Sunday, DayItem::Monday, DayItem::Saturday]);
    let (month, day) = (1 + rng.below(12) as u32, 1 + rng.below(31) as u32);
    let mask = 1 + rng.below(127);
    let recurrence = match rng.below(7) {
        0 => Recurrence::Daily { every },
        1 => Recurrence::Weekly { every, days: std::array::from_fn(|i| mask & (1 << i) != 0), week_start: 6 },
        2 => Recurrence::MonthlyDay { every, day },
        3 => Recurrence::MonthlyNth { every, nth, item },
        4 => Recurrence::YearlyDay { month, day },
        5 => Recurrence::YearlyNth { month, nth, item },
        _ => Recurrence::default(),
    };
    let from = start.add_days(rng.signed(40)).unwrap();
    model::CalendarException {
        name: format!("Exception {}", rng.below(50)),
        start: from,
        finish: from.add_days(rng.below(500) as i64).unwrap(),
        occurrences: rng.chance(30).then(|| 1 + rng.below(9) as u32),
        recurrence,
        times: times(rng),
    }
}

/// Other base calendars, named exceptions and work weeks.
fn calendars(rng: &mut Lcg, p: &mut Project) {
    use model::NewCalendar;
    let start = p.start;
    for i in 0..rng.below(3) {
        let new = *rng.pick(&[NewCalendar::Standard, NewCalendar::AllHours, NewCalendar::NightShift, NewCalendar::CopyOf(p.calendar_id)]);
        p.add_calendar(&format!("Calendar {i}"), new).unwrap();
    }
    if rng.chance(20) {
        p.rename_calendar(p.calendar_id, "Site hours").unwrap();
    }
    let ids: Vec<model::CalendarId> = p.calendar_names().map(|(id, _)| id).collect();
    for id in ids {
        let exceptions: Vec<_> = (0..rng.below(3)).map(|_| exception(rng, start)).collect();
        let week = rng.chance(30).then(|| model::WorkWeek {
            name: "Summer".into(),
            start: start.add_days(3).unwrap(),
            finish: start.add_days(30).unwrap(),
            week: std::array::from_fn(|_| rng.chance(50).then(|| times(rng))),
        });
        let c = p.base_calendar_mut(id).unwrap();
        for e in exceptions {
            c.add_rule(e).unwrap();
        }
        c.set_work_weeks(week.into_iter().collect()).unwrap();
    }
}

/// A few custom fields with values, of any kind.
fn custom(rng: &mut Lcg, start: Date) -> model::FieldValues {
    use model::{CustomField, FieldKind, FieldValue as V};
    let all: Vec<CustomField> = CustomField::all().collect();
    (0..rng.below(6))
        .map(|_| {
            let f = *rng.pick(&all);
            let unit = *rng.pick(&[DurationUnit::Minutes, DurationUnit::Days, DurationUnit::Weeks, DurationUnit::ElapsedHours]);
            let v = match f.kind() {
                FieldKind::Text => V::Text("Ops <east> & \"west\" 😀".into()),
                FieldKind::Number => V::Number(rng.signed(1_000_000_000)),
                FieldKind::OutlineCode => V::Text(["Ops", "Ops.East & west", "Ops.North.3", "A"][rng.below(4) as usize].into()),
                FieldKind::Flag => V::Yes,
                FieldKind::Cost => V::Cost(rng.signed(1_000_000)),
                FieldKind::Duration => V::Duration(rng.below(100_000) as i64, unit),
                _ => V::Date(start.add_days(rng.signed(400)).unwrap()),
            };
            (f, v)
        })
        .collect()
}
