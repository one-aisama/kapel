//! The hard write guard over a real session with a stand-in harness (R-057).

use std::path::{Path, PathBuf};
use std::time::Duration;

use kapel_claude::session::{Answer, Session};
use kapel_claude::{Incoming, outgoing, parse_line};
use kapel_sessions::{Asker, BashBoundary, Effect, PermRule, answer_hook, guard_hooks, session_rule};
use serde_json::{Value, json};
use tokio::time::timeout;

type R<T = ()> = Result<T, Box<dyn std::error::Error>>;

const LIMIT: Duration = Duration::from_secs(5);

/// The built `examples/fake_hooked.rs`: test binaries lie in `deps`, the examples next to that folder.
fn fake_hooked() -> R<PathBuf> {
    let test = std::env::current_exe()?;
    let build = test.parent().and_then(|deps| deps.parent());
    let name = format!("fake_hooked{}", std::env::consts::EXE_SUFFIX);
    Ok(build.ok_or("no build folder")?.join("examples").join(name))
}

/// A path under the repository root of the tests, absolute on the current system.
fn repo(rest: &str) -> PathBuf {
    Path::new(if cfg!(windows) { r"C:\repo" } else { "/repo" }).join(rest)
}

async fn next(session: &mut Session) -> R<Incoming> {
    Ok(timeout(LIMIT, session.next()).await?.ok_or("closed")??)
}

/// Run a guarded session whose harness asks the hook about this tool use, and require that the process receives the
/// hook registration and then, as the answer to the hook, exactly the line `want`.
async fn the_process_receives(tool: &str, tool_input: Value, roots: &[PathBuf], want: &str) -> R {
    let hook_input = json!({"hook_event_name":"PreToolUse","tool_name":tool,"tool_input":tool_input});
    let allow_all = vec![PermRule {
        tool: "*".into(),
        effect: Effect::Allow,
        class: None,
    }];
    let roots = Some(roots.to_vec());
    let rule = session_rule(allow_all, Asker::Executor, roots, BashBoundary::Lexical);
    let program = fake_hooked()?;
    let program = program.to_str().ok_or("path is not UTF-8")?;
    let args = [hook_input.to_string()];
    let hooks = guard_hooks();
    let mut session = timeout(LIMIT, Session::start(program, &args, &hooks, &[], rule)).await??;

    assert!(matches!(next(&mut session).await?, Incoming::Init { .. }));
    let Incoming::Other(initialize) = next(&mut session).await? else {
        return Err("no echo of initialize".into());
    };
    assert_eq!(initialize["request"]["subtype"], "initialize");
    let registered = json!({"PreToolUse":[
        {"matcher":"Write|Edit|MultiEdit|NotebookEdit|Bash","hookCallbackIds":["write_guard"]}]});
    assert_eq!(initialize["request"]["hooks"], registered);
    let asked = next(&mut session).await?;
    assert!(matches!(&asked, Incoming::HookCallback { input, .. } if *input == hook_input));
    assert_eq!(next(&mut session).await?, parse_line(want)?, "{hook_input}");

    timeout(LIMIT, session.close()).await??;
    Ok(())
}

#[tokio::test]
async fn a_use_outside_the_roots_is_denied_at_the_process() -> R {
    let roots = [repo("wt")];
    let outside = repo("a.rs");
    let command = format!("touch {}", outside.display());
    for (tool, input) in [
        ("Write", json!({ "file_path": outside })),
        ("Bash", json!({ "command": command })),
    ] {
        let hook_input = json!({"hook_event_name":"PreToolUse","tool_name":tool,"tool_input":input});
        let Answer::HookDeny(reason) = answer_hook(&hook_input, &roots, BashBoundary::Lexical) else {
            return Err(format!("{tool} is not denied").into());
        };
        the_process_receives(tool, input, &roots, &outgoing::hook_deny("q2", &reason)).await?;
    }
    Ok(())
}

#[tokio::test]
async fn a_write_inside_the_roots_continues_at_the_process() -> R {
    let input = json!({ "file_path": repo("wt/a.rs") });
    the_process_receives("Write", input, &[repo("wt")], &outgoing::hook_continue("q2")).await
}
