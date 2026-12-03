//! Built-in permission rules of executor, reviewer, center and system author sessions (R-006, R-057, R-088).

use crate::decision::{Class, Effect, PermRule};

/// Network tools, denied until the owner's word.
const NETWORK: [&str; 2] = ["WebFetch", "WebSearch"];

/// Allows `allowed` and denies the network tools; any other tool stays without a rule.
fn worker_rules(allowed: &[&str]) -> Vec<PermRule> {
    let rule = |tool: &&str, effect, class| PermRule {
        tool: (*tool).to_owned(),
        effect,
        class,
    };
    let allow = allowed.iter().map(|t| rule(t, Effect::Allow, None));
    let deny = NETWORK.iter().map(|t| rule(t, Effect::Deny, Some(Class::Security)));
    allow.chain(deny).collect()
}

/// Rules of an executor session. Writes and Bash stay behind the write guard hook
/// and the sandbox, which these rules do not replace.
pub fn executor_rules() -> Vec<PermRule> {
    worker_rules(&["Read", "Glob", "Grep", "Write", "Edit", "MultiEdit", "Bash"])
}

/// Rules of a reviewer session: no file writing tool (R-057).
pub fn reviewer_rules() -> Vec<PermRule> {
    worker_rules(&["Read", "Glob", "Grep", "Bash"])
}

/// Rules of a center session of the product: it only reads, so no Bash and no file writing tool (R-014).
pub fn center_rules() -> Vec<PermRule> {
    worker_rules(&["Read", "Glob", "Grep"])
}

/// Rules of a session that writes a system: it reads and writes files, with no Bash; the write guard
/// keeps the writes inside its folder (R-011, R-014).
pub fn author_rules() -> Vec<PermRule> {
    worker_rules(&["Read", "Glob", "Grep", "Write", "Edit", "MultiEdit"])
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
        let expected = ["Read", "Glob", "Grep", "Write", "Edit", "MultiEdit", "Bash"];
        assert_eq!(allowed(&executor_rules()), expected);
    }

    #[test]
    fn reviewer_allow_set_is_exact() {
        let expected = ["Read", "Glob", "Grep", "Bash"];
        assert_eq!(allowed(&reviewer_rules()), expected);
    }

    #[test]
    fn center_allow_set_is_exact() {
        assert_eq!(allowed(&center_rules()), ["Read", "Glob", "Grep"]);
        let denied: Vec<_> = center_rules()
            .into_iter()
            .filter(|r| !matches!(r.effect, Effect::Allow))
            .map(|r| (r.tool, r.effect, r.class))
            .collect();
        let network = |tool: &str| (tool.to_string(), Effect::Deny, Some(Class::Security));
        assert_eq!(denied, [network("WebFetch"), network("WebSearch")]);
    }

    #[test]
    fn author_allow_set_is_exact_and_the_network_is_denied_as_security() {
        let expected = ["Read", "Glob", "Grep", "Write", "Edit", "MultiEdit"];
        assert_eq!(allowed(&author_rules()), expected);
        for tool in ["WebFetch", "WebSearch"] {
            assert!(matches!(run(&author_rules(), tool), Decision::Deny { .. }), "{tool}");
        }
        assert_eq!(run(&author_rules(), "Bash"), no_rule("Bash"));
        let denied = author_rules().into_iter().filter(|r| r.effect == Effect::Deny);
        assert!(denied.into_iter().all(|r| r.class == Some(Class::Security)));
    }

    #[test]
    fn no_worker_rule_asks() {
        for rules in [executor_rules(), reviewer_rules()] {
            assert!(rules.iter().all(|r| !matches!(r.effect, Effect::Ask)));
        }
    }

    #[test]
    fn executor_allows_its_tools() {
        for tool in ["Read", "Glob", "Grep", "Write", "Edit", "MultiEdit", "Bash"] {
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
    fn network_tools_are_denied_with_class_security() {
        for rules in [executor_rules(), reviewer_rules()] {
            for tool in ["WebFetch", "WebSearch"] {
                assert!(matches!(run(&rules, tool), Decision::Deny { .. }), "{tool}");
                let classes: Vec<_> = rules.iter().filter(|r| r.tool == tool).map(|r| r.class).collect();
                assert_eq!(classes, [Some(Class::Security)], "{tool}");
            }
        }
    }

    #[test]
    fn unlisted_tool_has_no_rule() {
        for rules in [executor_rules(), reviewer_rules()] {
            for tool in ["NotebookEdit", "Task", "mcp__x__y", "ReadAll"] {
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
