//! The reviewer facts of a unit's commit, taken only from the journal, make the review verdict (R-057).

use kapel_gate::mark::Fingerprint;
use kapel_gate::review::{NotFresh, ReviewerFacts, Verdict};
use kapel_journal::Recorded;
use serde_json::Value;

/// Why the journal gives no verdict.
#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
pub enum FactsError {
    #[error("no hand-in of the commit is recorded for the unit")]
    NoHandIn,
    #[error("no creation of the reviewer session is recorded for the unit")]
    NoReviewer,
    #[error("the reviewer is not fresh: {0:?}")]
    NotFresh(NotFresh),
}

fn field<'a>(data: Option<&'a Value>, name: &str) -> Option<&'a str> {
    data?.get(name)?.as_str()
}

/// The verdict of `reviewer` on the unit's commit; records nothing.
#[allow(
    clippy::too_many_arguments,
    reason = "the key of the review and the reviewer's answer"
)]
pub fn unit_verdict(
    events: &[Recorded],
    project: &str,
    unit: &str,
    commit: &str,
    env_version: &str,
    reviewer: &str,
    accepted: bool,
    text: &str,
) -> Result<Verdict, FactsError> {
    let ours = || events.iter().map(Recorded::event).filter(|e| e.project == project);
    // A reviewer's creation names no unit; one that does must name this unit.
    let start = ours()
        .find(|e| {
            let data = e.data.as_ref();
            e.kind == "session_created"
                && e.unit.as_deref().is_none_or(|named| named == unit)
                && field(data, "number") == Some(reviewer)
                && field(data, "role") == Some("reviewer")
        })
        .ok_or(FactsError::NoReviewer)?;
    let handed = |e: &&kapel_journal::Event| {
        let data = e.data.as_ref();
        e.kind == "result_handed_in" && field(data, "unit") == Some(unit) && field(data, "commit") == Some(commit)
    };
    // The hand-in the reviewer was started for: the latest one recorded before its creation.
    let hand_in = ours().filter(handed).filter(|e| e.seq < start.seq).next_back();
    let (commit_at, executor) = match hand_in.and_then(|e| Some((e.seq, field(e.data.as_ref(), "session")?))) {
        Some(found) => found,
        None if ours().any(|e| handed(&e)) => return Err(FactsError::NotFresh(NotFresh::StartedBeforeCommit)),
        None => return Err(FactsError::NoHandIn),
    };
    let facts = ReviewerFacts {
        reviewer_session: reviewer.to_string(),
        executor_session: executor.to_string(),
        reviewer_started_at: start.seq,
        commit_at,
        history_items: 0,
    };
    let fingerprint = Fingerprint::of(commit, env_version);
    Verdict::record(&facts, fingerprint, accepted, text).map_err(FactsError::NotFresh)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::session::{record_created, record_created_for};
    use crate::testdir::TestDir;
    use kapel_core::core::Core;
    use kapel_model::{Role, UnitStatus};
    use kapel_plan::parse_plan;
    use kapel_sessions::{Effort, ParamError, Permissions, SessionRecord, SystemRef, hand_in, variant_for};
    use std::collections::HashMap;

    type R = Result<(), Box<dyn std::error::Error>>;

    const PLAN: &str = r#"
        wave = 1
        unit = [{ id = "U-1", item = "P-1", title = "t", files = [], size = 10, what = "w" }]
    "#;

    fn session(number: &str, role: Role) -> Result<SessionRecord, ParamError> {
        Ok(SessionRecord {
            number: number.into(),
            device: "dev-a".into(),
            folder: "f".into(),
            role,
            model: "m1".into(),
            effort: Effort::Low,
            permissions: Permissions::Default,
            system: SystemRef {
                name: "sys".into(),
                package_version: "1.2".into(),
            },
            variant: variant_for(role)?,
            resumes: None,
            started_by: None,
            connection: None,
        })
    }

    fn hand_in_c1(core: &mut Core) -> R {
        let plan = parse_plan(PLAN).map_err(|e| format!("{e:?}"))?;
        let statuses = HashMap::from([("U-1".to_string(), UnitStatus::Running)]);
        let executor = session("1", Role::Executor)?;
        let answer = hand_in(&executor, "p", "U-1", "U-1", "c1", &plan, &statuses);
        let event = answer.event.into_event(core.next_seq()?);
        core.append(event)?;
        Ok(())
    }

    fn ask(core: &Core, project: &str, commit: &str, number: &str) -> Result<Verdict, FactsError> {
        let events = core.events_after(0);
        unit_verdict(events, project, "U-1", commit, "env-1", number, false, "too complex")
    }

    #[test]
    fn a_reviewer_created_after_the_hand_in_gives_the_verdict() -> R {
        let dir = TestDir::new("reviewfacts", "fresh")?;
        let mut core = Core::open(&dir.join("j.jsonl"))?;
        record_created_for(&mut core, &session("1", Role::Executor)?, "p", "U-1")?;
        hand_in_c1(&mut core)?;
        record_created(&mut core, &session("2", Role::Reviewer)?, "p")?;
        let verdict = ask(&core, "p", "c1", "2")?;
        assert_eq!(verdict.fingerprint(), &Fingerprint::of("c1", "env-1"));
        assert!(!verdict.accepted());
        assert_eq!(verdict.text(), "too complex");
        // The reviewer's acceptance is passed through as well.
        let events = core.events_after(0);
        let passed = unit_verdict(events, "p", "U-1", "c1", "env-1", "2", true, "fine")?;
        assert!(passed.accepted());
        Ok(())
    }

    #[test]
    fn a_reviewer_is_fresh_against_the_hand_in_it_was_started_for() -> R {
        let dir = TestDir::new("reviewfacts", "again")?;
        let mut core = Core::open(&dir.join("j.jsonl"))?;
        record_created_for(&mut core, &session("1", Role::Executor)?, "p", "U-1")?;
        hand_in_c1(&mut core)?;
        record_created(&mut core, &session("2", Role::Reviewer)?, "p")?;
        // The same commit handed in again later does not date the reviewer's start.
        hand_in_c1(&mut core)?;
        assert!(ask(&core, "p", "c1", "2").is_ok());
        Ok(())
    }

    #[test]
    fn a_reviewer_created_before_the_hand_in_is_not_fresh() -> R {
        let dir = TestDir::new("reviewfacts", "early")?;
        let mut core = Core::open(&dir.join("j.jsonl"))?;
        record_created(&mut core, &session("2", Role::Reviewer)?, "p")?;
        hand_in_c1(&mut core)?;
        let early = Err(FactsError::NotFresh(NotFresh::StartedBeforeCommit));
        assert_eq!(ask(&core, "p", "c1", "2"), early);
        Ok(())
    }

    #[test]
    fn missing_facts_are_refused() -> R {
        let dir = TestDir::new("reviewfacts", "missing")?;
        let mut core = Core::open(&dir.join("j.jsonl"))?;
        record_created_for(&mut core, &session("1", Role::Executor)?, "p", "U-1")?;
        hand_in_c1(&mut core)?;
        record_created(&mut core, &session("2", Role::Reviewer)?, "other")?;
        record_created_for(&mut core, &session("3", Role::Reviewer)?, "p", "U-2")?;
        record_created(&mut core, &session("4", Role::Reviewer)?, "p")?;
        // The executor, an unknown number, another project's reviewer and another unit's.
        for number in ["1", "9", "2", "3"] {
            assert_eq!(ask(&core, "p", "c1", number), Err(FactsError::NoReviewer), "{number}");
        }
        assert_eq!(ask(&core, "other", "c1", "2"), Err(FactsError::NoHandIn));
        assert_eq!(ask(&core, "p", "c2", "4"), Err(FactsError::NoHandIn));
        Ok(())
    }
}
