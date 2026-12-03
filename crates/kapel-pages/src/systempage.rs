//! The page of one system: its parts and projects, folded from the journal (R-084, R-136).

use kapel_journal::Recorded;
use kapel_link::{SystemItem, SystemPage, SystemSection};
use kapel_project::systemuse::users_of;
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

/// The page of the named system, archived or not; an unknown name is an error.
pub fn page(events: &[Recorded], name: &str) -> Result<SystemPage, String> {
    let store = systems_from_journal(events).map_err(|error| format!("{error:?}"))?;
    let entry = store.get(name).ok_or_else(|| format!("no system {name}"))?;
    let system = entry.system();
    Ok(SystemPage {
        name: name.into(),
        version: system.version().0,
        archived: entry.is_archived(),
        copied_from: entry.origin().map(|origin| origin.system.clone()),
        projects: users_of(name, events),
        sections: ViewSection::ALL.map(|s| section(system, s)).into(),
        package_history: Vec::new(),
        history: Vec::new(),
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
    use kapel_system::record::Author;
    use kapel_wire::systemword::{Asked, create_system};
    use serde_json::json;

    #[test]
    fn a_created_system_shows_its_sections_and_an_unknown_name_is_refused() -> Result<(), Box<dyn std::error::Error>> {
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
        let who = Who {
            role: Role::Center,
            session: Some("s7".into()),
            env: None,
            model: None,
        };
        let author = Author::new(who).map_err(|e| format!("{e:?}"))?;
        let asked = Asked {
            project: "kapel",
            actor: &Actor::Center,
            author: &author,
        };
        create_system(&mut core, asked, system).map_err(|e| format!("{e:?}"))?;

        let mut backend = Backend::new(NoLive);
        let query = |name: &str| Query::System { name: name.into() };
        let page = backend.page_at(&core, &query("web"), 0);
        let Ok(Page::System(web)) = page else {
            return Err(format!("{page:?}").into());
        };
        assert_eq!((web.name.as_str(), web.version, web.archived), ("web", 1, false));
        assert_eq!((web.copied_from, web.projects.len()), (None, 0));
        let titles: Vec<_> = web.sections.iter().map(|s| s.title.as_str()).collect();
        assert_eq!(titles, ViewSection::ALL.map(ViewSection::label));
        let listed = web.sections.iter().flat_map(|s| &s.items);
        let listed: Vec<_> = listed.map(|i| (i.description.as_str(), i.location.as_str())).collect();
        assert_eq!(
            listed,
            [
                ("l", "web/logic"),
                ("English only", "rules/english"),
                ("guide", "docs/guide.md"),
                ("code-map", "docs/map.md")
            ]
        );
        let unknown = backend.page_at(&core, &query("nope"), 0);
        assert!(matches!(unknown, Err(Refusal::Refused(_))), "{unknown:?}");
        drop(std::fs::remove_dir_all(&dir));
        Ok(())
    }
}
