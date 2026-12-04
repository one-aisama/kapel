//! The checks of the system a unit works under, for the gate to run (R-135, R-084, R-053).

use crate::systemword::{JournalSystemsError, systems_from_journal};
use kapel_env::checkscope::{ScopeError, Step, read_scope};
use kapel_env::class::ElementKind;
use kapel_journal::Recorded;
use kapel_project::systemuse::system_of_unit;

/// An enabled check of a system: the element's id and the script the gate runs.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SystemCheck {
    pub id: String,
    pub script: String,
}

/// Why the checks of a unit's system cannot be told.
#[derive(Debug, thiserror::Error)]
pub enum SystemChecksError {
    #[error("the systems in the journal cannot be trusted: {0:?}")]
    History(JournalSystemsError),
    #[error("the system the unit was given out under is not known: {0}")]
    Unknown(String),
    #[error("the scope of the check {check} cannot be read: {error}")]
    Scope { check: String, error: ScopeError },
}

/// The enabled checks of the gate step, in package order, of the current content of the system the
/// unit was given out under; guards and rules are not gate steps. Empty when no give-out under a
/// system was recorded.
pub fn system_checks(project: &str, unit: &str, events: &[Recorded]) -> Result<Vec<SystemCheck>, SystemChecksError> {
    let Some(name) = system_of_unit(project, unit, events) else {
        return Ok(Vec::new());
    };
    let store = systems_from_journal(events).map_err(SystemChecksError::History)?;
    let Some(entry) = store.get(&name) else {
        return Err(SystemChecksError::Unknown(name));
    };
    let mut checks = Vec::new();
    for element in &entry.system().package.elements {
        if element.kind != ElementKind::Check || !element.enabled {
            continue;
        }
        let scope = read_scope(&element.text).map_err(|error| SystemChecksError::Scope {
            check: element.id.clone(),
            error,
        })?;
        if scope.step == Step::Gate {
            checks.push(SystemCheck {
                id: element.id.clone(),
                script: element.text.clone(),
            });
        }
    }
    Ok(checks)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::projectlife::switch_project_system;
    use crate::systemword::{Asked, change_system_guard, create_system};
    use crate::testdir::TestDir;
    use kapel_core::core::Core;
    use kapel_env::change::{Actor, Change};
    use kapel_env::class::{Class, Element, Topic};
    use kapel_env::package::{Package, Version};
    use kapel_journal::Who;
    use kapel_model::Role;
    use kapel_project::card::{ProjectKind, register};
    use kapel_project::registry::registration_event;
    use kapel_project::systemuse::given_out_event;
    use kapel_system::record::Author;
    use kapel_system::system::System;
    use serde_json::json;

    fn element(id: &str, kind: ElementKind) -> Element {
        Element {
            id: id.into(),
            kind,
            class: Class::Quality,
            topic: Topic::Other,
            enabled: true,
            text: format!("run {id}"),
        }
    }

    fn system(name: &str, elements: Vec<Element>) -> System {
        System {
            name: name.into(),
            logic: "build in steps".into(),
            steps: vec![],
            rules: vec![],
            utilities: vec![],
            hooks: vec![],
            watchers: vec![],
            counters: vec![],
            plan_template: "template".into(),
            package: Package {
                version: Version(1),
                elements,
                docs: vec![],
            },
        }
    }

    fn scoped(id: &str, kind: ElementKind, text: &str) -> Element {
        Element {
            text: text.into(),
            ..element(id, kind)
        }
    }

    #[test]
    fn only_checks_of_the_gate_step_are_returned_and_a_bad_scope_is_an_error() -> Result<(), Box<dyn std::error::Error>>
    {
        let dir = TestDir::new("systemchecks", "scope")?;
        let mut core = Core::open(&dir.join("j.jsonl"))?;
        let who = |role| Who {
            role,
            session: Some("s7".into()),
            env: None,
            model: None,
        };
        let author = Author::new(who(Role::Center)).map_err(|e| format!("{e:?}"))?;
        let asked = Asked {
            project: "kapel",
            actor: &Actor::Center,
            author: &author,
        };
        let check = |id, text| scoped(id, ElementKind::Check, text);
        let mixed = vec![
            check("skeleton", "#kapel step: skeleton\ntrue"),
            check("named", "#kapel step: gate\ntrue"),
            check("release", "#kapel step: release\ntrue"),
            check("plain", "true"),
            scoped("rule", ElementKind::Rule, "#kapel step: gate\nbe brief"),
            scoped("words", ElementKind::Rule, "#kapel step: never"),
        ];
        let broken = vec![check("fine", "true"), check("bad", "#!/bin/sh\n#kapel step: never")];
        for made in [system("mixed", mixed), system("broken", broken)] {
            create_system(&mut core, asked, made).map_err(|e| format!("{e:?}"))?;
        }
        let guard = element("guard", ElementKind::Guard);
        let reg = register(1, "p", ProjectKind::New, &system("x", vec![guard]).package);
        core.record(registration_event(
            &reg.map_err(|e| format!("{e:?}"))?,
            who(Role::Owner),
        )?)?;
        for (name, unit) in [("mixed", "U-1"), ("broken", "U-2")] {
            switch_project_system(&mut core, "p", who(Role::Owner), name)?;
            let record = given_out_event("p", unit, core.events_after(0)).ok_or("no record")?;
            core.record(record)?;
        }

        let got = system_checks("p", "U-1", core.events_after(0))?;
        let ids: Vec<&str> = got.iter().map(|check| check.id.as_str()).collect();
        assert_eq!(ids, ["named", "plain"]);

        let error = system_checks("p", "U-2", core.events_after(0)).map_err(|error| error.to_string());
        assert_eq!(
            error,
            Err("the scope of the check bad cannot be read: line 2: unknown step".to_string())
        );
        Ok(())
    }

    #[test]
    fn a_unit_gets_the_enabled_checks_of_its_give_out_system() -> Result<(), Box<dyn std::error::Error>> {
        let dir = TestDir::new("systemchecks", "giveout")?;
        let mut core = Core::open(&dir.join("j.jsonl"))?;
        let who = |role| Who {
            role,
            session: Some("s7".into()),
            env: None,
            model: None,
        };
        let author = Author::new(who(Role::Center)).map_err(|e| format!("{e:?}"))?;
        let asked = Asked {
            project: "kapel",
            actor: &Actor::Center,
            author: &author,
        };
        let guard = element("guard", ElementKind::Guard);
        let [tests, off, lint, docs] = ["tests", "off", "lint", "docs"].map(|id| element(id, ElementKind::Check));
        let web = system("web", vec![tests, guard.clone(), off, lint]);
        for made in [web, system("docs", vec![docs])] {
            create_system(&mut core, asked, made).map_err(|e| format!("{e:?}"))?;
        }
        let switched = change_system_guard(&mut core, asked, "web", "off", Change::SwitchOff, "noisy");
        switched.map_err(|e| format!("{e:?}"))?;
        let reg = register(1, "p", ProjectKind::New, &system("x", vec![guard]).package);
        core.record(registration_event(
            &reg.map_err(|e| format!("{e:?}"))?,
            who(Role::Owner),
        )?)?;
        let ids = |core: &Core, unit: &str| -> Result<Vec<(String, String)>, SystemChecksError> {
            let checks = system_checks("p", unit, core.events_after(0))?;
            Ok(checks.into_iter().map(|check| (check.id, check.script)).collect())
        };
        let want = |names: &[&str]| -> Vec<(String, String)> {
            let pairs = names.iter().map(|id| (id.to_string(), format!("run {id}")));
            pairs.collect()
        };

        // Given out while the project has no system: nothing is recorded.
        assert_eq!(given_out_event("p", "U-0", core.events_after(0)), None);
        assert_eq!(ids(&core, "U-0")?, want(&[]));

        switch_project_system(&mut core, "p", who(Role::Owner), "web")?;
        let record = given_out_event("p", "U-1", core.events_after(0)).ok_or("no record")?;
        core.record(record.clone())?;
        assert_eq!(ids(&core, "U-1")?, want(&["tests", "lint"]));

        switch_project_system(&mut core, "p", who(Role::Owner), "docs")?;
        let next = given_out_event("p", "U-2", core.events_after(0)).ok_or("no record")?;
        core.record(next)?;
        assert_eq!(ids(&core, "U-1")?, want(&["tests", "lint"]));
        assert_eq!(ids(&core, "U-2")?, want(&["docs"]));

        core.record(kapel_journal::Event {
            data: Some(json!({"system": "ghost"})),
            ..record
        })?;
        let got = ids(&core, "U-1");
        assert!(
            matches!(&got, Err(SystemChecksError::Unknown(name)) if name == "ghost"),
            "{got:?}"
        );
        Ok(())
    }
}
