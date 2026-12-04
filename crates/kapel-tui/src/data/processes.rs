//! Data and actions of the Processes page (R-125).

use crate::text::t;

pub mod attempt;
pub mod journal;
pub mod run;

use attempt::AttemptDetails;
use journal::UnitJournal;
use run::RunDetails;

/// Where a job stands.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum JobState {
    Active,
    Queued,
    Done,
    Failed,
}

impl JobState {
    /// The visible name of the state.
    pub fn label(self) -> String {
        t(match self {
            Self::Active => "common.job_active",
            Self::Queued => "common.job_queued",
            Self::Done => "common.job_done",
            Self::Failed => "common.job_failed",
        })
    }

    /// Whether the job still runs or waits.
    pub fn live(self) -> bool {
        matches!(self, Self::Active | Self::Queued)
    }
}

/// A job on a machine: tests, a build or a merge.
#[derive(Clone, PartialEq, Eq, Debug)]
pub struct Job {
    pub id: String,
    pub project: String,
    pub what: String,
    pub device: String,
    pub state: JobState,
    /// Running time, or the finish time of a finished job.
    pub time: String,
    /// Id of the session that started the job.
    pub session: Option<String>,
    pub merge: bool,
    /// Why a waiting job waits; absent when no reason is known.
    pub waits: Option<String>,
}

/// A machine that runs jobs; a figure its source does not carry is `None`.
#[derive(Clone, PartialEq, Eq, Debug)]
pub struct Machine {
    pub name: String,
    /// Slots taken by active jobs.
    pub busy: Option<usize>,
    pub slots: Option<usize>,
    pub mem_used_gb: Option<u32>,
    pub mem_total_gb: Option<u32>,
    pub cpu_percent: Option<u32>,
    pub withdrawn: bool,
}

/// What the Processes page reads and does.
pub trait ProcessSource {
    fn machines(&self) -> Vec<Machine> {
        Vec::new()
    }

    fn jobs(&self) -> Vec<Job> {
        Vec::new()
    }

    /// The details of a run of a project; `None` when the source has none.
    fn run_details(&self, _project: &str, _run: &str) -> Option<RunDetails> {
        None
    }

    /// The attempt of a unit of a project; `None` when the source has none.
    fn attempt(&self, _project: &str, _unit: &str) -> Option<AttemptDetails> {
        None
    }

    /// The journal of a unit of a project; `None` when the source has none.
    fn unit_journal(&self, _project: &str, _unit: &str) -> Option<UnitJournal> {
        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    struct Empty;
    impl ProcessSource for Empty {}

    #[test]
    fn states_have_labels_and_only_unfinished_ones_are_live() {
        let states = [JobState::Active, JobState::Queued, JobState::Done, JobState::Failed];
        let keys = ["active", "queued", "done", "failed"];
        for (state, key) in states.into_iter().zip(keys) {
            let key = format!("common.job_{key}");
            assert_eq!(state.label(), t(&key));
            // `t()` returns the key itself when the locale lacks it.
            assert_ne!(state.label(), key);
        }
        assert_eq!(states.map(JobState::live), [true, true, false, false]);
        assert!(Empty.machines().is_empty() && Empty.jobs().is_empty());
        assert_eq!(Empty.run_details("shop-bot", "209"), None);
        assert_eq!(Empty.attempt("shop-bot", "U-12"), None);
        assert_eq!(Empty.unit_journal("shop-bot", "U-12"), None);
    }
}
