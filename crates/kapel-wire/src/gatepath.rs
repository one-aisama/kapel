//! The gate path of a unit: it settles on the systems mark and the code checks of its real diff (R-050, R-052, R-054, R-133).

use std::path::Path;

use kapel_core::core::{Core, CoreError};
use kapel_gate::mark::Fingerprint;
use kapel_gate::review::Verdict;
use kapel_gate::systemstore::OsResultStore;
use kapel_metrics::settings::Settings;

use crate::codegate;
use crate::status::MoveRecordError;
use crate::systemgate::{CommitSettled, RequiredSettingError, required_systems, settle_commit};
use crate::unitdiff::{UnitDiffError, read_unit_change};

/// The commit of a unit at the gate and where its change is read from.
pub struct GateInput<'a> {
    pub unit: &'a str,
    pub repo: &'a Path,
    pub base: &'a str,
    pub commit: &'a str,
    pub env_version: &'a str,
}

/// Why the gate path did not settle the unit.
#[derive(Debug, thiserror::Error)]
pub enum GatePathError {
    #[error("{0}")]
    Required(#[from] RequiredSettingError),
    #[error("{0}")]
    Change(#[from] UnitDiffError),
    #[error("{0}")]
    Core(#[from] CoreError),
    #[error("cannot record the settle: {0:?}")]
    Move(MoveRecordError),
}

/// Settles the unit by the mark of its commit over the required systems, made worse by the code
/// checks of its real diff; a diff that cannot be read settles nothing.
pub fn settle_unit_gate(
    core: &mut Core,
    input: &GateInput,
    store: &OsResultStore,
    settings: &Settings,
    verdict: &Verdict,
) -> Result<CommitSettled, GatePathError> {
    let tip = Fingerprint::of(input.commit, input.env_version);
    let required = required_systems(settings)?;
    let change = read_unit_change(input.repo, input.base, input.commit)?;
    let findings = codegate::find_weakenings(&change);
    let reviewed = codegate::weakening_reviewed(core.events_after(0), input.unit, &tip);
    let steps = codegate::code_steps(&findings, reviewed);
    codegate::record_code_checks(core, input.unit, input.commit, &findings, &steps)?;
    let mark = codegate::with_code_steps(&store.gate_mark(&tip, &required), &steps);
    settle_commit(core, input.unit, &mark, verdict, &tip).map_err(GatePathError::Move)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testdir::TestDir;
    use kapel_gate::review::ReviewerFacts;
    use std::error::Error;

    type Outcome = Result<(), Box<dyn Error>>;

    /// Runs the gate path of U-1 on an empty folder as the repository; gives the answer and the
    /// number of journal events it added.
    fn settle(
        name: &str,
        settings: &Settings,
    ) -> Result<(Result<CommitSettled, GatePathError>, usize), Box<dyn Error>> {
        let (repo, journal) = (
            TestDir::new("gatepath", &format!("{name}-repo"))?,
            TestDir::new("gatepath", &format!("{name}-journal"))?,
        );
        let mut core = Core::open(&journal.join("journal.jsonl"))?;
        let facts = ReviewerFacts {
            reviewer_session: "r".into(),
            executor_session: "e".into(),
            reviewer_started_at: 2,
            commit_at: 1,
            history_items: 0,
        };
        let tip = Fingerprint::of("tip", "1");
        let verdict = Verdict::record(&facts, tip, true, "text").map_err(|e| format!("{e:?}"))?;
        let input = GateInput {
            unit: "U-1",
            repo: &repo,
            base: "base",
            commit: "tip",
            env_version: "1",
        };
        let before = core.events_after(0).len();
        let store = OsResultStore::default();
        let settled = settle_unit_gate(&mut core, &input, &store, settings, &verdict);
        Ok((settled, core.events_after(0).len() - before))
    }

    #[test]
    fn unset_required_systems_records_nothing() -> Outcome {
        let (settled, added) = settle("unset", &Settings::default())?;
        assert!(matches!(settled, Err(GatePathError::Required(_))));
        assert_eq!(added, 0);
        Ok(())
    }

    #[test]
    fn unreadable_change_records_nothing() -> Outcome {
        let mut settings = Settings::default();
        settings.change_list("required_systems", &["linux".to_string()], "owner", "start", 1)?;
        let (settled, added) = settle("unreadable", &settings)?;
        assert!(matches!(settled, Err(GatePathError::Change(_))));
        assert_eq!(added, 0);
        Ok(())
    }
}
