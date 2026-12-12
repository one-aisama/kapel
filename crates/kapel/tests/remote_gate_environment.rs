//! End to end: the gate of a Python project on an ssh device makes the environment with its runners, journals each step and says why a device is unfit (R-064, R-110, R-112).
#![cfg(target_os = "linux")]

use kapel::remoteclone::RemoteRepo;
use kapel::reviews::{ReviewCtx, Reviews};
use kapel_core::core::Core;
use kapel_device::card::Os;
use kapel_device::sshconfig::SshDevice;
use kapel_device::{DeviceId, Kind, SshTarget};
use kapel_gate::steps::Gate;
use kapel_journal::{Event, Recorded};
use kapel_model::RunOutcome;
use kapel_model::testdir::TestDir;
use kapel_runs::local::{GateRun, Step};
use kapel_wire::buildloop::Signal;
use serde_json::{Value, json};
use std::path::Path;
use std::process::Command;
use std::sync::Arc;
use std::sync::atomic::AtomicBool;
use std::time::{Duration, Instant};

type R<T = ()> = Result<T, Box<dyn std::error::Error>>;

const PROJECT: &str = "demo";

/// Runs its command here with the tools of the device first on `PATH`; `$1` is the folder of the tools.
const SSH: &str = "for last; do :; done\nPATH=\"TOOLS:$PATH\" exec sh -c \"$last\"";

/// Makes the venv of a sync and installs, for each runner named after `--python`, a program that passes.
const UV_WORKS: &str = r#"echo "$@" >> "${0%/*}/../uv.log"
if [ "$2" = sync ]; then mkdir -p "$UV_PROJECT_ENVIRONMENT/bin"; exit 0; fi
while [ "$1" != --python ]; do shift; done; shift; venv=${1%/bin/python}; shift
for runner; do printf '#!/bin/sh\necho "All checks passed!"\n' > "$venv/bin/$runner"; chmod +x "$venv/bin/$runner"; done"#;

const UV_FAILS: &str = "exit 1";

/// Writes `text` as an executable file through a child, so this process never holds it open for writing.
fn put(path: &Path, text: &str) -> R {
    let write = r#"printf '#!/bin/sh\n%s\n' "$2" > "$1" && chmod +x "$1""#;
    assert!(
        Command::new("sh")
            .args(["-c", write, "sh"])
            .arg(path)
            .arg(text)
            .status()?
            .success()
    );
    Ok(())
}

fn git(dir: &Path, args: &[&str]) -> R<String> {
    let done = Command::new("git").arg("-C").arg(dir).args(args).output()?;
    assert!(
        done.status.success(),
        "{args:?}: {}",
        String::from_utf8_lossy(&done.stderr)
    );
    Ok(String::from_utf8(done.stdout)?.trim().to_owned())
}

/// A repository with a Python project.
fn project_repo(dir: &Path) -> R {
    std::fs::create_dir_all(dir)?;
    git(dir, &["init", "-q", "-b", "main"])?;
    std::fs::write(
        dir.join("pyproject.toml"),
        "[project]\nname = \"demo\"\nversion = \"0.1\"\n",
    )?;
    std::fs::write(dir.join("app.py"), "print('hi')\n")?;
    git(dir, &["add", "-A"])?;
    commit(dir, "start")?;
    Ok(())
}

/// A new commit of the repository; gives it.
fn commit(dir: &Path, message: &str) -> R<String> {
    let identity = ["-c", "user.name=t", "-c", "user.email=t@localhost"];
    git(
        dir,
        &[&identity[..], &["commit", "-q", "--allow-empty", "-m", message]].concat(),
    )?;
    git(dir, &["rev-parse", "HEAD"])
}

/// A device with a stand-in ssh whose tools hold `uv`; its system python is the real one and has no ruff.
fn device(dir: &Path, uv: &str) -> R<Arc<RemoteRepo>> {
    std::fs::create_dir_all(dir.join("tools"))?;
    put(&dir.join("tools/uv"), uv)?;
    put(
        &dir.join("ssh"),
        &SSH.replace("TOOLS", &dir.join("tools").display().to_string()),
    )?;
    let target = SshTarget::new("builder", "host.example", dir.join("key"), None)?
        .with_program(&dir.join("ssh").display().to_string());
    let device = SshDevice {
        id: DeviceId::new(dir.file_name().and_then(|name| name.to_str()).unwrap_or("dev"))
            .map_err(|error| format!("{error:?}"))?,
        target,
        root: dir.join("root").display().to_string(),
        projects: vec![PROJECT.to_owned()],
        env_version: "0.1".to_owned(),
        kind: Kind::Own,
        limiter: Vec::new(),
        busy_code: 78,
    };
    Ok(Arc::new(RemoteRepo {
        device,
        os: Os::Linux,
        project: PROJECT.to_owned(),
    }))
}

fn write(core: &mut Core, kind: &str, role: &str, data: Value) -> R {
    let event = json!({"seq": 0, "kind": kind, "project": PROJECT, "who": {"role": role}, "data": data});
    core.record(serde_json::from_value(event)?)?;
    Ok(())
}

fn events<'a>(core: &'a Core, kind: &'a str) -> impl Iterator<Item = &'a Event> {
    core.events_after(0)
        .iter()
        .map(Recorded::event)
        .filter(move |event| event.kind == kind)
}

/// What the local gate of the first try gives: no result, so the unit goes on to the next device.
fn local_run(outcome: RunOutcome) -> GateRun {
    let mut gate = Gate::planned(["lint"]);
    gate.steps[0].exit = (outcome == RunOutcome::Green).then_some(0);
    GateRun {
        gate,
        prepare_output: None,
        crashed: Vec::new(),
        limiter_busy: false,
        unstarted: Vec::new(),
        missing_tools: Vec::new(),
        missing_steps: Vec::new(),
    }
}

/// Gates `units` one after the other on this device first and then on `fleet`, as retries do; gives the
/// signals and how many gates ran on this device.
fn gate_units(core: &mut Core, repo: &Path, fleet: Vec<Arc<RemoteRepo>>, units: &[&str]) -> R<(Vec<Signal>, usize)> {
    let mut reviews = Reviews::default();
    reviews.set_fleet(
        fleet
            .into_iter()
            .map(|remote| (remote.device.id.as_str().to_owned(), remote))
            .collect(),
    );
    let ctx = ReviewCtx {
        repo,
        project: PROJECT,
        env_version: "env-1",
        system: Os::Linux,
    };
    let lint = |_, _: &str, _| {
        let step = Step {
            name: "lint".into(),
            run: "ruff check .".into(),
            heavy: false,
            timeout_secs: 120,
        };
        vec![(step, false)]
    };
    let (mut local, mut signals) = (0, Vec::new());
    for unit in units {
        let number = core.events_after(0).len();
        let commit = commit(repo, unit)?;
        write(
            core,
            "result_handed_in",
            "executor",
            json!({"unit": unit, "commit": commit, "session": "1"}),
        )?;
        write(
            core,
            "session_created",
            "reviewer",
            json!({"number": format!("{}", 20 + number), "role": "reviewer", "unit": unit}),
        )?;
        reviews.handed_in(unit, &commit, &commit);
        reviews.answer(
            core,
            &ctx,
            unit,
            &format!("{}", 20 + number),
            Some("VERDICT: pass\nfine"),
        );
    }
    let mut tries = std::collections::BTreeMap::new();
    let mut spawn = |_: &[Recorded], unit: &str, _: &str, _: Arc<AtomicBool>, _| {
        local += 1;
        let tried = tries.entry(unit.to_owned()).or_insert(0);
        *tried += 1;
        let outcome = if *tried == 1 {
            RunOutcome::NoResult
        } else {
            RunOutcome::Green
        };
        std::thread::spawn(move || local_run(outcome))
    };
    let deadline = Instant::now() + Duration::from_secs(240);
    while signals.len() < units.len() && Instant::now() < deadline {
        signals.extend(reviews.advance_reusing(core, &ctx, &|_, _| Vec::new(), &lint, &mut spawn));
        std::thread::sleep(Duration::from_millis(20));
    }
    Ok((signals, local))
}

fn sandbox_works() -> bool {
    Command::new("bwrap")
        .args(["--ro-bind", "/", "/", "true"])
        .status()
        .is_ok_and(|status| status.success())
}

#[test]
fn a_gate_on_an_ssh_device_installs_ruff_there_is_green_and_journals_the_lint_output() -> R {
    if !sandbox_works() {
        return Ok(());
    }
    let dir = TestDir::new("remote-env-green")?;
    project_repo(&dir.join("repo"))?;
    let remote = device(&dir.join("dev-a"), UV_WORKS)?;
    let mut core = Core::open(&dir.join("journal.jsonl"))?;
    let (signals, local) = gate_units(&mut core, &dir.join("repo"), vec![remote], &["U-1"])?;
    let [Signal::Gated { gate, commit, .. }] = signals.as_slice() else {
        let failed: Vec<_> = events(&core, "review_failed").map(|event| event.data.clone()).collect();
        return Err(format!("{signals:?} {failed:?}").into());
    };
    assert_eq!((gate.outcome(), local), (RunOutcome::Green, 1));
    let installs = std::fs::read_to_string(dir.join("dev-a/uv.log"))?;
    assert!(
        installs.contains("sync") && installs.contains("pip install") && installs.trim_end().ends_with("ruff"),
        "{installs}"
    );
    let ended: Vec<_> = events(&core, "gate_step_output").collect();
    let [lint] = ended.as_slice() else {
        return Err(format!("{ended:?}").into());
    };
    let data = lint.data.clone().unwrap_or_default();
    assert_eq!((data["step"].as_str(), data["exit"].as_i64()), (Some("lint"), Some(0)));
    assert!(
        data["output"]
            .as_str()
            .is_some_and(|text| text.contains("All checks passed!")),
        "{data}"
    );
    assert_eq!(lint.commit.as_deref(), Some(commit.as_str()));
    assert_eq!(events(&core, "device_env_unfit").count(), 0);
    Ok(())
}

#[test]
fn a_device_that_cannot_make_the_environment_is_left_for_the_other_device_and_the_reason_is_journaled_once() -> R {
    if !sandbox_works() {
        return Ok(());
    }
    let dir = TestDir::new("remote-env-unfit")?;
    project_repo(&dir.join("repo"))?;
    let remote = device(&dir.join("dev-b"), UV_FAILS)?;
    let mut core = Core::open(&dir.join("journal.jsonl"))?;
    let repo = dir.join("repo");
    let (first, first_local) = gate_units(&mut core, &repo, vec![remote], &["U-1"])?;
    let remote = device(&dir.join("dev-b"), UV_FAILS)?;
    let (second, second_local) = gate_units(&mut core, &repo, vec![remote], &["U-2"])?;
    let signals: Vec<_> = first.iter().chain(&second).collect();
    assert_eq!(signals.len(), 2);
    assert!(
        signals
            .iter()
            .all(|signal| matches!(signal, Signal::Gated { gate, .. } if gate.outcome() == RunOutcome::Green)),
        "{signals:?} {:?}",
        events(&core, "review_failed")
            .map(|event| event.data.clone())
            .collect::<Vec<_>>()
    );
    assert_eq!(
        (first_local, second_local),
        (2, 2),
        "the unit after the unfit device is told never goes there"
    );
    let second_unit_devices: Vec<_> = events(&core, "gate_retried")
        .filter(|event| event.unit.as_deref() == Some("U-2"))
        .map(|event| event.device.clone())
        .collect();
    assert!(
        second_unit_devices
            .iter()
            .all(|device| device.as_deref() != Some("dev-b")),
        "{second_unit_devices:?}"
    );
    let told: Vec<_> = events(&core, "device_env_unfit").collect();
    let [one] = told.as_slice() else {
        return Err(format!("{told:?}").into());
    };
    let data = one.data.clone().unwrap_or_default();
    assert_eq!(
        (one.device.as_deref(), data["device"].as_str()),
        (Some("dev-b"), Some("dev-b"))
    );
    assert_eq!(
        data["reason"],
        "the Python environment could not be installed on the device"
    );
    Ok(())
}
