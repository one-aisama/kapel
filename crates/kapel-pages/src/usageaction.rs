//! The owner's choice of what a system does at the usage threshold (R-039).

use kapel_core::core::Core;
use kapel_core::pages::Refusal;
use kapel_journal::Who;
use kapel_link::Done;
use kapel_model::Role;
use kapel_wire::usageaction::{AtThreshold, UsageActionError, set_usage_action};

/// Records the owner's choice; `action` is `stop` or `hand_over`.
pub fn set(core: &mut Core, system: &str, action: &str) -> Result<Done, Refusal> {
    let parsed = match action {
        "stop" => AtThreshold::Stop,
        "hand_over" => AtThreshold::HandOver,
        other => {
            return Err(Refusal::Refused(format!(
                "unknown action {other} at the usage threshold"
            )));
        }
    };
    let owner = Who {
        role: Role::Owner,
        session: None,
        env: None,
        model: None,
    };
    set_usage_action(core, system, parsed, owner).map_err(|error| match error {
        UsageActionError::Core(e) => Refusal::Unavailable(e.to_string()),
        other => Refusal::Refused(other.to_string()),
    })?;
    Ok(Done {
        seq: core.events_after(0).last().map(|r| r.event().seq),
    })
}

#[cfg(test)]
mod tests {
    use crate::backend::Backend;
    use crate::live::NoLive;
    use kapel_core::core::Core;
    use kapel_core::pages::{Pages, Refusal};
    use kapel_env::change::Actor;
    use kapel_env::class::{Class, Element, ElementKind, Topic};
    use kapel_env::package::{Package, Version};
    use kapel_journal::Who;
    use kapel_link::Action;
    use kapel_model::Role;
    use kapel_project::card::{ProjectKind, register};
    use kapel_project::registry::registration_event;
    use kapel_system::record::Author;
    use kapel_system::system::System;
    use kapel_wire::systemword::{Asked, create_system};
    use kapel_wire::usageaction::{AtThreshold, usage_action};

    #[test]
    fn the_action_set_through_act_is_read_back_and_a_refusal_records_nothing() -> Result<(), Box<dyn std::error::Error>>
    {
        let dir = std::env::temp_dir().join(format!("kapel-pages-usageact-{}", std::process::id()));
        std::fs::create_dir_all(&dir)?;
        let mut core = Core::open(&dir.join("j.jsonl"))?;
        let who = |role| Who {
            role,
            session: Some("s7".into()),
            env: None,
            model: None,
        };
        let element = Element {
            id: "a".into(),
            kind: ElementKind::Guard,
            class: Class::Quality,
            topic: Topic::Other,
            enabled: true,
            text: "x".into(),
        };
        let package = Package {
            version: Version(1),
            elements: vec![element],
            docs: vec![],
        };
        let system = System {
            name: "web".into(),
            logic: "build in steps".into(),
            steps: vec![],
            rules: vec![],
            utilities: vec![],
            hooks: vec![],
            watchers: vec![],
            counters: vec![],
            plan_template: "template".into(),
            package: package.clone(),
        };
        let author = Author::new(who(Role::Center)).map_err(|e| format!("{e:?}"))?;
        let asked = Asked {
            project: "kapel",
            actor: &Actor::Center,
            author: &author,
        };
        create_system(&mut core, asked, system).map_err(|e| format!("{e:?}"))?;
        let shop = register(1, "shop", ProjectKind::New, &package).map_err(|e| format!("{e:?}"))?;
        core.record(registration_event(&shop, who(Role::Owner))?)?;
        let mut backend = Backend::new(NoLive);
        let switch = Action::SwitchSystem {
            project: "shop".into(),
            system: "web".into(),
        };
        backend.act(&mut core, &switch).map_err(|e| format!("{e:?}"))?;
        let set = |system: &str, action: &str| Action::SetUsageAction {
            system: system.into(),
            action: action.into(),
        };

        let done = backend.act(&mut core, &set("web", "hand_over"));
        let done = done.map_err(|e| format!("{e:?}"))?;
        assert_eq!(done.seq, core.events_after(0).last().map(|r| r.event().seq));
        assert_eq!(usage_action(core.events_after(0), "shop"), AtThreshold::HandOver);
        backend
            .act(&mut core, &set("web", "stop"))
            .map_err(|e| format!("{e:?}"))?;
        assert_eq!(usage_action(core.events_after(0), "shop"), AtThreshold::Stop);

        let before = core.events_after(0).len();
        for refused in [set("web", "pause"), set("none", "hand_over")] {
            let answer = backend.act(&mut core, &refused);
            assert!(matches!(answer, Err(Refusal::Refused(_))), "{answer:?}");
        }
        assert_eq!(core.events_after(0).len(), before);
        drop(std::fs::remove_dir_all(&dir));
        Ok(())
    }
}
