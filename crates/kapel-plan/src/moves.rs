//! Unit status moves as a pure check (R-041, R-044).
use kapel_model::{Role, UnitStatus as S};

/// Facts the program holds about a unit when a move is requested.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct MoveProof {
    pub merged: bool,
    pub full_run_green: bool,
}

/// What is missing for a move to Done.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DoneMissing {
    Role,
    Merge,
    FullRun,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MoveError {
    IllegalMove { from: Option<S>, to: S },
    DoneNotAllowed(DoneMissing),
    RoleNotAllowed { role: Role, to: S },
}

// Legal moves (from -> to). None counts as InList, but its only move is to InList.
//
// | from         | to                                   |
// |--------------|--------------------------------------|
// | InList       | WaitsSlot, Running, Dropped          |
// | WaitsSlot    | Running, InList, Dropped             |
// | Running      | AtGate, WaitsAnswer, Stuck, Dropped  |
// | WaitsAnswer  | Running, Dropped                     |
// | AtGate       | InMergeQueue, Running, Stuck         |
// | InMergeQueue | Merged, Running, Dropped             |
// | Merged       | Done, RolledBack                     |
// | Done         | RolledBack                           |
// | RolledBack   | InList, Dropped                      |
// | Stuck        | InList, Dropped                      |
// | Dropped      | (final, R-044)                       |
fn is_legal(from: Option<S>, to: S) -> bool {
    let Some(from) = from else {
        return to == S::InList;
    };
    matches!(
        (from, to),
        (S::InList, S::WaitsSlot | S::Running | S::Dropped)
            | (S::WaitsSlot, S::Running | S::InList | S::Dropped)
            | (S::Running, S::AtGate | S::WaitsAnswer | S::Stuck | S::Dropped)
            | (S::WaitsAnswer, S::Running | S::Dropped)
            | (S::AtGate, S::InMergeQueue | S::Running | S::Stuck)
            | (S::InMergeQueue, S::Merged | S::Running | S::Dropped)
            | (S::Merged, S::Done | S::RolledBack)
            | (S::Done, S::RolledBack)
            | (S::RolledBack, S::InList | S::Dropped)
            | (S::Stuck, S::InList | S::Dropped)
    )
}

/// Checks one status move: legal pair, then who may record it, then the proofs for Done.
pub fn check_move(from: Option<S>, to: S, who: Role, proof: &MoveProof) -> Result<(), MoveError> {
    if !is_legal(from, to) {
        return Err(MoveError::IllegalMove { from, to });
    }
    let allowed = match to {
        S::Done => {
            if who != Role::Program {
                return Err(MoveError::DoneNotAllowed(DoneMissing::Role));
            }
            if !proof.merged {
                return Err(MoveError::DoneNotAllowed(DoneMissing::Merge));
            }
            if !proof.full_run_green {
                return Err(MoveError::DoneNotAllowed(DoneMissing::FullRun));
            }
            true
        }
        S::Merged | S::RolledBack => matches!(who, Role::Program | Role::Center),
        S::Stuck => matches!(who, Role::Program | Role::Center),
        S::Dropped => matches!(who, Role::Center | Role::Owner),
        _ => true,
    };
    if allowed {
        Ok(())
    } else {
        Err(MoveError::RoleNotAllowed { role: who, to })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const NONE: MoveProof = MoveProof {
        merged: false,
        full_run_green: false,
    };
    const ALL: MoveProof = MoveProof {
        merged: true,
        full_run_green: true,
    };

    #[test]
    fn legal_moves_pass() {
        let legal = [
            (None, S::InList),
            (Some(S::InList), S::WaitsSlot),
            (Some(S::WaitsSlot), S::Running),
            (Some(S::Running), S::AtGate),
            (Some(S::AtGate), S::InMergeQueue),
            (Some(S::InMergeQueue), S::Merged),
            (Some(S::Merged), S::Done),
            (Some(S::Done), S::RolledBack),
            (Some(S::RolledBack), S::InList),
            (Some(S::Stuck), S::InList),
        ];
        for (from, to) in legal {
            assert_eq!(check_move(from, to, Role::Program, &ALL), Ok(()), "{from:?} {to:?}");
        }
    }

    #[test]
    fn illegal_moves_are_rejected() {
        let illegal = [
            (None, S::Running),
            (Some(S::InList), S::Done),
            (Some(S::Running), S::Merged),
            (Some(S::AtGate), S::Dropped),
            (Some(S::Dropped), S::InList),
            (Some(S::Dropped), S::Dropped),
        ];
        for (from, to) in illegal {
            let err = MoveError::IllegalMove { from, to };
            assert_eq!(check_move(from, to, Role::Center, &ALL), Err(err));
        }
    }

    #[test]
    fn done_needs_program_merge_and_green_run() {
        let from = Some(S::Merged);
        let not_done = |who, proof| check_move(from, S::Done, who, proof);
        let missing = |m| Err(MoveError::DoneNotAllowed(m));
        assert_eq!(not_done(Role::Executor, &ALL), missing(DoneMissing::Role));
        assert_eq!(not_done(Role::Program, &NONE), missing(DoneMissing::Merge));
        let merged = MoveProof {
            merged: true,
            full_run_green: false,
        };
        assert_eq!(not_done(Role::Program, &merged), missing(DoneMissing::FullRun));
        assert_eq!(not_done(Role::Program, &ALL), Ok(()));
    }

    #[test]
    fn restricted_roles_are_refused() {
        let err = MoveError::RoleNotAllowed {
            role: Role::Reviewer,
            to: S::Stuck,
        };
        assert_eq!(check_move(Some(S::Running), S::Stuck, Role::Reviewer, &ALL), Err(err));
        assert!(check_move(Some(S::Running), S::Dropped, Role::Program, &ALL).is_err());
        assert!(check_move(Some(S::Running), S::Dropped, Role::Owner, &ALL).is_ok());
    }
}
