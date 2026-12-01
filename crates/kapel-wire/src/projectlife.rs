//! A project's switch of system and its return from the archive, recorded in the journal (R-134, R-135, R-099).

use crate::systemword::{JournalSystemsError, systems_from_journal};
use kapel_core::core::{Core, CoreError};
use kapel_journal::{Event, Recorded, Who};
use kapel_project::archive::{self, ArchiveError};
use kapel_project::projectsystem::{self, SwitchError};
use kapel_system::store::SystemStore;

/// Why a project's system was not switched, or the project not returned.
#[derive(Debug, thiserror::Error)]
pub enum ProjectLifeError {
    #[error("the systems in the journal cannot be trusted: {0:?}")]
    History(JournalSystemsError),
    #[error("the switch of the system is refused: {0:?}")]
    Switch(SwitchError),
    #[error("the return from the archive is refused: {0:?}")]
    Archive(ArchiveError),
    #[error("{0}")]
    Core(#[from] CoreError),
}

/// The owner's live switch of the system the project is built by (R-135).
pub fn switch_project_system(core: &mut Core, project: &str, who: Who, system: &str) -> Result<(), ProjectLifeError> {
    record_checked(core, |events, store| {
        let made = projectsystem::switch_system(project, events, who, system, store);
        made.map_err(ProjectLifeError::Switch)
    })
}

/// The owner's return of an archived project (R-134).
pub fn return_project(core: &mut Core, project: &str, who: Who) -> Result<(), ProjectLifeError> {
    record_checked(core, |events, store| {
        let made = archive::return_project(project, events, who, store);
        made.map_err(ProjectLifeError::Archive)
    })
}

/// Runs the call on the events and the systems replayed from them and records its event;
/// a refusal records nothing (R-099).
fn record_checked(
    core: &mut Core,
    call: impl FnOnce(&[Recorded], &SystemStore) -> Result<Event, ProjectLifeError>,
) -> Result<(), ProjectLifeError> {
    let events = core.events_after(0);
    let store = systems_from_journal(events).map_err(ProjectLifeError::History)?;
    let event = call(events, &store)?;
    core.record(event)?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::systemword::{Asked, create_system};
    use crate::testdir::TestDir;
    use kapel_env::change::Actor;
    use kapel_env::class::{Class, Element, ElementKind, Topic};
    use kapel_env::package::{Package, Version};
    use kapel_model::Role;
    use kapel_project::card::{ProjectKind, register};
    use kapel_project::registry::registration_event;
    use kapel_system::record::Author;
    use kapel_system::system::System;
    use serde_json::json;

    fn who(role: Role) -> Who {
        Who {
            role,
            session: Some("s1".into()),
            env: None,
            model: None,
        }
    }

    #[test]
    fn a_switch_and_a_return_are_recorded_and_a_refusal_is_not() -> Result<(), Box<dyn std::error::Error>> {
        let dir = TestDir::new("projectlife", "live")?;
        let path = dir.join("j.jsonl");
        let mut core = Core::open(&path)?;
        let author = Author::new(who(Role::Center)).map_err(|e| format!("{e:?}"))?;
        let asked = Asked {
            project: "kapel",
            actor: &Actor::Center,
            author: &author,
        };
        let element = Element {
            id: "a".into(),
            kind: ElementKind::Guard,
            class: Class::Quality,
            topic: Topic::Other,
            enabled: true,
            text: "x".into(),
        };
        let package = Package {
            version: Version(1),
            elements: vec![element],
            docs: vec![],
        };
        for name in ["web", "docs", "old"] {
            let system = System {
                name: name.into(),
                logic: "build in steps".into(),
                steps: vec![],
                rules: vec![],
                utilities: vec![],
                hooks: vec![],
                watchers: vec![],
                counters: vec![],
                plan_template: "template".into(),
                package: package.clone(),
            };
            create_system(&mut core, asked, system).map_err(|e| format!("{e:?}"))?;
        }
        let archive_system = |core: &mut Core, name: &str| -> Result<(), Box<dyn std::error::Error>> {
            let mut store = systems_from_journal(core.events_after(0)).map_err(|e| format!("{e:?}"))?;
            let draft = store.archive(name, &[], &author).map_err(|e| format!("{e:?}"))?;
            core.record(draft.into_event(0, "kapel"))?;
            Ok(())
        };
        archive_system(&mut core, "old")?;
        let reg = register(1, "p", ProjectKind::New, &package).map_err(|e| format!("{e:?}"))?;
        core.record(registration_event(&reg, who(Role::Owner))?)?;
        let owner = || who(Role::Owner);
        let refused = |core: &mut Core, role, system: Option<&str>, expected: &str| {
            let before = std::fs::read(&path)?;
            let got = match system {
                Some(system) => switch_project_system(core, "p", who(role), system),
                None => return_project(core, "p", who(role)),
            };
            let got = format!("{got:?}");
            assert_eq!(got, format!("Err({expected})"));
            assert_eq!(std::fs::read(&path)?, before);
            Ok::<_, std::io::Error>(())
        };
        refused(&mut core, Role::Owner, Some("none"), "Switch(UnknownSystem)")?;
        refused(&mut core, Role::Owner, Some("old"), "Switch(ArchivedSystem)")?;
        refused(&mut core, Role::Center, Some("web"), "Switch(NotOwner)")?;
        refused(&mut core, Role::Owner, None, "Archive(NotArchived)")?;

        switch_project_system(&mut core, "p", owner(), "web")?;
        let last = core.events_after(0).last().ok_or("no event")?.event();
        assert_eq!(
            (last.kind.as_str(), last.project.as_str()),
            (projectsystem::SWITCHED, "p")
        );
        assert_eq!(last.who, owner());
        assert_eq!(last.data, Some(json!({"system": "web", "from": null})));

        let archived = archive::archive_project("p", core.events_after(0), owner()).map_err(|e| format!("{e:?}"))?;
        core.record(archived)?;
        archive_system(&mut core, "web")?;
        refused(&mut core, Role::Center, None, "Archive(NotOwner)")?;
        refused(&mut core, Role::Owner, None, "Archive(SystemArchived(\"web\"))")?;
        switch_project_system(&mut core, "p", owner(), "docs")?;
        return_project(&mut core, "p", owner())?;
        let reopened = Core::open(&path)?;
        assert!(!archive::archived("p", reopened.events_after(0)));
        let current = projectsystem::current_system("p", reopened.events_after(0));
        assert_eq!(current.as_deref(), Some("docs"));
        Ok(())
    }
}
