//! Which sub-centers are running and which of them are at a safe point to stop (R-016, R-039).

use crate::active::active_now;
use kapel_journal::Recorded;
use kapel_model::Role;
use kapel_sessions::{Registry, SessionState};

/// The numbers of the project's sub-centers whose sessions have not ended.
pub fn running(events: &[Recorded], project: &str) -> Vec<String> {
    let registry = Registry::from_events(events);
    (registry.list().into_iter())
        .filter(|e| e.project == project && !e.state.is_some_and(SessionState::is_terminal))
        .filter(|e| e.record.role == Role::Center && e.record.started_by.is_some())
        .map(|e| e.record.number.clone())
        .collect()
}

/// The running sub-centers that started no line, run or merge which is still active.
pub fn idle(events: &[Recorded], project: &str) -> Vec<String> {
    let active = active_now(events);
    let mut list = running(events, project);
    list.retain(|number| !active.iter().any(|a| &a.started_by == number));
    list
}
