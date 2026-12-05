//! The Environment section of a project: its system, package version, rules and documents (R-107, R-084).

use crate::live::Live;
use kapel_journal::Recorded;
use kapel_link::EnvironmentSection;
use kapel_project::projectsystem::current_system;
use kapel_wire::systemword::systems_from_journal;

/// The system and its package version come from the journal, the rules and documents from the hook.
/// Systems that cannot be read from the journal leave only the package version unknown and give the reason.
pub fn section(events: &[Recorded], project: &str, live: &mut impl Live) -> EnvironmentSection {
    let system = current_system(project, events);
    let store = systems_from_journal(events);
    let systems_unreadable = store.as_ref().err().map(|error| format!("{error:?}"));
    let entry = store.as_ref().ok().zip(system.as_deref());
    let entry = entry.and_then(|(store, name)| store.get(name));
    EnvironmentSection {
        package_version: entry.map(|entry| entry.system().version().0.to_string()),
        system,
        systems_unreadable,
        rules: live.rules(project),
        documents: live.documents(project),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::backend::Backend;
    use crate::live::NoLive;
    use kapel_core::core::Core;
    use kapel_env::change::Actor;
    use kapel_journal::Who;
    use kapel_link::{Document, Page, Query};
    use kapel_model::Role;
    use kapel_system::edit::Edit;
    use kapel_system::{record::Author, system::System};
    use kapel_wire::systemword::{Asked, change_system, create_system};
    use serde_json::{Value, json};

    type R = Result<(), Box<dyn std::error::Error>>;

    /// Knows the rules, documents and repository of the project "p" only.
    struct Known;

    impl Live for Known {
        fn rules(&mut self, project: &str) -> Vec<String> {
            (project == "p").then(|| "english".to_string()).into_iter().collect()
        }

        fn documents(&mut self, project: &str) -> Vec<Document> {
            (project == "p").then(guide).into_iter().collect()
        }

        fn repository(&mut self, project: &str) -> Option<String> {
            (project == "p").then(|| "user@host:p.git".to_string())
        }
    }

    fn guide() -> Document {
        Document {
            name: "guide".into(),
            path: "docs/guide.md".into(),
        }
    }

    fn put(core: &mut Core, kind: &str, role: &str, data: Value) -> R {
        let event = json!({"seq": 0, "kind": kind, "project": "p", "who": {"role": role}, "data": data});
        core.record(serde_json::from_value(event)?)?;
        Ok(())
    }

    fn answered<L: Live>(live: L, core: &Core) -> Result<(EnvironmentSection, Option<String>), String> {
        let mut backend = Backend::new(live);
        let environment = backend.page_at(core, &Query::ProjectEnvironment { project: "p".into() }, 0);
        let info = backend.page_at(core, &Query::ProjectInfo { project: "p".into() }, 0);
        match (environment, info) {
            (Ok(Page::ProjectEnvironment(section)), Ok(Page::ProjectInfo(info))) => Ok((section, info.repository)),
            other => Err(format!("{other:?}")),
        }
    }

    #[test]
    fn the_environment_and_repository_of_a_project_come_from_the_journal_and_the_hook() -> R {
        let dir = std::env::temp_dir().join(format!("kapel-pages-envpage-{}", std::process::id()));
        std::fs::create_dir_all(&dir)?;
        let mut core = Core::open(&dir.join("j.jsonl"))?;
        let package = json!({"version": 1, "elements": [], "docs": []});
        let card = json!({"number": 1, "name": "p", "kind": "new", "package": 1});
        put(
            &mut core,
            "project_registered",
            "program",
            json!({"card": card, "package": package}),
        )?;
        let empty = EnvironmentSection {
            system: None,
            package_version: None,
            systems_unreadable: None,
            rules: Vec::new(),
            documents: Vec::new(),
        };
        assert_eq!(answered(NoLive, &core)?, (empty, None));

        let system: System = serde_json::from_value(json!({
            "name": "web", "logic": "l", "steps": [], "rules": [], "utilities": [], "hooks": [],
            "watchers": [], "counters": [], "plan_template": "t", "package": package,
        }))?;
        let who = Who {
            role: Role::Center,
            session: Some("s7".into()),
            env: None,
            model: None,
        };
        let (author, actor) = (Author::new(who).map_err(|e| format!("{e:?}"))?, Actor::Center);
        let asked = Asked {
            project: "p",
            actor: &actor,
            author: &author,
        };
        create_system(&mut core, asked, system).map_err(|e| format!("{e:?}"))?;
        change_system(&mut core, asked, "web", &Edit::SetLogic("new".into()), "why").map_err(|e| format!("{e:?}"))?;
        put(
            &mut core,
            "project_system_switched",
            "owner",
            json!({"system": "web", "from": null}),
        )?;
        let full = EnvironmentSection {
            system: Some("web".into()),
            package_version: Some("2".into()),
            systems_unreadable: None,
            rules: vec!["english".into()],
            documents: vec![guide()],
        };
        assert_eq!(answered(Known, &core)?, (full, Some("user@host:p.git".into())));
        let unknown = Backend::new(Known).page_at(&core, &Query::ProjectEnvironment { project: "q".into() }, 0);
        assert!(unknown.is_err(), "{unknown:?}");
        drop(std::fs::remove_dir_all(&dir));
        Ok(())
    }

    #[test]
    fn a_broken_system_record_leaves_only_the_package_version_unknown() -> R {
        let dir = std::env::temp_dir().join(format!("kapel-pages-envpage-broken-{}", std::process::id()));
        std::fs::create_dir_all(&dir)?;
        let mut core = Core::open(&dir.join("j.jsonl"))?;
        let package = json!({"version": 1, "elements": [], "docs": []});
        let card = json!({"number": 1, "name": "p", "kind": "new", "package": 1});
        let registered = json!({"card": card, "package": package});
        put(&mut core, "project_registered", "program", registered)?;
        let switched = json!({"system": "web", "from": null});
        put(&mut core, "project_system_switched", "owner", switched)?;
        put(&mut core, "system_created", "center", json!({"system": "web"}))?;
        let reason = systems_from_journal(core.events_after(0))
            .err()
            .map(|error| format!("{error:?}"));
        assert!(reason.is_some());
        let rest = EnvironmentSection {
            system: Some("web".into()),
            package_version: None,
            systems_unreadable: reason,
            rules: vec!["english".into()],
            documents: vec![guide()],
        };
        let query = Query::ProjectEnvironment { project: "p".into() };
        let page = Backend::new(Known).page_at(&core, &query, 0);
        assert!(
            matches!(&page, Ok(Page::ProjectEnvironment(section)) if *section == rest),
            "{page:?}"
        );
        drop(std::fs::remove_dir_all(&dir));
        Ok(())
    }
}
