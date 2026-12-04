//! The runs of the Skeleton step: one command in its own gate, and the skeleton checks of the system (R-145, R-110).

use crate::gatejob::{SYSTEM_CHECK, spawn_gate};
use crate::projectfiles::ProjectFiles;
use kapel_gate::steps::outcome_of;
use kapel_model::outcome::RunOutcome;
use kapel_runs::local::{Limiter, Step};
use kapel_wire::systemchecks::SystemCheck;

/// Runs `step` as the only step of a gate on a fresh clone of `tip` in the folder of `unit`; no exit code is no result.
pub(crate) fn run_alone(files: &ProjectFiles, limiter: &Limiter, tip: &str, unit: String, step: Step) -> RunOutcome {
    let thread = spawn_gate(
        files.repo.clone(),
        files.units.clone(),
        unit,
        tip.to_owned(),
        vec![step],
        limiter.clone(),
        files.file.name.clone(),
        Default::default(),
    );
    let exit = thread
        .join()
        .ok()
        .and_then(|run| run.gate.steps.first().and_then(|step| step.exit));
    outcome_of(exit)
}

/// Runs every check, each on its own clone of `tip`; gives the ids of those that are red or have no result.
pub(crate) fn failed_checks(
    files: &ProjectFiles,
    limiter: &Limiter,
    tip: &str,
    secs: u64,
    checks: &[SystemCheck],
) -> Vec<String> {
    let green = |(index, check): &(usize, &SystemCheck)| {
        let step = Step {
            name: format!("{SYSTEM_CHECK}{}", check.id),
            run: check.script.clone(),
            heavy: true,
            timeout_secs: secs,
        };
        // The id of a check is free text, so the folder is named by its place.
        let unit = format!("skeleton-check-{index}");
        run_alone(files, limiter, tip, unit, step) == RunOutcome::Green
    };
    let numbered = checks.iter().enumerate();
    let failed = numbered.filter(|check| !green(check));
    failed.map(|(_, check)| check.id.clone()).collect()
}
