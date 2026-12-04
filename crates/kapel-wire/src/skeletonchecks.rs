//! The checks of the skeleton step of a project's current system (R-145, R-110).

use crate::systemchecks::SystemCheck;
use crate::systemword::{JournalSystemsError, systems_from_journal};
use kapel_env::checkscope::{ScopeError, Step, read_scope};
use kapel_env::class::ElementKind;
use kapel_journal::Recorded;
use kapel_project::projectsystem::current_system;

/// Why the skeleton checks of a project cannot be told.
#[derive(Debug, thiserror::Error)]
pub enum SkeletonChecksError {
    #[error("the systems in the journal cannot be trusted: {0:?}")]
    History(JournalSystemsError),
    #[error("the system of the project is not known: {0}")]
    Unknown(String),
    #[error("the scope of the check {check} cannot be read: {error}")]
    Scope { check: String, error: ScopeError },
}

/// The enabled checks of the skeleton step, in package order, of the current content of the system
/// the owner chose for the project. Empty when the project has no system.
pub fn skeleton_checks(project: &str, events: &[Recorded]) -> Result<Vec<SystemCheck>, SkeletonChecksError> {
    let Some(name) = current_system(project, events) else {
        return Ok(Vec::new());
    };
    let store = systems_from_journal(events).map_err(SkeletonChecksError::History)?;
    let Some(entry) = store.get(&name) else {
        return Err(SkeletonChecksError::Unknown(name));
    };
    let mut checks = Vec::new();
    for element in &entry.system().package.elements {
        if element.kind != ElementKind::Check || !element.enabled {
            continue;
        }
        let scope = read_scope(&element.text).map_err(|error| SkeletonChecksError::Scope {
            check: element.id.clone(),
            error,
        })?;
        if scope.step == Step::Skeleton {
            checks.push(SystemCheck {
                id: element.id.clone(),
                script: element.text.clone(),
            });
        }
    }
    Ok(checks)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_project_without_a_system_gives_no_skeleton_checks() {
        let got = skeleton_checks("p", &[]);
        assert!(matches!(&got, Ok(checks) if checks.is_empty()), "{got:?}");
    }
}
