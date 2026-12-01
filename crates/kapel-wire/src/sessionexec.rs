//! The loop's executor that starts sessions through the checks of `start_executor` (R-005, R-015, R-095).

use crate::linestart::{Executor, ExecutorStart, Rejected};
use kapel_env::coderules::CodeRules;
use kapel_journal::{Recorded, State};
use kapel_model::Role;
use kapel_plan::PlanFile;
use kapel_sessions::{RunCap, Started, WorkerRequest, start_executor};
use std::collections::HashMap;

/// The only thing that touches a real session.
pub trait Harness {
    /// What to ask for when a worker of `role` starts on the unit.
    fn request(&mut self, role: Role, unit: &str) -> Result<WorkerRequest, String>;

    /// Launches a start that passed every check; the error is the reason it did not start.
    fn launch(&mut self, started: &Started) -> Result<(), String>;
}

/// Starts executor sessions: `admit` runs the start checks, `start` launches what they passed.
pub struct SessionExecutor<H: Harness> {
    harness: H,
    project: String,
    plan: PlanFile,
    rules: CodeRules,
    line_cap: Option<RunCap>,
    admitted: Option<(String, Started)>,
}

impl<H: Harness> SessionExecutor<H> {
    pub fn new(harness: H, project: String, plan: PlanFile, rules: CodeRules, line_cap: Option<RunCap>) -> Self {
        Self {
            harness,
            project,
            plan,
            rules,
            line_cap,
            admitted: None,
        }
    }
}

impl<H: Harness> Executor for SessionExecutor<H> {
    fn admit(&mut self, unit: &str, events: &[Recorded]) -> Result<Option<String>, Rejected> {
        self.admitted = None;
        let request = self.harness.request(Role::Executor, unit);
        let request = request.map_err(|reason| Rejected { reason, event: None })?;
        if request.number.trim().is_empty() {
            let reason = "the session number must not be blank".to_string();
            return Err(Rejected { reason, event: None });
        }
        let status = State::from_events(events).status(unit);
        let statuses: HashMap<_, _> = status.map(|s| (unit.to_string(), s)).into_iter().collect();
        let started = start_executor(
            request,
            &self.project,
            unit,
            &self.plan,
            &statuses,
            &self.rules,
            self.line_cap.as_mut(),
        )
        .map_err(|refused| Rejected {
            reason: refused.error.to_string(),
            event: refused.event,
        })?;
        let record = &started.record;
        let starter = record.started_by.clone().unwrap_or_else(|| record.number.clone());
        self.admitted = Some((unit.to_string(), started));
        Ok(Some(starter))
    }

    fn start(&mut self, unit: &str) -> Result<ExecutorStart, String> {
        let (_, started) = self
            .admitted
            .take_if(|(admitted, _)| admitted == unit)
            .ok_or_else(|| format!("no admitted start of unit {unit}"))?;
        self.harness.launch(&started)?;
        Ok(ExecutorStart {
            device: started.record.device.clone(),
            session: started.record,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::linestart::{LineStart, start_line};
    use crate::status::record_move;
    use crate::testdir::TestDir;
    use kapel_core::core::Core;
    use kapel_model::UnitStatus;
    use kapel_plan::{MoveProof, parse_plan};
    use kapel_runs::run::RunId;
    use kapel_sessions::{Effort, NewSession, Permissions, StartItem, SystemRef, WorkerInput};

    type R = Result<(), Box<dyn std::error::Error>>;

    const PLAN: &str = r#"
wave = 1
unit = [{ id = "U-001", item = "P-001", title = "One", files = [], size = 10, what = "one" }]
"#;

    /// Asks for a session in `folder` and keeps the prompts it launched.
    struct StandIn {
        folder: String,
        number: String,
        launched: Vec<String>,
    }

    impl Harness for StandIn {
        fn request(&mut self, role: Role, _unit: &str) -> Result<WorkerRequest, String> {
            Ok(WorkerRequest {
                session: NewSession {
                    device: "dev-a".into(),
                    folder: self.folder.clone(),
                    role,
                    model: "m1".into(),
                    effort: Effort::Low,
                    permissions: Permissions::Default,
                    started_by: None,
                },
                system: SystemRef {
                    name: "sys".into(),
                    package_version: "1.2".into(),
                },
                number: self.number.clone(),
                inputs: vec![WorkerInput::Task],
                items: vec![StartItem::Rules],
            })
        }

        fn launch(&mut self, started: &Started) -> Result<(), String> {
            self.launched.push(started.prompt.clone());
            Ok(())
        }
    }

    #[test]
    fn a_good_start_records_the_session_and_launches_the_prompt_of_the_unit() -> R {
        let dir = TestDir::new("sessionexec", "good")?;
        let mut core = Core::open(&dir.join("j.jsonl"))?;
        let proof = MoveProof {
            merged: false,
            full_run_green: false,
        };
        for to in [UnitStatus::InList, UnitStatus::Running] {
            record_move(&mut core, "U-001", to, Role::Program, &proof).map_err(|e| format!("{e:?}"))?;
        }
        let before = core.events_after(0).len();
        let rules = CodeRules::new(Vec::new()).map_err(|e| format!("{e:?}"))?;
        let plan = parse_plan(PLAN).map_err(|e| format!("{e:?}"))?;
        let harness = StandIn {
            folder: dir.to_string_lossy().into_owned(),
            number: "S-1".into(),
            launched: Vec::new(),
        };
        let mut executor = SessionExecutor::new(harness, "p".into(), plan, rules, None);
        let result = start_line(&mut core, "p", &mut executor, "U-001").map_err(|e| format!("{e:?}"))?;
        assert_eq!(result, LineStart::Started(RunId(1)));
        let recorded = core.events_after(0).iter().skip(before);
        let kinds: Vec<_> = recorded.map(|r| r.event().kind.as_str()).collect();
        assert_eq!(
            kinds,
            ["run_queued", "session_created", "run_started", "active_started"]
        );
        let prompts = &executor.harness.launched;
        assert_eq!(prompts.len(), 1);
        assert!(prompts.iter().all(|p| p.starts_with("Unit U-001: One\n")));
        Ok(())
    }

    #[test]
    fn a_refused_start_records_the_refusal_and_the_stuck_move_and_never_launches() -> R {
        let dir = TestDir::new("sessionexec", "refused")?;
        let mut core = Core::open(&dir.join("j.jsonl"))?;
        let proof = MoveProof {
            merged: false,
            full_run_green: false,
        };
        for to in [UnitStatus::InList, UnitStatus::Running] {
            record_move(&mut core, "U-001", to, Role::Program, &proof).map_err(|e| format!("{e:?}"))?;
        }
        let before = core.events_after(0).len();
        let rules = CodeRules::new(Vec::new()).map_err(|e| format!("{e:?}"))?;
        let plan = parse_plan(PLAN).map_err(|e| format!("{e:?}"))?;
        let harness = StandIn {
            folder: "wt".into(),
            number: "S-1".into(),
            launched: Vec::new(),
        };
        let mut executor = SessionExecutor::new(harness, "p".into(), plan, rules, None);
        let result = start_line(&mut core, "p", &mut executor, "U-001").map_err(|e| format!("{e:?}"))?;
        let reason = "the folder of a session must be absolute";
        assert_eq!(result, LineStart::Failed(reason.into()));
        let recorded = core.events_after(0).iter().skip(before);
        let kinds: Vec<_> = recorded.map(|r| r.event().kind.as_str()).collect();
        assert_eq!(kinds, ["session_start_rejected", kapel_journal::state::STATUS_KIND]);
        let status = State::from_events(core.events_after(0)).status("U-001");
        assert_eq!(status, Some(UnitStatus::Stuck));
        assert!(executor.start("U-001").is_err());
        assert!(executor.harness.launched.is_empty());
        Ok(())
    }

    #[test]
    fn a_blank_session_number_is_refused_without_an_event_and_never_launches() -> R {
        for number in ["", "  "] {
            let rules = CodeRules::new(Vec::new()).map_err(|e| format!("{e:?}"))?;
            let plan = parse_plan(PLAN).map_err(|e| format!("{e:?}"))?;
            let harness = StandIn {
                folder: "/wt".into(),
                number: number.into(),
                launched: Vec::new(),
            };
            let mut executor = SessionExecutor::new(harness, "p".into(), plan, rules, None);
            let refused = executor.admit("U-001", &[]).err().ok_or("admitted")?;
            assert_eq!(refused.reason, "the session number must not be blank");
            assert!(refused.event.is_none());
            assert!(executor.start("U-001").is_err());
            assert!(executor.harness.launched.is_empty());
        }
        Ok(())
    }
}
