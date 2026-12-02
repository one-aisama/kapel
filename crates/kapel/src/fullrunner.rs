//! The full run on a snapshot of the main branch after merges, run in a thread of the feed (R-078, R-055).

use std::thread::JoinHandle;

use kapel_core::core::Core;
use kapel_journal::Event;
use kapel_merge::bisect::{BisectError, Guilty};
use kapel_model::RunOutcome;
use kapel_runs::local::GateRun;
use kapel_wire::buildloop::Signal;
use kapel_wire::fullrun::{FullRuns, fold, full_run_no_result, snapshot_green, snapshot_red, snapshot_taken};
use serde_json::json;

use crate::feed::{FeedParts, program_event};
use crate::fullrunjob::{full_steps, reused, spawn_full_run};
use crate::redbisect::spawn_bisect;

/// A snapshot whose full run is going.
struct Going {
    number: u64,
    head: String,
    units: Vec<String>,
    thread: JoinHandle<GateRun>,
}

/// Runs one full run at a time on the snapshot of all units merged since the last one.
#[derive(Default)]
pub struct FullRunner {
    going: Option<Going>,
    /// The head of the snapshot that gave no result: it is not tried again until a further merge.
    no_result: Option<String>,
    /// The number of the open red that was tried: only a restart tries it again.
    tried: Option<u64>,
    bisecting: Option<JoinHandle<Result<Guilty, BisectError>>>,
}

impl FullRunner {
    /// Ends a finished full run, or else takes a snapshot and starts its run; the signals come only
    /// after their events are written.
    pub fn advance(&mut self, core: &mut Core, parts: &FeedParts) -> Vec<Signal> {
        if let Some(going) = self.going.take() {
            if !going.thread.is_finished() {
                self.going = Some(going);
                return Vec::new();
            }
            return self.finish(core, going);
        }
        let runs = fold(core, &parts.project.name);
        if runs.open_red.is_some() {
            self.red(core, parts, &runs);
            return Vec::new();
        }
        let Some(head) = runs.awaiting.last().map(|merge| merge.1.clone()) else {
            return Vec::new();
        };
        if self.no_result.as_ref() == Some(&head) {
            return Vec::new();
        }
        let units: Vec<String> = runs.awaiting.into_iter().map(|merge| merge.0).collect();
        let steps = full_steps(&parts.project, &parts.plan, &units, core.events_after(0));
        let commands: Vec<String> = steps.iter().map(|step| step.run.clone()).collect();
        let reuse = reused(core.events_after(0), &head, &parts.project.env_version, &commands);
        let Ok(number) = snapshot_taken(core, &head, &units) else {
            return Vec::new();
        };
        if reuse {
            return green(core, number, &head, units, true);
        }
        let folder = parts.units.join(format!("full-{number}-{}", std::process::id()));
        let (repo, limiter) = (parts.repo.clone(), parts.limiter.clone());
        let thread = spawn_full_run(repo, folder, head.clone(), steps, limiter, parts.project.name.clone());
        self.going = Some(Going {
            number,
            head,
            units,
            thread,
        });
        Vec::new()
    }

    /// Bisects the open red and records the guilty unit. A failed bisection is journaled and printed.
    /// The red stays open in both cases, so the merge queue stays stopped.
    fn red(&mut self, core: &mut Core, parts: &FeedParts, runs: &FullRuns) {
        let data = runs.open_red.as_ref().and_then(|red| red.data.as_ref());
        let number = data.and_then(|data| data["number"].as_u64()).unwrap_or_default();
        if let Some(thread) = self.bisecting.take() {
            if !thread.is_finished() {
                self.bisecting = Some(thread);
                return;
            }
            let found = thread.join().map_err(|_| "the bisect thread panicked".to_owned());
            match found.and_then(|found| found.map_err(|error| format!("{error:?}"))) {
                Ok(Guilty {
                    unit, change, probes, ..
                }) => {
                    let data = json!({"snapshot": number, "unit": unit, "commit": change, "probes": probes});
                    record(core, program_event(parts, "snapshot_bisected", &unit, data));
                }
                Err(why) => {
                    eprintln!("kapel: snapshot {number} stays red, its bisection failed: {why}");
                    let data = json!({"snapshot": number, "reason": why});
                    let mut event = program_event(parts, "snapshot_bisect_failed", "", data);
                    event.unit = None;
                    record(core, event);
                }
            }
        } else if self.tried != Some(number) {
            self.tried = Some(number);
            let folder = parts.units.join(format!("bisect-{number}-{}", std::process::id()));
            self.bisecting = Some(spawn_bisect(
                parts.repo.clone(),
                folder,
                &runs.since_green,
                &parts.project,
                &parts.plan,
                core.events_after(0),
                &parts.limiter,
            ));
        }
    }

    fn finish(&mut self, core: &mut Core, going: Going) -> Vec<Signal> {
        let Going {
            number,
            head,
            units,
            thread,
        } = going;
        let outcome = thread.join().map_or(RunOutcome::NoResult, |run| run.gate.outcome());
        let written = match outcome {
            RunOutcome::Green => return green(core, number, &head, units, false),
            RunOutcome::Red => snapshot_red(core, number, &head, &units),
            RunOutcome::NoResult => full_run_no_result(core, number, &head, &units),
        };
        if let Err(error) = written {
            eprintln!("kapel: an event is not recorded: {error}");
        }
        if outcome == RunOutcome::NoResult {
            self.no_result = Some(head);
        }
        Vec::new()
    }
}

/// Marks the snapshot green; each of its units then gets its green full run.
fn green(core: &mut Core, number: u64, head: &str, units: Vec<String>, reused: bool) -> Vec<Signal> {
    if let Err(error) = snapshot_green(core, number, head, &units, reused) {
        eprintln!("kapel: an event is not recorded: {error}");
        return Vec::new();
    }
    units
        .into_iter()
        .map(|unit| Signal::FullRun { unit, green: true })
        .collect()
}

/// Records an event; a failed write is only printed, the fault stays set in the core.
fn record(core: &mut Core, event: Event) {
    if let Err(error) = core.record(event) {
        eprintln!("kapel: an event is not recorded: {error}");
    }
}

#[cfg(all(test, target_os = "linux"))]
mod tests {
    use super::*;
    use crate::host::Host;
    use crate::mergejob::tests::Temp;
    use kapel_journal::state::STATUS_KIND;
    use std::sync::Arc;
    use std::time::{Duration, Instant};

    type Outcome = Result<(), Box<dyn std::error::Error>>;

    const PROJECT: &str = r#"
        name = "demo"
        plan = "plan.toml"
        requirements = "requirements.md"
        main_branch = "main"
        units_folder = "units"
        required_systems = ["linux"]
        env_version = "1"
        gate = [{ name = "shared", run = "test -f shared", timeout = 60 }]
        roles = { executor = { model = "a", effort = "medium" }, reviewer = { model = "b", effort = "high" } }
    "#;

    #[test]
    fn an_open_red_is_bisected_and_the_guilty_unit_is_recorded() -> Outcome {
        let temp = Temp::forked("fullred-found", "unit.rs")?;
        let old = temp.git(&["rev-parse", "main"])?;
        temp.git(&["merge", "--no-ff", "-q", "-m", "Merge U-1", "unit/U-1"])?;
        let head = temp.git(&["rev-parse", "main"])?;
        let plan = "wave = 1\n[[unit]]\nid = \"U-1\"\nitem = \"P-1\"\ntitle = \"t\"\nfiles = []\nsize = 1\nwhat = \"w\"\ncheck = \"test ! -f unit.rs\"";
        let parts = FeedParts {
            repo: temp.0.join("repo"),
            units: temp.0.join("units"),
            project: kapel_project::localproject::parse_project(PROJECT)?,
            plan: kapel_plan::parse_plan(plan).map_err(|error| format!("{error:?}"))?,
            host: Arc::new(Host::new()?),
            limiter: toml::from_str("")?,
            assumed: None,
        };
        let mut core = Core::open(&temp.0.join("journal.jsonl"))?;
        let moved = json!({"units": ["U-1"], "old": old, "new": head});
        record(&mut core, program_event(&parts, "main_move_started", "U-1", moved));
        let merged = json!({"status": kapel_model::UnitStatus::Merged});
        record(&mut core, program_event(&parts, STATUS_KIND, "U-1", merged));
        snapshot_red(&mut core, 1, &head, &["U-1".to_owned()])?;
        let mut runner = FullRunner::default();
        let deadline = Instant::now() + Duration::from_secs(60);
        let bisected = loop {
            assert!(runner.advance(&mut core, &parts).is_empty());
            let mut events = core.events_after(0).iter().map(|r| r.event());
            if let Some(event) = events.find(|event| event.kind == "snapshot_bisected") {
                break event.clone();
            }
            assert!(Instant::now() < deadline, "no snapshot_bisected");
            std::thread::sleep(Duration::from_millis(10));
        };
        assert_eq!(bisected.unit.as_deref(), Some("U-1"));
        let expected = json!({"snapshot": 1, "unit": "U-1", "commit": head, "probes": 1});
        assert_eq!(bisected.data, Some(expected));
        Ok(())
    }
}
