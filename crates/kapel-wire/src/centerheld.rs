//! The owner's item for a held case that the center gave up three times (R-014, R-017).

use crate::base::draft_in;
use crate::centercase::{CaseKind, exhausted_cases, silent_give_ups};
use crate::inbox::{record_item, waiting_from_events};
use crate::status::record_move_in;
use kapel_core::core::{Core, CoreError};
use kapel_journal::State;
use kapel_model::{Role, UnitStatus};
use kapel_plan::{MoveProof, PlanFile};
use kapel_word::{InboxItem, InboxKind};
use serde_json::json;

/// The option of a silent give-up item that lets the center withdraw the unit's item.
pub const WITHDRAW_OPTION: &str = "withdraw the item";

/// Raises one owner item for each silent give-up of the center and holds its unit; gives how many it handled (R-014, R-018, R-048).
pub fn record_silent_items(core: &mut Core, project: &str, plan: &PlanFile) -> Result<usize, CoreError> {
    let gave_up = silent_give_ups(core.folded_events(), project, plan);
    core.batch(|core| {
        let mut handled = 0;
        for give_up in gave_up {
            let id = format!("gave-up-{project}-{}", give_up.seq);
            let known = core.folded_events().iter().map(|r| r.event()).any(|e| {
                e.kind == "inbox_item_added" && e.project == project && e.data.as_ref().is_some_and(|d| d["id"] == id)
            });
            let own = format!("gave-up-{project}-");
            let waits = waiting_from_events(core.folded_events()).iter().any(|i| {
                i.project == project && i.id.starts_with(&own) && i.waits_unit.as_deref() == Some(give_up.unit.as_str())
            });
            if known || waits {
                continue;
            }
            let reason: String = give_up.reason.chars().take(200).collect();
            let title = format!(
                "The center gave up the {} case of {}: {reason}",
                give_up.kind.name(),
                give_up.unit
            );
            let mut item = InboxItem::new(&id, project, InboxKind::CenterQuestion, &title, &give_up.unit)
                .map_err(|e| CoreError::JournalFault(format!("{e:?}")))?;
            item.options = [
                WITHDRAW_OPTION,
                "keep the item and cut the unit differently",
                "release the unit with a note",
            ]
            .map(String::from)
            .to_vec();
            item.waits_unit = Some(give_up.unit.clone());
            record_item(core, &item)?;
            let data = json!({"reason": "center_gave_up", "failures": 0});
            core.record(draft_in(project, "unit_held", Role::Program, Some(&give_up.unit), data))?;
            let current = State::from_events(core.events_after(0)).status_in(project, &give_up.unit);
            if current == Some(UnitStatus::Running) {
                let proof = MoveProof {
                    merged: false,
                    full_run_green: false,
                };
                record_move_in(
                    core,
                    project,
                    &give_up.unit,
                    UnitStatus::WaitsAnswer,
                    Role::Program,
                    &proof,
                )
                .map_err(|e| CoreError::JournalFault(format!("{e:?}")))?;
            }
            handled += 1;
        }
        Ok(handled)
    })
}

/// Records one inbox item for each exhausted case whose item was never recorded; gives how many it recorded.
pub fn record_exhausted_items(core: &mut Core, project: &str, plan: &PlanFile) -> Result<usize, CoreError> {
    let mut recorded = record_silent_items(core, project, plan)?;
    for case in exhausted_cases(core.folded_events(), project, plan) {
        let id = format!("held-{project}-{}-given-up", case.seq);
        let known = core.folded_events().iter().map(|r| r.event()).any(|e| {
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
        let holds = matches!(case.kind, CaseKind::Stuck | CaseKind::Answered | CaseKind::Unclear);
        if holds {
            item.waits_unit = Some(case.unit.clone());
        }
        core.batch(|core| {
            record_item(core, &item)?;
            let current = State::from_events(core.events_after(0)).status_in(project, &case.unit);
            if holds && current == Some(UnitStatus::Running) {
                let proof = MoveProof {
                    merged: false,
                    full_run_green: false,
                };
                record_move_in(
                    core,
                    project,
                    &case.unit,
                    UnitStatus::WaitsAnswer,
                    Role::Program,
                    &proof,
                )
                .map_err(|e| CoreError::JournalFault(format!("{e:?}")))?;
            }
            Ok::<(), CoreError>(())
        })?;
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

    fn live_shape(core: &mut Core, to: UnitStatus) -> Result<(), Box<dyn std::error::Error>> {
        let proof = kapel_plan::MoveProof {
            merged: false,
            full_run_green: false,
        };
        let mut steps = vec![UnitStatus::InList, UnitStatus::Running];
        if to != UnitStatus::Running {
            steps.push(to);
        }
        for step in steps {
            record_move_in(core, "p", "U-1", step, Role::Program, &proof).map_err(|e| format!("{e:?}"))?;
        }
        let failed = core.record(draft_in("p", "run_failed", Role::Program, Some("U-1"), json!({})))?;
        let failed = failed.event().seq;
        let called = json!({"case": "run_failed"});
        let mut call = draft_in("p", "center_called", Role::Program, Some("U-1"), called);
        call.cause = Some(failed);
        core.record(call)?;
        let mut gave_up = draft_in(
            "p",
            "center_gave_up",
            Role::Program,
            Some("U-1"),
            json!({"reason": "no"}),
        );
        gave_up.cause = Some(failed);
        core.record(gave_up)?;
        Ok(())
    }

    const ONE_UNIT: &str = "wave=1\nunit=[{id='U-1',item='P',title='t',what='w',files=[],size=1,check='cargo test'}]";

    #[test]
    fn a_silent_give_up_gives_one_item_and_holds_the_running_unit() -> Result<(), Box<dyn std::error::Error>> {
        let dir = TestDir::new("centerheld", "silent")?;
        let mut core = Core::open(&dir.join("j.jsonl"))?;
        let plan = kapel_plan::parse_plan(ONE_UNIT).map_err(|e| format!("{e:?}"))?;
        live_shape(&mut core, UnitStatus::Running)?;
        assert_eq!(record_silent_items(&mut core, "p", &plan)?, 1);
        assert_eq!(record_silent_items(&mut core, "p", &plan)?, 0);
        let items = waiting_from_events(core.events_after(0));
        assert_eq!(items.len(), 1);
        assert_eq!(items[0].waits_unit.as_deref(), Some("U-1"));
        let state = State::from_events(core.events_after(0));
        assert_eq!(state.status_in("p", "U-1"), Some(UnitStatus::WaitsAnswer));
        let answered = json!({"item_id": items[0].id, "unit_to_release": "U-1"});
        core.record(draft_in("p", "inbox_item_answered", Role::Owner, None, answered))?;
        let open = open_cases(core.events_after(0), "p", &plan);
        assert_eq!(open.iter().map(|c| c.kind).collect::<Vec<_>>(), [CaseKind::Answered]);
        Ok(())
    }

    #[test]
    fn a_silent_item_offers_the_three_options_and_waits_on_the_unit() -> Result<(), Box<dyn std::error::Error>> {
        let dir = TestDir::new("centerheld", "silent-options")?;
        let mut core = Core::open(&dir.join("j.jsonl"))?;
        let plan = kapel_plan::parse_plan(ONE_UNIT).map_err(|e| format!("{e:?}"))?;
        live_shape(&mut core, UnitStatus::Running)?;
        record_silent_items(&mut core, "p", &plan)?;
        let items = waiting_from_events(core.events_after(0));
        let options = [
            "withdraw the item",
            "keep the item and cut the unit differently",
            "release the unit with a note",
        ];
        let events = core.events_after(0).iter().map(|r| r.event());
        let added = events.filter(|e| e.kind == "inbox_item_added");
        let got: Vec<_> = added
            .filter_map(|e| e.data.as_ref())
            .map(|d| d["options"].clone())
            .collect();
        assert_eq!(got, [json!(options)]);
        assert_eq!(items[0].waits_unit.as_deref(), Some("U-1"));
        Ok(())
    }

    fn exhaust(core: &mut Core, to: &[UnitStatus]) -> Result<(), Box<dyn std::error::Error>> {
        let proof = kapel_plan::MoveProof {
            merged: false,
            full_run_green: false,
        };
        for step in to {
            record_move_in(core, "p", "U-1", *step, Role::Program, &proof).map_err(|e| format!("{e:?}"))?;
        }
        let cause = core.events_after(0).last().map(|r| r.event().seq);
        if to.last() == Some(&UnitStatus::Stuck) {
            core.record(draft_in("p", "unit_held", Role::Program, Some("U-1"), json!({})))?;
        } else {
            let asked = json!({"outcome": "ask"});
            core.record(draft_in("p", "center_decision", Role::Program, Some("U-1"), asked))?;
        }
        let cause = if to.last() == Some(&UnitStatus::Stuck) {
            cause
        } else {
            let release = json!({"unit_to_release": "U-1"});
            let answer = core.record(draft_in("p", "inbox_item_answered", Role::Program, None, release))?;
            Some(answer.event().seq)
        };
        let case = if to.last() == Some(&UnitStatus::Stuck) {
            "stuck"
        } else {
            "answered"
        };
        let mut called = draft_in("p", "center_called", Role::Program, Some("U-1"), json!({"case": case}));
        called.cause = cause;
        core.record(called)?;
        for _ in 0..3 {
            let mut event = draft_in("p", "center_gave_up", Role::Program, Some("U-1"), json!({}));
            event.cause = cause;
            core.record(event)?;
        }
        Ok(())
    }

    #[test]
    fn an_exhausted_answered_case_gets_the_item_and_waits_for_the_answer() -> Result<(), Box<dyn std::error::Error>> {
        let dir = TestDir::new("centerheld", "exhausted-waits")?;
        let mut core = Core::open(&dir.join("j.jsonl"))?;
        let plan = kapel_plan::parse_plan(ONE_UNIT).map_err(|e| format!("{e:?}"))?;
        exhaust(
            &mut core,
            &[
                UnitStatus::InList,
                UnitStatus::Running,
                UnitStatus::WaitsAnswer,
                UnitStatus::Running,
            ],
        )?;
        assert_eq!(record_exhausted_items(&mut core, "p", &plan)?, 1);
        let state = State::from_events(core.events_after(0));
        assert_eq!(state.status_in("p", "U-1"), Some(UnitStatus::WaitsAnswer));
        assert_eq!(waiting_from_events(core.events_after(0)).len(), 1);
        Ok(())
    }

    #[test]
    fn an_exhausted_stuck_case_keeps_the_stuck_status() -> Result<(), Box<dyn std::error::Error>> {
        let dir = TestDir::new("centerheld", "exhausted-stuck")?;
        let mut core = Core::open(&dir.join("j.jsonl"))?;
        let plan = kapel_plan::parse_plan(ONE_UNIT).map_err(|e| format!("{e:?}"))?;
        exhaust(&mut core, &[UnitStatus::InList, UnitStatus::Running, UnitStatus::Stuck])?;
        assert_eq!(record_exhausted_items(&mut core, "p", &plan)?, 1);
        let state = State::from_events(core.events_after(0));
        assert_eq!(state.status_in("p", "U-1"), Some(UnitStatus::Stuck));
        Ok(())
    }

    #[test]
    fn an_item_already_recorded_changes_no_status() -> Result<(), Box<dyn std::error::Error>> {
        let dir = TestDir::new("centerheld", "exhausted-known")?;
        let mut core = Core::open(&dir.join("j.jsonl"))?;
        let plan = kapel_plan::parse_plan(ONE_UNIT).map_err(|e| format!("{e:?}"))?;
        exhaust(
            &mut core,
            &[UnitStatus::InList, UnitStatus::Running, UnitStatus::WaitsAnswer],
        )?;
        assert_eq!(record_exhausted_items(&mut core, "p", &plan)?, 1);
        let before = core.events_after(0).len();
        assert_eq!(record_exhausted_items(&mut core, "p", &plan)?, 0);
        assert_eq!(core.events_after(0).len(), before);
        Ok(())
    }

    #[test]
    fn a_silent_give_up_of_a_stuck_unit_gets_the_item_and_stays_stuck() -> Result<(), Box<dyn std::error::Error>> {
        let dir = TestDir::new("centerheld", "silent-stuck")?;
        let mut core = Core::open(&dir.join("j.jsonl"))?;
        let plan = kapel_plan::parse_plan(ONE_UNIT).map_err(|e| format!("{e:?}"))?;
        live_shape(&mut core, UnitStatus::Stuck)?;
        assert_eq!(record_silent_items(&mut core, "p", &plan)?, 1);
        assert_eq!(waiting_from_events(core.events_after(0)).len(), 1);
        let state = State::from_events(core.events_after(0));
        assert_eq!(state.status_in("p", "U-1"), Some(UnitStatus::Stuck));
        Ok(())
    }

    #[test]
    fn a_second_silent_give_up_adds_no_item_while_one_waits() -> Result<(), Box<dyn std::error::Error>> {
        let dir = TestDir::new("centerheld", "silent-second")?;
        let mut core = Core::open(&dir.join("j.jsonl"))?;
        let plan = kapel_plan::parse_plan(ONE_UNIT).map_err(|e| format!("{e:?}"))?;
        let proof = kapel_plan::MoveProof {
            merged: false,
            full_run_green: false,
        };
        for to in [UnitStatus::InList, UnitStatus::Running, UnitStatus::Stuck] {
            record_move_in(&mut core, "p", "U-1", to, Role::Program, &proof).map_err(|e| format!("{e:?}"))?;
        }
        for (case, owed) in [("question", 1), ("stuck", 0)] {
            let cause = core.record(draft_in("p", "run_failed", Role::Program, Some("U-1"), json!({})))?;
            let cause = cause.event().seq;
            for kind in ["center_called", "center_gave_up"] {
                let mut event = draft_in("p", kind, Role::Program, Some("U-1"), json!({"case": case}));
                event.cause = Some(cause);
                core.record(event)?;
            }
            assert_eq!(record_silent_items(&mut core, "p", &plan)?, owed, "{case}");
        }
        assert_eq!(waiting_from_events(core.events_after(0)).len(), 1);
        Ok(())
    }

    #[test]
    fn bulk_events_after_a_case_change_neither_the_open_nor_the_exhausted_cases()
    -> Result<(), Box<dyn std::error::Error>> {
        let dir = TestDir::new("centerheld", "bulk")?;
        let mut core = Core::open(&dir.join("j.jsonl"))?;
        let plan = kapel_plan::parse_plan("wave=1\n").map_err(|e| format!("{e:?}"))?;
        let held = |spot| draft_in("p", SAFETY_NET_HELD, Role::Program, Some("U-1"), json!({"spot": spot}));
        let seq = core.record(held("a.rs"))?.event().seq;
        core.record(held("b.rs"))?;
        for _ in 0..3 {
            let mut event = draft_in("p", "center_gave_up", Role::Program, Some("a.rs"), json!({}));
            event.cause = Some(seq);
            core.record(event)?;
        }
        for unit in ["a.rs", "b.rs"] {
            for kind in ["tool_call", "assistant_text", "test_outcome", "code_check"] {
                core.record(draft_in("p", kind, Role::Program, Some(unit), json!({})))?;
            }
        }
        let (all, folded) = (core.events_after(0), core.folded_events());
        assert_eq!(all.len(), folded.len() + 8);
        let open = open_cases(folded, "p", &plan);
        let exhausted = exhausted_cases(folded, "p", &plan);
        assert_eq!((open.len(), exhausted.len()), (1, 1));
        assert_eq!((open[0].unit.as_str(), exhausted[0].unit.as_str()), ("b.rs", "a.rs"));
        assert_eq!(open, open_cases(all, "p", &plan));
        assert_eq!(exhausted, exhausted_cases(all, "p", &plan));
        Ok(())
    }
}
