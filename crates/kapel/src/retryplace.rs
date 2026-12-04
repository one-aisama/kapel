//! Where a further try of a run goes, and its gate on another device of the same system (R-064, R-063, R-133).

use std::collections::BTreeMap;
use std::path::PathBuf;
use std::sync::Arc;
use std::thread::JoinHandle;

use kapel_device::Os;
use kapel_gate::steps::Gate;
use kapel_runs::local::{GateRun, Step};

use crate::remoteclone::RemoteRepo;
use crate::systemsgate::spawn_system_gate;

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
/// See [`spawn_system_gate`]; the remote gate reports no crashed steps, prepare output or busy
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
    let steps = steps.into_iter().map(|step| (step, windows)).collect();
    let gate = spawn_system_gate(remote, repo, unit, commit, steps);
    std::thread::spawn(move || GateRun {
        // A panicked thread leaves no steps, which is no result.
        gate: gate.join().unwrap_or_else(|_| Gate::planned(Vec::<String>::new())),
        prepare_output: None,
        crashed: Vec::new(),
        limiter_busy: false,
    })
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
