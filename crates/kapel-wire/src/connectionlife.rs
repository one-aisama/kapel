//! Connections and the connections of a project, recorded in the journal (R-140, R-099).

use std::collections::HashMap;
use std::path::Path;

use kapel_core::core::{Core, CoreError};
use kapel_journal::{Event, Recorded, Who};
use kapel_model::Role;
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
    #[error("no connection named {0} is listed")]
    NotListed(String),
    #[error("the login folder is blank, not an absolute path, or holds a NUL or a newline")]
    BadDir,
}

/// Journal event kind: the owner recorded the login folder of a connection.
pub const DIR_KIND: &str = "connection_dir";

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

/// A folder is absolute by its own notation: slash-rooted, a Windows drive path, or absolute on this host.
fn is_absolute_anywhere(dir: &str) -> bool {
    let drive = matches!(dir.as_bytes(), [d, b':', b'/' | b'\\', ..] if d.is_ascii_alphabetic());
    dir.starts_with('/') || drive || Path::new(dir).is_absolute()
}

/// The owner's login folder of a listed connection (R-140), a path and never a secret; a refusal records nothing.
pub fn set_connection_dir(core: &mut Core, connection: &str, dir: &str) -> Result<(), ConnectionLifeError> {
    if Connections::from_events(core.events_after(0)).get(connection).is_none() {
        return Err(ConnectionLifeError::NotListed(connection.to_string()));
    }
    if dir.trim().is_empty() || !is_absolute_anywhere(dir) || dir.contains(['\0', '\n', '\r']) {
        return Err(ConnectionLifeError::BadDir);
    }
    core.record(Event {
        seq: 0,
        kind: DIR_KIND.to_string(),
        project: "kapel".to_string(),
        who: Who {
            role: Role::Owner,
            session: None,
            env: None,
            model: None,
        },
        unit: None,
        attempt: None,
        run: None,
        device: None,
        commit: None,
        package_version: None,
        outcome: None,
        cause: None,
        data: Some(serde_json::json!({ "connection": connection, "dir": dir })),
    })?;
    Ok(())
}

/// The latest login folder of each connection, folded from the owner's records.
pub fn connection_dirs(events: &[Recorded]) -> HashMap<String, String> {
    let mut dirs = HashMap::new();
    for event in events.iter().map(Recorded::event) {
        if event.kind != DIR_KIND || event.who.role != Role::Owner {
            continue;
        }
        let field = |name| event.data.as_ref()?.get(name)?.as_str().map(String::from);
        if let (Some(connection), Some(dir)) = (field("connection"), field("dir")) {
            dirs.insert(connection, dir);
        }
    }
    dirs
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

    #[test]
    fn a_login_folder_is_set_and_replaced_and_refusals_write_nothing() -> Result<(), Box<dyn std::error::Error>> {
        let root = if cfg!(windows) { "C:/" } else { "/" };
        let one = format!("{root}home/x/one");
        let two = format!("{root}home/x/two");
        let dir = TestDir::new("connectionlife", "dirs")?;
        let path = dir.join("j.jsonl");
        let mut core = Core::open(&path)?;
        add_connection(&mut core, &connection(["a", "claude_code", "work"]))?;
        set_connection_dir(&mut core, "a", &one)?;
        let expected = HashMap::from([("a".to_string(), one.clone())]);
        assert_eq!(connection_dirs(core.events_after(0)), expected);
        set_connection_dir(&mut core, "a", &two)?;
        assert_eq!(connection_dirs(core.events_after(0))["a"], two);

        let before = std::fs::read(&path)?;
        for (name, folder) in [
            ("zz", format!("{root}home/x").as_str()),
            ("a", "rel/dir"),
            ("a", "  "),
            ("a", format!("{root}x\ny").as_str()),
            ("a", format!("{root}x\0y").as_str()),
        ] {
            let got = set_connection_dir(&mut core, name, folder);
            assert!(
                matches!(
                    got,
                    Err(ConnectionLifeError::NotListed(_) | ConnectionLifeError::BadDir)
                ),
                "{name} {folder:?}"
            );
        }
        assert_eq!(std::fs::read(&path)?, before);
        Ok(())
    }

    #[test]
    fn a_login_folder_is_absolute_by_its_own_notation_on_any_host() -> Result<(), Box<dyn std::error::Error>> {
        let dir = TestDir::new("connectionlife", "notation")?;
        let mut core = Core::open(&dir.join("j.jsonl"))?;
        add_connection(&mut core, &connection(["a", "claude_code", "work"]))?;
        for folder in ["/home/x/one", "C:/dir", "C:\\dir"] {
            set_connection_dir(&mut core, "a", folder)?;
            assert_eq!(connection_dirs(core.events_after(0))["a"], folder);
        }
        let got = set_connection_dir(&mut core, "a", "rel/dir");
        assert!(matches!(got, Err(ConnectionLifeError::BadDir)), "{got:?}");
        Ok(())
    }
}
