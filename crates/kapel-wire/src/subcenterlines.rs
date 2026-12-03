//! Lines of a sub-center's item: the live sub-center a unit's line and its sessions are bound to, up to its cap (R-016).

use kapel_journal::{Event, Recorded};
use kapel_plan::PlanFile;
use kapel_sessions::{Registry, SessionState};
use serde_json::Value;

/// The sub-center a new line of the unit is bound to: the live one of its item, while its lines are under its cap.
pub(crate) fn line_owner(events: &[Recorded], project: &str, plan: &PlanFile, unit: &str) -> Option<String> {
    let (owner, cap) = item_owner(events, project, plan, unit)?;
    let started = lines(events, project).filter(|(_, by)| *by == owner).count();
    (u64::try_from(started).ok()? < cap).then_some(owner)
}

/// The sub-center a reviewer of the unit is bound to: the live one of its item, if the unit's latest line is its own.
pub(crate) fn review_owner(events: &[Recorded], project: &str, plan: &PlanFile, unit: &str) -> Option<String> {
    let (owner, _) = item_owner(events, project, plan, unit)?;
    let latest = lines(events, project).filter(|(e, _)| e.unit.as_deref() == Some(unit));
    let (_, by) = latest.last()?;
    (by == owner).then_some(owner)
}

/// The number and line cap of the project's sub-center that owns the unit's item and whose session has not ended.
fn item_owner(events: &[Recorded], project: &str, plan: &PlanFile, unit: &str) -> Option<(String, u64)> {
    let item = &plan.units.iter().find(|u| u.id == unit)?.item;
    let registry = Registry::from_events(events);
    let all = events.iter().map(Recorded::event);
    all.filter(|e| e.kind == "subcenter_scope" && e.project == project)
        .filter_map(|e| e.data.as_ref())
        .filter(|data| {
            let items = data.get("items").and_then(Value::as_array);
            items.is_some_and(|items| items.iter().any(|i| i.as_str() == Some(item)))
        })
        .filter_map(|data| Some((data.get("owner")?.as_str()?, data.get("line_cap")?.as_u64()?)))
        .find(|(owner, _)| {
            let state = registry.get(owner).and_then(|entry| entry.state);
            !state.is_some_and(SessionState::is_terminal)
        })
        .map(|(owner, cap)| (owner.to_string(), cap))
}

/// The project's line starts in journal order, each with the session that started it.
fn lines<'a>(events: &'a [Recorded], project: &'a str) -> impl Iterator<Item = (&'a Event, &'a str)> {
    let all = events.iter().map(Recorded::event);
    all.filter(move |e| e.kind == "active_started" && e.project == project)
        .filter_map(|e| {
            let data = e.data.as_ref()?;
            let line = data.get("kind")?.as_str()? == "line";
            let by = data.get("started_by")?.as_str()?;
            line.then_some((e, by))
        })
}

#[cfg(test)]
mod tests {
    use crate::active::active_now;
    use crate::base::draft_in;
    use crate::linestart::{Executor, start_line};
    use crate::session::registry_of;
    use crate::sessionexec::SessionExecutor;
    use crate::sessionexec::tests::StandIn;
    use crate::status::record_move_in;
    use crate::testdir::TestDir;
    use kapel_core::core::Core;
    use kapel_env::coderules::CodeRules;
    use kapel_model::{Role, UnitStatus};
    use kapel_plan::{MoveProof, parse_plan};
    use serde_json::json;

    #[test]
    fn lines_and_reviewers_of_two_items_sit_under_their_subcenters_up_to_the_cap()
    -> Result<(), Box<dyn std::error::Error>> {
        let dir = TestDir::new("subcenterlines", "two")?;
        let mut core = Core::open(&dir.join("j.jsonl"))?;
        let mut text = String::from("wave = 1\n");
        for n in 1..=2 {
            text += &format!("[[item]]\nid = \"P-{n}\"\ntitle = \"t\"\nparent = [\"R-1\"]\nwave = 1\n");
        }
        for (unit, item) in [("U-1", "P-1"), ("U-2", "P-2"), ("U-3", "P-1"), ("U-4", "P-2")] {
            text += &format!("[[unit]]\nid = \"{unit}\"\nitem = \"{item}\"\n");
            text += "title = \"t\"\nfiles = []\nsize = 1\nwhat = \"w\"\n";
        }
        let plan = parse_plan(&text).map_err(|e| format!("{e:?}"))?;
        for (owner, item, cap) in [("C-1", "P-1", 1), ("C-2", "P-2", 2)] {
            let data = json!({"owner": owner, "items": [item], "areas": [], "line_cap": cap});
            core.record(draft_in("p", "subcenter_scope", Role::Program, None, data))?;
        }
        let rules = CodeRules::new(Vec::new()).map_err(|e| format!("{e:?}"))?;
        // An executor whose harness asks for the session `number`.
        let executor = |number: &str| {
            let harness = StandIn {
                folder: dir.to_string_lossy().into_owned(),
                number: number.into(),
                launched: Vec::new(),
                write_roots: 0,
                gifts: Vec::new(),
            };
            SessionExecutor::new(harness, "p".into(), plan.clone(), rules.clone(), None)
        };
        let proof = MoveProof {
            merged: false,
            full_run_green: false,
        };
        for (unit, number) in [("U-1", "E-1"), ("U-2", "E-2"), ("U-3", "E-3"), ("U-4", "E-4")] {
            for to in [UnitStatus::InList, UnitStatus::Running] {
                record_move_in(&mut core, "p", unit, to, Role::Program, &proof).map_err(|e| format!("{e:?}"))?;
            }
            start_line(&mut core, "p", &mut executor(number), unit).map_err(|e| format!("{e:?}"))?;
        }
        let lines: Vec<_> = active_now(core.events_after(0))
            .into_iter()
            .map(|a| a.started_by)
            .collect();
        assert_eq!(lines, ["C-1", "C-2", "E-3", "C-2"]);
        let registry = registry_of(&core);
        let sessions = ["E-1", "E-2", "E-3", "E-4"].map(|number| registry.started_by(number));
        assert_eq!(sessions, [Some("C-1"), Some("C-2"), None, Some("C-2")]);
        for (unit, want) in [("U-1", Some("C-1")), ("U-2", Some("C-2")), ("U-3", None)] {
            let data = json!({"unit": unit, "commit": "c1"});
            core.record(draft_in("p", "result_handed_in", Role::Executor, Some(unit), data))?;
            let reviewed = executor("E-9").review(unit, core.events_after(0)).ok_or("no reviews")?;
            let record = reviewed.map_err(|refused| refused.reason)?;
            assert_eq!(record.started_by.as_deref(), want, "{unit}");
        }
        Ok(())
    }
}
