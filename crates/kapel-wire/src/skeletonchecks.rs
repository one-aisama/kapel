//! The checks of the skeleton step of a project's current system (R-145, R-110).

use crate::declaredvalue::DeclaredValueError;
use crate::settingenv::{export_block, with_exports};
use crate::systemchecks::{SystemCheck, effective_values, switched_off};
use crate::systemword::{JournalSystemsError, systems_from_journal};
use kapel_env::checkscope::{ScopeError, Step, read_scope};
use kapel_env::class::ElementKind;
use kapel_journal::Recorded;
use kapel_project::projectsystem::current_system;

/// Why the skeleton checks of a project cannot be told.
#[derive(Debug, thiserror::Error)]
pub enum SkeletonChecksError {
    #[error("the systems in the journal cannot be trusted: {0:?}")]
    History(JournalSystemsError),
    #[error("the system of the project is not known: {0}")]
    Unknown(String),
    #[error("the scope of the check {check} cannot be read: {error}")]
    Scope { check: String, error: ScopeError },
    #[error("the settings that switch the checks cannot be told: {0}")]
    Settings(#[from] DeclaredValueError),
}

/// The enabled checks of the skeleton step that no setting switches off, in package order, of the current content of the system
/// the owner chose for the project. Empty when the project has no system.
pub fn skeleton_checks(project: &str, events: &[Recorded]) -> Result<Vec<SystemCheck>, SkeletonChecksError> {
    step_checks(project, events, Step::Skeleton)
}

/// [`skeleton_checks`] for the checks of any step.
pub fn step_checks(project: &str, events: &[Recorded], step: Step) -> Result<Vec<SystemCheck>, SkeletonChecksError> {
    let Some(name) = current_system(project, events) else {
        return Ok(Vec::new());
    };
    let store = systems_from_journal(events).map_err(SkeletonChecksError::History)?;
    let Some(entry) = store.get(&name) else {
        return Err(SkeletonChecksError::Unknown(name));
    };
    let elements = &entry.system().package.elements;
    let values = effective_values(elements, project, events)?;
    let mut block = export_block(&values);
    block.push_str(&crate::depaccept::export(events, project));
    let off = switched_off(elements, project, events)?;
    let mut checks = Vec::new();
    for element in elements {
        if element.kind != ElementKind::Check || !element.enabled {
            continue;
        }
        let scope = read_scope(&element.text).map_err(|error| SkeletonChecksError::Scope {
            check: element.id.clone(),
            error,
        })?;
        let chosen = match (&scope.setting, &scope.setting_value) {
            (Some(name), Some(wanted)) => values.iter().any(|(n, value)| n == name && value == wanted),
            (Some(name), None) => !off.contains(name),
            _ => true,
        };
        if scope.step == step && chosen {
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
    use crate::systemword::{Asked, create_system};
    use crate::testdir::TestDir;
    use kapel_core::core::Core;
    use kapel_env::change::Actor;
    use kapel_env::checkscope::ScopeProblem;
    use kapel_env::class::{Class, Element, Topic};
    use kapel_env::declared::Value;
    use kapel_env::package::{Package, Version};
    use kapel_journal::{Event, Who};
    use kapel_model::Role;
    use kapel_project::card::{ProjectKind, register};
    use kapel_project::projectsystem::SWITCHED;
    use kapel_project::registry::registration_event;
    use kapel_system::record::Author;
    use kapel_system::system::System;
    use serde_json::json;

    fn element(id: &str, kind: ElementKind, text: &str) -> Element {
        Element {
            id: id.into(),
            kind,
            class: Class::Quality,
            topic: Topic::Other,
            enabled: true,
            text: text.into(),
        }
    }

    fn package(elements: Vec<Element>) -> Package {
        Package {
            version: Version(1),
            elements,
            docs: vec![],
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
            package: package(elements),
        }
    }

    #[test]
    fn a_project_without_a_system_gives_no_skeleton_checks() {
        let got = skeleton_checks("p", &[]);
        assert!(matches!(&got, Ok(checks) if checks.is_empty()), "{got:?}");
    }

    #[test]
    fn the_current_system_gives_its_enabled_skeleton_checks_in_package_order() -> Result<(), Box<dyn std::error::Error>>
    {
        let dir = TestDir::new("skeletonchecks", "current")?;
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
        let skeleton = "#kapel step: skeleton\ntrue";
        let check = |id, text| element(id, ElementKind::Check, text);
        let off = Element {
            enabled: false,
            ..check("off", skeleton)
        };
        let web = vec![
            check("tests", skeleton),
            check("gate", "#kapel step: gate\ntrue"),
            check("release", "#kapel step: release\ntrue"),
            off,
            element("rule", ElementKind::Rule, skeleton),
            check("build", skeleton),
        ];
        for made in [system("web", web), system("docs", vec![check("links", skeleton)])] {
            create_system(&mut core, asked, made).map_err(|e| format!("{e:?}"))?;
        }
        let guard = element("guard", ElementKind::Guard, "x");
        let reg = register(1, "p", ProjectKind::New, &package(vec![guard])).map_err(|e| format!("{e:?}"))?;
        core.record(registration_event(&reg, who(Role::Owner))?)?;

        for (name, want) in [("web", vec!["tests", "build"]), ("docs", vec!["links"])] {
            switch_project_system(&mut core, "p", who(Role::Owner), name)?;
            let got = skeleton_checks("p", core.events_after(0))?;
            let want: Vec<SystemCheck> = want
                .into_iter()
                .map(|id| SystemCheck {
                    id: id.into(),
                    script: skeleton.into(),
                })
                .collect();
            assert_eq!(got, want);
        }
        Ok(())
    }

    #[test]
    fn an_unreadable_scope_an_unknown_system_and_a_refused_history_each_give_their_error()
    -> Result<(), Box<dyn std::error::Error>> {
        let dir = TestDir::new("skeletonchecks", "refusals")?;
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
        let bad = element("bad", ElementKind::Check, "#kapel step: nowhere\ntrue");
        create_system(&mut core, asked, system("web", vec![bad])).map_err(|e| format!("{e:?}"))?;
        let guard = element("guard", ElementKind::Guard, "x");
        let reg = register(1, "p", ProjectKind::New, &package(vec![guard])).map_err(|e| format!("{e:?}"))?;
        core.record(registration_event(&reg, who(Role::Owner))?)?;
        switch_project_system(&mut core, "p", who(Role::Owner), "web")?;

        let got = skeleton_checks("p", core.events_after(0));
        let unread = ScopeError {
            line: 1,
            problem: ScopeProblem::UnknownStep,
        };
        assert!(
            matches!(&got, Err(SkeletonChecksError::Scope { check, error }) if check == "bad" && *error == unread),
            "{got:?}"
        );

        // The live switch refuses an unknown system, so its event is written past that check.
        let find = |core: &Core, kind: &str| -> Option<Event> {
            let mut events = core.events_after(0).iter().map(Recorded::event);
            events.find(|event| event.kind == kind).cloned()
        };
        let mut switched = find(&core, SWITCHED).ok_or("no switch")?;
        switched.data = Some(json!({"system": "gone", "from": "web"}));
        core.record(switched)?;
        let got = skeleton_checks("p", core.events_after(0));
        assert!(
            matches!(&got, Err(SkeletonChecksError::Unknown(name)) if name == "gone"),
            "{got:?}"
        );

        // A system created twice is a history the replay refuses.
        let created = find(&core, "system_created").ok_or("no creation")?;
        core.record(created)?;
        let got = skeleton_checks("p", core.events_after(0));
        assert!(
            matches!(&got, Err(SkeletonChecksError::History(JournalSystemsError::Replay(_)))),
            "{got:?}"
        );
        Ok(())
    }

    #[test]
    fn a_setting_switched_off_leaves_its_check_out_of_the_skeleton() -> Result<(), Box<dyn std::error::Error>> {
        let dir = TestDir::new("skeletonchecks", "settings")?;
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
        let declared = "name = 'lint'\ngroup = 'g'\ndomain = { values = ['off', 'on'] }\ndefault = 'on'\nreason = 'r'";
        let check = |id: &str| {
            let text = format!("#kapel step: skeleton\n#kapel setting: {id}\ntrue");
            element(&format!("c-{id}"), ElementKind::Check, &text)
        };
        let setting = element("lint", ElementKind::Setting, declared);
        let web = system("web", vec![setting, check("lint"), check("ghost")]);
        create_system(&mut core, asked, web).map_err(|e| format!("{e:?}"))?;
        let guard = element("guard", ElementKind::Guard, "x");
        let reg = register(1, "p", ProjectKind::New, &package(vec![guard])).map_err(|e| format!("{e:?}"))?;
        core.record(registration_event(&reg, who(Role::Owner))?)?;
        switch_project_system(&mut core, "p", who(Role::Owner), "web")?;
        let ids = |core: &Core| -> Result<Vec<String>, SkeletonChecksError> {
            let checks = skeleton_checks("p", core.events_after(0))?;
            Ok(checks.into_iter().map(|check| check.id).collect())
        };
        assert_eq!(ids(&core)?, ["c-lint", "c-ghost"]);

        let all = effective_settings(core.events_after(0), "p")?;
        let settings: Vec<_> = all.into_iter().map(|e| e.setting).collect();
        let off = Value::Text("off".into());
        override_setting(&mut core, "p", &settings, "lint", off, &Actor::Center, "noisy")?;
        assert_eq!(ids(&core)?, ["c-ghost"]);
        Ok(())
    }

    #[test]
    fn a_check_of_one_setting_value_runs_in_the_skeleton_only_at_that_value() -> Result<(), Box<dyn std::error::Error>>
    {
        let dir = TestDir::new("skeletonchecks", "value")?;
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
        let declared = "name = 'ui'\ngroup = 'g'\ndomain = { values = ['off', 'text', 'check'] }\n\
                        default = 'check'\nreason = 'r'";
        let setting = element("ui", ElementKind::Setting, declared);
        let check = element(
            "c",
            ElementKind::Check,
            "#kapel setting: ui=check\n#kapel step: skeleton\ntrue",
        );
        create_system(&mut core, asked, system("web", vec![setting, check])).map_err(|e| format!("{e:?}"))?;
        let guard = element("guard", ElementKind::Guard, "x");
        let reg = register(1, "p", ProjectKind::New, &package(vec![guard])).map_err(|e| format!("{e:?}"))?;
        core.record(registration_event(&reg, who(Role::Owner))?)?;
        switch_project_system(&mut core, "p", who(Role::Owner), "web")?;
        assert_eq!(skeleton_checks("p", core.events_after(0))?.len(), 1);

        let all = effective_settings(core.events_after(0), "p")?;
        let settings: Vec<_> = all.into_iter().map(|e| e.setting).collect();
        let text = Value::Text("text".into());
        override_setting(&mut core, "p", &settings, "ui", text, &Actor::Center, "why")?;
        assert_eq!(skeleton_checks("p", core.events_after(0))?, []);
        Ok(())
    }
}
