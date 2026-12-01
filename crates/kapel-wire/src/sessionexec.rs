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
    use kapel_plan::parse_plan;
    use kapel_sessions::{Effort, NewSession, Permissions, StartItem, SystemRef, WorkerInput};

    /// Asks for a session in a relative folder and counts the launches.
    struct StandIn {
        launched: u32,
    }

    impl Harness for StandIn {
        fn request(&mut self, role: Role, _unit: &str) -> Result<WorkerRequest, String> {
            Ok(WorkerRequest {
                session: NewSession {
                    device: "dev-a".into(),
                    folder: "wt".into(),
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
                number: "S-1".into(),
                inputs: vec![WorkerInput::Task],
                items: vec![StartItem::Rules],
            })
        }

        fn launch(&mut self, _started: &Started) -> Result<(), String> {
            self.launched += 1;
            Ok(())
        }
    }

    #[test]
    fn a_refused_admission_carries_its_event_and_nothing_can_be_launched() -> Result<(), Box<dyn std::error::Error>> {
        let rules = CodeRules::new(Vec::new()).map_err(|e| format!("{e:?}"))?;
        let plan = parse_plan("wave = 1\nunit = []").map_err(|e| format!("{e:?}"))?;
        let mut executor = SessionExecutor::new(StandIn { launched: 0 }, "p".into(), plan, rules, None);
        let refused = executor.admit("U-001", &[]).err().ok_or("admitted")?;
        assert_eq!(refused.reason, "the folder of a session must be absolute");
        let kind = refused.event.map(|event| event.kind);
        assert_eq!(kind.as_deref(), Some("session_start_rejected"));
        assert!(executor.start("U-001").is_err());
        assert_eq!(executor.harness.launched, 0);
        Ok(())
    }
}
