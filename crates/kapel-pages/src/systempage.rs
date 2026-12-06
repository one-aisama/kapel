//! The page of one system: its parts, package versions and life, folded from the journal (R-084, R-136).

use kapel_core::core::Core;
use kapel_core::pages::Refusal;
use kapel_journal::Recorded;
use kapel_link::{Done, SystemItem, SystemPage, SystemRecord, SystemSection, SystemVersion};
use kapel_model::Role;
use kapel_project::systemuse::users_of;
use kapel_system::history::package_history;
use kapel_system::lifehistory::{LifeWhat, life_history};
use kapel_system::system::System;
use kapel_system::view::{ViewSection, items};
use kapel_wire::rolemodel::{role_by_name, role_name, set_system_role_model, system_role_models};
use kapel_wire::systemword::systems_from_journal;
use serde_json::Value;

/// Records the owner's choice of the model of a role of a system (R-013, R-106).
pub fn set_role_model(
    core: &mut Core,
    system: &str,
    role: &str,
    model: &str,
    why: &str,
    now_ms: u64,
) -> Result<Done, Refusal> {
    let role = role_by_name(role).ok_or_else(|| Refusal::Refused(format!("unknown role {role}")))?;
    set_system_role_model(core, system, role, model, "owner", why, now_ms).map_err(Refusal::Refused)?;
    Ok(Done {
        seq: core.events_after(0).last().map(|r| r.event().seq),
    })
}

fn model_section(events: &[Recorded], name: &str) -> SystemSection {
    let models = system_role_models(events, name);
    let roles = ["center", "sub_center", "executor", "reviewer", "runner"];
    let listed = roles.into_iter().filter_map(role_by_name).filter_map(|role| {
        let id = role_name(role);
        Some(SystemItem {
            id: id.into(),
            description: models.get(role)?.into(),
            location: format!("{name}/models/{id}"),
        })
    });
    SystemSection {
        title: "Role models".into(),
        items: listed.collect(),
    }
}

/// The history rows of the role model changes of the named system.
fn model_changes<'a>(events: &'a [Recorded], name: &'a str) -> impl Iterator<Item = SystemRecord> + 'a {
    events.iter().map(Recorded::event).filter_map(move |event| {
        let data = event.data.as_ref()?;
        let text = |key: &str| data.get(key).and_then(Value::as_str);
        if event.kind != "role_model_changed" || text("system") != Some(name) {
            return None;
        }
        let (role, was, became) = (text("role")?, text("was").unwrap_or("none"), text("became")?);
        Some(SystemRecord {
            seq: event.seq,
            session: event.who.session.clone(),
            what: format!("model of {role} changed from {was} to {became}: {}", text("why")?),
        })
    })
}

/// The history rows of the usage threshold actions the owner set for the named system.
fn usage_changes<'a>(events: &'a [Recorded], name: &'a str) -> impl Iterator<Item = SystemRecord> + 'a {
    events.iter().map(Recorded::event).filter_map(move |event| {
        let data = event.data.as_ref()?;
        let action = data.get("action").and_then(Value::as_str)?;
        if event.kind != "system_usage_action_set" || event.who.role != Role::Owner {
            return None;
        }
        (data.get("system").and_then(Value::as_str) == Some(name)).then(|| SystemRecord {
            seq: event.seq,
            session: event.who.session.clone(),
            what: format!("at the usage threshold: {action}"),
        })
    })
}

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
    let life = life.into_iter().map(|row| SystemRecord {
        seq: row.seq,
        session: row.session,
        what: in_words(row.what),
    });
    let mut history: Vec<_> = life
        .chain(model_changes(events, name))
        .chain(usage_changes(events, name))
        .collect();
    history.sort_by_key(|record| record.seq);
    let mut sections: Vec<_> = ViewSection::ALL.map(|s| section(system, s)).into();
    sections.push(model_section(events, name));
    Ok(SystemPage {
        name: name.into(),
        version: system.version().0,
        archived: entry.is_archived(),
        copied_from: entry.origin().map(|origin| origin.system.clone()),
        projects: users_of(name, events),
        sections,
        package_history: versions.collect(),
        history,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::backend::Backend;
    use crate::live::NoLive;
    use kapel_core::core::Core;
    use kapel_core::pages::{Pages, Refusal};
    use kapel_env::change::Actor;
    use kapel_journal::Who;
    use kapel_link::{Action, Page, Query};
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
        let expected = ViewSection::ALL.map(ViewSection::label).into_iter();
        assert_eq!(titles, expected.chain(["Role models"]).collect::<Vec<_>>());
        let listed = web.sections.iter().flat_map(|s| &s.items);
        let listed: Vec<_> = listed.map(|i| i.description.as_str()).collect();
        assert_eq!(listed, ["l", "English only [center]", "guide", "code-map"]);
        assert_eq!(
            web.sections[ViewSection::ALL.len() - 1]
                .items
                .first()
                .map(|i| i.location.as_str()),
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

    #[test]
    fn a_role_model_set_over_the_backend_is_shown_with_its_change() -> Result<(), Box<dyn std::error::Error>> {
        let dir = std::env::temp_dir().join(format!("kapel-pages-sysmodel-{}", std::process::id()));
        std::fs::create_dir_all(&dir)?;
        let mut core = Core::open(&dir.join("j.jsonl"))?;
        let system: System = serde_json::from_value(json!({
            "name": "web", "logic": "l", "steps": [], "rules": [], "utilities": [], "hooks": [],
            "watchers": [], "counters": [], "plan_template": "t",
            "package": {"version": 1, "elements": [], "docs": []},
        }))?;
        let (first, actor) = (author("s7")?, Actor::Center);
        let asked = Asked {
            project: "kapel",
            actor: &actor,
            author: &first,
        };
        create_system(&mut core, asked, system).map_err(|e| format!("{e:?}"))?;
        let mut backend = Backend::new(NoLive);
        let set = |role: &str, model: &str, why: &str| Action::SetRoleModel {
            system: "web".into(),
            role: role.into(),
            model: model.into(),
            why: why.into(),
        };
        for action in [set("executor", "sonnet", "start"), set("executor", "opus", "harder")] {
            backend.act(&mut core, &action).map_err(|e| format!("{e:?}"))?;
        }
        let before = core.events_after(0).len();
        for refused in [set("nobody", "opus", "x"), set("executor", "opus", "x")] {
            let answer = backend.act(&mut core, &refused);
            assert!(matches!(answer, Err(Refusal::Refused(_))), "{answer:?}");
        }
        assert_eq!(core.events_after(0).len(), before);
        let web = page(core.events_after(0), "web")?;
        let models = web.sections.iter().find(|s| s.title == "Role models");
        let listed = models.into_iter().flat_map(|s| &s.items);
        let listed: Vec<_> = listed.map(|i| (&*i.id, &*i.description, &*i.location)).collect();
        assert_eq!(listed, [("executor", "opus", "web/models/executor")]);
        assert_eq!(
            web.history.last().map(|r| r.what.as_str()),
            Some("model of executor changed from sonnet to opus: harder")
        );
        drop(std::fs::remove_dir_all(&dir));
        Ok(())
    }

    #[test]
    fn a_usage_action_set_over_the_backend_is_shown_on_the_page() -> Result<(), Box<dyn std::error::Error>> {
        let dir = std::env::temp_dir().join(format!("kapel-pages-sysusage-{}", std::process::id()));
        std::fs::create_dir_all(&dir)?;
        let mut core = Core::open(&dir.join("j.jsonl"))?;
        let system: System = serde_json::from_value(json!({
            "name": "web", "logic": "l", "steps": [], "rules": [], "utilities": [], "hooks": [],
            "watchers": [], "counters": [], "plan_template": "t",
            "package": {"version": 1, "elements": [], "docs": []},
        }))?;
        let (first, actor) = (author("s7")?, Actor::Center);
        let asked = Asked {
            project: "kapel",
            actor: &actor,
            author: &first,
        };
        create_system(&mut core, asked, system).map_err(|e| format!("{e:?}"))?;
        let mut backend = Backend::new(NoLive);
        let set = Action::SetUsageAction {
            system: "web".into(),
            action: "hand_over".into(),
        };
        backend.act(&mut core, &set).map_err(|e| format!("{e:?}"))?;
        let web = page(core.events_after(0), "web")?;
        let last = web.history.last().map(|r| r.what.as_str());
        assert_eq!(last, Some("at the usage threshold: hand_over"));
        drop(std::fs::remove_dir_all(&dir));
        Ok(())
    }
}
