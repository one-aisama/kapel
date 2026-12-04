//! The history of one declared setting of a project at the system level (R-144, R-106).

use crate::declaredfacts::project_facts;
use crate::declaredvalue::DeclaredValueError;
use crate::systemword::systems_from_journal;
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

/// The declaration of the setting in the system content stored under `key`, if it has one.
fn declared(data: &Json, key: &str, name: &str) -> Result<Option<Declaration>, DeclaredValueError> {
    let Some(system) = data.get(key).and_then(|value| System::deserialize(value).ok()) else {
        return Ok(None);
    };
    let elements = system.package.elements.iter();
    for element in elements.filter(|element| element.kind == ElementKind::Setting) {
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
/// the setting and their defaults for these facts differ. The reason is that of the new default.
fn system_row(record: &Recorded, name: &str, facts: &[Fact]) -> Result<Option<Row>, DeclaredValueError> {
    let event = record.event();
    let Some(data) = &event.data else { return Ok(None) };
    let (Some(old), Some(new)) = (declared(data, "was", name)?, declared(data, "became", name)?) else {
        return Ok(None);
    };
    let (was, (became, why)) = (old.default_for(facts).0, new.default_for(facts));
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

/// The changes of the default of the setting `name` in the successive versions of the project's
/// current system, in journal order, for the facts the project has now; none without a system.
pub fn declared_history(events: &[Recorded], project: &str, name: &str) -> Result<Vec<Row>, DeclaredValueError> {
    systems_from_journal(events).map_err(DeclaredValueError::Systems)?;
    let Some(system) = current_system(project, events) else {
        return Ok(Vec::new());
    };
    let facts = project_facts(events, project);
    let mut rows = Vec::new();
    for record in events {
        let event = record.event();
        let changed = event.data.as_ref().and_then(|data| data.get("system")?.as_str());
        if event.kind == "system_changed" && changed == Some(system.as_str()) {
            rows.extend(system_row(record, name, &facts)?);
        }
    }
    Ok(rows)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::newprojectrecord::fixtures::{package, system};
    use crate::projectlife::switch_project_system;
    use crate::systemword::{Asked, change_system_guard, create_system};
    use crate::testdir::TestDir;
    use kapel_core::core::Core;
    use kapel_env::change::{Actor, Change};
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
    fn only_a_system_change_of_the_default_gives_a_row() -> Result<(), Box<dyn std::error::Error>> {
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
            why: "exposed".into(),
        };
        assert_eq!(declared_history(events, "p", "tls")?, [expected]);
        Ok(())
    }
}
