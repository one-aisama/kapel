//! Connect and disconnect of an environment, written to the journal (R-138, R-130, R-099).

use kapel_core::core::{Core, CoreError};
use kapel_model::Role;
use kapel_system::envlink::{Environments, LinkError, LinkKind, link_event};
use kapel_system::envuse::{OpenSession, RoleUse};
use kapel_system::feed::Harness;

/// Why an environment was not connected or disconnected.
#[derive(Debug, thiserror::Error)]
pub enum EnvLifeError {
    #[error("environment {0} cannot be connected")]
    NotConnectable(String),
    #[error(transparent)]
    Link(#[from] LinkError),
    #[error(transparent)]
    Core(#[from] CoreError),
}

/// Connects the environment; a refusal writes nothing.
pub fn connect_environment(core: &mut Core, name: &str) -> Result<(), EnvLifeError> {
    if !Harness::CONNECTABLE.iter().any(|harness| harness.name() == name) {
        return Err(EnvLifeError::NotConnectable(name.to_string()));
    }
    Environments::from_events(core.events_after(0)).can_connect(name)?;
    core.record(link_event(LinkKind::Connected, name))?;
    Ok(())
}

/// Records the start state: connects, by the program, each connectable harness without a history.
/// Returns the names recorded; one the owner disconnected has a history and stays so.
pub fn record_first_connections(core: &mut Core) -> Result<Vec<&'static str>, CoreError> {
    let folded = Environments::from_events(core.events_after(0));
    let mut recorded = Vec::new();
    for name in Harness::CONNECTABLE.map(Harness::name) {
        if folded.history_of(name).is_empty() {
            let mut event = link_event(LinkKind::Connected, name);
            event.who.role = Role::Program;
            core.record(event)?;
            recorded.push(name);
        }
    }
    Ok(recorded)
}

/// Disconnects the environment; `open` holds only open sessions. A refusal writes nothing.
pub fn disconnect_environment(
    core: &mut Core,
    name: &str,
    open: &[OpenSession],
    uses: &[RoleUse],
) -> Result<(), EnvLifeError> {
    Environments::from_events(core.events_after(0)).can_disconnect(name, open, uses)?;
    core.record(link_event(LinkKind::Disconnected, name))?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testdir::TestDir;
    use LinkKind::{Connected, Disconnected};

    #[test]
    fn disconnect_waits_for_the_role_to_move_and_history_keeps_it() -> Result<(), Box<dyn std::error::Error>> {
        let dir = TestDir::new("envlife", "role")?;
        let path = dir.join("j.jsonl");
        let mut core = Core::open(&path)?;
        connect_environment(&mut core, "claude_code")?;
        let mut uses = [RoleUse {
            project: "alpha".into(),
            role: "executor".into(),
            environment: "claude_code".into(),
            project_archived: false,
        }];
        let before = core.events_after(0).len();
        let refused = disconnect_environment(&mut core, "claude_code", &[], &uses);
        assert!(matches!(refused, Err(EnvLifeError::Link(LinkError::InUse(_)))));
        let text = refused.err().map(|e| e.to_string()).unwrap_or_default();
        assert!(text.contains("role executor of project alpha"), "{text}");
        assert_eq!(core.events_after(0).len(), before);
        uses[0].environment = "y".into();
        disconnect_environment(&mut core, "claude_code", &[], &uses)?;
        connect_environment(&mut core, "claude_code")?;
        drop(core);
        let core = Core::open(&path)?;
        let folded = Environments::from_events(core.events_after(0));
        let kinds: Vec<LinkKind> = folded
            .history_of("claude_code")
            .iter()
            .map(|entry| entry.kind)
            .collect();
        assert_eq!(kinds, [Connected, Disconnected, Connected]);
        assert!(folded.is_connected("claude_code"));
        Ok(())
    }

    #[test]
    fn another_name_is_refused_and_writes_nothing() -> Result<(), Box<dyn std::error::Error>> {
        let dir = TestDir::new("envlife", "other")?;
        let mut core = Core::open(&dir.join("j.jsonl"))?;
        let before = core.events_after(0).len();
        let refused = connect_environment(&mut core, "codex");
        assert!(matches!(&refused, Err(EnvLifeError::NotConnectable(name)) if name == "codex"));
        let text = refused.err().map(|e| e.to_string()).unwrap_or_default();
        assert!(text.contains("codex"), "{text}");
        assert_eq!(core.events_after(0).len(), before);
        Ok(())
    }

    #[test]
    fn first_connection_is_recorded_once_by_the_program() -> Result<(), Box<dyn std::error::Error>> {
        let dir = TestDir::new("envlife", "first")?;
        let mut core = Core::open(&dir.join("j.jsonl"))?;
        let before = core.events_after(0).len();
        assert_eq!(record_first_connections(&mut core)?, ["claude_code"]);
        assert!(Environments::from_events(core.events_after(0)).is_connected("claude_code"));
        let added = &core.events_after(0)[before..];
        let roles: Vec<Role> = added.iter().map(|r| r.event().who.role).collect();
        assert_eq!(roles, [Role::Program]);
        assert!(record_first_connections(&mut core)?.is_empty());
        assert_eq!(core.events_after(0).len(), before + 1);
        disconnect_environment(&mut core, "claude_code", &[], &[])?;
        assert!(record_first_connections(&mut core)?.is_empty());
        assert_eq!(core.events_after(0).len(), before + 2);
        Ok(())
    }
}
