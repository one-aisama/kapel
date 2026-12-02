//! A finished new-project draft recorded in one batch, for now only its registration by the owner (R-142).

use crate::systemword::{JournalSystemsError, systems_from_journal};
use kapel_core::core::{Core, CoreError};
use kapel_env::package::Package;
use kapel_journal::Who;
use kapel_model::Role;
use kapel_project::card::{ProjectKind, Registration};
use kapel_project::connections::{ConnectionsError, set_connections};
use kapel_project::newproject::NewProjectPlan;
use kapel_project::projectfolders::{DeviceFolder, FoldersError, ProjectFolders, folders_event};
use kapel_project::projectsystem::{SwitchError, switch_system};
use kapel_project::registry::{register_next, registration_event, registry};

/// Why a finished draft was not recorded; one variant per step.
#[derive(Debug)]
pub enum CreateError {
    NotOwner,
    Registry(String),
    Connections(ConnectionsError),
    History(JournalSystemsError),
    System(SwitchError),
    Folders(FoldersError),
    Core(CoreError),
}

impl std::fmt::Display for CreateError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::NotOwner => write!(f, "only the owner creates a project"),
            Self::Registry(why) => write!(f, "the project is not registered: {why}"),
            Self::Connections(why) => write!(f, "the connections are refused: {why:?}"),
            Self::History(why) => write!(f, "the systems in the journal cannot be trusted: {why:?}"),
            Self::System(why) => write!(f, "the system is refused: {why:?}"),
            Self::Folders(why) => write!(f, "the folders are refused: {why:?}"),
            Self::Core(why) => write!(f, "{why}"),
        }
    }
}

impl std::error::Error for CreateError {}

impl From<CoreError> for CreateError {
    fn from(why: CoreError) -> Self {
        Self::Core(why)
    }
}

/// Records the new project of the plan (R-142) in one batch, so a refusal leaves the journal unchanged.
pub fn create_project(
    core: &mut Core,
    plan: &NewProjectPlan,
    who: Who,
    default_package: &Package,
) -> Result<Registration, CreateError> {
    if who.role != Role::Owner {
        return Err(CreateError::NotOwner);
    }
    core.batch(|core| {
        let existing = registry(core.events_after(0));
        let made = register_next(&existing, &plan.name, ProjectKind::New, default_package);
        let registration = made.map_err(|e| CreateError::Registry(format!("{e:?}")))?;
        let event = registration_event(&registration, who.clone()).map_err(|e| CreateError::Registry(e.to_string()))?;
        core.record(event)?;
        let name = plan.name.as_str();
        let listed = set_connections(
            name,
            core.events_after(0),
            who.clone(),
            &plan.connections,
            &plan.primary,
        );
        core.record(listed.map_err(CreateError::Connections)?)?;
        let events = core.events_after(0);
        let store = systems_from_journal(events).map_err(CreateError::History)?;
        let switched = switch_system(name, events, who.clone(), &plan.system, &store);
        core.record(switched.map_err(CreateError::System)?)?;
        let on = |device: &String, folder: &str| DeviceFolder {
            device: device.clone(),
            folder: folder.to_string(),
        };
        let folders = ProjectFolders {
            primary: on(&plan.device, &plan.folder.path),
            others: plan.more_devices.iter().map(|(d, f)| on(d, &f.path)).collect(),
        };
        core.record(folders_event(name, who, &folders).map_err(CreateError::Folders)?)?;
        Ok(registration)
    })
}

/// Shared fixtures of the tests: the package, the system `web` and the plan.
#[cfg(test)]
pub(crate) mod fixtures {
    use super::*;
    use kapel_env::class::{Class, Element, ElementKind, Topic};
    use kapel_env::package::Version;
    use kapel_project::newproject::FolderChoice;
    use kapel_system::system::System;

    pub fn package() -> Package {
        let guard = Element {
            id: "a".into(),
            kind: ElementKind::Guard,
            class: Class::Quality,
            topic: Topic::Other,
            enabled: true,
            text: "x".into(),
        };
        Package {
            version: Version(1),
            elements: vec![guard],
            docs: vec![],
        }
    }

    pub fn system() -> System {
        System {
            name: "web".into(),
            logic: "build in steps".into(),
            steps: vec![],
            rules: vec![],
            utilities: vec![],
            hooks: vec![],
            watchers: vec![],
            counters: vec![],
            plan_template: "template".into(),
            package: package(),
        }
    }

    pub fn plan() -> NewProjectPlan {
        let choice = |path: &str| FolderChoice {
            path: path.into(),
            create: false,
        };
        NewProjectPlan {
            name: "p".into(),
            primary: "a".into(),
            connections: vec!["a".into()],
            device: "d1".into(),
            folder: choice("/work/p"),
            more_devices: vec![("d2".into(), choice("/srv/p"))],
            system: "web".into(),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::fixtures::{package, plan};
    use super::*;
    use crate::connectionlife::add_connection;
    use crate::systemword::{Asked, create_system};
    use crate::testdir::TestDir;
    use kapel_env::change::Actor;
    use kapel_project::connections::project_connections;
    use kapel_project::projectfolders::project_folders;
    use kapel_project::projectsystem::current_system;
    use kapel_system::connection::Connection;
    use kapel_system::record::Author;

    fn who(role: Role) -> Who {
        Who {
            role,
            session: Some("s1".into()),
            env: None,
            model: None,
        }
    }

    fn open_with_connection(path: &std::path::Path) -> Result<Core, Box<dyn std::error::Error>> {
        let mut core = Core::open(path)?;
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
        Ok(core)
    }

    #[test]
    fn only_the_owner_registers_and_it_reads_back_after_reopen() -> Result<(), Box<dyn std::error::Error>> {
        for (role, allowed) in [(Role::Owner, true), (Role::Center, false), (Role::Executor, false)] {
            let dir = TestDir::new("newprojectrecord", "journal")?;
            let path = dir.join("j.jsonl");
            let mut core = open_with_connection(&path)?;
            let made = create_project(&mut core, &plan(), who(role), &package());
            assert_eq!(made.is_ok(), allowed);
            let events = Core::open(&path)?.events_after(0).to_vec();
            match made {
                Ok(reg) => {
                    assert_eq!(registry(&events), [reg]);
                    let listed = project_connections("p", &events).ok_or("no listing")?;
                    assert_eq!((listed.connections, listed.primary), (vec!["a".into()], "a".into()));
                    assert_eq!(current_system("p", &events).as_deref(), Some("web"));
                    let folders = project_folders("p", &events).ok_or("no folders")?;
                    assert_eq!((folders.primary.folder.as_str(), folders.others.len()), ("/work/p", 1));
                }
                Err(e) => assert!(matches!(e, CreateError::NotOwner) && registry(&events).is_empty()),
            }
        }
        Ok(())
    }

    #[test]
    fn a_refused_step_writes_nothing() -> Result<(), Box<dyn std::error::Error>> {
        let refused = |edit: fn(&mut NewProjectPlan)| {
            let dir = TestDir::new("newprojectrecord", "refused")?;
            let path = dir.join("j.jsonl");
            let mut core = open_with_connection(&path)?;
            let mut bad = plan();
            edit(&mut bad);
            let made = create_project(&mut core, &bad, who(Role::Owner), &package());
            Ok::<_, Box<dyn std::error::Error>>((made, registry(Core::open(&path)?.events_after(0)).len()))
        };
        let (made, count) = refused(|p| p.primary = "z".into())?;
        assert!(
            matches!(made, Err(CreateError::Connections(_))) && count == 0,
            "{made:?} {count}"
        );
        let (made, count) = refused(|p| p.system = "nope".into())?;
        assert!(matches!(made, Err(CreateError::System(_))) && count == 0);
        let (made, count) = refused(|p| p.device = "d2".into())?;
        assert!(matches!(made, Err(CreateError::Folders(_))) && count == 0);
        Ok(())
    }

    type Attempt = (Result<Registration, CreateError>, Vec<u8>, Vec<u8>);

    /// Creates `bad` on a journal that may already hold a project; returns the result and the file bytes before and after.
    fn attempt(
        first: Option<&NewProjectPlan>,
        bad: &NewProjectPlan,
        role: Role,
    ) -> Result<Attempt, Box<dyn std::error::Error>> {
        let dir = TestDir::new("newprojectrecord", "bytes")?;
        let path = dir.join("j.jsonl");
        let mut core = open_with_connection(&path)?;
        if let Some(first) = first {
            create_project(&mut core, first, who(Role::Owner), &package()).map_err(|e| e.to_string())?;
        }
        let before = std::fs::read(&path)?;
        let made = create_project(&mut core, bad, who(role), &package());
        Ok((made, before, std::fs::read(&path)?))
    }

    #[test]
    fn a_refused_draft_leaves_the_journal_byte_identical() -> Result<(), Box<dyn std::error::Error>> {
        let mut unknown_connection = plan();
        unknown_connection.primary = "z".into();
        let mut unknown_system = plan();
        unknown_system.system = "nope".into();
        let table = [
            (None, unknown_connection, Role::Owner, "connection"),
            (None, unknown_system, Role::Owner, "system"),
            (None, plan(), Role::Center, "owner"),
            (Some(plan()), plan(), Role::Owner, "registry"),
        ];
        for (first, bad, role, expected) in table {
            let (made, before, after) = attempt(first.as_ref(), &bad, role)?;
            let kind = match made {
                Err(CreateError::Connections(_)) => "connection",
                Err(CreateError::System(_)) => "system",
                Err(CreateError::NotOwner) => "owner",
                Err(CreateError::Registry(_)) => "registry",
                other => return Err(format!("{expected}: {other:?}").into()),
            };
            assert_eq!(kind, expected);
            assert_eq!(before, after, "{expected}");
        }
        Ok(())
    }
}
