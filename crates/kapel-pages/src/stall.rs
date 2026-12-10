//! Why nothing moves, folded from the journal: held merges and what waits (R-124, R-041).

use kapel_journal::event::Recorded;
use kapel_journal::state::STATUS_KIND;
use kapel_link::{HeldMerges, Stall};
use kapel_model::UnitStatus;
use kapel_wire::inbox::waiting_from_events;
use serde_json::Value;
use std::collections::{BTreeMap, BTreeSet};

/// The files of the latest blocked merge of `project` since its latest merge of main or clean checkout.
fn held_files(events: &[Recorded], project: &str) -> Option<Vec<String>> {
    let mut failed = Vec::new();
    for event in events
        .iter()
        .rev()
        .map(Recorded::event)
        .filter(|e| e.project == project)
    {
        let data = event.data.as_ref();
        let new = data.map(|d| d["new"].clone());
        match event.kind.as_str() {
            "main_move_failed" => failed.push(new),
            "main_move_started" if failed.contains(&new) => {}
            "main_move_started" | "checkout_clean" => return None,
            "merge_blocked" => {
                if let Some(files) = data.and_then(|d| d["files"].as_array()) {
                    return Some(files.iter().filter_map(Value::as_str).map(str::to_owned).collect());
                }
            }
            _ => {}
        }
    }
    None
}

/// Why nothing moves; `None` while any unit runs, is at the gate or waits on the limiter, or nothing holds.
pub fn stall(events: &[Recorded]) -> Option<Stall> {
    let mut status = BTreeMap::new();
    for event in events.iter().map(Recorded::event).filter(|e| e.kind == STATUS_KIND) {
        let parsed = event
            .data
            .as_ref()
            .and_then(|d| serde_json::from_value(d["status"].clone()).ok());
        status.insert(
            (&event.project, event.unit.as_ref()),
            parsed.unwrap_or(UnitStatus::InList),
        );
    }
    let mut reasons = BTreeMap::new();
    for (at, event) in events
        .iter()
        .map(Recorded::event)
        .enumerate()
        .filter(|(_, e)| e.kind == "run_waits")
    {
        let reason = event.data.as_ref().and_then(|d| d["reason"].as_str());
        reasons.insert((&event.project, event.unit.as_ref()), (at, reason.unwrap_or_default()));
    }
    let mut counts: BTreeMap<&str, u32> = BTreeMap::new();
    for (key, state) in &status {
        // A unit without its own wait takes the project's (the device desk journals it without a unit).
        let latest = reasons.get(key).into_iter().chain(reasons.get(&(key.0, None))).max();
        match (state, latest) {
            (UnitStatus::Running | UnitStatus::AtGate, _) => return None,
            (UnitStatus::WaitsSlot, None | Some((_, "limiter busy"))) => return None,
            (UnitStatus::WaitsSlot, Some((_, reason))) => *counts.entry(reason).or_default() += 1,
            _ => {}
        }
    }
    let waits_slot = counts.values().sum();
    let slot_reasons: Vec<_> = counts.into_iter().map(|(r, n)| (r.to_owned(), n)).collect();
    let stuck = status.values().filter(|s| **s == UnitStatus::Stuck).count() as u32;
    let waits_owner = waiting_from_events(events)
        .iter()
        .filter(|i| i.waits_unit.is_some())
        .count() as u32;
    let projects: BTreeSet<_> = events.iter().map(|r| r.event().project.as_str()).collect();
    let held: Vec<_> = projects
        .into_iter()
        .filter_map(|p| {
            held_files(events, p).map(|files| HeldMerges {
                project: p.to_owned(),
                files,
            })
        })
        .filter(|h| !h.files.is_empty())
        .collect();
    let nothing = held.is_empty() && waits_owner == 0 && stuck == 0 && waits_slot == 0;
    (!nothing).then_some(Stall {
        held,
        waits_owner,
        stuck,
        waits_slot,
        slot_reasons,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use kapel_core::core::Core;
    use serde_json::json;

    type R = Result<(), Box<dyn std::error::Error>>;

    fn put(core: &mut Core, kind: &str, unit: Option<&str>, data: Value) -> R {
        let who = json!({"role": "program"});
        let event = json!({"seq": 0, "kind": kind, "project": "p", "who": who, "unit": unit, "data": data});
        core.record(serde_json::from_value(event)?)?;
        Ok(())
    }

    #[test]
    fn a_running_unit_gives_none_and_the_rest_is_counted_and_a_clean_checkout_drops_the_files() -> R {
        let dir = std::env::temp_dir().join(format!("kapel-pages-stall-{}", std::process::id()));
        std::fs::create_dir_all(&dir)?;
        let mut core = Core::open(&dir.join("j.jsonl"))?;
        put(&mut core, STATUS_KIND, Some("U-1"), json!({"status": "running"}))?;
        assert_eq!(stall(core.events_after(0)), None);
        put(&mut core, STATUS_KIND, Some("U-1"), json!({"status": "stuck"}))?;
        put(
            &mut core,
            "inbox_item_added",
            Some("U-2"),
            json!({"id": "i", "project": "p"}),
        )?;
        put(&mut core, "merge_blocked", None, json!({"files": ["a.rs", "b.rs"]}))?;
        for busy in ["running", "at_gate", "waits_slot"] {
            put(&mut core, STATUS_KIND, Some("U-3"), json!({"status": busy}))?;
            assert_eq!(stall(core.events_after(0)), None);
        }
        put(&mut core, STATUS_KIND, Some("U-3"), json!({"status": "done"}))?;
        let held = vec![HeldMerges {
            project: "p".into(),
            files: vec!["a.rs".into(), "b.rs".into()],
        }];
        let want = Stall {
            held,
            waits_owner: 1,
            stuck: 1,
            waits_slot: 0,
            slot_reasons: vec![],
        };
        assert_eq!(stall(core.events_after(0)), Some(want));
        put(&mut core, "checkout_clean", None, json!({}))?;
        let after = stall(core.events_after(0)).ok_or("no stall")?;
        assert_eq!((after.held, after.waits_owner, after.stuck), (vec![], 1, 1));
        drop(std::fs::remove_dir_all(&dir));
        Ok(())
    }

    #[test]
    fn units_waiting_for_a_slot_for_another_reason_than_the_limiter_are_named() -> R {
        let dir = std::env::temp_dir().join(format!("kapel-pages-stall-slot-{}", std::process::id()));
        std::fs::create_dir_all(&dir)?;
        let mut core = Core::open(&dir.join("j.jsonl"))?;
        for unit in ["U-1", "U-2"] {
            put(&mut core, STATUS_KIND, Some(unit), json!({"status": "waits_slot"}))?;
            put(&mut core, "run_waits", Some(unit), json!({"reason": "busy"}))?;
        }
        let want = Stall {
            held: vec![],
            waits_owner: 0,
            stuck: 0,
            waits_slot: 2,
            slot_reasons: vec![("busy".into(), 2)],
        };
        assert_eq!(stall(core.events_after(0)), Some(want));
        put(&mut core, "run_waits", Some("U-2"), json!({"reason": "limiter busy"}))?;
        assert_eq!(stall(core.events_after(0)), None);
        put(&mut core, "run_waits", Some("U-2"), json!({"reason": "busy"}))?;
        put(&mut core, STATUS_KIND, Some("U-3"), json!({"status": "running"}))?;
        assert_eq!(stall(core.events_after(0)), None);
        drop(std::fs::remove_dir_all(&dir));
        Ok(())
    }

    #[test]
    fn units_held_by_a_wait_of_the_project_are_named_by_that_reason() -> R {
        let dir = std::env::temp_dir().join(format!("kapel-pages-stall-line-{}", std::process::id()));
        std::fs::create_dir_all(&dir)?;
        let mut core = Core::open(&dir.join("j.jsonl"))?;
        for unit in ["U-1", "U-2"] {
            put(&mut core, STATUS_KIND, Some(unit), json!({"status": "waits_slot"}))?;
        }
        put(&mut core, "run_waits", None, json!({"reason": "busy"}))?;
        let want = Stall {
            held: vec![],
            waits_owner: 0,
            stuck: 0,
            waits_slot: 2,
            slot_reasons: vec![("busy".into(), 2)],
        };
        assert_eq!(stall(core.events_after(0)), Some(want));
        put(&mut core, "run_waits", None, json!({"reason": "limiter busy"}))?;
        assert_eq!(stall(core.events_after(0)), None);
        drop(std::fs::remove_dir_all(&dir));
        Ok(())
    }
}
