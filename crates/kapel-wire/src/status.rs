//! Plan status moves recorded in the journal.

use crate::base::draft_in;
use kapel_core::core::{Core, CoreError};
use kapel_journal::{Event, Recorded, State, state::STATUS_KIND};
use kapel_model::{Role, UnitStatus};
use kapel_plan::{DoneMissing, MoveError, MoveProof, check_move};
use serde_json::json;
use std::fmt;

/// Checks the move with the plan rules; on success returns the status event draft of the project (R-041, R-099).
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

/// The refused move in plain words.
pub(crate) fn move_words(error: MoveError) -> String {
    match error {
        MoveError::IllegalMove { from, to } => {
            let unit = from.map_or_else(
                || "a unit with no status".to_string(),
                |from| format!("a unit that is {}", from.label()),
            );
            format!("{unit} cannot become {}", to.label())
        }
        MoveError::DoneNotAllowed(missing) => {
            let needs = match missing {
                DoneMissing::Role => "the program to say so",
                DoneMissing::Merge => "a merge",
                DoneMissing::FullRun => "a green full run",
            };
            format!("a unit cannot become done without {needs}")
        }
        MoveError::RoleNotAllowed { role, to } => {
            format!("the {} may not make a unit {}", role.label(), to.label())
        }
    }
}

impl fmt::Display for MoveRecordError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Move(e) => f.write_str(&move_words(*e)),
            Self::Core(e) => e.fmt(f),
        }
    }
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

/// Reads the unit's current status in the project from the core's journal, checks the move and appends it (R-041, R-099).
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

    const NONE: MoveProof = MoveProof {
        merged: false,
        full_run_green: false,
    };

    #[test]
    fn a_legal_move_gives_an_event_that_the_state_fold_shows() {
        let e = status_event_in(
            "p",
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
        assert_eq!(state.status_in("p", "U-1"), Some(UnitStatus::Running));
    }

    #[test]
    fn an_illegal_move_gives_the_error_and_no_event() {
        let r = status_event_in(
            "p",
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
        let r = status_event_in(
            "p",
            "U-1",
            Some(UnitStatus::Merged),
            UnitStatus::Done,
            Role::Program,
            &NONE,
        );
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
            record_move_in(&mut core, "p", "U-1", to, Role::Program, &NONE).unwrap();
        }
        let units = core.units();
        assert_eq!(units.len(), 1);
        assert_eq!(units[0].status, Some(UnitStatus::AtGate));
    }

    #[test]
    fn an_illegal_move_leaves_the_journal_unchanged() {
        let (_dir, mut core) = temp_core("illegal");
        record_move_in(&mut core, "p", "U-1", UnitStatus::InList, Role::Program, &NONE).unwrap();
        let before = std::fs::read(core.path()).unwrap();
        let r = record_move_in(&mut core, "p", "U-1", UnitStatus::Merged, Role::Program, &NONE);
        let after = std::fs::read(core.path()).unwrap();
        assert!(matches!(r, Err(MoveRecordError::Move(MoveError::IllegalMove { .. }))));
        assert_eq!(before, after);
    }

    #[test]
    fn moves_of_one_unit_id_in_two_projects_carry_each_project() {
        let (_dir, mut core) = temp_core("projects");
        let first = record_move_in(&mut core, "p", "U-1", UnitStatus::InList, Role::Program, &NONE).unwrap();
        record_move_in(&mut core, "q", "U-1", UnitStatus::InList, Role::Program, &NONE).unwrap();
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
