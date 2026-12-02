//! What follows the center's answer: apply the decision, ask again once, or give up (R-043, R-091).

use crate::base::draft_in;
use crate::buildloop::Signal;
use crate::centeranswer::{ANSWER_FORMAT, Decision, parse_decision};
use crate::centerapply::{ApplyError, apply_rework, give_up};
use crate::centerask::apply_ask;
use crate::centercase::Case;
use crate::centercutapply::apply_cut;
use crate::centerwithdraw::apply_center_withdraw;
use kapel_core::core::Core;
use kapel_model::Role;
use kapel_plan::PlanFile;
use serde_json::json;

/// What the caller does after the center's answer.
#[derive(Debug, PartialEq, Eq)]
pub enum Reply {
    /// The decision is applied; these signals follow.
    Done(Vec<Signal>),
    /// The decision is not accepted: send this message to the same session once.
    Retry(String),
    /// The center gave up on the case, which is closed.
    GaveUp,
}

/// Applies the answer of the center's turn to `case`, or gives the next step.
#[allow(
    clippy::too_many_arguments,
    reason = "the journal, the case and the facts of one answer"
)]
pub fn handle_answer(
    core: &mut Core,
    project: &str,
    plan: &PlanFile,
    session: &str,
    case: &Case,
    nudged: bool,
    is_error: bool,
    text: &str,
) -> Reply {
    let gave_up = |core: &mut Core, reason: &str| {
        if let Err(e) = give_up(core, project, session, case, reason) {
            eprintln!("kapel: cannot record the give-up of {}: {e}", case.unit);
        }
        Reply::GaveUp
    };
    if is_error {
        return gave_up(core, &format!("the center's turn failed: {text}"));
    }
    let applied = parse_decision(text)
        .map_err(ApplyError::Refused)
        .and_then(|decision| match decision {
            Decision::Rework { note } => apply_rework(core, project, session, case, &note),
            Decision::Withdraw { reason } => {
                apply_center_withdraw(core, project, session, plan, case, &reason).map(|()| Vec::new())
            }
            Decision::Ask {
                question,
                options,
                recommended,
                withdraw_item,
            } => {
                let ask = apply_ask(
                    core,
                    project,
                    session,
                    plan,
                    case,
                    &question,
                    &options,
                    recommended,
                    withdraw_item,
                );
                ask.map(|()| Vec::new())
            }
            Decision::Cut { reason, parts } => {
                apply_cut(core, project, session, plan, case, &reason, &parts).map(|()| Vec::new())
            }
        });
    match applied {
        Ok(signals) => Reply::Done(signals),
        Err(ApplyError::Failed(reason)) => gave_up(core, &reason),
        Err(ApplyError::Refused(reason)) if nudged => gave_up(core, &reason),
        Err(ApplyError::Refused(reason)) => {
            let mut event = draft_in(
                project,
                "center_decision_refused",
                Role::Center,
                Some(&case.unit),
                json!({"reason": reason}),
            );
            event.who.session = Some(session.to_string());
            event.cause = Some(case.seq);
            match core.record(event) {
                Ok(_) => Reply::Retry(format!("Your decision is not accepted: {reason}\n\n{ANSWER_FORMAT}")),
                Err(e) => {
                    eprintln!("kapel: cannot record the refusal for {}: {e}", case.unit);
                    Reply::GaveUp
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::centercase::open_cases;
    use crate::status::record_move;
    use crate::testdir::TestDir;
    use kapel_model::UnitStatus::{InList, Running, Stuck};
    use kapel_plan::{MoveProof, parse_plan};

    type R<T = ()> = Result<T, Box<dyn std::error::Error>>;

    const PLAN: &str = "wave=1\n[[unit]]\nid='U-1'\nitem='P'\ntitle='t'\nfiles=[]\nsize=1\nwhat='w'\n";

    fn stuck(name: &str) -> R<(TestDir, Core, PlanFile, Case)> {
        let dir = TestDir::new("centerreply", name)?;
        let mut core = Core::open(&dir.join("j.jsonl"))?;
        let proof = MoveProof {
            merged: false,
            full_run_green: false,
        };
        for to in [InList, Running, Stuck] {
            record_move(&mut core, "U-1", to, Role::Program, &proof).map_err(|e| format!("{e:?}"))?;
        }
        let plan = parse_plan(PLAN).map_err(|e| format!("{e:?}"))?;
        let case = open_cases(core.events_after(0), "web", &plan).pop().ok_or("no case")?;
        Ok((dir, core, plan, case))
    }

    #[test]
    fn an_accepted_rework_gives_its_signal() -> R {
        let (_dir, mut core, plan, mut case) = stuck("rework")?;
        record_move(
            &mut core,
            "U-1",
            InList,
            Role::Program,
            &MoveProof {
                merged: false,
                full_run_green: false,
            },
        )
        .and_then(|_| {
            let proof = MoveProof {
                merged: false,
                full_run_green: false,
            };
            record_move(&mut core, "U-1", Running, Role::Program, &proof)
        })
        .map_err(|e| format!("{e:?}"))?;
        case.seq = 0;
        let text = "DECISION: rework\n{\"note\": \"try again\"}";
        let got = handle_answer(&mut core, "web", &plan, "s-1", &case, false, false, text);
        assert_eq!(got, Reply::Done(vec![Signal::Rework { unit: "U-1".into() }]));
        Ok(())
    }

    #[test]
    fn an_unreadable_answer_gives_retry_once_and_then_gives_up() -> R {
        let (_dir, mut core, plan, case) = stuck("unreadable")?;
        let got = handle_answer(&mut core, "web", &plan, "s-1", &case, false, false, "hm");
        assert!(matches!(&got, Reply::Retry(m) if m.contains("not accepted") && m.contains(ANSWER_FORMAT)));
        assert_eq!(open_cases(core.events_after(0), "web", &plan), [case.clone()]);
        let got = handle_answer(&mut core, "web", &plan, "s-1", &case, true, false, "hm");
        assert_eq!(got, Reply::GaveUp);
        assert_eq!(open_cases(core.events_after(0), "web", &plan), []);
        Ok(())
    }

    #[test]
    fn an_errored_turn_gives_up() -> R {
        let (_dir, mut core, plan, case) = stuck("errored")?;
        let got = handle_answer(&mut core, "web", &plan, "s-1", &case, false, true, "boom");
        assert_eq!(got, Reply::GaveUp);
        assert_eq!(open_cases(core.events_after(0), "web", &plan), []);
        Ok(())
    }
}
