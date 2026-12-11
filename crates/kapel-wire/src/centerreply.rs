//! What follows the center's answer: apply the decision, ask again once, or give up (R-043, R-091).

use crate::base::draft_in;
use crate::buildloop::{LoopError, Signal};
use crate::centeracts;
use crate::centeranswer::{ANSWER_FORMAT, Decision, parse_decision};
use crate::centeranswer::{Part, check_cut};
use crate::centerapply::{
    ApplyError, apply_answer, apply_correction, apply_rework, apply_text_answer, check_folder, give_up,
    record_composed, record_decision,
};
use crate::centerask::apply_ask;
use crate::centercase::{Case, CaseKind};
use crate::centercompose::apply_compose;
use crate::centercutapply::apply_cut;
use crate::centergap::{record_gaps, split_lines};
use crate::centersafety::apply_safety_net;
use crate::centerwait::{apply_undepend, apply_wait};
use crate::centerwithdraw::apply_center_withdraw;
use crate::counteract::hold_refused_cut;
use crate::duplicate::{DuplicateError, mark};
use crate::editfork::apply_mark;
use crate::fixplan::with_fixes;
use crate::itemoutcome::{self, ItemOutcomeError, OutcomeAsk};
use crate::plan::plan_change_event;
use crate::research::record_asked;
use crate::scripting::after_decision;
use crate::status::record_move_in;
use crate::waveend;
use kapel_core::core::Core;
use kapel_journal::{Recorded, State};
use kapel_model::{Role, UnitStatus};
use kapel_plan::{ItemOutcome, MoveProof, PlanFile};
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
            kapel_journal::corelog::line(format_args!("kapel: cannot record the give-up of {}: {e}", case.unit));
        }
        Reply::GaveUp
    };
    if is_error {
        return gave_up(core, &format!("the center's turn failed: {text}"));
    }
    let none = |applied: Result<(), ApplyError>| applied.map(|()| Vec::new());
    let mut cut = false;
    // The gaps, researches and acts of a well-formed answer are kept even when the rules then refuse its decision.
    let applied = split_lines(text)
        .and_then(|(gaps, asked, end, acts, rest)| {
            cut = rest.lines().next().map(str::trim_end) == Some("DECISION: cut");
            Ok((gaps, asked, end, acts, parse_decision(rest)?))
        })
        .map_err(ApplyError::Refused)
        .and_then(|(gaps, asked, end, acts, decision)| {
            record_gaps(core, project, session, &gaps)?;
            record_asked(core, project, session, plan, &asked)?;
            centeracts::apply(core, project, session, plan, case.seq, &acts)?;
            if let Some(reason) = end {
                waveend::ask(core, project, session, &reason)?;
            }
            Ok(decision)
        })
        .and_then(|decision| match decision {
            Decision::Compose { units } if case.kind == CaseKind::SafetyNet => {
                none(apply_safety_net(core, project, session, plan, case, &units))
            }
            _ if case.kind == CaseKind::SafetyNet => {
                let reason = "a safety_net case accepts only compose";
                Err(ApplyError::Refused(reason.to_string()))
            }
            Decision::Answer { text } if case.kind == CaseKind::NoRule => {
                none(apply_proposal(core, project, session, case, &text))
            }
            _ if case.kind == CaseKind::NoRule => {
                let reason = "a no_rule case accepts only answer";
                Err(ApplyError::Refused(reason.to_string()))
            }
            Decision::Answer { text }
                if matches!(
                    case.kind,
                    CaseKind::CounterRefused
                        | CaseKind::CounterDue
                        | CaseKind::DeclinedVersion
                        | CaseKind::StartRefused
                        | CaseKind::RebaselineRefused
                        | CaseKind::ViewFinished
                ) =>
            {
                none(apply_text_answer(core, project, session, case, &text))
            }
            Decision::Compose { units } if case.kind == CaseKind::DeclinedVersion => {
                none(apply_correction(core, project, session, plan, case, &units))
            }
            Decision::Compose { units } if case.kind == CaseKind::ViewFinished => {
                none(apply_view_correction(core, project, session, plan, case, &units))
            }
            _ if matches!(case.kind, CaseKind::CounterRefused | CaseKind::CounterDue) => {
                let reason = format!("a {} case accepts only answer", case.kind.name());
                Err(ApplyError::Refused(reason))
            }
            _ if case.kind == CaseKind::RebaselineRefused => {
                let reason = "a rebaseline_refused case accepts only answer";
                Err(ApplyError::Refused(reason.to_string()))
            }
            _ if case.kind == CaseKind::ViewFinished => {
                let reason = "a view_finished case accepts only compose or answer";
                Err(ApplyError::Refused(reason.to_string()))
            }
            _ if case.kind == CaseKind::DeclinedVersion => {
                let reason = "a declined_version case accepts only compose or answer";
                Err(ApplyError::Refused(reason.to_string()))
            }
            Decision::Edit(mark) if case.kind == CaseKind::Edit => {
                // The view holds an origin unit that is a part of a cut, a fix or an edit unit.
                let view = with_fixes(plan, core.events_after(0), project);
                none(apply_mark(core, project, session, &view, &case.unit, &mark).map(drop))
            }
            _ if case.kind == CaseKind::Edit => {
                let reason = "an edit case accepts only edit";
                Err(ApplyError::Refused(reason.to_string()))
            }
            Decision::Edit(_) => {
                let reason = "only an edit case accepts edit";
                Err(ApplyError::Refused(reason.to_string()))
            }
            Decision::Rework { .. }
            | Decision::Cut { .. }
            | Decision::Withdraw { .. }
            | Decision::Duplicate { .. }
            | Decision::Compose { .. }
            | Decision::Wait { .. }
            | Decision::Undepend { .. }
                if case.kind == CaseKind::Question =>
            {
                let reason = "a question case accepts only answer or ask";
                Err(ApplyError::Refused(reason.to_string()))
            }
            Decision::Answer { .. } if case.kind != CaseKind::Question => {
                let reason = "only a question case accepts answer";
                Err(ApplyError::Refused(reason.to_string()))
            }
            Decision::Rework { .. }
            | Decision::Cut { .. }
            | Decision::Withdraw { .. }
            | Decision::Duplicate { .. }
            | Decision::Wait { .. }
            | Decision::Undepend { .. }
                if case.kind == CaseKind::Uncomposed =>
            {
                let reason = "an uncomposed case accepts only compose or ask";
                Err(ApplyError::Refused(reason.to_string()))
            }
            Decision::Compose { units } => none(apply_compose(core, project, session, plan, case, &units)),
            Decision::Rework { note, accepted } => {
                let outcome = (ItemOutcome::Continue, note.as_str());
                with_outcome(core, project, session, plan, case, outcome, |core| {
                    apply_rework(core, project, session, case, &note, &accepted)
                })
            }
            Decision::Wait { after, reason } => none(apply_wait(core, project, session, plan, case, &after, &reason)),
            Decision::Undepend { deps, reason } if case.kind == CaseKind::DependencyDropped => {
                none(apply_undepend(core, project, session, plan, case, &deps, &reason))
            }
            Decision::Undepend { .. } => {
                let reason = "only a dependency_dropped case accepts undepend";
                Err(ApplyError::Refused(reason.to_string()))
            }
            Decision::Withdraw { reason } => {
                let outcome = (ItemOutcome::Withdraw, reason.as_str());
                with_outcome(core, project, session, plan, case, outcome, |core| {
                    none(apply_center_withdraw(core, project, session, plan, case, &reason))
                })
            }
            Decision::Duplicate { of, reason } => {
                none(apply_duplicate(core, project, session, plan, case, &of, &reason))
            }
            Decision::Ask {
                question,
                options,
                recommended,
                about,
                change,
            } => none(apply_ask(
                core,
                project,
                session,
                plan,
                case,
                &question,
                &options,
                recommended,
                about,
                change,
            )),
            Decision::Cut { reason, parts } => {
                let outcome = (ItemOutcome::CutFiner, reason.as_str());
                with_outcome(core, project, session, plan, case, outcome, |core| {
                    none(apply_cut(core, project, session, plan, case, &reason, &parts))
                })
            }
            Decision::Answer { text } => none(apply_answer(core, project, session, case, &text)),
        });
    match applied {
        Ok(signals) => {
            // The decision already stands, so a failure here does not change the reply.
            if let Err(e) = after_decision(core, project) {
                kapel_journal::corelog::line(format_args!("kapel: cannot count the decision on {}: {e}", case.unit));
            }
            Reply::Done(signals)
        }
        Err(ApplyError::Refused(reason)) if !nudged => {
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
                    kapel_journal::corelog::line(format_args!(
                        "kapel: cannot record the refusal for {}: {e}",
                        case.unit
                    ));
                    Reply::GaveUp
                }
            }
        }
        Err(ApplyError::Refused(reason)) if cut => {
            // Before the give-up, so a stop between the two leaves the case open.
            let held: Result<(), LoopError> = core.batch(|core| hold_refused_cut(core, project, &case.unit));
            if let Err(e) = held {
                kapel_journal::corelog::line(format_args!("kapel: cannot hold {}: {e:?}", case.unit));
            }
            gave_up(core, &reason)
        }
        Err(ApplyError::Failed(reason) | ApplyError::Refused(reason)) => gave_up(core, &reason),
    }
}

/// Records the plan item that corrects the finished code a confirmed view affects and its composed units, in one
/// batch (R-046). Its parent is `view:<id>` of the case unit, as the correction of a declined version has
/// `version:<x>`; the plan view knows that parent from the `view_impact` event of the id.
fn apply_view_correction(
    core: &mut Core,
    project: &str,
    session: &str,
    plan: &PlanFile,
    case: &Case,
    units: &[Part],
) -> Result<(), ApplyError> {
    check_cut(units, plan.settings.cut_target_lines).map_err(ApplyError::Refused)?;
    let folder = check_folder(core, project);
    for (n, unit) in units.iter().enumerate() {
        crate::checkcmd::startable_in(&unit.check, folder.as_deref())
            .map_err(|why| ApplyError::Refused(format!("part {n}: {why}")))?;
    }
    let id = case.unit.strip_prefix("view:").unwrap_or(&case.unit);
    let (item, parent) = (format!("fix-{id}"), [case.unit.clone()]);
    core.batch(|core| {
        let mut event = plan_change_event(project, "added", &item, &parent, Role::Center);
        if let Some(data) = &mut event.data {
            data["title"] = json!(format!("Correct finished code for view {id}"));
            data["wave"] = json!(plan.wave);
            data["view"] = json!(true);
        }
        core.record(event)?;
        record_composed(
            core,
            project,
            session,
            plan,
            case,
            &item,
            units,
            json!({"outcome": "compose", "item": item}),
        )
    })
}

/// Applies a decision and records the outcome of the item of the case's unit, in one batch (R-043, R-044).
/// A withdraw is an outcome of the item only when it leaves no other unit of the item undropped.
fn with_outcome(
    core: &mut Core,
    project: &str,
    session: &str,
    plan: &PlanFile,
    case: &Case,
    (outcome, reason): (ItemOutcome, &str),
    apply: impl FnOnce(&mut Core) -> Result<Vec<Signal>, ApplyError>,
) -> Result<Vec<Signal>, ApplyError> {
    let unit = case.unit.as_str();
    // Read before the decision, because a cut takes its unit out of the view.
    let before = with_fixes(plan, core.events_after(0), project);
    let item = before.units.iter().find(|u| u.id == unit).map(|u| u.item.as_str());
    core.batch(|core| {
        let signals = apply(core)?;
        let view = with_fixes(plan, core.events_after(0), project);
        let Some(item) = item.filter(|item| view.items.iter().any(|i| i.id == *item)) else {
            return Ok(signals);
        };
        let state = State::from_events(core.events_after(0));
        let open = |id: &str| state.status_in(project, id) != Some(UnitStatus::Dropped);
        let mut others = view.units.iter().filter(|u| u.item == item && u.id != unit);
        if outcome == ItemOutcome::Withdraw && others.any(|u| open(&u.id)) {
            return Ok(signals);
        }
        let ask = OutcomeAsk {
            item,
            outcome,
            reason,
            new_title: None,
        };
        let recorded = itemoutcome::record(core, project, &view, &ask, Role::Center, session);
        recorded.map_err(|e| match e {
            ItemOutcomeError::Core(e) => ApplyError::from(e),
            refusal => ApplyError::Refused(format!("the item outcome is refused: {refusal:?}")),
        })?;
        Ok(signals)
    })
}

/// Records the rule the center proposes for the tool of a no-rule case, with the decision (R-006).
fn apply_proposal(
    core: &mut Core,
    project: &str,
    session: &str,
    case: &Case,
    proposal: &str,
) -> Result<(), ApplyError> {
    core.batch(|core| {
        let mut events = core.events_after(0).iter().map(Recorded::event);
        let asked = events.find(|e| e.seq == case.seq);
        let tool = asked.and_then(|e| e.data.as_ref()?.get("tool")).cloned();
        let data = json!({"tool": tool, "proposal": proposal});
        let mut event = draft_in(project, "rule_proposed", Role::Program, Some(&case.unit), data);
        event.cause = Some(case.seq);
        core.record(event)?;
        record_decision(core, project, session, case, json!({"outcome": "answer"}))
    })
}

/// Marks the item of the case's unit as a duplicate of `of` and drops the unit, in one batch (R-032).
fn apply_duplicate(
    core: &mut Core,
    project: &str,
    session: &str,
    plan: &PlanFile,
    case: &Case,
    of: &str,
    reason: &str,
) -> Result<(), ApplyError> {
    let unit = case.unit.as_str();
    let Some(planned) = plan.units.iter().find(|u| u.id == unit) else {
        return Err(ApplyError::Refused(format!("unit {unit} is not in the plan")));
    };
    core.batch(|core| {
        let data = json!({"outcome": "duplicate", "of": of, "reason": reason});
        // Before the move, so a stuck unit still gets its analysis.
        record_decision(core, project, session, case, data)?;
        let marked = mark(core, project, plan, &planned.item, of, Role::Center, reason);
        marked.map_err(|e| match e {
            DuplicateError::Core(e) => ApplyError::from(e),
            refusal => ApplyError::Refused(format!("the duplicate mark is refused: {refusal:?}")),
        })?;
        let proof = MoveProof {
            merged: false,
            full_run_green: false,
        };
        let moved = record_move_in(core, project, unit, UnitStatus::Dropped, Role::Center, &proof);
        moved.map_err(|e| ApplyError::Failed(format!("{e:?}")))?;
        Ok(())
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::centerapply::NO_ANSWER;
    use crate::centercase::open_cases;
    use crate::centerfacts::case_prompt;
    use crate::centerheld::record_exhausted_items;
    use crate::findings::record_findings;
    use crate::inbox::waiting_from_events;
    use crate::research::pending;
    use crate::testdir::TestDir;
    use crate::wave::record_wave;
    use kapel_journal::State;
    use kapel_model::UnitStatus::{Dropped, InList, Running, Stuck};
    use kapel_plan::{WaveEvent, WaveEventKind, parse_plan};

    type R<T = ()> = Result<T, Box<dyn std::error::Error>>;

    const PLAN: &str = "wave=1\n[[unit]]\nid='U-1'\nitem='P'\ntitle='t'\nfiles=[]\nsize=1\nwhat='w'\n";

    fn stuck(name: &str, path: &[UnitStatus]) -> R<(TestDir, Core, PlanFile, Case)> {
        let dir = TestDir::new("centerreply", name)?;
        let mut core = Core::open(&dir.join("j.jsonl"))?;
        let proof = MoveProof {
            merged: false,
            full_run_green: false,
        };
        for to in path {
            record_move_in(&mut core, "web", "U-1", *to, Role::Program, &proof).map_err(|e| format!("{e:?}"))?;
        }
        let plan = parse_plan(PLAN).map_err(|e| format!("{e:?}"))?;
        let case = open_cases(core.events_after(0), "web", &plan).pop();
        let case = case.unwrap_or(Case {
            unit: "U-1".into(),
            kind: CaseKind::RunFailed,
            seq: 0,
        });
        Ok((dir, core, plan, case))
    }

    #[test]
    fn an_accepted_rework_gives_its_signal() -> R {
        let (_dir, mut core, plan, case) = stuck("rework", &[InList, Running])?;
        let text = "DECISION: rework\n{\"note\": \"try again\"}";
        let got = handle_answer(&mut core, "web", &plan, "s-1", &case, false, false, text);
        assert_eq!(got, Reply::Done(vec![Signal::Rework { unit: "U-1".into() }]));
        Ok(())
    }

    #[test]
    fn a_rework_and_the_withdraw_of_the_last_unit_record_the_item_outcome() -> R {
        let items = "item=[{id='P',title='t',wave=1}]";
        let second = "[[unit]]\nid='U-2'\nitem='P'\ntitle='t'\nfiles=[]\nsize=1\nwhat='w'\n";
        let rework = "DECISION: rework\n{\"note\": \"why\"}";
        let withdraw = "DECISION: withdraw\n{\"reason\": \"why\"}";
        let runs = [
            ("continue", rework, "", Some("continue")),
            ("last", withdraw, "", Some("withdraw")),
            ("one-of-two", withdraw, second, None),
        ];
        for (name, text, more, want) in runs {
            let (_dir, mut core, _, case) = stuck(name, &[InList, Running, Stuck])?;
            let plan = parse_plan(&format!("{items}\n{PLAN}{more}")).map_err(|e| format!("{e:?}"))?;
            let got = handle_answer(&mut core, "web", &plan, "s-1", &case, false, false, text);
            assert!(matches!(got, Reply::Done(_)), "{name}: {got:?}");
            let events = core.events_after(0).iter().map(|r| r.event());
            let found: Vec<_> = events.filter(|e| e.kind == "item_outcome").collect();
            let outcomes: Vec<_> = found.iter().filter_map(|e| e.data.as_ref()).collect();
            let record = |outcome| {
                json!({"item": "P", "wave": 1, "outcome": outcome, "reason": "why",
                "title": null, "old_title": "t"})
            };
            let want: Vec<_> = want.map(record).into_iter().collect();
            assert_eq!(outcomes, want.iter().collect::<Vec<_>>(), "{name}");
            let who = |e: &&kapel_journal::Event| (e.who.role, e.who.session.as_deref() == Some("s-1"));
            assert!(found.iter().all(|e| who(e) == (Role::Center, true)), "{name}");
        }
        Ok(())
    }

    #[test]
    fn an_unreadable_answer_gives_retry_once_and_then_gives_up() -> R {
        let (_dir, mut core, plan, case) = stuck("unreadable", &[InList, Running, Stuck])?;
        let got = handle_answer(&mut core, "web", &plan, "s-1", &case, false, false, "hm");
        assert!(matches!(&got, Reply::Retry(m) if m.contains("not accepted") && m.contains(ANSWER_FORMAT)));
        assert_eq!(
            open_cases(core.events_after(0), "web", &plan),
            std::slice::from_ref(&case)
        );
        let got = handle_answer(&mut core, "web", &plan, "s-1", &case, true, false, "hm");
        assert_eq!(got, Reply::GaveUp);
        assert_eq!(open_cases(core.events_after(0), "web", &plan), []);
        Ok(())
    }

    #[test]
    fn a_gap_line_is_recorded_and_the_decision_applied() -> R {
        let (_dir, mut core, plan, case) = stuck("gap", &[InList, Running])?;
        let text = "GAP: {\"title\":\"no rule\",\"rule\":\"R-014\"}\nDECISION: rework\n{\"note\": \"again\"}";
        let got = handle_answer(&mut core, "web", &plan, "s-1", &case, false, false, text);
        assert!(matches!(got, Reply::Done(_)));
        let mut events = core.events_after(0).iter();
        assert!(events.any(|r| r.event().kind == "plan_item_added"));
        Ok(())
    }

    #[test]
    fn a_research_line_is_recorded_and_an_unknown_reliance_refuses_the_answer() -> R {
        let (_dir, mut core, plan, case) = stuck("research", &[InList, Running])?;
        let text = "RESEARCH: {\"question\":\"q\",\"relies_on\":\"P-9\"}\nDECISION: rework\n{\"note\": \"again\"}";
        let got = handle_answer(&mut core, "web", &plan, "s-1", &case, false, false, text);
        assert!(matches!(&got, Reply::Retry(m) if m.contains("P-9")));
        assert_eq!(pending(core.events_after(0), "web"), []);
        let text = text.replace("P-9", "R-016");
        let got = handle_answer(&mut core, "web", &plan, "s-1", &case, true, false, &text);
        assert!(matches!(got, Reply::Done(_)));
        assert_eq!(pending(core.events_after(0), "web").len(), 1);
        Ok(())
    }

    #[test]
    fn an_end_wave_line_asks_to_end_the_started_wave_and_without_one_refuses_the_answer() -> R {
        let (_dir, mut core, plan, case) = stuck("endwave", &[InList, Running])?;
        let text = "END_WAVE: {\"reason\":\"enough\"}\nDECISION: rework\n{\"note\": \"again\"}";
        let got = handle_answer(&mut core, "web", &plan, "s-1", &case, false, false, text);
        assert!(matches!(&got, Reply::Retry(m) if m.contains("no started wave")));
        let started = WaveEvent {
            kind: WaveEventKind::Started,
            wave: 3,
        };
        record_wave(&mut core, "web", started, &[])?;
        let got = handle_answer(&mut core, "web", &plan, "s-1", &case, true, false, text);
        assert_eq!(got, Reply::Done(vec![Signal::Rework { unit: "U-1".into() }]));
        let mut events = core.events_after(0).iter().map(|r| r.event());
        let asked = events.find(|e| e.kind == "wave_end_asked").ok_or("not asked")?;
        assert_eq!(asked.data, Some(json!({"wave": 3, "reason": "enough"})));
        Ok(())
    }

    #[test]
    fn a_duplicate_is_applied_and_an_unknown_item_records_nothing() -> R {
        let (_dir, mut core, _, case) = stuck("duplicate", &[InList, Running, Stuck])?;
        let items = "item=[{id='P',title='t',wave=1},{id='P-2',title='kept',wave=1}]";
        let plan = parse_plan(&format!("{items}\n{PLAN}")).map_err(|e| format!("{e:?}"))?;
        let before = core.events_after(0).len();
        let refused = apply_duplicate(&mut core, "web", "s-1", &plan, &case, "P-9", "same");
        assert!(matches!(refused, Err(ApplyError::Refused(r)) if r.contains("P-9")));
        assert_eq!(core.events_after(0).len(), before);
        let text = "DECISION: duplicate\n{\"of\":\"P-2\",\"reason\":\"same\"}";
        let got = handle_answer(&mut core, "web", &plan, "s-1", &case, false, false, text);
        assert_eq!(got, Reply::Done(Vec::new()));
        let events = core.events_after(0);
        let new: Vec<_> = events.iter().skip(before).map(|r| r.event()).collect();
        let decision = json!({"outcome": "duplicate", "of": "P-2", "reason": "same", "case": "stuck"});
        assert_eq!(new[0].data, Some(decision));
        let mark = json!({"item": "P", "of": "P-2", "reason": "same"});
        assert!(
            new.iter()
                .any(|e| e.kind == "plan_item_duplicate" && e.data.as_ref() == Some(&mark))
        );
        assert_eq!(State::from_events(events).status_in("web", "U-1"), Some(Dropped));
        Ok(())
    }

    #[test]
    fn a_wait_is_applied_and_a_question_case_refuses_it() -> R {
        let (_dir, mut core, _, mut case) = stuck("wait", &[InList, Running, Stuck])?;
        let second = "[[unit]]\nid='U-2'\nitem='P'\ntitle='t'\nfiles=[]\nsize=1\nwhat='w'\n";
        let plan = parse_plan(&format!("{PLAN}{second}")).map_err(|e| format!("{e:?}"))?;
        let text = "DECISION: wait\n{\"after\":[\"U-2\"],\"reason\":\"later\"}";
        let kind = case.kind;
        case.kind = CaseKind::Question;
        let got = handle_answer(&mut core, "web", &plan, "s-1", &case, false, false, text);
        assert!(matches!(&got, Reply::Retry(m) if m.contains("only answer or ask")));
        case.kind = kind;
        let got = handle_answer(&mut core, "web", &plan, "s-1", &case, true, false, text);
        assert_eq!(got, Reply::Done(Vec::new()));
        let view = with_fixes(&plan, core.events_after(0), "web");
        assert!(view.units.iter().any(|u| u.id == "U-1" && u.deps == ["U-2"]));
        assert_eq!(
            State::from_events(core.events_after(0)).status_in("web", "U-1"),
            Some(InList)
        );
        Ok(())
    }

    #[test]
    fn an_undepend_removes_a_dead_dependency_and_only_for_its_case() -> R {
        let (_dir, mut core, _, mut case) = stuck("undepend", &[InList])?;
        let units = "[[unit]]\nid='U-2'\nitem='P'\ntitle='t'\nfiles=[]\nsize=1\nwhat='w'\n";
        let waiting = PLAN.replace("files=[]", "deps=['U-2']\nfiles=[]");
        let plan = parse_plan(&format!("{waiting}{units}")).map_err(|e| format!("{e:?}"))?;
        let proof = MoveProof {
            merged: false,
            full_run_green: false,
        };
        for to in [InList, Dropped] {
            record_move_in(&mut core, "web", "U-2", to, Role::Center, &proof).map_err(|e| format!("{e:?}"))?;
        }
        let text = "DECISION: undepend\n{\"deps\":[\"U-2\"],\"reason\":\"gone\"}";
        let got = handle_answer(&mut core, "web", &plan, "s-1", &case, false, false, text);
        assert!(
            matches!(&got, Reply::Retry(m) if m.contains("only a dependency_dropped")),
            "{got:?}"
        );
        case.kind = CaseKind::DependencyDropped;
        let other = text.replace("U-2", "U-3");
        let got = handle_answer(&mut core, "web", &plan, "s-1", &case, false, false, &other);
        assert!(matches!(&got, Reply::Retry(m) if m.contains("U-3")), "{got:?}");
        let got = handle_answer(&mut core, "web", &plan, "s-1", &case, true, false, text);
        assert_eq!(got, Reply::Done(Vec::new()));
        let view = with_fixes(&plan, core.events_after(0), "web");
        assert!(view.units.iter().any(|u| u.id == "U-1" && u.deps.is_empty()));
        Ok(())
    }

    #[test]
    fn an_uncomposed_case_refuses_a_rework_and_takes_a_compose() -> R {
        let (_dir, mut core, _, mut case) = stuck("uncomposed", &[])?;
        let plan = parse_plan("wave=1\nitem=[{id='P',title='t',wave=1}]\n").map_err(|e| format!("{e:?}"))?;
        case.unit = "P".into();
        case.kind = CaseKind::Uncomposed;
        let text = "DECISION: rework\n{\"note\": \"again\"}";
        let got = handle_answer(&mut core, "web", &plan, "s-1", &case, false, false, text);
        assert!(matches!(&got, Reply::Retry(m) if m.contains("only compose or ask")));
        let text = r#"DECISION: compose
{"units":[{"title":"t","what":"w","files":["a.rs"],"size":1,"check":"cargo test"}]}"#;
        let got = handle_answer(&mut core, "web", &plan, "s-1", &case, true, false, text);
        assert_eq!(got, Reply::Done(Vec::new()));
        Ok(())
    }

    #[test]
    fn a_question_case_takes_an_answer_and_no_other_case_does() -> R {
        let (_dir, mut core, plan, mut case) = stuck("question", &[InList, Running])?;
        let data = json!({"session": "7", "questions": []});
        let asked = draft_in("web", "executor_question", Role::Executor, Some("U-1"), data);
        case.seq = core.record(asked)?.event().seq;
        let answer = "DECISION: answer\n{\"text\": \"yes\"}";
        let got = handle_answer(&mut core, "web", &plan, "s-1", &case, false, false, answer);
        assert!(matches!(&got, Reply::Retry(m) if m.contains("only a question case")));
        case.kind = CaseKind::Question;
        let rework = "DECISION: rework\n{\"note\": \"again\"}";
        let got = handle_answer(&mut core, "web", &plan, "s-1", &case, false, false, rework);
        assert!(matches!(&got, Reply::Retry(m) if m.contains("only answer or ask")));
        let before = core.events_after(0).len();
        let got = handle_answer(&mut core, "web", &plan, "s-1", &case, true, false, answer);
        assert_eq!(got, Reply::Done(Vec::new()));
        let new: Vec<_> = core.events_after(0).iter().skip(before).map(|r| r.event()).collect();
        let [answered, decision, ..] = new.as_slice() else {
            return Err("two events expected".into());
        };
        assert_eq!(answered.kind, "executor_question_answered");
        assert_eq!(
            (answered.who.role, answered.unit.as_deref()),
            (Role::Program, Some("U-1"))
        );
        assert_eq!(answered.data, Some(json!({"session": "7", "answer": "yes"})));
        assert_eq!(
            (decision.kind.as_str(), decision.cause),
            ("center_decision", Some(case.seq))
        );
        assert_eq!(decision.data, Some(json!({"outcome": "answer", "case": "question"})));
        let before = core.events_after(0).len();
        let got = handle_answer(&mut core, "web", &plan, "s-1", &case, false, true, "boom");
        assert_eq!(got, Reply::GaveUp);
        let mut new = core.events_after(0).iter().skip(before).map(|r| r.event());
        let want = json!({"session": "7", "answer": NO_ANSWER});
        assert!(new.any(|e| e.kind == "executor_question_answered" && e.data.as_ref() == Some(&want)));
        Ok(())
    }

    #[test]
    fn a_start_refused_case_takes_a_rework_with_a_note_and_an_answer_with_text() -> R {
        let rework = "DECISION: rework\n{\"note\": \"again\"}";
        for (row, text) in [rework, "DECISION: answer\n{\"text\": \"retry\"}"]
            .into_iter()
            .enumerate()
        {
            let (_dir, mut core, plan, _) = stuck(&format!("refused-{row}"), &[InList])?;
            for _ in 0..2 {
                let data = json!({"reason": "no folder"});
                core.record(draft_in(
                    "web",
                    "session_start_rejected",
                    Role::Program,
                    Some("U-1"),
                    data,
                ))?;
            }
            let case = open_cases(core.events_after(0), "web", &plan).pop().ok_or("no case")?;
            assert_eq!(case.kind, CaseKind::StartRefused, "row {row}");
            let got = handle_answer(&mut core, "web", &plan, "s-1", &case, true, false, text);
            assert_eq!(got, Reply::Done(Vec::new()), "row {row}");
            let mut events = core.events_after(0).iter().map(|r| r.event());
            let decision = events.rfind(|e| e.kind == "center_decision").ok_or("no decision")?;
            assert_eq!(decision.cause, Some(case.seq), "row {row}");
            assert_eq!(open_cases(core.events_after(0), "web", &plan), [], "row {row}");
        }
        let merged = [
            InList,
            Running,
            UnitStatus::AtGate,
            UnitStatus::InMergeQueue,
            UnitStatus::Merged,
        ];
        let (_dir, mut core, plan, mut case) = stuck("refused-merged", &merged)?;
        case.kind = CaseKind::StartRefused;
        let got = handle_answer(&mut core, "web", &plan, "s-1", &case, false, false, rework);
        assert!(
            matches!(&got, Reply::Retry(m) if m.contains("cannot be reworked")),
            "{got:?}"
        );
        Ok(())
    }

    #[test]
    fn a_no_rule_case_takes_only_an_answer_and_records_the_proposal() -> R {
        let (_dir, mut core, plan, _) = stuck("norule", &[InList, Running])?;
        let data = json!({"tool": "WebFetch"});
        core.record(draft_in("web", "permission_no_rule", Role::Executor, Some("U-1"), data))?;
        let case = open_cases(core.events_after(0), "web", &plan).pop().ok_or("no case")?;
        assert_eq!(case.kind, CaseKind::NoRule);
        let ask = "DECISION: ask\n{\"question\": \"q\", \"options\": [\"a\", \"b\"], \"recommended\": 0}";
        let got = handle_answer(&mut core, "web", &plan, "s-1", &case, false, false, ask);
        assert!(matches!(&got, Reply::Retry(m) if m.contains("a no_rule case accepts only answer")));
        let answer = "DECISION: answer\n{\"text\": \"deny: not needed\"}";
        let got = handle_answer(&mut core, "web", &plan, "s-1", &case, true, false, answer);
        assert_eq!(got, Reply::Done(Vec::new()));
        let mut events = core.events_after(0).iter().map(|r| r.event());
        let proposed = events.find(|e| e.kind == "rule_proposed").ok_or("no proposal")?;
        assert_eq!(
            (proposed.who.role, proposed.unit.as_deref()),
            (Role::Program, Some("U-1"))
        );
        assert_eq!(
            proposed.data,
            Some(json!({"tool": "WebFetch", "proposal": "deny: not needed"}))
        );
        assert_eq!(open_cases(core.events_after(0), "web", &plan), []);
        Ok(())
    }

    #[test]
    fn a_proposal_becomes_a_case_and_its_edit_answer_a_unit() -> R {
        let (_dir, mut core, plan, other) = stuck("edit", &[InList, Running])?;
        record_findings(&mut core, "web", "U-1", "abc", "FINDING: a.rs | 9 | fix it | test")?;
        let case = open_cases(core.events_after(0), "web", &plan).pop().ok_or("no case")?;
        let seq = core.next_seq()? - 1;
        assert_eq!(
            (case.unit.as_str(), case.kind, case.seq),
            ("U-1-F1", CaseKind::Edit, seq)
        );
        assert_eq!(open_cases(core.events_after(0), "other", &plan), []);
        let prompt = case_prompt(core.events_after(0), "web", &plan, &case, &[], "/code");
        for part in [
            "Case: edit\n",
            "\"what\":\"fix it\"",
            "Origin unit U-1: t\n",
            "Setting small_edit_lines: 30\n",
            "accepts only DECISION: edit",
        ] {
            assert!(prompt.contains(part), "{part}: {prompt}");
        }
        let edit = r#"DECISION: edit
{"small":true,"title":"t","what":"w","files":["a.rs"],"size":9,"check":"cargo test"}"#;
        let got = handle_answer(&mut core, "web", &plan, "s-1", &other, false, false, edit);
        assert!(matches!(&got, Reply::Retry(m) if m.contains("only an edit case accepts edit")));
        let rework = "DECISION: rework\n{\"note\": \"again\"}";
        let got = handle_answer(&mut core, "web", &plan, "s-1", &case, false, false, rework);
        assert!(matches!(&got, Reply::Retry(m) if m.contains("an edit case accepts only edit")));
        let got = handle_answer(&mut core, "web", &plan, "s-1", &case, true, false, edit);
        assert_eq!(got, Reply::Done(Vec::new()));
        let view = with_fixes(&plan, core.events_after(0), "web");
        assert!(view.units.iter().any(|u| u.id == "U-1-F1" && u.item == "P"));
        assert_eq!(open_cases(core.events_after(0), "web", &plan), []);
        Ok(())
    }

    #[test]
    fn a_declined_version_case_shows_the_reason_and_takes_an_answer() -> R {
        let (_dir, mut core, plan, _) = stuck("declined", &[])?;
        let data = json!({"version": "1.2.0", "reason": "too slow"});
        core.record(draft_in("web", "version_declined", Role::Program, None, data))?;
        let case = open_cases(core.events_after(0), "web", &plan).pop().ok_or("no case")?;
        let prompt = case_prompt(core.events_after(0), "web", &plan, &case, &[], "/code");
        for part in [
            "Case: declined_version\n",
            "Version 1.2.0\n",
            "The owner's reason: too slow\n",
            "The owner said no to this version; decide whether something is to be corrected.",
            "DECISION: compose the units of the correction",
        ] {
            assert!(prompt.contains(part), "{part}: {prompt}");
        }
        let rework = "DECISION: rework\n{\"note\": \"again\"}";
        let got = handle_answer(&mut core, "web", &plan, "s-1", &case, false, false, rework);
        assert!(
            matches!(&got, Reply::Retry(m) if m.contains("a declined_version case accepts only compose or answer"))
        );
        let answer = "DECISION: answer\n{\"text\": \"nothing to change\"}";
        let got = handle_answer(&mut core, "web", &plan, "s-1", &case, true, false, answer);
        assert_eq!(got, Reply::Done(Vec::new()));
        let mut events = core.events_after(0).iter().map(|r| r.event());
        let decision = events.find(|e| e.kind == "center_decision").ok_or("no decision")?;
        let want = json!({"outcome": "answer", "text": "nothing to change", "case": "declined_version"});
        assert_eq!(decision.data, Some(want));
        assert_eq!(open_cases(core.events_after(0), "web", &plan), []);
        Ok(())
    }

    #[test]
    fn a_view_finished_case_takes_compose_with_the_view_parent_and_an_answer() -> R {
        let (_dir, mut core, plan, other) = stuck("viewfinished", &[])?;
        let data = json!({"id": "view-1", "finished_code": ["U-9"]});
        core.record(draft_in("web", "view_impact", Role::Program, None, data))?;
        let case = open_cases(core.events_after(0), "web", &plan).pop().ok_or("no case")?;
        assert_eq!((case.unit.as_str(), case.kind), ("view:view-1", CaseKind::ViewFinished));
        let unit = r#"{"title": "t", "what": "w", "files": ["a.rs"], "size": 5, "check": "cargo test"}"#;
        let compose = format!("DECISION: compose\n{{\"units\": [{unit}]}}");
        let got = handle_answer(&mut core, "web", &plan, "s-1", &other, false, false, &compose);
        assert!(matches!(&got, Reply::Retry(m) if m.contains("compose")), "{got:?}");
        let got = handle_answer(&mut core, "web", &plan, "s-1", &case, false, false, &compose);
        assert_eq!(got, Reply::Done(Vec::new()));
        let events = core.events_after(0);
        let mut changes = events.iter().map(|r| r.event()).filter(|e| e.kind == "plan_change");
        let item = changes.next().and_then(|e| e.data.as_ref()).ok_or("no item")?;
        assert_eq!(item["parent"], json!(["view:view-1"]));
        let unit = changes.next().and_then(|e| e.data.as_ref()).ok_or("no unit")?;
        assert_eq!(
            (&unit["item"], &unit["parent"]),
            (&json!("fix-view-1-1"), &json!(["fix-view-1"]))
        );
        let decision = events.iter().map(|r| r.event()).find(|e| e.kind == "center_decision");
        assert_eq!(decision.and_then(|e| e.cause), Some(case.seq));
        let view = crate::planview::view(&plan, events, "web", &[]);
        assert!(
            view.rejects.iter().all(|r| r.item != "fix-view-1"),
            "{:?}",
            view.rejects
        );
        let unit = view
            .plan
            .units
            .iter()
            .find(|u| u.id == "fix-view-1-1")
            .ok_or("no unit")?;
        assert_eq!(unit.item, "fix-view-1");
        assert!(view.plan.items.iter().any(|i| i.id == "fix-view-1"));
        assert_eq!(open_cases(core.events_after(0), "web", &plan), []);
        Ok(())
    }

    #[test]
    fn a_text_answer_closes_a_view_finished_case_without_units() -> R {
        let (_dir, mut core, plan, _) = stuck("viewanswer", &[])?;
        let data = json!({"id": "view-1", "finished_code": ["U-9"]});
        core.record(draft_in("web", "view_impact", Role::Program, None, data))?;
        let case = open_cases(core.events_after(0), "web", &plan).pop().ok_or("no case")?;
        let answer = "DECISION: answer\n{\"text\": \"the code stands\"}";
        let got = handle_answer(&mut core, "web", &plan, "s-1", &case, false, false, answer);
        assert_eq!(got, Reply::Done(Vec::new()));
        let mut kinds = core.events_after(0).iter().map(|r| r.event().kind.clone());
        assert!(kinds.all(|k| k != "plan_change"));
        assert_eq!(open_cases(core.events_after(0), "web", &plan), []);
        Ok(())
    }

    #[test]
    fn a_refused_rebaseline_case_takes_an_answer_and_refuses_a_compose() -> R {
        let (_dir, mut core, plan, _) = stuck("rebaseline", &[])?;
        let data = json!({"requirements_sha256": "abc", "review": "R-9 is vague"});
        core.record(draft_in("web", "rebaseline_refused", Role::Program, None, data))?;
        let case = open_cases(core.events_after(0), "web", &plan).pop().ok_or("no case")?;
        assert_eq!(case.kind, CaseKind::RebaselineRefused);
        let unit = r#"{"title": "t", "what": "w", "files": ["a.rs"], "size": 5, "check": "cargo test"}"#;
        let compose = format!("DECISION: compose\n{{\"units\": [{unit}]}}");
        let got = handle_answer(&mut core, "web", &plan, "s-1", &case, false, false, &compose);
        assert!(
            matches!(&got, Reply::Retry(m) if m.contains("rebaseline_refused")),
            "{got:?}"
        );
        let answer = "DECISION: answer\n{\"text\": \"nothing to change\"}";
        let got = handle_answer(&mut core, "web", &plan, "s-1", &case, true, false, answer);
        assert_eq!(got, Reply::Done(Vec::new()));
        assert_eq!(open_cases(core.events_after(0), "web", &plan), []);
        Ok(())
    }

    #[test]
    fn a_cut_refused_for_good_holds_a_due_unit_without_an_item() -> R {
        let cut = "DECISION: cut\n{\"reason\": \"r\", \"parts\": []}";
        let runs: [(&str, &[UnitStatus], usize); 3] = [
            ("held-running", &[InList, Running], 3),
            ("held-stuck", &[InList, Running, Stuck], 3),
            ("held-not-due", &[InList, Running], 2),
        ];
        for (name, path, reds) in runs {
            let (_dir, mut core, plan, case) = stuck(name, path)?;
            for _ in 0..reds {
                let red = json!({"outcome": "red", "failed_steps": ["test"]});
                core.record(draft_in("web", "run_finished", Role::Program, Some("U-1"), json!({})))?;
                core.record(draft_in("web", "gate_result", Role::Program, Some("U-1"), red))?;
            }
            let got = handle_answer(&mut core, "web", &plan, "s-1", &case, false, false, cut);
            assert!(matches!(got, Reply::Retry(_)), "{name}: {got:?}");
            assert_eq!(waiting_from_events(core.events_after(0)), [], "{name}");
            let got = handle_answer(&mut core, "web", &plan, "s-1", &case, true, false, cut);
            assert_eq!(got, Reply::GaveUp, "{name}");
            let events = core.events_after(0);
            let titles: Vec<_> = waiting_from_events(events).into_iter().map(|i| i.title).collect();
            let status = State::from_events(events).status_in("web", "U-1");
            if reds < 3 {
                assert_eq!((status, titles), (Some(Running), Vec::new()), "{name}");
                continue;
            }
            assert_eq!(status, Some(Stuck), "{name}");
            assert!(titles.is_empty(), "{name}");
            let held = events.iter().map(|r| r.event()).filter(|e| e.kind == "unit_held");
            let data: Vec<_> = held.filter_map(|e| e.data.clone()).collect();
            assert_eq!(data, [json!({"reason": "cut_refused", "failures": 3})], "{name}");
            let open = open_cases(events, "web", &plan);
            assert_eq!(
                open.iter().map(|c| (c.unit.as_str(), c.kind)).collect::<Vec<_>>(),
                [("U-1", CaseKind::Stuck)],
                "{name}"
            );
        }
        Ok(())
    }

    #[test]
    fn an_errored_turn_gives_up() -> R {
        let (_dir, mut core, plan, case) = stuck("errored", &[InList, Running, Stuck])?;
        let got = handle_answer(&mut core, "web", &plan, "s-1", &case, false, true, "boom");
        assert_eq!(got, Reply::GaveUp);
        assert_eq!(open_cases(core.events_after(0), "web", &plan), []);
        Ok(())
    }

    #[test]
    fn a_give_up_of_the_live_shape_reaches_the_owner() -> R {
        let (_dir, mut core, _, _) = stuck("live-shape", &[InList, Running])?;
        for (from, to) in [("U-A", "U-B"), ("U-B", "U-1")] {
            let data = json!({"outcome": "cut", "ids": [to]});
            core.record(draft_in("web", "center_decision", Role::Center, Some(from), data))?;
        }
        let seq = core.events_after(0).last().map(|r| r.event().seq).ok_or("no events")?;
        let case = Case {
            unit: "U-1".into(),
            kind: CaseKind::RunFailed,
            seq,
        };
        let mut called = draft_in(
            "web",
            "center_called",
            Role::Program,
            Some("U-1"),
            json!({"case": "run_failed"}),
        );
        called.cause = Some(seq);
        core.record(called)?;
        let plan = parse_plan(PLAN).map_err(|e| format!("{e:?}"))?;
        let part = "{\"title\": \"t\", \"what\": \"w\", \"files\": [\"a.rs\"], \"size\": 1, \"check\": \"cargo test\"}";
        let text = format!("DECISION: cut\n{{\"reason\": \"r\", \"parts\": [{part}, {part}]}}");
        let got = handle_answer(&mut core, "web", &plan, "s-1", &case, false, false, &text);
        assert!(
            matches!(&got, Reply::Retry(m) if m.contains("2 cuts in a row")),
            "{got:?}"
        );
        let got = handle_answer(&mut core, "web", &plan, "s-1", &case, true, false, &text);
        assert_eq!(got, Reply::GaveUp);
        assert_eq!(record_exhausted_items(&mut core, "web", &plan)?, 1);
        let events = core.events_after(0);
        let items = waiting_from_events(events);
        let [item] = items.as_slice() else {
            return Err(format!("not one item: {items:?}").into());
        };
        assert_eq!(item.waits_unit.as_deref(), Some("U-1"));
        assert_eq!(
            State::from_events(events).status_in("web", "U-1"),
            Some(UnitStatus::WaitsAnswer)
        );
        assert_eq!(open_cases(events, "web", &plan), []);
        let data = json!({"item_id": item.id, "unit_to_release": item.waits_unit});
        core.record(draft_in("web", "inbox_item_answered", Role::Program, None, data))?;
        let cases = open_cases(core.events_after(0), "web", &plan);
        assert_eq!(cases.iter().map(|c| c.kind).collect::<Vec<_>>(), [CaseKind::Answered]);
        Ok(())
    }

    #[test]
    fn every_give_up_path_of_a_run_failed_case_gives_one_item() -> R {
        let rework = "DECISION: rework\n{\"note\": \"again\"}";
        for (name, is_error, broken) in [("error", true, false), ("failed", false, true)] {
            let (_dir, mut core, plan, _) = stuck(name, &[InList, Running])?;
            let seq = core.events_after(0).last().map(|r| r.event().seq).ok_or("no events")?;
            let case = Case {
                unit: "U-1".into(),
                kind: CaseKind::RunFailed,
                seq,
            };
            let mut called = draft_in(
                "web",
                "center_called",
                Role::Program,
                Some("U-1"),
                json!({"case": "run_failed"}),
            );
            called.cause = Some(seq);
            core.record(called)?;
            if broken {
                core.record(draft_in("web", "setting_changed", Role::Owner, None, json!({})))?;
            }
            let got = handle_answer(&mut core, "web", &plan, "s-1", &case, false, is_error, rework);
            assert_eq!(got, Reply::GaveUp, "{name}");
            assert_eq!(record_exhausted_items(&mut core, "web", &plan)?, 1, "{name}");
            assert_eq!(waiting_from_events(core.events_after(0)).len(), 1, "{name}");
        }
        Ok(())
    }
}
