//! Permission decision by rules and question routing (R-006).

use kapel_claude::session::Answer;
use serde_json::Value;

/// What a matching rule says.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Effect {
    Allow,
    Deny,
    Ask,
}

/// Rule class; only a security ask has an owner route.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Class {
    Security,
    Other,
}

/// A tool pattern: an exact name or a prefix ending in `*`.
pub type Pattern = String;

/// A permission rule; `tool` is an exact name or a prefix ending in `*`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PermRule {
    pub tool: Pattern,
    pub effect: Effect,
    pub class: Option<Class>,
}

/// Role of the asking session.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Asker {
    Executor,
    Center,
}

/// A tool permission request from a session.
#[derive(Debug, Clone, PartialEq)]
pub struct PermRequest {
    pub tool_name: String,
    pub input: Value,
    pub asker: Asker,
}

/// Outcome of the rules for one request.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Decision {
    Allow,
    Deny {
        reason: String,
    },
    /// No rule matched: answer no, journal it, tell the center to add a rule.
    DenyNoRule {
        tool: String,
    },
    /// A security ask rule: inbox item and wait for the owner.
    AskOwner {
        tool: String,
    },
}

/// Who receives a question from a session.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Route {
    Center,
    Owner,
}

fn matches(pattern: &str, tool: &str) -> bool {
    match pattern.strip_suffix('*') {
        Some(prefix) => tool.starts_with(prefix),
        None => pattern == tool,
    }
}

/// Deny beats a security ask, which beats allow; anything else is no rule.
pub fn decide(rules: &[PermRule], req: &PermRequest) -> Decision {
    let hit: Vec<&PermRule> = rules.iter().filter(|r| matches(&r.tool, &req.tool_name)).collect();
    let tool = req.tool_name.clone();
    if let Some(r) = hit.iter().find(|r| r.effect == Effect::Deny) {
        return Decision::Deny {
            reason: format!("tool {} is denied by rule {}", tool, r.tool),
        };
    }
    let has = |e: Effect, c: Option<Class>| hit.iter().any(|r| r.effect == e && (c.is_none() || r.class == c));
    if has(Effect::Ask, Some(Class::Security)) {
        return Decision::AskOwner { tool };
    }
    if has(Effect::Allow, None) {
        return Decision::Allow;
    }
    Decision::DenyNoRule { tool }
}

/// The answer to send to the session; `None` until the owner speaks.
pub fn to_answer(d: &Decision) -> Option<Answer> {
    match d {
        Decision::Allow => Some(Answer::Allow),
        Decision::Deny { reason } => Some(Answer::Deny(reason.clone())),
        Decision::DenyNoRule { tool } => Some(Answer::Deny(format!("no rule for tool {tool}"))),
        Decision::AskOwner { .. } => None,
    }
}

/// An executor asks the center; the center asks the owner.
pub fn route_question(asker: Asker) -> Route {
    match asker {
        Asker::Executor => Route::Center,
        Asker::Center => Route::Owner,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn rule(tool: &str, effect: Effect, class: Option<Class>) -> PermRule {
        PermRule {
            tool: tool.into(),
            effect,
            class,
        }
    }
    fn run(rules: &[PermRule], tool: &str) -> Decision {
        let req = PermRequest {
            tool_name: tool.into(),
            input: Value::Null,
            asker: Asker::Executor,
        };
        decide(rules, &req)
    }
    fn no_rule(tool: &str) -> Decision {
        Decision::DenyNoRule { tool: tool.into() }
    }

    #[test]
    fn each_branch() {
        assert_eq!(run(&[], "Read"), no_rule("Read"));
        assert_eq!(run(&[rule("Read", Effect::Allow, None)], "Read"), Decision::Allow);
        assert!(matches!(
            run(&[rule("Bash", Effect::Deny, Some(Class::Security))], "Bash"),
            Decision::Deny { .. }
        ));
        let ask = rule("Bash", Effect::Ask, Some(Class::Security));
        assert_eq!(run(&[ask], "Bash"), Decision::AskOwner { tool: "Bash".into() });
    }

    #[test]
    fn deny_beats_allow_and_security_deny_never_asks() {
        let rules = [
            rule("Bash", Effect::Allow, None),
            rule("Bash", Effect::Deny, Some(Class::Security)),
        ];
        assert!(matches!(run(&rules, "Bash"), Decision::Deny { .. }));
        let rules = [
            rule("Bash", Effect::Allow, None),
            rule("Bash", Effect::Ask, Some(Class::Security)),
        ];
        assert_eq!(run(&rules, "Bash"), Decision::AskOwner { tool: "Bash".into() });
    }

    #[test]
    fn security_ask_and_deny_on_same_tool_give_deny() {
        let rules = [
            rule("Bash", Effect::Ask, Some(Class::Security)),
            rule("Bash", Effect::Deny, Some(Class::Security)),
        ];
        assert!(matches!(run(&rules, "Bash"), Decision::Deny { .. }));
    }

    #[test]
    fn decision_to_answer() {
        assert!(matches!(to_answer(&Decision::Allow), Some(Answer::Allow)));
        let deny = Decision::Deny { reason: "r".into() };
        assert!(matches!(to_answer(&deny), Some(Answer::Deny(m)) if m == "r"));
        assert!(matches!(to_answer(&no_rule("X")), Some(Answer::Deny(m)) if m.contains('X')));
        assert!(to_answer(&Decision::AskOwner { tool: "X".into() }).is_none());
    }

    #[test]
    fn questions_route_up_one_level() {
        assert_eq!(route_question(Asker::Executor), Route::Center);
        assert_eq!(route_question(Asker::Center), Route::Owner);
    }

    #[test]
    fn patterns() {
        let rules = [rule("mcp__*", Effect::Allow, None), rule("Read", Effect::Allow, None)];
        assert_eq!(run(&rules, "mcp__x__y"), Decision::Allow);
        assert_eq!(run(&rules, "ReadAll"), no_rule("ReadAll"));
    }

    #[test]
    fn non_security_ask_is_no_rule() {
        assert_eq!(
            run(&[rule("Edit", Effect::Ask, Some(Class::Other))], "Edit"),
            no_rule("Edit")
        );
        assert_eq!(run(&[rule("Edit", Effect::Ask, None)], "Edit"), no_rule("Edit"));
    }
}
