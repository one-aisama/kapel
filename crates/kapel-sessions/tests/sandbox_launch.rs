//! A reviewer's launch over a real session with a stand-in harness: sandbox arguments and reads outside (R-057).

use std::path::{Path, PathBuf};
use std::time::Duration;

use kapel_claude::session::{Answer, Session};
use kapel_claude::{Incoming, outgoing, parse_line};
use kapel_device::card::Os;
use kapel_gate::reviewtask::ParentText;
use kapel_model::Role;
use kapel_plan::parse_plan;
use kapel_sessions::start::WorkerRequest;
use kapel_sessions::workerinput::WorkerInput;
use kapel_sessions::{
    Effect, Effort, Launch, LaunchError, NewSession, PermRule, Permissions, RootInFolder, Started, SystemRef,
    answer_hook, start_reviewer,
};
use serde_json::{Value, json};
use tokio::time::timeout;

type R<T = ()> = Result<T, Box<dyn std::error::Error>>;

const LIMIT: Duration = Duration::from_secs(5);

const PLAN: &str = r#"
wave = 1
item = [{ id = "P-001", title = "Item", parent = ["R-1"], wave = 1 }]
unit = [{ id = "U-001", item = "P-001", title = "One", files = ["a.rs"], size = 10, what = "do one" }]
"#;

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

/// A reviewer of U-001 whose session folder is `repo("wt")`.
fn reviewer() -> R<Started> {
    let request = WorkerRequest {
        session: NewSession {
            device: "dev-1".into(),
            folder: repo("wt").to_str().ok_or("path is not UTF-8")?.into(),
            role: Role::Reviewer,
            model: "model-x".into(),
            effort: Effort::High,
            permissions: Permissions::Default,
            started_by: None,
        },
        system: SystemRef {
            name: "sys".into(),
            package_version: "1.0".into(),
        },
        number: "S-1".into(),
        inputs: vec![WorkerInput::Task],
        items: Vec::new(),
    };
    let parents = [ParentText {
        id: "R-1".into(),
        text: "text".into(),
    }];
    let plan = parse_plan(PLAN).map_err(|error| format!("{error:?}"))?;
    start_reviewer(request, "p", "U-001", &plan, &parents, "b0", "c1").map_err(|refused| refused.error.into())
}

async fn next(session: &mut Session) -> R<Incoming> {
    Ok(timeout(LIMIT, session.next()).await?.ok_or("closed")??)
}

async fn next_other(session: &mut Session) -> R<Value> {
    match next(session).await? {
        Incoming::Other(value) => Ok(value),
        other => Err(format!("unexpected line: {other:?}").into()),
    }
}

/// Start this worker's launch for `os` with a harness that asks the hook about this Bash input. Gives the launch
/// arguments the process received, and requires that it receives exactly the line `want` as the answer to the hook.
async fn launched(worker: Started, os: Os, hook_input: &Value, want: &str) -> R<Vec<String>> {
    let allow_all = vec![PermRule {
        tool: "*".into(),
        effect: Effect::Allow,
        class: None,
    }];
    let Launch { args, hooks, rule } = worker.launch(os, allow_all)?;
    let program = fake_hooked()?;
    let program = program.to_str().ok_or("path is not UTF-8")?;
    let mut all = vec![hook_input.to_string(), "--report-args".to_owned()];
    all.extend(args);
    let mut session = timeout(LIMIT, Session::start(program, &all, &hooks, &[], rule)).await??;

    assert!(matches!(next(&mut session).await?, Incoming::Init { .. }));
    let report = next_other(&mut session).await?;
    assert_eq!(report["type"], "fake_args");
    let received: Vec<String> = serde_json::from_value(report["args"].clone())?;
    let initialize = next_other(&mut session).await?;
    assert_eq!(initialize["request"]["subtype"], "initialize");
    let asked = next(&mut session).await?;
    assert!(matches!(&asked, Incoming::HookCallback { input, .. } if input == hook_input));
    assert_eq!(next(&mut session).await?, parse_line(want)?, "{os:?}");

    timeout(LIMIT, session.close()).await??;
    Ok(received)
}

/// The hook input of a Bash command that reads a path outside the reviewer's folder, absolute on a Windows device.
fn read_outside() -> Value {
    let command = r"cat C:\repo\a.rs";
    json!({"hook_event_name":"PreToolUse","tool_name":"Bash","tool_input":{"command":command}})
}

#[tokio::test]
async fn with_the_sandbox_the_process_gets_the_settings_and_the_read_continues() -> R {
    let sandbox = json!({"sandbox": {
        "enabled": true,
        "failIfUnavailable": true,
        "allowUnsandboxedCommands": false,
        "autoAllowBashIfSandboxed": false,
        "filesystem": {"denyWrite": [repo("wt")]},
    }});
    for os in [Os::Linux, Os::Macos] {
        let received = launched(reviewer()?, os, &read_outside(), &outgoing::hook_continue("q2")).await?;
        let [flag, settings] = received.as_slice() else {
            return Err(format!("{os:?}: {received:?}").into());
        };
        assert_eq!(flag, "--settings");
        assert_eq!(serde_json::from_str::<Value>(settings)?, sandbox);
    }
    Ok(())
}

#[tokio::test]
async fn on_windows_the_process_gets_no_sandbox_and_the_read_is_denied() -> R {
    let hook_input = read_outside();
    let Answer::HookDeny(reason) = answer_hook(&hook_input, &[], Os::Windows) else {
        return Err("the read is not denied".into());
    };
    let deny = outgoing::hook_deny("q2", &reason);
    let received = launched(reviewer()?, Os::Windows, &hook_input, &deny).await?;
    assert!(received.is_empty(), "{received:?}");
    Ok(())
}

#[tokio::test]
async fn a_folder_that_holds_a_write_root_is_refused_before_a_process_starts() -> R {
    // The paths come from the host, so only the rules of its OS family read them as absolute.
    let host: &[Os] = if cfg!(windows) {
        &[Os::Windows]
    } else {
        &[Os::Linux, Os::Macos]
    };
    for &os in host {
        let mut worker = reviewer()?;
        worker.write_roots = vec![repo("wt").join("inner")];
        let outcome = launched(worker, os, &read_outside(), &outgoing::hook_continue("q2")).await;
        // This error comes from `Started::launch`, which `launched` calls before `Session::start`.
        let error = outcome.err().ok_or("launched")?.downcast::<LaunchError>()?;
        let expected = LaunchError::RootInFolder(RootInFolder {
            folder: repo("wt"),
            root: repo("wt").join("inner"),
        });
        assert_eq!(*error, expected, "{os:?}");
    }
    Ok(())
}
