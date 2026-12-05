//! Baseline versions of the requirements, their history of what and why, and the version fields (R-028).

use std::fmt;

use kapel_gate::mark::Fingerprint;
use kapel_gate::review::Verdict;

use crate::form;

/// The number of a baseline version, from 1; only [`History::make`] gives one.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub struct BaselineVersion(u32);

impl BaselineVersion {
    pub fn number(self) -> u32 {
        self.0
    }
}

/// The name of the version control tag; this module runs no version control.
impl fmt::Display for BaselineVersion {
    fn fmt(&self, out: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(out, "requirements-v{}", self.0)
    }
}

/// The three version fields of a project; `None` until a field is set.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct ProjectVersions {
    pub baseline: Option<BaselineVersion>,
    pub release: Option<kapel_merge::version::Version>,
    pub package: Option<kapel_env::package::Version>,
}

/// The history record of one baseline version.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Record {
    pub version: BaselineVersion,
    pub fingerprint: Fingerprint,
    pub what: String,
    pub why: String,
}

/// Why no new baseline version was made.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Refusal {
    FormFailed,
    ReviewNotAccepted,
    /// The verdict is for another fingerprint than that of the reviewed commit.
    ReviewNotCurrent,
    /// The fingerprint is that of the previous baseline.
    NoChange,
    EmptyWhat,
    EmptyWhy,
}

/// The baseline history of a project; records are only appended.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct History {
    records: Vec<Record>,
}

impl History {
    pub fn records(&self) -> &[Record] {
        &self.records
    }

    /// Rebuilds the history from kept entries (fingerprint, what, why), versions 1, 2, ... in order; no checks, they were made when the entries were.
    pub fn from_entries(entries: &[(Fingerprint, String, String)]) -> History {
        let records = (1..)
            .zip(entries)
            .map(|(number, (fingerprint, what, why))| Record {
                version: BaselineVersion(number),
                fingerprint: fingerprint.clone(),
                what: what.clone(),
                why: why.clone(),
            })
            .collect();
        History { records }
    }

    /// Appends the next version; a refusal changes nothing. `commit` is the fingerprint of the reviewed commit.
    pub fn make(
        &mut self,
        requirements: &str,
        verdict: &Verdict,
        commit: &Fingerprint,
        what: &str,
        why: &str,
    ) -> Result<BaselineVersion, Refusal> {
        if form::check(requirements).exit_code() != 0 {
            return Err(Refusal::FormFailed);
        }
        if !verdict.accepted() {
            return Err(Refusal::ReviewNotAccepted);
        }
        if !verdict.is_current(commit) {
            return Err(Refusal::ReviewNotCurrent);
        }
        let previous = self.records.last();
        if previous.is_some_and(|record| record.fingerprint == *commit) {
            return Err(Refusal::NoChange);
        }
        if what.trim().is_empty() {
            return Err(Refusal::EmptyWhat);
        }
        if why.trim().is_empty() {
            return Err(Refusal::EmptyWhy);
        }
        let version = BaselineVersion(previous.map_or(1, |record| record.version.0 + 1));
        self.records.push(Record {
            version,
            fingerprint: commit.clone(),
            what: what.to_string(),
            why: why.to_string(),
        });
        Ok(version)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use kapel_gate::review::{NotFresh, ReviewerFacts};

    const CLEAN: &str = "### R-001 First\n- What: a thing\n- Check: test\n- Source: notes\n- Origin: derived\n";

    fn verdict(commit: &Fingerprint, accepted: bool) -> Result<Verdict, NotFresh> {
        let facts = ReviewerFacts {
            reviewer_session: "r".into(),
            executor_session: "e".into(),
            reviewer_started_at: 2,
            commit_at: 1,
            history_items: 0,
        };
        Verdict::record(&facts, commit.clone(), accepted, "text")
    }

    #[test]
    fn versions_grow_by_one_and_history_is_kept() -> Result<(), NotFresh> {
        let (first, second) = (Fingerprint::of("a", "1"), Fingerprint::of("b", "1"));
        let mut history = History::default();
        let made = history.make(CLEAN, &verdict(&first, true)?, &first, "start", "agreed");
        assert_eq!(made.map(|v| v.to_string()), Ok("requirements-v1".to_string()));
        let old = history.records().to_vec();
        let made = history.make(CLEAN, &verdict(&second, true)?, &second, "new rule", "asked");
        assert_eq!(made.map(BaselineVersion::number), Ok(2));
        assert_eq!(history.records()[..1], old[..]);
        let added = Record {
            version: BaselineVersion(2),
            fingerprint: second,
            what: "new rule".into(),
            why: "asked".into(),
        };
        assert_eq!(history.records()[1..], [added]);
        Ok(())
    }

    #[test]
    fn a_rebuilt_history_keeps_order_and_texts_and_makes_the_next_number() -> Result<(), NotFresh> {
        let (a, b, c) = (
            Fingerprint::of("a", "1"),
            Fingerprint::of("b", "1"),
            Fingerprint::of("c", "1"),
        );
        let entries = [
            (a.clone(), "one".to_string(), "x".to_string()),
            (b.clone(), "two".to_string(), "y".to_string()),
        ];
        let mut history = History::from_entries(&entries);
        let numbers: Vec<u32> = history.records().iter().map(|r| r.version.number()).collect();
        assert_eq!(numbers, [1, 2]);
        let kept: Vec<_> = history
            .records()
            .iter()
            .map(|r| (r.fingerprint.clone(), r.what.clone(), r.why.clone()))
            .collect();
        assert_eq!(kept, entries);
        let made = history.make(CLEAN, &verdict(&c, true)?, &c, "three", "z");
        assert_eq!(made.map(BaselineVersion::number), Ok(3));
        Ok(())
    }

    #[test]
    fn no_entries_give_the_empty_history() {
        assert_eq!(History::from_entries(&[]), History::default());
    }

    #[test]
    fn each_refusal_is_its_own_and_changes_nothing() -> Result<(), NotFresh> {
        let (old, new) = (Fingerprint::of("a", "1"), Fingerprint::of("b", "1"));
        let mut history = History::default();
        let good = verdict(&new, true)?;
        let stale = verdict(&old, true)?;
        let made = history.make(CLEAN, &stale, &old, "start", "agreed");
        assert_eq!(made.map(BaselineVersion::number), Ok(1));
        let before = history.clone();
        let rejected = verdict(&new, false)?;
        let cases = [
            ("", &good, &new, "w", "y", Refusal::FormFailed),
            (CLEAN, &rejected, &new, "w", "y", Refusal::ReviewNotAccepted),
            (CLEAN, &stale, &new, "w", "y", Refusal::ReviewNotCurrent),
            (CLEAN, &stale, &old, "w", "y", Refusal::NoChange),
            (CLEAN, &good, &new, " ", "y", Refusal::EmptyWhat),
            (CLEAN, &good, &new, "w", "\n", Refusal::EmptyWhy),
        ];
        for (text, review, commit, what, why, refusal) in cases {
            assert_eq!(history.make(text, review, commit, what, why), Err(refusal));
            assert_eq!(history, before);
        }
        Ok(())
    }

    #[test]
    fn the_shown_name_is_the_tag_name() {
        let version = BaselineVersion(12);
        assert_eq!(version.to_string(), "requirements-v12");
        assert_eq!(version.number(), 12);
    }

    #[test]
    fn setting_one_version_field_keeps_the_others() {
        let mut versions = ProjectVersions::default();
        let baseline = Some(BaselineVersion(1));
        let release = Some(kapel_merge::version::Version {
            major: 0,
            minor: 1,
            patch: 0,
        });
        let package = Some(kapel_env::package::Version(7));
        versions.baseline = baseline;
        assert_eq!((versions.release, versions.package), (None, None));
        versions.release = release;
        assert_eq!((versions.baseline, versions.package), (baseline, None));
        versions.package = package;
        assert_eq!((versions.baseline, versions.release), (baseline, release));
    }
}
