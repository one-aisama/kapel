//! Plan status moves recorded in the journal.

use crate::base::draft;
use kapel_journal::{Event, state::STATUS_KIND};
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
    check_move(current, to, who, proof)?;
    Ok(draft(STATUS_KIND, who, Some(unit), json!({ "status": to })))
}

#[cfg(test)]
mod tests {
    use super::*;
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
        let dir = std::env::temp_dir().join(format!("kapel-wire-status-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let mut journal = Journal::open(&dir.join("journal.jsonl")).unwrap();
        let rec = journal.append(Event { seq: 1, ..e }).unwrap();
        let state = State::from_events(&[rec]);
        std::fs::remove_dir_all(&dir).unwrap();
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
}
