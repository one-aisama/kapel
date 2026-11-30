//! Role models as a setting with a history of changes (R-013).

use std::collections::BTreeMap;

/// The closed list of roles that carry a model setting.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum ModelRole {
    Center,
    SubCenter,
    Executor,
    Reviewer,
    Runner,
}

/// Errors of role model changes.
#[derive(Debug, thiserror::Error, PartialEq, Eq)]
pub enum RoleModelError {
    #[error("model name is empty")]
    EmptyModel,
}

/// One recorded change of a role model.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Change {
    pub role: ModelRole,
    pub was: Option<String>,
    pub became: String,
    pub who: String,
    pub why: String,
    pub at_ms: u64,
}

/// Model name per role plus the history of changes.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct RoleModels {
    models: BTreeMap<ModelRole, String>,
    history: Vec<Change>,
}

impl RoleModels {
    pub fn new() -> Self {
        Self::default()
    }

    /// Sets the model of a role and records the change; an empty name is refused.
    pub fn set(
        &mut self,
        role: ModelRole,
        model: &str,
        who: &str,
        why: &str,
        at_ms: u64,
    ) -> Result<(), RoleModelError> {
        if model.trim().is_empty() {
            return Err(RoleModelError::EmptyModel);
        }
        let was = self.models.insert(role, model.to_string());
        self.history.push(Change {
            role,
            was,
            became: model.to_string(),
            who: who.to_string(),
            why: why.to_string(),
            at_ms,
        });
        Ok(())
    }

    pub fn get(&self, role: ModelRole) -> Option<&str> {
        self.models.get(&role).map(String::as_str)
    }

    pub fn history(&self) -> &[Change] {
        &self.history
    }

    /// Rebuilds the state from recorded changes.
    pub fn replay(changes: &[Change]) -> Self {
        let mut state = Self::new();
        for change in changes {
            state.models.insert(change.role, change.became.clone());
            state.history.push(change.clone());
        }
        state
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn executor_change_is_recorded() -> Result<(), RoleModelError> {
        let mut models = RoleModels::new();
        models.set(ModelRole::Executor, "sonnet", "owner", "start", 1)?;
        models.set(ModelRole::Executor, "opus", "owner", "harder work", 2)?;
        assert_eq!(models.get(ModelRole::Executor), Some("opus"));
        let last = models.history().last();
        assert_eq!(last.map(|c| c.was.as_deref()), Some(Some("sonnet")));
        assert_eq!(last.map(|c| c.became.as_str()), Some("opus"));
        assert_eq!(last.map(|c| c.why.as_str()), Some("harder work"));
        Ok(())
    }

    #[test]
    fn replay_gives_same_state() -> Result<(), RoleModelError> {
        let mut models = RoleModels::new();
        models.set(ModelRole::Center, "opus", "owner", "a", 1)?;
        models.set(ModelRole::Runner, "haiku", "owner", "b", 2)?;
        models.set(ModelRole::Center, "sonnet", "owner", "c", 3)?;
        assert_eq!(RoleModels::replay(models.history()), models);
        Ok(())
    }

    #[test]
    fn empty_name_is_refused() {
        let mut models = RoleModels::new();
        assert_eq!(
            models.set(ModelRole::Reviewer, " ", "owner", "x", 1),
            Err(RoleModelError::EmptyModel)
        );
        assert_eq!(models.get(ModelRole::Reviewer), None);
        assert!(models.history().is_empty());
    }
}
