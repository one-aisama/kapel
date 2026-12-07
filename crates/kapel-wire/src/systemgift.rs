//! What the project's system gives a session at start: rules, hooks and subagent roles (R-005, R-006, R-011).

use std::collections::BTreeMap;

use crate::declaredvalue::effective_settings;
use crate::rulegate::applies;

use kapel_env::class::{Element, ElementKind};
use kapel_env::declared::Value;
use kapel_journal::Recorded;
use kapel_model::Role;
use kapel_sessions::{SessionGift, SessionHook, SubRole};
use kapel_system::content::{ActionKind, Hook, Moment};
use kapel_system::replay::replay;
use kapel_system::store::SystemStore;
use kapel_system::system::System;

/// Utilities stored under this prefix are subagent roles.
const AGENTS: &str = "agents/";

/// The gift of the named system for a session of this role in `project`, rebuilt from the journal events;
/// the rules of an optional setting that is off in the project are left out of the prompt (R-158, R-160).
/// An unknown name gives an empty gift; a broken system or settings event or two roles of one name is an error.
pub fn system_gift(events: &[Recorded], project: &str, system: &str, role: Role) -> Result<SessionGift, String> {
    let store = stored(events)?;
    let Some(entry) = store.get(system) else {
        return Ok(SessionGift::default());
    };
    let settings = effective_settings(events, project).map_err(|e| e.to_string())?;
    let on = |name: &str| {
        let found = settings.iter().find(|s| s.setting.declaration.name == name);
        found.is_some_and(|s| s.setting.current == Value::Text("on".into()))
    };
    let mut variant = entry.system().for_role(role);
    variant.rules.retain(|part| applies(&part.id, on));
    variant.package.elements.retain(|element| applies(&element.id, on));
    let agents = if matches!(role, Role::Executor | Role::Center) {
        agents(&variant)?
    } else {
        Vec::new()
    };
    Ok(SessionGift {
        prompt: prompt(&variant),
        hooks: session_hooks(&variant),
        agents,
    })
}

/// The current package version of the stored system of this name; `None` for a name no stored system has.
pub fn started_version(events: &[Recorded], system: &str) -> Result<Option<String>, String> {
    let store = stored(events)?;
    Ok(store.get(system).map(|entry| entry.system().version().0.to_string()))
}

fn stored(events: &[Recorded]) -> Result<SystemStore, String> {
    replay(events.iter().map(Recorded::event)).map_err(|e| format!("the systems cannot be replayed: {e:?}"))
}

fn prompt(system: &System) -> String {
    let mut blocks = vec![format!("## Rules of the system {}", system.name), system.logic.clone()];
    let rules = system.rules.iter();
    blocks.extend(rules.map(|p| format!("### {}: {}\n{}", p.id, p.description, p.body)));
    let elements = system.package.elements.iter();
    let elements = elements.filter(|e| e.enabled && !e.kind.is_declaration());
    let (rules, others): (Vec<&Element>, Vec<&Element>) = elements.partition(|e| e.kind == ElementKind::Rule);
    blocks.extend(rules.iter().map(|e| format!("### {}\n{}", e.id, e.text)));
    if !others.is_empty() {
        blocks.push("## Guards and checks of the system".into());
        blocks.extend(others.iter().map(|e| e.text.clone()));
    }
    blocks.retain(|block| !block.trim().is_empty());
    blocks.join("\n\n")
}

/// The enabled hooks that have something to run.
fn session_hooks(system: &System) -> Vec<SessionHook> {
    let hooks = system.hooks.iter();
    let hooks = hooks.filter(|hook| hook.enabled && !hook.part.body.trim().is_empty());
    hooks.map(session_hook).collect()
}

fn session_hook(hook: &Hook) -> SessionHook {
    let tools = match hook.action {
        ActionKind::Any => "*",
        ActionKind::RunCommand => "Bash",
        ActionKind::ChangeFile => "Write|Edit|MultiEdit|NotebookEdit",
    };
    // A session start and a turn end concern no tool.
    let (event, matcher) = match hook.moment {
        Moment::SessionStart => ("SessionStart", ""),
        Moment::BeforeAction => ("PreToolUse", tools),
        Moment::AfterAction => ("PostToolUse", tools),
        Moment::TurnEnd => ("Stop", ""),
    };
    SessionHook {
        event: event.into(),
        matcher: matcher.into(),
        command: hook.part.body.clone(),
    }
}

/// The role of a utility under `AGENTS` is named by the last segment of its location.
/// The location `AGENTS` itself gives no role; any other one ending in a slash is an error.
fn agents(system: &System) -> Result<Vec<SubRole>, String> {
    let mut names = BTreeMap::new();
    let mut roles = Vec::new();
    for utility in &system.utilities {
        let Some(path) = utility.location.strip_prefix(AGENTS) else {
            continue;
        };
        if path.is_empty() {
            continue;
        }
        let name = path.rsplit_once('/').map_or(path, |(_, last)| last);
        if name.is_empty() {
            let location = &utility.location;
            return Err(format!("the subagent role location {location:?} ends in a slash"));
        }
        if let Some(first) = names.insert(name, &utility.location) {
            let second = &utility.location;
            return Err(format!(
                "two subagent roles are named {name:?}: {first:?} and {second:?}"
            ));
        }
        roles.push(SubRole {
            name: name.into(),
            description: utility.description.clone(),
            prompt: utility.body.clone(),
        });
    }
    Ok(roles)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::base::draft_in;
    use crate::declaredlog::override_setting;
    use crate::projectlife::switch_project_system;
    use crate::testdir::TestDir;
    use kapel_core::core::Core;
    use kapel_env::change::Actor;
    use kapel_env::class::{Class, Topic};
    use kapel_env::package::{Package, Version};
    use kapel_journal::Who;
    use kapel_project::card::{ProjectKind, register};
    use kapel_project::registry::registration_event;
    use kapel_system::content::Part;
    use kapel_system::record::Author;
    use serde_json::json;

    fn part(id: &str, location: &str, body: &str) -> Part {
        Part {
            id: id.into(),
            description: format!("about {id}"),
            location: location.into(),
            body: body.into(),
            roles: Vec::new(),
        }
    }

    fn hook(id: &str, moment: Moment, action: ActionKind, enabled: bool) -> Hook {
        Hook {
            part: part(id, "hooks", id),
            moment,
            action,
            enabled,
            class: Class::Quality,
            topic: Topic::Other,
        }
    }

    fn element(id: &str, kind: ElementKind, enabled: bool) -> Element {
        Element {
            id: id.into(),
            kind,
            class: Class::Quality,
            topic: Topic::Other,
            enabled,
            text: format!("text of {id}"),
        }
    }

    fn system() -> System {
        let mut center_only = part("cut", "rules", "cut units");
        center_only.roles = vec![Role::Center];
        System {
            name: "web".into(),
            logic: "build in steps".into(),
            steps: vec![],
            rules: vec![part("english", "rules", "write English"), center_only],
            utilities: vec![part("scout", "agents/scout", "read"), part("fmt", "bin/fmt", "format")],
            hooks: vec![
                hook("start", Moment::SessionStart, ActionKind::Any, true),
                hook("before", Moment::BeforeAction, ActionKind::RunCommand, true),
                hook("after", Moment::AfterAction, ActionKind::ChangeFile, true),
                hook("every", Moment::BeforeAction, ActionKind::Any, true),
                hook("end", Moment::TurnEnd, ActionKind::RunCommand, true),
                hook("off", Moment::TurnEnd, ActionKind::Any, false),
            ],
            watchers: vec![],
            counters: vec![],
            plan_template: "template".into(),
            package: Package {
                version: Version(1),
                elements: vec![
                    element("on", ElementKind::Guard, true),
                    element("tone", ElementKind::Rule, true),
                    element("lint", ElementKind::Check, true),
                    element("gone", ElementKind::Rule, false),
                    Element {
                        text: "name = 'tls'\ngroup = 'net'\ndomain = 'number'\ndefault = 1\nreason = 'safe'".into(),
                        ..element("tls", ElementKind::Setting, true)
                    },
                    element("signs", ElementKind::Signs, true),
                    Element {
                        text: "name = 'n'\nversion = '1'".into(),
                        ..element("asvs", ElementKind::Norm, true)
                    },
                ],
                docs: vec![],
            },
        }
    }

    fn journal(core: &mut Core) -> Result<(), Box<dyn std::error::Error>> {
        journal_of(core, system())
    }

    fn journal_of(core: &mut Core, system: System) -> Result<(), Box<dyn std::error::Error>> {
        let who = Who {
            role: Role::Center,
            session: Some("s7".into()),
            env: None,
            model: None,
        };
        let author = Author::new(who).map_err(|e| format!("{e:?}"))?;
        let made = SystemStore::default().create(system, &author);
        let event = made.map_err(|e| format!("{e:?}"))?;
        let seq = core.next_seq()?;
        core.append(event.into_event(seq, "kapel"))?;
        Ok(())
    }

    #[test]
    fn a_system_gives_rules_hooks_and_roles_by_session_role() -> Result<(), Box<dyn std::error::Error>> {
        let dir = TestDir::new("systemgift", "gift")?;
        let mut core = Core::open(&dir.join("j.jsonl"))?;
        journal(&mut core)?;
        let gift = |role| system_gift(core.events_after(0), "p", "web", role);

        let executor = gift(Role::Executor)?;
        assert_eq!(
            executor.prompt,
            "## Rules of the system web\n\nbuild in steps\n\n### english: about english\nwrite English\n\n\
             ### tone\ntext of tone\n\n## Guards and checks of the system\n\ntext of on\n\ntext of lint"
        );
        let hooks = executor.hooks.iter();
        let hooks: Vec<_> = hooks.map(|h| (&*h.event, &*h.matcher, &*h.command)).collect();
        let expected = [
            ("SessionStart", "", "start"),
            ("PreToolUse", "Bash", "before"),
            ("PostToolUse", "Write|Edit|MultiEdit|NotebookEdit", "after"),
            ("PreToolUse", "*", "every"),
            ("Stop", "", "end"),
        ];
        assert_eq!(hooks, expected);
        let scout = SubRole {
            name: "scout".into(),
            description: "about scout".into(),
            prompt: "read".into(),
        };
        assert_eq!(executor.agents, [scout]);

        let center = gift(Role::Center)?;
        assert!(center.prompt.contains("### cut: about cut\ncut units"));
        assert_eq!(center.agents, executor.agents);
        let reviewer = gift(Role::Reviewer)?;
        assert_eq!((reviewer.prompt, reviewer.hooks), (executor.prompt, executor.hooks));
        assert!(reviewer.agents.is_empty());
        Ok(())
    }

    #[test]
    fn rules_of_a_setting_that_is_off_are_left_out_of_the_prompt() -> Result<(), Box<dyn std::error::Error>> {
        let dir = TestDir::new("systemgift", "optional")?;
        let mut core = Core::open(&dir.join("j.jsonl"))?;
        let mut web = system();
        web.rules.push(part("telemetry-traces", "rules", "write traces"));
        web.package
            .elements
            .push(element("llm-output", ElementKind::Rule, true));
        let declaration = "name = 'llm_app'\ngroup = 'net'\ndomain = { values = ['off', 'on'] }\n\
                           default = 'off'\nreason = 'none'";
        web.package.elements.push(Element {
            text: declaration.into(),
            ..element("llm_app", ElementKind::Setting, true)
        });
        journal_of(&mut core, web.clone())?;
        let owner = Who {
            role: Role::Owner,
            session: Some("s1".into()),
            env: None,
            model: None,
        };
        let card = register(1, "p", ProjectKind::New, &web.package).map_err(|e| format!("{e:?}"))?;
        core.record(registration_event(&card, owner.clone())?)?;
        switch_project_system(&mut core, "p", owner, "web")?;
        let prompt = |core: &Core| system_gift(core.events_after(0), "p", "web", Role::Executor).map(|g| g.prompt);
        let off = prompt(&core)?;
        assert!(
            !off.contains("llm-output") && !off.contains("telemetry-traces"),
            "{off}"
        );

        let all = effective_settings(core.events_after(0), "p")?;
        let settings: Vec<_> = all.into_iter().map(|e| e.setting).collect();
        let on = Value::Text("on".into());
        override_setting(
            &mut core,
            "p",
            &settings,
            "llm_app",
            on,
            &Actor::Center,
            "calls a model",
        )?;
        let with = prompt(&core)?;
        assert!(
            with.contains("text of llm-output") && !with.contains("telemetry-traces"),
            "{with}"
        );

        let broken = json!({"level": "project", "name": "llm_app", "was": "off", "became": "on",
            "who": "center", "why": "again"});
        core.record(draft_in("p", "declared_setting_changed", Role::Center, None, broken))?;
        assert!(prompt(&core).is_err());
        Ok(())
    }

    #[test]
    fn an_unknown_system_gives_nothing_and_a_broken_event_is_an_error() -> Result<(), Box<dyn std::error::Error>> {
        let dir = TestDir::new("systemgift", "faults")?;
        let mut core = Core::open(&dir.join("j.jsonl"))?;
        journal(&mut core)?;
        let unknown = system_gift(core.events_after(0), "p", "docs", Role::Executor);
        assert_eq!(unknown, Ok(SessionGift::default()));
        // The same creation once more is a duplicate the replay refuses.
        journal(&mut core)?;
        assert!(system_gift(core.events_after(0), "p", "web", Role::Executor).is_err());
        Ok(())
    }

    #[test]
    fn a_role_name_is_the_last_segment_and_the_bare_prefix_gives_no_role() -> Result<(), String> {
        let mut system = system();
        system.utilities = vec![
            part("bare", "agents/", "none"),
            part("deep", "agents/team/lead/scout", "read"),
            part("fmt", "bin/fmt", "format"),
        ];
        let roles = agents(&system)?;
        let names: Vec<_> = roles.iter().map(|r| (&*r.name, &*r.prompt)).collect();
        assert_eq!(names, [("scout", "read")]);
        Ok(())
    }

    #[test]
    fn a_role_location_ending_in_a_slash_is_refused() {
        let mut system = system();
        system.utilities = vec![part("team", "agents/team/", "lead")];
        let refused = Err("the subagent role location \"agents/team/\" ends in a slash".to_string());
        assert_eq!(agents(&system), refused);
    }

    #[test]
    fn two_roles_of_one_name_are_refused() {
        let mut system = system();
        system.utilities = vec![
            part("scout", "agents/scout", "read"),
            part("other", "agents/team/scout", "write"),
        ];
        let refused =
            Err("two subagent roles are named \"scout\": \"agents/scout\" and \"agents/team/scout\"".to_string());
        assert_eq!(agents(&system), refused);
    }

    #[test]
    fn a_hook_with_a_blank_body_is_not_given() {
        let mut system = system();
        let mut blank = hook("blank", Moment::TurnEnd, ActionKind::Any, true);
        blank.part.body = " \n\t".into();
        system.hooks = vec![blank, hook("end", Moment::TurnEnd, ActionKind::Any, true)];
        let given = session_hooks(&system);
        let commands: Vec<_> = given.iter().map(|h| &*h.command).collect();
        assert_eq!(commands, ["end"]);
    }
}
