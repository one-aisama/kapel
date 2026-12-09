//! Gate result and review verdict are recorded in the journal (R-050, R-055, R-057, R-099).

use crate::base::draft_in;
use crate::status::{MoveRecordError, record_move_in};
use kapel_core::core::{Core, CoreError};
use kapel_gate::mark::{Fingerprint, GateMark};
use kapel_gate::review::Verdict;
use kapel_journal::{Event, Recorded};
use kapel_model::{Role, UnitStatus};
use kapel_plan::MoveProof;
use serde_json::{Value, json};
use std::collections::BTreeSet;

/// The name session events carry for the device Kapel itself runs on.
pub(crate) const LOCAL_DEVICE: &str = "local";

/// Whether the journal holds marks of more than one system for the commit of `mark`: such a result
/// comes from several devices, so no one device can be named.
fn of_several_systems(core: &Core, project: &str, unit: &str, mark: &GateMark) -> bool {
    let events = core.events_after(0).iter().map(Recorded::event);
    let own = events.filter(|e| e.kind == "system_gate_result" && e.project == project);
    let systems: BTreeSet<&str> = own
        .filter(|e| e.unit.as_deref() == Some(unit))
        .filter_map(|e| e.data.as_ref())
        .filter(|data| data["mark"]["fingerprint"] == json!(mark.fingerprint()))
        .filter_map(|data| data["system"].as_str())
        .collect();
    systems.len() > 1
}

/// The steps of the unit that ended without a result since its previous gate result, each with its reason.
fn no_result_steps(core: &Core, project: &str, unit: &str) -> Vec<Value> {
    let own = |e: &&Event| e.project == project && e.unit.as_deref() == Some(unit);
    let events: Vec<&Event> = core.events_after(0).iter().map(Recorded::event).filter(own).collect();
    let since = events
        .iter()
        .rposition(|e| e.kind == "gate_result")
        .map_or(0, |at| at + 1);
    let mut steps: Vec<(&str, &str)> = Vec::new();
    for data in events[since..]
        .iter()
        .filter(|e| e.kind == "gate_step_output")
        .filter_map(|e| e.data.as_ref())
    {
        let (Some(step), Some(output)) = (data["step"].as_str(), data["output"].as_str()) else {
            continue;
        };
        if !data["exit"].is_null() {
            continue;
        }
        steps.retain(|(name, _)| *name != step);
        steps.push((step, output));
    }
    let reason = |text: &str| {
        let rest = text
            .strip_prefix("no result: ")
            .or_else(|| text.strip_prefix("step did not start: "));
        rest.unwrap_or(text).trim().to_owned()
    };
    steps
        .into_iter()
        .map(|(step, text)| json!({"step": step, "reason": reason(text)}))
        .collect()
}

/// Records the gate result of a unit; `current` tells whether the mark still lets the tip pass.
pub fn record_gate_result(
    core: &mut Core,
    project: &str,
    unit: &str,
    mark: &GateMark,
    current: &Fingerprint,
) -> Result<(), CoreError> {
    let mut data = json!({
        "outcome": mark.outcome(),
        "failed_steps": mark.failed_steps(),
        "fingerprint": mark.fingerprint().as_str(),
        "current": mark.lets_pass(current),
    });
    if data["outcome"] == "no_result" {
        data["no_result_steps"] = Value::Array(no_result_steps(core, project, unit));
    }
    let mut event = draft_in(project, "gate_result", Role::Program, Some(unit), data);
    event.device = (!of_several_systems(core, project, unit, mark)).then(|| LOCAL_DEVICE.to_owned());
    core.record(event)?;
    Ok(())
}

/// The `session_created` event of the reviewer started last for the unit. A batch reviewer session has
/// no unit: the unit's `batch_review_started` event names it by number.
fn latest_reviewer<'a>(events: &'a [Recorded], project: &str, unit: &str) -> Option<&'a Event> {
    let mut earlier = events
        .iter()
        .rev()
        .map(Recorded::event)
        .filter(|e| e.project == project);
    let created = |e: &Event| e.kind == "session_created" && e.who.role == Role::Reviewer;
    let start =
        earlier.find(|e| e.unit.as_deref() == Some(unit) && (created(e) || e.kind == "batch_review_started"))?;
    if created(start) {
        return Some(start);
    }
    let number = start.data.as_ref()?["session"].as_str()?;
    earlier.find(|e| created(e) && e.who.session.as_deref() == Some(number))
}

/// Records the verdict of a fresh reviewer; `current` is false once the tip has changed.
/// Session, harness, model, device and package version are those of the reviewer session started last
/// for the unit, alone or in a batch; with none they stay empty (R-100).
pub fn record_review(
    core: &mut Core,
    project: &str,
    unit: &str,
    verdict: &Verdict,
    tip: &Fingerprint,
) -> Result<(), CoreError> {
    let data = json!({
        "accepted": verdict.accepted(),
        "fingerprint": verdict.fingerprint().as_str(),
        "current": verdict.is_current(tip),
        "text": verdict.text(),
    });
    let mut event = draft_in(project, "review_verdict", Role::Reviewer, Some(unit), data);
    if let Some(created) = latest_reviewer(core.events_after(0), project, unit) {
        event.who = created.who.clone();
        event.device = created.device.clone();
        event.package_version = created.package_version.clone();
    }
    core.record(event)?;
    Ok(())
}

/// Records gate result and verdict, then moves the unit from AtGate on: to the merge queue when both
/// let the tip pass, otherwise back to Running for rework (R-050, R-041, R-099).
pub fn settle_at_gate(
    core: &mut Core,
    project: &str,
    unit: &str,
    mark: &GateMark,
    verdict: &Verdict,
    tip: &Fingerprint,
) -> Result<UnitStatus, MoveRecordError> {
    record_gate_result(core, project, unit, mark, tip)?;
    record_review(core, project, unit, verdict, tip)?;
    let pass = mark.lets_pass(tip) && verdict.accepted() && verdict.is_current(tip);
    let to = if pass {
        UnitStatus::InMergeQueue
    } else {
        UnitStatus::Running
    };
    let proof = MoveProof {
        merged: false,
        full_run_green: false,
    };
    record_move_in(core, project, unit, to, Role::Program, &proof)?;
    Ok(to)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::session::{record_created, record_created_for};
    use crate::status::{record_move_in, status_event_in};
    use crate::systemgate::record_system_mark;
    use crate::testdir::TestDir;
    use kapel_device::card::Os;
    use kapel_gate::review::ReviewerFacts;
    use kapel_gate::steps::{Gate, StepResult};
    use kapel_gate::systemstore::OsResultStore;
    use kapel_journal::State;
    use kapel_model::EnvValue;
    use kapel_sessions::{Effort, Permissions, RoleVariant, SessionRecord, SystemRef};
    use serde_json::Value;

    fn core(name: &str) -> Result<(TestDir, Core), CoreError> {
        let dir = TestDir::new("gateresult", name).map_err(|e| CoreError::JournalFault(e.to_string()))?;
        let core = Core::open(&dir.join("journal.jsonl"))?;
        Ok((dir, core))
    }

    fn mark(codes: &[i32], fp: &Fingerprint) -> GateMark {
        let steps = codes
            .iter()
            .enumerate()
            .map(|(i, c)| StepResult {
                name: format!("s{i}"),
                exit: Some(*c),
            })
            .collect();
        GateMark::from_gate(&Gate { steps }, fp.clone())
    }

    fn verdict(fp: &Fingerprint, accepted: bool) -> Result<Verdict, CoreError> {
        let facts = ReviewerFacts {
            reviewer_session: "r".into(),
            executor_session: "e".into(),
            reviewer_started_at: 2,
            commit_at: 1,
            history_items: 0,
        };
        Verdict::record(&facts, fp.clone(), accepted, "text").map_err(|_| CoreError::SeqExhausted)
    }

    fn last_data(core: &Core, kind: &str) -> Option<Value> {
        let mut all = core.events_after(0).iter().map(|r| r.event());
        all.rfind(|e| e.kind == kind)?.data.clone()
    }

    #[test]
    fn green_mark_is_current_and_stale_mark_is_not() -> Result<(), CoreError> {
        let (_dir, mut core) = core("green")?;
        let fp = Fingerprint::of("abc", "1");
        record_gate_result(&mut core, "demo", "U-1", &mark(&[0], &fp), &fp)?;
        let data = last_data(&core, "gate_result").ok_or(CoreError::SeqExhausted)?;
        assert_eq!((&data["outcome"], &data["current"]), (&json!("green"), &json!(true)));
        record_gate_result(&mut core, "demo", "U-1", &mark(&[0], &fp), &Fingerprint::of("abd", "1"))?;
        let data = last_data(&core, "gate_result").ok_or(CoreError::SeqExhausted)?;
        assert_eq!(data["current"], json!(false));
        Ok(())
    }

    fn last_device(core: &Core) -> Option<String> {
        core.events_after(0).last()?.event().device.clone()
    }

    #[test]
    fn gate_result_names_the_local_device_unless_several_systems_gave_it() -> Result<(), Box<dyn std::error::Error>> {
        let (_dir, mut core) = core("device")?;
        let fp = Fingerprint::of("abc", "1");
        let mut store = OsResultStore::default();
        record_system_mark(&mut core, "demo", &mut store, "U-1", Os::Linux, mark(&[0], &fp))?;
        record_gate_result(&mut core, "demo", "U-1", &mark(&[0], &fp), &fp)?;
        assert_eq!(last_device(&core).as_deref(), Some("local"));
        record_system_mark(&mut core, "demo", &mut store, "U-1", Os::Windows, mark(&[0], &fp))?;
        record_gate_result(&mut core, "demo", "U-1", &mark(&[0], &fp), &fp)?;
        assert_eq!(last_device(&core), None);
        let next = Fingerprint::of("abd", "1");
        record_gate_result(&mut core, "demo", "U-1", &mark(&[0], &next), &next)?;
        assert_eq!(last_device(&core).as_deref(), Some("local"));
        Ok(())
    }

    #[test]
    fn red_mark_lists_failed_steps() -> Result<(), CoreError> {
        let (_dir, mut core) = core("red")?;
        let fp = Fingerprint::of("abc", "1");
        record_gate_result(&mut core, "demo", "U-1", &mark(&[0, 1], &fp), &fp)?;
        let data = last_data(&core, "gate_result").ok_or(CoreError::SeqExhausted)?;
        assert_eq!(
            (&data["failed_steps"], &data["current"]),
            (&json!(["s1"]), &json!(false))
        );
        Ok(())
    }

    fn step_output(core: &mut Core, step: &str, exit: Option<i32>, output: &str) -> Result<(), CoreError> {
        let data = json!({"step": step, "exit": exit, "output": output});
        core.record(draft_in("demo", "gate_step_output", Role::Program, Some("U-1"), data))?;
        Ok(())
    }

    fn unfinished(fp: &Fingerprint) -> GateMark {
        let steps = vec![StepResult {
            name: "mutants".into(),
            exit: None,
        }];
        GateMark::from_gate(&Gate { steps }, fp.clone())
    }

    #[test]
    fn no_result_mark_names_its_no_result_steps_since_the_previous_gate_result() -> Result<(), CoreError> {
        let (_dir, mut core) = core("noresult")?;
        let fp = Fingerprint::of("abc", "1");
        step_output(&mut core, "old", None, "no result: before")?;
        record_gate_result(&mut core, "demo", "U-1", &mark(&[0], &fp), &fp)?;
        step_output(&mut core, "mutants", None, "no result: a mutant command did not run: x")?;
        step_output(&mut core, "fmt", Some(1), "bad")?;
        record_gate_result(&mut core, "demo", "U-1", &unfinished(&fp), &fp)?;
        let data = last_data(&core, "gate_result").ok_or(CoreError::SeqExhausted)?;
        let want = json!([{"step": "mutants", "reason": "a mutant command did not run: x"}]);
        assert_eq!(data["no_result_steps"], want);
        step_output(&mut core, "mutants", None, "no result: a mutant command did not run: x")?;
        record_gate_result(&mut core, "demo", "U-1", &mark(&[1], &fp), &fp)?;
        let data = last_data(&core, "gate_result").ok_or(CoreError::SeqExhausted)?;
        assert_eq!(data.get("no_result_steps"), None);
        Ok(())
    }

    #[test]
    fn accepted_and_rejected_verdicts_are_recorded() -> Result<(), CoreError> {
        let (_dir, mut core) = core("review")?;
        let fp = Fingerprint::of("abc", "1");
        record_review(&mut core, "demo", "U-1", &verdict(&fp, true)?, &fp)?;
        let data = last_data(&core, "review_verdict").ok_or(CoreError::SeqExhausted)?;
        assert_eq!((&data["accepted"], &data["current"]), (&json!(true), &json!(true)));
        record_review(
            &mut core,
            "demo",
            "U-1",
            &verdict(&fp, false)?,
            &Fingerprint::of("abd", "1"),
        )?;
        let data = last_data(&core, "review_verdict").ok_or(CoreError::SeqExhausted)?;
        assert_eq!((&data["accepted"], &data["text"]), (&json!(false), &json!("text")));
        assert_eq!(data["current"], json!(false));
        Ok(())
    }

    fn session(number: &str, role: Role) -> SessionRecord {
        SessionRecord {
            number: number.into(),
            device: format!("dev-{number}"),
            folder: "f".into(),
            role,
            model: format!("model-{number}"),
            effort: Effort::Low,
            permissions: Permissions::Default,
            system: SystemRef {
                name: "sys".into(),
                package_version: format!("1.{number}"),
            },
            variant: RoleVariant::Executor,
            resumes: None,
            started_by: None,
            connection: None,
        }
    }

    fn last_verdict(core: &mut Core) -> Result<Event, CoreError> {
        let fp = Fingerprint::of("abc", "1");
        record_review(core, "demo", "U-1", &verdict(&fp, true)?, &fp)?;
        let last = core.events_after(0).last().ok_or(CoreError::SeqExhausted)?;
        Ok(last.event().clone())
    }

    #[test]
    fn verdict_names_the_latest_reviewer_session_of_the_unit() -> Result<(), CoreError> {
        let (_dir, mut core) = core("reviewer")?;
        for (number, role, project, unit) in [
            ("1", Role::Reviewer, "demo", "U-1"),
            ("2", Role::Reviewer, "demo", "U-1"),
            ("3", Role::Executor, "demo", "U-1"),
            ("4", Role::Reviewer, "demo", "U-2"),
            ("5", Role::Reviewer, "other", "U-1"),
        ] {
            record_created_for(&mut core, &session(number, role), project, unit)?;
        }
        let event = last_verdict(&mut core)?;
        assert_eq!(event.who.role, Role::Reviewer);
        assert_eq!(event.who.session.as_deref(), Some("2"));
        assert_eq!(event.who.env, Some(EnvValue::Value("claude-code".into())));
        assert_eq!(event.who.model, Some(EnvValue::Value("model-2".into())));
        assert_eq!(event.device.as_deref(), Some("dev-2"));
        assert_eq!(event.package_version.as_deref(), Some("1.2"));
        Ok(())
    }

    #[test]
    fn verdict_of_a_batch_unit_names_the_batch_reviewer_session() -> Result<(), CoreError> {
        let (_dir, mut core) = core("batch-reviewer")?;
        record_created_for(&mut core, &session("1", Role::Reviewer), "demo", "U-1")?;
        record_created(&mut core, &session("2", Role::Reviewer), "demo")?;
        record_created(&mut core, &session("3", Role::Reviewer), "demo")?;
        for (project, unit, number) in [("demo", "U-1", "2"), ("demo", "U-2", "3"), ("other", "U-1", "3")] {
            let data = json!({"session": number});
            core.record(draft_in(
                project,
                "batch_review_started",
                Role::Program,
                Some(unit),
                data,
            ))?;
        }
        let event = last_verdict(&mut core)?;
        assert_eq!(event.who.session.as_deref(), Some("2"));
        assert_eq!(event.who.model, Some(EnvValue::Value("model-2".into())));
        assert_eq!(event.device.as_deref(), Some("dev-2"));
        assert_eq!(event.package_version.as_deref(), Some("1.2"));
        record_created_for(&mut core, &session("4", Role::Reviewer), "demo", "U-1")?;
        assert_eq!(last_verdict(&mut core)?.who.session.as_deref(), Some("4"));
        Ok(())
    }

    #[test]
    fn verdict_without_a_reviewer_session_leaves_the_fields_empty() -> Result<(), CoreError> {
        let (_dir, mut core) = core("no-reviewer")?;
        record_created_for(&mut core, &session("1", Role::Executor), "demo", "U-1")?;
        let event = last_verdict(&mut core)?;
        assert_eq!(event.who.role, Role::Reviewer);
        assert_eq!((event.who.session, event.who.env, event.who.model), (None, None, None));
        assert_eq!((event.device, event.package_version), (None, None));
        Ok(())
    }

    fn at_gate(core: &mut Core) -> Result<(), MoveRecordError> {
        let proof = MoveProof {
            merged: false,
            full_run_green: false,
        };
        for to in [UnitStatus::InList, UnitStatus::Running, UnitStatus::AtGate] {
            record_move_in(core, "demo", "U-1", to, Role::Program, &proof)?;
        }
        Ok(())
    }

    #[test]
    fn green_mark_and_accepted_verdict_give_the_merge_queue() -> Result<(), MoveRecordError> {
        let (_dir, mut core) = core("settle-ok")?;
        at_gate(&mut core)?;
        let fp = Fingerprint::of("abc", "1");
        let to = settle_at_gate(&mut core, "demo", "U-1", &mark(&[0], &fp), &verdict(&fp, true)?, &fp)?;
        assert_eq!(to, UnitStatus::InMergeQueue);
        let kinds: Vec<String> = core.events_after(0).iter().map(|r| r.event().kind.clone()).collect();
        assert_eq!(kinds[kinds.len() - 3..], ["gate_result", "review_verdict", "status"]);
        let settled = core.events_after(0).iter().rev().take(3);
        let projects: Vec<&str> = settled.map(|r| r.event().project.as_str()).collect();
        assert_eq!(projects, ["demo"; 3]);
        Ok(())
    }

    #[test]
    fn two_projects_sharing_a_unit_id_keep_their_statuses_apart() -> Result<(), MoveRecordError> {
        let (_dir, mut core) = core("two-projects")?;
        let proof = MoveProof {
            merged: false,
            full_run_green: false,
        };
        at_gate(&mut core)?;
        let first = status_event_in("other", "U-1", None, UnitStatus::InList, Role::Program, &proof)?;
        core.record(first)?;
        let state = State::from_events(core.events_after(0));
        assert_eq!(state.status_in("demo", "U-1"), Some(UnitStatus::AtGate));
        assert_eq!(state.status_in("other", "U-1"), Some(UnitStatus::InList));
        Ok(())
    }

    #[test]
    fn red_mark_gives_rework() -> Result<(), MoveRecordError> {
        let (_dir, mut core) = core("settle-red")?;
        at_gate(&mut core)?;
        let fp = Fingerprint::of("abc", "1");
        let to = settle_at_gate(&mut core, "demo", "U-1", &mark(&[1], &fp), &verdict(&fp, true)?, &fp)?;
        assert_eq!(to, UnitStatus::Running);
        Ok(())
    }

    #[test]
    fn verdict_for_an_old_tip_gives_rework() -> Result<(), MoveRecordError> {
        let (_dir, mut core) = core("settle-old")?;
        at_gate(&mut core)?;
        let (old, tip) = (Fingerprint::of("abc", "1"), Fingerprint::of("abd", "1"));
        let to = settle_at_gate(&mut core, "demo", "U-1", &mark(&[0], &tip), &verdict(&old, true)?, &tip)?;
        assert_eq!(to, UnitStatus::Running);
        Ok(())
    }
}
