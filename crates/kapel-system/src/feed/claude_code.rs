//! Feeding a system into Claude Code: its text and hook registrations (R-130, R-132).

use kapel_claude::outgoing::HookSpec;
use kapel_env::class::ElementKind;

use crate::content::{ActionKind, Hook, Moment, Part};
use crate::feed::{Feed, FeedError, Harness, checked};
use crate::system::System;

/// The Claude Code harness.
pub struct ClaudeCode;

/// What Claude Code takes from a system.
#[derive(Debug, Clone, PartialEq)]
pub struct ClaudeFeed {
    pub text: String,
    /// Kapel runs a hook when the harness calls back with its id.
    pub hooks: Vec<HookSpec>,
}

impl Feed for ClaudeCode {
    type Output = ClaudeFeed;

    fn harness(&self) -> Harness {
        Harness::ClaudeCode
    }

    fn feed(&self, system: &System) -> Result<Self::Output, FeedError> {
        checked(system)?;
        Ok(ClaudeFeed {
            text: text(system),
            hooks: system.hooks.iter().filter(|h| h.enabled).map(spec).collect(),
        })
    }
}

fn text(system: &System) -> String {
    let steps = system.steps.iter().enumerate();
    let steps = steps.map(|(i, p)| format!("{}. {}", i + 1, described(p)));
    let rules = system.rules.iter().map(|p| format!("- {}", described(p)));
    let elements = system
        .package
        .elements
        .iter()
        .filter(|e| e.enabled && !e.kind.is_declaration());
    let elements = elements.filter_map(|e| {
        let kind = match e.kind {
            ElementKind::Guard => "guard",
            ElementKind::Check => "check",
            ElementKind::Rule => "rule",
            _ => return None,
        };
        Some(format!("- {kind}: {}", e.text))
    });
    let utilities = system.utilities.iter();
    let utilities = utilities.map(|p| format!("- {} ({})", p.description, p.location));
    let blocks = [
        ("Logic", system.logic.trim().to_string()),
        ("Steps", lines(steps)),
        ("Rules", lines(rules)),
        ("Guards and checks", lines(elements)),
        ("Utilities", lines(utilities)),
    ];
    let filled = blocks.into_iter().filter(|(_, body)| !body.is_empty());
    let headed: Vec<String> = filled.map(|(head, body)| format!("## {head}\n{body}")).collect();
    headed.join("\n\n")
}

fn lines(items: impl Iterator<Item = String>) -> String {
    items.collect::<Vec<_>>().join("\n")
}

fn described(part: &Part) -> String {
    format!("{}\n{}", part.description, part.body)
}

fn spec(hook: &Hook) -> HookSpec {
    let (event, takes_matcher) = match hook.moment {
        Moment::SessionStart => ("SessionStart", false),
        Moment::BeforeAction => ("PreToolUse", true),
        Moment::AfterAction => ("PostToolUse", true),
        Moment::TurnEnd => ("Stop", false),
    };
    let matcher = match hook.action {
        ActionKind::RunCommand => "Bash",
        ActionKind::ChangeFile => "Edit|Write|NotebookEdit",
        ActionKind::Any => "",
    };
    HookSpec {
        event: event.into(),
        matcher: if takes_matcher { matcher } else { "" }.into(),
        callback_ids: vec![hook.part.id.clone()],
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use kapel_claude::outgoing::initialize;
    use serde_json::json;

    fn system(name: &str) -> System {
        let value = json!({
            "name": name, "logic": format!("logic of {name}"), "plan_template": "template",
            "steps": [], "rules": [], "utilities": [], "watchers": [], "counters": [],
            "hooks": [{"moment": "before_action", "action": "run_command", "enabled": true,
                "class": "quality", "topic": "other",
                "part": {"id": format!("{name}-hook"), "description": "d", "location": "l", "body": "b"}}],
            "package": {"version": 1, "docs": [], "elements": [{"id": "secrets", "kind": "guard",
                "class": "security", "topic": "secrets", "enabled": true, "text": "no secrets"}]},
        });
        serde_json::from_value(value).unwrap()
    }

    #[test]
    fn each_moment_and_action_is_mapped() {
        use ActionKind::{Any, ChangeFile, RunCommand};
        use Moment::{AfterAction, BeforeAction, SessionStart, TurnEnd};
        let cases = [
            (SessionStart, RunCommand, "SessionStart", ""),
            (BeforeAction, RunCommand, "PreToolUse", "Bash"),
            (AfterAction, ChangeFile, "PostToolUse", "Edit|Write|NotebookEdit"),
            (BeforeAction, Any, "PreToolUse", ""),
            (TurnEnd, ChangeFile, "Stop", ""),
        ];
        for (moment, action, event, matcher) in cases {
            let mut hook = system("web").hooks.remove(0);
            (hook.moment, hook.action) = (moment, action);
            let got = spec(&hook);
            assert_eq!((got.event.as_str(), got.matcher.as_str()), (event, matcher));
            assert_eq!(got.callback_ids, ["web-hook"]);
        }
    }

    #[test]
    fn disabled_and_empty_are_left_out() {
        let mut given = system("web");
        given.hooks[0].enabled = false;
        let full = ClaudeCode.feed(&given).unwrap();
        assert_eq!(
            full.text,
            "## Logic\nlogic of web\n\n## Guards and checks\n- guard: no secrets"
        );
        assert_eq!(full.hooks, []);
        given.package.elements[0].enabled = false;
        given.logic = String::new();
        assert_eq!(ClaudeCode.feed(&given).unwrap().text, "");
        let template = given.hooks[0].part.clone();
        let part = |id: &str| Part {
            id: id.into(),
            ..template.clone()
        };
        given.steps = vec![part("plan"), part("build")];
        given.rules = vec![part("english")];
        given.utilities = vec![part("tool")];
        let expected = "## Steps\n1. d\nb\n2. d\nb\n\n## Rules\n- d\nb\n\n## Utilities\n- d (l)";
        assert_eq!(ClaudeCode.feed(&given).unwrap().text, expected);
    }

    #[test]
    fn a_rule_element_is_fed_as_a_rule_line() {
        let mut given = system("web");
        given.package.elements[0].kind = ElementKind::Rule;
        let text = ClaudeCode.feed(&given).unwrap().text;
        assert!(text.ends_with("\n- rule: no secrets"), "{text}");
    }

    #[test]
    fn a_setting_element_is_not_fed() {
        let mut given = system("web");
        let element = &mut given.package.elements[0];
        element.kind = ElementKind::Setting;
        element.text = "name = 'secrets'\ngroup = 'net'\ndomain = 'number'\ndefault = 1\nreason = 'safe'".into();
        let text = ClaudeCode.feed(&given).unwrap().text;
        assert_eq!(text, "## Logic\nlogic of web");
    }

    #[test]
    fn a_norm_element_is_not_fed() {
        let mut given = system("web");
        given.package.elements[0].kind = ElementKind::Norm;
        given.package.elements[0].text = "name = 'n'\nversion = '1'".into();
        let text = ClaudeCode.feed(&given).unwrap().text;
        assert_eq!(text, "## Logic\nlogic of web");
    }

    #[test]
    fn systems_feed_apart_and_reach_initialize() {
        let (web, app) = (system("web"), system("app"));
        let first = ClaudeCode.feed(&web).unwrap();
        let second = ClaudeCode.feed(&app).unwrap();
        assert_ne!(first, second);
        assert_eq!((&web, &app), (&system("web"), &system("app")));
        let line = initialize("r1", &first.hooks);
        assert!(line.contains("PreToolUse") && line.contains("web-hook"));
    }
}
