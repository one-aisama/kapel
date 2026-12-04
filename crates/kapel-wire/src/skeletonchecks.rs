//! The checks of the skeleton step of a project's current system (R-145, R-110).

use crate::systemchecks::SystemCheck;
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
}

/// The enabled checks of the skeleton step, in package order, of the current content of the system
/// the owner chose for the project. Empty when the project has no system.
pub fn skeleton_checks(project: &str, events: &[Recorded]) -> Result<Vec<SystemCheck>, SkeletonChecksError> {
    let Some(name) = current_system(project, events) else {
        return Ok(Vec::new());
    };
    let store = systems_from_journal(events).map_err(SkeletonChecksError::History)?;
    let Some(entry) = store.get(&name) else {
        return Err(SkeletonChecksError::Unknown(name));
    };
    let mut checks = Vec::new();
    for element in &entry.system().package.elements {
        if element.kind != ElementKind::Check || !element.enabled {
            continue;
        }
        let scope = read_scope(&element.text).map_err(|error| SkeletonChecksError::Scope {
            check: element.id.clone(),
            error,
        })?;
        if scope.step == Step::Skeleton {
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
    use crate::systemword::{Asked, create_system};
    use crate::testdir::TestDir;
    use kapel_core::core::Core;
    use kapel_env::change::Actor;
    use kapel_env::class::{Class, Element, Topic};
    use kapel_env::package::{Package, Version};
    use kapel_journal::Who;
    use kapel_model::Role;
    use kapel_project::card::{ProjectKind, register};
    use kapel_project::registry::registration_event;
    use kapel_system::record::Author;
    use kapel_system::system::System;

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
}
