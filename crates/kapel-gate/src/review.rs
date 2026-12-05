//! Review gate: the verdict of a fresh reviewer only (R-057).

use crate::mark::Fingerprint;

/// The one question put to the reviewer. Style is not assessed.
pub const REVIEW_QUESTION: &str = "Is it more complex than needed now?";

/// The sentence that tells the reviewer style is out of scope.
pub const STYLE_NOTE: &str = "Style is not assessed.";

/// Prompt for the reviewer of one unit.
pub fn review_prompt(unit_title: &str) -> String {
    format!("Review unit: {unit_title}\n{REVIEW_QUESTION}\n{STYLE_NOTE}\nYou have no write permission.")
}

/// Why a reviewer is not fresh.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum NotFresh {
    SameSession,
    StartedBeforeCommit,
    HasHistory,
}

/// Facts about the reviewer; order numbers come from the journal, set by the program.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ReviewerFacts {
    pub reviewer_session: String,
    pub executor_session: String,
    pub reviewer_started_at: u64,
    pub commit_at: u64,
    pub history_items: u32,
}

/// Check that the reviewer is new: other session, started after the commit, no history.
pub fn check_fresh(facts: &ReviewerFacts) -> Result<(), NotFresh> {
    if facts.reviewer_session == facts.executor_session {
        return Err(NotFresh::SameSession);
    }
    if facts.reviewer_started_at <= facts.commit_at {
        return Err(NotFresh::StartedBeforeCommit);
    }
    if facts.history_items > 0 {
        return Err(NotFresh::HasHistory);
    }
    Ok(())
}

/// The verdict of a fresh reviewer for one tip.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Verdict {
    fingerprint: Fingerprint,
    accepted: bool,
    text: String,
}

impl Verdict {
    /// The only constructor: fails for a reviewer that is not fresh.
    pub fn record(
        facts: &ReviewerFacts,
        fingerprint: Fingerprint,
        accepted: bool,
        text: &str,
    ) -> Result<Self, NotFresh> {
        check_fresh(facts)?;
        Ok(Self {
            fingerprint,
            accepted,
            text: text.to_string(),
        })
    }

    pub fn accepted(&self) -> bool {
        self.accepted
    }

    pub fn text(&self) -> &str {
        &self.text
    }

    pub fn fingerprint(&self) -> &Fingerprint {
        &self.fingerprint
    }

    /// False once the tip has changed.
    pub fn is_current(&self, tip: &Fingerprint) -> bool {
        self.fingerprint == *tip
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn facts() -> ReviewerFacts {
        ReviewerFacts {
            reviewer_session: "r".into(),
            executor_session: "e".into(),
            reviewer_started_at: 10,
            commit_at: 5,
            history_items: 0,
        }
    }

    #[test]
    fn prompt_has_question_and_no_write_statement() {
        let p = review_prompt("U-1");
        assert!(p.contains(REVIEW_QUESTION));
        assert!(p.contains("no write permission"));
    }

    #[test]
    fn not_fresh_reviewers_fail_in_order() {
        assert_eq!(check_fresh(&facts()), Ok(()));
        let same = ReviewerFacts {
            reviewer_session: "e".into(),
            ..facts()
        };
        assert_eq!(check_fresh(&same), Err(NotFresh::SameSession));
        let early = ReviewerFacts {
            reviewer_started_at: 4,
            history_items: 1,
            ..facts()
        };
        let same_early = ReviewerFacts {
            reviewer_session: "e".into(),
            ..early.clone()
        };
        assert_eq!(check_fresh(&same_early), Err(NotFresh::SameSession));
        let equal = ReviewerFacts {
            reviewer_started_at: 5,
            ..facts()
        };
        assert_eq!(check_fresh(&equal), Err(NotFresh::StartedBeforeCommit));
        assert_eq!(check_fresh(&early), Err(NotFresh::StartedBeforeCommit));
        let used = ReviewerFacts {
            history_items: 1,
            ..facts()
        };
        assert_eq!(check_fresh(&used), Err(NotFresh::HasHistory));
    }

    #[test]
    fn verdict_needs_fresh_reviewer_and_goes_stale() {
        let fp = Fingerprint::of("abc", "1");
        let used = ReviewerFacts {
            history_items: 2,
            ..facts()
        };
        assert_eq!(
            Verdict::record(&used, fp.clone(), true, "ok"),
            Err(NotFresh::HasHistory)
        );
        let v = Verdict::record(&facts(), fp.clone(), false, "too complex").unwrap();
        assert_eq!(v.fingerprint(), &fp);
        assert!(!v.accepted());
        assert_eq!(v.text(), "too complex");
        assert!(v.is_current(&fp));
        assert!(!v.is_current(&Fingerprint::of("abd", "1")));
    }
}
