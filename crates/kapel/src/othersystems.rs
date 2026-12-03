//! The gate results of the other required systems, recorded as marks of a handed-in commit (R-133, R-068).

use std::collections::BTreeMap;
use std::sync::Arc;
use std::thread::JoinHandle;

use kapel_core::core::{Core, CoreError};
use kapel_device::Os;
use kapel_gate::mark::{Fingerprint, GateMark};
use kapel_gate::results::RunDecision;
use kapel_gate::steps::Gate;
use kapel_runs::local::Step;
use kapel_wire::systemgate::{record_system_mark, system_store};

use crate::remoteclone::RemoteRepo;
use crate::reviews::ReviewCtx;
use crate::systemsgate::{pick, spawn_system_gate};
use crate::systemwait::{ask_for_system, withdraw_system_wait};

/// The gate of one system under one environment key.
struct Gating {
    system: Os,
    fingerprint: Fingerprint,
    /// `None` once the gate ended: one with no result is not run again.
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
    /// key `ctx.env_version`; until then it starts the missing gates, records those that ended,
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
            .iter_mut()
            .find(|gating| gating.system == system && gating.fingerprint == fingerprint);
        if let Some(gating) = found {
            let Some(thread) = gating.thread.take_if(|thread| thread.is_finished()) else {
                return Ok(false);
            };
            // A panicked thread leaves no steps, which is no result.
            let gate = thread.join().unwrap_or_else(|_| Gate::planned(Vec::<String>::new()));
            let mark = GateMark::from_gate(&gate, fingerprint.clone());
            record_system_mark(core, ctx.project, &mut store, unit, system, mark)?;
            // The store keeps no mark with no result.
            return Ok(matches!(store.decide(system, &fingerprint), RunDecision::Reuse(_)));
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

#[cfg(test)]
#[cfg(target_os = "linux")]
mod tests {
    use super::*;
    use crate::remoteclone::tests::{Fixture, LOCAL_SH};
    use kapel_model::RunOutcome;
    use serde_json::json;
    use std::time::{Duration, Instant};

    #[test]
    fn a_green_mark_is_recorded_and_ready_turns_true() -> Result<(), Box<dyn std::error::Error>> {
        let fixture = Fixture::new("othersystems", LOCAL_SH);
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
        let steps = |_| {
            let step = Step {
                name: "s".into(),
                run: "true".into(),
                heavy: false,
                timeout_secs: 60,
            };
            vec![(step, false)]
        };
        let required = [Os::Windows, Os::Linux];
        let mut ready = || others.ready(&mut core, &ctx, "U-1", &commit, &required, Os::Windows, &steps);
        assert!(!ready());
        let started = Instant::now();
        while !ready() {
            assert!(started.elapsed() < Duration::from_secs(60), "no mark");
            std::thread::sleep(Duration::from_millis(20));
        }
        assert!(ready());
        let events = core.events_after(0).iter().map(|recorded| recorded.event());
        let marks: Vec<_> = events.filter(|e| e.kind == "system_gate_result").collect();
        assert_eq!(marks.len(), 1);
        let data = marks[0].data.as_ref().ok_or("no data")?;
        assert_eq!(data["system"], "linux");
        assert_eq!(data["mark"]["outcome"], json!(RunOutcome::Green));
        let fingerprint = Fingerprint::of(&commit, "env-1");
        assert_eq!(data["mark"]["fingerprint"], json!(fingerprint));
        Ok(())
    }
}
