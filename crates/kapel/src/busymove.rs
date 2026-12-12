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
use crate::retryplace::{SplitRun, device_name, run_split_once};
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

/// [`run_moving`] over the placed device, then `local` (this device, when it can run the gate), then the
/// other fleet devices of this system, each as a split gate of `job`.
pub(crate) fn run_over(
    (place, fleet): (Option<&Arc<RemoteRepo>>, &BTreeMap<String, Arc<RemoteRepo>>),
    local: Option<Candidate<'_>>,
    (job, steps, tools): (&SplitRun<'_>, &[Step], (&Limiter, &Sandbox)),
    waited: &AtomicBool,
) -> GateRun {
    let remote = |remote: &Arc<RemoteRepo>| -> Candidate<'_> {
        let remote = Arc::clone(remote);
        let name = device_name(Some(&remote)).to_owned();
        (name, Box::new(move || run_split_once(&remote, job, steps, tools)))
    };
    let system = local_os();
    let others = fleet
        .values()
        .filter(|other| other.os == system && place.is_none_or(|placed| placed.device.id != other.device.id));
    let mut all: Vec<Candidate<'_>> = place.map(remote).into_iter().collect();
    all.extend(local);
    all.extend(others.map(remote));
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
}
