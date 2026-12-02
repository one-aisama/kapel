//! Write guard applied to a session's permission requests: file writes and Bash commands (R-057, R-016).

use std::path::{Path, PathBuf};

use kapel_device::card::Os;

use crate::bashguard::check_command_on;
use crate::decision::{Decision, PermRequest, PermRule, decide};
use crate::launchargs::BashBoundary;
use crate::writeguard::check_write_on;

/// The input field the guard reads, for the tools that write files or run commands.
fn guarded_field(tool: &str) -> Option<&'static str> {
    match tool {
        "Edit" | "MultiEdit" | "Write" => Some("file_path"),
        "NotebookEdit" => Some("notebook_path"),
        "Bash" => Some("command"),
        _ => None,
    }
}

/// Why the write guard refuses a tool use under these roots; `None` if it has no objection.
/// Paths are read by the rules of `os`, the OS of the session's device.
/// Under the sandbox it has none to Bash, whatever the input: the sandbox is the boundary.
pub(crate) fn objection(tool_name: &str, input: &serde_json::Value, roots: &[PathBuf], os: Os) -> Option<String> {
    if tool_name == "Bash" && BashBoundary::of(os) == BashBoundary::Sandbox {
        return None;
    }
    let field = guarded_field(tool_name)?;
    let why = match input.get(field).and_then(|v| v.as_str()) {
        Some(command) if tool_name == "Bash" => check_command_on(os, command, roots).err().map(|e| e.to_string()),
        Some(path) => check_write_on(os, Path::new(path), roots).err().map(|e| e.to_string()),
        None => Some(format!("tool {tool_name} has no string input.{field}")),
    };
    why.map(|why| format!("write guard: {why}"))
}

/// [`decide`] behind the write guard. `write_roots` is `None` for an unrestricted session;
/// otherwise a use the guard objects to is denied whatever the rules say.
pub fn decide_guarded(rules: &[PermRule], req: &PermRequest, write_roots: Option<&[PathBuf]>, os: Os) -> Decision {
    match write_roots.and_then(|roots| objection(&req.tool_name, &req.input, roots, os)) {
        Some(reason) => Decision::Deny { reason },
        None => decide(rules, req),
    }
}

#[cfg(test)]
mod tests {
    use serde_json::{Value, json};

    use super::*;
    use crate::decision::{Asker, Class, Effect};

    const DEVICES: [Os; 2] = [Os::Linux, Os::Windows];

    const WRITE_TOOLS: [(&str, &str); 4] = [
        ("Edit", "file_path"),
        ("MultiEdit", "file_path"),
        ("Write", "file_path"),
        ("NotebookEdit", "notebook_path"),
    ];

    /// A path text under the repository root of the tests, absolute on the device.
    fn repo(os: Os, rest: &str) -> PathBuf {
        let top = if os == Os::Windows { r"C:\repo" } else { "/repo" };
        PathBuf::from(format!("{top}/{rest}"))
    }

    fn roots(os: Os) -> Vec<PathBuf> {
        vec![repo(os, "wt/U-1")]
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
    fn assert_refused(req: &PermRequest, roots: &[PathBuf], os: Os, why: &str) {
        for rules in rule_sets() {
            let got = decide_guarded(&rules, req, Some(roots), os);
            assert!(
                matches!(&got, Decision::Deny { reason } if reason.starts_with("write guard: ") && reason.contains(why)),
                "{req:?}: {got:?}"
            );
        }
    }

    fn assert_unchanged(req: &PermRequest, write_roots: Option<&[PathBuf]>, os: Os) {
        for rules in rule_sets() {
            let got = decide_guarded(&rules, req, write_roots, os);
            assert_eq!(got, decide(&rules, req), "{req:?}");
        }
    }

    #[test]
    fn unrestricted_session_is_plain_decide() {
        for os in DEVICES {
            for (tool, field) in WRITE_TOOLS {
                assert_unchanged(&request(tool, json!({ field: repo(os, "a.rs") })), None, os);
                assert_unchanged(&request(tool, Value::Null), None, os);
            }
        }
    }

    #[test]
    fn missing_or_non_string_path_is_denied() {
        for os in DEVICES {
            for (tool, field) in WRITE_TOOLS {
                for input in [Value::Null, json!({}), json!({ field: 7 })] {
                    assert_refused(&request(tool, input), &roots(os), os, field);
                }
            }
        }
    }

    #[test]
    fn notebook_path_is_read_from_its_own_field() {
        for os in DEVICES {
            let req = request("NotebookEdit", json!({ "file_path": repo(os, "wt/U-1/a.ipynb") }));
            assert_refused(&req, &roots(os), os, "notebook_path");
        }
    }

    #[test]
    fn refused_path_is_denied() {
        for os in DEVICES {
            for (tool, field) in WRITE_TOOLS {
                for path in [repo(os, "a.rs"), repo(os, "wt/U-1/../../a.rs")] {
                    let req = request(tool, json!({ field: path }));
                    assert_refused(&req, &roots(os), os, "path is outside the worktrees");
                }
                let req = request(tool, json!({ field: "wt/U-1/a.rs" }));
                assert_refused(&req, &roots(os), os, "path is not absolute");
            }
        }
    }

    #[test]
    fn path_inside_the_roots_falls_through_to_the_rules() {
        for os in DEVICES {
            for (tool, field) in WRITE_TOOLS {
                let req = request(tool, json!({ field: repo(os, "wt/U-1/src/a.rs") }));
                assert_unchanged(&req, Some(&roots(os)), os);
            }
        }
    }

    #[test]
    fn empty_roots_refuse_every_write() {
        for os in DEVICES {
            for (tool, field) in WRITE_TOOLS {
                let req = request(tool, json!({ field: repo(os, "wt/U-1/src/a.rs") }));
                assert_refused(&req, &[], os, "path is outside the worktrees");
            }
        }
    }

    #[test]
    fn other_tools_are_unchanged() {
        for os in DEVICES {
            for tool in ["Read", "Grep"] {
                let req = request(tool, json!({ "file_path": repo(os, "a.rs") }));
                assert_unchanged(&req, Some(&[]), os);
            }
        }
    }

    #[test]
    fn command_naming_an_outside_path_is_denied() {
        let command = format!("cat {}", repo(Os::Windows, "a.rs").display());
        let req = request("Bash", json!({ "command": command }));
        assert_refused(&req, &roots(Os::Windows), Os::Windows, "path is outside the worktrees");
    }

    #[test]
    fn missing_or_non_string_command_is_denied() {
        for input in [Value::Null, json!({}), json!({ "command": 7 })] {
            assert_refused(&request("Bash", input), &roots(Os::Windows), Os::Windows, "command");
        }
    }

    #[test]
    fn command_within_the_roots_falls_through_to_the_rules() {
        let inside = format!("cat {}", repo(Os::Windows, "wt/U-1/a.rs").display());
        for command in ["cargo test -p a", "cat src/a.rs", inside.as_str()] {
            let req = request("Bash", json!({ "command": command }));
            assert_unchanged(&req, Some(&roots(Os::Windows)), Os::Windows);
        }
    }

    #[test]
    fn unrestricted_session_runs_any_command() {
        for os in DEVICES {
            let command = format!("cat {}", repo(os, "a.rs").display());
            for input in [json!({ "command": command }), Value::Null] {
                assert_unchanged(&request("Bash", input), None, os);
            }
        }
    }

    #[test]
    fn under_the_sandbox_bash_falls_through_to_the_rules() {
        let command = format!("cat {}", repo(Os::Linux, "a.rs").display());
        for input in [json!({ "command": command }), Value::Null, json!({ "command": 7 })] {
            for roots in [roots(Os::Linux), Vec::new()] {
                let req = request("Bash", input.clone());
                assert_unchanged(&req, Some(&roots), Os::Linux);
            }
        }
    }
}
