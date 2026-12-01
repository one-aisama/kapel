//! The overview group of a session: needs the owner, working, waiting, finished (R-139).

use kapel_model::Role;

use crate::decision::{Asker, Route, route_question};
use crate::state::SessionState;

/// A group of the session overview; the declared order is the display order.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum Group {
    NeedsOwner,
    Working,
    Waiting,
    Finished,
}

/// Every group in display order.
pub const ALL: [Group; 4] = [Group::NeedsOwner, Group::Working, Group::Waiting, Group::Finished];

/// The Claude Code tool by which a model asks a question; it arrives as a can_use_tool request.
pub const QUESTION_TOOL: &str = "AskUserQuestion";

impl Group {
    /// English display label; translations come with the interface.
    pub fn label(self) -> &'static str {
        match self {
            Self::NeedsOwner => "needs the owner",
            Self::Working => "working",
            Self::Waiting => "waiting",
            Self::Finished => "finished",
        }
    }
}

/// The group of a session; `open_tool` is the tool of its latest permission request.
pub fn group_of(state: Option<SessionState>, role: Role, open_tool: Option<&str>) -> Group {
    use SessionState as S;
    match state {
        None => Group::Waiting,
        Some(S::Working) => Group::Working,
        Some(S::Finished | S::Error | S::Dropped) => Group::Finished,
        Some(S::WaitingAnswer) => question_group(role),
        Some(S::WaitingPermission) if open_tool == Some(QUESTION_TOOL) => question_group(role),
        Some(S::WaitingPermission) => Group::NeedsOwner,
    }
}

/// A question needs the owner only when it is routed to the owner (R-006).
fn question_group(role: Role) -> Group {
    let asker = match role {
        Role::Center => Asker::Center,
        Role::Executor | Role::Reviewer | Role::Program | Role::Owner => Asker::Executor,
    };
    match route_question(asker) {
        Route::Owner => Group::NeedsOwner,
        Route::Center => Group::Waiting,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use SessionState as S;

    const ROLES: [Role; 5] = [Role::Center, Role::Executor, Role::Reviewer, Role::Program, Role::Owner];

    #[test]
    fn whole_table() {
        let tools = [None, Some("Bash"), Some(QUESTION_TOOL)];
        for role in ROLES {
            let question = if role == Role::Center {
                Group::NeedsOwner
            } else {
                Group::Waiting
            };
            for tool in tools {
                let permission = if tool == Some(QUESTION_TOOL) {
                    question
                } else {
                    Group::NeedsOwner
                };
                let table = [
                    (None, Group::Waiting),
                    (Some(S::Working), Group::Working),
                    (Some(S::WaitingAnswer), question),
                    (Some(S::WaitingPermission), permission),
                    (Some(S::Finished), Group::Finished),
                    (Some(S::Error), Group::Finished),
                    (Some(S::Dropped), Group::Finished),
                ];
                for (state, group) in table {
                    assert_eq!(group_of(state, role, tool), group, "{state:?} {role:?} {tool:?}");
                }
            }
        }
        assert_eq!(QUESTION_TOOL, "AskUserQuestion");
    }

    #[test]
    fn order_and_labels() {
        let order = [Group::NeedsOwner, Group::Working, Group::Waiting, Group::Finished];
        assert_eq!(ALL, order);
        assert!(ALL.windows(2).all(|w| w[0] < w[1]));
        let labels = ["needs the owner", "working", "waiting", "finished"];
        assert_eq!(ALL.map(Group::label), labels);
    }
}
