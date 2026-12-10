//! Build loop: how a run ends: a gate result with the review verdict, red diff checks, no hand-in or an unclear view (R-050, R-133, R-058, R-015, R-019).

use crate::active::{ActiveKind, record_active_ended};
use crate::base::draft_in;
use crate::buildloop::{LoopError, StepOutcome, is_running};
use crate::counteract::{counteract, hold_at_limit};
use crate::findings::record_findings_for;
use crate::gatepath::{GateInput, settle_unit_gate};
use crate::gateresult::record_gate_result;
use crate::linestart::open_run;
use crate::pick::LoopContext;
use crate::runevents::record_run_finished;
use crate::status::record_move_in;
use crate::systemgate::{CommitSettled, record_system_mark, system_store};
use crate::unitcounter::unit_counter;
use kapel_core::core::Core;
use kapel_device::card::Os;
use kapel_gate::counter::CounterAction;
use kapel_gate::mark::{Fingerprint, GateMark};
use kapel_gate::review::Verdict;
use kapel_gate::steps::{Gate, StepResult};
use kapel_model::{Role, RunOutcome, UnitStatus};
use kapel_plan::MoveProof;
use serde_json::json;

/// Finishes the open run of a running unit with this outcome, ends its line and moves the unit to `to`.
pub(crate) fn end_run(
    core: &mut Core,
    project: &str,
    unit: &str,
    outcome: RunOutcome,
    to: UnitStatus,
) -> Result<(), LoopError> {
    let events = core.events_after(0);
    let Some((run, device)) = open_run(events, project, unit).filter(|_| is_running(events, project, unit)) else {
        return Err(LoopError::NotRunning(unit.to_string()));
    };
    record_run_finished(core, project, run, unit, Some(&device), outcome)?;
    record_active_ended(core, project, ActiveKind::Line, &run.0.to_string())?;
    let proof = MoveProof {
        merged: false,
        full_run_green: false,
    };
    record_move_in(core, project, unit, to, Role::Program, &proof)?;
    Ok(())
}

/// Ends the run of a unit whose executor handed nothing in: the run has no result and the unit is stuck, which goes
/// to the center. The caller batches the step (R-099).
pub(crate) fn no_hand_in(core: &mut Core, project: &str, unit: String) -> Result<StepOutcome, LoopError> {
    end_run(core, project, &unit, RunOutcome::NoResult, UnitStatus::Stuck)?;
    hold_at_limit(core, project, &unit, "no_hand_in")?;
    Ok(StepOutcome::NeedsCenter { unit })
}

/// Records the question of an unclear view, ends the unit's run with no result and leaves the unit waiting for an
/// answer, which goes to the center; a unit at its limit is held as stuck instead. A blank question is refused. The caller batches the step (R-019, R-099).
pub(crate) fn unclear(core: &mut Core, project: &str, unit: String, question: &str) -> Result<StepOutcome, LoopError> {
    if question.trim().is_empty() {
        return Err(LoopError::BlankQuestion(unit));
    }
    let data = json!({"question": question});
    core.record(draft_in(project, "executor_unclear", Role::Program, Some(&unit), data))?;
    let to = match unit_counter(core.events_after(0), project, &unit)?.action {
        CounterAction::Continue => UnitStatus::WaitsAnswer,
        _ => UnitStatus::Stuck,
    };
    end_run(core, project, &unit, RunOutcome::NoResult, to)?;
    hold_at_limit(core, project, &unit, "unclear")?;
    Ok(StepOutcome::NeedsCenter { unit })
}

/// Ends the run of a running unit with the gate of `system`, records that system's mark and settles the unit by the
/// journalled marks over the required systems; the review's findings of a commit that enters the merge queue become edit proposals (R-051). A unit left waiting for a further system goes to the center: its run
/// is over and the loop has no other source of that result. The caller batches the step (R-099).
pub(crate) fn gated(
    core: &mut Core,
    ctx: &LoopContext,
    input: &GateInput,
    system: Os,
    gate: &Gate,
    verdict: &Verdict,
) -> Result<StepOutcome, LoopError> {
    let mark = GateMark::from_gate(gate, Fingerprint::of(input.commit, input.env_version));
    end_run(core, ctx.project, input.unit, mark.outcome(), UnitStatus::AtGate)?;
    let mut store = system_store(core.events_after(0))?;
    record_system_mark(core, ctx.project, &mut store, input.unit, system, mark)?;
    let settled = settle_unit_gate(core, input, &store, ctx.settings, &ctx.plan.settings, verdict)?;
    let unit = input.unit.to_string();
    if settled == CommitSettled::Settled(UnitStatus::InMergeQueue) {
        let notes = crate::ruleunit::is_rule_unit(ctx.plan, input.unit);
        record_findings_for(core, ctx.project, input.unit, input.commit, verdict.text(), notes)?;
        return Ok(StepOutcome::Queued { unit });
    }
    counteract(core, ctx.project, &unit)?;
    Ok(StepOutcome::NeedsCenter { unit })
}

/// Ends the run of a unit red on its diff checks: records the gate result of `steps` for `tip` and makes the unit
/// running again. No review ran, so no verdict is recorded. Steps that are all green are refused. The caller batches the step (R-050, R-099).
pub(crate) fn diff_red(
    core: &mut Core,
    project: &str,
    unit: String,
    steps: Vec<StepResult>,
    tip: Fingerprint,
) -> Result<StepOutcome, LoopError> {
    if steps.iter().all(|step| step.exit == Some(0)) {
        return Err(LoopError::NoFailedStep(unit));
    }
    let mark = GateMark::from_gate(&Gate { steps }, tip.clone());
    end_run(core, project, &unit, RunOutcome::Red, UnitStatus::AtGate)?;
    record_gate_result(core, project, &unit, &mark, &tip)?;
    let proof = MoveProof {
        merged: false,
        full_run_green: false,
    };
    record_move_in(core, project, &unit, UnitStatus::Running, Role::Program, &proof)?;
    counteract(core, project, &unit)?;
    Ok(StepOutcome::NeedsCenter { unit })
}

#[cfg(test)]
mod tests {
    use crate::active::active_now;
    use crate::base::draft_in;
    use crate::buildloop::tests::{PLAN, StandIn};
    use crate::buildloop::{LoopError, Signal, StepOutcome, step};
    use crate::centeranswer::About;
    use crate::centerapply::apply_rework;
    use crate::centerask::apply_ask;
    use crate::centercase::{Case, CaseKind, open_cases};
    use crate::centerfacts::case_prompt;
    use crate::gatepath::GatePathError;
    use crate::giveout::GiveOutInputs;
    use crate::inbox::record_item;
    use crate::linestart::open_run;
    use crate::pick::LoopContext;
    use crate::settingslog::change_setting;
    use crate::status::record_move_in;
    use crate::systemgate::RequiredSettingError;
    use crate::testdir::TestDir;
    use crate::unitcounter::unit_counter;
    use crate::unitdiff::tests::{commit, repository};
    use kapel_core::core::Core;
    use kapel_device::card::Os;
    use kapel_gate::mark::Fingerprint;
    use kapel_gate::review::{ReviewerFacts, Verdict};
    use kapel_gate::steps::{Gate, StepResult};
    use kapel_journal::State;
    use kapel_metrics::settings::Settings;
    use kapel_model::{Role, RunOutcome, UnitStatus};
    use kapel_plan::{MoveProof, PlanFile, UsageReading, parse_plan};
    use kapel_runs::run::RunId;
    use kapel_word::{InboxItem, InboxKind};
    use serde_json::json;
    use std::error::Error;
    use std::path::Path;

    /// The build loop over [`PLAN`] on a real journal.
    struct GatedLoop {
        core: Core,
        plan: PlanFile,
        inputs: GiveOutInputs,
        settings: Settings,
        _dir: TestDir,
    }

    impl GatedLoop {
        fn new(name: &str, settings: Settings) -> Result<Self, Box<dyn Error>> {
            let dir = TestDir::new("gated", name)?;
            Ok(Self {
                core: Core::open(&dir.join("j.jsonl"))?,
                plan: parse_plan(PLAN).map_err(|e| format!("{e:?}"))?,
                inputs: GiveOutInputs {
                    base_tip: Some("abc".into()),
                    env_version_checked: true,
                    known_requirements: vec!["R-1".into()],
                },
                settings,
                _dir: dir,
            })
        }

        fn cases(&self) -> Vec<Case> {
            open_cases(self.core.events_after(0), "demo", &self.plan)
        }

        fn send(&mut self, signal: Signal) -> Result<Vec<StepOutcome>, LoopError> {
            let ctx = LoopContext {
                plan: &self.plan,
                project: "demo",
                inputs: &self.inputs,
                settings: &self.settings,
                running_subcenters: &[],
                now_ms: 0,
            };
            let reading = UsageReading { percent: 10 };
            step(&mut self.core, &ctx, &mut StandIn(None), reading, signal)
        }
    }

    /// The verdict of a fresh reviewer on `tip`.
    fn reviewed(tip: &str, accepted: bool, text: &str) -> Result<Verdict, Box<dyn Error>> {
        let facts = ReviewerFacts {
            reviewer_session: "r".into(),
            executor_session: "e".into(),
            reviewer_started_at: 2,
            commit_at: 1,
            history_items: 0,
        };
        let verdict = Verdict::record(&facts, Fingerprint::of(tip, "1"), accepted, text);
        Ok(verdict.map_err(|e| format!("{e:?}"))?)
    }

    /// A green Linux gate of U-1 for `tip` of `repo`, with an accepted review.
    fn green_linux(repo: &Path, base: &str, tip: &str) -> Result<Signal, Box<dyn Error>> {
        let passed = StepResult {
            name: "test".into(),
            exit: Some(0),
        };
        Ok(Signal::Gated {
            unit: "U-1".into(),
            repo: repo.to_path_buf(),
            base: base.into(),
            commit: tip.into(),
            env_version: "1".into(),
            system: Os::Linux,
            gate: Gate { steps: vec![passed] },
            verdict: reviewed(tip, true, "text")?,
        })
    }

    #[test]
    fn no_hand_in_leaves_the_unit_stuck_and_is_answered_once() -> Result<(), Box<dyn Error>> {
        let mut run = GatedLoop::new("no-hand-in", Settings::default())?;
        run.send(Signal::Next).map_err(|e| format!("{e:?}"))?;
        let signal = Signal::NoHandIn { unit: "U-1".into() };
        let done = run.send(signal.clone()).map_err(|e| format!("{e:?}"))?;
        assert_eq!(done, [StepOutcome::NeedsCenter { unit: "U-1".into() }]);
        let events = run.core.events_after(0);
        assert_eq!(
            State::from_events(events).status_in("demo", "U-1"),
            Some(UnitStatus::Stuck)
        );
        let finished = events.iter().map(|r| r.event()).filter(|e| e.kind == "run_finished");
        let finished: Vec<_> = finished.map(|e| (e.outcome, e.device.as_deref())).collect();
        assert_eq!(finished, [(Some(RunOutcome::NoResult), Some("dev-a"))]);
        assert!(open_run(events, "demo", "U-1").is_none());
        assert!(active_now(events).is_empty());
        let recorded = events.len();
        let again = run.send(signal);
        assert!(matches!(again, Err(LoopError::NotRunning(u)) if u == "U-1"));
        assert_eq!(run.core.events_after(0).len(), recorded);
        Ok(())
    }

    #[test]
    fn at_its_limit_a_unit_without_a_result_is_held_and_the_owner_is_not_told() -> Result<(), Box<dyn Error>> {
        for reason in ["no_hand_in", "unclear"] {
            let mut run = GatedLoop::new(&format!("held-{reason}"), Settings::default())?;
            run.send(Signal::Next).map_err(|e| format!("{e:?}"))?;
            // A waiting hold of a unit with a longer id does not stand for the hold of U-1.
            let longer = reason == "unclear";
            if longer {
                let kind = InboxKind::CenterQuestion;
                let mut item = InboxItem::new("held-demo-U-1-F1-0", "demo", kind, "Held", "U-1-F1")
                    .map_err(|e| format!("{e:?}"))?;
                item.waits_unit = Some("U-1-F1".into());
                record_item(&mut run.core, &item)?;
            }
            for n in 0..10 {
                if open_run(run.core.events_after(0), "demo", "U-1").is_some() {
                    let unit = "U-1".to_string();
                    let signal = if reason == "unclear" {
                        let question = "Which?".into();
                        Signal::Unclear { unit, question }
                    } else {
                        // The program notes the give-up before it sends the signal.
                        let note = draft_in("demo", "executor_gave_up", Role::Program, Some("U-1"), json!({}));
                        run.core.record(note)?;
                        Signal::NoHandIn { unit }
                    };
                    run.send(signal).map_err(|e| format!("{e:?}"))?;
                }
                // An unclear run below the limit waits for an answer; the others are stuck.
                let cases = run.cases();
                let [case] = cases.as_slice() else {
                    return Err(format!("not one case: {cases:?}").into());
                };
                let reworked = apply_rework(&mut run.core, "demo", "c", case, "again", &[]);
                assert_eq!(reworked.is_ok(), n < 2, "{reason} {n}");
                for signal in reworked.unwrap_or_default() {
                    run.send(signal).map_err(|e| format!("{e:?}"))?;
                }
                run.send(Signal::Next).map_err(|e| format!("{e:?}"))?;
            }
            assert_eq!(data_of(&run, "run_queued").len(), 3, "{reason}");
            assert_eq!(data_of(&run, "unit_held"), [json!({"reason": reason, "failures": 3})]);
            assert_eq!(data_of(&run, "inbox_item_added").len(), usize::from(longer), "{reason}");
            assert_eq!(data_of(&run, "cut_finer_due").len(), 1, "{reason}");
            let status = State::from_events(run.core.events_after(0)).status_in("demo", "U-1");
            assert_eq!(status, Some(UnitStatus::Stuck), "{reason}");
        }
        Ok(())
    }

    #[test]
    fn an_unclear_view_parks_the_unit_until_the_center_asks_and_is_answered() -> Result<(), Box<dyn Error>> {
        let mut run = GatedLoop::new("unclear", Settings::default())?;
        let second =
            "[[unit]]\nid='U-2'\nitem='P-1'\ntitle='t'\nfiles=['b.rs']\nsize=50\ncheck='cargo test'\nwhat='w'\n";
        run.plan = parse_plan(&format!("{PLAN}\n{second}")).map_err(|e| format!("{e:?}"))?;
        run.send(Signal::Next).map_err(|e| format!("{e:?}"))?;
        let signal = |question: &str| Signal::Unclear {
            unit: "U-1".into(),
            question: question.into(),
        };
        let recorded = run.core.events_after(0).len();
        let blank = run.send(signal(" \n"));
        assert!(matches!(blank, Err(LoopError::BlankQuestion(u)) if u == "U-1"));
        assert_eq!(run.core.events_after(0).len(), recorded);
        let done = run.send(signal("Which colour?")).map_err(|e| format!("{e:?}"))?;
        assert_eq!(done, [StepOutcome::NeedsCenter { unit: "U-1".into() }]);
        let events = run.core.events_after(0);
        let status = State::from_events(events).status_in("demo", "U-1");
        assert_eq!(status, Some(UnitStatus::WaitsAnswer));
        assert!(open_run(events, "demo", "U-1").is_none());
        assert!(active_now(events).is_empty());
        let finished = events.iter().map(|r| r.event()).filter(|e| e.kind == "run_finished");
        let finished: Vec<_> = finished.map(|e| e.outcome).collect();
        assert_eq!(finished, [Some(RunOutcome::NoResult)]);
        let cases = run.cases();
        let [case] = cases.as_slice() else {
            return Err(format!("not one case: {cases:?}").into());
        };
        assert_eq!((case.unit.as_str(), case.kind.name()), ("U-1", "unclear"));
        let text = case_prompt(events, "demo", &run.plan, case, &[], "/code");
        assert!(text.contains(r#"executor_unclear {"question":"Which colour?"}"#));
        let next = run.send(Signal::Next).map_err(|e| format!("{e:?}"))?;
        let unit = "U-2".to_string();
        assert_eq!(next, [StepOutcome::Started { unit, run: RunId(2) }]);
        let options = ["red".to_string(), "blue".to_string()];
        let (core, plan) = (&mut run.core, &run.plan);
        apply_ask(core, "demo", "c", plan, case, "Which?", &options, 0, About::View, None)
            .map_err(|e| format!("{e:?}"))?;
        assert_eq!(run.cases(), []);
        let release = json!({"unit_to_release": "U-1"});
        run.core
            .record(draft_in("kapel", "inbox_item_answered", Role::Owner, None, release))?;
        let cases = run.cases();
        let [answered] = cases.as_slice() else {
            return Err(format!("not one case: {cases:?}").into());
        };
        assert_eq!((answered.unit.as_str(), answered.kind), ("U-1", CaseKind::Answered));
        let signals = apply_rework(&mut run.core, "demo", "c", answered, "red", &[]).map_err(|e| format!("{e:?}"))?;
        for signal in signals {
            let done = run.send(signal).map_err(|e| format!("{e:?}"))?;
            let unit = "U-1".to_string();
            assert_eq!(done, [StepOutcome::Started { unit, run: RunId(3) }]);
        }
        assert!(open_run(run.core.events_after(0), "demo", "U-1").is_some());
        assert_eq!(run.cases(), []);
        Ok(())
    }

    #[test]
    fn red_diff_checks_end_the_run_with_no_review_and_count_one_failure() -> Result<(), Box<dyn Error>> {
        let mut run = GatedLoop::new("diff-red", Settings::default())?;
        run.send(Signal::Next).map_err(|e| format!("{e:?}"))?;
        let failed = StepResult {
            name: "size".into(),
            exit: Some(1),
        };
        let signal = Signal::DiffRed {
            unit: "U-1".into(),
            steps: vec![failed],
            commit: "abc".into(),
            env_version: "1".into(),
        };
        let done = run.send(signal.clone()).map_err(|e| format!("{e:?}"))?;
        assert_eq!(done, [StepOutcome::NeedsCenter { unit: "U-1".into() }]);
        let events = run.core.events_after(0);
        let status = State::from_events(events).status_in("demo", "U-1");
        assert_eq!(status, Some(UnitStatus::Running));
        assert!(open_run(events, "demo", "U-1").is_none());
        let finished = events.iter().map(|r| r.event()).filter(|e| e.kind == "run_finished");
        let finished: Vec<_> = finished.map(|e| e.outcome).collect();
        assert_eq!(finished, [Some(RunOutcome::Red)]);
        let results = data_of(&run, "gate_result");
        let [result] = results.as_slice() else {
            return Err(format!("not one gate result: {results:?}").into());
        };
        assert_eq!(result["outcome"], json!("red"));
        assert_eq!(result["failed_steps"], json!(["size"]));
        assert_eq!(result["fingerprint"], json!(Fingerprint::of("abc", "1").as_str()));
        assert!(data_of(&run, "review_verdict").is_empty());
        let counter = unit_counter(events, "demo", "U-1").map_err(|e| format!("{e:?}"))?;
        assert_eq!(counter.counter.failures, 1);
        let recorded = events.len();
        let again = run.send(signal);
        assert!(matches!(again, Err(LoopError::NotRunning(u)) if u == "U-1"));
        assert_eq!(run.core.events_after(0).len(), recorded);
        Ok(())
    }

    #[test]
    fn a_red_diff_signal_with_no_failed_step_is_refused_and_records_nothing() -> Result<(), Box<dyn Error>> {
        let mut run = GatedLoop::new("diff-green", Settings::default())?;
        run.send(Signal::Next).map_err(|e| format!("{e:?}"))?;
        let recorded = run.core.events_after(0).len();
        let green = StepResult {
            name: "size".into(),
            exit: Some(0),
        };
        for steps in [vec![green], Vec::new()] {
            let done = run.send(Signal::DiffRed {
                unit: "U-1".into(),
                steps,
                commit: "abc".into(),
                env_version: "1".into(),
            });
            assert!(matches!(done, Err(LoopError::NoFailedStep(u)) if u == "U-1"));
            assert_eq!(run.core.events_after(0).len(), recorded);
        }
        Ok(())
    }

    #[test]
    fn without_required_systems_the_step_fails_and_records_nothing() -> Result<(), Box<dyn Error>> {
        let mut run = GatedLoop::new("unset", Settings::default())?;
        run.send(Signal::Next).map_err(|e| format!("{e:?}"))?;
        let recorded = run.core.events_after(0).len();
        let done = run.send(green_linux(Path::new(""), "abc", "abc")?);
        let unset = RequiredSettingError::NotSet;
        assert!(matches!(done, Err(LoopError::GatePath(GatePathError::Required(e))) if e == unset));
        let events = run.core.events_after(0);
        assert_eq!(events.len(), recorded);
        assert_eq!(
            State::from_events(events).status_in("demo", "U-1"),
            Some(UnitStatus::Running)
        );
        assert!(open_run(events, "demo", "U-1").is_some());
        Ok(())
    }

    #[test]
    fn a_green_gate_of_the_only_required_system_queues_the_unit() -> Result<(), Box<dyn Error>> {
        let repo = repository("gated-green")?;
        std::fs::write(repo.join("lib.rs"), "//! A unit.\n")?;
        let base = commit(&repo)?;
        std::fs::write(repo.join("lib.rs"), "//! A unit.\npub fn added() {}\n")?;
        let tip = commit(&repo)?;
        let mut settings = Settings::default();
        settings.change_list("required_systems", &["linux".to_string()], "owner", "start", 1)?;
        let mut run = GatedLoop::new("green", settings)?;
        run.send(Signal::Next).map_err(|e| format!("{e:?}"))?;
        let done = run.send(green_linux(&repo, &base, &tip)?);
        let done = done.map_err(|e| format!("{e:?}"))?;
        assert_eq!(done, [StepOutcome::Queued { unit: "U-1".into() }]);
        let events = run.core.events_after(0);
        assert_eq!(
            State::from_events(events).status_in("demo", "U-1"),
            Some(UnitStatus::InMergeQueue)
        );
        let of_kind = |kind| events.iter().map(|r| r.event()).filter(move |e| e.kind == kind);
        let marks: Vec<_> = of_kind("system_gate_result").collect();
        assert!(matches!(marks.as_slice(), [e] if e.unit.as_deref() == Some("U-1")));
        assert!(marks.iter().all(|e| e.project == "demo"));
        for kind in ["gate_result", "review_verdict"] {
            let projects: Vec<_> = of_kind(kind).map(|e| e.project.as_str()).collect();
            assert_eq!(projects, ["demo"], "{kind}");
        }
        assert_eq!(of_kind("status").next_back().map(|e| e.project.as_str()), Some("demo"));
        assert!(of_kind("status").rev().take(2).all(|e| e.project == "demo"));
        assert!(
            marks
                .iter()
                .all(|e| e.data.as_ref().is_some_and(|d| d["system"] == "linux"))
        );
        let finished: Vec<_> = of_kind("run_finished").map(|e| e.outcome).collect();
        assert_eq!(finished, [Some(RunOutcome::Green)]);
        assert!(open_run(events, "demo", "U-1").is_none());
        // The same signal again: the run is over, so nothing more is recorded.
        let recorded = events.len();
        let again = run.send(green_linux(&repo, &base, &tip)?);
        assert!(matches!(again, Err(LoopError::NotRunning(u)) if u == "U-1"));
        assert_eq!(run.core.events_after(0).len(), recorded);
        Ok(())
    }

    /// The data of the events of `kind`.
    fn data_of(run: &GatedLoop, kind: &str) -> Vec<serde_json::Value> {
        let events = run.core.events_after(0).iter().map(|r| r.event());
        events
            .filter(|e| e.kind == kind)
            .filter_map(|e| e.data.clone())
            .collect()
    }

    #[test]
    fn red_gates_make_a_cut_due_once_and_then_leave_the_unit_stuck() -> Result<(), Box<dyn Error>> {
        let repo = repository("gated-counter")?;
        std::fs::write(repo.join("lib.rs"), "//! A unit.\n")?;
        let base = commit(&repo)?;
        std::fs::write(repo.join("lib.rs"), "//! A unit.\npub fn added() {}\n")?;
        let tip = commit(&repo)?;
        let mut settings = Settings::default();
        settings.change_list("required_systems", &["linux".to_string()], "owner", "start", 1)?;
        let mut run = GatedLoop::new("counter", settings)?;
        run.send(Signal::Next).map_err(|e| format!("{e:?}"))?;
        // Three red gates reach the threshold, one without a result adds nothing, three more show no movement.
        for (n, exit) in [Some(1), Some(1), Some(1), None, Some(1), Some(1), Some(1)]
            .into_iter()
            .enumerate()
        {
            if n > 0 {
                // A gate without a result leaves the unit at the gate: the center's rework makes it running.
                if n == 4 {
                    let proof = MoveProof {
                        merged: false,
                        full_run_green: false,
                    };
                    record_move_in(&mut run.core, "demo", "U-1", UnitStatus::Running, Role::Program, &proof)
                        .map_err(|e| format!("{e:?}"))?;
                }
                let rework = Signal::Rework { unit: "U-1".into() };
                run.send(rework).map_err(|e| format!("{e:?}"))?;
            }
            let mut signal = green_linux(&repo, &base, &tip)?;
            if let Signal::Gated {
                gate,
                env_version,
                verdict,
                ..
            } = &mut signal
            {
                gate.steps[0].exit = exit;
                // The gate without a result has its own fingerprint: the red marks of the others do not cover it.
                if exit.is_none() {
                    *env_version = "2".into();
                    *verdict = reviewed(&tip, true, "text")?;
                }
            }
            run.send(signal).map_err(|e| format!("{e:?}"))?;
            let due = data_of(&run, "cut_finer_due");
            assert_eq!(due.len(), usize::from(n >= 2), "{n}");
            assert!(due.iter().all(|d| d["failures"] == 3 && d["threshold"] == 3));
            assert_eq!(data_of(&run, "unit_stuck").len(), usize::from(n == 6), "{n}");
        }
        assert_eq!(data_of(&run, "unit_stuck")[0]["reason"], "no_movement");
        let events = run.core.events_after(0);
        let cases = open_cases(events, "demo", &run.plan);
        let [case] = cases.as_slice() else {
            return Err(format!("not one case: {cases:?}").into());
        };
        assert_eq!(case.kind, CaseKind::Stuck);
        let task = case_prompt(events, "demo", &run.plan, case, &[], "/code");
        assert!(task.contains("\ncut_finer_due ") && task.contains("\nunit_stuck "));
        Ok(())
    }

    #[test]
    fn only_a_queued_commit_makes_edit_proposals() -> Result<(), Box<dyn Error>> {
        let repo = repository("gated-findings")?;
        std::fs::write(repo.join("lib.rs"), "//! A unit.\n")?;
        let base = commit(&repo)?;
        std::fs::write(repo.join("lib.rs"), "//! A unit.\npub fn added() {}\n")?;
        let first = commit(&repo)?;
        std::fs::write(repo.join("lib.rs"), "//! A unit.\npub fn more() {}\n")?;
        let second = commit(&repo)?;
        std::fs::write(repo.join("lib.rs"), "//! A unit.\npub fn last() {}\n")?;
        let third = commit(&repo)?;
        let mut settings = Settings::default();
        settings.change_list("required_systems", &["linux".to_string()], "owner", "start", 1)?;
        let mut run = GatedLoop::new("findings", settings)?;
        let mut limit = Settings::default();
        change_setting(
            &mut run.core,
            &mut limit,
            "demo",
            "edit_units_per_unit",
            1,
            "owner",
            "one",
            1,
        )?;
        run.send(Signal::Next).map_err(|e| format!("{e:?}"))?;
        let review = [
            "small enough",
            "FINDING: src/a.rs | 5 | rename the field | cargo test -p a | grep x",
            "FINDING: src/b.rs | few | not a number | -",
            "FINDING: src/b.rs | 3 | no check field",
            "FINDING:  | 3 | no file | -",
            "FINDING: src/b.rs | 3 |  | -",
            "FINDING: src/b.rs | 3 | blank check | ",
            "FINDING: src/c.rs | 40 | split the module | -",
        ]
        .join("\n");
        // A red gate and a rejected review record nothing; the queued commit proposes, notes and tells the owner.
        for (tip, exit, accepted, total) in [(&first, 1, true, 0), (&second, 0, false, 0), (&third, 0, true, 1)] {
            if !data_of(&run, "gate_result").is_empty() {
                let rework = Signal::Rework { unit: "U-1".into() };
                run.send(rework).map_err(|e| format!("{e:?}"))?;
            }
            let mut signal = green_linux(&repo, &base, tip)?;
            if let Signal::Gated { gate, verdict, .. } = &mut signal {
                gate.steps[0].exit = Some(exit);
                *verdict = reviewed(tip, accepted, &review)?;
            }
            run.send(signal).map_err(|e| format!("{e:?}"))?;
            for kind in ["edit_proposed", "project_note", "inbox_item_added"] {
                assert_eq!(data_of(&run, kind).len(), total, "{kind}");
            }
        }
        let proposed = data_of(&run, "edit_proposed");
        let want = json!({"id": "U-1-F1", "source": "review", "origin_unit": "U-1", "origin_commit": third,
            "file": "src/a.rs", "lines": 5, "what": "rename the field", "check": "cargo test -p a | grep x"});
        assert_eq!(proposed[0], want);
        let note = &data_of(&run, "project_note")[0];
        assert_eq!((&note["origin_commit"], &note["check"]), (&json!(third), &json!(null)));
        let events = run.core.events_after(0).iter().map(|r| r.event());
        let mut own = events.filter(|e| e.kind == "edit_proposed");
        assert!(own.all(|e| e.who.role == Role::Program && e.unit.as_deref() == Some("U-1")));
        Ok(())
    }

    #[test]
    fn findings_of_a_rule_unit_are_notes_only() -> Result<(), Box<dyn Error>> {
        let repo = repository("gated-rule-findings")?;
        std::fs::write(repo.join("lib.rs"), "//! A unit.\n")?;
        let base = commit(&repo)?;
        std::fs::write(repo.join("lib.rs"), "//! A unit.\npub fn added() {}\n")?;
        let tip = commit(&repo)?;
        let mut settings = Settings::default();
        settings.change_list("required_systems", &["linux".to_string()], "owner", "start", 1)?;
        let mut run = GatedLoop::new("rule-findings", settings)?;
        run.send(Signal::Next).map_err(|e| format!("{e:?}"))?;
        for unit in run.plan.units.iter_mut().filter(|u| u.id == "U-1") {
            unit.item = "RULE-1".into();
        }
        let mut signal = green_linux(&repo, &base, &tip)?;
        if let Signal::Gated { verdict, .. } = &mut signal {
            *verdict = reviewed(&tip, true, "FINDING: src/a.rs | 5 | rename | -")?;
        }
        run.send(signal).map_err(|e| format!("{e:?}"))?;
        assert_eq!(data_of(&run, "edit_proposed").len(), 0);
        assert_eq!(data_of(&run, "project_note").len(), 1);
        Ok(())
    }

    #[test]
    fn a_gate_that_does_not_pass_goes_to_the_center() -> Result<(), Box<dyn Error>> {
        use RunOutcome::{Green, NoResult, Red};
        use UnitStatus::{AtGate, Running};
        let repo = repository("gated-not-passed")?;
        std::fs::write(repo.join("lib.rs"), "//! A unit.\n")?;
        let base = commit(&repo)?;
        std::fs::write(repo.join("lib.rs"), "//! A unit.\npub fn added() {}\n")?;
        let tip = commit(&repo)?;
        for (name, exit, accepted, status, outcome) in [
            ("red", Some(1), true, Running, Red),
            ("rejected", Some(0), false, Running, Green),
            ("no-exit", None, true, AtGate, NoResult),
        ] {
            let mut settings = Settings::default();
            settings.change_list("required_systems", &["linux".to_string()], "owner", "start", 1)?;
            let mut run = GatedLoop::new(name, settings)?;
            run.send(Signal::Next).map_err(|e| format!("{e:?}"))?;
            let mut signal = green_linux(&repo, &base, &tip)?;
            if let Signal::Gated { gate, verdict, .. } = &mut signal {
                gate.steps[0].exit = exit;
                *verdict = reviewed(&tip, accepted, "text")?;
            }
            let done = run.send(signal).map_err(|e| format!("{e:?}"))?;
            assert_eq!(done, [StepOutcome::NeedsCenter { unit: "U-1".into() }], "{name}");
            let events = run.core.events_after(0);
            assert_eq!(
                State::from_events(events).status_in("demo", "U-1"),
                Some(status),
                "{name}"
            );
            let finished = events.iter().map(|r| r.event()).filter(|e| e.kind == "run_finished");
            let finished: Vec<_> = finished.map(|e| e.outcome).collect();
            assert_eq!(finished, [Some(outcome)], "{name}");
            assert!(open_run(events, "demo", "U-1").is_none(), "{name}");
        }
        Ok(())
    }
}
