//! Connect and disconnect of an environment, written to the journal (R-138, R-099).

use kapel_core::core::{Core, CoreError};
use kapel_system::envlink::{Environments, LinkError, LinkKind, link_event};
use kapel_system::envuse::{OpenSession, RoleUse};

/// Why an environment was not connected or disconnected.
#[derive(Debug, thiserror::Error)]
pub enum EnvLifeError {
    #[error(transparent)]
    Link(#[from] LinkError),
    #[error(transparent)]
    Core(#[from] CoreError),
}

/// Connects the environment; a refusal writes nothing.
pub fn connect_environment(core: &mut Core, name: &str) -> Result<(), EnvLifeError> {
    Environments::from_events(core.events_after(0)).can_connect(name)?;
    core.record(link_event(LinkKind::Connected, name))?;
    Ok(())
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
        connect_environment(&mut core, "x")?;
        let mut uses = [RoleUse {
            project: "alpha".into(),
            role: "executor".into(),
            environment: "x".into(),
            project_archived: false,
        }];
        let before = core.events_after(0).len();
        let refused = disconnect_environment(&mut core, "x", &[], &uses);
        assert!(matches!(refused, Err(EnvLifeError::Link(LinkError::InUse(_)))));
        let text = refused.err().map(|e| e.to_string()).unwrap_or_default();
        assert!(text.contains("role executor of project alpha"), "{text}");
        assert_eq!(core.events_after(0).len(), before);
        uses[0].environment = "y".into();
        disconnect_environment(&mut core, "x", &[], &uses)?;
        connect_environment(&mut core, "x")?;
        drop(core);
        let core = Core::open(&path)?;
        let folded = Environments::from_events(core.events_after(0));
        let kinds: Vec<LinkKind> = folded.history_of("x").iter().map(|entry| entry.kind).collect();
        assert_eq!(kinds, [Connected, Disconnected, Connected]);
        assert!(folded.is_connected("x"));
        Ok(())
    }
}
