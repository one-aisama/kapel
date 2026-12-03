//! The page of one system: its parts, package versions and life, folded from the journal (R-084, R-136).

use kapel_journal::Recorded;
use kapel_link::{SystemItem, SystemPage, SystemRecord, SystemSection, SystemVersion};
use kapel_project::systemuse::users_of;
use kapel_system::history::package_history;
use kapel_system::lifehistory::{LifeWhat, life_history};
use kapel_system::system::System;
use kapel_system::view::{ViewSection, items};
use kapel_wire::systemword::systems_from_journal;

fn section(system: &System, section: ViewSection) -> SystemSection {
    let listed = items(system, section).into_iter().map(|item| SystemItem {
        id: item.id,
        description: item.description,
        location: item.location,
    });
    SystemSection {
        title: section.label().into(),
        items: listed.collect(),
    }
}

fn in_words(what: LifeWhat) -> String {
    match what {
        LifeWhat::Created => "created".into(),
        LifeWhat::CopiedFrom { system, version } => format!("copied from {system} at version {version}"),
        LifeWhat::Changed { version, why } => format!("changed to version {version}: {why}"),
        LifeWhat::CopiedTo { system } => format!("copied to {system}"),
        LifeWhat::Archived => "archived".into(),
    }
}

/// The page of the named system, archived or not; an unknown name is an error.
pub fn page(events: &[Recorded], name: &str) -> Result<SystemPage, String> {
    let store = systems_from_journal(events).map_err(|error| format!("{error:?}"))?;
    let entry = store.get(name).ok_or_else(|| format!("no system {name}"))?;
    let system = entry.system();
    let versions = package_history(entry).into_iter().map(|row| SystemVersion {
        version: row.version,
        session: row.session,
        location: row.location,
        description: row.description,
    });
    let life = life_history(events.iter().map(Recorded::event), name);
    let history = life.into_iter().map(|row| SystemRecord {
        seq: row.seq,
        session: row.session,
        what: in_words(row.what),
    });
    Ok(SystemPage {
        name: name.into(),
        version: system.version().0,
        archived: entry.is_archived(),
        copied_from: entry.origin().map(|origin| origin.system.clone()),
        projects: users_of(name, events),
        sections: ViewSection::ALL.map(|s| section(system, s)).into(),
        package_history: versions.collect(),
        history: history.collect(),
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::backend::Backend;
    use crate::live::NoLive;
    use kapel_core::core::Core;
    use kapel_core::pages::Refusal;
    use kapel_env::change::Actor;
    use kapel_journal::Who;
    use kapel_link::{Page, Query};
    use kapel_model::Role;
    use kapel_system::edit::{Edit, Section};
    use kapel_system::record::Author;
    use kapel_wire::systemlife::archive_system;
    use kapel_wire::systemword::{Asked, change_system, copy_system, create_system};
    use serde_json::json;

    fn author(session: &str) -> Result<Author, String> {
        let who = Who {
            role: Role::Center,
            session: Some(session.into()),
            env: None,
            model: None,
        };
        Author::new(who).map_err(|e| format!("{e:?}"))
    }

    #[test]
    fn a_changed_copied_and_archived_system_shows_its_parts_and_histories() -> Result<(), Box<dyn std::error::Error>> {
        let dir = std::env::temp_dir().join(format!("kapel-pages-syspage-{}", std::process::id()));
        std::fs::create_dir_all(&dir)?;
        let mut core = Core::open(&dir.join("j.jsonl"))?;
        let rule = json!({"id": "english", "description": "English only", "location": "rules/english", "body": "b"});
        let docs = json!([{"id": "guide", "path": "docs/guide.md"}, {"id": "code-map", "path": "docs/map.md"}]);
        let system: System = serde_json::from_value(json!({
            "name": "web", "logic": "l", "steps": [], "rules": [rule], "utilities": [], "hooks": [],
            "watchers": [], "counters": [], "plan_template": "t",
            "package": {"version": 1, "elements": [], "docs": docs},
        }))?;
        let mut changed = system.rules[0].clone();
        changed.roles = vec![Role::Center];
        let (first, second, actor) = (author("s7")?, author("s8")?, Actor::Center);
        let asked = |author| Asked {
            project: "kapel",
            actor: &actor,
            author,
        };
        create_system(&mut core, asked(&first), system).map_err(|e| format!("{e:?}"))?;
        let edit = Edit::PutPart {
            section: Section::Rules,
            part: changed,
        };
        change_system(&mut core, asked(&second), "web", &edit, "narrower").map_err(|e| format!("{e:?}"))?;
        copy_system(&mut core, asked(&second), "web", "docs").map_err(|e| format!("{e:?}"))?;
        archive_system(&mut core, "kapel", "web", &second).map_err(|e| format!("{e:?}"))?;

        let mut backend = Backend::new(NoLive);
        let query = |name: &str| Query::System { name: name.into() };
        let Ok(Page::System(web)) = backend.page_at(&core, &query("web"), 0) else {
            return Err("no page".into());
        };
        assert_eq!((web.version, web.archived, web.copied_from), (2, true, None));
        let titles: Vec<_> = web.sections.iter().map(|s| s.title.as_str()).collect();
        assert_eq!(titles, ViewSection::ALL.map(ViewSection::label));
        let listed = web.sections.iter().flat_map(|s| &s.items);
        let listed: Vec<_> = listed.map(|i| i.description.as_str()).collect();
        assert_eq!(listed, ["l", "English only [center]", "guide", "code-map"]);
        assert_eq!(
            web.sections.last().map(|s| s.items[0].location.as_str()),
            Some("docs/map.md")
        );
        let versions = web.package_history.iter().map(|v| (v.version, v.session.as_str()));
        assert_eq!(versions.collect::<Vec<_>>(), [(1, "s7"), (2, "s8")]);
        let history: Vec<_> = web.history.iter().map(|r| r.what.as_str()).collect();
        assert_eq!(
            history,
            [
                "created",
                "changed to version 2: narrower",
                "copied to docs",
                "archived"
            ]
        );
        let copy = page(core.events_after(0), "docs")?;
        assert_eq!(copy.copied_from.as_deref(), Some("web"));
        assert_eq!(copy.history[0].what, "copied from web at version 2");
        let unknown = backend.page_at(&core, &query("nope"), 0);
        assert!(matches!(unknown, Err(Refusal::Refused(_))), "{unknown:?}");
        drop(std::fs::remove_dir_all(&dir));
        Ok(())
    }
}
