//! Live archive of a system and the history of its life, both from the journal (R-136, R-099).

use kapel_core::core::Core;
use kapel_env::change::Actor;
use kapel_journal::Recorded;
use kapel_project::systemuse::{units_at_work, users_of};
use kapel_system::archive::ArchiveError;
use kapel_system::lifehistory::{LifeRow, life_history};
use kapel_system::record::LifeAuthor;

use crate::systemword::{JournalSystemsError, LiveError, record_checked, systems_from_journal};

/// Archives the system and records it under `project`; refused while a project outside the
/// archive is built by it or a unit given out under it is at work, and a refusal records nothing.
pub fn archive_system(
    core: &mut Core,
    project: &str,
    name: &str,
    author: impl Into<LifeAuthor>,
) -> Result<(), LiveError> {
    let author = author.into();
    let users = users_of(name, core.events_after(0));
    let at_work = units_at_work(name, core.events_after(0));
    record_checked(core, project, &Actor::Center, name, |store| {
        let draft = store.archive(name, &users, &author).map_err(LiveError::Archive)?;
        if !at_work.is_empty() {
            return Err(LiveError::Archive(ArchiveError::UnitsAtWork(at_work)));
        }
        Ok(draft)
    })
}

/// The rows of the system's life, only from a journal whose systems can be trusted.
pub fn system_history(core: &Core, name: &str) -> Result<Vec<LifeRow>, JournalSystemsError> {
    let events = core.events_after(0);
    systems_from_journal(events)?;
    Ok(life_history(events.iter().map(Recorded::event), name))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::systemword::{Asked, create_system};
    use crate::testdir::TestDir;
    use kapel_env::class::{Class, Element, ElementKind, Topic};
    use kapel_env::package::{Package, Version};
    use kapel_journal::Who;
    use kapel_model::Role;
    use kapel_project::card::{ProjectKind, register};
    use kapel_project::projectsystem::switch_system;
    use kapel_project::registry::registration_event;
    use kapel_system::lifehistory::LifeWhat;
    use kapel_system::record::Author;
    use kapel_system::system::System;

    #[test]
    fn a_used_system_is_archived_only_after_the_switch_away() -> Result<(), Box<dyn std::error::Error>> {
        let dir = TestDir::new("systemlife", "archive")?;
        let path = dir.join("j.jsonl");
        let mut core = Core::open(&path)?;
        let who = |role| Who {
            role,
            session: Some("s7".into()),
            env: None,
            model: None,
        };
        let author = Author::new(who(Role::Center)).map_err(|e| format!("{e:?}"))?;
        let package = Package {
            version: Version(1),
            elements: vec![Element {
                id: "a".into(),
                kind: ElementKind::Guard,
                class: Class::Quality,
                topic: Topic::Other,
                enabled: true,
                text: "x".into(),
            }],
            docs: vec![],
        };
        for name in ["web", "docs"] {
            let asked = Asked {
                project: "kapel",
                actor: &Actor::Center,
                author: &author,
            };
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
        let shop = register(1, "shop", ProjectKind::New, &package).map_err(|e| format!("{e:?}"))?;
        core.record(registration_event(&shop, who(Role::Owner))?)?;
        let switch = |core: &mut Core, system: &str| -> Result<(), Box<dyn std::error::Error>> {
            let events = core.events_after(0);
            let store = systems_from_journal(events).map_err(|e| format!("{e:?}"))?;
            let event = switch_system("shop", events, who(Role::Owner), system, &store);
            core.record(event.map_err(|e| format!("{e:?}"))?)?;
            Ok(())
        };
        switch(&mut core, "web")?;

        let before = std::fs::read(&path)?;
        let got = archive_system(&mut core, "kapel", "web", &author);
        let in_use = ArchiveError::InUse(vec!["shop".into()]);
        assert!(matches!(&got, Err(LiveError::Archive(e)) if *e == in_use), "{got:?}");
        assert_eq!(std::fs::read(&path)?, before);

        switch(&mut core, "docs")?;
        archive_system(&mut core, "kapel", "web", &author).map_err(|e| format!("{e:?}"))?;
        let last = core.events_after(0).last().ok_or("no event")?.event();
        assert_eq!(last.project, "kapel");
        let rows = system_history(&core, "web").map_err(|e| format!("{e:?}"))?;
        let what: Vec<_> = rows.into_iter().map(|row| row.what).collect();
        assert_eq!(what, [LifeWhat::Created, LifeWhat::Archived]);
        Ok(())
    }
}
