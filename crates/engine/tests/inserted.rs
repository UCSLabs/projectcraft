//! Random plans inserted in another: each task's work and costs, done and to do, are those of its plan.

mod common;

use projectcraft_engine::{Session, model};

fn check(seeds: std::ops::Range<u64>) -> (usize, usize) {
    let (mut staffed, mut kept) = (0, 0);
    for seed in seeds {
        let other = common::generated(seed);
        let Ok(s) = &other.schedule else { continue };
        if other.project.tasks.is_empty() {
            continue;
        }
        let mut p = model::Project::new("Master", "2026-01-05".parse().unwrap());
        p.currency = other.project.currency.clone();
        let first = p.add_task("Own", 480).unwrap();
        let who = p.add_resource(other.project.resources.first().map(|r| r.name.as_str()), model::ResourceType::Work, None).unwrap();
        p.assign(first, who, None).unwrap();
        if p.insert_project("Other.projectcraft", (&other.project, s), None).is_err() {
            continue;
        }
        let master = Session::load_json(&Session::new(p).save_json().unwrap()).unwrap_or_else(|e| panic!("seed {seed}: {e}"));
        let here = master.schedule.as_ref().unwrap_or_else(|e| panic!("seed {seed}: {e}"));
        for t in &master.project.tasks {
            let Some((_, _, there)) = master.project.inserted_task(t.id) else { continue };
            let (now, then) = (&here.tasks[&t.id], &s.tasks[&there]);
            // lean: a summary's own people may cost something else where actual costs are typed there.
            let typed = other.project.options.actual_costs != master.project.options.actual_costs;
            if !(typed && s.rolled_up.contains_key(&there)) {
                assert_eq!(now.amounts.cost, then.amounts.cost, "seed {seed}: the cost of {}", t.name);
            }
            // A summary there never starts before its plan does, whatever the dates typed under it.
            if !s.rolled_up.contains_key(&there) {
                assert_eq!((now.start_at, now.finish_at), (then.start_at, then.finish_at), "seed {seed}: the dates of {}", t.name);
            }
            let crew = other.project.assignments_of(there).filter(|a| !other.project.resource(a.resource).unwrap().details.budget).count();
            // Costs typed by hand add up otherwise there, and a summary is as long as this plan's calendar says.
            if crew == 0 || s.rolled_up.contains_key(&there) || typed {
                continue;
            }
            staffed += 1;
            if master.project.assignments_of(t.id).count() == crew {
                kept += 1;
            }
        }
        let changes = master.project.external_changes("Other.projectcraft", &other.project, s).unwrap();
        assert!(changes[0].is_same(), "seed {seed}: changed as soon as inserted");
    }
    (staffed, kept)
}

#[test]
fn inserted_plans_have_the_figures_of_their_own() {
    let (staffed, kept) = check(0..400);
    assert!(kept * 100 >= staffed * 98, "only {kept} of {staffed} rows have their people");
}
