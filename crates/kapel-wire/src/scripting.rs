//! A repeated answer of the center becomes a plan item to script it (R-091, R-090).

use crate::base::draft_in;
use crate::plan::plan_change_event;
use crate::settingslog::{SettingsLogError, settings_from_events};
use kapel_core::core::{Core, CoreError};
use kapel_journal::Recorded;
use kapel_model::Role;
use serde_json::json;

const ITEM_ADDED: &str = "plan_item_added";
const FROM_THE_WORK: &[&str] = &[
    "question",
    "unclear",
    "stuck",
    "run_failed",
    "rolled_back",
    "merge_blocked",
];

/// After an accepted decision on a case the project's work raised: once the latest pair of case kind and outcome has been
/// decided `script_after_repeats` times, records one plan item to script it, as the program.
pub fn after_decision(core: &mut Core, project: &str) -> Result<(), SettingsLogError> {
    let events = core.events_after(0);
    let ours = || events.iter().map(Recorded::event).filter(|e| e.project == project);
    let mut pairs = ours()
        .filter(|e| e.kind == "center_decision")
        .filter_map(|e| e.data.as_ref())
        .map(|d| (d["case"].as_str(), d["outcome"].as_str()));
    let Some(latest @ (Some(case), Some(outcome))) = pairs.next_back() else {
        return Ok(());
    };
    if !FROM_THE_WORK.contains(&case) {
        return Ok(());
    }
    let count = 1 + pairs.filter(|pair| *pair == latest).count() as u64;
    let settings = settings_from_events(events, project)?;
    let due = settings.get("script_after_repeats").is_some_and(|n| count >= n);
    let title = format!("make into a script: {outcome} for {case}");
    let known = ours().any(|e| e.kind == ITEM_ADDED && e.data.as_ref().is_some_and(|d| d["title"] == title.as_str()));
    if !due || known {
        return Ok(());
    }
    core.batch(|core| {
        let id = format!("script-{}", core.next_seq()?);
        let parent = ["kapel:R-090".to_string()];
        let data = json!({"id": id, "title": title, "parent": parent, "source": "script"});
        core.record(draft_in(project, ITEM_ADDED, Role::Program, None, data))?;
        core.record(plan_change_event(project, "added", &id, &parent, Role::Program))?;
        Ok::<_, CoreError>(())
    })?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::buildloop::Signal;
    use crate::centercase::{Case, CaseKind};
    use crate::centerreply::{Reply, handle_answer};
    use crate::status::record_move_in;
    use crate::testdir::TestDir;
    use kapel_model::UnitStatus::{InList, Running};
    use kapel_plan::{MoveProof, parse_plan};

    type R<T = ()> = Result<T, Box<dyn std::error::Error>>;

    #[test]
    fn four_composes_of_an_uncomposed_plan_and_other_routine_steps_add_no_item() -> R {
        let dir = TestDir::new("scripting", "routine")?;
        let mut core = Core::open(&dir.join("j.jsonl"))?;
        for (case, outcome) in [("uncomposed", "compose"), ("safety_net", "compose"), ("edit", "rework")] {
            for _ in 0..4 {
                let data = json!({"case": case, "outcome": outcome});
                core.record(draft_in("web", "center_decision", Role::Center, None, data))?;
                after_decision(&mut core, "web")?;
            }
        }
        let mut events = core.events_after(0).iter().map(Recorded::event);
        assert!(events.all(|e| e.kind != ITEM_ADDED));
        Ok(())
    }

    #[test]
    fn the_third_identical_rework_makes_one_item_and_a_fourth_none() -> R {
        let dir = TestDir::new("scripting", "third")?;
        let mut core = Core::open(&dir.join("j.jsonl"))?;
        let proof = MoveProof {
            merged: false,
            full_run_green: false,
        };
        for to in [InList, Running] {
            record_move_in(&mut core, "web", "U-1", to, Role::Program, &proof).map_err(|e| format!("{e:?}"))?;
        }
        let plan = parse_plan("wave=1").map_err(|e| format!("{e:?}"))?;
        let text = "DECISION: rework\n{\"note\": \"again\"}";
        for (seq, items) in [(1, 0), (2, 0), (3, 1), (4, 1)] {
            let case = Case {
                unit: "U-1".into(),
                kind: CaseKind::RunFailed,
                seq,
            };
            let got = handle_answer(&mut core, "web", &plan, "s-1", &case, false, false, text);
            assert_eq!(got, Reply::Done(vec![Signal::Rework { unit: "U-1".into() }]));
            let events = core.events_after(0).iter().map(Recorded::event);
            let added: Vec<_> = events.filter(|e| e.kind == ITEM_ADDED).collect();
            assert_eq!(added.len(), items, "after decision {seq}");
        }
        let mut events = core.events_after(0).iter().map(Recorded::event);
        let item = events.find(|e| e.kind == ITEM_ADDED).ok_or("no item")?;
        let id = format!("script-{}", item.seq);
        let title = "make into a script: rework for run_failed";
        let want = json!({"id": id, "title": title, "parent": ["kapel:R-090"], "source": "script"});
        assert_eq!((item.who.role, item.data.as_ref()), (Role::Program, Some(&want)));
        let change = events.next().ok_or("no plan change")?;
        assert_eq!((change.kind.as_str(), change.who.role), ("plan_change", Role::Program));
        assert_eq!(change.unit.as_deref(), Some(id.as_str()));
        Ok(())
    }
}
