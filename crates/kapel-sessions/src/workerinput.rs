//! Worker start input: an executor or reviewer gets the task and not the owner's conversation (R-005).

use kapel_model::Role;

/// One thing that can be handed to a session as its start input.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum WorkerInput {
    Task,
    OwnerLatestMessage,
    OwnerConversation,
    SpawnerLatestMessage,
}

/// Why a worker start input is refused.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum InputError {
    /// The task is missing.
    MissingTask,
    /// Inputs a worker must not get.
    Foreign(Vec<WorkerInput>),
}

/// Checks that a worker (executor or reviewer) gets exactly the task; the center is not restricted.
pub fn check_worker_input(role: Role, inputs: &[WorkerInput]) -> Result<(), InputError> {
    if !matches!(role, Role::Executor | Role::Reviewer) {
        return Ok(());
    }
    let foreign: Vec<WorkerInput> = inputs.iter().copied().filter(|i| *i != WorkerInput::Task).collect();
    if !foreign.is_empty() {
        return Err(InputError::Foreign(foreign));
    }
    if inputs.contains(&WorkerInput::Task) {
        Ok(())
    } else {
        Err(InputError::MissingTask)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn task_only_passes() {
        assert_eq!(check_worker_input(Role::Executor, &[WorkerInput::Task]), Ok(()));
    }

    #[test]
    fn task_plus_owner_message_refused() {
        let inputs = [WorkerInput::Task, WorkerInput::OwnerLatestMessage];
        assert_eq!(
            check_worker_input(Role::Reviewer, &inputs),
            Err(InputError::Foreign(vec![WorkerInput::OwnerLatestMessage]))
        );
    }

    #[test]
    fn no_task_refused() {
        assert_eq!(check_worker_input(Role::Executor, &[]), Err(InputError::MissingTask));
    }

    #[test]
    fn center_is_not_restricted() {
        let inputs = [WorkerInput::OwnerConversation, WorkerInput::SpawnerLatestMessage];
        assert_eq!(check_worker_input(Role::Center, &inputs), Ok(()));
    }
}
