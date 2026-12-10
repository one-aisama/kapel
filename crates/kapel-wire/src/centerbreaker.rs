//! Circuit breaker of center calls of a project: too many calls in a short time trip it.

use kapel_journal::Recorded;

/// More calls than this within the window trip the breaker.
const MAX_CALLS: usize = 3;
/// The window of the count, by the recorded time of the calls.
const WINDOW_MS: u64 = 5 * 60 * 1000;

/// The distinct case subjects of the project's calls when it is tripped at `now_ms`; `None` when it is not.
/// Counts `center_called` events within the window after the latest `center_decision` of the project and
/// after the event `after_seq`.
pub fn tripped(events: &[Recorded], project: &str, now_ms: u64, after_seq: u64) -> Option<Vec<String>> {
    let mine: Vec<&Recorded> = events.iter().filter(|r| r.event().project == project).collect();
    let decided = mine.iter().rposition(|r| r.event().kind == "center_decision");
    let calls: Vec<&&Recorded> = mine
        .iter()
        .skip(decided.map_or(0, |at| at + 1))
        .filter(|r| r.event().kind == "center_called" && r.event().seq > after_seq && r.at_ms() + WINDOW_MS >= now_ms)
        .collect();
    if calls.len() <= MAX_CALLS {
        return None;
    }
    let mut cases: Vec<String> = Vec::new();
    for unit in calls.iter().filter_map(|r| r.event().unit.clone()) {
        if !cases.contains(&unit) {
            cases.push(unit);
        }
    }
    Some(cases)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::base::draft_in;
    use crate::testdir::TestDir;
    use kapel_core::core::Core;
    use kapel_model::Role;
    use serde_json::json;
    use std::time::Duration;

    type R<T = ()> = Result<T, Box<dyn std::error::Error>>;

    /// Records an event of the project about the unit and returns its recorded time; times differ by a few ms.
    fn note(core: &mut Core, project: &str, kind: &str, unit: &str) -> R<u64> {
        std::thread::sleep(Duration::from_millis(3));
        let recorded = core.record(draft_in(project, kind, Role::Center, Some(unit), json!({})))?;
        Ok(recorded.at_ms())
    }

    fn open(name: &str) -> R<(TestDir, Core)> {
        let dir = TestDir::new("centerbreaker", name)?;
        let core = Core::open(&dir.join("j.jsonl"))?;
        Ok((dir, core))
    }

    #[test]
    fn three_calls_do_not_trip_and_four_name_the_cases() -> R {
        let (_dir, mut core) = open("count")?;
        let first = note(&mut core, "p", "center_called", "A")?;
        note(&mut core, "p", "center_called", "B")?;
        let third = note(&mut core, "p", "center_called", "A")?;
        assert_eq!(tripped(core.events_after(0), "p", third, 0), None);
        note(&mut core, "p", "center_called", "C")?;
        let want = Some(vec!["A".to_string(), "B".to_string(), "C".to_string()]);
        assert_eq!(tripped(core.events_after(0), "p", first + WINDOW_MS, 0), want);
        Ok(())
    }

    #[test]
    fn calls_spread_over_more_than_five_minutes_do_not_trip() -> R {
        let (_dir, mut core) = open("spread")?;
        let first = note(&mut core, "p", "center_called", "A")?;
        for unit in ["B", "C", "D"] {
            note(&mut core, "p", "center_called", unit)?;
        }
        assert_eq!(tripped(core.events_after(0), "p", first + WINDOW_MS + 1, 0), None);
        Ok(())
    }

    #[test]
    fn a_decision_clears_and_another_project_does_not_count() -> R {
        let (_dir, mut core) = open("decision")?;
        let mut at = 0;
        for unit in ["A", "B", "C", "D"] {
            at = note(&mut core, "p", "center_called", unit)?;
        }
        assert!(tripped(core.events_after(0), "p", at, 0).is_some());
        assert_eq!(tripped(core.events_after(0), "q", at, 0), None);
        note(&mut core, "p", "center_decision", "D")?;
        assert_eq!(tripped(core.events_after(0), "p", at, 0), None);
        Ok(())
    }

    #[test]
    fn only_calls_after_the_lower_bound_seq_count() -> R {
        let (_dir, mut core) = open("bound")?;
        let mut at = 0;
        for unit in ["A", "B", "C", "D"] {
            at = note(&mut core, "p", "center_called", unit)?;
        }
        let bound = core.events_after(0).last().map_or(0, |r| r.event().seq);
        assert!(tripped(core.events_after(0), "p", at, 0).is_some());
        assert_eq!(tripped(core.events_after(0), "p", at, bound), None);
        for unit in ["E", "F", "G", "H"] {
            at = note(&mut core, "p", "center_called", unit)?;
        }
        let want = Some(vec!["E".to_string(), "F".to_string(), "G".to_string(), "H".to_string()]);
        assert_eq!(tripped(core.events_after(0), "p", at, bound), want);
        Ok(())
    }
}
