//! Hard write guard: the PreToolUse hook, its answer and the rule of a session (R-057).

use std::fmt;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use kapel_claude::Incoming;
use kapel_claude::outgoing::{HookSpec, is_pre_tool_use};
use kapel_claude::session::{Answer, Rule};
use kapel_device::card::Os;
use kapel_model::Role;
use serde_json::{Value, json};

use crate::decision::{Asker, Decision, PermRequest, PermRule, to_answer};
use crate::folderrule::RootInFolder;
use crate::guarded::{decide_guarded, objection};
use crate::keptrules::{KeepError, keep_rules};
use crate::launchargs::launch_args;
use crate::note::Notes;
use crate::params::Permissions;
use crate::start::Started;
use crate::startsub::SubcenterStart;
use crate::stategroup::QUESTION_TOOL;
use crate::toolserver::{TOOL_SERVER, ToolSet, respond};

/// The hooks a session with write roots registers: one `PreToolUse` entry for the guarded tools.
pub fn guard_hooks() -> Vec<HookSpec> {
    vec![HookSpec {
        event: "PreToolUse".into(),
        matcher: "Write|Edit|MultiEdit|NotebookEdit|Bash".into(),
        callback_ids: vec!["write_guard".into()],
    }]
}

/// The hook a session with a read limit registers besides: one `PreToolUse` entry for `Read`.
fn read_hook() -> HookSpec {
    HookSpec {
        event: "PreToolUse".into(),
        matcher: "Read".into(),
        callback_ids: vec!["read_guard".into()],
    }
}

/// Counts the lines of the file a `Read` names, by its path text; `None` when it cannot tell.
#[derive(Clone)]
#[allow(
    clippy::type_complexity,
    reason = "the counter type is fixed by the unit and named once"
)]
pub struct LineCounter(pub Arc<dyn Fn(&str) -> Option<usize> + Send + Sync>);

impl fmt::Debug for LineCounter {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("LineCounter")
    }
}

/// The limit on reading a whole file (R-093).
#[derive(Debug, Clone)]
pub struct ReadGuard {
    /// The most lines a text file may have to be read whole.
    pub limit_lines: usize,
    /// The folder a relative `file_path` resolves against.
    pub folder: PathBuf,
    /// Counts the lines through a source instead of opening a file under `folder`.
    pub counter: Option<LineCounter>,
}

impl ReadGuard {
    /// The deny of a `Read` request or hook callback over the limit; `None` leaves it to the other rules.
    fn answer(&self, incoming: &Incoming, notes: &Notes) -> Option<Answer> {
        match incoming {
            Incoming::CanUseTool { tool_name, input, .. } if tool_name == "Read" => {
                self.refusal(input, notes).map(Answer::Deny)
            }
            Incoming::HookCallback { input, .. } if is_pre_tool_use(input) && input["tool_name"] == "Read" => {
                self.refusal(&input["tool_input"], notes).map(Answer::HookDeny)
            }
            _ => None,
        }
    }

    /// Why a `Read` with this input is refused, noting the refusal. A file that cannot be read as
    /// text is not refused here.
    fn refusal(&self, input: &Value, notes: &Notes) -> Option<String> {
        let path = input["file_path"].as_str()?;
        let limit = self.limit_lines;
        let given = |key: &str| input.get(key).filter(|v| !v.is_null());
        let narrow = match given("limit") {
            Some(asked) => asked
                .as_u64()
                .is_some_and(|n| usize::try_from(n).is_ok_and(|n| n <= limit)),
            None => given("offset").is_some(),
        };
        if narrow {
            return None;
        }
        let lines = if let Some(counter) = &self.counter {
            (counter.0)(path)?
        } else {
            let full = self.folder.join(path);
            // Only a regular file is opened: reading a pipe or a device might never end.
            if !full.is_file() {
                return None;
            }
            fs::read_to_string(full).ok()?.lines().count()
        };
        if lines <= limit {
            return None;
        }
        notes.add("read_refused", json!({ "path": path, "lines": lines, "limit": limit }));
        Some(format!(
            "read guard: {path} has {lines} lines, over the limit of {limit}; read a part with offset and a limit \
             of at most {limit}, or use the tools code_window, file_skeleton, code_search"
        ))
    }
}

/// The answer to the input of a hook callback: a hook deny for a guard objection or a missing
/// tool name, otherwise continue. Never a hook allow, so the permission rules still apply.
/// Paths are read by the rules of `os`, the OS of the session's device.
pub fn answer_hook(input: &Value, roots: &[PathBuf], os: Os) -> Answer {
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

/// What a session rule serves besides the permission decision.
#[derive(Default)]
pub struct SessionExtras {
    /// The tool sets of Kapel's tool server.
    pub tools: Vec<Box<dyn ToolSet + Send>>,
    /// Where the rule tells the program what to journal.
    pub notes: Notes,
    /// The limit on reading a whole file, if the session has one.
    pub read: Option<ReadGuard>,
}

/// The rule of a session: permission requests go through the guarded decision, hook callbacks
/// through the guard. `write_roots` is `None` for an unrestricted session.
pub fn session_rule(rules: Vec<PermRule>, asker: Asker, write_roots: Option<Vec<PathBuf>>, os: Os) -> Rule {
    session_rule_with(rules, asker, write_roots, os, SessionExtras::default())
}

/// [`session_rule`] that also serves Kapel's tool server, notes a request under no rule and
/// leaves a question open for its answer, noting an executor's one; a request held open for the
/// owner leaves an `owner_request` note (R-005, R-006, R-015).
pub fn session_rule_with(
    rules: Vec<PermRule>,
    asker: Asker,
    write_roots: Option<Vec<PathBuf>>,
    os: Os,
    extras: SessionExtras,
) -> Rule {
    let SessionExtras { mut tools, notes, read } = extras;
    Box::new(move |incoming| match incoming {
        _ if let Some(deny) = read.as_ref().and_then(|guard| guard.answer(incoming, &notes)) => Some(deny),
        Incoming::CanUseTool { tool_name, input, .. } if tool_name == QUESTION_TOOL => {
            if asker == Asker::Center {
                notes.add("owner_request", json!({ "tool": tool_name, "class": "question" }));
            } else {
                let data = json!({ "tool": tool_name, "questions": input["questions"] });
                notes.add("executor_question", data);
            }
            None
        }
        Incoming::CanUseTool { tool_name, input, .. } => {
            let req = PermRequest {
                tool_name: tool_name.clone(),
                input: input.clone(),
                asker,
            };
            let decision = decide_guarded(&rules, &req, write_roots.as_deref(), os);
            match &decision {
                Decision::DenyNoRule { tool } => notes.add("permission_no_rule", json!({ "tool": tool })),
                Decision::AskOwner { tool } => {
                    notes.add("owner_request", json!({ "tool": tool, "class": "security" }));
                }
                Decision::Allow | Decision::Deny { .. } => {}
            }
            to_answer(&decision)
        }
        Incoming::HookCallback { input, .. } => Some(match &write_roots {
            Some(roots) => answer_hook(input, roots, os),
            None => Answer::Continue,
        }),
        Incoming::McpMessage {
            server_name, message, ..
        } => Some(Answer::Mcp(if server_name == TOOL_SERVER {
            respond(&mut tools, message)
        } else {
            let error = json!({ "code": -32601, "message": format!("unknown server: {server_name}") });
            json!({ "jsonrpc": "2.0", "id": message["id"], "error": error })
        })),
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
/// A folder that holds a write root gives no launch.
fn restricted_launch(
    os: Os,
    rules: Vec<PermRule>,
    asker: Asker,
    folder: &str,
    write_roots: &[PathBuf],
    extras: SessionExtras,
) -> Result<Launch, RootInFolder> {
    let mut hooks = guard_hooks();
    hooks.extend(extras.read.is_some().then(read_hook));
    Ok(Launch {
        args: launch_args(os, Path::new(folder), Some(write_roots))?,
        hooks,
        rule: session_rule_with(rules, asker, Some(write_roots.to_vec()), os, extras),
    })
}

/// Why a started session gives no launch.
#[derive(Debug, PartialEq, Eq, thiserror::Error)]
pub enum LaunchError {
    /// A write root lies in the folder.
    #[error(transparent)]
    RootInFolder(#[from] RootInFolder),
    /// The `--settings` value cannot carry the security rules.
    #[error(transparent)]
    Settings(#[from] KeepError),
}

/// A started session is always restricted, also one with no write root.
impl Started {
    /// The launch of the session on a device of this OS; the record's role decides who asks (R-006).
    pub fn launch(&self, os: Os, rules: Vec<PermRule>) -> Result<Launch, LaunchError> {
        self.launch_with(os, rules, SessionExtras::default())
    }

    /// [`Started::launch`] whose rule also gets these extras. Where the permissions of the record
    /// stop the harness asking, its settings carry the security rules (R-088).
    pub fn launch_with(&self, os: Os, rules: Vec<PermRule>, extras: SessionExtras) -> Result<Launch, LaunchError> {
        let asker = match self.record.role {
            Role::Center => Asker::Center,
            Role::Executor | Role::Reviewer | Role::Program | Role::Owner => Asker::Executor,
        };
        let kept = match self.record.permissions {
            Permissions::AcceptEdits | Permissions::Bypass => rules.clone(),
            Permissions::Default | Permissions::Plan => Vec::new(),
        };
        let mut launch = restricted_launch(os, rules, asker, &self.record.folder, &self.write_roots, extras)?;
        launch.args = keep_rules(launch.args, &kept)?;
        Ok(launch)
    }
}

/// A sub-center is always restricted.
impl SubcenterStart {
    /// The launch of the session on a device of this OS.
    pub fn launch(&self, os: Os, rules: Vec<PermRule>) -> Result<Launch, RootInFolder> {
        let extras = SessionExtras::default();
        restricted_launch(os, rules, Asker::Center, &self.record.folder, &self.write_roots, extras)
    }
}

#[cfg(test)]
mod tests {
    use kapel_model::testdir::TestDir;
    use std::collections::HashMap;

    use kapel_env::coderules::CodeRules;
    use kapel_gate::reviewtask::ParentText;
    use kapel_model::UnitStatus;
    use kapel_plan::{PlanFile, parse_plan};
    use serde_json::json;

    use super::*;
    use crate::decision::{Class, Effect};
    use crate::scope::Scope;
    use crate::start::start_executor;
    use crate::start::tests::request;
    use crate::startreview::start_reviewer;
    use crate::startsub::start_subcenter;
    use crate::workrules::executor_rules;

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

    /// A path text under the repository root of the tests, absolute on a Windows device.
    fn repo(rest: &str) -> PathBuf {
        PathBuf::from(format!(r"C:\repo\{rest}"))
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
        let got = answer_hook(input, &roots(), Os::Windows);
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
        let answer = |tool, input| answer_hook(&hook(tool, &input), &roots(), Os::Windows);
        for (tool, input) in uses(Path::new(r"C:\repo\a.rs")) {
            assert_denied(&hook(tool, &input), "path is outside the worktrees");
        }
        for (tool, input) in uses(Path::new(r"C:\repo\wt\a.rs")) {
            assert_eq!(answer(tool, input), Answer::Continue, "{tool}");
        }
    }

    #[test]
    fn a_read_and_another_event_continue() {
        let outside = json!({ "file_path": repo("a.rs") });
        let answer = |input: &Value| answer_hook(input, &roots(), Os::Windows);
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
            session_rule(vec![all], Asker::Executor, write_roots, Os::Windows)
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
        let answer = allow(&ask(tool, &outside));
        assert!(
            matches!(&answer, Some(Answer::Deny(m)) if m.starts_with("write guard: ")),
            "{answer:?}"
        );
        assert_eq!(allow(&call(hook(tool, &inside))), Some(Answer::Continue));
        let answer = allow(&call(hook(tool, &outside)));
        assert!(
            matches!(&answer, Some(Answer::HookDeny(m)) if m.starts_with("write guard: ")),
            "{answer:?}"
        );
        assert_eq!(allow(&Incoming::Other(Value::Null)), None);

        let mut free = rule(Effect::Allow, None, None);
        assert_eq!(free(&ask(tool, &outside)), Some(Answer::Allow));
        assert_eq!(free(&call(hook(tool, &outside))), Some(Answer::Continue));

        let mut owner = rule(Effect::Ask, Some(Class::Security), Some(roots()));
        assert_eq!(owner(&ask(tool, &inside)), None);
        assert_eq!(owner(&call(hook(tool, &inside))), Some(Answer::Continue));
    }

    fn can_use(tool: &str, input: Value) -> Incoming {
        Incoming::CanUseTool {
            request_id: "q".into(),
            tool_name: tool.into(),
            input,
        }
    }

    /// A rule with no permission rules and no tool sets, and the notes it writes.
    fn noting(asker: Asker) -> (Rule, Notes) {
        let extras = SessionExtras::default();
        let notes = extras.notes.clone();
        (session_rule_with(Vec::new(), asker, None, Os::Linux, extras), notes)
    }

    fn noted(notes: &Notes) -> Vec<(String, Value)> {
        notes.take().into_iter().map(|n| (n.kind, n.data)).collect()
    }

    #[test]
    fn the_rule_serves_the_tool_server_only() {
        let (mut rule, _) = noting(Asker::Executor);
        let message = json!({ "jsonrpc": "2.0", "id": 3, "method": "tools/list" });
        let mut ask = |server: &str| {
            rule(&Incoming::McpMessage {
                request_id: "q".into(),
                server_name: server.into(),
                message: message.clone(),
            })
        };
        assert_eq!(ask(TOOL_SERVER), Some(Answer::Mcp(respond(&mut [], &message))));
        let answer = ask("other");
        assert!(
            matches!(&answer, Some(Answer::Mcp(v)) if v["id"] == 3 && v["error"]["code"] == -32601),
            "{answer:?}"
        );
    }

    #[test]
    fn a_question_stays_open_and_is_noted_by_its_asker() {
        let questions = json!([{ "question": "which?" }]);
        for asker in [Asker::Executor, Asker::Center] {
            let (mut rule, notes) = noting(asker);
            let ask = can_use(QUESTION_TOOL, json!({ "questions": questions }));
            assert_eq!(rule(&ask), None);
            let expected = match asker {
                Asker::Executor => (
                    "executor_question",
                    json!({ "tool": QUESTION_TOOL, "questions": questions }),
                ),
                Asker::Center => ("owner_request", json!({ "tool": QUESTION_TOOL, "class": "question" })),
            };
            assert_eq!(noted(&notes), [(expected.0.to_string(), expected.1)]);
        }
    }

    #[test]
    fn only_a_request_held_for_the_owner_is_noted_as_security() {
        let held = (
            "owner_request".to_string(),
            json!({ "tool": "Bash", "class": "security" }),
        );
        let unruled = ("permission_no_rule".to_string(), json!({ "tool": "Bash" }));
        for asker in [Asker::Executor, Asker::Center] {
            for (effect, class, notes_expected) in [
                (Effect::Ask, Some(Class::Security), vec![held.clone()]),
                (Effect::Allow, None, Vec::new()),
                (Effect::Deny, Some(Class::Security), Vec::new()),
                (Effect::Ask, None, vec![unruled.clone()]),
                (Effect::Ask, Some(Class::Other), vec![unruled.clone()]),
            ] {
                let all = PermRule {
                    tool: "*".into(),
                    effect,
                    class,
                };
                let extras = SessionExtras::default();
                let notes = extras.notes.clone();
                let mut rule = session_rule_with(vec![all], asker, None, Os::Linux, extras);
                let answer = rule(&can_use("Bash", Value::Null));
                assert_eq!(answer.is_none(), notes_expected.contains(&held), "{answer:?}");
                assert_eq!(noted(&notes), notes_expected, "{asker:?} {effect:?}");
            }
        }
    }

    #[test]
    fn a_request_under_no_rule_is_denied_and_noted() {
        let (mut rule, notes) = noting(Asker::Executor);
        let answer = rule(&can_use("Read", Value::Null));
        assert!(matches!(&answer, Some(Answer::Deny(_))), "{answer:?}");
        let expected = ("permission_no_rule".to_string(), json!({ "tool": "Read" }));
        assert_eq!(noted(&notes), [expected]);
    }

    #[test]
    fn a_launch_without_extras_answers_an_ordinary_tool_the_same() {
        let mut req = request();
        req.session.role = Role::Reviewer;
        let parents = [ParentText {
            id: "R-1".into(),
            text: "text".into(),
        }];
        let got = start_reviewer(req, "p", "U-001", &plan(), &parents, "b0", "c1").expect("started");
        let ask = can_use("Read", Value::Null);
        for rules in [allow_all(), Vec::new()] {
            let extras = SessionExtras::default();
            let notes = extras.notes.clone();
            let no_rule = rules.is_empty();
            let mut plain = got.launch(HOST, rules.clone()).expect("launch").rule;
            let mut with = got.launch_with(HOST, rules, extras).expect("launch").rule;
            assert_eq!(plain(&ask), with(&ask));
            assert_eq!(noted(&notes).len(), usize::from(no_rule));
        }
    }

    /// A read limit of 3 lines over a fresh temp folder with a file at the limit and one over it.
    fn read_guard(test: &str) -> (TestDir, ReadGuard) {
        let folder = TestDir::new(&format!("readguard-{test}")).unwrap();
        fs::write(folder.join("short.rs"), "a\nb\nc\n").expect("short");
        fs::write(folder.join("long.rs"), "a\nb\nc\nd\n").expect("long");
        let guard = ReadGuard {
            limit_lines: 3,
            folder: folder.to_path_buf(),
            counter: None,
        };
        (folder, guard)
    }

    #[test]
    fn a_whole_read_over_the_limit_is_refused_and_noted() {
        let (_dir, guard) = read_guard("refused");
        let absolute = guard.folder.join("long.rs").to_string_lossy().into_owned();
        let extras = SessionExtras {
            read: Some(guard),
            ..SessionExtras::default()
        };
        let notes = extras.notes.clone();
        let mut rule = session_rule_with(allow_all(), Asker::Executor, None, HOST, extras);
        for input in [
            json!({ "file_path": "long.rs" }),
            json!({ "file_path": absolute }),
            json!({ "file_path": "long.rs", "limit": 4 }),
            json!({ "file_path": "long.rs", "offset": 1, "limit": 4 }),
        ] {
            let path = input["file_path"].clone();
            let says = |m: &str| {
                ["limit of 3", "code_window", "file_skeleton", "code_search"]
                    .iter()
                    .all(|part| m.contains(part))
            };
            let answer = rule(&callback(hook("Read", &input)));
            assert!(matches!(&answer, Some(Answer::HookDeny(m)) if says(m)), "{answer:?}");
            let answer = rule(&can_use("Read", input));
            assert!(matches!(&answer, Some(Answer::Deny(m)) if says(m)), "{answer:?}");
            let note = (
                "read_refused".to_string(),
                json!({ "path": path, "lines": 4, "limit": 3 }),
            );
            assert_eq!(noted(&notes), [note.clone(), note]);
        }
        for input in [
            json!({ "file_path": "short.rs" }),
            json!({ "file_path": "long.rs", "limit": 3 }),
            json!({ "file_path": "long.rs", "offset": 2 }),
            json!({ "file_path": "missing.rs" }),
        ] {
            assert_eq!(rule(&callback(hook("Read", &input))), Some(Answer::Continue), "{input}");
            assert_eq!(rule(&can_use("Read", input)), Some(Answer::Allow));
        }
        let long = json!({ "file_path": "long.rs" });
        assert_eq!(rule(&callback(hook("Write", &long))), Some(Answer::Continue));
        assert_eq!(noted(&notes), []);
    }

    #[test]
    fn a_counter_replaces_opening_the_file() {
        let asked = Arc::new(std::sync::atomic::AtomicUsize::new(0));
        let counting = |answer: Option<usize>| {
            let asked = asked.clone();
            LineCounter(Arc::new(move |_: &str| {
                asked.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
                answer
            }))
        };
        let (_dir, mut guard) = read_guard("counter");
        let notes = Notes::default();
        let whole = json!({ "file_path": "remote.rs" });
        guard.limit_lines = 100;
        guard.counter = Some(counting(Some(500)));
        let why = guard.refusal(&whole, &notes).expect("refused");
        assert!(
            why.contains("remote.rs has 500 lines") && why.contains("limit of 100"),
            "{why}"
        );
        let note = (
            "read_refused".to_string(),
            json!({ "path": "remote.rs", "lines": 500, "limit": 100 }),
        );
        assert_eq!(noted(&notes), [note]);
        assert_eq!(asked.load(std::sync::atomic::Ordering::SeqCst), 1);
        let offset = json!({ "file_path": "remote.rs", "offset": 5 });
        assert_eq!(guard.refusal(&offset, &notes), None);
        assert_eq!(asked.load(std::sync::atomic::Ordering::SeqCst), 1);
        guard.counter = Some(counting(None));
        assert_eq!(guard.refusal(&whole, &notes), None);
        assert_eq!(asked.load(std::sync::atomic::Ordering::SeqCst), 2);
    }

    #[test]
    fn a_session_without_write_roots_registers_the_read_hook() {
        let mut req = request();
        req.session.role = Role::Reviewer;
        let parents = [ParentText {
            id: "R-1".into(),
            text: "text".into(),
        }];
        let got = start_reviewer(req, "p", "U-001", &plan(), &parents, "b0", "c1").expect("started");
        assert!(got.write_roots.is_empty());
        let (_dir, guard) = read_guard("launch");
        let extras = SessionExtras {
            read: Some(guard),
            ..SessionExtras::default()
        };
        let mut launch = got.launch_with(HOST, allow_all(), extras).expect("launch");
        assert_eq!(launch.hooks, [guard_hooks(), vec![read_hook()]].concat());
        let input = json!({ "file_path": "long.rs" });
        let answer = (launch.rule)(&callback(hook("Read", &input)));
        assert!(matches!(&answer, Some(Answer::HookDeny(_))), "{answer:?}");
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
            let extras = SessionExtras::default();
            let launch = restricted_launch(os, allow_all(), Asker::Executor, root, &roots, extras).expect("launch");
            let mut rule = launch.rule;
            let [(tool, input), ..] = uses(Path::new(path));
            let answer = rule(&callback(hook(tool, &input)));
            let expected = match &answer {
                Some(Answer::Continue) => inside,
                Some(Answer::HookDeny(m)) => !inside && m.starts_with("write guard: "),
                _ => false,
            };
            assert!(expected, "{os:?} {path}: {answer:?}");
            let ask = Incoming::CanUseTool {
                request_id: "q".into(),
                tool_name: tool.into(),
                input,
            };
            let answer = rule(&ask);
            let expected = match &answer {
                Some(Answer::Allow) => inside,
                Some(Answer::Deny(m)) => !inside && m.starts_with("write guard: "),
                _ => false,
            };
            assert!(expected, "{os:?} {path}: {answer:?}");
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
        let got = start_reviewer(req, "p", "U-001", &plan(), &parents, "b0", "c1").expect("started");
        assert!(got.write_roots.is_empty());
        let Launch { args, hooks, mut rule } = got.launch(Os::Linux, allow_all()).expect("launch");
        let folder = Path::new(&got.record.folder);
        assert_eq!(Ok(&args), launch_args(Os::Linux, folder, Some(&[])).as_ref());
        assert_eq!(args.first().map(String::as_str), Some("--settings"));
        let settings: Value = serde_json::from_str(&args[1]).expect("settings");
        assert_eq!(
            settings["sandbox"]["filesystem"]["denyWrite"],
            json!([got.record.folder])
        );
        assert!(!args.iter().any(|a| a.starts_with("--add-dir")), "{args:?}");
        assert_eq!(hooks, guard_hooks());
        let path = std::env::temp_dir().join("wt").join("a.rs");
        let [(tool, input), .., (bash, command)] = uses(&path);
        assert_eq!(rule(&callback(hook(bash, &command))), Some(Answer::Continue));
        let answer = rule(&callback(hook(tool, &input)));
        assert!(
            matches!(&answer, Some(Answer::HookDeny(m)) if m.starts_with("write guard: ")),
            "{answer:?}"
        );
        let ask = Incoming::CanUseTool {
            request_id: "q".into(),
            tool_name: tool.into(),
            input,
        };
        let answer = rule(&ask);
        assert!(
            matches!(&answer, Some(Answer::Deny(m)) if m.starts_with("write guard: ")),
            "{answer:?}"
        );

        let mut windows = got.launch(Os::Windows, allow_all()).expect("launch");
        assert!(windows.args.is_empty(), "{:?}", windows.args);
        assert_eq!(windows.hooks, guard_hooks());
        let [.., (bash, command)] = uses(Path::new(r"C:\repo\a.rs"));
        let answer = (windows.rule)(&callback(hook(bash, &command)));
        assert!(
            matches!(&answer, Some(Answer::HookDeny(m)) if m.starts_with("write guard: ")),
            "{answer:?}"
        );
    }

    #[test]
    fn a_started_executor_writes_only_inside_its_folder() {
        let statuses = HashMap::from([("U-001".to_string(), UnitStatus::Running)]);
        let code_rules = CodeRules::new(Vec::new()).expect("valid rules");
        let got = start_executor(request(), "p", "U-001", &plan(), &statuses, &code_rules, None).expect("started");
        let Launch { args, hooks, .. } = got.launch(Os::Linux, allow_all()).expect("launch");
        let mut rule = got.launch(HOST, allow_all()).expect("launch").rule;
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
            assert!(got.launch(Os::Windows, allow_all()).expect("launch").args.is_empty());
        }
        let temp = std::env::temp_dir();
        let [(tool, inside), ..] = uses(&temp.join("wt").join("a.rs"));
        assert_eq!(rule(&callback(hook(tool, &inside))), Some(Answer::Continue));
        let [(tool, outside), ..] = uses(&temp.join("a.rs"));
        let answer = rule(&callback(hook(tool, &outside)));
        assert!(
            matches!(&answer, Some(Answer::HookDeny(m)) if m.starts_with("write guard: ")),
            "{answer:?}"
        );
    }

    #[test]
    fn a_started_that_skips_the_harness_questions_carries_the_network_asks() {
        let statuses = HashMap::from([("U-001".to_string(), UnitStatus::Running)]);
        let code_rules = CodeRules::new(Vec::new()).expect("valid rules");
        let mut got = start_executor(request(), "p", "U-001", &plan(), &statuses, &code_rules, None).expect("started");
        for os in [Os::Linux, Os::Windows] {
            got.record.permissions = Permissions::Default;
            let plain = got.launch(os, executor_rules()).expect("launch").args;
            let folder = Path::new(&got.record.folder);
            assert_eq!(Ok(&plain), launch_args(os, folder, Some(&got.write_roots)).as_ref());
            got.record.permissions = Permissions::Bypass;
            let Launch { args, hooks, .. } = got.launch(os, executor_rules()).expect("launch");
            assert_eq!(hooks, guard_hooks());
            let value = args.iter().skip_while(|a| *a != "--settings").nth(1).expect("settings");
            let settings: Value = serde_json::from_str(value).expect("json");
            assert_eq!(settings["permissions"], json!({"ask": ["WebFetch", "WebSearch"]}));
            assert_eq!(settings.get("sandbox").is_some(), os == Os::Linux);
        }
    }

    #[test]
    fn a_started_whose_folder_holds_a_write_root_gives_no_launch() {
        let mut req = request();
        req.session.role = Role::Reviewer;
        let parents = [ParentText {
            id: "R-1".into(),
            text: "text".into(),
        }];
        let mut got = start_reviewer(req, "p", "U-001", &plan(), &parents, "b0", "c1").expect("started");
        let folder = PathBuf::from(&got.record.folder);
        let root = folder.join("inner");
        got.write_roots = vec![root.clone()];
        let refused = got.launch(HOST, allow_all()).err();
        assert_eq!(refused, Some(LaunchError::RootInFolder(RootInFolder { folder, root })));
    }

    #[test]
    fn a_started_subcenter_whose_folder_holds_a_write_root_gives_no_launch() {
        // A host temp path is read by the host OS only; a share path is absolute for both.
        let temp = std::env::temp_dir();
        let held = temp.join("wt");
        // The share roots are text with `/`: Linux reading does not split at the `\` a Windows join adds.
        let (share, inner) = ("//server/share/p", "//server/share/p/inner");
        let cases = [
            (HOST, held.clone(), held.join("inner")),
            (Os::Linux, PathBuf::from(share), PathBuf::from(inner)),
            (Os::Windows, PathBuf::from(share), PathBuf::from(inner)),
        ];
        for (os, folder, root) in cases {
            let mut req = request();
            req.session.role = Role::Center;
            req.session.started_by = Some("S-0".into());
            req.session.folder = folder.to_string_lossy().into_owned();
            let scope = Scope {
                owner: "S-1".into(),
                items: vec!["P-001".into()],
                areas: Vec::new(),
            };
            let roots = vec![temp.join("sub-root")];
            let mut got =
                start_subcenter(req.session, req.system, "S-1".into(), "p", roots, &[], scope, 2).expect("started");
            got.write_roots = vec![root.clone()];
            let refused = got.launch(os, allow_all()).err();
            assert_eq!(refused, Some(RootInFolder { folder, root }), "{os:?}");
        }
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
        let Launch { args, hooks, .. } = got.launch(Os::Linux, allow_all()).expect("launch");
        let mut rule = got.launch(HOST, allow_all()).expect("launch").rule;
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
        assert!(
            matches!(&answer, Some(Answer::HookDeny(m)) if m.starts_with("write guard: ")),
            "{answer:?}"
        );
        let [(tool, outside), ..] = uses(&temp.join("a.rs"));
        let answer = rule(&callback(hook(tool, &outside)));
        assert!(
            matches!(&answer, Some(Answer::HookDeny(m)) if m.starts_with("write guard: ")),
            "{answer:?}"
        );
        let ask = Incoming::CanUseTool {
            request_id: "q".into(),
            tool_name: tool.into(),
            input: outside,
        };
        let answer = rule(&ask);
        assert!(
            matches!(&answer, Some(Answer::Deny(m)) if m.starts_with("write guard: ")),
            "{answer:?}"
        );
    }
}
