//! The projects of the journal that `kapel serve` serves again after a restart (R-010, R-060, R-134, R-142).

use kapel_journal::Recorded;
use kapel_project::archive::archived;
use kapel_project::projectfolders::project_folders;
use kapel_project::registry::registry;
use std::path::{Path, PathBuf};

/// The registered, not archived projects whose primary folder is on the device `local` and holds
/// .kapel/project.toml, each with that folder; the folders of `given` are left out.
pub fn journaled_folders(events: &[Recorded], given: &[PathBuf]) -> Vec<(String, PathBuf)> {
    let resolved = |folder: &Path| folder.canonicalize().unwrap_or_else(|_| folder.to_path_buf());
    let given: Vec<PathBuf> = given.iter().map(|folder| resolved(folder)).collect();
    let names = registry(events).into_iter().map(|reg| reg.card.name);
    names
        .filter(|name| !archived(name, events))
        .filter_map(|name| {
            let primary = project_folders(&name, events)?.primary;
            let folder = PathBuf::from(primary.folder);
            (primary.device == "local" && folder.join(".kapel/project.toml").is_file()).then_some((name, folder))
        })
        .filter(|(_, folder)| !given.contains(&resolved(folder)))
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
        let created = ("created".to_string(), dir.join("created"));
        assert_eq!(journaled_folders(core.events_after(0), &[]), [created]);
        // The same folder as --project may spell it.
        let given = [dir.join("archived/../created")];
        assert_eq!(journaled_folders(core.events_after(0), &given), []);
        Ok(())
    }
}
