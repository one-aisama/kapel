//! A gate run that moves to another device when the run limiter of one is busy (R-072, R-064, R-067).

use std::collections::BTreeMap;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, PoisonError};
use std::time::{Duration, Instant};

use kapel_metrics::settings::Settings;
use kapel_runs::local::{GateRun, Limiter, Step};
use kapel_runs::sandbox::Sandbox;

use crate::busyseen::seen;
use crate::limiterwait::{FIRST_PAUSE, LONGEST_PAUSE, is_busy};
use crate::localos::local_os;
use crate::remoteclone::RemoteRepo;
use crate::retryplace::{LOCAL_DEVICE, SplitRun, device_name, run_split_once};
use crate::suite::unrun;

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

/// `steps` with listed suites expanded through this device's limiter; a busy listing notes only this
/// device busy and gives no steps, as an unexpanded suite must never reach another device.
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

/// [`run_moving`] over the placed device, then `local` (this device, when it can run the gate), then the
/// other fleet devices of this system, each as a split gate of `job`. Listed suites are expanded once
/// here through this device's limiter; while that is busy only this device is noted busy, the fleet
/// devices stay out of the pass (an unexpanded suite never reaches them), `local` runs alone and the
/// listing is tried again after a pause.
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
    let others: Vec<_> = others.collect();
    let mut local = local;
    let mut pause = FIRST_PAUSE;
    let parts = loop {
        if place.is_none() && others.is_empty() {
            break Vec::new();
        }
        if let Some(parts) = listed_parts(job, steps, tools) {
            break parts;
        }
        waited.store(true, Ordering::Release);
        if let Some((_, run)) = local.as_mut() {
            let report = run();
            if !is_busy(&report) {
                return report;
            }
        }
        std::thread::sleep(pause);
        pause = (pause * 2).min(LONGEST_PAUSE);
    };
    let remote = |remote: &Arc<RemoteRepo>| -> Candidate<'_> {
        let remote = Arc::clone(remote);
        let name = device_name(Some(&remote)).to_owned();
        let parts = parts.clone();
        (name, Box::new(move || run_split_once(&remote, job, &parts)))
    };
    let mut all: Vec<Candidate<'_>> = place.map(remote).into_iter().collect();
    all.extend(local);
    all.extend(others.into_iter().map(remote));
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
        let marker = fixture.0.join("listed-once");
        let script = format!(
            "[ -e {0} ] && {{ \"$@\"; exit $?; }}; : > {0}; exit 78",
            marker.display()
        );
        let busy = Limiter {
            prefix: ["sh".to_owned(), "-c".to_owned(), script, "limiter".to_owned()].to_vec(),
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
        assert_eq!(local_ran, 1);
        assert!(marker.exists());
        let (memory, now) = (seen().lock().unwrap_or_else(PoisonError::into_inner), Instant::now());
        assert!(memory.recent(LOCAL_DEVICE, now));
        assert!(!memory.recent("listed-fleet", now));
        Ok(())
    }
}
