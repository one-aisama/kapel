//! An executor's hand-in of its result: checked against the unit its session was given, then recorded (R-015).

use crate::buildloop::{LoopError, StepOutcome, refuse_archived};
use crate::linestart::{Executor, Rejected};
use crate::pick::LoopContext;
use crate::session::record_created_for;
use kapel_core::core::Core;
use kapel_journal::{Recorded, State};
use kapel_model::Role;
use kapel_sessions::{Registry, hand_in};
use std::collections::HashMap;

/// Records the answer to a hand-in; an accepted one asks the executor for a reviewer.
/// A commit this session already handed in for the unit is refused.
/// A session that is unknown, a reviewer, of another project or given no unit records nothing, as does an archived project (R-134).
pub(crate) fn accept_hand_in(
    core: &mut Core,
    ctx: &LoopContext,
    executor: &mut dyn Executor,
    session: &str,
    unit: String,
    commit: String,
) -> Result<Vec<StepOutcome>, LoopError> {
    refuse_archived(core, ctx.project)?;
    let events = core.events_after(0);
    let unknown = || LoopError::UnknownSession(session.to_string());
    let registry = Registry::from_events(events);
    let entry = registry
        .get(session)
        .filter(|e| e.project == ctx.project && e.record.role != Role::Reviewer);
    let entry = entry.ok_or_else(unknown)?;
    let created = events.iter().map(Recorded::event).find(|e| {
        let number = e.data.as_ref().and_then(|d| d.get("number"));
        e.kind == "session_created" && e.project == ctx.project && number.and_then(|n| n.as_str()) == Some(session)
    });
    let assigned = created.and_then(|e| e.unit.as_deref()).ok_or_else(unknown)?;
    let status = State::from_events(events).status_in(ctx.project, &unit);
    let statuses: HashMap<_, _> = status.map(|s| (unit.clone(), s)).into_iter().collect();
    let repeated = events.iter().map(Recorded::event).any(|e| {
        let field = |name| e.data.as_ref().and_then(|d| d.get(name)).and_then(|v| v.as_str());
        e.kind == "result_handed_in"
            && e.project == ctx.project
            && field("session") == Some(session)
            && field("unit") == Some(unit.as_str())
            && field("commit") == Some(commit.as_str())
    });
    let mut answer = hand_in(
        &entry.record,
        ctx.project,
        assigned,
        &unit,
        &commit,
        ctx.plan,
        &statuses,
    );
    let mut refused = answer.accepted.err().map(|refusal| refusal.to_string());
    if repeated && refused.is_none() {
        let reason = "the commit is already handed in";
        answer.event.kind = "result_refused".into();
        if let Some(data) = answer.event.data.as_object_mut() {
            data.remove("commit");
            data.insert("reason".into(), reason.into());
        }
        refused = Some(reason.into());
    }
    let mut event = answer.event.into_event(core.next_seq()?);
    event.unit = Some(unit.clone());
    event.commit = refused.is_none().then(|| commit.clone());
    core.append(event)?;
    if let Some(reason) = refused {
        return Ok(vec![StepOutcome::ResultRefused { unit, reason }]);
    }
    let review = executor.review(&unit, core.events_after(0));
    let mut outcomes = vec![StepOutcome::HandedIn {
        unit: unit.clone(),
        commit,
    }];
    match review {
        None => {}
        Some(Ok(record)) => {
            record_created_for(core, &record, ctx.project, &unit)?;
            let session = record.number;
            outcomes.push(StepOutcome::ReviewStarted { unit, session });
        }
        Some(Err(Rejected { reason, event })) => {
            if let Some(event) = event {
                let event = event.into_event(core.next_seq()?);
                core.append(event)?;
            }
            outcomes.push(StepOutcome::ReviewRejected { unit, reason });
        }
    }
    Ok(outcomes)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::buildloop::tests::StandIn;
    use crate::buildloop::{Signal, step};
    use crate::giveout::GiveOutInputs;
    use crate::linestart::{Executor, ExecutorStart};
    use crate::session::{record_created, record_created_for};
    use crate::status::record_move_in;
    use crate::testdir::TestDir;
    use kapel_metrics::settings::Settings;
    use kapel_model::UnitStatus;
    use kapel_plan::MoveProof;
    use kapel_plan::{UsageReading, parse_plan};
    use kapel_sessions::SessionRecord;

    type R = Result<(), Box<dyn std::error::Error>>;

    const PLAN: &str = r#"
        wave = 1
        item = [{ id = "P-1", title = "t", parent = ["R-1"], wave = 1 }]
        unit = [{ id = "U-1", item = "P-1", title = "t", files = ["a.rs"], size = 50, check = "c", what = "w" }]
    "#;

    /// Counts the reviewer calls; its executor session works in the given folder.
    struct Counting {
        folder: String,
        reviews: usize,
        reviewer: Option<SessionRecord>,
    }

    impl Executor for Counting {
        fn start(&mut self, unit: &str) -> Result<ExecutorStart, String> {
            let mut started = StandIn(None).start(unit)?;
            started.session.folder.clone_from(&self.folder);
            Ok(started)
        }

        fn review(&mut self, _unit: &str, _events: &[Recorded]) -> Option<Result<SessionRecord, Rejected>> {
            self.reviews += 1;
            self.reviewer.take().map(Ok)
        }
    }

    /// One step of project "demo"; a started line gets session "S-1".
    fn send(core: &mut Core, signal: Signal) -> Result<Vec<StepOutcome>, String> {
        send_to(core, &mut StandIn(None), signal)
    }

    fn send_to(core: &mut Core, executor: &mut dyn Executor, signal: Signal) -> Result<Vec<StepOutcome>, String> {
        let plan = parse_plan(PLAN).map_err(|e| format!("{e:?}"))?;
        let inputs = GiveOutInputs {
            base_tip: Some("abc".into()),
            env_version_checked: true,
            known_requirements: vec!["R-1".into()],
        };
        let ctx = LoopContext {
            plan: &plan,
            project: "demo",
            inputs: &inputs,
            settings: &Settings::default(),
            running_subcenters: &[],
        };
        let reading = UsageReading { percent: 10 };
        step(core, &ctx, executor, reading, signal).map_err(|e| format!("{e:?}"))
    }

    #[test]
    fn a_commit_already_handed_in_is_refused_and_starts_no_second_reviewer() -> R {
        let dir = TestDir::new("handin", "repeated")?;
        let mut core = Core::open(&dir.join("j.jsonl"))?;
        let mut executor = Counting {
            folder: dir.to_string_lossy().into_owned(),
            reviews: 0,
            reviewer: None,
        };
        send_to(&mut core, &mut executor, Signal::Next)?;
        let signal = |commit: &str| Signal::HandedIn {
            session: "S-1".into(),
            unit: "U-1".into(),
            commit: commit.into(),
        };
        let accepted = |commit: &str| StepOutcome::HandedIn {
            unit: "U-1".into(),
            commit: commit.into(),
        };
        assert_eq!(send_to(&mut core, &mut executor, signal("c1"))?, [accepted("c1")]);
        let before = core.events_after(0).len();
        let refused = StepOutcome::ResultRefused {
            unit: "U-1".into(),
            reason: "the commit is already handed in".into(),
        };
        assert_eq!(send_to(&mut core, &mut executor, signal("c1"))?, [refused]);
        assert_eq!(executor.reviews, 1);
        let recorded = core.events_after(0).iter().skip(before).map(Recorded::event);
        let recorded: Vec<_> = recorded
            .map(|e| (e.kind.as_str(), e.unit.as_deref(), e.data.clone()))
            .collect();
        let data = serde_json::json!({
            "unit": "U-1", "reason": "the commit is already handed in", "session": "S-1", "device": "dev-a"
        });
        assert_eq!(recorded, [("result_refused", Some("U-1"), Some(data))]);
        assert_eq!(send_to(&mut core, &mut executor, signal("c2"))?, [accepted("c2")]);
        assert_eq!(executor.reviews, 2);
        Ok(())
    }

    #[test]
    fn the_given_unit_handed_in_by_its_session_is_accepted_and_recorded() -> R {
        let dir = TestDir::new("handin", "accepted")?;
        let mut core = Core::open(&dir.join("j.jsonl"))?;
        let started = send(&mut core, Signal::Next)?;
        assert!(
            matches!(started.as_slice(), [StepOutcome::Started { .. }]),
            "{started:?}"
        );
        let before = core.events_after(0).len();
        let signal = Signal::HandedIn {
            session: "S-1".into(),
            unit: "U-1".into(),
            commit: "c1".into(),
        };
        let accepted = StepOutcome::HandedIn {
            unit: "U-1".into(),
            commit: "c1".into(),
        };
        assert_eq!(send(&mut core, signal)?, [accepted]);
        let recorded = core.events_after(0).iter().skip(before).map(Recorded::event);
        let recorded: Vec<_> = recorded
            .map(|e| (e.kind.as_str(), e.unit.as_deref(), e.commit.as_deref()))
            .collect();
        assert_eq!(recorded, [("result_handed_in", Some("U-1"), Some("c1"))]);
        Ok(())
    }

    #[test]
    fn the_reviewer_is_recorded_for_the_unit_and_cannot_hand_it_in() -> R {
        let dir = TestDir::new("handin", "reviewer")?;
        let mut core = Core::open(&dir.join("j.jsonl"))?;
        send(&mut core, Signal::Next)?;
        let mut reviewer = StandIn(None).start("U-1")?.session;
        reviewer.number = "S-2".into();
        reviewer.role = Role::Reviewer;
        let mut executor = Counting {
            folder: dir.to_string_lossy().into_owned(),
            reviews: 0,
            reviewer: Some(reviewer),
        };
        let signal = |session: &str| Signal::HandedIn {
            session: session.into(),
            unit: "U-1".into(),
            commit: "c1".into(),
        };
        send_to(&mut core, &mut executor, signal("S-1"))?;
        let last = core.events_after(0).last().map(Recorded::event);
        let last = last.map(|e| (e.kind.as_str(), e.who.role, e.unit.as_deref()));
        assert_eq!(last, Some(("session_created", Role::Reviewer, Some("U-1"))));
        let before = core.events_after(0).len();
        let error = Err("UnknownSession(\"S-2\")".to_string());
        assert_eq!(send(&mut core, signal("S-2")), error);
        assert_eq!(core.events_after(0).len(), before);
        Ok(())
    }

    #[test]
    fn a_claimed_other_unit_is_refused_and_recorded() -> R {
        let dir = TestDir::new("handin", "other-unit")?;
        let mut core = Core::open(&dir.join("j.jsonl"))?;
        send(&mut core, Signal::Next)?;
        let before = core.events_after(0).len();
        let signal = Signal::HandedIn {
            session: "S-1".into(),
            unit: "U-2".into(),
            commit: "c1".into(),
        };
        let refused = StepOutcome::ResultRefused {
            unit: "U-2".into(),
            reason: "the session was given unit U-1, not U-2".into(),
        };
        assert_eq!(send(&mut core, signal)?, [refused]);
        let recorded = core.events_after(0).iter().skip(before).map(Recorded::event);
        let recorded: Vec<_> = recorded
            .map(|e| (e.kind.as_str(), e.unit.as_deref(), e.commit.as_deref()))
            .collect();
        assert_eq!(recorded, [("result_refused", Some("U-2"), None)]);
        Ok(())
    }

    #[test]
    fn an_unknown_foreign_or_unassigned_session_records_nothing() -> R {
        let dir = TestDir::new("handin", "no-session")?;
        let mut core = Core::open(&dir.join("j.jsonl"))?;
        send(&mut core, Signal::Next)?;
        let mut session = StandIn(None).start("U-1")?.session;
        session.number = "S-2".into();
        record_created_for(&mut core, &session, "other", "U-1")?;
        session.number = "S-3".into();
        record_created(&mut core, &session, "demo")?;
        let before = core.events_after(0).len();
        for number in ["S-9", "S-2", "S-3"] {
            let signal = Signal::HandedIn {
                session: number.into(),
                unit: "U-1".into(),
                commit: "c1".into(),
            };
            let error = format!("UnknownSession({number:?})");
            assert_eq!(send(&mut core, signal), Err(error));
            assert_eq!(core.events_after(0).len(), before, "{number}");
        }
        Ok(())
    }

    #[test]
    fn a_unit_running_in_another_project_does_not_admit_the_hand_in() -> R {
        let dir = TestDir::new("handin", "shared-id")?;
        let mut core = Core::open(&dir.join("j.jsonl"))?;
        let mut session = StandIn(None).start("U-1")?.session;
        session.number = "S-1".into();
        record_created_for(&mut core, &session, "demo", "U-1")?;
        let proof = MoveProof {
            merged: false,
            full_run_green: false,
        };
        for to in [UnitStatus::InList, UnitStatus::Running] {
            record_move_in(&mut core, "other", "U-1", to, Role::Program, &proof).map_err(|e| format!("{e:?}"))?;
        }
        let signal = Signal::HandedIn {
            session: "S-1".into(),
            unit: "U-1".into(),
            commit: "c1".into(),
        };
        let outcomes = send(&mut core, signal)?;
        assert!(
            matches!(outcomes.as_slice(), [StepOutcome::ResultRefused { .. }]),
            "{outcomes:?}"
        );
        Ok(())
    }
}
