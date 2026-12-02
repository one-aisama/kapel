//! The full run on a snapshot of the main branch after merges, run in a thread of the feed (R-078, R-055).

use std::thread::JoinHandle;

use kapel_core::core::Core;
use kapel_model::RunOutcome;
use kapel_runs::local::GateRun;
use kapel_wire::buildloop::Signal;
use kapel_wire::fullrun::{fold, full_run_no_result, snapshot_green, snapshot_red, snapshot_taken};

use crate::feed::FeedParts;
use crate::fullrunjob::{full_steps, reused, spawn_full_run};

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
        let Some(head) = runs.awaiting.last().map(|merge| merge.1.clone()) else {
            return Vec::new();
        };
        if runs.open_red.is_some() || self.no_result.as_ref() == Some(&head) {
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
