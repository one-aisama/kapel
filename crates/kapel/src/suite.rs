//! A listed suite as gate steps, one per part within the limit of the settings (R-071).

use std::fs;
use std::path::Path;
use std::sync::atomic::AtomicBool;

use kapel_gate::steps::Gate;
use kapel_journal::Recorded;
use kapel_metrics::settings::Settings;
use kapel_project::localproject::{GateStep, LocalProject};
use kapel_runs::local::{GateRun, Limiter, Step, run_gate_report};
use kapel_runs::parts::{Part, TestCost};
use kapel_runs::sandbox::Sandbox;
use kapel_wire::settingslog::settings_from_events;

use crate::limiterwait::wait_while_busy;
use crate::runparts::parts_of;
use crate::suitelist::test_names;
use crate::suitetimes::{DURATIONS, estimate, fold_durations, read_times};

/// The listed suites of a project and the settings that limit their parts; none by default.
#[derive(Clone, Default)]
pub struct Suites {
    listed: Vec<GateStep>,
    settings: Settings,
}

impl Suites {
    pub(crate) fn of(project: &LocalProject, events: &[Recorded]) -> Self {
        let listed = project.gate.iter().filter(|step| step.list.is_some());
        Self {
            listed: listed.cloned().collect(),
            settings: settings_from_events(events, &project.name).unwrap_or_default(),
        }
    }

    /// `steps` with each listed suite among them replaced by its parts, told in the clone `folder`.
    /// `busy` is set when the limiter was too busy to run a list command.
    pub(crate) fn expand(
        &self,
        steps: Vec<Step>,
        folder: &Path,
        units: &Path,
        limiter: &Limiter,
        sandbox: &Sandbox,
        busy: &mut bool,
    ) -> Vec<Step> {
        let expanded = steps.into_iter().flat_map(|step| {
            let same = |suite: &&GateStep| suite.name == step.name && suite.run == step.run;
            match self.listed.iter().find(same) {
                Some(suite) => part_steps(suite, folder, units, &self.settings, limiter, sandbox, busy),
                None => vec![step],
            }
        });
        expanded.collect()
    }

    /// [`Self::expand`] with the test names of each listed suite told by `names`, so a device other
    /// than this one can list them.
    pub(crate) fn expand_listed(
        &self,
        steps: Vec<Step>,
        folder: &Path,
        units: &Path,
        names: &mut dyn FnMut(&GateStep) -> Result<Vec<String>, String>,
    ) -> Vec<Step> {
        let expanded = steps.into_iter().flat_map(|step| {
            let same = |suite: &&GateStep| suite.name == step.name && suite.run == step.run;
            match self.listed.iter().find(same) {
                Some(suite) => split_steps(suite, names(suite), folder, units, &self.settings),
                None => vec![step],
            }
        });
        expanded.collect()
    }

    /// The run of the merge gate and the full run: `steps` expanded in the clone `folder` and run,
    /// waiting out a busy limiter; the times are kept in the units folder that holds the clone.
    pub(crate) fn run_waiting(
        &self,
        folder: &Path,
        steps: &[Step],
        limiter: &Limiter,
        sandbox: &Sandbox,
        waited: &AtomicBool,
    ) -> GateRun {
        let units = folder.parent().unwrap_or(folder);
        let mut told = None;
        // A list command goes through the limiter too, so a busy listing is waited out as well.
        let run = || {
            if told.is_none() {
                let mut busy = false;
                let expanded = self.expand(steps.to_vec(), folder, units, limiter, sandbox, &mut busy);
                if busy {
                    return unrun(steps, true);
                }
                told = Some(expanded);
            }
            run_gate_report(folder, told.as_deref().unwrap_or_default(), limiter, sandbox)
        };
        let run = wait_while_busy(run, std::thread::sleep, waited);
        self.keep_times(folder, units);
        run
    }

    /// One run of `steps` in `folder` with no waiting: a busy limiter gives a busy report.
    pub(crate) fn run_once(&self, folder: &Path, steps: &[Step], limiter: &Limiter, sandbox: &Sandbox) -> GateRun {
        let units = folder.parent().unwrap_or(folder);
        let mut busy = false;
        let expanded = self.expand(steps.to_vec(), folder, units, limiter, sandbox, &mut busy);
        if busy {
            return unrun(steps, true);
        }
        let run = run_gate_report(folder, &expanded, limiter, sandbox);
        self.keep_times(folder, units);
        run
    }

    /// Keeps the times of the parts that ran in `folder`; a failure does not change the gate.
    pub(crate) fn keep_times(&self, folder: &Path, units: &Path) {
        if self.listed.is_empty() {
            return;
        }
        if let Err(error) = fold_durations(folder, units) {
            eprintln!("kapel: the times of the suite parts are not kept: {error}");
        }
    }
}

/// A gate of which no step ran, which is no result; `limiter_busy` makes it a wait (R-072).
pub(crate) fn unrun(steps: &[Step], limiter_busy: bool) -> GateRun {
    GateRun {
        gate: Gate::planned(steps.iter().map(|step| step.name.as_str())),
        prepare_output: None,
        crashed: Vec::new(),
        limiter_busy,
        unstarted: Vec::new(),
        missing_tools: Vec::new(),
        missing_steps: Vec::new(),
    }
}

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
    busy: &mut bool,
) -> Vec<Step> {
    let names = test_names(step, folder, limiter, sandbox, busy);
    split_steps(step, names, folder, units, settings)
}

/// [`part_steps`] for the test names `names` already told.
pub(crate) fn split_steps(
    step: &GateStep,
    names: Result<Vec<String>, String>,
    folder: &Path,
    units: &Path,
    settings: &Settings,
) -> Vec<Step> {
    let Ok(parts) = parts(names, folder, units, settings) else {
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
    names: Result<Vec<String>, String>,
    folder: &Path,
    units: &Path,
    settings: &Settings,
) -> Result<Vec<Part>, String> {
    // Only the parts of this gate may feed the times: not what the commit or the list left here.
    let file = folder.join(DURATIONS);
    if fs::remove_file(&file).is_err() && file.symlink_metadata().is_ok() {
        return Err("the old durations file cannot be removed".to_owned());
    }
    let times = read_times(units)?;
    let names = names?;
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

    use kapel_core::core::Core;
    use kapel_model::RunOutcome;
    use kapel_project::localproject::parse_project;
    use kapel_runs::local::run_gate_report;
    use kapel_wire::settingslog::change_setting;

    use super::*;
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
        let split = || part_steps(&step, &folder, &folder, &settings, &limiter, &sandbox, &mut false);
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
        let split = |step: &GateStep| part_steps(step, &folder, &folder, &settings, &limiter, &sandbox, &mut false);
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

    #[test]
    fn the_part_limit_journaled_for_the_project_splits_its_suite() -> Result<(), Box<dyn std::error::Error>> {
        let folder = TestDir::new("kapel-suite", "journaled")?;
        let project = parse_project(
            r#"
            name = "demo"
            plan = "plan.toml"
            requirements = "requirements.md"
            main_branch = "main"
            units_folder = "units"
            required_systems = ["linux"]
            env_version = "1"
            roles = { executor = { model = "a", effort = "medium" }, reviewer = { model = "b", effort = "high" } }
            [[gate]]
            name = "test"
            run = "echo {tests}"
            list = "printf 'a\\nb\\n'"
            heavy = true
            timeout = 30
        "#,
        )?;
        let mut core = Core::open(&folder.join("journal.jsonl"))?;
        let steps: Vec<Step> = vec![Step {
            name: "test".to_owned(),
            run: "echo {tests}".to_owned(),
            heavy: true,
            timeout_secs: 30,
        }];
        let (limiter, sandbox) = (Limiter::default(), Sandbox::default());
        let names = |core: &Core| {
            let suites = Suites::of(&project, core.events_after(0));
            let expanded = suites.expand(steps.clone(), &folder, &folder, &limiter, &sandbox, &mut false);
            expanded.into_iter().map(|step| step.name).collect::<Vec<_>>()
        };
        let mut settings = Settings::default();
        // A limit set for another project leaves this one at the default.
        change_setting(
            &mut core,
            &mut settings.clone(),
            "other",
            "run_part_secs",
            10,
            "owner",
            "short",
            1,
        )?;
        assert_eq!(names(&core), ["test part 1/1"]);
        change_setting(
            &mut core,
            &mut settings,
            "demo",
            "run_part_secs",
            10,
            "owner",
            "short",
            2,
        )?;
        assert_eq!(names(&core), ["test part 1/2", "test part 2/2"]);
        Ok(())
    }
}
