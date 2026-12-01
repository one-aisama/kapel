//! The units that wait for the center, read from the journal (R-014, R-091, R-119).

use crate::linestart::open_run;
use kapel_journal::{Recorded, State, state::STATUS_KIND};
use kapel_metrics::kind::RUN_FINISHED;
use kapel_model::UnitStatus;
use kapel_plan::PlanFile;

/// Why a unit waits for the center.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CaseKind {
    Stuck,
    RunFailed,
    RolledBack,
}

impl CaseKind {
    pub fn name(self) -> &'static str {
        match self {
            Self::Stuck => "stuck",
            Self::RunFailed => "run_failed",
            Self::RolledBack => "rolled_back",
        }
    }
}

/// A unit that waits for the center; `seq` is the journal seq of the event that made the case.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Case {
    pub unit: String,
    pub kind: CaseKind,
    pub seq: u64,
}

/// The open cases of the project: at most one per plan unit, in plan order.
pub fn open_cases(events: &[Recorded], project: &str, plan: &PlanFile) -> Vec<Case> {
    let state = State::from_events(events);
    let handled = |case: &Case| {
        events.iter().map(Recorded::event).any(|e| {
            matches!(e.kind.as_str(), "center_decision" | "center_gave_up")
                && e.project == project
                && e.unit.as_deref() == Some(case.unit.as_str())
                && e.cause == Some(case.seq)
        })
    };
    let units = plan.units.iter();
    let cases = units.filter_map(|u| case_of(events, &u.id, state.status(&u.id)?));
    cases.filter(|case| !handled(case)).collect()
}

/// The case of one unit, handled or not.
fn case_of(events: &[Recorded], unit: &str, status: UnitStatus) -> Option<Case> {
    let latest = |kind: &str| {
        let mut back = events.iter().rev().map(Recorded::event);
        let found = back.find(|e| e.kind == kind && e.unit.as_deref() == Some(unit));
        found.map(|e| e.seq)
    };
    let moved = latest(STATUS_KIND)?;
    let (kind, seq) = match status {
        UnitStatus::Stuck => (CaseKind::Stuck, moved),
        UnitStatus::RolledBack => (CaseKind::RolledBack, moved),
        UnitStatus::Running | UnitStatus::AtGate if open_run(events, unit).is_none() => {
            (CaseKind::RunFailed, moved.max(latest(RUN_FINISHED)?))
        }
        _ => return None,
    };
    let unit = unit.to_string();
    Some(Case { unit, kind, seq })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::base::draft;
    use crate::runevents::{record_run_finished, record_run_started};
    use crate::status::record_move;
    use crate::testdir::TestDir;
    use UnitStatus::{AtGate, InList, InMergeQueue, Merged, RolledBack, Running, Stuck};
    use kapel_core::core::Core;
    use kapel_model::{Role, RunOutcome};
    use kapel_plan::{MoveProof, parse_plan};
    use kapel_runs::run::RunId;
    use serde_json::json;

    type R<T = ()> = Result<T, Box<dyn std::error::Error>>;

    fn journal(name: &str) -> R<(TestDir, Core)> {
        let dir = TestDir::new("centercase", name)?;
        let core = Core::open(&dir.join("j.jsonl"))?;
        Ok((dir, core))
    }

    /// Moves the unit along `path`; gives the seq of the last status event.
    fn moves(core: &mut Core, unit: &str, path: &[UnitStatus]) -> R<u64> {
        let proof = MoveProof {
            merged: false,
            full_run_green: false,
        };
        let mut seq = 0;
        for to in path {
            let moved = record_move(core, unit, *to, Role::Program, &proof).map_err(|e| format!("{e:?}"))?;
            seq = moved.event().seq;
        }
        Ok(seq)
    }

    /// The open cases as "unit kind seq"; the plan lists U-2 before U-1.
    fn cases(core: &Core, project: &str) -> R<Vec<String>> {
        let unit = |id| format!("[[unit]]\nid='{id}'\nitem='P'\ntitle='t'\nfiles=[]\nsize=1\nwhat='w'\n");
        let plan = parse_plan(&format!("wave=1\n{}{}", unit("U-2"), unit("U-1"))).map_err(|e| format!("{e:?}"))?;
        let found = open_cases(core.events_after(0), project, &plan).into_iter();
        Ok(found
            .map(|c| format!("{} {} {}", c.unit, c.kind.name(), c.seq))
            .collect())
    }

    #[test]
    fn stuck_and_rolled_back_units_are_cases_in_plan_order() -> R {
        let (_dir, mut core) = journal("status")?;
        let stuck = moves(&mut core, "U-1", &[InList, Running, Stuck])?;
        let path = [InList, Running, AtGate, InMergeQueue, Merged, RolledBack];
        let back = moves(&mut core, "U-2", &path)?;
        let want = [format!("U-2 rolled_back {back}"), format!("U-1 stuck {stuck}")];
        // Status events are not filtered by project.
        assert_eq!(cases(&core, "other")?, want);
        Ok(())
    }

    #[test]
    fn a_finished_run_is_a_failed_one_only_without_an_open_run() -> R {
        let (_dir, mut core) = journal("run")?;
        moves(&mut core, "U-1", &[InList, Running])?;
        assert!(cases(&core, "kapel")?.is_empty());
        for run in [RunId(1), RunId(2)] {
            record_run_started(&mut core, "kapel", run, "U-1", "d")?;
            assert!(cases(&core, "kapel")?.is_empty());
            record_run_finished(&mut core, "kapel", run, "U-1", Some("d"), RunOutcome::NoResult)?;
            let finished = core.next_seq()? - 1;
            assert_eq!(cases(&core, "kapel")?, [format!("U-1 run_failed {finished}")]);
        }
        let gate = moves(&mut core, "U-1", &[AtGate])?;
        assert_eq!(cases(&core, "kapel")?, [format!("U-1 run_failed {gate}")]);
        record_run_started(&mut core, "kapel", RunId(3), "U-1", "d")?;
        assert!(cases(&core, "kapel")?.is_empty());
        Ok(())
    }

    #[test]
    fn a_case_is_handled_only_by_a_matching_center_event() -> R {
        let (_dir, mut core) = journal("handled")?;
        let first = moves(&mut core, "U-1", &[InList, Running, Stuck])?;
        for kind in ["center_decision", "center_gave_up"] {
            let seq = moves(&mut core, "U-1", &[InList, Running, Stuck])?;
            let open = [format!("U-1 stuck {seq}")];
            for (event_kind, project, unit, cause, handles) in [
                ("note", "kapel", "U-1", Some(seq), false),
                (kind, "other", "U-1", Some(seq), false),
                (kind, "kapel", "U-2", Some(seq), false),
                (kind, "kapel", "U-1", Some(first), false),
                (kind, "kapel", "U-1", Some(seq), true),
            ] {
                let mut event = draft(event_kind, Role::Program, Some(unit), json!({}));
                (event.project, event.cause) = (project.to_string(), cause);
                core.record(event)?;
                let want: &[String] = if handles { &[] } else { &open };
                assert_eq!(cases(&core, "kapel")?, want, "{event_kind} {project} {unit} {cause:?}");
            }
        }
        Ok(())
    }
}
