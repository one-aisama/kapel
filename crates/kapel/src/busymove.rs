//! A gate run that moves to another device when the run limiter of one is busy (R-072, R-064, R-067).

use std::collections::BTreeMap;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, PoisonError};
use std::time::{Duration, Instant};

use kapel_device::Os;
use kapel_metrics::settings::Settings;
use kapel_project::localproject::GateStep;
use kapel_runs::local::{GateRun, Limiter, Step};
use kapel_runs::sandbox::Sandbox;

use crate::busyseen::seen;
use crate::limiterwait::{FIRST_PAUSE, LONGEST_PAUSE, is_busy};
use crate::localos::local_os;
use crate::remoteclone::RemoteRepo;
use crate::retryplace::{LOCAL_DEVICE, SplitRun, device_name, run_split_once};
use crate::suite::unrun;
use crate::suitelist::clean_names;
use crate::systemsgate::remote_text;

/// A device name and a closure that runs the gate once on it with no waiting.
pub(crate) type Candidate<'a> = (String, Box<dyn FnMut() -> GateRun + 'a>);

/// Runs the gate on the candidates, those remembered as busy last, and returns the first report that is
/// not busy. A busy answer is noted and the next candidate runs at once; when all were busy in a pass
/// the pause grows from [`FIRST_PAUSE`] to [`LONGEST_PAUSE`] and the pass starts again. A busy limiter
/// has no give-up. The first busy answer sets `waited`.
pub(crate) fn run_moving(
    first: Candidate<'_>,
    rest: Vec<Candidate<'_>>,
    mut sleep: impl FnMut(Duration),
    waited: &AtomicBool,
) -> GateRun {
    let secs = Settings::default_of("busy_device_memory_secs").unwrap_or_default();
    let keep = Duration::from_secs(secs);
    let mut all = rest;
    all.insert(0, first);
    let mut pause = FIRST_PAUSE;
    loop {
        let now = Instant::now();
        let memory = seen().lock().unwrap_or_else(PoisonError::into_inner);
        all.sort_by_key(|(device, _)| memory.recent(device, now));
        drop(memory);
        for (device, run) in &mut all {
            let report = run();
            if !is_busy(&report) {
                return report;
            }
            waited.store(true, Ordering::Release);
            let mut memory = seen().lock().unwrap_or_else(PoisonError::into_inner);
            memory.note(device, Instant::now(), keep);
        }
        sleep(pause);
        pause = (pause * 2).min(LONGEST_PAUSE);
    }
}

/// `steps` with listed suites expanded through this device's limiter; `None` when that is busy, and
/// then only this device is noted busy.
fn listed_parts(job: &SplitRun<'_>, steps: &[Step], (limiter, sandbox): (&Limiter, &Sandbox)) -> Option<Vec<Step>> {
    let units = job.folder.parent().unwrap_or(job.folder);
    let mut busy = false;
    let listed = job
        .suites
        .expand(steps.to_vec(), job.folder, units, limiter, sandbox, &mut busy);
    if !busy {
        return Some(listed);
    }
    let keep = Duration::from_secs(Settings::default_of("busy_device_memory_secs").unwrap_or_default());
    let mut memory = seen().lock().unwrap_or_else(PoisonError::into_inner);
    memory.note(LOCAL_DEVICE, Instant::now(), keep);
    None
}

/// `steps` with listed suites expanded from the test names that the list command printed on `remote`
/// itself; `None` when a list there did not give names.
fn remote_parts(job: &SplitRun<'_>, steps: &[Step], remote: &RemoteRepo) -> Option<Vec<Step>> {
    let units = job.folder.parent().unwrap_or(job.folder);
    let mut failed = false;
    let mut names = |suite: &GateStep| {
        let command = suite.list.as_deref().ok_or("the step has no list command")?;
        let run = if remote.os == Os::Windows {
            format!("{command} 2>nul")
        } else {
            format!("(\n{command}\n) 2>/dev/null")
        };
        let list = Step {
            name: format!("{} list", suite.name),
            run,
            heavy: true,
            timeout_secs: suite.timeout,
        };
        let text = remote_text(remote, job.repo, job.unit, job.commit, &list)
            .ok_or_else(|| "the list command did not run green on the device".to_owned());
        let names = text.and_then(|text| clean_names(&text));
        failed |= names.is_err();
        names
    };
    let parts = job.suites.expand_listed(steps.to_vec(), job.folder, units, &mut names);
    (!failed).then_some(parts)
}

/// [`run_moving`] over the placed device, then `local` (this device, when it can run the gate), then the
/// other fleet devices of this system, each as a split gate of `job`. Listed suites are expanded once
/// through this device's limiter; when that is busy only this device is noted busy and the list is
/// made on the fleet devices themselves, a device whose list fails being left out.
pub(crate) fn run_over(
    (place, fleet): (Option<&Arc<RemoteRepo>>, &BTreeMap<String, Arc<RemoteRepo>>),
    local: Option<Candidate<'_>>,
    (job, steps, tools): (&SplitRun<'_>, &[Step], (&Limiter, &Sandbox)),
    waited: &AtomicBool,
) -> GateRun {
    let system = local_os();
    let others = fleet
        .values()
        .filter(|other| other.os == system && place.is_none_or(|placed| placed.device.id != other.device.id));
    let devices: Vec<&Arc<RemoteRepo>> = place.into_iter().chain(others).collect();
    let here = if devices.is_empty() {
        None
    } else {
        listed_parts(job, steps, tools)
    };
    let mut told: Option<Vec<Step>> = None;
    let (mut first, mut rest): (Vec<Candidate<'_>>, Vec<Candidate<'_>>) = (Vec::new(), Vec::new());
    for (index, device) in devices.into_iter().enumerate() {
        let parts = match here.as_ref().or(told.as_ref()) {
            Some(parts) => parts.clone(),
            None => match remote_parts(job, steps, device) {
                Some(parts) => told.insert(parts).clone(),
                None => continue,
            },
        };
        let remote = Arc::clone(device);
        let name = device_name(Some(&remote)).to_owned();
        let candidate: Candidate<'_> = (name, Box::new(move || run_split_once(&remote, job, &parts)));
        if index == 0 && place.is_some() {
            first.push(candidate);
        } else {
            rest.push(candidate);
        }
    }
    let mut all = first;
    all.extend(local);
    all.extend(rest);
    if all.is_empty() {
        return unrun(steps, false);
    }
    let first = all.remove(0);
    run_moving(first, all, std::thread::sleep, waited)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn report(busy: bool) -> GateRun {
        GateRun {
            limiter_busy: busy,
            ..unrun(&[], false)
        }
    }

    fn candidate<'a>(name: &str, answers: &'a mut Vec<bool>, ran: &'a mut u32) -> Candidate<'a> {
        let run = move || {
            *ran += 1;
            report(answers.remove(0))
        };
        (name.to_owned(), Box::new(run))
    }

    #[test]
    fn a_busy_first_candidate_runs_once_and_the_second_green_one_is_returned_at_once() {
        let (mut first_ran, mut second_ran, mut pauses) = (0, 0, Vec::new());
        let waited = AtomicBool::new(false);
        let (mut busy, mut green) = (vec![true], vec![false]);
        let first = candidate("moving-first", &mut busy, &mut first_ran);
        let second = candidate("moving-second", &mut green, &mut second_ran);
        let run = run_moving(first, vec![second], |pause| pauses.push(pause), &waited);
        assert!(!run.limiter_busy && run.gate.steps.is_empty());
        assert_eq!((first_ran, second_ran), (1, 1));
        assert!(pauses.is_empty());
        assert!(
            waited.load(Ordering::Acquire),
            "the waited flag is set on the first busy answer"
        );
    }

    #[test]
    fn all_busy_for_two_passes_then_green_pauses_twice_with_doubling() {
        let (mut first_ran, mut second_ran, mut pauses) = (0, 0, Vec::new());
        let (mut one, mut two) = (vec![true, true, false], vec![true, true]);
        let first = candidate("passes-first", &mut one, &mut first_ran);
        let second = candidate("passes-second", &mut two, &mut second_ran);
        let run = run_moving(first, vec![second], |pause| pauses.push(pause), &AtomicBool::new(false));
        assert!(!run.limiter_busy);
        assert_eq!((first_ran, second_ran), (3, 2));
        assert_eq!(pauses, [FIRST_PAUSE, FIRST_PAUSE * 2]);
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn a_busy_listing_here_moves_the_run_to_the_fleet_device_and_notes_only_this_device()
    -> Result<(), Box<dyn std::error::Error>> {
        use crate::remoteclone::tests::{Fixture, LOCAL_SH};
        use crate::suite::Suites;
        use kapel_core::core::Core;
        use kapel_device::DeviceId;
        use kapel_project::localproject::parse_project;
        let fixture = Fixture::new("busymove-listed", LOCAL_SH);
        let (commit, repo) = (fixture.commit(), fixture.0.join("repo"));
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
            run = "case '{tests}' in *tests*) exit 9;; esac; echo {tests}"
            list = "printf 'a\\nb\\n'"
            heavy = true
            timeout = 30
        "#,
        )?;
        let core = Core::open(&fixture.0.join("journal.jsonl"))?;
        let suites = Suites::of(&project, core.events_after(0));
        let job = SplitRun {
            repo: &repo,
            folder: &repo,
            unit: "U-1",
            commit: &commit,
            suites: &suites,
            judge: None,
        };
        let step = Step {
            name: "test".to_owned(),
            run: "case '{tests}' in *tests*) exit 9;; esac; echo {tests}".to_owned(),
            heavy: true,
            timeout_secs: 30,
        };
        let mut remote = fixture.remote();
        remote.device.id = DeviceId::new("listed-fleet").map_err(|error| format!("{error:?}"))?;
        let fleet = BTreeMap::from([("listed-fleet".to_owned(), Arc::new(remote))]);
        let busy = Limiter {
            prefix: ["sh".to_owned(), "-c".to_owned(), "exit 78".to_owned()].to_vec(),
            ..Limiter::default()
        };
        let mut local_ran = 0;
        let local: Candidate<'_> = (
            LOCAL_DEVICE.to_owned(),
            Box::new(|| {
                local_ran += 1;
                report(true)
            }),
        );
        let sandbox = Sandbox::default();
        let steps = std::slice::from_ref(&step);
        let waited = AtomicBool::new(false);
        let run = run_over((None, &fleet), Some(local), (&job, steps, (&busy, &sandbox)), &waited);
        assert!(!run.limiter_busy);
        assert_eq!(run.gate.outcome(), kapel_model::RunOutcome::Green);
        assert_eq!(local_ran, 0);
        let (memory, now) = (seen().lock().unwrap_or_else(PoisonError::into_inner), Instant::now());
        assert!(memory.recent(LOCAL_DEVICE, now));
        assert!(!memory.recent("listed-fleet", now));
        Ok(())
    }
}
