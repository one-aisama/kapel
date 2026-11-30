//! What each sub-center of a center leads: the active items its session started (R-016).

use crate::active::{Active, active_now};
use crate::session::registry_of;
use kapel_core::core::Core;

/// One sub-center and the active items it started.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Led {
    pub subcenter: String,
    pub active: Vec<Active>,
}

/// The sub-centers of a center in registry list order, each with its active items.
pub fn led_by(core: &Core, center_number: &str) -> Vec<Led> {
    let registry = registry_of(core);
    let active = active_now(core.events_after(0));
    registry
        .subcenters_of(center_number)
        .into_iter()
        .map(|entry| Led {
            subcenter: entry.record.number.clone(),
            active: active
                .iter()
                .filter(|a| a.started_by == entry.record.number)
                .cloned()
                .collect(),
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::active::{ActiveKind, record_active_started};
    use crate::session::record_created;
    use kapel_core::core::CoreError;
    use kapel_model::Role;
    use kapel_sessions::{Effort, Permissions, RoleVariant, SessionRecord, SystemRef};

    fn session(number: &str, started_by: Option<&str>) -> SessionRecord {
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
            started_by: started_by.map(String::from),
        }
    }

    fn core(name: &str) -> Result<Core, CoreError> {
        let dir = std::env::temp_dir().join(format!("kapel-wire-subcenter-{}-{name}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).map_err(|e| CoreError::JournalFault(e.to_string()))?;
        let mut core = Core::open(&dir.join("journal.jsonl"))?;
        record_created(&mut core, &session("1", None), "p")?;
        record_created(&mut core, &session("2", Some("1")), "p")?;
        record_created(&mut core, &session("3", Some("1")), "p")?;
        Ok(core)
    }

    #[test]
    fn each_subcenter_gets_its_own_lines_and_the_center_gets_none() -> Result<(), CoreError> {
        let mut core = core("lines")?;
        record_active_started(&mut core, ActiveKind::Line, "l-a", None, "2")?;
        record_active_started(&mut core, ActiveKind::Line, "l-b", None, "3")?;
        record_active_started(&mut core, ActiveKind::Line, "l-c", None, "1")?;
        let led = led_by(&core, "1");
        assert_eq!(led.len(), 2);
        assert_eq!(led[0].subcenter, "2");
        assert_eq!(led[1].subcenter, "3");
        assert_eq!(led[0].active.len(), 1);
        assert_eq!(led[0].active[0].id, "l-a");
        assert_eq!(led[1].active.len(), 1);
        assert_eq!(led[1].active[0].id, "l-b");
        Ok(())
    }

    #[test]
    fn a_subcenter_with_nothing_active_is_listed_empty() -> Result<(), CoreError> {
        let mut core = core("empty")?;
        record_active_started(&mut core, ActiveKind::Run, "r-a", None, "2")?;
        let led = led_by(&core, "1");
        assert_eq!(led.len(), 2);
        assert!(led[1].active.is_empty());
        Ok(())
    }
}
