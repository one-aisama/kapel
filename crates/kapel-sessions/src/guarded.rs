//! Write guard applied to a session's permission requests: file writes and Bash commands (R-057, R-016).

use std::path::{Path, PathBuf};

use crate::bashguard::check_command;
use crate::decision::{Decision, PermRequest, PermRule, decide};
use crate::launchargs::BashBoundary;
use crate::writeguard::check_write;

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
/// Under the sandbox it has none to Bash, whatever the input: the sandbox is the boundary.
pub(crate) fn objection(
    tool_name: &str,
    input: &serde_json::Value,
    roots: &[PathBuf],
    boundary: BashBoundary,
) -> Option<String> {
    if tool_name == "Bash" && boundary == BashBoundary::Sandbox {
        return None;
    }
    let field = guarded_field(tool_name)?;
    let why = match input.get(field).and_then(|v| v.as_str()) {
        Some(command) if tool_name == "Bash" => check_command(command, roots).err().map(|e| e.to_string()),
        Some(path) => check_write(Path::new(path), roots).err().map(|e| e.to_string()),
        None => Some(format!("tool {tool_name} has no string input.{field}")),
    };
    why.map(|why| format!("write guard: {why}"))
}

/// [`decide`] behind the write guard. `write_roots` is `None` for an unrestricted session;
/// otherwise a use the guard objects to is denied whatever the rules say.
pub fn decide_guarded(
    rules: &[PermRule],
    req: &PermRequest,
    write_roots: Option<&[PathBuf]>,
    boundary: BashBoundary,
) -> Decision {
    match write_roots.and_then(|roots| objection(&req.tool_name, &req.input, roots, boundary)) {
        Some(reason) => Decision::Deny { reason },
        None => decide(rules, req),
    }
}

#[cfg(test)]
mod tests {
    use serde_json::{Value, json};

    use super::*;
    use crate::decision::{Asker, Class, Effect};

    const BOUNDARIES: [BashBoundary; 2] = [BashBoundary::Sandbox, BashBoundary::Lexical];

    const WRITE_TOOLS: [(&str, &str); 4] = [
        ("Edit", "file_path"),
        ("MultiEdit", "file_path"),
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
    fn assert_refused(req: &PermRequest, roots: &[PathBuf], boundary: BashBoundary, why: &str) {
        for rules in rule_sets() {
            let got = decide_guarded(&rules, req, Some(roots), boundary);
            assert!(
                matches!(&got, Decision::Deny { reason } if reason.starts_with("write guard: ") && reason.contains(why)),
                "{req:?}: {got:?}"
            );
        }
    }

    fn assert_unchanged(req: &PermRequest, write_roots: Option<&[PathBuf]>, boundary: BashBoundary) {
        for rules in rule_sets() {
            let got = decide_guarded(&rules, req, write_roots, boundary);
            assert_eq!(got, decide(&rules, req), "{req:?}");
        }
    }

    #[test]
    fn unrestricted_session_is_plain_decide() {
        for boundary in BOUNDARIES {
            for (tool, field) in WRITE_TOOLS {
                assert_unchanged(&request(tool, json!({ field: repo("a.rs") })), None, boundary);
                assert_unchanged(&request(tool, Value::Null), None, boundary);
            }
        }
    }

    #[test]
    fn missing_or_non_string_path_is_denied() {
        for boundary in BOUNDARIES {
            for (tool, field) in WRITE_TOOLS {
                for input in [Value::Null, json!({}), json!({ field: 7 })] {
                    assert_refused(&request(tool, input), &roots(), boundary, field);
                }
            }
        }
    }

    #[test]
    fn notebook_path_is_read_from_its_own_field() {
        let req = request("NotebookEdit", json!({ "file_path": repo("wt/U-1/a.ipynb") }));
        for boundary in BOUNDARIES {
            assert_refused(&req, &roots(), boundary, "notebook_path");
        }
    }

    #[test]
    fn refused_path_is_denied() {
        for boundary in BOUNDARIES {
            for (tool, field) in WRITE_TOOLS {
                for path in [repo("a.rs"), repo("wt/U-1/../../a.rs")] {
                    let req = request(tool, json!({ field: path }));
                    assert_refused(&req, &roots(), boundary, "path is outside the worktrees");
                }
                let req = request(tool, json!({ field: "wt/U-1/a.rs" }));
                assert_refused(&req, &roots(), boundary, "path is not absolute");
            }
        }
    }

    #[test]
    fn path_inside_the_roots_falls_through_to_the_rules() {
        for boundary in BOUNDARIES {
            for (tool, field) in WRITE_TOOLS {
                let req = request(tool, json!({ field: repo("wt/U-1/src/a.rs") }));
                assert_unchanged(&req, Some(&roots()), boundary);
            }
        }
    }

    #[test]
    fn empty_roots_refuse_every_write() {
        for boundary in BOUNDARIES {
            for (tool, field) in WRITE_TOOLS {
                let req = request(tool, json!({ field: repo("wt/U-1/src/a.rs") }));
                assert_refused(&req, &[], boundary, "path is outside the worktrees");
            }
        }
    }

    #[test]
    fn other_tools_are_unchanged() {
        for boundary in BOUNDARIES {
            for tool in ["Read", "Grep"] {
                let req = request(tool, json!({ "file_path": repo("a.rs") }));
                assert_unchanged(&req, Some(&[]), boundary);
            }
        }
    }

    #[test]
    fn command_naming_an_outside_path_is_denied() {
        let command = format!("cat {}", repo("a.rs").display());
        let req = request("Bash", json!({ "command": command }));
        assert_refused(&req, &roots(), BashBoundary::Lexical, "path is outside the worktrees");
    }

    #[test]
    fn missing_or_non_string_command_is_denied() {
        for input in [Value::Null, json!({}), json!({ "command": 7 })] {
            assert_refused(&request("Bash", input), &roots(), BashBoundary::Lexical, "command");
        }
    }

    #[test]
    fn command_within_the_roots_falls_through_to_the_rules() {
        let inside = format!("cat {}", repo("wt/U-1/a.rs").display());
        for command in ["cargo test -p a", "cat src/a.rs", inside.as_str()] {
            let req = request("Bash", json!({ "command": command }));
            assert_unchanged(&req, Some(&roots()), BashBoundary::Lexical);
        }
    }

    #[test]
    fn unrestricted_session_runs_any_command() {
        let command = format!("cat {}", repo("a.rs").display());
        for input in [json!({ "command": command }), Value::Null] {
            for boundary in BOUNDARIES {
                assert_unchanged(&request("Bash", input.clone()), None, boundary);
            }
        }
    }

    #[test]
    fn under_the_sandbox_bash_falls_through_to_the_rules() {
        let command = format!("cat {}", repo("a.rs").display());
        for input in [json!({ "command": command }), Value::Null, json!({ "command": 7 })] {
            for roots in [roots(), Vec::new()] {
                let req = request("Bash", input.clone());
                assert_unchanged(&req, Some(&roots), BashBoundary::Sandbox);
            }
        }
    }
}
