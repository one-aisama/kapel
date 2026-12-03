//! What the project's system gives a session at start: the rules of its role variant (R-005, R-011).

use kapel_journal::Recorded;
use kapel_model::Role;
use kapel_sessions::SessionGift;
use kapel_system::replay::replay;
use kapel_system::system::System;

/// The gift of the named system for a session of this role, rebuilt from the journal events.
/// An unknown name gives an empty gift; a broken system event is an error.
pub fn system_gift(events: &[Recorded], system: &str, role: Role) -> Result<SessionGift, String> {
    let store =
        replay(events.iter().map(Recorded::event)).map_err(|e| format!("the systems cannot be replayed: {e:?}"))?;
    let Some(entry) = store.get(system) else {
        return Ok(SessionGift::default());
    };
    Ok(SessionGift {
        prompt: prompt(&entry.system().for_role(role)),
        ..SessionGift::default()
    })
}

fn prompt(system: &System) -> String {
    let mut blocks = vec![format!("## Rules of the system {}", system.name), system.logic.clone()];
    let rules = system.rules.iter();
    blocks.extend(rules.map(|p| format!("### {}: {}\n{}", p.id, p.description, p.body)));
    let elements = system.package.elements.iter().filter(|e| e.enabled);
    let texts: Vec<&str> = elements.map(|e| e.text.as_str()).collect();
    if !texts.is_empty() {
        blocks.push("## Guards and checks of the system".into());
        blocks.extend(texts.into_iter().map(String::from));
    }
    blocks.retain(|block| !block.trim().is_empty());
    blocks.join("\n\n")
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testdir::TestDir;
    use kapel_core::core::Core;
    use kapel_env::class::{Class, Element, ElementKind, Topic};
    use kapel_env::package::{Package, Version};
    use kapel_journal::Who;
    use kapel_system::content::Part;
    use kapel_system::record::Author;
    use kapel_system::store::SystemStore;

    fn part(id: &str, body: &str) -> Part {
        Part {
            id: id.into(),
            description: format!("about {id}"),
            location: "rules".into(),
            body: body.into(),
            roles: Vec::new(),
        }
    }

    fn element(id: &str, enabled: bool) -> Element {
        Element {
            id: id.into(),
            kind: ElementKind::Guard,
            class: Class::Quality,
            topic: Topic::Other,
            enabled,
            text: format!("text of {id}"),
        }
    }

    fn system() -> System {
        let mut center_only = part("cut", "cut units");
        center_only.roles = vec![Role::Center];
        System {
            name: "web".into(),
            logic: "build in steps".into(),
            steps: vec![],
            rules: vec![part("english", "write English"), center_only],
            utilities: vec![],
            hooks: vec![],
            watchers: vec![],
            counters: vec![],
            plan_template: "template".into(),
            package: Package {
                version: Version(1),
                elements: vec![element("on", true), element("gone", false)],
                docs: vec![],
            },
        }
    }

    fn journal(core: &mut Core) -> Result<(), Box<dyn std::error::Error>> {
        let who = Who {
            role: Role::Center,
            session: Some("s7".into()),
            env: None,
            model: None,
        };
        let author = Author::new(who).map_err(|e| format!("{e:?}"))?;
        let made = SystemStore::default().create(system(), &author);
        let event = made.map_err(|e| format!("{e:?}"))?;
        let seq = core.next_seq()?;
        core.append(event.into_event(seq, "kapel"))?;
        Ok(())
    }

    #[test]
    fn a_system_gives_the_rules_of_the_session_role() -> Result<(), Box<dyn std::error::Error>> {
        let dir = TestDir::new("systemgift", "gift")?;
        let mut core = Core::open(&dir.join("j.jsonl"))?;
        journal(&mut core)?;
        let gift = |role| system_gift(core.events_after(0), "web", role);

        let executor = gift(Role::Executor)?;
        assert_eq!(
            executor.prompt,
            "## Rules of the system web\n\nbuild in steps\n\n### english: about english\nwrite English\n\n\
             ## Guards and checks of the system\n\ntext of on"
        );
        assert!(executor.hooks.is_empty() && executor.agents.is_empty());

        let center = gift(Role::Center)?;
        assert!(center.prompt.contains("### cut: about cut\ncut units"));
        Ok(())
    }

    #[test]
    fn an_unknown_system_gives_nothing_and_a_broken_event_is_an_error() -> Result<(), Box<dyn std::error::Error>> {
        let dir = TestDir::new("systemgift", "faults")?;
        let mut core = Core::open(&dir.join("j.jsonl"))?;
        journal(&mut core)?;
        let unknown = system_gift(core.events_after(0), "docs", Role::Executor);
        assert_eq!(unknown, Ok(SessionGift::default()));
        // The same creation once more is a duplicate the replay refuses.
        journal(&mut core)?;
        assert!(system_gift(core.events_after(0), "web", Role::Executor).is_err());
        Ok(())
    }
}
