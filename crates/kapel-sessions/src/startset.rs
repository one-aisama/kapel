//! Session start set: a session receives the project's system and nothing else (R-005).

use kapel_model::Role;

/// One thing that can be given to a session at start.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum StartItem {
    Rules,
    Plan,
    Permissions,
    Hooks,
    RoleTools,
    OwnerPersonalFile,
    HarnessMemory,
}

/// True for items that belong to the project's system.
pub fn is_system(item: StartItem) -> bool {
    matches!(
        item,
        StartItem::Rules | StartItem::Plan | StartItem::Permissions | StartItem::Hooks | StartItem::RoleTools
    )
}

/// Checks that a start set holds only the project's system; Err names the foreign items.
/// The rule is the same for the center, executors and reviewers.
pub fn check_start_set(_role: Role, items: &[StartItem]) -> Result<(), Vec<StartItem>> {
    let foreign: Vec<StartItem> = items.iter().copied().filter(|i| !is_system(*i)).collect();
    if foreign.is_empty() { Ok(()) } else { Err(foreign) }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn executor_system_only_passes() {
        let items = [
            StartItem::Rules,
            StartItem::Plan,
            StartItem::Permissions,
            StartItem::Hooks,
            StartItem::RoleTools,
        ];
        assert_eq!(check_start_set(Role::Executor, &items), Ok(()));
    }

    #[test]
    fn executor_personal_file_refused() {
        let items = [StartItem::Rules, StartItem::OwnerPersonalFile];
        assert_eq!(
            check_start_set(Role::Executor, &items),
            Err(vec![StartItem::OwnerPersonalFile])
        );
    }

    #[test]
    fn reviewer_harness_memory_refused() {
        let items = [StartItem::HarnessMemory];
        assert_eq!(
            check_start_set(Role::Reviewer, &items),
            Err(vec![StartItem::HarnessMemory])
        );
    }

    #[test]
    fn empty_set_passes() {
        assert_eq!(check_start_set(Role::Executor, &[]), Ok(()));
    }

    #[test]
    fn center_personal_file_refused() {
        let items = [StartItem::Plan, StartItem::OwnerPersonalFile];
        assert_eq!(
            check_start_set(Role::Center, &items),
            Err(vec![StartItem::OwnerPersonalFile])
        );
    }
}
