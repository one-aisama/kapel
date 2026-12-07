//! The owner's archive of a system (R-136).

use kapel_core::core::Core;
use kapel_core::pages::Refusal;
use kapel_env::change::Actor;
use kapel_journal::Who;
use kapel_link::Done;
use kapel_model::Role;
use kapel_system::record::LifeAuthor;
use kapel_wire::systemlife::archive_system;
use kapel_wire::systemword::{LiveError, copy_system_by};

const PROJECT: &str = "kapel";

fn author() -> Result<LifeAuthor, Refusal> {
    let who = Who {
        role: Role::Owner,
        session: None,
        env: None,
        model: None,
    };
    LifeAuthor::new(who).map_err(|e| Refusal::Refused(e.to_string()))
}

fn finish(core: &Core, result: Result<(), LiveError>) -> Result<Done, Refusal> {
    match result {
        Ok(()) => Ok(Done {
            seq: core.events_after(0).last().map(|r| r.event().seq),
        }),
        Err(LiveError::Journal(e)) => Err(Refusal::Unavailable(e.to_string())),
        Err(other) => Err(Refusal::Refused(other.to_string())),
    }
}

/// Archives the system; the refusal names the projects or units that still use it.
pub fn archive(core: &mut Core, name: &str) -> Result<Done, Refusal> {
    let result = archive_system(core, PROJECT, name, &author()?);
    finish(core, result)
}

/// Copies the system under a new name; the owner's word is cited by its journal reference.
pub fn copy(core: &mut Core, source: &str, name: &str, owner_word: Option<&str>) -> Result<Done, Refusal> {
    let actor = match owner_word {
        Some(reference) => {
            Actor::owner_word(reference).ok_or_else(|| Refusal::Refused("blank owner word".to_string()))?
        }
        None => Actor::Center,
    };
    let result = copy_system_by(core, PROJECT, &actor, &author()?, source, name);
    finish(core, result)
}

#[cfg(test)]
mod tests {
    use super::*;
    use kapel_env::change::Actor;
    use kapel_env::class::{Class, Element, ElementKind, Topic};
    use kapel_env::package::{Package, Version};
    use kapel_project::card::{ProjectKind, register};
    use kapel_project::projectsystem::switch_system;
    use kapel_project::registry::registration_event;
    use kapel_system::record::Author;
    use kapel_system::system::System;
    use kapel_wire::systemword::{Asked, create_system, systems_from_journal};

    #[test]
    fn a_system_is_archived_and_one_in_use_is_refused_with_its_project() -> Result<(), Box<dyn std::error::Error>> {
        let dir = std::env::temp_dir().join(format!("kapel-pages-sysact-{}", std::process::id()));
        std::fs::create_dir_all(&dir)?;
        let mut core = Core::open(&dir.join("j.jsonl"))?;
        let who = |role| Who {
            role,
            session: Some("s7".into()),
            env: None,
            model: None,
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
        let system = System {
            name: "web".into(),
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
        let author = Author::new(who(Role::Center)).map_err(|e| format!("{e:?}"))?;
        let asked = Asked {
            project: PROJECT,
            actor: &Actor::Center,
            author: &author,
        };
        let spare = System {
            name: "spare".into(),
            ..system.clone()
        };
        create_system(&mut core, asked, system).map_err(|e| format!("{e:?}"))?;
        let asked = Asked {
            project: PROJECT,
            actor: &Actor::Center,
            author: &author,
        };
        create_system(&mut core, asked, spare).map_err(|e| format!("{e:?}"))?;
        let shop = register(1, "shop", ProjectKind::New, &package).map_err(|e| format!("{e:?}"))?;
        core.record(registration_event(&shop, who(Role::Owner))?)?;
        let events = core.events_after(0);
        let store = systems_from_journal(events).map_err(|e| format!("{e:?}"))?;
        let switched = switch_system("shop", events, who(Role::Owner), "web", &store).map_err(|e| format!("{e:?}"))?;
        core.record(switched)?;

        let archived = archive(&mut core, "spare").map_err(|e| format!("{e:?}"))?;
        assert_eq!(archived.seq, core.events_after(0).last().map(|r| r.event().seq));
        let refused = archive(&mut core, "web");
        assert!(
            matches!(&refused, Err(Refusal::Refused(r)) if r == "the system builds these projects: shop"),
            "{refused:?}"
        );
        drop(std::fs::remove_dir_all(&dir));
        Ok(())
    }

    #[test]
    fn a_copy_is_listed_and_a_copy_onto_a_taken_name_is_refused() -> Result<(), Box<dyn std::error::Error>> {
        let dir = std::env::temp_dir().join(format!("kapel-pages-syscopy-{}", std::process::id()));
        std::fs::create_dir_all(&dir)?;
        let mut core = Core::open(&dir.join("j.jsonl"))?;
        let package = Package {
            version: Version(1),
            elements: vec![],
            docs: vec![],
        };
        let system = System {
            name: "web".into(),
            logic: "build in steps".into(),
            steps: vec![],
            rules: vec![],
            utilities: vec![],
            hooks: vec![],
            watchers: vec![],
            counters: vec![],
            plan_template: "template".into(),
            package,
        };
        let who = Who {
            role: Role::Center,
            session: Some("s7".into()),
            env: None,
            model: None,
        };
        let author = Author::new(who).map_err(|e| format!("{e:?}"))?;
        let asked = Asked {
            project: PROJECT,
            actor: &Actor::Center,
            author: &author,
        };
        create_system(&mut core, asked, system).map_err(|e| format!("{e:?}"))?;

        let copied = copy(&mut core, "web", "web2", None).map_err(|e| format!("{e:?}"))?;
        assert_eq!(copied.seq, core.events_after(0).last().map(|r| r.event().seq));
        let store = systems_from_journal(core.events_after(0)).map_err(|e| format!("{e:?}"))?;
        assert!(store.get("web2").is_some());
        let refused = copy(&mut core, "web", "web2", None);
        assert!(matches!(refused, Err(Refusal::Refused(_))), "{refused:?}");
        drop(std::fs::remove_dir_all(&dir));
        Ok(())
    }
}
