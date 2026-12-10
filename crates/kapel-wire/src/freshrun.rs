//! A newer program build gives a unit stopped by a start refusal one fresh run (R-014, R-091).

use crate::base::draft_in;
use crate::inbox::{record_withdrawal, waiting_from_events};
use crate::status::{MoveRecordError, record_move_in};
use kapel_core::core::{Core, CoreError};
use kapel_journal::{Event, Recorded, State};
use kapel_model::{Role, UnitStatus};
use kapel_plan::MoveProof;
use serde_json::{Value, json};
use std::collections::{BTreeMap, BTreeSet};

/// The event kinds that stop a session of a unit.
const STOPS: [&str; 3] = ["session_result", "session_dropped", "session_start_rejected"];

/// The build a `core_started` event names; "" when it names none.
pub fn build_of(event: &Event) -> &str {
    let build = event.data.as_ref().and_then(|d| d.get("build"));
    build.and_then(Value::as_str).unwrap_or("")
}

/// The unit an event names, in its data or at top level.
fn unit_of(event: &Event) -> Option<&str> {
    let named = event.data.as_ref().and_then(|d| d.get("unit"));
    named.and_then(Value::as_str).or(event.unit.as_deref())
}

/// The stuck units of the project whose last stop was a start refusal under an older build than the latest
/// `core_started`, and that were not yet given a fresh run for that build, in unit order.
pub fn fresh_run_units(events: &[Recorded], project: &str) -> Vec<String> {
    let mut build = "";
    let mut stops = BTreeMap::new();
    let mut given = BTreeSet::new();
    for event in events.iter().map(Recorded::event) {
        if event.kind == "core_started" {
            build = build_of(event);
        } else if event.project != project {
            continue;
        } else if let (true, Some(unit)) = (STOPS.contains(&event.kind.as_str()), unit_of(event)) {
            stops.insert(unit, (event.kind == "session_start_rejected", build));
        } else if let (true, Some(unit)) = (event.kind == "unit_fresh_run", event.unit.as_deref()) {
            given.insert((unit, build_of(event)));
        }
    }
    let state = State::shared(events);
    let stuck = |unit: &&str| state.status_in(project, unit) == Some(UnitStatus::Stuck);
    let refused = stops.into_iter().filter(|(_, (rejected, _))| *rejected);
    let older = refused.filter(|(_, (_, at_stop))| !build.is_empty() && *at_stop != build);
    let fresh = older
        .map(|(unit, _)| unit)
        .filter(|unit| !given.contains(&(*unit, build)));
    fresh.filter(stuck).map(str::to_string).collect()
}

/// The program event that records the fresh run of the unit for the `build`.
pub fn fresh_run_event(project: &str, unit: &str, build: &str) -> Event {
    draft_in(
        project,
        "unit_fresh_run",
        Role::Program,
        Some(unit),
        json!({"build": build}),
    )
}

/// Gives each unit of `fresh_run_units` its fresh run: records it, moves the unit from Stuck back to the list and
/// withdraws the open center ask of the unit, in one batch per unit. Gives the units it applied.
pub fn apply_fresh_runs(core: &mut Core, project: &str) -> Result<Vec<String>, CoreError> {
    let events = core.events_after(0);
    let build = events.iter().map(Recorded::event).rfind(|e| e.kind == "core_started");
    let build = build.map(build_of).unwrap_or_default().to_string();
    let units = fresh_run_units(events, project);
    let proof = MoveProof {
        merged: false,
        full_run_green: false,
    };
    let mut plans = Vec::new();
    for unit in &units {
        let asked = events
            .iter()
            .map(Recorded::event)
            .filter(|e| e.kind == "center_decision");
        let asked = asked.filter(|e| e.project == project && e.unit.as_deref() == Some(unit));
        let asked: Vec<&str> = asked
            .filter_map(|e| e.data.as_ref()?.get("item_id")?.as_str())
            .collect();
        let open = waiting_from_events(events).into_iter();
        plans.push((
            unit,
            open.filter(|i| asked.contains(&i.id.as_str()))
                .map(|i| i.id)
                .collect::<Vec<_>>(),
        ));
    }
    for (unit, open) in plans {
        core.batch::<_, CoreError>(|core| {
            core.record(fresh_run_event(project, unit, &build))?;
            let moved = record_move_in(core, project, unit, UnitStatus::InList, Role::Program, &proof);
            moved.map_err(|e| match e {
                MoveRecordError::Core(e) => e,
                MoveRecordError::Move(e) => CoreError::JournalFault(format!("{e:?}")),
            })?;
            for id in &open {
                record_withdrawal(core, project, id, "the program changed; the unit was tried again")?;
            }
            Ok(())
        })?;
    }
    Ok(units)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::status::record_move_in;
    use crate::testdir::TestDir;
    use kapel_core::core::Core;
    use kapel_plan::MoveProof;

    type R<T = ()> = Result<T, Box<dyn std::error::Error>>;

    /// A journal where U-1 is stuck; `core_started` events and stops follow through `put`.
    fn stuck_journal(name: &str) -> R<(TestDir, Core)> {
        let dir = TestDir::new("freshrun", name)?;
        let mut core = Core::open(&dir.join("j.jsonl"))?;
        let proof = MoveProof {
            merged: false,
            full_run_green: false,
        };
        for to in [UnitStatus::InList, UnitStatus::Running, UnitStatus::Stuck] {
            record_move_in(&mut core, "p", "U-1", to, Role::Program, &proof).map_err(|e| format!("{e:?}"))?;
        }
        Ok((dir, core))
    }

    fn put(core: &mut Core, project: &str, kind: &str, data: Value) -> R {
        core.record(draft_in(project, kind, Role::Program, None, data))?;
        Ok(())
    }

    fn started(core: &mut Core, build: &str) -> R {
        put(core, "", "core_started", json!({"build": build}))
    }

    fn rejected(core: &mut Core) -> R {
        put(
            core,
            "p",
            "session_start_rejected",
            json!({"reason": "r", "unit": "U-1"}),
        )
    }

    fn fresh(core: &mut Core, build: &str) -> R {
        core.record(fresh_run_event("p", "U-1", build))?;
        Ok(())
    }

    fn found(core: &Core) -> Vec<String> {
        fresh_run_units(core.events_after(0), "p")
    }

    #[test]
    fn a_unit_stopped_before_a_rebuild_gets_a_fresh_run() -> R {
        let (_dir, mut core) = stuck_journal("rebuild")?;
        started(&mut core, "1")?;
        rejected(&mut core)?;
        assert!(found(&core).is_empty());
        started(&mut core, "2")?;
        assert_eq!(found(&core), ["U-1"]);
        Ok(())
    }

    #[test]
    fn the_same_build_or_no_build_gives_none() -> R {
        let (_dir, mut core) = stuck_journal("same")?;
        started(&mut core, "1")?;
        rejected(&mut core)?;
        started(&mut core, "1")?;
        assert!(found(&core).is_empty());
        started(&mut core, "")?;
        assert!(found(&core).is_empty());
        Ok(())
    }

    #[test]
    fn a_stop_that_was_not_a_start_refusal_gives_none() -> R {
        let (_dir, mut core) = stuck_journal("other-stop")?;
        started(&mut core, "1")?;
        put(&mut core, "p", "session_result", json!({"unit": "U-1"}))?;
        started(&mut core, "2")?;
        assert!(found(&core).is_empty());
        Ok(())
    }

    #[test]
    fn a_unit_already_given_the_run_for_the_build_gets_none() -> R {
        let (_dir, mut core) = stuck_journal("given")?;
        started(&mut core, "1")?;
        rejected(&mut core)?;
        started(&mut core, "2")?;
        fresh(&mut core, "2")?;
        assert!(found(&core).is_empty());
        Ok(())
    }

    #[test]
    fn a_second_refusal_on_the_same_build_waits_for_the_next_build() -> R {
        let (_dir, mut core) = stuck_journal("again")?;
        started(&mut core, "1")?;
        rejected(&mut core)?;
        started(&mut core, "2")?;
        fresh(&mut core, "2")?;
        rejected(&mut core)?;
        assert!(found(&core).is_empty());
        started(&mut core, "3")?;
        assert_eq!(found(&core), ["U-1"]);
        Ok(())
    }

    /// An open center ask of `unit` (inbox item `id`) and its decision.
    fn ask(core: &mut Core, unit: &str, id: &str) -> R {
        let data = json!({"outcome": "ask", "item_id": id});
        core.record(draft_in("p", "center_decision", Role::Center, Some(unit), data))?;
        let data = json!({"id": id, "project": "p", "kind": "center_question", "title": "t"});
        core.record(draft_in("p", "inbox_item_added", Role::Program, Some(unit), data))?;
        Ok(())
    }

    #[test]
    fn a_fresh_run_moves_the_unit_and_withdraws_its_ask_once() -> R {
        let (_dir, mut core) = stuck_journal("apply")?;
        started(&mut core, "1")?;
        rejected(&mut core)?;
        ask(&mut core, "U-1", "center-1")?;
        ask(&mut core, "U-2", "center-2")?;
        started(&mut core, "2")?;
        assert_eq!(apply_fresh_runs(&mut core, "p")?, ["U-1"]);
        let events = core.events_after(0);
        assert_eq!(State::shared(events).status_in("p", "U-1"), Some(UnitStatus::InList));
        let open = waiting_from_events(events);
        assert_eq!(open.iter().map(|i| i.id.as_str()).collect::<Vec<_>>(), ["center-2"]);
        let kinds = |k: &'static str| events.iter().map(Recorded::event).filter(move |e| e.kind == k);
        let fresh = kinds("unit_fresh_run").next().and_then(|e| e.data.clone());
        assert_eq!(fresh, Some(json!({"build": "2"})));
        let reason = kinds("inbox_item_withdrawn").filter_map(|e| e.data.as_ref()?.get("reason")?.as_str());
        assert_eq!(
            reason.collect::<Vec<_>>(),
            ["the program changed; the unit was tried again"]
        );
        let count = events.len();
        assert!(apply_fresh_runs(&mut core, "p")?.is_empty());
        assert_eq!(core.events_after(0).len(), count);
        Ok(())
    }
}
