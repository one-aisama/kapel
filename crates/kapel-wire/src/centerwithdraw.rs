//! The center withdraws a unit; an item with the owner's view needs the owner's word (R-045, R-047, R-044).

use crate::centerapply::{ApplyError, record_decision};
use crate::centercase::Case;
use crate::centerheld::WITHDRAW_OPTION;
use crate::plan::record_plan_change;
use crate::status::MoveRecordError;
use crate::withdraw::WithdrawApplyError;
use crate::withdrawfacts::withdraw_from_journal;
use crate::word::words_from_events;
use kapel_core::core::Core;
use kapel_journal::Recorded;
use kapel_model::Role;
use kapel_plan::PlanFile;
use kapel_word::{ProtectedAction, Subject, authorize};
use serde_json::json;

/// Withdraws the unit of the case with the center's reason, in one batch; a refusal records nothing.
pub fn apply_center_withdraw(
    core: &mut Core,
    project: &str,
    session: &str,
    plan: &PlanFile,
    case: &Case,
    reason: &str,
) -> Result<(), ApplyError> {
    let unit = case.unit.as_str();
    let planned = plan.units.iter().find(|u| u.id == unit);
    let item = planned.and_then(|u| plan.items.iter().find(|i| i.id == u.item));
    let Some(item) = item else {
        return Err(ApplyError::Refused(format!("unit {unit} has no item in the plan")));
    };
    if item.view && !owner_allows(core, project, &item.id, unit) {
        let id = &item.id;
        return Err(ApplyError::Refused(format!(
            "only the owner's word allows withdrawing item {id}: answer with ask and withdraw_item true"
        )));
    }
    core.batch(|core| {
        let data = json!({"outcome": "withdraw", "reason": reason});
        // Before the move, so a stuck unit still gets its analysis.
        record_decision(core, project, session, case, data)?;
        let applied = withdraw_from_journal(core, project, unit, Role::Center, reason);
        applied.map_err(|e| match e {
            WithdrawApplyError::Plan(_) | WithdrawApplyError::Move(MoveRecordError::Move(_)) => {
                ApplyError::Refused(format!("{e:?}"))
            }
            _ => ApplyError::Failed(format!("{e:?}")),
        })?;
        let parent = std::slice::from_ref(&item.id);
        let affects = kapel_plan::affects(plan, unit);
        let changed = record_plan_change(core, project, "removed", unit, parent, Role::Center, reason, &affects);
        changed.map_err(|e| ApplyError::Failed(format!("{e:?}")))?;
        Ok(())
    })
}

/// Whether the journal holds an owner word that allows withdrawing the item.
fn owner_allows(core: &Core, project: &str, item: &str, unit: &str) -> bool {
    let events = core.events_after(0);
    let answered = events
        .iter()
        .map(Recorded::event)
        .filter(|e| e.kind == "inbox_item_answered");
    let inbox = answered.filter_map(|e| serde_json::from_value(e.data.as_ref()?.get("word")?.clone()).ok());
    let subject = Subject {
        project: project.to_string(),
        target: item.to_string(),
    };
    let allows = |w| authorize(ProtectedAction::WithdrawOwnerViewItem, &subject, Some(&w)).is_ok();
    words_from_events(events).into_iter().chain(inbox).any(allows) || chose_withdraw(core, project, unit)
}

/// Whether the owner answered a gave-up item of the unit with the withdraw option.
fn chose_withdraw(core: &Core, project: &str, unit: &str) -> bool {
    let events = || core.events_after(0).iter().map(Recorded::event);
    let own = format!("gave-up-{project}-");
    events()
        .filter(|e| e.kind == "inbox_item_answered" && e.who.role == Role::Owner)
        .any(|answer| {
            let data = answer.data.as_ref();
            let (Some(id), Some(choice)) = (
                data.and_then(|d| d["item_id"].as_str()),
                data.and_then(|d| d["choice"].as_u64()),
            ) else {
                return false;
            };
            let added = events().find(|e| {
                e.kind == "inbox_item_added" && e.project == project && e.data.as_ref().is_some_and(|d| d["id"] == id)
            });
            let d = added.and_then(|e| e.data.as_ref());
            id.starts_with(&own)
                && d.is_some_and(|d| d["subject"] == unit && d["options"][choice as usize] == WITHDRAW_OPTION)
        })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::base::draft_in;
    use crate::centercase::CaseKind;
    use crate::inbox::{record_answer, record_item};
    use crate::status::record_move_in;
    use crate::testdir::TestDir;
    use crate::word::word_event;
    use kapel_journal::{Event, KAPEL_WIDE, State};
    use kapel_model::UnitStatus;
    use kapel_plan::{MoveProof, parse_plan};
    use kapel_word::{Inbox, InboxItem, InboxKind, Origin, OwnerWord, PlanChange, Verdict, WordKind, WordRecorder};

    type R<T = ()> = Result<T, Box<dyn std::error::Error>>;

    /// The result, the new event kinds, the status after and the data of the last event.
    type Ran = (
        Result<(), ApplyError>,
        Vec<String>,
        Option<UnitStatus>,
        Option<serde_json::Value>,
    );

    /// A withdraw word for the item, with the verdict.
    fn word(target: &str, verdict: Verdict) -> OwnerWord {
        OwnerWord {
            kind: WordKind::PlanItem,
            text: "ok".to_string(),
            subject: Subject {
                project: "web".to_string(),
                target: target.to_string(),
            },
            at_ms: 1,
            verdict: Some(verdict),
            reason: None,
            plan_change: Some(PlanChange::Withdraw),
        }
    }

    /// The word as an owner_word event, or inside an inbox_item_answered event.
    fn event(w: &OwnerWord, inbox: bool) -> Event {
        if !inbox {
            return word_event(w);
        }
        let data = json!({"word": w});
        draft_in(KAPEL_WIDE, "inbox_item_answered", Role::Owner, None, data)
    }

    /// Withdraws the stuck U-1 after the given events; gives the result, the new event kinds and the status after.
    fn run(name: &str, view: bool, before: Vec<Event>) -> R<Ran> {
        let moves = [UnitStatus::InList, UnitStatus::Running, UnitStatus::Stuck];
        run_after(name, view, &moves, before)
    }

    /// Like `run`, with U-1 taken through the given statuses.
    fn run_after(name: &str, view: bool, moves: &[UnitStatus], before: Vec<Event>) -> R<Ran> {
        let dir = TestDir::new("centerwithdraw", name)?;
        let mut core = Core::open(&dir.join("j.jsonl"))?;
        let proof = MoveProof {
            merged: false,
            full_run_green: false,
        };
        for &to in moves {
            record_move_in(&mut core, "web", "U-1", to, Role::Program, &proof).map_err(|e| format!("{e:?}"))?;
        }
        let text = format!(
            "wave=1\n[[item]]\nid='P'\ntitle='t'\nwave=1\nview={view}\n\
             [[unit]]\nid='U-1'\nitem='P'\ntitle='t'\nfiles=[]\nsize=1\nwhat='w'\n"
        );
        let plan = parse_plan(&text).map_err(|e| format!("{e:?}"))?;
        let case = Case {
            unit: "U-1".to_string(),
            kind: CaseKind::Stuck,
            seq: 1,
        };
        for e in before {
            core.record(e)?;
        }
        let before = core.events_after(0).len();
        let result = apply_center_withdraw(&mut core, "web", "s-1", &plan, &case, "no need");
        let new = core.events_after(0).iter().skip(before);
        let kinds = new.map(|r| r.event().kind.clone()).collect();
        let status = State::from_events(core.events_after(0)).status_in("web", "U-1");
        let last = core.events_after(0).last().and_then(|r| r.event().data.clone());
        Ok((result, kinds, status, last))
    }

    #[test]
    fn a_stuck_technical_unit_is_dropped_with_its_records() -> R {
        let (result, kinds, status, last) = run("technical", false, vec![])?;
        assert_eq!(result, Ok(()));
        let want = [
            "center_decision",
            "stuck_analysis",
            "branch_closed",
            "unit_withdrawn",
            kapel_journal::state::STATUS_KIND,
            "plan_change",
        ];
        assert_eq!(kinds, want);
        assert_eq!(status, Some(UnitStatus::Dropped));
        let want = json!({"change": "removed", "item": "U-1", "parent": ["P"], "why": "no need", "affects": ["P"]});
        assert_eq!(last, Some(want));
        Ok(())
    }

    #[test]
    fn a_waits_slot_unit_is_dropped_with_no_branch_closed() -> R {
        let moves = [UnitStatus::InList, UnitStatus::WaitsSlot];
        let (result, kinds, status, _) = run_after("slot", false, &moves, vec![])?;
        assert_eq!(result, Ok(()));
        assert!(kinds.iter().any(|k| k == "unit_withdrawn"));
        assert!(!kinds.iter().any(|k| k == "branch_closed"));
        assert_eq!(status, Some(UnitStatus::Dropped));
        Ok(())
    }

    #[test]
    fn a_view_item_is_refused_and_nothing_is_recorded() -> R {
        let (result, kinds, status, _) = run("view", true, vec![])?;
        let told = |reason: &str| reason.contains("owner's word") && reason.contains("withdraw_item true");
        assert!(matches!(result, Err(ApplyError::Refused(r)) if told(&r)));
        assert!(kinds.is_empty());
        assert_eq!(status, Some(UnitStatus::Stuck));
        Ok(())
    }

    #[test]
    fn an_owner_word_yes_lets_a_view_item_go() -> R {
        for inbox in [false, true] {
            let before = vec![event(&word("P", Verdict::Yes), inbox)];
            let (result, _, status, _) = run(&format!("yes{inbox}"), true, before)?;
            assert_eq!(result, Ok(()));
            assert_eq!(status, Some(UnitStatus::Dropped));
        }
        Ok(())
    }

    #[test]
    fn a_word_no_or_for_another_item_is_refused() -> R {
        for (target, verdict) in [("P", Verdict::No), ("Q", Verdict::Yes)] {
            let before = vec![
                event(&word(target, verdict), false),
                event(&word(target, verdict), true),
            ];
            let (result, kinds, status, _) = run(&format!("no{target}"), true, before)?;
            assert!(matches!(result, Err(ApplyError::Refused(_))));
            assert!(kinds.is_empty());
            assert_eq!(status, Some(UnitStatus::Stuck));
        }
        Ok(())
    }

    /// Raises a gave-up item for the unit (or another id) and answers it with the choice.
    fn answered_item(id: &str, subject: &str, choice: usize) -> R<Vec<Event>> {
        let dir = TestDir::new("centerwithdraw", &format!("item-{id}-{subject}-{choice}"))?;
        let mut core = Core::open(&dir.join("i.jsonl"))?;
        let mut item =
            InboxItem::new(id, "web", InboxKind::CenterQuestion, "t", subject).map_err(|e| format!("{e:?}"))?;
        item.options = [WITHDRAW_OPTION, "keep the item and cut the unit differently"]
            .map(String::from)
            .to_vec();
        record_item(&mut core, &item)?;
        let mut inbox = Inbox::default();
        inbox.add(item).map_err(|e| format!("{e:?}"))?;
        let origin = Origin::OwnerPanel { panel: "main".into() };
        let mut recorder = WordRecorder::new();
        let done = inbox.answer(id, origin, Some(choice), "x".into(), 5, None, None, &mut recorder);
        record_answer(&mut core, &done.map_err(|e| format!("{e:?}"))?)?;
        Ok(core.events_after(0).iter().map(|r| r.event().clone()).collect())
    }

    #[test]
    fn the_withdraw_choice_on_a_gave_up_item_lets_the_center_withdraw() -> R {
        let before = answered_item("gave-up-web-1", "U-1", 0)?;
        let (result, _, status, _) = run("choice0", true, before)?;
        assert_eq!(result, Ok(()));
        assert_eq!(status, Some(UnitStatus::Dropped));
        Ok(())
    }

    #[test]
    fn another_choice_unit_or_item_kind_is_refused() -> R {
        for (id, subject, choice) in [
            ("gave-up-web-1", "U-1", 1),
            ("gave-up-web-1", "U-2", 0),
            ("other-1", "U-1", 0),
        ] {
            let (result, kinds, _, _) = run(
                &format!("{id}{subject}{choice}"),
                true,
                answered_item(id, subject, choice)?,
            )?;
            assert!(matches!(result, Err(ApplyError::Refused(_))), "{id} {subject} {choice}");
            assert!(kinds.is_empty());
        }
        Ok(())
    }
}
