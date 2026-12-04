//! The history of one declared setting of a project at the system and project levels (R-144, R-106).

use crate::declaredfacts::project_facts;
use crate::declaredlog::{Change, replay_overrides};
use crate::declaredvalue::DeclaredValueError;
use crate::systemword::systems_from_journal;
use kapel_env::change::Actor;
use kapel_env::class::ElementKind;
use kapel_env::declared::{Declaration, Fact, Value, parse_declaration};
use kapel_journal::{Recorded, Who};
use kapel_project::projectsystem::current_system;
use kapel_system::system::System;
use serde::Deserialize;
use serde_json::Value as Json;

/// Where a change of a setting was made.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Level {
    System,
    Project,
}

/// One change of a setting, with the number and time of its journal event.
#[derive(Debug, Clone, PartialEq)]
pub struct Row {
    pub level: Level,
    pub seq: u64,
    pub at_ms: u64,
    pub was: Value,
    pub became: Value,
    pub who: Who,
    /// The journal reference of the owner's word, if the owner asked for the change.
    pub owner_word: Option<String>,
    pub why: String,
}

/// The declaration of the setting in the system content stored under `key`, if an enabled element has it.
fn declared(data: &Json, key: &str, name: &str) -> Result<Option<Declaration>, DeclaredValueError> {
    let Some(system) = data.get(key).and_then(|value| System::deserialize(value).ok()) else {
        return Ok(None);
    };
    let elements = system.package.elements.iter();
    for element in elements.filter(|e| e.kind == ElementKind::Setting && e.enabled) {
        let declaration = parse_declaration(&element.text).map_err(|error| DeclaredValueError::Declaration {
            id: element.id.clone(),
            error,
        })?;
        if declaration.name == name {
            return Ok(Some(declaration));
        }
    }
    Ok(None)
}

/// The change of the default that a change of the system made; none unless both versions declare
/// the setting and their defaults for these facts differ. The reason is the one recorded with the
/// change of the system, or that of the new default when the change records none.
fn system_row(record: &Recorded, name: &str, facts: &[Fact]) -> Result<Option<Row>, DeclaredValueError> {
    let event = record.event();
    let Some(data) = &event.data else { return Ok(None) };
    let (Some(old), Some(new)) = (declared(data, "was", name)?, declared(data, "became", name)?) else {
        return Ok(None);
    };
    let (was, (became, reason)) = (old.default_for(facts).0, new.default_for(facts));
    let recorded = data.get("why").and_then(Json::as_str);
    let why = recorded.filter(|why| !why.trim().is_empty()).unwrap_or(reason);
    Ok((was != became).then(|| Row {
        level: Level::System,
        seq: event.seq,
        at_ms: record.at_ms(),
        was: was.clone(),
        became: became.clone(),
        who: event.who.clone(),
        owner_word: data.get("owner_word").and_then(Json::as_str).map(str::to_string),
        why: why.to_string(),
    }))
}

/// A project override as a row; `record` is the event the change was read from.
fn project_row(record: &Recorded, change: Change) -> Row {
    let accepted = change.accepted;
    Row {
        level: Level::Project,
        seq: record.event().seq,
        at_ms: change.at_ms,
        was: accepted.was,
        became: accepted.became,
        who: record.event().who.clone(),
        owner_word: match accepted.who {
            Actor::Center => None,
            Actor::OwnerWord(word) => Some(word.reference().to_string()),
        },
        why: accepted.why,
    }
}

/// The changes of the setting `name` in journal order: those of its default in the successive
/// versions of the project's current system, for the facts the project has now, and the overrides
/// of the project; none without a system.
pub fn declared_history(events: &[Recorded], project: &str, name: &str) -> Result<Vec<Row>, DeclaredValueError> {
    systems_from_journal(events).map_err(DeclaredValueError::Systems)?;
    let Some(system) = current_system(project, events) else {
        return Ok(Vec::new());
    };
    let facts = project_facts(events, project);
    // One change for each override event of the project, in journal order.
    let mut overrides = replay_overrides(events, project)?.history.into_iter();
    let mut rows = Vec::new();
    for record in events {
        let event = record.event();
        let changed = event.data.as_ref().and_then(|data| data.get("system")?.as_str());
        if event.kind == "system_changed" && changed == Some(system.as_str()) {
            rows.extend(system_row(record, name, &facts)?);
        } else if event.kind == "declared_setting_changed" && event.project == project {
            let own = overrides.next().filter(|change| change.accepted.name == name);
            rows.extend(own.map(|change| project_row(record, change)));
        }
    }
    Ok(rows)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::declaredlog::override_setting;
    use crate::declaredvalue::effective_settings;
    use crate::newprojectrecord::fixtures::{package, system};
    use crate::projectlife::switch_project_system;
    use crate::systemword::{Asked, LiveError, change_system_guard, create_system, record_checked};
    use crate::testdir::TestDir;
    use kapel_core::core::Core;
    use kapel_env::change::Change;
    use kapel_env::class::{Class, Element};
    use kapel_model::Role;
    use kapel_project::card::{ProjectKind, register};
    use kapel_project::registry::registration_event;
    use kapel_system::record::Author;

    fn declaration(default: &str, reason: &str) -> String {
        format!(
            "name = 'tls'\ngroup = 'net'\ndomain = {{ values = ['off', 'on'] }}\n\
             default = '{default}'\nreason = '{reason}'"
        )
    }

    #[test]
    fn system_changes_of_the_default_and_project_overrides_give_rows() -> Result<(), Box<dyn std::error::Error>> {
        let dir = TestDir::new("declaredhistory", "system")?;
        let mut core = Core::open(&dir.join("j.jsonl"))?;
        let who = |role| Who {
            role,
            session: Some("s1".into()),
            env: None,
            model: None,
        };
        let author = Author::new(who(Role::Center)).map_err(|e| format!("{e:?}"))?;
        let asked = Asked {
            project: "p",
            actor: &Actor::Center,
            author: &author,
        };
        let mut web = system();
        web.package.elements.push(Element {
            id: "tls".into(),
            kind: ElementKind::Setting,
            class: Class::Quality,
            text: declaration("off", "local"),
            ..package().elements.remove(0)
        });
        create_system(&mut core, asked, web).map_err(|e| format!("{e:?}"))?;
        let card = register(1, "p", ProjectKind::New, &package()).map_err(|e| format!("{e:?}"))?;
        core.record(registration_event(&card, who(Role::Owner))?)?;
        switch_project_system(&mut core, "p", who(Role::Owner), "web")?;
        // The first change leaves the default as it was.
        for new_text in [declaration("off", "reworded"), declaration("on", "exposed")] {
            let edit = Change::Edit { new_text };
            change_system_guard(&mut core, asked, "web", "tls", edit, "edited").map_err(|e| format!("{e:?}"))?;
        }
        let events = core.events_after(0);
        let last = events.last().ok_or("empty")?;
        let expected = Row {
            level: Level::System,
            seq: last.event().seq,
            at_ms: last.at_ms(),
            was: Value::Text("off".into()),
            became: Value::Text("on".into()),
            who: who(Role::Center),
            owner_word: None,
            why: "edited".into(),
        };
        assert_eq!(declared_history(events, "p", "tls")?, std::slice::from_ref(&expected));
        let mut settings: Vec<_> = effective_settings(events, "p")?
            .into_iter()
            .map(|e| e.setting)
            .collect();
        let owner = Actor::owner_word("J-7").ok_or("blank")?;
        let off = Value::Text("off".into());
        override_setting(&mut core, "p", &settings, "tls", off.clone(), &owner, "slow")?;
        let record = core.events_after(0).last().ok_or("empty")?;
        let overridden = Row {
            level: Level::Project,
            seq: record.event().seq,
            at_ms: record.at_ms(),
            was: Value::Text("on".into()),
            became: off,
            who: Who {
                session: None,
                ..who(Role::Owner)
            },
            owner_word: Some("J-7".into()),
            why: "slow".into(),
        };
        // An override of another setting stays out of this history.
        settings[0].declaration.name = "log".into();
        let off = Value::Text("off".into());
        override_setting(&mut core, "p", &settings, "log", off, &owner, "noisy")?;
        // A change that records no reason gives the row the reason of the new default.
        let new_text = declaration("off", "closed");
        let edit = Change::Edit { new_text };
        record_checked(&mut core, "p", &Actor::Center, "web", |store| {
            let made = store.change_guard("web", "tls", edit, &Actor::Center, "edited", &author);
            let mut draft = made.map_err(LiveError::Guard)?;
            draft.data.as_object_mut().map(|data| data.remove("why"));
            Ok(draft)
        })
        .map_err(|e| format!("{e:?}"))?;
        let rows = declared_history(core.events_after(0), "p", "tls")?;
        assert_eq!(rows.len(), 3);
        assert_eq!(rows[..2], [expected, overridden]);
        assert_eq!((rows[2].level, rows[2].why.as_str()), (Level::System, "closed"));
        // A switched-off element declares nothing: no value in force, no row for its default.
        change_system_guard(&mut core, asked, "web", "tls", Change::SwitchOff, "unused")
            .map_err(|e| format!("{e:?}"))?;
        assert!(effective_settings(core.events_after(0), "p")?.is_empty());
        let new_text = declaration("on", "hidden");
        let edit = Change::Edit { new_text };
        change_system_guard(&mut core, asked, "web", "tls", edit, "edited").map_err(|e| format!("{e:?}"))?;
        assert_eq!(declared_history(core.events_after(0), "p", "tls")?, rows);
        Ok(())
    }
}
