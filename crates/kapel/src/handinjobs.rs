//! Hand-in reads run off the core's turn, one at a time per device (R-010, R-058).

use std::collections::{HashMap, VecDeque};

use kapel_wire::unitclone::HandInRead;

use crate::offturn::Pending;

/// What one hand-in read gives.
type Outcome = Result<HandInRead, String>;

/// A read of a hand-in that takes its time.
type Job = Box<dyn FnOnce() -> Outcome + Send>;

/// A read that waits for its device.
struct Waiting {
    session_number: String,
    device: String,
    job: Job,
}

/// The queue of hand-in reads: at most one runs per device, the others wait in order of asking.
#[derive(Default)]
pub struct HandInJobs {
    /// The running jobs, keyed by device.
    pending: Pending<Outcome>,
    /// Device -> session number of its job, until the result is collected.
    running: HashMap<String, String>,
    waiting: VecDeque<Waiting>,
    /// Reads whose job could not be started, not collected yet.
    unstarted: Vec<(String, Outcome)>,
}

impl HandInJobs {
    /// Queues the read of the session on the device; it starts at once if the device is free.
    pub fn ask(&mut self, session_number: &str, device: &str, job: Job) {
        self.waiting.push_back(Waiting {
            session_number: session_number.to_owned(),
            device: device.to_owned(),
            job,
        });
        self.start_waiting();
    }

    /// Whether a read of the session is queued or running, or its result is not collected yet.
    pub fn reading(&self, session_number: &str) -> bool {
        self.waiting.iter().any(|read| read.session_number == session_number)
            || self.running.values().any(|number| number == session_number)
            || self.unstarted.iter().any(|(number, _)| number == session_number)
    }

    /// Returns and forgets the ended reads by session number, without blocking, and starts the
    /// next waiting read of every device that became free.
    pub fn finished(&mut self) -> Vec<(String, Result<HandInRead, String>)> {
        let mut done = std::mem::take(&mut self.unstarted);
        for (device, outcome) in self.pending.finished() {
            if let Some(session_number) = self.running.remove(&device) {
                let outcome = outcome.unwrap_or_else(|| Err("the hand-in read panicked".to_owned()));
                done.push((session_number, outcome));
            }
        }
        self.start_waiting();
        done
    }

    /// Starts, in order of asking, every waiting read whose device is free.
    fn start_waiting(&mut self) {
        let mut still_waiting = VecDeque::new();
        for read in std::mem::take(&mut self.waiting) {
            if self.running.contains_key(&read.device) {
                still_waiting.push_back(read);
            } else if self.pending.start(&read.device, read.job) {
                self.running.insert(read.device, read.session_number);
            } else {
                let error = "no thread could be started for the hand-in read".to_owned();
                self.unstarted.push((read.session_number, Err(error)));
            }
        }
        self.waiting = still_waiting;
    }
}

#[cfg(test)]
mod tests {
    use std::sync::mpsc::{self, Receiver, Sender};
    use std::time::{Duration, Instant};

    use super::*;

    /// The time limit of every wait here, in the test and inside its jobs.
    const LIMIT: Duration = Duration::from_secs(10);

    /// A job that reports its start, then answers what the returned sender gives; it panics when
    /// the sender is dropped.
    fn blocked(name: &'static str, started: &Sender<&'static str>) -> (Sender<Outcome>, Job) {
        let (release, wait) = mpsc::channel::<Outcome>();
        let started = started.clone();
        let job = move || {
            let _ = started.send(name);
            match wait.recv_timeout(LIMIT) {
                Ok(outcome) => outcome,
                Err(_) => std::panic::resume_unwind(Box::new("job failed")),
            }
        };
        (release, Box::new(job))
    }

    fn next_start(starts: &Receiver<&'static str>) -> Option<&'static str> {
        starts.recv_timeout(LIMIT).ok()
    }

    fn collect(jobs: &mut HandInJobs) -> Vec<(String, Outcome)> {
        let deadline = Instant::now() + LIMIT;
        loop {
            let done = jobs.finished();
            if !done.is_empty() {
                return done;
            }
            assert!(Instant::now() < deadline, "no read ended within {LIMIT:?}");
            std::thread::yield_now();
        }
    }

    #[test]
    fn a_device_runs_one_read_at_a_time_in_order_of_asking() {
        let (started, starts) = mpsc::channel();
        let mut jobs = HandInJobs::default();
        let (first, job) = blocked("1", &started);
        jobs.ask("1", "a", job);
        assert_eq!(next_start(&starts), Some("1"));
        let (second, job) = blocked("2", &started);
        jobs.ask("2", "a", job);
        let (third, job) = blocked("3", &started);
        jobs.ask("3", "a", job);
        assert_eq!(jobs.waiting.len(), 2);
        let (other, job) = blocked("4", &started);
        jobs.ask("4", "b", job);
        assert_eq!(next_start(&starts), Some("4"));
        assert!(jobs.finished().is_empty());
        assert!(["1", "2", "3", "4"].iter().all(|number| jobs.reading(number)));
        assert!(!jobs.reading("5"));

        assert!(first.send(Ok(HandInRead::NoCommit)).is_ok());
        assert_eq!(collect(&mut jobs), [("1".to_owned(), Ok(HandInRead::NoCommit))]);
        assert!(!jobs.reading("1"));
        assert_eq!(next_start(&starts), Some("2"));
        assert_eq!(jobs.waiting.len(), 1);

        assert!(second.send(Err("unreachable".to_owned())).is_ok());
        assert_eq!(collect(&mut jobs), [("2".to_owned(), Err("unreachable".to_owned()))]);
        assert_eq!(next_start(&starts), Some("3"));
        assert!(third.send(Ok(HandInRead::Dirty)).is_ok());
        assert_eq!(collect(&mut jobs), [("3".to_owned(), Ok(HandInRead::Dirty))]);
        assert!(other.send(Ok(HandInRead::WrongBranch)).is_ok());
        assert_eq!(collect(&mut jobs), [("4".to_owned(), Ok(HandInRead::WrongBranch))]);
    }

    #[test]
    fn a_panicked_read_is_an_error_and_the_next_one_starts() {
        let (started, starts) = mpsc::channel();
        let mut jobs = HandInJobs::default();
        let (first, job) = blocked("1", &started);
        jobs.ask("1", "a", job);
        let (second, job) = blocked("2", &started);
        jobs.ask("2", "a", job);
        assert_eq!(next_start(&starts), Some("1"));
        drop(first);
        let done = collect(&mut jobs);
        assert!(matches!(done.as_slice(), [(number, Err(_))] if number == "1"));
        assert_eq!(next_start(&starts), Some("2"));
        assert!(second.send(Ok(HandInRead::NoCommit)).is_ok());
        assert_eq!(collect(&mut jobs), [("2".to_owned(), Ok(HandInRead::NoCommit))]);
    }
}
