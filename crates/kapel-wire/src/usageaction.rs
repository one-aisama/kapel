//! What a system does at the usage threshold, set by the owner and folded from the journal (R-039).

use crate::base::draft_in;
use crate::systemword::{JournalSystemsError, systems_from_journal};
use kapel_core::core::{Core, CoreError};
use kapel_journal::{KAPEL_WIDE, Recorded, Who};
use kapel_model::Role;
use kapel_project::projectsystem::current_system;
use serde_json::json;

const KIND: &str = "system_usage_action_set";

/// What happens when the usage of a connection reaches its threshold.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AtThreshold {
    /// Stop new work and stop the sub-centers at a safe point.
    Stop,
    /// Hand the work to another connection that still has usage.
    HandOver,
}

const ACTIONS: [(AtThreshold, &str); 2] = [(AtThreshold::Stop, "stop"), (AtThreshold::HandOver, "hand_over")];

/// Why the action of a system was not set.
#[derive(Debug, thiserror::Error)]
pub enum UsageActionError {
    #[error("only the owner sets what happens at the usage threshold")]
    NotOwner,
    #[error("the system is unknown")]
    UnknownSystem,
    #[error("the system is archived")]
    ArchivedSystem,
    #[error("the systems in the journal cannot be trusted: {0:?}")]
    History(JournalSystemsError),
    #[error("{0}")]
    Core(#[from] CoreError),
}

/// Records the owner's choice for the system; a refusal records nothing.
pub fn set_usage_action(core: &mut Core, system: &str, action: AtThreshold, who: Who) -> Result<(), UsageActionError> {
    if who.role != Role::Owner {
        return Err(UsageActionError::NotOwner);
    }
    let store = systems_from_journal(core.events_after(0)).map_err(UsageActionError::History)?;
    if store.get(system).ok_or(UsageActionError::UnknownSystem)?.is_archived() {
        return Err(UsageActionError::ArchivedSystem);
    }
    let name = ACTIONS.iter().find(|(a, _)| *a == action).map_or("", |(_, name)| name);
    let data = json!({"system": system, "action": name});
    let mut event = draft_in(KAPEL_WIDE, KIND, Role::Owner, None, data);
    event.who = who;
    core.record(event)?;
    Ok(())
}

/// The latest action set for the project's current system; `Stop` when there is none.
pub fn usage_action(events: &[Recorded], project: &str) -> AtThreshold {
    let Some(system) = current_system(project, events) else {
        return AtThreshold::Stop;
    };
    events
        .iter()
        .rev()
        .map(Recorded::event)
        .filter(|e| e.kind == KIND && e.project == KAPEL_WIDE && e.who.role == Role::Owner)
        .filter_map(|e| e.data.as_ref())
        .filter(|data| data["system"].as_str() == Some(system.as_str()))
        .find_map(|data| ACTIONS.iter().find(|(_, name)| data["action"].as_str() == Some(*name)))
        .map_or(AtThreshold::Stop, |(action, _)| *action)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::newprojectrecord::fixtures::{package, system};
    use crate::projectlife::switch_project_system;
    use crate::systemlife::archive_system;
    use crate::systemword::{Asked, create_system};
    use crate::testdir::TestDir;
    use kapel_env::change::Actor;
    use kapel_project::card::{ProjectKind, register};
    use kapel_project::registry::registration_event;
    use kapel_system::record::Author;
    use kapel_system::system::System;

    type R = Result<(), Box<dyn std::error::Error>>;

    fn who(role: Role) -> Who {
        Who {
            role,
            session: Some("s1".into()),
            env: None,
            model: None,
        }
    }

    /// A journal with the systems "web", "docs" and the archived "old", and the project "p" built by "web".
    fn journal(name: &str) -> Result<(TestDir, Core), Box<dyn std::error::Error>> {
        let dir = TestDir::new("usageaction", name)?;
        let mut core = Core::open(&dir.join("j.jsonl"))?;
        let author = Author::new(who(Role::Center)).map_err(|e| format!("{e:?}"))?;
        for name in ["web", "docs", "old"] {
            let system = System {
                name: name.into(),
                ..system()
            };
            let asked = Asked {
                project: "p",
                actor: &Actor::Center,
                author: &author,
            };
            create_system(&mut core, asked, system).map_err(|e| format!("{e:?}"))?;
        }
        archive_system(&mut core, "p", "old", &author).map_err(|e| format!("{e:?}"))?;
        let project = register(1, "p", ProjectKind::New, &package()).map_err(|e| format!("{e:?}"))?;
        core.record(registration_event(&project, who(Role::Owner))?)?;
        switch_project_system(&mut core, "p", who(Role::Owner), "web")?;
        Ok((dir, core))
    }

    fn set(core: &mut Core, system: &str, action: AtThreshold) -> Result<(), UsageActionError> {
        set_usage_action(core, system, action, who(Role::Owner))
    }

    #[test]
    fn default_is_stop() -> R {
        let (_dir, core) = journal("default")?;
        assert_eq!(usage_action(core.events_after(0), "p"), AtThreshold::Stop);
        assert_eq!(usage_action(core.events_after(0), "none"), AtThreshold::Stop);
        Ok(())
    }

    #[test]
    fn set_is_read_and_the_latest_wins() -> R {
        let (_dir, mut core) = journal("latest")?;
        set(&mut core, "web", AtThreshold::HandOver)?;
        assert_eq!(usage_action(core.events_after(0), "p"), AtThreshold::HandOver);
        let last = core.events_after(0).last().ok_or("no event")?.event();
        assert_eq!((last.kind.as_str(), last.project.as_str()), (KIND, KAPEL_WIDE));
        assert_eq!(last.data, Some(json!({"system": "web", "action": "hand_over"})));
        set(&mut core, "web", AtThreshold::Stop)?;
        assert_eq!(usage_action(core.events_after(0), "p"), AtThreshold::Stop);
        Ok(())
    }

    #[test]
    fn a_switch_of_the_system_follows_the_new_system() -> R {
        let (_dir, mut core) = journal("switch")?;
        set(&mut core, "docs", AtThreshold::HandOver)?;
        assert_eq!(usage_action(core.events_after(0), "p"), AtThreshold::Stop);
        switch_project_system(&mut core, "p", who(Role::Owner), "docs")?;
        assert_eq!(usage_action(core.events_after(0), "p"), AtThreshold::HandOver);
        Ok(())
    }

    #[test]
    fn a_refusal_records_nothing() -> R {
        use UsageActionError::{ArchivedSystem, NotOwner, UnknownSystem};
        let (_dir, mut core) = journal("refusal")?;
        let before = core.events_after(0).len();
        let mut refused = |system: &str, role| set_usage_action(&mut core, system, AtThreshold::HandOver, who(role));
        assert!(matches!(refused("web", Role::Center), Err(NotOwner)));
        assert!(matches!(refused("none", Role::Owner), Err(UnknownSystem)));
        assert!(matches!(refused("old", Role::Owner), Err(ArchivedSystem)));
        assert_eq!(core.events_after(0).len(), before);
        Ok(())
    }
}
