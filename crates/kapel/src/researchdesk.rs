//! The research desk: keeps the open researches and records their reports (R-016).

use std::collections::HashMap;

use kapel_core::core::{Core, CoreError};
use kapel_journal::Recorded;
use kapel_model::Role;
use kapel_sessions::Registry;
use kapel_wire::research::record_report;

/// The open researches: the session number of each and the plan item or requirement it relies on.
#[derive(Default)]
pub struct ResearchDesk {
    pub open: HashMap<String, String>,
}

impl ResearchDesk {
    /// Whether `number` is the session of an open research.
    pub fn owns(&self, number: &str) -> bool {
        self.open.contains_key(number)
    }

    /// Closes the research of `number` and records its report once; a missing text records that the session ended
    /// without a result. A session that is no open research records nothing.
    pub fn ended(&mut self, core: &mut Core, project: &str, number: &str, text: Option<&str>) -> Result<(), CoreError> {
        let Some(relies_on) = self.open.remove(number) else {
            return Ok(());
        };
        let text = text.unwrap_or("the session ended without a result");
        record_report(core, project, number, &relies_on, text)
    }
}

/// The project's latest center session that is not ended and has no starter.
pub fn main_center(events: &[Recorded], project: &str) -> Option<String> {
    let registry = Registry::from_events(events);
    let centers = registry.by_project_role(project, Role::Center);
    let open = |e: &&&kapel_sessions::Entry| e.record.started_by.is_none() && e.state.is_none_or(|s| !s.is_terminal());
    centers.iter().rfind(open).map(|e| e.record.number.clone())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testdir::TestDir;
    use kapel_sessions::{Effort, Permissions, RoleVariant, SessionRecord, SystemRef, created_event};
    use kapel_wire::session::record_created;

    type R = Result<(), Box<dyn std::error::Error>>;

    fn session(number: &str, role: Role, by: Option<&str>) -> SessionRecord {
        SessionRecord {
            number: number.into(),
            device: "dev-a".into(),
            folder: "f".into(),
            role,
            model: "m1".into(),
            effort: Effort::Low,
            permissions: Permissions::Default,
            system: SystemRef {
                name: "sys".into(),
                package_version: "1".into(),
            },
            variant: RoleVariant::Executor,
            resumes: None,
            started_by: by.map(Into::into),
            connection: None,
        }
    }

    fn mark(core: &mut Core, rec: &SessionRecord, kind: &str) -> R {
        let mut new = created_event(rec, "p");
        new.kind = kind.into();
        let event = new.into_event(core.next_seq()?);
        core.append(event)?;
        Ok(())
    }

    fn reports(core: &Core) -> Vec<Option<&serde_json::Value>> {
        let events = core.events_after(0).iter().map(Recorded::event);
        events
            .filter(|e| e.kind == "research_report")
            .map(|e| e.data.as_ref())
            .collect()
    }

    #[test]
    fn an_open_research_is_owned_and_its_report_is_recorded_once() -> R {
        let dir = TestDir::new("researchdesk", "ended")?;
        let mut core = Core::open(&dir.join("j.jsonl"))?;
        let mut desk = ResearchDesk::default();
        desk.open.insert("r-1".into(), "P-1".into());
        desk.open.insert("r-2".into(), "R-016".into());
        assert!(desk.owns("r-1") && !desk.owns("r-3"));
        desk.ended(&mut core, "p", "r-1", Some("found"))?;
        desk.ended(&mut core, "p", "r-1", Some("again"))?;
        desk.ended(&mut core, "p", "r-3", Some("none"))?;
        assert!(!desk.owns("r-1") && desk.owns("r-2"));
        desk.ended(&mut core, "p", "r-2", None)?;
        let want = [
            serde_json::json!({"session": "r-1", "relies_on": "P-1", "text": "found"}),
            serde_json::json!({"session": "r-2", "relies_on": "R-016", "text": "the session ended without a result"}),
        ];
        assert_eq!(reports(&core), want.iter().map(Some).collect::<Vec<_>>());
        Ok(())
    }

    #[test]
    fn the_main_center_is_the_latest_unended_center_without_a_starter() -> R {
        let dir = TestDir::new("researchdesk", "main")?;
        let mut core = Core::open(&dir.join("j.jsonl"))?;
        assert_eq!(main_center(core.events_after(0), "p"), None);
        let first = session("c-1", Role::Center, None);
        record_created(&mut core, &first, "p")?;
        record_created(&mut core, &session("c-2", Role::Center, None), "p")?;
        record_created(&mut core, &session("c-3", Role::Center, Some("c-1")), "p")?;
        record_created(&mut core, &session("x-4", Role::Executor, None), "p")?;
        record_created(&mut core, &session("c-5", Role::Center, None), "q")?;
        assert_eq!(main_center(core.events_after(0), "p").as_deref(), Some("c-2"));
        mark(&mut core, &first, "session_init")?;
        mark(&mut core, &first, "session_dropped")?;
        mark(&mut core, &session("c-2", Role::Center, None), "session_init")?;
        mark(&mut core, &session("c-2", Role::Center, None), "session_dropped")?;
        assert_eq!(main_center(core.events_after(0), "p"), None);
        Ok(())
    }
}
