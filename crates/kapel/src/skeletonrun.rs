//! The runs of the Skeleton step: one command in its own gate, and the skeleton checks of the system (R-145, R-110).

use crate::findingsjournal::keeping_output;
use crate::gatejob::{SYSTEM_CHECK, beside};
use crate::knownlint::skeleton_log;
use crate::projectfiles::ProjectFiles;
use kapel_gate::steps::outcome_of;
use kapel_model::outcome::RunOutcome;
use kapel_runs::local::{GateRun, Limiter, Step, run_gate_telling};
use kapel_runs::sandbox::{BuildDir, Sandbox};
use kapel_wire::systemchecks::SystemCheck;
use kapel_wire::unitclone::create_unit_folder;
use std::sync::atomic::{AtomicU64, Ordering};

/// How much of the end of an output a note holds: lines, then characters.
const NOTE: (usize, usize) = (20, 1500);

/// Ends the first line of the note of a step that did not run because the run limiter was busy (R-072).
pub(crate) const LIMITER_BUSY: &str = "no result; the run limiter was busy";

/// The end of the output of a red linter part or a red system check (R-112).
#[derive(Debug, PartialEq, Eq)]
pub struct RedOutput {
    /// The id of the check; `None` for the linter part, which no check id can imitate.
    pub check: Option<String>,
    pub output: String,
}

/// Runs `step` as the only step of a gate on a fresh clone of `tip` in the folder of `unit`; no exit code is no result.
/// The tools the step reports as missing are added to `missing`. A step that is not green also gives a note,
/// and a step that ran to an outcome, with no missing tool, also gives the end of its output (green or red).
pub(crate) fn run_alone(
    files: &ProjectFiles,
    limiter: &Limiter,
    tip: &str,
    unit: String,
    step: Step,
    missing: &mut Vec<String>,
) -> (RunOutcome, Option<String>, Option<String>) {
    let name = step.name.clone();
    let mut busy = false;
    let mut tool_missing = false;
    let (outcome, log, why) = match run_telling(files, limiter, tip, &unit, step) {
        Ok((run, log)) => {
            let unstarted = run.unstarted.into_iter().map(|u| u.text);
            let why: Vec<String> = if run.missing_tools.is_empty() {
                unstarted.collect()
            } else {
                run.missing_tools.iter().map(|t| format!("missing tool {t}")).collect()
            };
            tool_missing = !run.missing_tools.is_empty();
            missing.extend(run.missing_tools);
            busy = run.limiter_busy;
            let exit = run.gate.steps.first().and_then(|step| step.exit);
            (outcome_of(exit), log, why)
        }
        Err(error) => (outcome_of(None), String::new(), vec![error]),
    };
    let word = match outcome {
        _ if busy => LIMITER_BUSY,
        RunOutcome::Green => return (outcome, None, (!tool_missing).then_some(log)),
        RunOutcome::Red => "red",
        _ => "no result",
    };
    // A busy run has no reason of its own, so the fixed text ends the line.
    let why = why.iter().filter(|_| !busy);
    let why: String = why.map(|text| format!("; {}", text.trim_end())).collect();
    let note = format!("{name}: {word}{why}\n{}", end_of(&log));
    let kept = outcome != RunOutcome::NoResult && !busy && !tool_missing;
    (outcome, Some(note), kept.then_some(log))
}

/// The last lines of `log`, within the size of a note.
fn end_of(log: &str) -> String {
    let lines: Vec<&str> = log.trim_end().lines().collect();
    let last = lines[lines.len().saturating_sub(NOTE.0)..].join("\n");
    let skip = last.chars().count().saturating_sub(NOTE.1);
    last.chars().skip(skip).collect()
}

/// [`run_telling`] that gives the outcome and the end of the output of the step.
pub(crate) fn run_logged(
    files: &ProjectFiles,
    limiter: &Limiter,
    tip: &str,
    unit: &str,
    step: Step,
) -> Result<(RunOutcome, String), String> {
    let (run, log) = run_telling(files, limiter, tip, unit, step)?;
    let outcome = outcome_of(run.gate.steps.first().and_then(|step| step.exit));
    Ok((outcome, log))
}

/// Runs `step` on a fresh clone of `tip` and hands back what the gate told and the end of the output of the step.
fn run_telling(
    files: &ProjectFiles,
    limiter: &Limiter,
    tip: &str,
    unit: &str,
    step: Step,
) -> Result<(GateRun, String), String> {
    static NEXT: AtomicU64 = AtomicU64::new(0);
    let number = NEXT.fetch_add(1, Ordering::Relaxed);
    let folder = files.units.join(format!("gate-{unit}-{}-{number}", std::process::id()));
    create_unit_folder(&files.repo, &folder, unit, tip).map_err(|e| e.to_string())?;
    let mut sandbox = Sandbox {
        project: Some(files.file.name.clone()),
        ..crate::wingate::sandbox()
    };
    // The report of a missing tool lies in a build folder; only a cargo project gets one of its own.
    let reports = (!folder.join("Cargo.toml").exists()).then(|| beside(&folder, "reports"));
    if let Some(path) = reports.as_ref().filter(|path| std::fs::create_dir_all(path).is_ok()) {
        sandbox.build = Some(BuildDir {
            var: "KAPEL_BUILD".to_owned(),
            path: path.clone(),
        });
    }
    let name = step.name.clone();
    let steps = keeping_output(vec![step]);
    let run = run_gate_telling(&folder, &steps, limiter, &sandbox, None, None);
    let log = skeleton_log(&name, &folder.join(".git").join("kapel-step-output-0"));
    // A failed removal must not change the result of the run.
    drop(std::fs::remove_dir_all(&folder));
    drop(reports.map(std::fs::remove_dir_all));
    Ok((run, log.unwrap_or_default()))
}

/// Runs every check, each on its own clone of `tip`; gives the ids of those that are red or have no result,
/// and the output of each red one, and adds their notes to `notes`.
pub(crate) fn failed_checks(
    files: &ProjectFiles,
    limiter: &Limiter,
    tip: &str,
    secs: u64,
    checks: &[SystemCheck],
    missing: &mut Vec<String>,
    notes: &mut Vec<String>,
) -> (Vec<String>, Vec<RedOutput>) {
    let mut red = Vec::new();
    let mut green = |(index, check): &(usize, &SystemCheck)| {
        let step = Step {
            name: format!("{SYSTEM_CHECK}{}", check.id),
            run: check.script.clone(),
            heavy: true,
            timeout_secs: secs,
        };
        // The id of a check is free text, so the folder is named by its place.
        let unit = format!("skeleton-check-{index}");
        let (outcome, note, output) = run_alone(files, limiter, tip, unit, step, missing);
        notes.extend(note);
        let id = check.id.clone();
        let output = output.filter(|_| outcome == RunOutcome::Red);
        red.extend(output.map(|output| RedOutput {
            check: Some(id),
            output,
        }));
        outcome == RunOutcome::Green
    };
    let numbered = checks.iter().enumerate();
    let failed = numbered.filter(|check| !green(check));
    let failed = failed.map(|(_, check)| check.id.clone()).collect();
    (failed, red)
}
