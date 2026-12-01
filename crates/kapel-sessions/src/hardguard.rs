//! Hard write guard: the PreToolUse hook, its answer and the rule of a session (R-057).

use std::path::{Path, PathBuf};

use kapel_claude::Incoming;
use kapel_claude::outgoing::{HookSpec, is_pre_tool_use};
use kapel_claude::session::{Answer, Rule};
use kapel_device::card::Os;
use serde_json::Value;

use crate::decision::{Asker, PermRequest, PermRule, to_answer};
use crate::guarded::{decide_guarded, objection};
use crate::launchargs::{BashBoundary, launch_args};
use crate::start::Started;
use crate::startsub::SubcenterStart;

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
pub fn answer_hook(input: &Value, roots: &[PathBuf], boundary: BashBoundary) -> Answer {
    let tool = input.get("tool_name").and_then(Value::as_str);
    answer_hook_on(path_os(boundary, tool), input, roots)
}

/// The path OS for a caller that names only a boundary; a launch passes the device OS instead.
/// The lexical Bash check exists only for Windows; file paths keep the OS Kapel runs on.
fn path_os(boundary: BashBoundary, tool: Option<&str>) -> Os {
    match boundary {
        BashBoundary::Lexical if cfg!(windows) || tool == Some("Bash") => Os::Windows,
        BashBoundary::Sandbox | BashBoundary::Lexical => Os::Linux,
    }
}

/// [`answer_hook`] by the rules of the OS of the session's device.
fn answer_hook_on(os: Os, input: &Value, roots: &[PathBuf]) -> Answer {
    if !is_pre_tool_use(input) {
        return Answer::Continue;
    }
    let Some(tool) = input.get("tool_name").and_then(Value::as_str) else {
        return Answer::HookDeny("write guard: hook input has no string tool_name".into());
    };
    let tool_input = input.get("tool_input").unwrap_or(&Value::Null);
    match objection(tool, tool_input, roots, os) {
        Some(why) => Answer::HookDeny(why),
        None => Answer::Continue,
    }
}

/// The rule of a session: permission requests go through the guarded decision, hook callbacks
/// through the guard. `write_roots` is `None` for an unrestricted session.
pub fn session_rule(
    rules: Vec<PermRule>,
    asker: Asker,
    write_roots: Option<Vec<PathBuf>>,
    boundary: BashBoundary,
) -> Rule {
    rule_on(move |tool| path_os(boundary, tool), rules, asker, write_roots)
}

/// [`session_rule`] with the path OS of each tool use given by `os_of`.
fn rule_on(
    os_of: impl Fn(Option<&str>) -> Os + Send + 'static,
    rules: Vec<PermRule>,
    asker: Asker,
    write_roots: Option<Vec<PathBuf>>,
) -> Rule {
    Box::new(move |incoming| match incoming {
        Incoming::CanUseTool { tool_name, input, .. } => {
            let req = PermRequest {
                tool_name: tool_name.clone(),
                input: input.clone(),
                asker,
            };
            let roots = write_roots.as_deref();
            to_answer(&decide_guarded(&rules, &req, roots, os_of(Some(tool_name))))
        }
        Incoming::HookCallback { input, .. } => Some(match &write_roots {
            Some(roots) => answer_hook_on(os_of(input.get("tool_name").and_then(Value::as_str)), input, roots),
            None => Answer::Continue,
        }),
        _ => None,
    })
}

/// What a caller passes to the Claude session it launches; all of it comes from one device OS.
pub struct Launch {
    /// The launch arguments.
    pub args: Vec<String>,
    /// The hooks to register.
    pub hooks: Vec<HookSpec>,
    /// The rule of the session.
    pub rule: Rule,
}

/// A restricted launch: the one OS of the device decides both the arguments and the rule.
fn restricted_launch(os: Os, rules: Vec<PermRule>, asker: Asker, folder: &str, write_roots: &[PathBuf]) -> Launch {
    Launch {
        args: launch_args(os, Path::new(folder), Some(write_roots)),
        hooks: guard_hooks(),
        rule: rule_on(move |_| os, rules, asker, Some(write_roots.to_vec())),
    }
}

/// A worker is always restricted, also one with no write root.
impl Started {
    /// The launch of the session on a device of this OS.
    pub fn launch(&self, os: Os, rules: Vec<PermRule>) -> Launch {
        restricted_launch(os, rules, Asker::Executor, &self.record.folder, &self.write_roots)
    }
}

/// A sub-center is always restricted.
impl SubcenterStart {
    /// The launch of the session on a device of this OS.
    pub fn launch(&self, os: Os, rules: Vec<PermRule>) -> Launch {
        restricted_launch(os, rules, Asker::Center, &self.record.folder, &self.write_roots)
    }
}

#[cfg(test)]
mod tests {
    use std::collections::HashMap;

    use kapel_env::coderules::CodeRules;
    use kapel_gate::reviewtask::ParentText;
    use kapel_model::{Role, UnitStatus};
    use kapel_plan::{PlanFile, parse_plan};
    use serde_json::json;

    use super::*;
    use crate::decision::{Class, Effect};
    use crate::scope::Scope;
    use crate::start::start_executor;
    use crate::start::tests::request;
    use crate::startreview::start_reviewer;
    use crate::startsub::start_subcenter;

    const PLAN: &str = r#"
wave = 1
item = [{ id = "P-001", title = "Item", parent = ["R-1"], wave = 1 }]
unit = [{ id = "U-001", item = "P-001", title = "One", files = ["a.rs"], size = 10, what = "do one" }]
"#;

    fn plan() -> PlanFile {
        parse_plan(PLAN).expect("plan")
    }

    fn allow_all() -> Vec<PermRule> {
        vec![PermRule {
            tool: "*".into(),
            effect: Effect::Allow,
            class: None,
        }]
    }

    fn callback(input: Value) -> Incoming {
        Incoming::HookCallback {
            request_id: "q".into(),
            callback_id: "write_guard".into(),
            input,
        }
    }

    /// The OS of the tests that use real host paths.
    const HOST: Os = if cfg!(windows) { Os::Windows } else { Os::Linux };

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
        let got = answer_hook(input, &roots(), BashBoundary::Lexical);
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
        let roots = [PathBuf::from(r"C:\repo\wt")];
        let answer = |tool, input| answer_hook_on(Os::Windows, &hook(tool, &input), &roots);
        for (tool, input) in uses(Path::new(r"C:\repo\a.rs")) {
            let got = answer(tool, input);
            assert!(
                matches!(&got, Answer::HookDeny(m) if m.contains("path is outside the worktrees")),
                "{tool}: {got:?}"
            );
        }
        for (tool, input) in uses(Path::new(r"C:\repo\wt\a.rs")) {
            assert_eq!(answer(tool, input), Answer::Continue, "{tool}");
        }
    }

    #[test]
    fn a_read_and_another_event_continue() {
        let outside = json!({ "file_path": repo("a.rs") });
        let answer = |input: &Value| answer_hook(input, &roots(), BashBoundary::Lexical);
        assert_eq!(answer(&hook("Read", &outside)), Answer::Continue);
        let mut other = hook("Write", &outside);
        other["hook_event_name"] = json!("PostToolUse");
        assert_eq!(answer(&other), Answer::Continue);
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
            session_rule(vec![all], Asker::Executor, write_roots, BashBoundary::Lexical)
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

    #[test]
    fn another_letter_case_is_inside_only_on_a_windows_device() {
        let cases = [
            (Os::Windows, r"C:\repo\wt", r"c:\REPO\Wt\a.rs", true),
            (Os::Linux, "/repo/wt", "/repo/wt/a.rs", true),
            (Os::Linux, "/repo/wt", "/repo/Wt/a.rs", false),
        ];
        for (os, root, path, inside) in cases {
            let roots = [PathBuf::from(root)];
            let mut rule = restricted_launch(os, allow_all(), Asker::Executor, root, &roots).rule;
            let [(tool, input), ..] = uses(Path::new(path));
            let answer = rule(&callback(hook(tool, &input)));
            assert_eq!(answer == Some(Answer::Continue), inside, "{os:?} {path}: {answer:?}");
            let ask = Incoming::CanUseTool {
                request_id: "q".into(),
                tool_name: tool.into(),
                input,
            };
            let answer = rule(&ask);
            assert_eq!(answer == Some(Answer::Allow), inside, "{os:?} {path}: {answer:?}");
        }
    }

    #[test]
    fn a_started_reviewer_registers_the_hook_and_cannot_write() {
        let mut req = request();
        req.session.role = Role::Reviewer;
        let parents = [ParentText {
            id: "R-1".into(),
            text: "text".into(),
        }];
        let got = start_reviewer(req, "p", "U-001", &plan(), &parents).expect("started");
        assert!(got.write_roots.is_empty());
        let Launch { args, hooks, mut rule } = got.launch(Os::Linux, allow_all());
        let folder = Path::new(&got.record.folder);
        assert_eq!(args, launch_args(Os::Linux, folder, Some(&[])));
        assert_eq!(args.first().map(String::as_str), Some("--settings"));
        assert!(!args.iter().any(|a| a.starts_with("--add-dir")), "{args:?}");
        assert_eq!(hooks, guard_hooks());
        let path = std::env::temp_dir().join("wt").join("a.rs");
        let [(tool, input), .., (bash, command)] = uses(&path);
        assert_eq!(rule(&callback(hook(bash, &command))), Some(Answer::Continue));
        let answer = rule(&callback(hook(tool, &input)));
        assert!(matches!(answer, Some(Answer::HookDeny(_))), "{answer:?}");
        let ask = Incoming::CanUseTool {
            request_id: "q".into(),
            tool_name: tool.into(),
            input,
        };
        let answer = rule(&ask);
        assert!(matches!(answer, Some(Answer::Deny(_))), "{answer:?}");

        let mut windows = got.launch(Os::Windows, allow_all());
        assert!(windows.args.is_empty(), "{:?}", windows.args);
        assert_eq!(windows.hooks, guard_hooks());
        let [.., (bash, command)] = uses(Path::new(r"C:\repo\a.rs"));
        let answer = (windows.rule)(&callback(hook(bash, &command)));
        assert!(matches!(answer, Some(Answer::HookDeny(_))), "{answer:?}");
    }

    #[test]
    fn a_started_executor_writes_only_inside_its_folder() {
        let statuses = HashMap::from([("U-001".to_string(), UnitStatus::Running)]);
        let code_rules = CodeRules::new(Vec::new()).expect("valid rules");
        let got = start_executor(request(), "p", "U-001", &plan(), &statuses, &code_rules, None).expect("started");
        let Launch { args, hooks, .. } = got.launch(Os::Linux, allow_all());
        let mut rule = got.launch(HOST, allow_all()).rule;
        assert_eq!(hooks, guard_hooks());
        assert!(!got.write_roots.is_empty());
        let added: Vec<String> = got
            .write_roots
            .iter()
            .map(|r| format!("--add-dir={}", r.display()))
            .collect();
        // The folder comes from the host temp dir: only a unix host gives a Linux launch an absolute path.
        if cfg!(unix) {
            assert_eq!(args[2..], added);
            assert!(!args[1].contains("filesystem"), "{args:?}");
        } else {
            assert!(got.launch(Os::Windows, allow_all()).args.is_empty());
        }
        let temp = std::env::temp_dir();
        let [(tool, inside), ..] = uses(&temp.join("wt").join("a.rs"));
        assert_eq!(rule(&callback(hook(tool, &inside))), Some(Answer::Continue));
        let [(tool, outside), ..] = uses(&temp.join("a.rs"));
        let answer = rule(&callback(hook(tool, &outside)));
        assert!(matches!(answer, Some(Answer::HookDeny(_))), "{answer:?}");
    }

    #[test]
    fn a_started_subcenter_writes_only_inside_its_roots() {
        let mut req = request();
        req.session.role = Role::Center;
        req.session.started_by = Some("S-0".into());
        let temp = std::env::temp_dir();
        let session_folder = PathBuf::from(&req.session.folder);
        let root = temp.join("sub-root");
        assert_ne!(root, session_folder);
        let scope = Scope {
            owner: "S-1".into(),
            items: vec!["P-001".into()],
            areas: Vec::new(),
        };
        let roots = vec![root.clone()];
        let got = start_subcenter(req.session, req.system, "S-1".into(), "p", roots, &[], scope, 2).expect("started");
        let Launch { args, hooks, .. } = got.launch(Os::Linux, allow_all());
        let mut rule = got.launch(HOST, allow_all()).rule;
        assert_eq!(hooks, guard_hooks());
        assert_eq!(args[2..], [format!("--add-dir={}", root.display())]);
        let settings: Value = serde_json::from_str(&args[1]).expect("settings");
        assert_eq!(
            settings["sandbox"]["filesystem"]["denyWrite"],
            json!([got.record.folder])
        );
        let [(tool, inside), ..] = uses(&root.join("a.rs"));
        assert_eq!(rule(&callback(hook(tool, &inside))), Some(Answer::Continue));
        let [(tool, in_folder), ..] = uses(&session_folder.join("a.rs"));
        let answer = rule(&callback(hook(tool, &in_folder)));
        assert!(matches!(answer, Some(Answer::HookDeny(_))), "{answer:?}");
        let [(tool, outside), ..] = uses(&temp.join("a.rs"));
        let answer = rule(&callback(hook(tool, &outside)));
        assert!(matches!(answer, Some(Answer::HookDeny(_))), "{answer:?}");
        let ask = Incoming::CanUseTool {
            request_id: "q".into(),
            tool_name: tool.into(),
            input: outside,
        };
        let answer = rule(&ask);
        assert!(matches!(answer, Some(Answer::Deny(_))), "{answer:?}");
    }
}
