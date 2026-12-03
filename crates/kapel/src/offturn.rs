//! Keyed background jobs for work that must not run in the core's turn (R-010, R-072).

use std::collections::HashMap;
use std::thread::{self, JoinHandle};

/// At most one running job per key; results are collected without blocking.
#[derive(Debug)]
pub struct Pending<T: Send + 'static> {
    jobs: HashMap<String, JoinHandle<T>>,
    /// Results of ended jobs whose key was started again before they were collected.
    ended: Vec<(String, Option<T>)>,
}

impl<T: Send + 'static> Default for Pending<T> {
    fn default() -> Self {
        Self {
            jobs: HashMap::new(),
            ended: Vec::new(),
        }
    }
}

impl<T: Send + 'static> Pending<T> {
    pub fn new() -> Self {
        Self::default()
    }

    /// Runs `job` on its own thread. False while a job of `key` runs, or if no thread
    /// could be started.
    pub fn start(&mut self, key: &str, job: Box<dyn FnOnce() -> T + Send>) -> bool {
        if self.is_running(key) {
            return false;
        }
        let Ok(handle) = thread::Builder::new().spawn(job) else {
            return false;
        };
        if let Some(previous) = self.jobs.insert(key.to_owned(), handle) {
            self.ended.push((key.to_owned(), previous.join().ok()));
        }
        true
    }

    /// Whether a job of `key` has not ended yet.
    pub fn is_running(&self, key: &str) -> bool {
        self.jobs.get(key).is_some_and(|job| !job.is_finished())
    }

    /// Returns and forgets the jobs that have ended, with `None` for one that panicked.
    pub fn finished(&mut self) -> Vec<(String, Option<T>)> {
        let mut done = std::mem::take(&mut self.ended);
        let keys: Vec<String> = self
            .jobs
            .iter()
            .filter(|(_, job)| job.is_finished())
            .map(|(key, _)| key.clone())
            .collect();
        for key in keys {
            if let Some(job) = self.jobs.remove(&key) {
                done.push((key, job.join().ok()));
            }
        }
        done
    }
}

#[cfg(test)]
mod tests {
    use std::sync::mpsc;
    use std::time::{Duration, Instant};

    use super::*;

    /// The time limit of every wait here, in the test and inside its jobs.
    const LIMIT: Duration = Duration::from_secs(10);

    fn wait_until_ended<T: Send + 'static>(pending: &Pending<T>, key: &str) {
        let started = Instant::now();
        while pending.is_running(key) {
            assert!(started.elapsed() < LIMIT, "job {key:?} did not end within {LIMIT:?}");
            thread::yield_now();
        }
    }

    #[test]
    fn a_blocked_job_keeps_its_key_and_gives_its_value_once() {
        let (release, wait) = mpsc::channel::<u32>();
        let mut pending = Pending::new();
        assert!(pending.start("a", Box::new(move || wait.recv_timeout(LIMIT).unwrap_or(0))));
        assert!(pending.is_running("a"));
        assert!(!pending.start("a", Box::new(|| 1)));
        assert!(pending.finished().is_empty());
        assert!(release.send(7).is_ok());
        wait_until_ended(&pending, "a");
        assert_eq!(pending.finished(), [("a".to_owned(), Some(7))]);
        assert!(pending.finished().is_empty());
    }

    #[test]
    fn a_job_that_panics_gives_none() {
        let (release, wait) = mpsc::channel::<()>();
        let mut pending = Pending::<u32>::new();
        let job = move || {
            let _ = wait.recv_timeout(LIMIT);
            std::panic::resume_unwind(Box::new("job failed"))
        };
        assert!(pending.start("a", Box::new(job)));
        assert!(release.send(()).is_ok());
        wait_until_ended(&pending, "a");
        assert_eq!(pending.finished(), [("a".to_owned(), None)]);
    }

    #[test]
    fn a_restarted_key_keeps_the_uncollected_value() {
        let (release, wait) = mpsc::channel::<()>();
        let mut pending = Pending::new();
        assert!(pending.start("a", Box::new(|| 1)));
        wait_until_ended(&pending, "a");
        let job = move || {
            let _ = wait.recv_timeout(LIMIT);
            2
        };
        assert!(pending.start("a", Box::new(job)));
        assert_eq!(pending.finished(), [("a".to_owned(), Some(1))]);
        assert!(release.send(()).is_ok());
    }
}
