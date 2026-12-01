//! Hard write guard: the PreToolUse hook, its answer and the rule of a session (R-057).

use std::path::PathBuf;

use kapel_claude::Incoming;
use kapel_claude::outgoing::{HookSpec, is_pre_tool_use};
use kapel_claude::session::{Answer, Rule};
use serde_json::Value;

use crate::decision::{Asker, PermRequest, PermRule, to_answer};
use crate::guarded::{decide_guarded, objection};

/// The hooks a session with write roots registers: one `PreToolUse` entry for the guarded tools.
pub fn guard_hooks() -> Vec<HookSpec> {
    vec![HookSpec {
        event: "PreToolUse".into(),
        matcher: "Write|Edit|MultiEdit|NotebookEdit|Bash".into(),
        callback_ids: vec!["write_guard".into()],
    }]
}

/// The answer to the input of a hook callback: a hook deny for a guard objection or a missing
/// tool name, otherwise continue. Never a hook allow, so the permission rules still apply.
pub fn answer_hook(input: &Value, roots: &[PathBuf]) -> Answer {
    if !is_pre_tool_use(input) {
        return Answer::Continue;
    }
    let Some(tool) = input.get("tool_name").and_then(Value::as_str) else {
        return Answer::HookDeny("write guard: hook input has no string tool_name".into());
    };
    let tool_input = input.get("tool_input").unwrap_or(&Value::Null);
    match objection(tool, tool_input, roots) {
        Some(why) => Answer::HookDeny(why),
        None => Answer::Continue,
    }
}

/// The rule of a session: permission requests go through the guarded decision, hook callbacks
/// through the guard. `write_roots` is `None` for an unrestricted session.
pub fn session_rule(rules: Vec<PermRule>, asker: Asker, write_roots: Option<Vec<PathBuf>>) -> Rule {
    Box::new(move |incoming| match incoming {
        Incoming::CanUseTool { tool_name, input, .. } => {
            let req = PermRequest {
                tool_name: tool_name.clone(),
                input: input.clone(),
                asker,
            };
            to_answer(&decide_guarded(&rules, &req, write_roots.as_deref()))
        }
        Incoming::HookCallback { input, .. } => Some(match &write_roots {
            Some(roots) => answer_hook(input, roots),
            None => Answer::Continue,
        }),
        _ => None,
    })
}

#[cfg(test)]
mod tests {
    use std::path::Path;

    use serde_json::json;

    use super::*;
    use crate::decision::{Class, Effect};

    /// A path under the repository root of the tests, absolute on the current system.
    fn repo(rest: &str) -> PathBuf {
        Path::new(if cfg!(windows) { r"C:\repo" } else { "/repo" }).join(rest)
    }

    fn roots() -> Vec<PathBuf> {
        vec![repo("wt")]
    }

    /// Each guarded tool with an input that touches `path`.
    fn uses(path: &Path) -> [(&'static str, Value); 5] {
        [
            ("Write", json!({ "file_path": path })),
            ("Edit", json!({ "file_path": path })),
            ("MultiEdit", json!({ "file_path": path })),
            ("NotebookEdit", json!({ "notebook_path": path })),
            ("Bash", json!({ "command": format!("touch {}", path.display()) })),
        ]
    }

    fn hook(tool: &str, tool_input: &Value) -> Value {
        json!({ "hook_event_name": "PreToolUse", "tool_name": tool, "tool_input": tool_input })
    }

    fn assert_denied(input: &Value, why: &str) {
        let got = answer_hook(input, &roots());
        assert!(
            matches!(&got, Answer::HookDeny(m) if m.starts_with("write guard: ") && m.contains(why)),
            "{input}: {got:?}"
        );
    }

    #[test]
    fn the_hook_spec() {
        let spec = HookSpec {
            event: "PreToolUse".into(),
            matcher: "Write|Edit|MultiEdit|NotebookEdit|Bash".into(),
            callback_ids: vec!["write_guard".into()],
        };
        assert_eq!(guard_hooks(), [spec]);
    }

    #[test]
    fn outside_is_denied_and_inside_continues() {
        for (tool, input) in uses(&repo("a.rs")) {
            assert_denied(&hook(tool, &input), "path is outside the worktrees");
        }
        for (tool, input) in uses(&repo("wt/a.rs")) {
            assert_eq!(answer_hook(&hook(tool, &input), &roots()), Answer::Continue, "{tool}");
        }
    }

    #[test]
    fn a_read_and_another_event_continue() {
        let outside = json!({ "file_path": repo("a.rs") });
        assert_eq!(answer_hook(&hook("Read", &outside), &roots()), Answer::Continue);
        let mut other = hook("Write", &outside);
        other["hook_event_name"] = json!("PostToolUse");
        assert_eq!(answer_hook(&other, &roots()), Answer::Continue);
    }

    #[test]
    fn a_missing_tool_name_is_denied() {
        for name in [Value::Null, json!(7)] {
            let input = json!({ "hook_event_name": "PreToolUse", "tool_name": name });
            assert_denied(&input, "tool_name");
        }
        assert_denied(&json!({ "hook_event_name": "PreToolUse" }), "tool_name");
    }

    #[test]
    fn the_rule_answers_both_request_kinds() {
        let rule = |effect, class, write_roots| {
            let all = PermRule {
                tool: "*".into(),
                effect,
                class,
            };
            session_rule(vec![all], Asker::Executor, write_roots)
        };
        let ask = |tool: &str, input: &Value| Incoming::CanUseTool {
            request_id: "q".into(),
            tool_name: tool.into(),
            input: input.clone(),
        };
        let call = |input: Value| Incoming::HookCallback {
            request_id: "q".into(),
            callback_id: "write_guard".into(),
            input,
        };
        let [(tool, outside), ..] = uses(&repo("a.rs"));
        let [(_, inside), ..] = uses(&repo("wt/a.rs"));

        let mut allow = rule(Effect::Allow, None, Some(roots()));
        assert_eq!(allow(&ask(tool, &inside)), Some(Answer::Allow));
        assert!(matches!(allow(&ask(tool, &outside)), Some(Answer::Deny(_))));
        assert_eq!(allow(&call(hook(tool, &inside))), Some(Answer::Continue));
        assert!(matches!(allow(&call(hook(tool, &outside))), Some(Answer::HookDeny(_))));
        assert_eq!(allow(&Incoming::Other(Value::Null)), None);

        let mut free = rule(Effect::Allow, None, None);
        assert_eq!(free(&ask(tool, &outside)), Some(Answer::Allow));
        assert_eq!(free(&call(hook(tool, &outside))), Some(Answer::Continue));

        let mut owner = rule(Effect::Ask, Some(Class::Security), Some(roots()));
        assert_eq!(owner(&ask(tool, &inside)), None);
        assert_eq!(owner(&call(hook(tool, &inside))), Some(Answer::Continue));
    }
}
