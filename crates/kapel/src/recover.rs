//! Restart recovery: drops the sessions of the previous process (R-010, R-099).

use kapel_core::core::{Core, CoreError};
use kapel_journal::{Event, Recorded, Who};
use kapel_model::Role;
use kapel_plan::PlanFile;
use kapel_sessions::Registry;
use serde_json::json;

const DROPPED: &str = "session_dropped";

/// Called once at start, all-or-nothing: no session of the previous process is alive.
pub fn recover(core: &mut Core, project: &str, _plan: &PlanFile) -> Result<(), CoreError> {
    core.batch(|core| {
        let registry = Registry::from_events(core.events_after(0));
        for entry in registry.list() {
            if entry.project != project || entry.state.is_some_and(|s| s.is_terminal()) {
                continue;
            }
            let number = entry.record.number.as_str();
            // A session that never started stays without a state after a drop, so its event is looked up.
            let dropped = (core.events_after(0).iter().map(Recorded::event))
                .any(|e| e.kind == DROPPED && e.who.session.as_deref() == Some(number));
            if !dropped {
                let mut event = program_event(project, DROPPED, None);
                (event.who.role, event.who.session) = (entry.record.role, Some(number.to_string()));
                core.record(event)?;
            }
        }
        Ok(())
    })
}

/// A program event with the restart as its reason; seq 0, `Core::record` sets it.
fn program_event(project: &str, kind: &str, unit: Option<&str>) -> Event {
    let who = Who {
        role: Role::Program,
        session: None,
        env: None,
        model: None,
    };
    Event {
        seq: 0,
        kind: kind.to_string(),
        project: project.to_string(),
        who,
        unit: unit.map(str::to_string),
        attempt: None,
        run: None,
        device: None,
        commit: None,
        package_version: None,
        outcome: None,
        cause: None,
        data: Some(json!({"reason": "the core restarted"})),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use kapel_sessions::{Effort, NewSession, Permissions, SessionRecord, SystemRef, created_event};

    type R = Result<(), Box<dyn std::error::Error>>;

    /// A temp folder that is removed when dropped, also when an assert fails.
    struct Dir(std::path::PathBuf);

    impl Drop for Dir {
        fn drop(&mut self) {
            drop(std::fs::remove_dir_all(&self.0));
        }
    }

    fn session(core: &mut Core, project: &str, number: &str, kinds: &[&str]) -> R {
        let new = NewSession {
            device: "d".into(),
            folder: "f".into(),
            role: Role::Executor,
            model: "m".into(),
            effort: Effort::Low,
            permissions: Permissions::Default,
            started_by: None,
        };
        let system = SystemRef {
            name: "s".into(),
            package_version: "1".into(),
        };
        let record = SessionRecord::new(new, system, number.into())?;
        let created = created_event(&record, project).into_event(core.next_seq()?);
        core.append(created)?;
        for kind in kinds {
            let mut event = program_event(project, kind, None);
            event.who.session = Some(number.into());
            core.record(event)?;
        }
        Ok(())
    }

    #[test]
    fn a_restart_drops_each_open_session_of_the_project_once() -> R {
        let dir = Dir(std::env::temp_dir().join(format!("kapel-recover-{}", std::process::id())));
        std::fs::create_dir_all(&dir.0)?;
        let journal = dir.0.join("journal.jsonl");
        let mut core = Core::open(&journal)?;
        let plan = kapel_plan::parse_plan("wave = 1").map_err(|e| format!("{e:?}"))?;
        session(&mut core, "p", "1", &["session_init"])?;
        session(&mut core, "p", "2", &[])?;
        session(&mut core, "p", "3", &["session_init", "session_result"])?;
        session(&mut core, "other", "4", &["session_init"])?;
        let start = core.events_after(0).len();
        recover(&mut core, "p", &plan)?;
        let added: Vec<_> = (core.events_after(0).iter().skip(start).map(Recorded::event))
            .map(|e| {
                (
                    e.kind.as_str(),
                    e.project.as_str(),
                    e.who.role,
                    e.who.session.as_deref(),
                )
            })
            .collect();
        let want = [
            (DROPPED, "p", Role::Executor, Some("1")),
            (DROPPED, "p", Role::Executor, Some("2")),
        ];
        assert_eq!(added, want);
        for recorded in core.events_after(0).iter().skip(start) {
            assert_eq!(recorded.event().data, Some(json!({"reason": "the core restarted"})));
        }
        drop(core);
        let mut core = Core::open(&journal)?;
        let reopened = core.events_after(0).len();
        recover(&mut core, "p", &plan)?;
        assert_eq!(core.events_after(0).len(), reopened);
        Ok(())
    }
}
