//! The folders of a project on its devices, set by the owner and folded from the journal (R-142, R-099).

use crate::registry::registry;
use kapel_journal::{Event, Recorded, Who};
use kapel_model::Role;
use serde::{Deserialize, Serialize};
use serde_json::json;
use std::collections::BTreeSet;
use std::fmt;

/// The kind of the event that sets the folders, with the data of [`ProjectFolders`].
pub const FOLDERS_SET: &str = "project_folders_set";

/// The folder of a project on one device.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct DeviceFolder {
    pub device: String,
    pub folder: String,
}

/// The primary device with its folder and the additional ones.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ProjectFolders {
    pub primary: DeviceFolder,
    pub others: Vec<DeviceFolder>,
}

/// Why the folders of a project are refused.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum FoldersError {
    NotOwner,
    Blank,
    Repeated(String),
}

impl fmt::Display for FoldersError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::NotOwner => f.write_str("only the owner may set the folders of a project"),
            Self::Blank => f.write_str("a device or a folder of the project is blank"),
            Self::Repeated(device) => write!(f, "the device {device} is listed more than once"),
        }
    }
}

fn check(folders: &ProjectFolders) -> Result<(), FoldersError> {
    let mut devices = BTreeSet::new();
    for entry in std::iter::once(&folders.primary).chain(&folders.others) {
        if entry.device.trim().is_empty() || entry.folder.trim().is_empty() {
            return Err(FoldersError::Blank);
        }
        if !devices.insert(entry.device.as_str()) {
            return Err(FoldersError::Repeated(entry.device.clone()));
        }
    }
    Ok(())
}

/// The event of the owner's setting with `seq` 0, for the caller to append.
pub fn folders_event(project: &str, who: Who, folders: &ProjectFolders) -> Result<Event, FoldersError> {
    if who.role != Role::Owner {
        return Err(FoldersError::NotOwner);
    }
    check(folders)?;
    Ok(Event {
        seq: 0,
        kind: FOLDERS_SET.to_string(),
        project: project.to_string(),
        who,
        unit: None,
        attempt: None,
        run: None,
        device: Some(folders.primary.device.clone()),
        commit: None,
        package_version: None,
        outcome: None,
        cause: None,
        data: Some(json!(folders)),
    })
}

/// The folders of the last valid owner event of this project after its counted registration.
pub fn project_folders(project: &str, events: &[Recorded]) -> Option<ProjectFolders> {
    let counted = registry(events).into_iter().find(|reg| reg.card.name == project)?;
    events
        .iter()
        .skip_while(|event| registry(std::slice::from_ref(*event)).first() != Some(&counted))
        .map(Recorded::event)
        .filter(|event| event.kind == FOLDERS_SET && event.project == project && event.who.role == Role::Owner)
        .filter_map(|event| serde_json::from_value::<ProjectFolders>(event.data.clone()?).ok())
        .filter(|folders| check(folders).is_ok())
        .last()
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

    fn folders(primary: (&str, &str), others: &[(&str, &str)]) -> ProjectFolders {
        let entry = |&(device, folder): &(&str, &str)| DeviceFolder {
            device: device.into(),
            folder: folder.into(),
        };
        ProjectFolders {
            primary: entry(&primary),
            others: others.iter().map(entry).collect(),
        }
    }

    #[test]
    fn bad_folders_are_refused() {
        let sound = folders(("a", "/p"), &[]);
        let refused = folders_event("p", who(Role::Center), &sound);
        assert_eq!(refused, Err(FoldersError::NotOwner));
        let told = FoldersError::NotOwner.to_string();
        assert_eq!(told, "only the owner may set the folders of a project");
        let repeated = |device: &str| FoldersError::Repeated(device.into());
        let cases = [
            (folders((" ", "/p"), &[]), FoldersError::Blank),
            (folders(("a", ""), &[]), FoldersError::Blank),
            (folders(("a", "/p"), &[("", "/q")]), FoldersError::Blank),
            (folders(("a", "/p"), &[("b", " ")]), FoldersError::Blank),
            (folders(("a", "/p"), &[("a", "/q")]), repeated("a")),
            (folders(("a", "/p"), &[("b", "/q"), ("b", "/r")]), repeated("b")),
        ];
        for (bad, error) in cases {
            assert_eq!(folders_event("p", who(Role::Owner), &bad), Err(error), "{bad:?}");
        }
    }

    #[test]
    fn the_event_carries_the_folders_and_the_primary_device() -> Result<(), FoldersError> {
        let wanted = folders(("a", "/p"), &[("b", "/q")]);
        let event = folders_event("p", who(Role::Owner), &wanted)?;
        let data = json!({"primary": {"device": "a", "folder": "/p"}, "others": [{"device": "b", "folder": "/q"}]});
        let expected = Event {
            seq: 0,
            kind: "project_folders_set".into(),
            project: "p".into(),
            who: who(Role::Owner),
            unit: None,
            attempt: None,
            run: None,
            device: Some("a".into()),
            commit: None,
            package_version: None,
            outcome: None,
            cause: None,
            data: Some(data),
        };
        assert_eq!(event, expected);
        Ok(())
    }

    #[test]
    fn the_last_valid_owner_event_after_registration_is_read_back() -> Result<(), Box<dyn std::error::Error>> {
        let package = Package {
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
        let reg = register(1, "p", ProjectKind::New, &package).map_err(|e| format!("{e:?}"))?;
        let registered = registration_event(&reg, who(Role::Owner))?;
        let set = |project: &str, folder: &str| {
            let wanted = folders(("a", folder), &[("b", "/q")]);
            folders_event(project, who(Role::Owner), &wanted).map_err(|e| format!("{e:?}"))
        };
        let dir = std::env::temp_dir().join(format!("kapel-project-folders-{}", std::process::id()));
        std::fs::create_dir_all(&dir)?;
        let path = dir.join("journal.jsonl");
        let _ = std::fs::remove_file(&path);
        let mut journal = Journal::open(&path)?;
        let mut after = |written: Vec<Event>| -> Result<_, Box<dyn std::error::Error>> {
            for event in written {
                journal.append(event)?;
            }
            Ok(project_folders("p", &read_all(&path)?.events))
        };

        assert_eq!(after(vec![set("p", "/early")?, registered])?, None);
        let first = set("p", "/first")?;
        let read = after(vec![first.clone()])?;
        assert_eq!(read, Some(folders(("a", "/first"), &[("b", "/q")])));
        let second = after(vec![set("p", "/second")?])?;
        assert_eq!(second, Some(folders(("a", "/second"), &[("b", "/q")])));

        let forged = |data| Event {
            data: Some(data),
            ..first.clone()
        };
        let mut by_center = first.clone();
        by_center.who = who(Role::Center);
        let mut other_kind = first.clone();
        other_kind.kind = "unit_started".into();
        let ignored = vec![
            by_center,
            other_kind,
            set("q", "/other")?,
            forged(json!(folders(("a", " "), &[]))),
            forged(json!(folders(("a", "/p"), &[("a", "/q")]))),
            forged(json!({"primary": {"device": "a", "folder": "/p"}, "others": [], "more": 1})),
        ];
        assert_eq!(after(ignored)?, second);
        std::fs::remove_dir_all(&dir)?;
        Ok(())
    }
}
