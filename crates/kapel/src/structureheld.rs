//! The structure texts that failed their review since the step last passed, and the owner's word on them (R-109, R-124).

use crate::basereviewrounds::{STRUCTURE_FAILED, structure_failed_rounds};
use crate::wire_steps::structure_target;
use kapel_journal::Recorded;
use kapel_wire::word::words_from_events;
use kapel_word::{OwnerWord, Verdict, WordKind};

/// The digests of the structure texts of the failed rounds that still count, the last one first.
pub fn failed_digests<'a>(events: &'a [Recorded], project: &str) -> Vec<&'a str> {
    events
        .iter()
        .rev()
        .map(Recorded::event)
        .filter(|e| e.project == project && e.kind == STRUCTURE_FAILED)
        .take(structure_failed_rounds(events, project))
        .filter_map(|e| e.data.as_ref()?["structure_sha256"].as_str())
        .collect()
}

/// Whether the owner said yes on any of these texts; this ends the review of the step, whatever the file holds.
pub fn accepted(events: &[Recorded], project: &str) -> bool {
    let targets: Vec<String> = failed_digests(events, project)
        .into_iter()
        .map(structure_target)
        .collect();
    words_from_events(events).iter().any(|w| {
        w.kind == WordKind::View
            && w.subject.project == project
            && targets.contains(&w.subject.target)
            && w.verdict == Some(Verdict::Yes)
    })
}

/// The owner's latest word on `target` since the last failed round when it is a no.
pub fn refusal(events: &[Recorded], project: &str, target: &str) -> Option<OwnerWord> {
    let failed = |r: &Recorded| r.event().project == project && r.event().kind == STRUCTURE_FAILED;
    let since = events.iter().rposition(failed).unwrap_or(0);
    words_from_events(&events[since..])
        .into_iter()
        .rev()
        .find(|w| w.kind == WordKind::View && w.subject.project == project && w.subject.target == target)
        .filter(|w| w.verdict == Some(Verdict::No))
}

/// Whether the owner's latest word on `target` since the last failed round is a no.
pub fn refused(events: &[Recorded], project: &str, target: &str) -> bool {
    refusal(events, project, target).is_some()
}
