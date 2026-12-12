//! The checks of the system a unit works under, for the gate to run (R-135, R-084, R-053).

use crate::declaredfacts::project_facts;
use crate::declaredlog::replay_overrides;
use crate::declaredvalue::DeclaredValueError;
use crate::projectflag::project_flag;
use crate::settingenv::{export_block, with_exports};
use crate::systemword::{JournalSystemsError, systems_from_journal};
use kapel_env::checkscope::{ScopeError, Step, read_scope};
use kapel_env::class::{Element, ElementKind};
use kapel_env::declared::{Value, parse_declaration};
use kapel_journal::Recorded;
use kapel_project::systemuse::system_of_unit;
use std::path::Path;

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
    #[error("the settings that switch the checks cannot be told: {0}")]
    Settings(#[from] DeclaredValueError),
}

/// The effective value of each setting declared among a system's enabled elements, as text: the override when it
/// fits the declaration, else the default; a number as its plain decimal text, words joined by a comma.
pub(crate) fn effective_values(
    elements: &[Element],
    project: &str,
    events: &[Recorded],
) -> Result<Vec<(String, String)>, DeclaredValueError> {
    let overrides = replay_overrides(events, project)?;
    let facts = project_facts(events, project);
    let mut values = Vec::new();
    for element in elements.iter().filter(|e| e.kind == ElementKind::Setting && e.enabled) {
        let declaration = parse_declaration(&element.text).map_err(|error| DeclaredValueError::Declaration {
            id: element.id.clone(),
            error,
        })?;
        let own = overrides.values.get(&declaration.name);
        let own = own.filter(|value| declaration.domain.fits(value));
        let text = match own.unwrap_or(declaration.default_for(&facts).0) {
            Value::Text(text) => text.clone(),
            Value::Number(number) => number.to_string(),
            Value::Words(words) => words.join(","),
        };
        values.push((declaration.name.clone(), text));
    }
    Ok(values)
}

/// The names of the settings declared among a system's enabled elements whose effective value for the
/// project is off or none.
pub(crate) fn switched_off(
    elements: &[Element],
    project: &str,
    events: &[Recorded],
) -> Result<Vec<String>, DeclaredValueError> {
    let values = effective_values(elements, project, events)?;
    Ok(values
        .into_iter()
        .filter(|(_, value)| value == "off" || value == "none")
        .map(|(name, _)| name)
        .collect())
}

/// As `system_checks_when`, with the keys read from the project file at `base`.
pub fn system_checks_at(
    project: &str,
    unit: &str,
    events: &[Recorded],
    repo: &Path,
    base: &str,
) -> Result<Vec<SystemCheck>, SystemChecksError> {
    system_checks_when(project, unit, events, &|key| project_flag(repo, base, key))
}

/// The enabled checks of the gate step that no setting switches off, in package order, of the current content of the system the
/// unit was given out under; guards and rules are not gate steps. Empty when no give-out under a
/// system was recorded.
/// A check that says `when: <key>` stays only when `flag` tells that the project key is true.
pub fn system_checks_when(
    project: &str,
    unit: &str,
    events: &[Recorded],
    flag: &dyn Fn(&str) -> bool,
) -> Result<Vec<SystemCheck>, SystemChecksError> {
    let Some(name) = system_of_unit(project, unit, events) else {
        return Ok(Vec::new());
    };
    let store = systems_from_journal(events).map_err(SystemChecksError::History)?;
    let Some(entry) = store.get(&name) else {
        return Err(SystemChecksError::Unknown(name));
    };
    let elements = &entry.system().package.elements;
    let values = effective_values(elements, project, events)?;
    let mut block = export_block(&values);
    block.push_str(&crate::depaccept::export(events, project));
    let mut checks = Vec::new();
    for element in elements {
        if element.kind != ElementKind::Check || !element.enabled {
            continue;
        }
        let scope = read_scope(&element.text).map_err(|error| SystemChecksError::Scope {
            check: element.id.clone(),
            error,
        })?;
        let value_of = |name: &String| values.iter().find(|(n, _)| n == name).map(|(_, v)| v.as_str());
        let runs = match (&scope.setting, &scope.setting_value) {
            (Some(name), Some(wanted)) => value_of(name) == Some(wanted.as_str()),
            (Some(name), None) => !matches!(value_of(name), Some("off" | "none")),
            _ => true,
        };
        let wanted = scope.when_key.as_deref().is_none_or(flag);
        if scope.step == Step::Gate && runs && wanted {
            checks.push(SystemCheck {
                id: element.id.clone(),
                script: with_exports(&element.text, &block),
            });
        }
    }
    Ok(checks)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::declaredlog::override_setting;
    use crate::declaredvalue::effective_settings;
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

        let got = system_checks_when("p", "U-1", core.events_after(0), &|_| false)?;
        let ids: Vec<&str> = got.iter().map(|check| check.id.as_str()).collect();
        assert_eq!(ids, ["named", "plain"]);

        let error = system_checks_when("p", "U-2", core.events_after(0), &|_| false).map_err(|error| error.to_string());
        assert_eq!(
            error,
            Err("the scope of the check bad cannot be read: line 2: unknown step".to_string())
        );
        Ok(())
    }

    #[test]
    fn a_when_check_stays_only_for_a_project_with_the_key_true() -> Result<(), Box<dyn std::error::Error>> {
        let dir = TestDir::new("systemchecks", "when")?;
        let mut core = Core::open(&dir.join("j.jsonl"))?;
        let who = |role| Who {
            role,
            session: Some("s7".into()),
            env: None,
            model: None,
        };
        let author = Author::new(who(Role::Center)).map_err(|e| format!("{e:?}"))?;
        let asked = Asked {
            project: "p",
            actor: &Actor::Center,
            author: &author,
        };
        let check = |id, text| scoped(id, ElementKind::Check, text);
        let elements = vec![check("ui", "#kapel when: user_interface\ntrue"), check("plain", "true")];
        create_system(&mut core, asked, system("web", elements)).map_err(|e| format!("{e:?}"))?;
        let guard = element("guard", ElementKind::Guard);
        let reg = register(1, "p", ProjectKind::New, &system("x", vec![guard]).package);
        core.record(registration_event(
            &reg.map_err(|e| format!("{e:?}"))?,
            who(Role::Owner),
        )?)?;
        switch_project_system(&mut core, "p", who(Role::Owner), "web")?;
        let record = given_out_event("p", "U-1", core.events_after(0)).ok_or("no record")?;
        core.record(record)?;
        for (has, want) in [(false, vec!["plain"]), (true, vec!["ui", "plain"])] {
            let got = system_checks_when("p", "U-1", core.events_after(0), &|key| has && key == "user_interface")?;
            assert_eq!(got.iter().map(|check| check.id.as_str()).collect::<Vec<_>>(), want);
        }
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
            let checks = system_checks_when("p", unit, core.events_after(0), &|_| false)?;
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

    #[test]
    fn a_disabled_setting_switches_nothing_and_an_unreadable_enabled_one_is_an_error()
    -> Result<(), Box<dyn std::error::Error>> {
        let text = "name = 'tls'\ngroup = 'g'\ndomain = { values = ['off', 'on'] }\ndefault = 'off'\nreason = 'r'";
        let tls = scoped("tls", ElementKind::Setting, text);
        let bad = scoped("bad", ElementKind::Setting, "name =");
        let disabled = |element: &Element| Element {
            enabled: false,
            ..element.clone()
        };
        assert!(switched_off(&[disabled(&tls), disabled(&bad)], "p", &[])?.is_empty());
        assert_eq!(switched_off(std::slice::from_ref(&tls), "p", &[])?, ["tls"]);
        let got = switched_off(&[tls, bad], "p", &[]);
        assert!(
            matches!(&got, Err(DeclaredValueError::Declaration { id, .. }) if id == "bad"),
            "{got:?}"
        );
        Ok(())
    }

    #[test]
    fn a_setting_that_is_off_or_none_leaves_its_check_out_of_the_gate() -> Result<(), Box<dyn std::error::Error>> {
        let dir = TestDir::new("systemchecks", "settings")?;
        let mut core = Core::open(&dir.join("j.jsonl"))?;
        let who = |role| Who {
            role,
            session: Some("s7".into()),
            env: None,
            model: None,
        };
        let author = Author::new(who(Role::Center)).map_err(|e| format!("{e:?}"))?;
        let asked = Asked {
            project: "p",
            actor: &Actor::Center,
            author: &author,
        };
        let mut elements = Vec::new();
        for (name, default) in [("tls", "off"), ("log", "none"), ("fmt", "on")] {
            let text = format!(
                "name = '{name}'\ngroup = 'g'\ndomain = {{ values = ['off', 'none', 'on'] }}\n\
                 default = '{default}'\nreason = 'r'"
            );
            elements.push(scoped(name, ElementKind::Setting, &text));
        }
        let text = "name = 'ui'\ngroup = 'g'\ndomain = { values = ['off', 'text', 'check'] }\n\
                    default = 'check'\nreason = 'r'";
        elements.push(scoped("ui", ElementKind::Setting, text));
        elements.push(scoped("c-ui", ElementKind::Check, "#kapel setting: ui=check\ntrue"));
        for name in ["tls", "log", "fmt", "ghost"] {
            let text = format!("#kapel setting: {name}\ntrue");
            elements.push(scoped(&format!("c-{name}"), ElementKind::Check, &text));
        }
        for made in [system("web", elements), system("docs", vec![])] {
            create_system(&mut core, asked, made).map_err(|e| format!("{e:?}"))?;
        }
        let guard = element("guard", ElementKind::Guard);
        let reg = register(1, "p", ProjectKind::New, &system("x", vec![guard]).package);
        core.record(registration_event(
            &reg.map_err(|e| format!("{e:?}"))?,
            who(Role::Owner),
        )?)?;
        switch_project_system(&mut core, "p", who(Role::Owner), "web")?;
        let record = given_out_event("p", "U-1", core.events_after(0)).ok_or("no record")?;
        core.record(record)?;
        let ids = |core: &Core| -> Result<Vec<String>, SystemChecksError> {
            let checks = system_checks_when("p", "U-1", core.events_after(0), &|_| false)?;
            Ok(checks.into_iter().map(|check| check.id).collect())
        };
        assert_eq!(ids(&core)?, ["c-ui", "c-fmt", "c-ghost"]);

        for (name, value) in [("tls", "on"), ("fmt", "off"), ("ui", "text")] {
            let all = effective_settings(core.events_after(0), "p")?;
            let settings: Vec<_> = all.into_iter().map(|e| e.setting).collect();
            let value = Value::Text(value.into());
            override_setting(&mut core, "p", &settings, name, value, &Actor::Center, "why")?;
        }
        assert_eq!(ids(&core)?, ["c-tls", "c-ghost"]);
        let all = effective_settings(core.events_after(0), "p")?;
        let settings: Vec<_> = all.into_iter().map(|e| e.setting).collect();
        override_setting(
            &mut core,
            "p",
            &settings,
            "ui",
            Value::Text("off".into()),
            &Actor::Center,
            "why",
        )?;
        assert_eq!(ids(&core)?, ["c-tls", "c-ghost"]);

        // The unit keeps the declarations of the system it was given out under.
        switch_project_system(&mut core, "p", who(Role::Owner), "docs")?;
        assert_eq!(ids(&core)?, ["c-tls", "c-ghost"]);
        Ok(())
    }

    #[test]
    fn a_gate_script_holds_the_values_of_the_settings_and_an_override_changes_them()
    -> Result<(), Box<dyn std::error::Error>> {
        let dir = TestDir::new("systemchecks", "exports")?;
        let mut core = Core::open(&dir.join("j.jsonl"))?;
        let who = |role| Who {
            role,
            session: Some("s7".into()),
            env: None,
            model: None,
        };
        let author = Author::new(who(Role::Center)).map_err(|e| format!("{e:?}"))?;
        let asked = Asked {
            project: "p",
            actor: &Actor::Center,
            author: &author,
        };
        let audit = "name = 'dependency_audit'\ngroup = 'g'\ndomain = { values = ['off', 'high', 'any'] }\n\
                     default = 'high'\nreason = 'r'";
        let limit = "name = 'limit'\ngroup = 'g'\ndomain = 'number'\ndefault = 3\nreason = 'r'";
        let check = scoped("c", ElementKind::Check, "#!/bin/sh\n#kapel step: gate\ntrue");
        let elements = vec![
            scoped("dependency_audit", ElementKind::Setting, audit),
            scoped("limit", ElementKind::Setting, limit),
            check,
        ];
        create_system(&mut core, asked, system("web", elements)).map_err(|e| format!("{e:?}"))?;
        let guard = element("guard", ElementKind::Guard);
        let reg = register(1, "p", ProjectKind::New, &system("x", vec![guard]).package);
        core.record(registration_event(
            &reg.map_err(|e| format!("{e:?}"))?,
            who(Role::Owner),
        )?)?;
        switch_project_system(&mut core, "p", who(Role::Owner), "web")?;
        let record = given_out_event("p", "U-1", core.events_after(0)).ok_or("no record")?;
        core.record(record)?;
        let script = |core: &Core| -> Result<String, SystemChecksError> {
            Ok(system_checks_when("p", "U-1", core.events_after(0), &|_| false)?
                .remove(0)
                .script)
        };
        let first = "#!/bin/sh\n#kapel step: gate\nexport KAPEL_SETTING_DEPENDENCY_AUDIT=high\n";
        assert_eq!(script(&core)?, format!("{first}export KAPEL_SETTING_LIMIT=3\ntrue"));

        let all = effective_settings(core.events_after(0), "p")?;
        let settings: Vec<_> = all.into_iter().map(|e| e.setting).collect();
        let any = Value::Text("any".into());
        override_setting(
            &mut core,
            "p",
            &settings,
            "dependency_audit",
            any,
            &Actor::Center,
            "why",
        )?;
        assert!(script(&core)?.contains("export KAPEL_SETTING_DEPENDENCY_AUDIT=any\n"));
        for (kind, data) in [
            ("inbox_item_added", json!({"id": "depage/p/1", "subject": "7 a@1.0"})),
            ("inbox_item_answered", json!({"item_id": "depage/p/1", "choice": 0})),
        ] {
            let who = json!({"role": "owner"});
            let event = json!({"seq": 0, "kind": kind, "project": "p", "who": who, "data": data});
            core.record(serde_json::from_value(event)?)?;
        }
        assert!(script(&core)?.contains("export KAPEL_ACCEPTED_DEPENDENCIES='a@1.0'\n"));
        Ok(())
    }
}
