//! Tests: the life cycle of a system, end to end on a real journal (R-136).

use crate::projectlife::switch_project_system;
use crate::systemlife::{archive_system, system_history};
use crate::systemword::{Asked, LiveError, change_system, copy_system, create_system, systems_from_journal};
use crate::testdir::TestDir;
use kapel_core::core::Core;
use kapel_env::change::Actor;
use kapel_env::class::{Class, Element, ElementKind, Topic};
use kapel_env::package::{Package, Version};
use kapel_journal::Who;
use kapel_model::Role;
use kapel_project::card::{ProjectKind, register};
use kapel_project::registry::registration_event;
use kapel_system::archive::ArchiveError;
use kapel_system::content::Part;
use kapel_system::edit::Edit;
use kapel_system::lifehistory::LifeWhat;
use kapel_system::record::Author;
use kapel_system::store::Origin;
use kapel_system::system::System;

type Fallible<T = ()> = Result<T, Box<dyn std::error::Error>>;

fn who(role: Role) -> Who {
    Who {
        role,
        session: Some("s7".into()),
        env: None,
        model: None,
    }
}

fn author() -> Fallible<Author> {
    Ok(Author::new(who(Role::Center)).map_err(|e| format!("{e:?}"))?)
}

fn asked(author: &Author) -> Asked<'_> {
    Asked {
        project: "kapel",
        actor: &Actor::Center,
        author,
    }
}

/// A journal with the systems "web" and "docs" and the project "shop" built by "web".
fn journal(dir: &TestDir) -> Fallible<Core> {
    let mut core = Core::open(&dir.join("j.jsonl"))?;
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
        let rule = Part {
            id: "small".into(),
            description: "Keeps units small".into(),
            location: "rules/small".into(),
            body: format!("{name} rule"),
        };
        let system = System {
            name: name.into(),
            logic: "build in steps".into(),
            steps: vec![],
            rules: vec![rule],
            utilities: vec![],
            hooks: vec![],
            watchers: vec![],
            counters: vec![],
            plan_template: "template".into(),
            package: package.clone(),
        };
        create_system(&mut core, asked(&author()?), system).map_err(|e| format!("{e:?}"))?;
    }
    let card = register(1, "shop", ProjectKind::Existing, &package).map_err(|e| format!("{e:?}"))?;
    core.record(registration_event(&card, who(Role::Owner))?)?;
    switch_project_system(&mut core, "shop", who(Role::Owner), "web")?;
    Ok(core)
}

#[test]
fn a_used_system_is_copied_and_archived_only_after_the_switch() -> Fallible {
    let dir = TestDir::new("lifecycle-system", "life")?;
    let mut core = journal(&dir)?;
    let author = author()?;
    let edit = Edit::SetLogic("test first".into());
    change_system(&mut core, asked(&author), "web", &edit, "clearer").map_err(|e| format!("{e:?}"))?;

    let before = std::fs::read(dir.join("j.jsonl"))?;
    let got = archive_system(&mut core, "kapel", "web", &author);
    let in_use = ArchiveError::InUse(vec!["shop".into()]);
    assert!(matches!(&got, Err(LiveError::Archive(e)) if *e == in_use), "{got:?}");
    assert_eq!(std::fs::read(dir.join("j.jsonl"))?, before);

    copy_system(&mut core, asked(&author), "web", "shop-web").map_err(|e| format!("{e:?}"))?;
    switch_project_system(&mut core, "shop", who(Role::Owner), "docs")?;
    archive_system(&mut core, "kapel", "web", &author).map_err(|e| format!("{e:?}"))?;

    let reopened = Core::open(&dir.join("j.jsonl"))?;
    let store = systems_from_journal(reopened.events_after(0)).map_err(|e| format!("{e:?}"))?;
    let source = store.get("web").ok_or("no source")?;
    let copy = store.get("shop-web").ok_or("no copy")?;
    // The archived source stays readable.
    assert!(source.is_archived() && !copy.is_archived());
    assert_eq!(source.system().logic, "test first");
    let mut same_parts = source.system().clone();
    same_parts.name = "shop-web".into();
    assert_eq!(copy.system(), &same_parts);
    let origin = Origin {
        system: "web".into(),
        version: source.system().version().0,
    };
    assert_eq!(copy.origin(), Some(&origin));

    let history = |name| -> Fallible<Vec<LifeWhat>> {
        let rows = system_history(&reopened, name).map_err(|e| format!("{e:?}"))?;
        Ok(rows.into_iter().map(|row| row.what).collect())
    };
    let changed = LifeWhat::Changed {
        version: origin.version,
        why: "clearer".into(),
    };
    let copied_to = LifeWhat::CopiedTo {
        system: "shop-web".into(),
    };
    assert_eq!(
        history("web")?,
        [LifeWhat::Created, changed, copied_to, LifeWhat::Archived]
    );
    let copied_from = LifeWhat::CopiedFrom {
        system: origin.system,
        version: origin.version,
    };
    assert_eq!(history("shop-web")?, [copied_from]);
    Ok(())
}
