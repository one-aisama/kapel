//! Sample data of the Processes page.

use super::Sample;
use crate::data::devices::{DeviceInfo, DeviceSource};
use crate::data::processes::attempt::{AttemptDetails, AttemptRun, Step, StepState};
use crate::data::processes::journal::{JournalEntry, UnitJournal};
use crate::data::processes::run::{RunDetails, RunTest, TestState};
use crate::data::processes::{Job, JobState, Machine, ProcessSource};
use crate::data::work::Background;

use JobState::{Active, Done, Failed, Queued};

/// The sample job without a session, the one whose run has details.
const DETAILED_RUN: &str = "209";

/// The project and the id of the sample work that has an attempt and a journal.
const ATTEMPTED: (&str, &str) = ("crm-sync", "deals-report");

/// A sample job; the session that started it is named like the project.
fn job(id: &str, project: &str, what: &str, device: &str, state: JobState, time: &str) -> Job {
    Job {
        id: id.to_owned(),
        project: project.to_owned(),
        what: what.to_owned(),
        device: device.to_owned(),
        state,
        time: time.to_owned(),
        session: Some(project.to_owned()),
        merge: what.starts_with("merge"),
        waits: None,
    }
}

/// A sample test of a run.
fn test(name: &str, state: TestState) -> RunTest {
    RunTest {
        name: name.to_owned(),
        state,
    }
}

/// A sample event of a journal.
fn event(time: &str, kind: &str, role: &str, outcome: Option<&str>) -> JournalEntry {
    JournalEntry {
        time: time.to_owned(),
        kind: kind.to_owned(),
        role: role.to_owned(),
        outcome: outcome.map(str::to_owned),
        no_result_steps: Vec::new(),
    }
}

/// Sample state of the Processes page.
pub struct State {
    pub(super) jobs: Vec<Job>,
}

impl Default for State {
    fn default() -> Self {
        let (desk, console, laptop) = ("desk-linux", "console-linux", "laptop-windows");
        Self {
            jobs: vec![
                job("206", "shop-bot", "cart tests", desk, Active, "4 min"),
                Job {
                    session: None,
                    ..job(DETAILED_RUN, "shop-bot", "return check", console, Active, "1 min")
                },
                job("210", "shop-bot", "merge fix-cart into main", desk, Active, "1 min"),
                job("207", "shop-bot", "full test suite", console, Queued, "—"),
                job("208", "shop-bot", "payment check", desk, Queued, "—"),
                job("204", "shop-bot", "build of main", desk, Done, "12:40"),
                job("203", "shop-bot", "payment tests", console, Failed, "12:05"),
                job("301", "crm-sync", "import tests", console, Active, "7 min"),
                job("302", "crm-sync", "full test suite", laptop, Queued, "—"),
                job("300", "crm-sync", "build of main", console, Done, "11:52"),
            ],
        }
    }
}

impl ProcessSource for Sample {
    /// The devices as the Processes page shows them.
    fn machines(&self) -> Vec<Machine> {
        let machine = |d: DeviceInfo| Machine {
            name: d.name,
            busy: d.busy,
            slots: d.slots,
            mem_used_gb: d.mem_used_gb,
            mem_total_gb: d.mem_total_gb,
            cpu_percent: d.cpu_percent,
            withdrawn: d.withdrawn,
        };
        self.devices().into_iter().map(machine).collect()
    }

    fn jobs(&self) -> Vec<Job> {
        self.processes.jobs.clone()
    }

    fn run_details(&self, project: &str, run: &str) -> Option<RunDetails> {
        let mut jobs = self.processes.jobs.iter();
        let job = jobs.find(|j| j.id == run && j.project == project)?;
        if job.id != DETAILED_RUN || !job.state.live() {
            return None;
        }
        Some(RunDetails {
            unit: Some("U-12".to_owned()),
            attempt: Some(2),
            device: Some(job.device.clone()),
            state: "running".to_owned(),
            outcome: None,
            tests: vec![
                test("a paid order is returned", TestState::Passed),
                test("a return restores the stock", TestState::Running),
                test("a second return is refused", TestState::Pending),
            ],
        })
    }

    fn attempt(&self, project: &str, unit: &str) -> Option<AttemptDetails> {
        if (project, unit) != ATTEMPTED {
            return None;
        }
        let step = |name: &str, state| Step {
            name: name.to_owned(),
            state,
        };
        let run = |id: &str, state: &str, outcome: Option<&str>| AttemptRun {
            id: id.to_owned(),
            state: state.to_owned(),
            outcome: outcome.map(str::to_owned),
        };
        Some(AttemptDetails {
            attempt: Some(2),
            status: Some("waiting".to_owned()),
            steps: vec![
                step("code", StepState::Done),
                step("check", StepState::Current),
                step("merge", StepState::Pending),
            ],
            runs: vec![run("296", "finished", Some("failed")), run("298", "queued", None)],
            tests: vec![
                test("totals match the deals", TestState::Passed),
                test("an empty month gives an empty report", TestState::Pending),
            ],
        })
    }

    fn unit_journal(&self, project: &str, unit: &str) -> Option<UnitJournal> {
        if (project, unit) != ATTEMPTED {
            return None;
        }
        Some(UnitJournal {
            lines: vec![
                event("11:40", "run started", "executor", None),
                event("11:58", "run finished", "executor", Some("failed")),
                event("12:02", "run queued", "checker", None),
            ],
            older: true,
        })
    }
}

/// The jobs and merges that run or wait, as the work area shows them.
pub fn background(jobs: &[Job]) -> Background {
    let count = |state, merge| jobs.iter().filter(|j| j.state == state && j.merge == merge).count();
    Background {
        jobs: count(Active, false),
        queued: count(Queued, false),
        merges: count(Active, true) + count(Queued, true),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::data::card::CardSource;
    use crate::data::work::WorkSource;

    #[test]
    fn busy_counts_the_active_jobs_of_a_machine() {
        let sample = Sample::default();
        let busy: Vec<_> = sample.machines().iter().map(|m| (m.name.clone(), m.busy)).collect();
        let expected = [("desk-linux", 2), ("console-linux", 2), ("laptop-windows", 0)];
        assert_eq!(busy, expected.map(|(n, b)| (n.to_owned(), Some(b))));
        assert!(sample.jobs().iter().any(|j| !j.state.live()));
    }

    #[test]
    fn only_the_live_job_without_a_session_has_run_details() {
        let sample = Sample::default();
        for job in sample.jobs() {
            let details = sample.run_details(&job.project, &job.id);
            assert_eq!(details.is_some(), job.id == DETAILED_RUN, "{}", job.id);
            if let Some(details) = details {
                assert!(job.state.live() && job.session.is_none());
                assert_eq!(details.device, Some(job.device));
                let states: Vec<_> = details.tests.iter().map(|t| t.state).collect();
                assert_eq!(states, [TestState::Passed, TestState::Running, TestState::Pending]);
            }
        }
        assert_eq!(sample.run_details("crm-sync", DETAILED_RUN), None);
    }

    #[test]
    fn only_one_work_of_crm_sync_has_an_attempt() {
        let sample = Sample::default();
        let (project, unit) = ATTEMPTED;
        let found = sample.attempt(project, unit);
        let states = found.map(|a| a.steps.iter().map(|s| s.state).collect::<Vec<_>>());
        let expected = [StepState::Done, StepState::Current, StepState::Pending];
        assert_eq!(states, Some(expected.to_vec()));
        let works = sample.structure(project).parts;
        assert!(works.iter().any(|p| p.works.iter().any(|w| w.id == unit)));
        assert_eq!(sample.attempt(project, "contact-channels"), None);
        assert_eq!(sample.attempt("shop-bot", unit), None);
    }

    #[test]
    fn the_work_with_an_attempt_has_a_journal_of_three_lines() {
        let sample = Sample::default();
        let (project, unit) = ATTEMPTED;
        let found = sample.unit_journal(project, unit);
        assert_eq!(found.map(|j| (j.lines.len(), j.older)), Some((3, true)));
        assert_eq!(sample.unit_journal(project, "contact-channels"), None);
        assert_eq!(sample.unit_journal("shop-bot", unit), None);
    }

    #[test]
    fn background_counts_merges_apart_from_jobs() {
        let background = Sample::default().background();
        assert_eq!(
            background,
            Background {
                jobs: 3,
                queued: 3,
                merges: 1
            }
        );
    }
}
