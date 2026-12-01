//! The event of a project's folders on its devices, set by the owner (R-142, R-099).

use kapel_journal::{Event, Who};
use kapel_model::Role;
use serde::{Deserialize, Serialize};
use serde_json::json;
use std::collections::BTreeSet;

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

#[cfg(test)]
mod tests {
    use super::*;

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
}
