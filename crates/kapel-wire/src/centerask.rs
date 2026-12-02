//! The center asks the owner about a unit: the decision, the inbox item and the wait (R-018, R-019, R-017).

use crate::centerapply::{ApplyError, record_decision};
use crate::centercase::Case;
use crate::inbox::record_item;
use crate::status::record_move_in;
use kapel_core::core::Core;
use kapel_journal::State;
use kapel_model::{Role, UnitStatus};
use kapel_plan::{MoveProof, PlanFile};
use kapel_word::{InboxError, InboxItem, PlanChange};
use serde_json::json;

/// Records the center's question and its inbox item in one batch; a running unit then waits for the answer.
#[allow(
    clippy::too_many_arguments,
    reason = "the fields of one ask decision and where it goes"
)]
pub fn apply_ask(
    core: &mut Core,
    project: &str,
    session: &str,
    plan: &PlanFile,
    case: &Case,
    question: &str,
    options: &[String],
    recommended: usize,
    withdraw_item: bool,
) -> Result<(), ApplyError> {
    let unit = case.unit.as_str();
    let id = format!("center-{}", case.seq);
    let refused = |e: InboxError| ApplyError::Refused(format!("{e:?}"));
    let item = if withdraw_item {
        let found = plan.units.iter().find(|u| u.id == unit);
        let missing = || ApplyError::Refused(format!("unit {unit} is not in the plan"));
        let plan_item = &found.ok_or_else(missing)?.item;
        let mut item =
            InboxItem::plan_item(&id, project, question, plan_item, PlanChange::Withdraw).map_err(refused)?;
        item.waits_unit = Some(unit.to_string());
        item
    } else {
        let (options, waits) = (options.to_vec(), Some(unit.to_string()));
        InboxItem::question(&id, project, question, unit, options, recommended, waits).map_err(refused)?
    };
    core.batch(|core| {
        let status = State::from_events(core.events_after(0)).status_in(project, unit);
        let data = json!({"outcome": "ask", "question": question, "options": options,
            "recommended": recommended, "withdraw_item": withdraw_item, "item_id": id});
        record_decision(core, project, session, case, data)?;
        record_item(core, &item)?;
        if status == Some(UnitStatus::Running) {
            let proof = MoveProof {
                merged: false,
                full_run_green: false,
            };
            let moved = record_move_in(core, project, unit, UnitStatus::WaitsAnswer, Role::Program, &proof);
            moved.map_err(|e| ApplyError::Failed(format!("{e:?}")))?;
        }
        Ok(())
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::base::draft_in;
    use crate::centercase::{CaseKind, open_cases};
    use crate::inbox::waiting_from_events;
    use crate::testdir::TestDir;
    use UnitStatus::{InList, Running, Stuck, WaitsAnswer};
    use kapel_journal::Recorded;
    use kapel_plan::parse_plan;

    type R<T = ()> = Result<T, Box<dyn std::error::Error>>;

    const PLAN: &str = "wave=1\n[[unit]]\nid='U-1'\nitem='P'\ntitle='t'\nfiles=[]\nsize=1\nwhat='w'\n";

    /// A journal where U-1 got stuck, which made the one open case, and then went along `then`.
    fn with_case(name: &str, then: &[UnitStatus]) -> R<(TestDir, Core, PlanFile, Case)> {
        let dir = TestDir::new("centerask", name)?;
        let mut core = Core::open(&dir.join("j.jsonl"))?;
        let proof = MoveProof {
            merged: false,
            full_run_green: false,
        };
        let plan = parse_plan(PLAN).map_err(|e| format!("{e:?}"))?;
        let go = |core: &mut Core, path: &[UnitStatus]| -> R {
            for to in path {
                record_move_in(core, "web", "U-1", *to, Role::Program, &proof).map_err(|e| format!("{e:?}"))?;
            }
            Ok(())
        };
        go(&mut core, &[InList, Running, Stuck])?;
        let case = open_cases(core.events_after(0), "web", &plan).pop();
        go(&mut core, then)?;
        Ok((dir, core, plan, case.ok_or("no open case")?))
    }

    fn ask(core: &mut Core, plan: &PlanFile, case: &Case, count: usize, withdraw: bool) -> Result<(), ApplyError> {
        let options: Vec<String> = ["a", "b"].iter().take(count).map(ToString::to_string).collect();
        apply_ask(core, "web", "s-1", plan, case, "Which?", &options, 1, withdraw)
    }

    #[test]
    fn an_ask_waits_in_the_inbox_until_the_answer_makes_a_case() -> R {
        let rows: [(&[UnitStatus], bool, UnitStatus, &str); 3] = [
            (&[InList, Running], false, WaitsAnswer, "view_question"),
            (&[], false, Stuck, "view_question"),
            (&[InList, Running], true, WaitsAnswer, "plan_item_change"),
        ];
        for (row, (path, withdraw, status, kind)) in rows.into_iter().enumerate() {
            let (_dir, mut core, plan, case) = with_case(&row.to_string(), path)?;
            ask(&mut core, &plan, &case, 2, withdraw).map_err(|e| format!("{e:?}"))?;
            let events = core.events_after(0);
            assert_eq!(
                State::from_events(events).status_in("web", "U-1"),
                Some(status),
                "row {row}"
            );
            let waiting = waiting_from_events(events);
            let id = format!("center-{}", case.seq);
            let got = waiting
                .iter()
                .map(|w| (&w.id, w.kind.as_str(), w.waits_unit.as_deref()));
            assert_eq!(got.collect::<Vec<_>>(), [(&id, kind, Some("U-1"))], "row {row}");
            let all = || events.iter().map(Recorded::event);
            let decision = all().find(|e| e.kind == "center_decision").and_then(|e| e.data.clone());
            let want = json!({"outcome": "ask", "question": "Which?", "options": ["a", "b"], "recommended": 1,
                "withdraw_item": withdraw, "item_id": id, "case": case.kind.name()});
            assert_eq!(decision, Some(want), "row {row}");
            let analysed = all().any(|e| e.kind == "stuck_analysis");
            assert_eq!(analysed, status == Stuck, "row {row}");
            let added = all()
                .find(|e| e.kind == "inbox_item_added")
                .and_then(|e| e.data.clone());
            let subject = if withdraw { "P" } else { "U-1" };
            assert_eq!(added.map(|d| d["subject"].clone()), Some(json!(subject)), "row {row}");
            assert_eq!(open_cases(events, "web", &plan), [], "row {row}");
            let release = json!({"item_id": id, "unit_to_release": "U-1"});
            core.record(draft_in("kapel", "inbox_item_answered", Role::Owner, None, release))?;
            let open = open_cases(core.events_after(0), "web", &plan);
            let kinds: Vec<_> = open.iter().map(|c| c.kind).collect();
            assert_eq!(kinds, [CaseKind::Answered], "row {row}");
        }
        Ok(())
    }

    #[test]
    fn bad_options_are_refused_and_nothing_is_recorded() -> R {
        let (_dir, mut core, plan, case) = with_case("bad", &[InList, Running])?;
        let before = core.events_after(0).len();
        let refused = ask(&mut core, &plan, &case, 1, false);
        assert_eq!(refused, Err(ApplyError::Refused("OptionCount".to_string())));
        assert_eq!(core.events_after(0).len(), before);
        Ok(())
    }
}
