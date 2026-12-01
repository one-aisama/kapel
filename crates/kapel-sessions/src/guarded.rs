//! Write guard applied to a session's permission requests (R-016).

use std::path::{Path, PathBuf};

use crate::decision::{Decision, PermRequest, PermRule, decide};
use crate::writeguard::check_write;

/// The input field holding the target path, for the tools that write files.
fn path_field(tool: &str) -> Option<&'static str> {
    match tool {
        "Edit" | "Write" => Some("file_path"),
        "NotebookEdit" => Some("notebook_path"),
        _ => None,
    }
}

/// [`decide`] behind the write guard. `write_roots` is `None` for an unrestricted session;
/// otherwise a write outside the roots is denied whatever the rules say.
pub fn decide_guarded(rules: &[PermRule], req: &PermRequest, write_roots: Option<&[PathBuf]>) -> Decision {
    let (Some(roots), Some(field)) = (write_roots, path_field(&req.tool_name)) else {
        return decide(rules, req);
    };
    let refusal = match req.input.get(field).and_then(|v| v.as_str()) {
        Some(path) => check_write(Path::new(path), roots).err().map(|e| e.to_string()),
        None => Some(format!("tool {} has no string input.{field}", req.tool_name)),
    };
    match refusal {
        Some(why) => Decision::Deny {
            reason: format!("write guard: {why}"),
        },
        None => decide(rules, req),
    }
}

#[cfg(test)]
mod tests {
    use serde_json::{Value, json};

    use super::*;
    use crate::decision::{Asker, Class, Effect};

    const WRITE_TOOLS: [(&str, &str); 3] = [
        ("Edit", "file_path"),
        ("Write", "file_path"),
        ("NotebookEdit", "notebook_path"),
    ];

    /// The repository root of the tests, absolute on the current system.
    fn repo(rest: &str) -> PathBuf {
        Path::new(if cfg!(windows) { r"C:\repo" } else { "/repo" }).join(rest)
    }

    fn roots() -> Vec<PathBuf> {
        vec![repo("wt/U-1")]
    }

    fn rule(effect: Effect, class: Option<Class>) -> Vec<PermRule> {
        vec![PermRule {
            tool: "*".into(),
            effect,
            class,
        }]
    }

    fn request(tool: &str, input: Value) -> PermRequest {
        PermRequest {
            tool_name: tool.into(),
            input,
            asker: Asker::Center,
        }
    }

    /// No rule, allow, deny and a security ask.
    fn rule_sets() -> [Vec<PermRule>; 4] {
        [
            Vec::new(),
            rule(Effect::Allow, None),
            rule(Effect::Deny, None),
            rule(Effect::Ask, Some(Class::Security)),
        ]
    }

    /// Under allow and security ask rules the guard still denies, and the reason says why.
    fn assert_refused(req: &PermRequest, roots: &[PathBuf], why: &str) {
        for rules in rule_sets() {
            let got = decide_guarded(&rules, req, Some(roots));
            assert!(
                matches!(&got, Decision::Deny { reason } if reason.starts_with("write guard: ") && reason.contains(why)),
                "{req:?}: {got:?}"
            );
        }
    }

    fn assert_unchanged(req: &PermRequest, write_roots: Option<&[PathBuf]>) {
        for rules in rule_sets() {
            assert_eq!(decide_guarded(&rules, req, write_roots), decide(&rules, req), "{req:?}");
        }
    }

    #[test]
    fn unrestricted_session_is_plain_decide() {
        for (tool, field) in WRITE_TOOLS {
            assert_unchanged(&request(tool, json!({ field: repo("a.rs") })), None);
            assert_unchanged(&request(tool, Value::Null), None);
        }
    }

    #[test]
    fn missing_or_non_string_path_is_denied() {
        for (tool, field) in WRITE_TOOLS {
            for input in [Value::Null, json!({}), json!({ field: 7 })] {
                assert_refused(&request(tool, input), &roots(), field);
            }
        }
    }

    #[test]
    fn notebook_path_is_read_from_its_own_field() {
        let req = request("NotebookEdit", json!({ "file_path": repo("wt/U-1/a.ipynb") }));
        assert_refused(&req, &roots(), "notebook_path");
    }

    #[test]
    fn refused_path_is_denied() {
        for (tool, field) in WRITE_TOOLS {
            for path in [repo("a.rs"), repo("wt/U-1/../../a.rs")] {
                let req = request(tool, json!({ field: path }));
                assert_refused(&req, &roots(), "path is outside the worktrees");
            }
            let req = request(tool, json!({ field: "wt/U-1/a.rs" }));
            assert_refused(&req, &roots(), "path is not absolute");
        }
    }

    #[test]
    fn path_inside_the_roots_falls_through_to_the_rules() {
        for (tool, field) in WRITE_TOOLS {
            let req = request(tool, json!({ field: repo("wt/U-1/src/a.rs") }));
            assert_unchanged(&req, Some(&roots()));
        }
    }

    #[test]
    fn empty_roots_refuse_every_write() {
        for (tool, field) in WRITE_TOOLS {
            let req = request(tool, json!({ field: repo("wt/U-1/src/a.rs") }));
            assert_refused(&req, &[], "path is outside the worktrees");
        }
    }

    #[test]
    fn other_tools_are_unchanged() {
        for tool in ["Read", "Bash"] {
            let req = request(tool, json!({ "file_path": repo("a.rs") }));
            assert_unchanged(&req, Some(&[]));
        }
    }
}
