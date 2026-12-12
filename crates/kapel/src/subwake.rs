//! The wake of a waiting sub-center before its prompt cache expires, or its end for a fresh one (R-091).

use std::collections::{HashMap, HashSet};

use kapel_core::core::Core;
use kapel_journal::{Event, Recorded};
use kapel_metrics::kind::{CONTEXT_USE, TOKENS_USED};
use kapel_model::UnitStatus;
use kapel_plan::PlanFile;
use kapel_sessions::WaitDecision;
use kapel_wire::scopequeue::live_subcenters_in;
use kapel_wire::settingslog::settings_from_iter;
use kapel_wire::waker::decide_for_session;
use serde_json::{Value, json};

/// The reason of the report of a sub-center ended for a fresh one.
pub(crate) const CACHE: &str = "cache";
/// The reason of the report of a sub-center with no unit of its scope that can move.
pub(crate) const IDLE: &str = "idle";
const REPORT: &str = "subcenter_report";
const KEEP_ALIVE: &str = "Keep-alive: there is nothing to do now; answer with the one word: waiting.";
/// The cost of a fresh start, in wakes, while the journal has no tokens to tell it.
const UNKNOWN_FRESH_COST: f64 = 2.0;

/// The plan with only the units that can still move: not done, dropped, stuck or waiting for an answer.
pub(crate) fn movable_plan(core: &Core, project: &str, plan: &PlanFile) -> PlanFile {
    let units = core.units().into_iter().filter(|u| u.project == project);
    let fixed: HashSet<String> = units
        .filter(|u| {
            let finished = [UnitStatus::Done, UnitStatus::Merged, UnitStatus::Dropped];
            let blocked = [UnitStatus::Stuck, UnitStatus::WaitsAnswer];
            u.status.is_some_and(|s| finished.contains(&s) || blocked.contains(&s))
        })
        .map(|u| u.id)
        .collect();
    let mut plan = plan.clone();
    plan.units.retain(|unit| !fixed.contains(&unit.id));
    plan
}

/// Decides for each live sub-center of `waiting`, whose value is when its wait was first seen: a wake sends the
/// keep-alive unless no unit of its scope can move, then it ends with its report; an end records its report. Either
/// takes it out of `waiting`.
pub(crate) fn sweep(
    core: &mut Core,
    project: &str,
    plan: &PlanFile,
    waiting: &mut HashMap<String, Option<u64>>,
    now_secs: u64,
    mut send: impl FnMut(&str, &str),
) -> Result<(), String> {
    let events = core.events_of(project);
    let settings = settings_from_iter(events.iter().copied(), project).map_err(|e| e.to_string())?;
    let live = live_subcenters_in(core, events.iter().copied(), project);
    let ttl = settings.get("cache_ttl_secs").unwrap_or(3600);
    for number in live {
        let Some(since) = waiting.get_mut(&number) else {
            continue;
        };
        let idle = now_secs.saturating_sub(*since.get_or_insert(now_secs));
        let fresh = fresh_cost(core.events_of(project).into_iter(), &number);
        let decision = decide_for_session(core, &settings, &number, idle, ttl, None, 1.0, fresh);
        match decision.map_err(|e| e.to_string())? {
            WaitDecision::KeepWaiting => continue,
            WaitDecision::WakeNow => {
                let items = scope_items(core.events_of(project).into_iter(), &number);
                let movable = movable_plan(core, project, plan);
                let own = |items: &Vec<Value>| movable.units.iter().any(|u| items.contains(&json!(u.item)));
                if items.as_array().is_some_and(|items| !items.is_empty() && !own(items)) {
                    report(core, project, &number, IDLE)?
                } else {
                    send(&number, KEEP_ALIVE)
                }
            }
            WaitDecision::EndAndStartFresh => report(core, project, &number, CACHE)?,
        }
        waiting.remove(&number);
    }
    Ok(())
}

/// The cost of a fresh start in wakes: the tokens of the session's first turn over the context a wake reads again.
fn fresh_cost<'a>(events: impl DoubleEndedIterator<Item = &'a Recorded> + Clone, number: &str) -> f64 {
    let own = || {
        let all = events.clone().map(Recorded::event);
        all.filter(|e| e.who.session.as_deref() == Some(number))
    };
    let value = |e: &Event, key: &str| e.data.as_ref()?.get(key)?.as_u64();
    let start = own().find(|e| e.kind == TOKENS_USED);
    let start = start.and_then(|e| value(e, "tokens"));
    let context = own().rfind(|e| e.kind == CONTEXT_USE);
    let context = context.and_then(|e| value(e, "used"));
    match (start, context) {
        (Some(start), Some(context)) if context > 0 => start as f64 / context as f64,
        _ => UNKNOWN_FRESH_COST,
    }
}

/// The items of the scope of the sub-center, null when the journal has none.
pub(crate) fn scope_items<'a>(events: impl Iterator<Item = &'a Recorded>, number: &str) -> Value {
    let scopes = events.map(Recorded::event);
    let mut own = scopes
        .filter(|e| e.kind == "subcenter_scope")
        .filter_map(|e| e.data.as_ref());
    let items = own.find(|data| data["owner"] == number);
    items.map_or(Value::Null, |data| data["items"].clone())
}

/// Records the report of the sub-center with the reason.
pub(crate) fn report(core: &mut Core, project: &str, number: &str, reason: &str) -> Result<(), String> {
    let items = scope_items(core.events_of(project).into_iter(), number);
    let mut event = crate::recover::program_event(project, REPORT, None);
    event.data = Some(json!({"session": number, "items": items, "reason": reason}));
    core.record(event).map(drop).map_err(|e| e.to_string())
}

/// The live sub-centers with a report of reason cache or idle: they are still to be closed.
pub(crate) fn cached(core: &Core, project: &str) -> Vec<String> {
    cached_in(core, core.events_after(0), project)
}

/// The same for events given one by one, such as the project's events from the index.
pub(crate) fn cached_in<'a>(
    core: &Core,
    events: impl IntoIterator<Item = &'a Recorded> + Clone,
    project: &str,
) -> Vec<String> {
    let reports = events.clone().into_iter().map(Recorded::event);
    let reports = reports.filter(|e| e.kind == REPORT && e.project == project);
    let data = reports.filter_map(|e| e.data.as_ref());
    let named: HashSet<&str> = data
        .filter(|d| d["reason"] == CACHE || d["reason"] == IDLE)
        .filter_map(|d| d["session"].as_str())
        .collect();
    let mut live = live_subcenters_in(core, events, project);
    live.retain(|number| named.contains(number.as_str()));
    live
}

#[cfg(test)]
mod tests {
    use super::*;
    use kapel_model::Role;
    use kapel_plan::{MoveProof, UsageReading, parse_plan};
    use kapel_wire::scopequeue::next_scope;

    /// A plan of the item P-1 with its unit U-1.
    fn plan_p1() -> Result<PlanFile, String> {
        let text = "wave = 1\n[[item]]\nid = \"P-1\"\ntitle = \"t\"\nwave = 1\n[[unit]]\nid = \"U-1\"\n";
        let rest = "item = \"P-1\"\ntitle = \"t\"\nfiles = []\nsize = 1\nwhat = \"w\"\n";
        parse_plan(&(text.to_string() + rest)).map_err(|e| format!("{e:?}"))
    }

    /// A project `p` with a plan of the item P-1 and its unit U-1, and a sub-center S-1 of that item.
    fn waiting(name: &str, to: Option<UnitStatus>) -> Result<(crate::testdir::TestDir, Core, PlanFile), String> {
        let dir = crate::testdir::TestDir::new("subwake", name).map_err(|e| e.to_string())?;
        let mut core = Core::open(&dir.join("j.jsonl")).map_err(|e| e.to_string())?;
        let plan = plan_p1()?;
        kapel_wire::pick::enlist(&mut core, "p", &plan).map_err(|e| format!("{e:?}"))?;
        let proof = MoveProof {
            merged: false,
            full_run_green: false,
        };
        for status in [UnitStatus::Running, UnitStatus::Stuck]
            .into_iter()
            .take(to.map_or(0, |s| 1 + usize::from(s == UnitStatus::Stuck)))
        {
            let moved = kapel_wire::status::record_move_in(&mut core, "p", "U-1", status, Role::Program, &proof);
            moved.map_err(|e| format!("{e:?}"))?;
        }
        let mut scope = crate::recover::program_event("p", "subcenter_scope", None);
        scope.data = Some(json!({"owner": "S-1", "items": ["P-1"], "areas": []}));
        core.record(scope).map_err(|e| e.to_string())?;
        Ok((dir, core, plan))
    }

    #[test]
    fn a_subcenter_with_only_a_stuck_unit_ends_idle_at_the_wake_time_and_starts_again_when_it_moves()
    -> Result<(), String> {
        let (_dir, mut core, plan) = waiting("idle", Some(UnitStatus::Stuck))?;
        let mut waiting = HashMap::from([("S-1".to_string(), None)]);
        let mut sent = 0;
        for now in [1000, 4300] {
            sweep(&mut core, "p", &plan, &mut waiting, now, |_, _| sent += 1)?;
        }
        assert_eq!(sent, 0);
        assert_eq!(cached(&core, "p"), ["S-1"]);
        let reports = core
            .events_after(0)
            .iter()
            .map(Recorded::event)
            .filter(|e| e.kind == REPORT);
        assert_eq!(
            reports
                .filter_map(|e| e.data.as_ref())
                .filter(|d| d["reason"] == IDLE)
                .count(),
            1
        );
        let (settings, low) = (
            kapel_metrics::settings::Settings::default(),
            UsageReading { percent: 10 },
        );
        let next =
            |core: &Core| next_scope(core, "p", &movable_plan(core, "p", &plan), &settings, low).map(|a| a.items);
        assert_eq!(next(&core), None);
        let proof = MoveProof {
            merged: false,
            full_run_green: false,
        };
        kapel_wire::status::record_move_in(&mut core, "p", "U-1", UnitStatus::InList, Role::Program, &proof)
            .map_err(|e| format!("{e:?}"))?;
        assert_eq!(next(&core), Some(vec!["P-1".to_string()]));
        Ok(())
    }

    #[test]
    fn a_subcenter_with_a_running_or_listed_unit_is_woken() -> Result<(), String> {
        for (name, to) in [("listed", None), ("running", Some(UnitStatus::Running))] {
            let (_dir, mut core, plan) = waiting(name, to)?;
            let mut waiting = HashMap::from([("S-1".to_string(), None)]);
            let mut sent = 0;
            for now in [1000, 4300] {
                sweep(&mut core, "p", &plan, &mut waiting, now, |_, _| sent += 1)?;
            }
            assert_eq!((sent, cached(&core, "p").len()), (1, 0), "{name}");
        }
        Ok(())
    }

    #[test]
    fn a_waiting_subcenter_is_woken_only_at_the_ttl_less_the_margin() -> Result<(), Box<dyn std::error::Error>> {
        let dir = crate::testdir::TestDir::new("subwake", "due")?;
        let mut core = Core::open(&dir.join("j.jsonl"))?;
        let mut scope = crate::recover::program_event("p", "subcenter_scope", None);
        scope.data = Some(json!({"owner": "S-1", "items": ["P-1"], "areas": []}));
        core.record(scope)?;
        let plan = plan_p1()?;
        let mut waiting = HashMap::from([("S-1".to_string(), None)]);
        let mut sent = Vec::new();
        // The default cache lives 3600 seconds and the margin is 300.
        for (now, wakes) in [(1000, 0), (4299, 0), (4300, 1), (9000, 1)] {
            let send = |number: &str, text: &str| sent.push((number.to_string(), text.to_string()));
            sweep(&mut core, "p", &plan, &mut waiting, now, send)?;
            assert_eq!(sent.len(), wakes, "{now}");
        }
        assert_eq!(sent, [("S-1".to_string(), KEEP_ALIVE.to_string())]);
        assert!(cached(&core, "p").is_empty());
        Ok(())
    }

    #[test]
    fn only_a_live_subcenter_with_a_cache_report_is_cached() -> Result<(), Box<dyn std::error::Error>> {
        let dir = crate::testdir::TestDir::new("subwake", "cached")?;
        let mut core = Core::open(&dir.join("j.jsonl"))?;
        for owner in ["S-1", "S-2"] {
            let mut scope = crate::recover::program_event("p", "subcenter_scope", None);
            scope.data = Some(json!({"owner": owner, "items": ["P-1"], "areas": []}));
            core.record(scope)?;
        }
        for (session, reason) in [("S-1", "done"), ("S-2", CACHE)] {
            let mut event = crate::recover::program_event("p", REPORT, None);
            event.data = Some(json!({"session": session, "items": [], "reason": reason}));
            core.record(event)?;
        }
        assert_eq!(cached(&core, "p"), ["S-2"]);
        Ok(())
    }

    #[test]
    fn the_sweep_does_not_see_the_subcenter_events_of_another_project() -> Result<(), Box<dyn std::error::Error>> {
        let dir = crate::testdir::TestDir::new("subwake", "other")?;
        let mut core = Core::open(&dir.join("j.jsonl"))?;
        for (project, owner) in [("p", "S-1"), ("q", "S-2")] {
            let mut scope = crate::recover::program_event(project, "subcenter_scope", None);
            scope.data = Some(json!({"owner": owner, "items": ["P-1"], "areas": []}));
            core.record(scope)?;
        }
        let plan = plan_p1()?;
        let mut waiting = HashMap::from([("S-1".to_string(), None), ("S-2".to_string(), None)]);
        let mut sent = Vec::new();
        for now in [1000, 4300] {
            let send = |number: &str, _: &str| sent.push(number.to_string());
            sweep(&mut core, "p", &plan, &mut waiting, now, send)?;
        }
        assert_eq!(sent, ["S-1"]);
        assert!(waiting.contains_key("S-2"));
        Ok(())
    }
}
