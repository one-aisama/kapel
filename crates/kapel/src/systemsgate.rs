//! The gate of a commit on a fleet device of another required system, in a folder of its own (R-133, R-053).

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::thread::JoinHandle;
use std::time::Duration;

use kapel_device::sshrun;
use kapel_device::{Os, linux_script, quote_sh};
use kapel_gate::steps::Gate;
use kapel_metrics::settings::Settings;
use kapel_project::localproject::LocalProject;
use kapel_runs::local::Step;
use kapel_wire::systemchecks::{SystemCheck, SystemChecksError};

use crate::gatejob::{gate_steps, with_system_checks};
use crate::gatejudge::KnownJudge;
use crate::remoteclone::{RemoteRepo, core_git, create, plain_name};
use crate::remoterun::{Miss, remote_gate_noting, step_text};
use crate::remotestepjournal::Notes;

/// The longest the removal of the gate folder may take.
const REMOVE_LIMIT: Duration = Duration::from_secs(600);

/// The fleet device with the system `os` for a gate after `further` further tries: the devices
/// with that system take turns in id order (R-064).
pub fn pick(fleet: &BTreeMap<String, Arc<RemoteRepo>>, os: Os, further: u64) -> Option<Arc<RemoteRepo>> {
    let mut turns = fleet.values().filter(|remote| remote.os == os).cycle();
    turns.nth(usize::try_from(further).unwrap_or_default()).cloned()
}

/// The gate steps for a device with the system `os`, each with its mark for Windows. Windows gets
/// only the project's marked steps; any other system gets all steps, where the mark is not read.
pub fn steps_for(
    os: Os,
    project: &LocalProject,
    unit_check: &str,
    system_checks: Result<Vec<SystemCheck>, SystemChecksError>,
) -> Vec<(Step, bool)> {
    let limit = Settings::default_of("gate_check_timeout_secs").unwrap_or_default();
    if os == Os::Windows {
        let steps = project.gate.iter().zip(gate_steps(project, "", limit));
        return steps
            .filter(|(declared, _)| declared.windows)
            .map(|(_, step)| (step, true))
            .collect();
    }
    let steps = gate_steps(project, unit_check, limit);
    let steps = with_system_checks(steps, unit_check, system_checks, limit);
    steps.into_iter().map(|step| (step, false)).collect()
}

/// Runs [`system_gate`] in a thread of its own.
pub(crate) fn spawn_system_gate(
    remote: Arc<RemoteRepo>,
    repo: PathBuf,
    unit: String,
    commit: String,
    steps: Vec<(Step, bool)>,
    judge: Option<KnownJudge>,
) -> JoinHandle<Gate> {
    let cancel = AtomicBool::default();
    std::thread::spawn(move || {
        let mut notes = Notes::default();
        system_gate(
            &remote,
            &repo,
            &unit,
            &commit,
            &steps,
            (&cancel, judge.as_ref(), &mut notes),
        )
        .0
    })
}

/// Runs [`remote_gate_noting`] on a new folder of the device at exactly `commit`, never the folder of the
/// executor, and removes it again. No steps, or a folder that cannot be made, give no result.
/// `cancel` stops the gate between steps and `judge` judges them, as in [`remote_gate_noting`], which
/// fills `notes`; the names of missing tools come with it.
pub(crate) fn system_gate(
    remote: &RemoteRepo,
    repo: &Path,
    unit: &str,
    commit: &str,
    steps: &[(Step, bool)],
    (cancel, judge, notes): (&AtomicBool, Option<&KnownJudge>, &mut Notes),
) -> (Gate, Vec<String>) {
    let planned = || {
        (
            Gate::planned(steps.iter().map(|(step, _)| step.name.as_str())),
            Vec::new(),
        )
    };
    if steps.is_empty() {
        return planned();
    }
    let run = |folder: &str| remote_gate_noting(remote, folder, steps, (cancel, judge), notes);
    in_clone(remote, repo, unit, commit, run).unwrap_or_else(|error| {
        eprintln!("kapel: no gate for unit {unit:?}: {error}");
        planned()
    })
}

/// What the plain step `step` printed when it ran green at `commit` in a new folder of the device,
/// which is removed again; a busy limiter and any other failure are told apart.
pub(crate) fn remote_text(
    remote: &RemoteRepo,
    repo: &Path,
    unit: &str,
    commit: &str,
    step: &Step,
) -> Result<String, Miss> {
    let run = |folder: &str| step_text(remote, folder, step);
    in_clone(remote, repo, unit, commit, run)
        .map_err(Miss::Failed)
        .and_then(|text| text)
}

/// Runs `run` in a new folder of the device at exactly `commit` and removes the folder again.
fn in_clone<T>(
    remote: &RemoteRepo,
    repo: &Path,
    unit: &str,
    commit: &str,
    run: impl FnOnce(&str) -> T,
) -> Result<T, String> {
    static NEXT: AtomicU64 = AtomicU64::new(0);
    let number = NEXT.fetch_add(1, Ordering::Relaxed);
    let name = format!("gate-{unit}-{}-{number}", std::process::id());
    let result = create(remote, repo, &name, commit).map(|()| run(&remote.folder(&name)));
    // A failed removal must not change the result of the gate.
    if let Err(error) = remove(remote, repo, &name) {
        eprintln!("kapel: the gate folder {name:?} stays: {error}");
    }
    result
}

/// Removes the folder and the judge repository of `name` on the device, and its ref on the core.
fn remove(remote: &RemoteRepo, repo: &Path, name: &str) -> Result<(), String> {
    if !plain_name(&remote.project) || !plain_name(name) {
        return Err("bad project or unit name".to_owned());
    }
    core_git(repo, &["update-ref", "-d", &format!("refs/kapel/base/{name}")])?;
    let paths = [remote.folder(name), remote.judge(name)];
    let command = if remote.os == Os::Windows {
        if paths.iter().any(|path| path.contains(['"', '%', '\n'])) {
            return Err("the device root cannot be quoted".to_owned());
        }
        let [folder, judge] = paths.map(|path| path.replace('/', "\\"));
        format!("rmdir /s /q \"{folder}\" \"{judge}\"")
    } else {
        let deps = crate::remoterun::deps_folder(remote, &paths[0]);
        let [folder, judge, cache] = [&paths[0], &paths[1], &format!("{deps}-cache")].map(|path| quote_sh(path));
        let deps = quote_sh(&deps);
        linux_script(&format!("rm -rf -- {folder} {judge} {deps} {cache}"))
    };
    let done = sshrun::run(&remote.device.target, &command, b"", REMOVE_LIMIT).map_err(|error| error.to_string())?;
    (done.code == 0).then_some(()).ok_or(done.stderr)
}

#[cfg(test)]
#[cfg(target_os = "linux")]
mod tests {
    use super::*;
    use crate::remoteclone::tests::{Fixture, LOCAL_SH};
    use kapel_device::DeviceId;
    use kapel_model::RunOutcome;

    #[test]
    fn the_devices_with_the_system_take_turns_in_id_order() -> Result<(), Box<dyn std::error::Error>> {
        let fixture = Fixture::new("pick", LOCAL_SH);
        let mut fleet = BTreeMap::new();
        for (id, os) in [("c", Os::Windows), ("a", Os::Linux), ("b", Os::Windows)] {
            let mut remote = fixture.remote();
            (remote.os, remote.device.id) = (os, DeviceId::new(id).map_err(|error| format!("{error:?}"))?);
            fleet.insert(id.to_owned(), Arc::new(remote));
        }
        for (os, further, id) in [
            (Os::Windows, 0, "b"),
            (Os::Windows, 1, "c"),
            (Os::Windows, 2, "b"),
            (Os::Linux, 1, "a"),
        ] {
            let found = pick(&fleet, os, further).ok_or("no device")?;
            assert_eq!(found.device.id.as_str(), id, "{further}");
        }
        assert!(pick(&fleet, Os::Macos, 1).is_none());
        Ok(())
    }

    #[test]
    fn a_green_and_a_red_gate_leave_only_the_executor_folder() -> Result<(), Box<dyn std::error::Error>> {
        let fixture = Fixture::new("systemsgate", LOCAL_SH);
        let (commit, repo) = (fixture.commit(), fixture.0.join("repo"));
        let remote = Arc::new(fixture.remote());
        create(&remote, &repo, "U-1", &commit)?;
        let at_commit = format!("test \"$(git rev-parse HEAD)\" = {commit}");
        for (run, expected) in [(at_commit.as_str(), RunOutcome::Green), ("false", RunOutcome::Red)] {
            let step = Step {
                name: "s".into(),
                run: run.into(),
                heavy: false,
                timeout_secs: 60,
            };
            let thread = spawn_system_gate(
                remote.clone(),
                repo.clone(),
                "U-1".into(),
                commit.clone(),
                vec![(step, false)],
                None,
            );
            let gate = thread.join().map_err(|_| "the gate thread failed")?;
            assert_eq!(gate.outcome(), expected, "{run}");
            assert_eq!(std::fs::read_dir(fixture.0.join("root/proj-a"))?.count(), 2);
        }
        assert!(Path::new(&remote.folder("U-1")).exists() && Path::new(&remote.judge("U-1")).exists());
        Ok(())
    }

    #[test]
    fn the_venv_and_its_cache_go_with_the_gate_folder() -> Result<(), Box<dyn std::error::Error>> {
        let fixture = Fixture::new("systemsgate-deps", LOCAL_SH);
        let (_commit, repo) = (fixture.commit(), fixture.0.join("repo"));
        let remote = fixture.remote();
        let deps = crate::remoterun::deps_folder(&remote, &remote.folder("U-1"));
        for path in [deps.clone(), format!("{deps}-cache")] {
            std::fs::create_dir_all(&path)?;
        }
        remove(&remote, &repo, "U-1")?;
        assert!(!Path::new(&deps).exists() && !Path::new(&format!("{deps}-cache")).exists());
        Ok(())
    }
}
