//! Disconnect of an environment with its holders read from the journal (R-138, R-134, R-130, R-099).

use crate::envlife::{self, EnvLifeError};
use crate::envsessions::{harness_of, open_sessions};
use kapel_core::core::Core;
use kapel_journal::Recorded;
use kapel_project::archive::archived;
use kapel_project::connections::project_connections;
use kapel_project::registry::registry;
use kapel_system::connection::Connections;
use kapel_system::envuse::RoleUse;

/// The roles of every registered project, in registry order, with the environments each uses.
/// There is no per-role environment setting: every role uses each distinct harness of the
/// project's connections, in listed order, and Claude Code when the project lists none (R-140).
pub fn role_uses(events: &[Recorded]) -> Vec<RoleUse> {
    let connections = Connections::from_events(events);
    let mut uses = Vec::new();
    for project in registry(events).into_iter().map(|reg| reg.card.name) {
        let project_archived = archived(&project, events);
        let listed = project_connections(&project, events).map(|set| set.connections);
        let mut harnesses = Vec::new();
        for name in listed.iter().flatten() {
            let harness = harness_of(&connections, Some(name));
            if !harnesses.contains(&harness) {
                harnesses.push(harness);
            }
        }
        if harnesses.is_empty() {
            harnesses.push(harness_of(&connections, None));
        }
        for role in ["center", "executor", "reviewer"] {
            uses.extend(harnesses.iter().map(|environment| RoleUse {
                project: project.clone(),
                role: role.into(),
                environment: environment.clone(),
                project_archived,
            }));
        }
    }
    uses
}

/// Disconnects the environment unless an open session or a project role of the journal holds it.
pub fn disconnect_from_journal(core: &mut Core, name: &str) -> Result<(), EnvLifeError> {
    let events = core.events_after(0);
    let (open, uses) = (open_sessions(events), role_uses(events));
    envlife::disconnect_environment(core, name, &open, &uses)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testdir::TestDir;
    use kapel_env::class::{Class, Element, ElementKind, Topic};
    use kapel_env::package::{Package, Version};
    use kapel_journal::Who;
    use kapel_model::Role;
    use kapel_project::archive::archive_project;
    use kapel_project::card::ProjectKind;
    use kapel_project::connections::set_connections;
    use kapel_project::registry::{register_next, registration_event};
    use kapel_system::connection::{Connection, added_event};
    use kapel_system::envlink::Environments;

    /// Registers the project "p" with an empty history; returns the owner who did.
    fn registered(core: &mut Core) -> Result<Who, Box<dyn std::error::Error>> {
        let default = Package {
            version: Version(1),
            elements: vec![Element {
                id: "a".into(),
                kind: ElementKind::Guard,
                class: Class::Quality,
                topic: Topic::Other,
                enabled: true,
                text: "x".into(),
            }],
            docs: vec![],
        };
        let reg = register_next(&[], "p", ProjectKind::New, &default).map_err(|e| format!("{e:?}"))?;
        let owner = Who {
            role: Role::Owner,
            session: None,
            env: None,
            model: None,
        };
        core.record(registration_event(&reg, owner.clone())?)?;
        Ok(owner)
    }

    fn seen(events: &[Recorded]) -> Vec<(String, String, String, bool)> {
        let uses = role_uses(events).into_iter();
        uses.map(|u| (u.project, u.role, u.environment, u.project_archived))
            .collect()
    }

    #[test]
    fn a_registered_project_holds_the_environment_until_archived() -> Result<(), Box<dyn std::error::Error>> {
        let dir = TestDir::new("envjournal", "holds")?;
        let mut core = Core::open(&dir.join("j.jsonl"))?;
        envlife::record_first_connections(&mut core)?;
        let owner = registered(&mut core)?;
        let expected = |gone: bool| {
            ["center", "executor", "reviewer"].map(|role| ("p".into(), role.into(), "claude_code".into(), gone))
        };
        assert_eq!(seen(core.events_after(0)), expected(false));
        let before = core.events_after(0).len();
        let refused = disconnect_from_journal(&mut core, "claude_code");
        let text = refused.err().map(|e| e.to_string()).unwrap_or_default();
        assert!(text.contains("role executor of project p"), "{text}");
        assert_eq!(core.events_after(0).len(), before);
        let archive = archive_project("p", core.events_after(0), owner).map_err(|e| format!("{e:?}"))?;
        core.record(archive)?;
        assert_eq!(seen(core.events_after(0)), expected(true));
        disconnect_from_journal(&mut core, "claude_code")?;
        assert!(!Environments::from_events(core.events_after(0)).is_connected("claude_code"));
        Ok(())
    }

    #[test]
    fn each_role_holds_every_distinct_harness_of_the_project_connections() -> Result<(), Box<dyn std::error::Error>> {
        let dir = TestDir::new("envjournal", "harnesses")?;
        let mut core = Core::open(&dir.join("j.jsonl"))?;
        let owner = registered(&mut core)?;
        let added = [("a", "other"), ("b", "claude_code"), ("c", "other")];
        for (name, harness) in added {
            core.record(added_event(&Connection {
                name: name.into(),
                harness: harness.into(),
                login: name.into(),
                device: "dev-a".into(),
            }))?;
        }
        let names = added.map(|(name, _)| name.to_string());
        let set = set_connections("p", core.events_after(0), owner, &names, "b")?;
        core.record(set)?;
        let expected: Vec<(String, String, String, bool)> = ["center", "executor", "reviewer"]
            .into_iter()
            .flat_map(|role| ["other", "claude_code"].map(|harness| ("p".into(), role.into(), harness.into(), false)))
            .collect();
        assert_eq!(seen(core.events_after(0)), expected);
        Ok(())
    }
}
