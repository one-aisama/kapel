//! The creation session of a new project starts in the primary folder on the primary connection (R-142, R-140).

use kapel_journal::Recorded;
use kapel_model::Role;
use kapel_project::connections::project_connections;
use kapel_project::projectfolders::project_folders;
use kapel_sessions::params::{Effort, Permissions, SystemRef};
use kapel_sessions::record::{NewSession, SessionError, SessionRecord};

/// What the owner chose for the creation session; the place comes from the project.
#[derive(Debug, Clone)]
pub struct CreationAsk {
    pub number: String,
    pub model: String,
    pub effort: Effort,
    pub permissions: Permissions,
    pub system: SystemRef,
}

/// Why the creation session was not built.
#[derive(Debug, PartialEq, Eq)]
pub enum CreationError {
    NoFolders,
    NoConnections,
    Session(SessionError),
}

impl From<SessionError> for CreationError {
    fn from(why: SessionError) -> Self {
        Self::Session(why)
    }
}

/// The center session that creates the project: in its primary folder, on its primary connection.
pub fn creation_record(events: &[Recorded], project: &str, ask: CreationAsk) -> Result<SessionRecord, CreationError> {
    let primary = project_folders(project, events)
        .ok_or(CreationError::NoFolders)?
        .primary;
    let connection = project_connections(project, events)
        .ok_or(CreationError::NoConnections)?
        .primary;
    let place = NewSession {
        device: primary.device,
        folder: primary.folder,
        role: Role::Center,
        model: ask.model,
        effort: ask.effort,
        permissions: ask.permissions,
        started_by: None,
    };
    let mut record = SessionRecord::new(place, ask.system, ask.number)?;
    record.connection = Some(connection);
    Ok(record)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::connectionlife::add_connection;
    use crate::newprojectrecord::{create_project, fixtures};
    use crate::session::record_created;
    use crate::systemword::{Asked, create_system};
    use crate::testdir::TestDir;
    use kapel_core::core::Core;
    use kapel_env::change::Actor;
    use kapel_journal::Who;
    use kapel_project::connections::CONNECTIONS_SET;
    use kapel_project::newproject::{FolderChoice, NewProject};
    use kapel_system::connection::Connection;
    use kapel_system::record::Author;

    type Failure = Box<dyn std::error::Error>;

    fn who(role: Role) -> Who {
        Who {
            role,
            session: Some("s1".into()),
            env: None,
            model: None,
        }
    }

    fn ask(model: &str) -> CreationAsk {
        CreationAsk {
            number: "7".into(),
            model: model.into(),
            effort: Effort::High,
            permissions: Permissions::Default,
            system: SystemRef {
                name: "web".into(),
                package_version: "1".into(),
            },
        }
    }

    /// A journal with the connection and system, then the project walked through the draft and created.
    fn created(dir: &TestDir) -> Result<Core, Failure> {
        let mut core = Core::open(&dir.join("j.jsonl"))?;
        let connection = Connection {
            name: "a".into(),
            harness: "claude_code".into(),
            login: "work".into(),
            device: "d1".into(),
        };
        add_connection(&mut core, &connection)?;
        let author = Author::new(who(Role::Center)).map_err(|e| format!("{e:?}"))?;
        let asked = Asked {
            project: "kapel",
            actor: &Actor::Center,
            author: &author,
        };
        create_system(&mut core, asked, fixtures::system()).map_err(|e| format!("{e:?}"))?;
        let mut draft = NewProject::default();
        let folder = FolderChoice {
            path: "/work/p".into(),
            create: false,
        };
        draft.set_name("p", &[]).map_err(|e| format!("{e:?}"))?;
        draft.set_primary("a", "d1").map_err(|e| format!("{e:?}"))?;
        draft.accept_device().map_err(|e| format!("{e:?}"))?;
        draft.set_folder(folder).map_err(|e| format!("{e:?}"))?;
        draft.set_more_connections(&[]).map_err(|e| format!("{e:?}"))?;
        draft.set_more_devices(&[]).map_err(|e| format!("{e:?}"))?;
        draft.set_system("web").map_err(|e| format!("{e:?}"))?;
        let plan = draft.finish().map_err(|e| format!("{e:?}"))?;
        create_project(&mut core, &plan, who(Role::Owner), &fixtures::package())?;
        Ok(core)
    }

    #[test]
    fn the_session_starts_in_the_primary_folder_on_the_primary_connection() -> Result<(), Failure> {
        let dir = TestDir::new("creationstart", "start")?;
        let mut core = created(&dir)?;
        let record = creation_record(core.events_after(0), "p", ask("m")).map_err(|e| format!("{e:?}"))?;
        let place = (
            record.device.as_str(),
            record.folder.as_str(),
            record.connection.as_deref(),
        );
        assert_eq!(place, ("d1", "/work/p", Some("a")));
        assert_eq!((record.role, record.started_by.as_deref()), (Role::Center, None));
        let event = record_created(&mut core, &record, "p")?;
        assert_eq!(
            event.event().data.as_ref().and_then(|d| d["connection"].as_str()),
            Some("a")
        );
        Ok(())
    }

    #[test]
    fn a_missing_place_or_blank_model_is_refused() -> Result<(), Failure> {
        let dir = TestDir::new("creationstart", "refused")?;
        let core = created(&dir)?;
        let events = core.events_after(0);
        let no_listing: Vec<Recorded> = events
            .iter()
            .filter(|e| e.event().kind != CONNECTIONS_SET)
            .cloned()
            .collect();
        let table = [
            (events, "other", "m", CreationError::NoFolders),
            (&no_listing[..], "p", "m", CreationError::NoConnections),
            (events, "p", " ", CreationError::Session(SessionError::Empty("model"))),
        ];
        for (events, project, model, expected) in table {
            assert_eq!(creation_record(events, project, ask(model)).err(), Some(expected));
        }
        Ok(())
    }
}
