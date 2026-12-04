//! Where a further try of a run goes, and its gate on another device of the same system (R-064, R-063, R-133).

use std::collections::BTreeMap;
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::AtomicBool;
use std::thread::JoinHandle;

use kapel_device::Os;
use kapel_gate::steps::Gate;
use kapel_runs::local::{GateRun, Limiter, Step};
use kapel_runs::sandbox::Sandbox;

use crate::limiterwait::wait_while_busy;
use crate::remoteclone::RemoteRepo;
use crate::suite::{Suites, unrun};
use crate::systemsgate::system_gate;

/// The device of the try number `attempt` of a run, where 0 is the first run; `None` is this
/// device. Further tries rotate over the fleet devices with the system `local`, by id, and then
/// this device, so with another device two tries in a row are never on the same one.
pub fn place(fleet: &BTreeMap<String, Arc<RemoteRepo>>, local: Os, attempt: u64) -> Option<Arc<RemoteRepo>> {
    let index = attempt.checked_sub(1)?;
    let others: Vec<_> = fleet.values().filter(|remote| remote.os == local).collect();
    // The turn past the last device is this device.
    let turn = index % (others.len() as u64 + 1);
    others.get(turn as usize).map(|&remote| Arc::clone(remote))
}

/// Runs the plain gate steps of `commit` on `remote`, a device of the local system, in a thread.
/// See [`system_gate`]; the remote gate reports no crashed steps, prepare output or busy
/// limiter.
pub fn spawn_retry_gate(
    remote: Arc<RemoteRepo>,
    repo: PathBuf,
    unit: String,
    commit: String,
    steps: Vec<Step>,
) -> JoinHandle<GateRun> {
    // The steps are those of the local system, so on Windows all of them are meant for it.
    let windows = remote.os == Os::Windows;
    let steps: Vec<_> = steps.into_iter().map(|step| (step, windows)).collect();
    std::thread::spawn(move || {
        let gate = catch_unwind(AssertUnwindSafe(|| system_gate(&remote, &repo, &unit, &commit, &steps)));
        GateRun {
            // A panicked gate leaves no steps, which is no result.
            gate: gate.unwrap_or_else(|_| Gate::planned(Vec::<String>::new())),
            prepare_output: None,
            crashed: Vec::new(),
            limiter_busy: false,
        }
    })
}

/// What a run of gate steps with split suites on another device is made of.
pub(crate) struct SplitRun<'a> {
    pub(crate) repo: &'a Path,
    /// The local clone of the commit, where listed suites are split into their parts.
    pub(crate) folder: &'a Path,
    /// The name the gate folder on the device is made from.
    pub(crate) unit: &'a str,
    pub(crate) commit: &'a str,
    pub(crate) suites: &'a Suites,
}

/// The gate of `steps` on `remote`. Listed suites are first split into their parts here, as for a
/// local gate; a busy limiter is waited out, and a panic is no result (R-064, R-071).
pub(crate) fn run_split_gate(
    remote: &Arc<RemoteRepo>,
    job: &SplitRun<'_>,
    steps: &[Step],
    (limiter, sandbox): (&Limiter, &Sandbox),
    waited: &AtomicBool,
) -> GateRun {
    let units = job.folder.parent().unwrap_or(job.folder);
    let run = || {
        let mut busy = false;
        let parts = job
            .suites
            .expand(steps.to_vec(), job.folder, units, limiter, sandbox, &mut busy);
        if busy {
            return unrun(&parts, true);
        }
        let (remote, repo) = (Arc::clone(remote), job.repo.to_path_buf());
        let (unit, commit) = (job.unit.to_owned(), job.commit.to_owned());
        let thread = spawn_retry_gate(remote, repo, unit, commit, parts.clone());
        thread.join().unwrap_or_else(|_| unrun(&parts, false))
    };
    wait_while_busy(run, std::thread::sleep, waited)
}

#[cfg(test)]
#[cfg(target_os = "linux")]
mod tests {
    use super::*;
    use crate::remoteclone::tests::{Fixture, LOCAL_SH};
    use kapel_device::DeviceId;
    use kapel_model::RunOutcome;

    #[test]
    fn further_tries_rotate_over_the_devices_of_the_local_system_and_this_one() -> Result<(), Box<dyn std::error::Error>>
    {
        let fixture = Fixture::new("retryplace", LOCAL_SH);
        let mut fleet = BTreeMap::new();
        let cases = [
            ("a", Os::Windows, ["-", "-", "-", "-", "-"]),
            ("c", Os::Linux, ["-", "c", "-", "c", "-"]),
            ("b", Os::Linux, ["-", "b", "c", "-", "b"]),
        ];
        for (id, os, expected) in cases {
            let mut remote = fixture.remote();
            (remote.os, remote.device.id) = (os, DeviceId::new(id).map_err(|error| format!("{error:?}"))?);
            fleet.insert(id.to_owned(), Arc::new(remote));
            let placed: Vec<_> = (0..5)
                .map(|attempt| place(&fleet, Os::Linux, attempt))
                .map(|found| found.map_or("-".to_owned(), |remote| remote.device.id.as_str().to_owned()))
                .collect();
            assert_eq!(placed, expected, "after {id}");
        }
        Ok(())
    }

    #[test]
    fn a_retry_gate_is_green_or_red_and_a_lost_connection_gives_no_result() -> Result<(), Box<dyn std::error::Error>> {
        let cases = [
            (LOCAL_SH, "true", RunOutcome::Green),
            (LOCAL_SH, "false", RunOutcome::Red),
            ("exit 255", "true", RunOutcome::NoResult),
        ];
        for (number, (ssh, run, expected)) in cases.into_iter().enumerate() {
            let fixture = Fixture::new(&format!("retrygate-{number}"), ssh);
            let (commit, repo) = (fixture.commit(), fixture.0.join("repo"));
            let step = Step {
                name: "s".into(),
                run: run.into(),
                heavy: false,
                timeout_secs: 60,
            };
            let thread = spawn_retry_gate(Arc::new(fixture.remote()), repo, "U-1".into(), commit, vec![step]);
            let done = thread.join().map_err(|_| "the gate thread failed")?;
            assert_eq!(done.gate.outcome(), expected, "{ssh} {run}");
            assert_eq!(done.gate.steps.len(), 1);
            assert!(done.crashed.is_empty() && done.prepare_output.is_none() && !done.limiter_busy);
        }
        Ok(())
    }
}
