//! Whether a reviewer is fresh, computed from the journal and never from what a session says (R-027).

use kapel_gate::review::{NotFresh, ReviewerFacts, check_fresh};
use kapel_journal::Recorded;
use serde_json::Value;

/// Why the journal does not show a fresh reviewer.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Refusal {
    /// No event records the commit under review.
    NoCommit,
    /// The commit event names no session.
    NoAuthorSession,
    /// No event records the creation of the reviewer's session.
    NoReviewerStart,
    NotFresh(NotFresh),
}

/// The facts of a fresh reviewer of `commit`; `events` are in journal order and their positions
/// are the order numbers.
pub fn reviewer_facts(events: &[Recorded], commit: &str, reviewer: &str) -> Result<ReviewerFacts, Refusal> {
    let (commit_at, work) = (0u64..)
        .zip(events.iter().map(Recorded::event))
        .find(|(_, e)| e.kind == "project_work_committed" && e.commit.as_deref() == Some(commit))
        .ok_or(Refusal::NoCommit)?;
    let author = work.who.session.clone().ok_or(Refusal::NoAuthorSession)?;
    let start = events
        .iter()
        .position(|r| {
            let event = r.event();
            let number = event.data.as_ref().and_then(|data| data.get("number"));
            event.kind == "session_created" && number.and_then(Value::as_str) == Some(reviewer)
        })
        .ok_or(Refusal::NoReviewerStart)?;
    let history = events[..start]
        .iter()
        .filter(|r| r.event().who.session.as_deref() == Some(reviewer))
        .count();
    let facts = ReviewerFacts {
        reviewer_session: reviewer.to_string(),
        executor_session: author,
        reviewer_started_at: u64::try_from(start).unwrap_or(u64::MAX),
        commit_at,
        history_items: u32::try_from(history).unwrap_or(u32::MAX),
    };
    check_fresh(&facts).map_err(Refusal::NotFresh)?;
    Ok(facts)
}

#[cfg(test)]
mod tests {
    use super::*;
    use kapel_journal::{Journal, read_all};
    use serde_json::json;
    use std::path::PathBuf;

    /// A temp folder removed on drop, also when the test fails.
    struct TmpDir(PathBuf);

    impl Drop for TmpDir {
        fn drop(&mut self) {
            drop(std::fs::remove_dir_all(&self.0));
        }
    }

    /// An event of the given kind by a session: a created session carries its number, work its commit.
    fn ev(kind: &str, session: Option<&str>) -> Value {
        let mut event = json!({"seq": 1, "kind": kind, "project": "p", "who": {"role": "program"}});
        if let Some(number) = session {
            event["who"]["session"] = json!(number);
        }
        match kind {
            "session_created" => event["data"] = json!({"number": session}),
            "project_work_committed" => event["commit"] = json!("c1"),
            _ => {}
        }
        event
    }

    /// Writes the events to a real journal, reads it back and asks about reviewer "2" of commit "c1".
    fn ask(name: &str, events: &[Value]) -> Result<ReviewerFacts, Refusal> {
        let dir = TmpDir(std::env::temp_dir().join(format!("kapel-freshness-{}-{name}", std::process::id())));
        std::fs::create_dir_all(&dir.0).unwrap();
        let path = dir.0.join("j.jsonl");
        let mut journal = Journal::open(&path).unwrap();
        for event in events {
            journal.append(serde_json::from_value(event.clone()).unwrap()).unwrap();
        }
        reviewer_facts(&read_all(&path).unwrap().events, "c1", "2")
    }

    fn commit() -> Value {
        ev("project_work_committed", Some("1"))
    }

    fn created(number: &str) -> Value {
        ev("session_created", Some(number))
    }

    #[test]
    fn a_new_reviewer_started_after_the_commit_is_fresh() {
        // What the reviewer does after its start is not history.
        let events = [created("1"), commit(), created("2"), ev("session_init", Some("2"))];
        let facts = ReviewerFacts {
            reviewer_session: "2".into(),
            executor_session: "1".into(),
            reviewer_started_at: 2,
            commit_at: 1,
            history_items: 0,
        };
        assert_eq!(ask("fresh", &events), Ok(facts));
    }

    #[test]
    fn a_missing_commit_author_or_start_is_refused() {
        let mut other = commit();
        other["commit"] = json!("c2");
        assert_eq!(ask("commit", &[other, created("2")]), Err(Refusal::NoCommit));
        // The first event of the commit decides, even if a later one names a session.
        let unnamed = ev("project_work_committed", None);
        let events = [unnamed, commit(), created("2")];
        assert_eq!(ask("author", &events), Err(Refusal::NoAuthorSession));
        let events = [commit(), created("3"), ev("session_init", Some("2"))];
        assert_eq!(ask("start", &events), Err(Refusal::NoReviewerStart));
    }

    #[test]
    fn a_reused_session_is_refused() {
        let same = [ev("project_work_committed", Some("2")), created("2")];
        assert_eq!(ask("same", &same), Err(Refusal::NotFresh(NotFresh::SameSession)));
        let early = [created("2"), commit()];
        let refusal = Err(Refusal::NotFresh(NotFresh::StartedBeforeCommit));
        assert_eq!(ask("early", &early), refusal);
        let used = [commit(), ev("session_init", Some("2")), created("2")];
        assert_eq!(ask("used", &used), Err(Refusal::NotFresh(NotFresh::HasHistory)));
    }
}
