//! Plan status moves recorded in the journal.

use crate::base::draft_in;
use kapel_core::core::{Core, CoreError};
use kapel_journal::{Event, Recorded, State, state::STATUS_KIND};
use kapel_model::{Role, UnitStatus};
use kapel_plan::{MoveError, MoveProof, check_move};
use serde_json::json;

/// Checks the move with the plan rules; on success returns the status event draft (R-041, R-099).
pub fn status_event(
    unit: &str,
    current: Option<UnitStatus>,
    to: UnitStatus,
    who: Role,
    proof: &MoveProof,
) -> Result<Event, MoveError> {
    status_event_in("kapel", unit, current, to, who, proof)
}

/// [`status_event`] for a unit of the given project.
pub fn status_event_in(
    project: &str,
    unit: &str,
    current: Option<UnitStatus>,
    to: UnitStatus,
    who: Role,
    proof: &MoveProof,
) -> Result<Event, MoveError> {
    check_move(current, to, who, proof)?;
    let data = json!({ "status": to });
    Ok(draft_in(project, STATUS_KIND, who, Some(unit), data))
}

/// Why a status move was not recorded.
#[derive(Debug)]
pub enum MoveRecordError {
    Move(MoveError),
    Core(CoreError),
}

impl From<MoveError> for MoveRecordError {
    fn from(e: MoveError) -> Self {
        Self::Move(e)
    }
}

impl From<CoreError> for MoveRecordError {
    fn from(e: CoreError) -> Self {
        Self::Core(e)
    }
}

/// Reads the unit's current status from the core's journal, checks the move and appends it (R-041, R-099).
pub fn record_move(
    core: &mut Core,
    unit: &str,
    to: UnitStatus,
    who: Role,
    proof: &MoveProof,
) -> Result<Recorded, MoveRecordError> {
    record_move_in(core, "kapel", unit, to, who, proof)
}

/// [`record_move`] writing the given project; the current status is still read by unit id alone.
pub fn record_move_in(
    core: &mut Core,
    project: &str,
    unit: &str,
    to: UnitStatus,
    who: Role,
    proof: &MoveProof,
) -> Result<Recorded, MoveRecordError> {
    let current = State::from_events(core.events_after(0)).status_in(project, unit);
    let event = status_event_in(project, unit, current, to, who, proof)?;
    Ok(core.record(event)?.clone())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testdir::TestDir;
    use kapel_journal::{Journal, State};
    use kapel_plan::DoneMissing;

    const NONE: MoveProof = MoveProof {
        merged: false,
        full_run_green: false,
    };

    #[test]
    fn a_legal_move_gives_an_event_that_the_state_fold_shows() {
        let e = status_event(
            "U-1",
            Some(UnitStatus::InList),
            UnitStatus::Running,
            Role::Program,
            &NONE,
        )
        .unwrap();
        assert_eq!(e.data, Some(json!({"status": "running"})));
        let dir = TestDir::new("status", "fold").unwrap();
        let mut journal = Journal::open(&dir.join("journal.jsonl")).unwrap();
        let rec = journal.append(Event { seq: 1, ..e }).unwrap();
        let state = State::from_events(&[rec]);
        assert_eq!(state.status("U-1"), Some(UnitStatus::Running));
    }

    #[test]
    fn an_illegal_move_gives_the_error_and_no_event() {
        let r = status_event(
            "U-1",
            Some(UnitStatus::InList),
            UnitStatus::Merged,
            Role::Program,
            &NONE,
        );
        let err = MoveError::IllegalMove {
            from: Some(UnitStatus::InList),
            to: UnitStatus::Merged,
        };
        assert_eq!(r.err(), Some(err));
    }

    #[test]
    fn done_without_proof_gives_the_error_and_no_event() {
        let r = status_event("U-1", Some(UnitStatus::Merged), UnitStatus::Done, Role::Program, &NONE);
        assert_eq!(r.err(), Some(MoveError::DoneNotAllowed(DoneMissing::Merge)));
    }

    fn temp_core(name: &str) -> (TestDir, Core) {
        let dir = TestDir::new("status", name).unwrap();
        let core = Core::open(&dir.join("journal.jsonl")).unwrap();
        (dir, core)
    }

    #[test]
    fn recorded_moves_show_in_the_core_units() {
        let (_dir, mut core) = temp_core("moves");
        for to in [UnitStatus::InList, UnitStatus::Running, UnitStatus::AtGate] {
            record_move(&mut core, "U-1", to, Role::Program, &NONE).unwrap();
        }
        let units = core.units();
        assert_eq!(units.len(), 1);
        assert_eq!(units[0].status, Some(UnitStatus::AtGate));
    }

    #[test]
    fn an_illegal_move_leaves_the_journal_unchanged() {
        let (_dir, mut core) = temp_core("illegal");
        record_move(&mut core, "U-1", UnitStatus::InList, Role::Program, &NONE).unwrap();
        let before = std::fs::read(core.path()).unwrap();
        let r = record_move(&mut core, "U-1", UnitStatus::Merged, Role::Program, &NONE);
        let after = std::fs::read(core.path()).unwrap();
        assert!(matches!(r, Err(MoveRecordError::Move(MoveError::IllegalMove { .. }))));
        assert_eq!(before, after);
    }

    #[test]
    fn moves_of_one_unit_id_in_two_projects_carry_each_project() {
        let (_dir, mut core) = temp_core("projects");
        let first = record_move_in(&mut core, "p", "U-1", UnitStatus::InList, Role::Program, &NONE).unwrap();
        let second = record_move_in(&mut core, "q", "U-1", UnitStatus::Running, Role::Program, &NONE).unwrap();
        assert_eq!(
            (first.event().project.as_str(), second.event().project.as_str()),
            ("p", "q")
        );
        let state = State::from_events(core.events_after(0));
        assert_eq!(state.status_in("p", "U-1"), Some(UnitStatus::InList));
        assert_eq!(state.status_in("q", "U-1"), Some(UnitStatus::Running));
    }
}
