//! Archive and return of a project, journaled by the owner; nothing is erased (R-134, R-044, R-099).

use crate::projectsystem::current_system;
use crate::registry::registry;
use kapel_journal::{Event, Recorded, Who};
use kapel_model::Role;
use kapel_system::store::SystemStore;

const ARCHIVED: &str = "project_archived";
const RETURNED: &str = "project_returned";

/// Why an archive or a return is refused.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ArchiveError {
    NotRegistered,
    NotOwner,
    AlreadyArchived,
    NotArchived,
    /// The system the project is built by is archived: the project switches to another one first.
    SystemArchived(String),
}

/// Whether the project is archived: the owner's events after its counted registration, in order.
pub fn archived(project: &str, events: &[Recorded]) -> bool {
    let Some(counted) = registry(events).into_iter().find(|reg| reg.card.name == project) else {
        return false;
    };
    events
        .iter()
        .skip_while(|event| registry(std::slice::from_ref(*event)).first() != Some(&counted))
        .map(Recorded::event)
        .filter(|event| event.project == project && event.who.role == Role::Owner)
        .fold(false, |archived, event| match event.kind.as_str() {
            ARCHIVED => true,
            RETURNED => false,
            _ => archived,
        })
}

/// The event of the owner's archive, for the caller to append.
pub fn archive_project(project: &str, events: &[Recorded], who: Who) -> Result<Event, ArchiveError> {
    change(project, events, who, ARCHIVED)
}

/// The event of the owner's return of an archived project, for the caller to append.
pub fn return_project(
    project: &str,
    events: &[Recorded],
    who: Who,
    store: &SystemStore,
) -> Result<Event, ArchiveError> {
    let event = change(project, events, who, RETURNED)?;
    match current_system(project, events) {
        Some(name) if store.get(&name).is_some_and(|entry| entry.is_archived()) => {
            Err(ArchiveError::SystemArchived(name))
        }
        _ => Ok(event),
    }
}

/// Checks the change of the given kind and builds its event with `seq` 0, as `registration_event` does.
fn change(project: &str, events: &[Recorded], who: Who, kind: &str) -> Result<Event, ArchiveError> {
    if !registry(events).iter().any(|reg| reg.card.name == project) {
        return Err(ArchiveError::NotRegistered);
    }
    if who.role != Role::Owner {
        return Err(ArchiveError::NotOwner);
    }
    match (kind, archived(project, events)) {
        (ARCHIVED, true) => return Err(ArchiveError::AlreadyArchived),
        (RETURNED, false) => return Err(ArchiveError::NotArchived),
        _ => {}
    }
    Ok(Event {
        seq: 0,
        kind: kind.to_string(),
        project: project.to_string(),
        who,
        unit: None,
        attempt: None,
        run: None,
        device: None,
        commit: None,
        package_version: None,
        outcome: None,
        cause: None,
        data: None,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::card::{ProjectKind, register};
    use crate::registry::registration_event;
    use kapel_env::class::{Class, Element, ElementKind, Topic};
    use kapel_env::package::{Package, Version};
    use kapel_journal::{Journal, read_all};

    fn who(role: Role) -> Who {
        Who {
            role,
            session: None,
            env: None,
            model: None,
        }
    }

    #[test]
    fn a_project_is_archived_returned_and_archived_again_through_a_journal() -> Result<(), Box<dyn std::error::Error>> {
        let default = Package {
            version: Version(1),
            elements: vec![Element {
                id: "a".into(),
                kind: ElementKind::Guard,
                class: Class::Quality,
                topic: Topic::Other,
                enabled: true,
                text: "x".into(),
            }],
            docs: vec![],
        };
        let reg = register(1, "p", ProjectKind::New, &default).map_err(|e| format!("{e:?}"))?;
        let dir = std::env::temp_dir().join(format!("kapel-project-archive-{}", std::process::id()));
        std::fs::create_dir_all(&dir)?;
        let path = dir.join("journal.jsonl");
        let _ = std::fs::remove_file(&path);
        let mut journal = Journal::open(&path)?;
        let owner = || who(Role::Owner);
        // An owner's archive written before the registration.
        let mut early = registration_event(&reg, owner())?;
        early.kind = ARCHIVED.into();
        journal.append(early.clone())?;
        let events = read_all(&path)?.events;
        let unregistered = archive_project("p", &events, owner());
        assert_eq!(unregistered, Err(ArchiveError::NotRegistered));
        journal.append(registration_event(&reg, who(Role::Program))?)?;
        // Forged by another role, and an owner's archive of another project.
        let forged = Event {
            who: who(Role::Center),
            ..early.clone()
        };
        journal.append(forged)?;
        journal.append(Event {
            project: "q".into(),
            ..early
        })?;
        let events = read_all(&path)?.events;
        assert!(!archived("p", &events));
        let not_archived = return_project("p", &events, owner(), &SystemStore::default());
        assert_eq!(not_archived, Err(ArchiveError::NotArchived));
        let by_center = archive_project("p", &events, who(Role::Center));
        assert_eq!(by_center, Err(ArchiveError::NotOwner));

        type Change = fn(&str, &[Recorded], Who) -> Result<Event, ArchiveError>;
        let give_back: Change = |project, events, who| return_project(project, events, who, &SystemStore::default());
        let changes: [(Change, bool, ArchiveError); 3] = [
            (archive_project, true, ArchiveError::AlreadyArchived),
            (give_back, false, ArchiveError::NotArchived),
            (archive_project, true, ArchiveError::AlreadyArchived),
        ];
        for (change, state, repeated) in changes {
            let events = read_all(&path)?.events;
            let event = change("p", &events, owner()).map_err(|e| format!("{e:?}"))?;
            journal.append(event.clone())?;
            let events = read_all(&path)?.events;
            assert_eq!(archived("p", &events), state);
            assert_eq!(change("p", &events, owner()), Err(repeated));
            // A repeated event changes nothing, and neither does a forged opposite one.
            journal.append(event.clone())?;
            let opposite = if state { RETURNED } else { ARCHIVED };
            journal.append(Event {
                kind: opposite.into(),
                who: who(Role::Executor),
                ..event
            })?;
            let events = read_all(&path)?.events;
            assert_eq!(archived("p", &events), state);
            assert_eq!(registry(&events), std::slice::from_ref(&reg));
        }
        std::fs::remove_dir_all(&dir)?;
        Ok(())
    }
}
