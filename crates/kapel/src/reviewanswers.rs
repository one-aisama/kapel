//! The readable answer of a reviewer, kept in the journal so that a restart does not lose it (R-057, R-099).

use kapel_core::core::Core;
use kapel_journal::Recorded;
use serde_json::json;

use crate::recover::program_event;

const KIND: &str = "review_answered";

/// One journaled answer of a reviewer.
#[derive(Debug, Clone, PartialEq)]
pub struct Answer {
    pub session: String,
    pub passed: bool,
    pub reasons: String,
}

/// Journals the answer of `reviewer` about `commit`; `second` marks the reviewer of weakened tests.
#[allow(clippy::too_many_arguments, reason = "the plain fields of one event")]
pub fn record(
    core: &mut Core,
    project: &str,
    unit: &str,
    commit: &str,
    reviewer: &str,
    second: bool,
    passed: bool,
    reasons: &str,
) {
    let mut event = program_event(project, KIND, Some(unit));
    event.commit = Some(commit.to_owned());
    event.data = Some(json!({"session": reviewer, "second": second, "passed": passed, "reasons": reasons}));
    crate::reviews::record(core, event);
}

/// The last first and the last second answer about `commit` since the unit's last hand-in.
pub fn read(events: &[Recorded], project: &str, unit: &str, commit: &str) -> (Option<Answer>, Option<Answer>) {
    let (mut first, mut second) = (None, None);
    let own = events.iter().rev().map(Recorded::event);
    let own = own.filter(|e| e.project == project && e.unit.as_deref() == Some(unit));
    for event in own.take_while(|e| e.kind != "result_handed_in") {
        if event.kind != KIND || event.commit.as_deref() != Some(commit) {
            continue;
        }
        let Some(data) = &event.data else { continue };
        let (Some(session), Some(is_second), Some(passed), Some(reasons)) = (
            data["session"].as_str(),
            data["second"].as_bool(),
            data["passed"].as_bool(),
            data["reasons"].as_str(),
        ) else {
            continue;
        };
        let found = if is_second { &mut second } else { &mut first };
        found.get_or_insert_with(|| Answer {
            session: session.to_owned(),
            passed,
            reasons: reasons.to_owned(),
        });
    }
    (first, second)
}
