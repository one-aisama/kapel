//! The desk of pending fast checks by session: start, forget, and what follows an ended job (R-050).

use std::collections::{BTreeMap, HashSet};
use std::thread::JoinHandle;

use kapel_core::core::Core;
use kapel_wire::buildloop::Signal;

use crate::fastjob::{FastAsk, FastRun, spawn_fast};
use crate::fastverdict::{AfterFast, after_fast, record};
use crate::feed::{FeedParts, check_of, check_timeout};
use crate::reviews::Reviews;

/// What was asked, and the thread that runs it.
type Job = (FastAsk, JoinHandle<FastRun>);

/// The pending fast jobs, at most one for each session.
#[derive(Default)]
pub struct FastDesk {
    pending: BTreeMap<String, Job>,
    /// The sessions that already got a red back.
    returned: HashSet<String>,
}

impl FastDesk {
    /// Starts the fast checks of the commit of a session; false when the project declares none.
    pub fn start(
        &mut self,
        core: &Core,
        parts: &FeedParts,
        session: &str,
        unit: &str,
        commit: &str,
        base: &str,
    ) -> bool {
        let Some(checks) = parts.project.fast.clone() else {
            return false;
        };
        let ask = FastAsk {
            repo: parts.repo.clone(),
            units: parts.units.clone(),
            unit: unit.to_owned(),
            base: base.to_owned(),
            commit: commit.to_owned(),
            checks,
            unit_check: check_of(parts, unit).to_owned(),
            code_map: parts.project.code_map.clone(),
            default_timeout_secs: check_timeout(parts, core.events_after(0)),
            limiter: parts.limiter.clone(),
            project: parts.project.name.clone(),
        };
        let thread = spawn_fast(ask.clone());
        self.pending.insert(session.to_owned(), (ask, thread));
        true
    }

    /// Drops the pending job of a session; its result counts no more.
    pub fn forget(&mut self, session: &str) {
        self.pending.remove(session);
    }

    /// Records every ended job, then sends its red back to the session or hands its commit in and
    /// closes the session. The jobs of finished or stopped sessions are dropped.
    pub fn advance(
        &mut self,
        core: &mut Core,
        parts: &FeedParts,
        reviews: &mut Reviews,
        finished: &mut HashSet<String>,
        stopped: &HashSet<String>,
    ) -> Vec<Signal> {
        self.pending
            .retain(|session, _| !finished.contains(session) && !stopped.contains(session));
        let ended = self.pending.iter().filter(|(_, (_, thread))| thread.is_finished());
        let ended: Vec<String> = ended.map(|(session, _)| session.clone()).collect();
        let mut signals = Vec::new();
        for session in ended {
            let Some((ask, thread)) = self.pending.remove(&session) else {
                continue;
            };
            // A panicked job is no result: there is nothing to record or to send back.
            if let Ok(run) = thread.join() {
                if let Err(error) = record(core, &ask, &run) {
                    eprintln!("kapel: the fast checks are not recorded: {error}");
                }
                let sent_back = self.returned.contains(&session);
                if let AfterFast::SendBack(message) = after_fast(&run, sent_back) {
                    parts.host.send(&session, &message);
                    self.returned.insert(session);
                    continue;
                }
            }
            reviews.handed_in(&ask.unit, &ask.commit, &ask.base);
            parts.host.close(&session);
            finished.insert(session.clone());
            let (unit, commit) = (ask.unit, ask.commit);
            signals.push(Signal::HandedIn { session, unit, commit });
        }
        signals
    }
}

#[cfg(all(test, target_os = "linux"))]
mod tests {
    use super::*;
    use crate::host::Host;
    use crate::mergejob::tests::Temp;
    use std::sync::Arc;
    use std::time::Duration;

    /// Runs one job after the other for session `7`, each with the step `lint` that must end as `outcome`.
    /// Gives for each the number of hand-ins and whether the session is finished.
    fn run(lint: &str, outcome: &str, jobs: usize) -> Result<Vec<(usize, bool)>, Box<dyn std::error::Error>> {
        let temp = Temp::forked(&format!("fastdesk-{outcome}"), "unit.rs")?;
        let mut project = crate::remoteenv::tests::project(1);
        let fast = format!(r#"after_edit = [{{ name = "lint", run = "{lint}", timeout = 30 }}]"#);
        project.fast = Some(toml::from_str(&fast)?);
        let parts = FeedParts {
            repo: temp.0.join("repo"),
            units: temp.0.join("units"),
            project,
            plan: kapel_plan::parse_plan("wave = 1").map_err(|error| format!("{error:?}"))?,
            host: Arc::new(Host::new()?),
            limiter: Default::default(),
            assumed: None,
        };
        let commit = temp.git(&["rev-parse", "unit/U-1"])?;
        let mut core = Core::open(&temp.0.join("journal.jsonl"))?;
        let (mut desk, mut reviews) = (FastDesk::default(), Reviews::default());
        let (mut finished, stopped) = (HashSet::new(), HashSet::new());
        let mut ends = Vec::new();
        for _ in 0..jobs {
            assert!(desk.start(&core, &parts, "7", "U-1", &commit, "main"));
            let mut handed = 0;
            while !desk.pending.is_empty() {
                let signals = desk.advance(&mut core, &parts, &mut reviews, &mut finished, &stopped);
                handed += signals.iter().filter(|s| matches!(s, Signal::HandedIn { .. })).count();
                std::thread::sleep(Duration::from_millis(10));
            }
            ends.push((handed, finished.contains("7")));
        }
        let events = core.events_after(0).iter().map(|e| e.event());
        let checks = events
            .filter(|e| e.kind == "fast_checks")
            .filter_map(|e| e.data.as_ref());
        let outcomes: Vec<_> = checks.map(|data| data["outcome"].clone()).collect();
        assert_eq!(outcomes, vec![outcome; jobs]);
        Ok(ends)
    }

    #[test]
    fn a_green_job_hands_in() -> Result<(), Box<dyn std::error::Error>> {
        assert_eq!(run("true", "green", 1)?, [(1, true)]);
        Ok(())
    }

    #[test]
    fn the_first_red_goes_back_and_the_second_hands_in() -> Result<(), Box<dyn std::error::Error>> {
        assert_eq!(run("exit 2", "red", 2)?, [(0, false), (1, true)]);
        Ok(())
    }
}
