//! The refusal that keeps a retelling from being asked: a faulty open point, or a no on requirements that have not changed.

use crate::retellshown;
use kapel_journal::Recorded;
use kapel_project::retelling::Retelling;
use kapel_wire::word::words_from_events;
use kapel_word::WordKind;

/// Why the `retelling` is neither asked nor accepted, if it is not.
pub fn refusal(events: &[Recorded], project: &str, requirements: &str, retelling: &Retelling) -> Option<String> {
    if let Some(problem) = retelling.problem() {
        return Some(problem);
    }
    let target = retelling.target();
    let seen = words_from_events(events)
        .iter()
        .any(|w| w.kind == WordKind::View && w.subject.project == project && w.subject.target == target);
    retellshown::unchanged_since_no(events, project, requirements).filter(|_| !seen)
}

#[cfg(test)]
mod tests;
