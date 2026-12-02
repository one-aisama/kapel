//! A finished new-project draft recorded in one batch, for now only its registration by the owner (R-142).

use kapel_core::core::{Core, CoreError};
use kapel_env::package::Package;
use kapel_journal::Who;
use kapel_model::Role;
use kapel_project::card::{ProjectKind, Registration};
use kapel_project::connections::ConnectionsError;
use kapel_project::newproject::NewProjectPlan;
use kapel_project::projectfolders::FoldersError;
use kapel_project::projectsystem::SwitchError;
use kapel_project::registry::{register_next, registration_event, registry};

/// Why a finished draft was not recorded; one variant per step.
#[derive(Debug)]
pub enum CreateError {
    NotOwner,
    Registry(String),
    Connections(ConnectionsError),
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
        let event = registration_event(&registration, who).map_err(|e| CreateError::Registry(e.to_string()))?;
        core.record(event)?;
        Ok(registration)
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testdir::TestDir;
    use kapel_env::class::{Class, Element, ElementKind, Topic};
    use kapel_env::package::Version;
    use kapel_project::newproject::FolderChoice;

    fn who(role: Role) -> Who {
        Who {
            role,
            session: Some("s1".into()),
            env: None,
            model: None,
        }
    }

    fn package() -> Package {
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

    fn plan() -> NewProjectPlan {
        let folder = FolderChoice {
            path: "/work/p".into(),
            create: false,
        };
        NewProjectPlan {
            name: "p".into(),
            primary: "a".into(),
            connections: vec!["a".into()],
            device: "d1".into(),
            folder,
            more_devices: vec![],
            system: "web".into(),
        }
    }

    #[test]
    fn only_the_owner_registers_and_it_reads_back_after_reopen() -> Result<(), Box<dyn std::error::Error>> {
        for (role, allowed) in [(Role::Owner, true), (Role::Center, false), (Role::Executor, false)] {
            let dir = TestDir::new("newprojectrecord", "journal")?;
            let path = dir.join("j.jsonl");
            let mut core = Core::open(&path)?;
            let made = create_project(&mut core, &plan(), who(role), &package());
            assert_eq!(made.is_ok(), allowed);
            let events = Core::open(&path)?.events_after(0).to_vec();
            match made {
                Ok(reg) => assert_eq!(registry(&events), [reg]),
                Err(e) => assert!(matches!(e, CreateError::NotOwner) && registry(&events).is_empty()),
            }
        }
        Ok(())
    }
}
