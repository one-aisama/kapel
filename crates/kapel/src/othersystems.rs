//! The gate results of the other required systems, recorded as marks of a handed-in commit (R-133, R-068).

use std::collections::BTreeMap;
use std::sync::Arc;
use std::thread::JoinHandle;

use kapel_core::core::{Core, CoreError};
use kapel_device::Os;
use kapel_gate::mark::{Fingerprint, GateMark};
use kapel_gate::required::system_name;
use kapel_gate::results::RunDecision;
use kapel_gate::steps::Gate;
use kapel_journal::Recorded;
use kapel_metrics::settings::Settings;
use kapel_model::RunOutcome;
use kapel_runs::local::Step;
use kapel_wire::settingslog::settings_from_events;
use kapel_wire::systemgate::{record_system_mark, system_store};
use serde_json::json;

use crate::recover::program_event;
use crate::remoteclone::RemoteRepo;
use crate::reviews::ReviewCtx;
use crate::systemsgate::{pick, spawn_system_gate};
use crate::systemwait::{ask_for_system, withdraw_system_wait};

/// The journal kind of one more try of a gate with no result.
const RETRIED: &str = "system_gate_retried";

/// The gate of one system under one environment key.
struct Gating {
    system: Os,
    fingerprint: Fingerprint,
    /// `None` once the gate ended and its mark is recorded: it is not run again.
    thread: Option<JoinHandle<Gate>>,
}

/// The fleet and the gates running on it, per unit and commit.
#[derive(Default)]
pub struct OtherSystems {
    fleet: BTreeMap<String, Arc<RemoteRepo>>,
    running: BTreeMap<(String, String), Vec<Gating>>,
}

impl OtherSystems {
    pub fn new(fleet: BTreeMap<String, Arc<RemoteRepo>>) -> Self {
        Self {
            fleet,
            running: BTreeMap::new(),
        }
    }

    /// True once every required system but `local` has its mark of `commit` under the environment
    /// key `ctx.env_version`; until then it starts the missing gates, runs again those with no
    /// result while retries are left, records the others that ended,
    /// and asks the owner for a device that is missing. `steps` gives the steps of a system.
    #[allow(
        clippy::too_many_arguments,
        reason = "the hand-in, the systems and the steps are all separate inputs"
    )]
    pub fn ready(
        &mut self,
        core: &mut Core,
        ctx: &ReviewCtx,
        unit: &str,
        commit: &str,
        required: &[Os],
        local: Os,
        steps: &dyn Fn(Os) -> Vec<(Step, bool)>,
    ) -> bool {
        let mut all = true;
        for &system in required.iter().filter(|&&system| system != local) {
            match self.collect(core, ctx, (unit, commit), system, steps) {
                Ok(marked) => all &= marked,
                Err(error) => {
                    eprintln!("kapel: no gate mark of another system for unit {unit:?}: {error}");
                    all = false;
                }
            }
        }
        all
    }

    /// Whether `system` has its mark; if not, moves its gate one step on.
    fn collect(
        &mut self,
        core: &mut Core,
        ctx: &ReviewCtx,
        (unit, commit): (&str, &str),
        system: Os,
        steps: &dyn Fn(Os) -> Vec<(Step, bool)>,
    ) -> Result<bool, CoreError> {
        let fingerprint = Fingerprint::of(commit, ctx.env_version);
        let mut store =
            system_store(core.events_after(0)).map_err(|error| CoreError::JournalFault(error.to_string()))?;
        if matches!(store.decide(system, &fingerprint), RunDecision::Reuse(_)) {
            return Ok(true);
        }
        let gates = self.running.entry((unit.to_owned(), commit.to_owned())).or_default();
        let found = gates
            .iter()
            .position(|gating| gating.system == system && gating.fingerprint == fingerprint);
        if let Some(index) = found {
            let Some(thread) = gates[index].thread.take_if(|thread| thread.is_finished()) else {
                return Ok(false);
            };
            // A panicked thread leaves no steps, which is no result.
            let gate = thread.join().unwrap_or_else(|_| Gate::planned(Vec::<String>::new()));
            if gate.outcome() != RunOutcome::NoResult || !retry(core, ctx.project, (unit, commit), system)? {
                let mark = GateMark::from_gate(&gate, fingerprint.clone());
                record_system_mark(core, ctx.project, &mut store, unit, system, mark)?;
                // The store keeps no mark with no result.
                return Ok(matches!(store.decide(system, &fingerprint), RunDecision::Reuse(_)));
            }
            gates.swap_remove(index);
        }
        let Some(remote) = pick(&self.fleet, system) else {
            ask_for_system(core, ctx.project, unit, system)?;
            return Ok(false);
        };
        withdraw_system_wait(core, ctx.project, unit, system)?;
        let (repo, commit) = (ctx.repo.to_path_buf(), commit.to_owned());
        let thread = spawn_system_gate(remote, repo, unit.to_owned(), commit, steps(system));
        gates.push(Gating {
            system,
            fingerprint,
            thread: Some(thread),
        });
        Ok(false)
    }
}

/// Journals one more try of the gate of `system` for the unit and commit; false when the setting
/// device_loss_retries allows no more (R-064).
fn retry(core: &mut Core, project: &str, (unit, commit): (&str, &str), system: Os) -> Result<bool, CoreError> {
    let name = "device_loss_retries";
    let limit = settings_from_events(core.events_after(0), project)
        .ok()
        .and_then(|settings| settings.get(name))
        .or_else(|| Settings::default_of(name))
        .unwrap_or_default();
    let system = system_name(system);
    let events = core.events_after(0).iter().map(Recorded::event);
    let own = events.filter(|e| e.kind == RETRIED && e.project == project);
    let same = own.filter(|e| e.unit.as_deref() == Some(unit) && e.commit.as_deref() == Some(commit));
    let done = same
        .filter(|e| e.data.as_ref().is_some_and(|data| data["system"] == system))
        .count() as u64;
    if done >= limit {
        return Ok(false);
    }
    let mut event = program_event(project, RETRIED, Some(unit));
    event.commit = Some(commit.to_owned());
    event.data = Some(json!({"system": system, "try": done + 1}));
    core.record(event)?;
    Ok(true)
}

#[cfg(test)]
#[cfg(target_os = "linux")]
mod tests {
    use super::*;
    use crate::remoteclone::tests::{Fixture, LOCAL_SH};
    use std::cell::Cell;
    use std::time::{Duration, Instant};

    #[test]
    fn a_mark_is_recorded_at_once_and_no_result_after_the_retries() -> Result<(), Box<dyn std::error::Error>> {
        let cases = [
            ("true", RunOutcome::Green, 1),
            ("false", RunOutcome::Red, 1),
            ("true once", RunOutcome::Green, 2),
            ("exit 255", RunOutcome::NoResult, 3),
        ];
        for (number, (run, expected, runs)) in cases.into_iter().enumerate() {
            check(number, run, expected, runs)?;
        }
        Ok(())
    }

    fn check(number: usize, run: &str, expected: RunOutcome, runs: u64) -> Result<(), Box<dyn std::error::Error>> {
        // The stand-in loses the connection the first time it is asked to run the step "true once".
        let ssh = format!(
            r#"for last; do :; done; case "$last" in *"true once"*) mkdir "$0.lost" 2>/dev/null && exit 255;; esac; {LOCAL_SH}"#
        );
        let fixture = Fixture::new(&format!("othersystems-{number}"), &ssh);
        let (commit, repo) = (fixture.commit(), fixture.0.join("repo"));
        let mut core = Core::open(&fixture.0.join("j.jsonl"))?;
        let fleet = BTreeMap::from([("dev-a".to_owned(), Arc::new(fixture.remote()))]);
        let mut others = OtherSystems::new(fleet);
        let ctx = ReviewCtx {
            repo: &repo,
            project: "proj-a",
            env_version: "env-1",
            system: Os::Windows,
        };
        let spawned = Cell::new(0);
        let steps = |_| {
            spawned.set(spawned.get() + 1);
            let step = Step {
                name: "s".into(),
                run: run.into(),
                heavy: false,
                timeout_secs: 60,
            };
            vec![(step, false)]
        };
        let required = [Os::Windows, Os::Linux];
        let started = Instant::now();
        let marked = |core: &Core| {
            core.events_after(0)
                .iter()
                .any(|r| r.event().kind == "system_gate_result")
        };
        while !marked(&core) {
            others.ready(&mut core, &ctx, "U-1", &commit, &required, Os::Windows, &steps);
            assert!(started.elapsed() < Duration::from_secs(60), "no mark");
            std::thread::sleep(Duration::from_millis(20));
        }
        let ready = others.ready(&mut core, &ctx, "U-1", &commit, &required, Os::Windows, &steps);
        assert_eq!(ready, expected != RunOutcome::NoResult, "{run}");
        assert_eq!(spawned.get(), runs, "{run}");
        let events = core.events_after(0).iter().map(|recorded| recorded.event());
        let retried = events.clone().filter(|e| e.kind == RETRIED);
        let tries: Vec<_> = retried.map(|e| (e.unit.clone(), e.data.clone())).collect();
        let wanted = (1..runs).map(|n| (Some("U-1".to_owned()), Some(json!({"system": "linux", "try": n}))));
        assert_eq!(tries, wanted.collect::<Vec<_>>(), "{run}");
        let marks: Vec<_> = events.filter(|e| e.kind == "system_gate_result").collect();
        assert_eq!(marks.len(), 1, "{run}");
        let data = marks[0].data.as_ref().ok_or("no data")?;
        assert_eq!(data["system"], "linux");
        assert_eq!(data["mark"]["outcome"], json!(expected), "{run}");
        let fingerprint = Fingerprint::of(&commit, "env-1");
        assert_eq!(data["mark"]["fingerprint"], json!(fingerprint));
        Ok(())
    }
}
