//! Which sub-centers are running and which of them are at a safe point to stop (R-016, R-039).

use crate::active::active_now;
use crate::research::is_research;
use kapel_journal::Recorded;
use kapel_model::Role;
use kapel_sessions::{Registry, SessionState};

/// The numbers of the project's sub-centers whose sessions have not ended; research sessions are not sub-centers.
pub fn running(events: &[Recorded], project: &str) -> Vec<String> {
    let registry = Registry::shared(events);
    (registry.list().into_iter())
        .filter(|e| e.project == project && !e.state.is_some_and(SessionState::is_terminal))
        .filter(|e| e.record.role == Role::Center && e.record.started_by.is_some())
        .filter(|e| !is_research(&e.record.number))
        .map(|e| e.record.number.clone())
        .collect()
}

/// The running sub-centers that started no line, run or merge which is still active.
pub fn idle(events: &[Recorded], project: &str) -> Vec<String> {
    let active = active_now(events);
    let mut list = running(events, project);
    list.retain(|number| !active.iter().any(|a| &a.started_by == number));
    list
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::session::record_created;
    use crate::testdir::TestDir;
    use kapel_core::core::Core;
    use kapel_sessions::{Effort, Permissions, RoleVariant, SessionRecord, SystemRef};

    fn started(number: &str) -> SessionRecord {
        SessionRecord {
            number: number.into(),
            device: "dev-a".into(),
            folder: "f".into(),
            role: Role::Center,
            model: "m1".into(),
            effort: Effort::Low,
            permissions: Permissions::Default,
            system: SystemRef {
                name: "sys".into(),
                package_version: "1.2".into(),
            },
            variant: RoleVariant::Executor,
            resumes: None,
            started_by: Some("1".into()),
            connection: None,
        }
    }

    #[test]
    fn running_and_idle_leave_a_research_session_out_and_keep_a_subcenter() -> Result<(), Box<dyn std::error::Error>> {
        let dir = TestDir::new("substop", "research")?;
        let mut core = Core::open(&dir.join("j.jsonl"))?;
        for number in ["7", "research-2"] {
            record_created(&mut core, &started(number), "p")?;
        }
        assert_eq!(running(core.events_after(0), "p"), ["7"]);
        assert_eq!(idle(core.events_after(0), "p"), ["7"]);
        assert!(is_research("research-2") && !is_research("7"));
        Ok(())
    }

    #[test]
    fn running_lists_a_session_created_between_two_calls() -> Result<(), Box<dyn std::error::Error>> {
        let dir = TestDir::new("substop", "grown")?;
        let mut core = Core::open(&dir.join("j.jsonl"))?;
        record_created(&mut core, &started("7"), "p")?;
        assert_eq!(running(core.events_after(0), "p"), ["7"]);
        record_created(&mut core, &started("8"), "p")?;
        assert_eq!(running(core.events_after(0), "p"), ["7", "8"]);
        Ok(())
    }
}
