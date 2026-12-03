//! A listed suite as gate steps, one per part within the limit of the settings (R-071).

#![allow(dead_code, reason = "the gate of a listed suite calls this in a later unit")]

use std::fs;
use std::path::Path;

use kapel_metrics::settings::Settings;
use kapel_project::localproject::GateStep;
use kapel_runs::local::{Limiter, Step};
use kapel_runs::parts::{Part, TestCost};
use kapel_runs::sandbox::Sandbox;

use crate::runparts::parts_of;
use crate::suitelist::test_names;
use crate::suitetimes::{DURATIONS, estimate, read_times};

/// The steps that run the listed suite of `step` in the gate folder `folder`, split by the times
/// kept in the units folder `units`. A suite that cannot be told gives one step that is never
/// run, so the gate is not green.
pub(crate) fn part_steps(
    step: &GateStep,
    folder: &Path,
    units: &Path,
    settings: &Settings,
    limiter: &Limiter,
    sandbox: &Sandbox,
) -> Vec<Step> {
    let Ok(parts) = parts(step, folder, units, settings, limiter, sandbox) else {
        return vec![Step {
            name: step.name.clone(),
            run: String::new(),
            heavy: false,
            timeout_secs: 0,
        }];
    };
    let count = parts.len();
    let one = |(index, part): (usize, &Part)| Step {
        name: format!("{} part {}/{count}", step.name, index + 1),
        run: timed(&step.run, &part.tests.join(" ")),
        heavy: step.heavy,
        timeout_secs: step.timeout,
    };
    parts.iter().enumerate().map(one).collect()
}

/// The parts of the suite as its list command and the kept times give them.
fn parts(
    step: &GateStep,
    folder: &Path,
    units: &Path,
    settings: &Settings,
    limiter: &Limiter,
    sandbox: &Sandbox,
) -> Result<Vec<Part>, String> {
    let names = test_names(step, folder, limiter, sandbox)?;
    // Only the parts of this gate may feed the times: not what the commit or the list left here.
    let file = folder.join(DURATIONS);
    if fs::remove_file(&file).is_err() && file.symlink_metadata().is_ok() {
        return Err("the old durations file cannot be removed".to_owned());
    }
    let times = read_times(units)?;
    let cost = |name: String| TestCost {
        est_secs: estimate(&times, &name),
        name,
    };
    let costs: Vec<TestCost> = names.into_iter().map(cost).collect();
    parts_of(&costs, settings)
}

/// The script of a part: `run` with the names for `{tests}`; when it ends green, its
/// milliseconds and names are appended to the durations file.
fn timed(run: &str, names: &str) -> String {
    let run = run.replace("{tests}", names);
    // The run has a shell of its own, so its `exit` or `cd` does not reach the lines after it.
    format!(
        "start=$(date +%s%N)\n(\n{run}\n)\ncode=$?\n[ $code = 0 ] || exit $code\n\
         echo \"$(( ($(date +%s%N) - start) / 1000000 )) {names}\" >> {DURATIONS}"
    )
}

#[cfg(all(test, target_os = "linux"))]
mod tests {
    use std::io;

    use kapel_model::RunOutcome;
    use kapel_runs::local::run_gate_report;

    use super::*;
    use crate::suitetimes::fold_durations;
    use crate::testdir::TestDir;

    fn suite(list: &str) -> GateStep {
        GateStep {
            name: "test".to_owned(),
            run: "echo {tests} >> ran".to_owned(),
            list: Some(list.to_owned()),
            heavy: true,
            windows: false,
            timeout: 60,
        }
    }

    #[test]
    fn a_long_suite_runs_in_parts_and_the_next_split_follows_their_times() -> io::Result<()> {
        let folder = TestDir::new("kapel-suite", "split")?;
        fs::write(folder.join(DURATIONS), "90000 a\n")?;
        let mut settings = Settings::default();
        let changed = settings.change("run_part_secs", 20, "owner", "short parts", 1);
        changed.map_err(io::Error::other)?;
        let (limiter, sandbox) = (Limiter::default(), Sandbox::default());
        let step = suite("printf 'a\\nb\\nc\\n'");
        let split = || part_steps(&step, &folder, &folder, &settings, &limiter, &sandbox);
        // Never timed, each test counts ten seconds: two fit a part of twenty.
        let steps = split();
        let names: Vec<&str> = steps.iter().map(|step| step.name.as_str()).collect();
        assert_eq!(names, ["test part 1/2", "test part 2/2"]);
        let gate = run_gate_report(&folder, &steps, &limiter, &sandbox).gate;
        assert_eq!(gate.outcome(), RunOutcome::Green);
        assert_eq!(fs::read_to_string(folder.join("ran"))?, "a b\nc\n");
        assert_eq!(fold_durations(&folder, &folder), Ok(()));
        let next = split();
        assert_eq!(next.len(), 1);
        assert!(next.iter().all(|step| step.run.contains("echo a b c >> ran")));
        Ok(())
    }

    #[test]
    fn a_red_part_leaves_no_duration_and_an_untold_suite_is_not_green() -> io::Result<()> {
        let folder = TestDir::new("kapel-suite", "red")?;
        let (settings, limiter, sandbox) = (Settings::default(), Limiter::default(), Sandbox::default());
        let split = |step: &GateStep| part_steps(step, &folder, &folder, &settings, &limiter, &sandbox);
        let mut red = suite("echo a");
        red.run = "echo {tests}; exit 3".to_owned();
        let gate = run_gate_report(&folder, &split(&red), &limiter, &sandbox).gate;
        assert_eq!(gate.outcome(), RunOutcome::Red);
        assert!(!folder.join(DURATIONS).exists());
        let untold = split(&suite("false"));
        assert_eq!(untold.len(), 1);
        let gate = run_gate_report(&folder, &untold, &limiter, &sandbox).gate;
        assert_ne!(gate.outcome(), RunOutcome::Green);
        Ok(())
    }
}
