//! End to end: a Python gate on an ssh device whose system python lacks a declared dependency holds it in the environment, and every step runs in it (R-064, R-077, R-110).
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

/// Runs its command here with the interpreter of the device made a stand-in that makes venvs which take packages from the wheelhouse beside it.
const SSH: &str =
    "for last; do :; done\nlast=$(printf %s \"$last\" | sed 's#/usr/bin/python3#PY#g')\nexec sh -c \"$last\"";

/// The interpreter of the device: makes a venv that only knows the wheelhouse, never the network.
const PY: &str = "/usr/bin/python3 \"$@\" || exit $?\nfor last; do :; done\ncase \" $* \" in *\" venv \"*) printf '[global]\\nno-index = true\\nfind-links = WHEELS\\n' > \"$last/pip.conf\";; esac";

/// Writes the wheel of a package `tabulate` of version 0.9.0 into `folder`.
const WHEEL: &str = r#"
import sys, zipfile
info = "tabulate-0.9.0.dist-info/"
files = {
    "tabulate.py": "VERSION = '0.9.0'\n",
    info + "METADATA": "Metadata-Version: 2.1\nName: tabulate\nVersion: 0.9.0\n",
    info + "WHEEL": "Wheel-Version: 1.0\nRoot-Is-Purelib: true\nTag: py3-none-any\n",
}
files[info + "RECORD"] = "".join(name + ",,\n" for name in [*files, info + "RECORD"])
with zipfile.ZipFile(sys.argv[1] + "/tabulate-0.9.0-py3-none-any.whl", "w") as wheel:
    for name, text in files.items():
        wheel.writestr(name, text)
"#;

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

/// A repository with a Python project that declares `dependencies`.
fn project_repo(dir: &Path, dependencies: &str) -> R {
    std::fs::create_dir_all(dir)?;
    git(dir, &["init", "-q", "-b", "main"])?;
    std::fs::write(
        dir.join("pyproject.toml"),
        format!("[project]\nname = \"demo\"\nversion = \"0.1\"\ndependencies = [{dependencies}]\n"),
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

/// A device whose system python is the real one, which has no `tabulate`, and whose wheelhouse holds it.
fn device(dir: &Path) -> R<Arc<RemoteRepo>> {
    std::fs::create_dir_all(dir.join("wheels"))?;
    assert!(
        Command::new("python3")
            .args(["-c", WHEEL])
            .arg(dir.join("wheels"))
            .status()?
            .success()
    );
    put(
        &dir.join("py3"),
        &PY.replace("WHEELS", &dir.join("wheels").display().to_string()),
    )?;
    put(
        &dir.join("ssh"),
        &SSH.replace("PY", &dir.join("py3").display().to_string()),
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
    let mut gate = Gate::planned(["lint", "test"]);
    for step in &mut gate.steps {
        step.exit = (outcome == RunOutcome::Green).then_some(0);
    }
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
    let steps = |_, _: &str, _| {
        let step = |name: &str, run: &str| {
            let step = Step {
                name: name.into(),
                run: run.into(),
                heavy: false,
                timeout_secs: 120,
            };
            (step, false)
        };
        vec![
            step("lint", "true"),
            step("test", "python -c 'import tabulate' && echo \"path=$PATH\""),
        ]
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
        signals.extend(reviews.advance_reusing(core, &ctx, &|_, _| Vec::new(), &steps, &mut spawn));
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
fn the_test_step_on_a_device_without_the_dependency_system_wide_is_green_in_the_environment() -> R {
    if !sandbox_works() {
        return Ok(());
    }
    let dir = TestDir::new("remote-deps-green")?;
    project_repo(&dir.join("repo"), "\"tabulate>=0.9\"")?;
    let remote = device(&dir.join("dev-a"))?;
    let system = Command::new("python3").args(["-c", "import tabulate"]).output()?;
    assert!(
        !system.status.success(),
        "the system python of the test machine holds the dependency"
    );
    let mut core = Core::open(&dir.join("journal.jsonl"))?;
    let (signals, local) = gate_units(&mut core, &dir.join("repo"), vec![remote], &["U-1"])?;
    let [Signal::Gated { gate, .. }] = signals.as_slice() else {
        let failed: Vec<_> = events(&core, "review_failed").map(|event| event.data.clone()).collect();
        return Err(format!("{signals:?} {failed:?}").into());
    };
    assert_eq!((gate.outcome(), local), (RunOutcome::Green, 1));
    let output = |name: &str| {
        let ended = events(&core, "gate_step_output");
        let found = ended
            .filter_map(|event| event.data.clone())
            .find(|data| data["step"] == name);
        found.and_then(|data| data["output"].as_str().map(str::to_owned))
    };
    let path = output("test").unwrap_or_default();
    let first = path
        .split("path=")
        .nth(1)
        .and_then(|rest| rest.lines().next())
        .and_then(|line| line.split(':').next());
    assert!(
        first.is_some_and(|folder| folder.contains(".deps/") && folder.ends_with("/bin")),
        "{path}"
    );
    assert_eq!(events(&core, "device_env_unfit").count(), 0);
    Ok(())
}

#[test]
fn a_dependency_that_cannot_be_installed_leaves_the_device_unfit_and_is_journaled_once() -> R {
    if !sandbox_works() {
        return Ok(());
    }
    let dir = TestDir::new("remote-deps-unfit")?;
    project_repo(&dir.join("repo"), "\"nothing-like-this>=1\"")?;
    let repo = dir.join("repo");
    let mut core = Core::open(&dir.join("journal.jsonl"))?;
    for unit in ["U-1", "U-2"] {
        let remote = device(&dir.join("dev-b"))?;
        let (signals, _) = gate_units(&mut core, &repo, vec![remote], &[unit])?;
        assert!(
            signals
                .iter()
                .all(|signal| matches!(signal, Signal::Gated { gate, .. } if gate.outcome() == RunOutcome::Green)),
            "{signals:?}"
        );
    }
    let told: Vec<_> = events(&core, "device_env_unfit").collect();
    let [one] = told.as_slice() else {
        return Err(format!("{told:?}").into());
    };
    assert_eq!(one.device.as_deref(), Some("dev-b"));
    Ok(())
}
