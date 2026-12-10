//! The owner's item for a held case that the center gave up three times (R-014, R-017).

use crate::centercase::{CaseKind, exhausted_cases};
use crate::inbox::record_item;
use kapel_core::core::{Core, CoreError};
use kapel_plan::PlanFile;
use kapel_word::{InboxItem, InboxKind};

/// Records one inbox item for each exhausted case whose item was never recorded; gives how many it recorded.
pub fn record_exhausted_items(core: &mut Core, project: &str, plan: &PlanFile) -> Result<usize, CoreError> {
    let mut recorded = 0;
    for case in exhausted_cases(core.events_after(0), project, plan) {
        let id = format!("held-{project}-{}-given-up", case.seq);
        let known = core.events_after(0).iter().map(|r| r.event()).any(|e| {
            e.kind == "inbox_item_added" && e.project == project && e.data.as_ref().is_some_and(|d| d["id"] == id)
        });
        if known {
            continue;
        }
        let title = format!(
            "The center gave up the {} case of {} three times",
            case.kind.name(),
            case.unit
        );
        let mut item = InboxItem::new(&id, project, InboxKind::CenterQuestion, &title, &case.unit)
            .map_err(|e| CoreError::JournalFault(format!("{e:?}")))?;
        item.options = match case.kind {
            CaseKind::GiveOutRefused | CaseKind::Stuck | CaseKind::Answered | CaseKind::Unclear => {
                ["cut it finer", "defer it", "answer and run it again"].as_slice()
            }
            _ => ["add the safety-net test", "defer the unit"].as_slice(),
        }
        .iter()
        .map(|o| o.to_string())
        .collect();
        if matches!(case.kind, CaseKind::Stuck | CaseKind::Answered | CaseKind::Unclear) {
            item.waits_unit = Some(case.unit.clone());
        }
        record_item(core, &item)?;
        recorded += 1;
    }
    Ok(recorded)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::base::draft_in;
    use crate::centercase::open_cases;
    use crate::inbox::waiting_from_events;
    use crate::safetyheld::SAFETY_NET_HELD;
    use crate::status::record_move_in;
    use crate::testdir::TestDir;
    use kapel_model::{Role, UnitStatus};
    use serde_json::json;

    #[test]
    fn a_case_given_up_three_times_gets_one_item_for_good() -> Result<(), Box<dyn std::error::Error>> {
        let dir = TestDir::new("centerheld", "three")?;
        let mut core = Core::open(&dir.join("j.jsonl"))?;
        let plan = kapel_plan::parse_plan("wave=1\n").map_err(|e| format!("{e:?}"))?;
        let held = draft_in(
            "p",
            SAFETY_NET_HELD,
            Role::Program,
            Some("U-1"),
            json!({"spot": "a.rs"}),
        );
        let seq = core.record(held)?.event().seq;
        for given_up in 0..3 {
            assert_eq!(record_exhausted_items(&mut core, "p", &plan)?, 0, "{given_up}");
            let mut event = draft_in("p", "center_gave_up", Role::Program, Some("a.rs"), json!({}));
            event.cause = Some(seq);
            core.record(event)?;
        }
        assert_eq!(record_exhausted_items(&mut core, "p", &plan)?, 1);
        assert_eq!(record_exhausted_items(&mut core, "p", &plan)?, 0);
        let items: Vec<_> = core
            .events_after(0)
            .iter()
            .filter(|r| r.event().kind == "inbox_item_added")
            .collect();
        let data = items.first().and_then(|r| r.event().data.clone()).ok_or("no item")?;
        assert_eq!(
            (items.len(), &data["id"]),
            (1, &json!(format!("held-p-{seq}-given-up")))
        );
        assert_eq!(data["subject"], "a.rs");
        Ok(())
    }

    #[test]
    fn an_answered_case_given_up_three_times_gets_an_item_whose_answer_opens_a_new_case()
    -> Result<(), Box<dyn std::error::Error>> {
        let dir = TestDir::new("centerheld", "answered")?;
        let mut core = Core::open(&dir.join("j.jsonl"))?;
        let text = "wave=1\nunit=[{id='U-1',item='P',title='t',what='w',files=[],size=1,check='cargo test'}]";
        let plan = kapel_plan::parse_plan(text).map_err(|e| format!("{e:?}"))?;
        let proof = kapel_plan::MoveProof {
            merged: false,
            full_run_green: false,
        };
        for to in [UnitStatus::InList, UnitStatus::Running, UnitStatus::WaitsAnswer] {
            record_move_in(&mut core, "p", "U-1", to, Role::Program, &proof).map_err(|e| format!("{e:?}"))?;
        }
        core.record(draft_in(
            "p",
            "center_decision",
            Role::Program,
            Some("U-1"),
            json!({"outcome": "ask"}),
        ))?;
        let release = json!({"unit_to_release": "U-1"});
        let answer = core.record(draft_in("p", "inbox_item_answered", Role::Program, None, release))?;
        let answer = answer.event().seq;
        for _ in 0..3 {
            assert_eq!(open_cases(core.events_after(0), "p", &plan).len(), 1);
            let mut event = draft_in("p", "center_gave_up", Role::Program, Some("U-1"), json!({}));
            event.cause = Some(answer);
            core.record(event)?;
        }
        assert!(open_cases(core.events_after(0), "p", &plan).is_empty());
        assert_eq!(record_exhausted_items(&mut core, "p", &plan)?, 1);
        let items = waiting_from_events(core.events_after(0));
        let got = items.iter().map(|i| (i.title.as_str(), i.waits_unit.as_deref()));
        let title = "The center gave up the answered case of U-1 three times";
        assert_eq!(got.collect::<Vec<_>>(), [(title, Some("U-1"))]);
        let answered = json!({"item_id": items[0].id, "unit_to_release": "U-1"});
        core.record(draft_in("p", "inbox_item_answered", Role::Owner, None, answered))?;
        assert!(waiting_from_events(core.events_after(0)).is_empty());
        let open = open_cases(core.events_after(0), "p", &plan);
        assert_eq!(open.iter().map(|c| c.kind).collect::<Vec<_>>(), [CaseKind::Answered]);
        Ok(())
    }

    #[test]
    fn an_unclear_case_given_up_three_times_gets_an_item_whose_answer_opens_an_answered_case()
    -> Result<(), Box<dyn std::error::Error>> {
        let dir = TestDir::new("centerheld", "unclear")?;
        let mut core = Core::open(&dir.join("j.jsonl"))?;
        let text = "wave=1\nunit=[{id='U-1',item='P',title='t',what='w',files=[],size=1,check='cargo test'}]";
        let plan = kapel_plan::parse_plan(text).map_err(|e| format!("{e:?}"))?;
        let proof = kapel_plan::MoveProof {
            merged: false,
            full_run_green: false,
        };
        for to in [UnitStatus::InList, UnitStatus::Running] {
            record_move_in(&mut core, "p", "U-1", to, Role::Program, &proof).map_err(|e| format!("{e:?}"))?;
        }
        let unclear = core.record(draft_in("p", "executor_unclear", Role::Program, Some("U-1"), json!({})))?;
        let unclear = unclear.event().seq;
        record_move_in(&mut core, "p", "U-1", UnitStatus::WaitsAnswer, Role::Program, &proof)
            .map_err(|e| format!("{e:?}"))?;
        for _ in 0..3 {
            let mut event = draft_in("p", "center_gave_up", Role::Program, Some("U-1"), json!({}));
            event.cause = Some(unclear);
            core.record(event)?;
        }
        assert!(open_cases(core.events_after(0), "p", &plan).is_empty());
        assert_eq!(record_exhausted_items(&mut core, "p", &plan)?, 1);
        let items = waiting_from_events(core.events_after(0));
        assert_eq!(items[0].waits_unit.as_deref(), Some("U-1"));
        let answered = json!({"item_id": items[0].id, "unit_to_release": "U-1"});
        core.record(draft_in("p", "inbox_item_answered", Role::Owner, None, answered))?;
        let open = open_cases(core.events_after(0), "p", &plan);
        assert_eq!(open.iter().map(|c| c.kind).collect::<Vec<_>>(), [CaseKind::Answered]);
        Ok(())
    }
}
