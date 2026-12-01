//! Connections and the connections of a project, recorded in the journal (R-140, R-099).

use kapel_core::core::{Core, CoreError};
use kapel_journal::Who;
use kapel_project::connections::{ConnectionsError, set_connections};
use kapel_system::connection::{Connection, ConnectionError, Connections, added_event};

/// Why a connection was not added, or the connections of a project not set.
#[derive(Debug, thiserror::Error)]
pub enum ConnectionLifeError {
    #[error(transparent)]
    Connection(#[from] ConnectionError),
    #[error(transparent)]
    Project(#[from] ConnectionsError),
    #[error(transparent)]
    Core(#[from] CoreError),
}

/// The owner's new connection (R-140); a refusal records nothing (R-099).
pub fn add_connection(core: &mut Core, connection: &Connection) -> Result<(), ConnectionLifeError> {
    Connections::from_events(core.events_after(0)).add(connection.clone())?;
    core.record(added_event(connection))?;
    Ok(())
}

/// The owner's listing of a project's connections and its primary one (R-140); a refusal records nothing (R-099).
pub fn set_project_connections(
    core: &mut Core,
    project: &str,
    who: Who,
    connections: &[String],
    primary: &str,
) -> Result<(), ConnectionLifeError> {
    let event = set_connections(project, core.events_after(0), who, connections, primary)?;
    core.record(event)?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testdir::TestDir;
    use kapel_env::package::{Package, Version};
    use kapel_model::Role;
    use kapel_project::card::{ProjectCard, ProjectKind, Registration};
    use kapel_project::connections::project_connections;
    use kapel_project::registry::registration_event;

    fn connection([name, harness, login]: [&str; 3]) -> Connection {
        Connection {
            name: name.into(),
            harness: harness.into(),
            login: login.into(),
            device: "d1".into(),
        }
    }

    fn who(role: Role) -> Who {
        Who {
            role,
            session: None,
            env: None,
            model: None,
        }
    }

    #[test]
    fn connections_and_a_project_listing_survive_a_reopen_and_refusals_write_nothing()
    -> Result<(), Box<dyn std::error::Error>> {
        let dir = TestDir::new("connectionlife", "journal")?;
        let path = dir.join("j.jsonl");
        let mut core = Core::open(&path)?;
        let added = [
            ["a", "claude_code", "work"],
            ["b", "claude_code", "home"],
            ["c", "claude_code", "spare"],
            ["d", "other", "work"],
        ]
        .map(connection);
        for c in &added {
            add_connection(&mut core, c)?;
        }
        let card = ProjectCard {
            number: 1,
            name: "p".into(),
            kind: ProjectKind::New,
            package: Version(1),
        };
        let package = Package {
            version: Version(1),
            elements: vec![],
            docs: vec![],
        };
        let registration = Registration { card, package };
        core.record(registration_event(&registration, who(Role::Owner))?)?;
        let names = ["a", "b"].map(String::from);
        set_project_connections(&mut core, "p", who(Role::Owner), &names, "b")?;

        let mut core = Core::open(&path)?;
        assert_eq!(Connections::from_events(core.events_after(0)).list(), added);
        let listed = project_connections("p", core.events_after(0)).ok_or("no listing")?;
        assert_eq!(
            (listed.connections.as_slice(), listed.primary.as_str()),
            (&names[..], "b")
        );

        let before = std::fs::read(&path)?;
        let again = add_connection(&mut core, &connection(["e", "claude_code", "work"]));
        assert!(
            matches!(&again, Err(ConnectionLifeError::Connection(ConnectionError::SameConnection(name))) if name == "a"),
            "{again:?}"
        );
        let refusals = [
            (Role::Center, "a", ConnectionsError::NotOwner),
            (Role::Owner, "c", ConnectionsError::PrimaryNotListed("c".into())),
        ];
        for (role, primary, expected) in refusals {
            let got = set_project_connections(&mut core, "p", who(role), &names, primary);
            assert!(
                matches!(&got, Err(ConnectionLifeError::Project(e)) if *e == expected),
                "{got:?}"
            );
        }
        assert_eq!(std::fs::read(&path)?, before);
        Ok(())
    }
}
