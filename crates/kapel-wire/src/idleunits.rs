//! Units in a working status with no journal event of their own for longer than the threshold (R-119, R-106).

use crate::silence::last_movement;
use kapel_journal::Recorded;
use kapel_model::UnitStatus;

/// The ids of the units of the project that are running or wait for an answer and whose latest own
/// event is older at `now_ms` than `minutes`, in the order of `statuses`; a unit with no event is skipped.
pub fn idle_units(
    events: &[Recorded],
    project: &str,
    statuses: &[(String, UnitStatus)],
    now_ms: u64,
    minutes: u64,
) -> Vec<String> {
    let limit_ms = minutes.saturating_mul(60_000);
    let working = |s: &UnitStatus| matches!(s, UnitStatus::Running | UnitStatus::WaitsAnswer);
    let idle = |id: &str| {
        let last = last_movement(events, project, id);
        last.is_some_and(|at| now_ms.saturating_sub(at) > limit_ms)
    };
    let of_working = statuses.iter().filter(|(_, s)| working(s));
    of_working
        .filter(|(id, _)| idle(id))
        .map(|(id, _)| id.clone())
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::base::draft_in;
    use crate::testdir::TestDir;
    use kapel_core::core::Core;
    use kapel_model::Role;
    use serde_json::json;

    type R = Result<(), Box<dyn std::error::Error>>;

    fn statuses(list: &[(&str, UnitStatus)]) -> Vec<(String, UnitStatus)> {
        list.iter().map(|(id, s)| (id.to_string(), *s)).collect()
    }

    fn journal(name: &str, units: &[(&str, &str)]) -> Result<(TestDir, Core), Box<dyn std::error::Error>> {
        let dir = TestDir::new("idleunits", name)?;
        let mut core = Core::open(&dir.join("j.jsonl"))?;
        for (project, unit) in units {
            core.record(draft_in(project, "tick", Role::Program, Some(unit), json!({})))?;
        }
        Ok((dir, core))
    }

    fn last_at(core: &Core) -> u64 {
        core.events_after(0).last().map_or(0, Recorded::at_ms)
    }

    #[test]
    fn found_only_above_the_threshold() -> R {
        let (_dir, core) = journal("threshold", &[("p", "U-1")])?;
        let at = last_at(&core);
        let list = statuses(&[("U-1", UnitStatus::Running)]);
        assert!(idle_units(core.events_after(0), "p", &list, at + 3_600_000, 60).is_empty());
        let found = idle_units(core.events_after(0), "p", &list, at + 3_600_001, 60);
        assert_eq!(found, ["U-1"]);
        assert!(idle_units(core.events_after(0), "p", &list, at + 3_600_001, 61).is_empty());
        Ok(())
    }

    #[test]
    fn only_working_statuses_of_the_project_with_events_count() -> R {
        let (_dir, core) = journal("kinds", &[("p", "U-1"), ("p", "U-2"), ("p", "U-3"), ("q", "U-4")])?;
        let list = statuses(&[
            ("U-1", UnitStatus::WaitsAnswer),
            ("U-2", UnitStatus::AtGate),
            ("U-3", UnitStatus::Running),
            ("U-4", UnitStatus::Running),
            ("U-5", UnitStatus::Running),
        ]);
        let found = idle_units(core.events_after(0), "p", &list, last_at(&core) + 9_000_000, 60);
        assert_eq!(found, ["U-1", "U-3"]);
        Ok(())
    }

    #[test]
    fn a_later_event_of_the_unit_moves_it_out_of_the_list() -> R {
        let (_dir, mut core) = journal("moved", &[("p", "U-1"), ("p", "U-2")])?;
        let at = last_at(&core);
        std::thread::sleep(std::time::Duration::from_millis(5));
        core.record(draft_in("p", "tick", Role::Program, Some("U-2"), json!({})))?;
        let list = statuses(&[("U-1", UnitStatus::Running), ("U-2", UnitStatus::Running)]);
        let now = last_at(&core) + 3_600_000;
        assert!(last_at(&core) > at);
        assert_eq!(idle_units(core.events_after(0), "p", &list, now, 60), ["U-1"]);
        Ok(())
    }
}
