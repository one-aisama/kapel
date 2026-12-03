//! Built-in permission rules of executor, reviewer, center and system author sessions (R-006, R-057, R-088).

use crate::decision::{Class, Effect, PermRule};

/// Network tools: a request goes to the owner and waits for the owner's word (R-088).
const NETWORK: [&str; 2] = ["WebFetch", "WebSearch"];

/// Kapel's own tools, allowed to every role (R-005).
const KAPEL_TOOLS: &str = "mcp__kapel__*";

/// Allows `allowed` and Kapel's own tools, and asks the owner for the network tools
/// (class security, R-006); any other tool stays without a rule.
fn worker_rules(allowed: &[&str]) -> Vec<PermRule> {
    let rule = |tool: &&str, effect, class| PermRule {
        tool: (*tool).to_owned(),
        effect,
        class,
    };
    let allow = allowed.iter().chain([&KAPEL_TOOLS]);
    let allow = allow.map(|t| rule(t, Effect::Allow, None));
    let ask = NETWORK.iter().map(|t| rule(t, Effect::Ask, Some(Class::Security)));
    allow.chain(ask).collect()
}

/// Rules of an executor session. Writes and Bash stay behind the write guard hook
/// and the sandbox, which these rules do not replace. Subagents are allowed: every
/// tool call of a subagent still comes to Kapel as a request.
pub fn executor_rules() -> Vec<PermRule> {
    worker_rules(&[
        "Read",
        "Glob",
        "Grep",
        "Write",
        "Edit",
        "MultiEdit",
        "Bash",
        "Task",
        "Agent",
    ])
}

/// Rules of a reviewer session: no file writing tool (R-057).
pub fn reviewer_rules() -> Vec<PermRule> {
    worker_rules(&["Read", "Glob", "Grep", "Bash"])
}

/// Rules of a center session of the product: it only reads, so no Bash and no file writing tool (R-014).
/// Subagents are allowed: every tool call of a subagent still comes to Kapel as a request.
pub fn center_rules() -> Vec<PermRule> {
    worker_rules(&["Read", "Glob", "Grep", "Task", "Agent"])
}

/// Rules of a session that writes a system: it reads and writes files, with no Bash; the write guard
/// keeps the writes inside its folder (R-011, R-014). Subagents are allowed: every tool call of a
/// subagent still comes to Kapel as a request.
pub fn author_rules() -> Vec<PermRule> {
    worker_rules(&["Read", "Glob", "Grep", "Write", "Edit", "MultiEdit", "Task", "Agent"])
}

#[cfg(test)]
mod tests {
    use std::path::PathBuf;

    use kapel_device::card::Os;
    use serde_json::{Value, json};

    use super::*;
    use crate::decision::{Asker, Decision, PermRequest, decide};
    use crate::guarded::decide_guarded;

    fn request(tool: &str, input: Value) -> PermRequest {
        PermRequest {
            tool_name: tool.into(),
            input,
            asker: Asker::Executor,
        }
    }

    fn run(rules: &[PermRule], tool: &str) -> Decision {
        decide(rules, &request(tool, Value::Null))
    }

    fn no_rule(tool: &str) -> Decision {
        Decision::DenyNoRule { tool: tool.into() }
    }

    fn allowed(rules: &[PermRule]) -> Vec<&str> {
        let allow = rules.iter().filter(|r| matches!(r.effect, Effect::Allow));
        allow.map(|r| r.tool.as_str()).collect()
    }

    #[test]
    fn executor_allow_set_is_exact() {
        let expected = [
            "Read",
            "Glob",
            "Grep",
            "Write",
            "Edit",
            "MultiEdit",
            "Bash",
            "Task",
            "Agent",
            "mcp__kapel__*",
        ];
        assert_eq!(allowed(&executor_rules()), expected);
    }

    #[test]
    fn reviewer_allow_set_is_exact() {
        let expected = ["Read", "Glob", "Grep", "Bash", "mcp__kapel__*"];
        assert_eq!(allowed(&reviewer_rules()), expected);
    }

    #[test]
    fn center_allow_set_is_exact() {
        let expected = ["Read", "Glob", "Grep", "Task", "Agent", "mcp__kapel__*"];
        assert_eq!(allowed(&center_rules()), expected);
    }

    #[test]
    fn only_the_network_rules_are_not_allows() {
        let network = |tool: &str| (tool.to_string(), Effect::Ask, Some(Class::Security));
        for rules in [executor_rules(), reviewer_rules(), center_rules(), author_rules()] {
            let other: Vec<_> = rules
                .into_iter()
                .filter(|r| !matches!(r.effect, Effect::Allow))
                .map(|r| (r.tool, r.effect, r.class))
                .collect();
            assert_eq!(other, [network("WebFetch"), network("WebSearch")]);
        }
    }

    #[test]
    fn author_allow_set_is_exact() {
        let expected = [
            "Read",
            "Glob",
            "Grep",
            "Write",
            "Edit",
            "MultiEdit",
            "Task",
            "Agent",
            "mcp__kapel__*",
        ];
        assert_eq!(allowed(&author_rules()), expected);
        assert_eq!(run(&author_rules(), "Bash"), no_rule("Bash"));
    }

    #[test]
    fn executor_allows_its_tools() {
        for tool in [
            "Read",
            "Glob",
            "Grep",
            "Write",
            "Edit",
            "MultiEdit",
            "Bash",
            "Task",
            "Agent",
        ] {
            assert_eq!(run(&executor_rules(), tool), Decision::Allow, "{tool}");
        }
    }

    #[test]
    fn reviewer_allows_its_tools() {
        for tool in ["Read", "Glob", "Grep", "Bash"] {
            assert_eq!(run(&reviewer_rules(), tool), Decision::Allow, "{tool}");
        }
    }

    #[test]
    fn network_tools_ask_the_owner() {
        for rules in [executor_rules(), reviewer_rules(), center_rules(), author_rules()] {
            for tool in ["WebFetch", "WebSearch"] {
                let ask = Decision::AskOwner { tool: tool.into() };
                assert_eq!(run(&rules, tool), ask, "{tool}");
            }
        }
    }

    #[test]
    fn every_role_allows_kapel_tools() {
        for rules in [executor_rules(), reviewer_rules(), center_rules(), author_rules()] {
            assert_eq!(run(&rules, "mcp__kapel__plan"), Decision::Allow);
        }
    }

    #[test]
    fn all_but_the_reviewer_allow_subagents() {
        for tool in ["Task", "Agent"] {
            assert_eq!(run(&executor_rules(), tool), Decision::Allow, "{tool}");
            assert_eq!(run(&center_rules(), tool), Decision::Allow, "{tool}");
            assert_eq!(run(&author_rules(), tool), Decision::Allow, "{tool}");
            assert_eq!(run(&reviewer_rules(), tool), no_rule(tool));
        }
    }

    #[test]
    fn unlisted_tool_has_no_rule() {
        for rules in [executor_rules(), reviewer_rules(), center_rules(), author_rules()] {
            for tool in ["NotebookEdit", "TaskStop", "mcp__x__y", "mcp__kapelx__y", "ReadAll"] {
                assert_eq!(run(&rules, tool), no_rule(tool));
            }
        }
    }

    #[test]
    fn reviewer_has_no_rule_for_file_writes() {
        for tool in ["Write", "Edit", "MultiEdit", "NotebookEdit"] {
            assert_eq!(run(&reviewer_rules(), tool), no_rule(tool));
        }
    }

    #[test]
    fn guard_still_denies_writes_outside_the_roots() {
        let roots = [PathBuf::from("/repo/wt/U-1")];
        let inside = request("Write", json!({ "file_path": "/repo/wt/U-1/a.rs" }));
        let outside = request("Write", json!({ "file_path": "/repo/a.rs" }));
        let guarded = |rules: &[PermRule], req, roots: &[PathBuf]| decide_guarded(rules, req, Some(roots), Os::Linux);
        assert_eq!(guarded(&executor_rules(), &inside, &roots), Decision::Allow);
        assert!(matches!(
            guarded(&executor_rules(), &outside, &roots),
            Decision::Deny { reason } if reason.starts_with("write guard: ")
        ));
        assert!(matches!(
            guarded(&reviewer_rules(), &inside, &[]),
            Decision::Deny { reason } if reason.starts_with("write guard: ")
        ));
    }
}
