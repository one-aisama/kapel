//! The projects of the journal that `kapel serve` serves again after a restart (R-010, R-060, R-134, R-142).

use crate::newcomerssh::core_folder_of;
use kapel_journal::Recorded;
use kapel_project::archive::archived;
use kapel_project::projectfolders::project_folders;
use kapel_project::registry::registry;
use std::path::{Path, PathBuf};

/// The registered, not archived projects whose primary folder holds .kapel/project.toml, each with that folder and
/// no device when the primary device is `local`; one on another device is listed with its core folder under
/// `data_home` and that device. The folders of `given` are left out.
pub fn journaled_folders(
    events: &[Recorded],
    given: &[PathBuf],
    data_home: &Path,
) -> Vec<(String, PathBuf, Option<String>)> {
    let resolved = |folder: &Path| folder.canonicalize().unwrap_or_else(|_| folder.to_path_buf());
    let given: Vec<PathBuf> = given.iter().map(|folder| resolved(folder)).collect();
    let names = registry(events).into_iter().map(|reg| reg.card.name);
    names
        .filter(|name| !archived(name, events))
        .filter_map(|name| {
            let primary = project_folders(&name, events)?.primary;
            let (folder, device) = match primary.device.as_str() {
                "local" => (PathBuf::from(primary.folder), None),
                other => (core_folder_of(data_home, &name)?, Some(other.to_string())),
            };
            folder
                .join(".kapel/project.toml")
                .is_file()
                .then_some((name, folder, device))
        })
        .filter(|(_, folder, _)| !given.contains(&resolved(folder)))
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testdir::TestDir;
    use crate::wire_register::register_event;
    use kapel_core::core::Core;
    use kapel_journal::Who;
    use kapel_model::Role;
    use kapel_project::archive::archive_project;
    use kapel_project::card::ProjectKind;
    use kapel_project::projectfolders::{DeviceFolder, ProjectFolders, folders_event};

    #[test]
    fn only_a_live_project_with_a_folder_is_listed_and_a_given_folder_is_not() -> Result<(), Box<dyn std::error::Error>>
    {
        let dir = TestDir::new("kapel-journaled", "listed")?;
        let mut core = Core::open(&dir.join("journal.jsonl"))?;
        let owner = || Who {
            role: Role::Owner,
            session: None,
            env: None,
            model: None,
        };
        for name in ["created", "archived", "folderless"] {
            let registration = register_event(core.events_after(0), name, ProjectKind::New, owner())?;
            core.record(registration.ok_or("registered already")?.1)?;
            let folder = dir.join(name);
            std::fs::create_dir_all(folder.join(".kapel"))?;
            std::fs::write(folder.join(".kapel/project.toml"), "")?;
            if name == "folderless" {
                continue;
            }
            let primary = DeviceFolder {
                device: "local".into(),
                folder: folder.display().to_string(),
            };
            let folders = ProjectFolders {
                primary,
                others: Vec::new(),
            };
            core.record(folders_event(name, owner(), &folders).map_err(|e| format!("{e:?}"))?)?;
        }
        let archive = archive_project("archived", core.events_after(0), owner()).map_err(|e| format!("{e:?}"))?;
        core.record(archive)?;
        let created = ("created".to_string(), dir.join("created"), None);
        assert_eq!(journaled_folders(core.events_after(0), &[], &dir), [created]);
        // The same folder as --project may spell it.
        let given = [dir.join("archived/../created")];
        assert_eq!(journaled_folders(core.events_after(0), &given, &dir), []);
        Ok(())
    }

    #[test]
    fn a_project_on_an_ssh_device_is_listed_with_its_core_folder_when_it_holds_the_project_file()
    -> Result<(), Box<dyn std::error::Error>> {
        let dir = TestDir::new("kapel-journaled", "ssh")?;
        let mut core = Core::open(&dir.join("journal.jsonl"))?;
        let owner = || Who {
            role: Role::Owner,
            session: None,
            env: None,
            model: None,
        };
        for name in ["held", "bare", "gone"] {
            let registration = register_event(core.events_after(0), name, ProjectKind::New, owner())?;
            core.record(registration.ok_or("registered already")?.1)?;
            let primary = DeviceFolder {
                device: "box".into(),
                folder: "/elsewhere".into(),
            };
            let folders = ProjectFolders {
                primary,
                others: Vec::new(),
            };
            core.record(folders_event(name, owner(), &folders).map_err(|e| format!("{e:?}"))?)?;
        }
        for name in ["held", "gone"] {
            let folder = core_folder_of(&dir.join("data"), name).ok_or("not a plain name")?;
            std::fs::create_dir_all(folder.join(".kapel"))?;
            std::fs::write(folder.join(".kapel/project.toml"), "")?;
        }
        let archive = archive_project("gone", core.events_after(0), owner()).map_err(|e| format!("{e:?}"))?;
        core.record(archive)?;
        let held = core_folder_of(&dir.join("data"), "held").ok_or("not a plain name")?;
        let listed = journaled_folders(core.events_after(0), &[], &dir.join("data"));
        assert_eq!(listed, [("held".to_string(), held, Some("box".to_string()))]);
        assert!(!dir.join("data/kapel/projects-core/bare").exists());
        Ok(())
    }
}
