//! Gives a new session the model and effort the owner chose for its connection (R-013, R-140).

use kapel_journal::Recorded;
use kapel_sessions::{Effort, NewSession};
use kapel_wire::connectionchoice::connection_choices;

/// Replaces the session's model and effort by the owner's choice for `connection`; unchosen values stay.
#[allow(dead_code, reason = "the launch of a session calls it in a later unit")]
pub(crate) fn apply_choice(events: &[Recorded], connection: Option<&str>, session: &mut NewSession) {
    let Some(name) = connection else {
        return;
    };
    let Some((model, effort)) = connection_choices(events).remove(name) else {
        return;
    };
    if let Some(model) = model {
        session.model = model;
    }
    if let Some(effort) = effort.and_then(|e| serde_json::from_value::<Effort>(e.into()).ok()) {
        session.effort = effort;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testdir::TestDir;
    use kapel_core::core::Core;
    use kapel_model::Role;
    use kapel_sessions::Permissions;
    use kapel_wire::connectionchoice::set_connection_choice;

    type R<T = ()> = Result<T, Box<dyn std::error::Error>>;

    fn session() -> NewSession {
        NewSession {
            device: "local".into(),
            folder: "/tmp".into(),
            role: Role::Center,
            model: "base".into(),
            effort: Effort::Low,
            permissions: Permissions::Default,
            started_by: None,
        }
    }

    /// The session after the choice (model, effort) recorded on `claude_code` and applied for `connection`.
    fn applied(label: &str, choice: (Option<&str>, Option<&str>), connection: Option<&str>) -> R<NewSession> {
        let dir = TestDir::new("connectionstart", label)?;
        let mut core = Core::open(&dir.join("j.jsonl"))?;
        if choice != (None, None) {
            set_connection_choice(&mut core, "claude_code", choice.0, choice.1)?;
        }
        let mut s = session();
        apply_choice(core.events_after(0), connection, &mut s);
        Ok(s)
    }

    #[test]
    fn a_chosen_model_replaces_only_the_model() -> R {
        let s = applied("model", (Some("opus"), None), Some("claude_code"))?;
        assert_eq!((s.model.as_str(), s.effort), ("opus", Effort::Low));
        Ok(())
    }

    #[test]
    fn a_chosen_effort_replaces_only_the_effort() -> R {
        let s = applied("effort", (None, Some("max")), Some("claude_code"))?;
        assert_eq!((s.model.as_str(), s.effort), ("base", Effort::Max));
        Ok(())
    }

    #[test]
    fn both_chosen_values_replace_both() -> R {
        let s = applied("both", (Some("opus"), Some("high")), Some("claude_code"))?;
        assert_eq!((s.model.as_str(), s.effort), ("opus", Effort::High));
        Ok(())
    }

    #[test]
    fn no_choice_or_no_connection_changes_nothing() -> R {
        for (label, choice, connection) in [
            ("none", (None, None), Some("claude_code")),
            ("unnamed", (Some("opus"), Some("high")), None),
        ] {
            let s = applied(label, choice, connection)?;
            assert_eq!((s.model.as_str(), s.effort), ("base", Effort::Low));
        }
        Ok(())
    }

    #[test]
    fn the_choice_of_another_connection_changes_nothing() -> R {
        let s = applied("other", (Some("opus"), Some("high")), Some("other"))?;
        assert_eq!((s.model.as_str(), s.effort), ("base", Effort::Low));
        Ok(())
    }
}
