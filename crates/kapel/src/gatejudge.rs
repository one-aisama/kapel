//! The known red judgment of one gate step as one value that can be cloned and sent.

use kapel_gate::knownfindings::KnownFindings;
use kapel_gate::knownred::KnownRed;
use kapel_gate::steps::outcome_of;
use kapel_gate::testoutcome::parse_outcomes;
use kapel_model::RunOutcome;

use crate::gatejob::{FromJournal, SYSTEM_CHECK};
use crate::judgechecks;
use crate::knownlint;

/// What excuses the red of a step: quarantined tests (R-150), known red and known findings (R-112),
/// and for the linter the tracked files and the files the unit changes (`None` when unknown).
#[derive(Clone, Default)]
pub(crate) struct KnownJudge {
    pub(crate) quarantined: Vec<String>,
    pub(crate) known: Option<KnownRed>,
    pub(crate) findings: Option<KnownFindings>,
    pub(crate) lint: Option<(Vec<String>, Option<Vec<String>>)>,
    pub(crate) linter: Option<String>,
}

impl KnownJudge {
    /// The judgment the journal gives a gate, with `lint` as in [`KnownJudge`]; `None` when it
    /// judges nothing, so the gate of a device is judged as the local unit gate is (R-112).
    pub(crate) fn of(from: FromJournal, lint: Option<(Vec<String>, Option<Vec<String>>)>) -> Option<Self> {
        from.judges().then(|| Self {
            quarantined: from.quarantined.unwrap_or_default(),
            known: from.known,
            findings: from.findings,
            lint,
            linter: from.linter,
        })
    }

    #[cfg(test)]
    pub(crate) fn judge(&self, step: &str, exit: Option<i32>, output: &str) -> Option<(bool, &'static str, String)> {
        self.judge_step((step, ""), exit, (output, false))
    }

    pub(crate) fn is_linter(&self, step: &str, run: &str) -> bool {
        knownlint::is_linter(step, run, self.linter.as_deref())
    }

    /// Whether the step `step` that ended with `exit` and wrote `output` is green, with the check
    /// and the note; `None` when it needs no judgment (it passed and names no failing test) or
    /// cannot be judged, so a red step stays red.
    /// The step runs `run`; a `cut` output is not read for findings.
    pub(crate) fn judge_step(
        &self,
        (step, run): (&str, &str),
        exit: Option<i32>,
        (output, cut): (&str, bool),
    ) -> Option<(bool, &'static str, String)> {
        let failing: Vec<String> = parse_outcomes(output)
            .into_iter()
            .filter_map(|(name, pass)| (!pass).then_some(name))
            .collect();
        let passed = exit == Some(0);
        if passed && failing.is_empty() {
            return None;
        }
        let system = self.findings.as_ref().zip(step.strip_prefix(SYSTEM_CHECK));
        let lint = self.lint.as_ref().filter(|_| self.is_linter(step, run));
        let unjudged = failing.is_empty() && system.is_none() && lint.is_none();
        if !passed && (outcome_of(exit) != RunOutcome::Red || unjudged) {
            return None;
        }
        match (system, lint) {
            (Some((list, id)), _) if !passed => judgechecks::judge(list, step, id, output),
            (_, Some((tracked, changed))) if !passed => {
                let known = self.findings.as_ref().filter(|_| !cut);
                let added = known.and_then(|known| knownlint::judge(known, step, tracked, output));
                added.or_else(|| judgechecks::judge_lint(step, output, tracked, changed.as_deref()))
            }
            _ => Some(judgechecks::judge_tests(
                (&self.quarantined, self.known.as_ref()),
                (step, passed),
                &failing,
            )),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn judge() -> KnownJudge {
        KnownJudge {
            known: Some(KnownRed::from_names(&["a".to_owned()])),
            ..KnownJudge::default()
        }
    }

    #[test]
    fn a_known_failure_is_green_and_a_new_one_is_red_also_under_exit_0() {
        let known = judge().judge("test", Some(1), "test-outcome: a | fail\n");
        assert_eq!(known.map(|one| one.0), Some(true));
        let new = judge().judge("test", Some(1), "test-outcome: b | fail\n");
        assert_eq!(new.map(|one| one.0), Some(false));
        let zero = judge().judge("test", Some(0), "test-outcome: b | fail\n");
        assert_eq!(zero.map(|one| one.0), Some(false));
    }

    #[test]
    fn only_a_journal_that_judges_gives_a_judgment() {
        assert!(KnownJudge::of(FromJournal::default(), None).is_none());
        let known = FromJournal {
            known: Some(KnownRed::from_names(&["a".to_owned()])),
            ..FromJournal::default()
        };
        let by = KnownJudge::of(known, None);
        assert_eq!(
            by.and_then(|by| by.judge("test", Some(1), "test-outcome: a | fail\n"))
                .map(|one| one.0),
            Some(true)
        );
    }

    #[test]
    fn a_red_step_that_cannot_be_judged_stays_unjudged() {
        assert_eq!(judge().judge("test", Some(101), "error: no test ran\n"), None);
        assert_eq!(judge().judge("test", None, "test-outcome: a | fail\n"), None);
        assert_eq!(judge().judge("test", Some(0), "all fine\n"), None);
    }
}
