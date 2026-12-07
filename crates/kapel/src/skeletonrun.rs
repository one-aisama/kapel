//! The runs of the Skeleton step: one command in its own gate, and the skeleton checks of the system (R-145, R-110).

use crate::findingsjournal::keeping_output;
use crate::gatejob::{SYSTEM_CHECK, spawn_gate};
use crate::projectfiles::ProjectFiles;
use crate::stepoutput::tail;
use kapel_gate::steps::outcome_of;
use kapel_model::outcome::RunOutcome;
use kapel_runs::local::{Limiter, Step, run_gate_telling};
use kapel_runs::sandbox::Sandbox;
use kapel_wire::systemchecks::SystemCheck;
use kapel_wire::unitclone::create_unit_folder;

/// Runs `step` as the only step of a gate on a fresh clone of `tip` in the folder of `unit`; no exit code is no result.
/// The tools the step reports as missing are added to `missing`.
pub(crate) fn run_alone(
    files: &ProjectFiles,
    limiter: &Limiter,
    tip: &str,
    unit: String,
    step: Step,
    missing: &mut Vec<String>,
) -> RunOutcome {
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
    let exit = thread.join().ok().and_then(|run| {
        missing.extend(run.missing_tools);
        run.gate.steps.first().and_then(|step| step.exit)
    });
    outcome_of(exit)
}

/// [`run_alone`] that also hands back the whole output of the step.
pub(crate) fn run_logged(
    files: &ProjectFiles,
    limiter: &Limiter,
    tip: &str,
    unit: &str,
    step: Step,
) -> Result<(RunOutcome, String), String> {
    let folder = files.units.join(format!("gate-{unit}-{}", std::process::id()));
    create_unit_folder(&files.repo, &folder, unit, tip).map_err(|e| e.to_string())?;
    let sandbox = Sandbox {
        project: Some(files.file.name.clone()),
        ..crate::wingate::sandbox()
    };
    let steps = keeping_output(vec![step]);
    let run = run_gate_telling(&folder, &steps, limiter, &sandbox, None, None);
    let log = tail(&folder.join(".git").join("kapel-step-output-0"), u64::MAX);
    // A failed removal must not change the result of the run.
    drop(std::fs::remove_dir_all(&folder));
    let outcome = outcome_of(run.gate.steps.first().and_then(|step| step.exit));
    Ok((outcome, log.unwrap_or_default()))
}

/// Runs every check, each on its own clone of `tip`; gives the ids of those that are red or have no result.
pub(crate) fn failed_checks(
    files: &ProjectFiles,
    limiter: &Limiter,
    tip: &str,
    secs: u64,
    checks: &[SystemCheck],
    missing: &mut Vec<String>,
) -> Vec<String> {
    let mut green = |(index, check): &(usize, &SystemCheck)| {
        let step = Step {
            name: format!("{SYSTEM_CHECK}{}", check.id),
            run: check.script.clone(),
            heavy: true,
            timeout_secs: secs,
        };
        // The id of a check is free text, so the folder is named by its place.
        let unit = format!("skeleton-check-{index}");
        run_alone(files, limiter, tip, unit, step, missing) == RunOutcome::Green
    };
    let numbered = checks.iter().enumerate();
    let failed = numbered.filter(|check| !green(check));
    failed.map(|(_, check)| check.id.clone()).collect()
}
