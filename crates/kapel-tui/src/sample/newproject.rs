//! Sample data of the new project steps.

use super::Sample;
use crate::data::Refusal;
use crate::data::card::{CardInfo, Folder, Link};
use crate::data::harness::HarnessSource;
use crate::data::newproject::{NewProject, NewProjectSource};
use crate::data::projects::ProjectsSource;

/// The folders of each sample device; the home folder is `~`.
const TREES: [(&str, &[&str]); 3] = [
    (
        "desk-linux",
        &[
            "~",
            "~/work",
            "~/work/shop-bot",
            "~/work/kapel",
            "~/projects",
            "~/projects/old-site",
            "~/wt",
            "~/Downloads",
        ],
    ),
    (
        "console-linux",
        &["~", "~/work", "~/work/shop-bot", "~/work/crm-sync", "~/builds", "~/wt"],
    ),
    ("laptop-windows", &["~", "~/work", "~/work/crm-sync", "~/Documents"]),
];

/// Sample state of the new project steps.
pub struct State {
    /// The folders on the devices: (device, path).
    folders: Vec<(String, String)>,
}

impl Default for State {
    fn default() -> Self {
        let folders = TREES
            .iter()
            .flat_map(|(device, paths)| paths.iter().map(|path| (device.to_string(), path.to_string())))
            .collect();
        Self { folders }
    }
}

impl NewProjectSource for Sample {
    fn folders(&self, device: &str, path: &str) -> Vec<String> {
        let prefix = format!("{path}/");
        let mut names: Vec<String> = self
            .newproject
            .folders
            .iter()
            .filter(|(d, _)| d == device)
            .filter_map(|(_, p)| p.strip_prefix(&prefix))
            .filter(|name| !name.contains('/'))
            .map(str::to_owned)
            .collect();
        names.sort();
        names
    }

    fn folder_exists(&self, device: &str, path: &str) -> bool {
        self.newproject.folders.iter().any(|(d, p)| d == device && p == path)
    }

    fn create_folder(&mut self, device: &str, parent: &str, name: &str) -> Result<String, Refusal> {
        if matches!(name.trim(), "" | "." | "..") || name.contains(['/', '\\']) {
            return Err(Refusal::Invalid);
        }
        if !self.folder_exists(device, parent) {
            return Err(Refusal::NotFound);
        }
        let path = format!("{parent}/{name}");
        if self.folder_exists(device, &path) {
            return Err(Refusal::Already);
        }
        self.newproject.folders.push((device.to_owned(), path.clone()));
        Ok(path)
    }

    fn create_project(&mut self, project: &NewProject) -> Result<String, Refusal> {
        let name = project.name.trim();
        if [name, &project.device, &project.folder].contains(&"") {
            return Err(Refusal::Invalid);
        }
        if self.projects().iter().any(|p| p.name == name) {
            return Err(Refusal::Already);
        }
        let known = self.links();
        let link = |id: &String| {
            let found = known.iter().find(|l| &l.id == id).ok_or(Refusal::NotFound)?;
            Ok(Link {
                id: found.id.clone(),
                label: found.label(),
                model: found.model.clone(),
                effort: found.effort.clone(),
                state: found.state,
                limit_percent: Some(0),
            })
        };
        let primary = link(&project.primary)?;
        let mut links = vec![primary.clone()];
        for id in &project.extra_connections {
            links.push(link(id)?);
        }
        let main = (project.device.clone(), project.folder.clone());
        let places = std::iter::once(&main).chain(&project.extra);
        let folders = places.enumerate().map(|(index, (device, dir))| Folder {
            device: device.clone(),
            dir: dir.clone(),
            primary: index == 0,
        });
        let info = CardInfo {
            folders: folders.collect(),
            repository: String::new(),
            tokens: Vec::new(),
            links,
            system: project.system.clone(),
            networked: false,
            types_not_checked: Vec::new(),
            sessions_total: Some(1),
            jobs_total: Some(0),
            hot_spots: Vec::new(),
        };
        // A typed folder that is not there yet is created with the project.
        for folder in &info.folders {
            if !self.folder_exists(&folder.device, &folder.dir) {
                let place = (folder.device.clone(), folder.dir.clone());
                self.newproject.folders.push(place);
            }
        }
        self.card.info.infos.insert(name.to_owned(), info);
        self.projects.add_creating(name, &project.system);
        let sessions = &mut self.sessions;
        Ok(sessions.start_creation(name, &project.device, &project.folder, &primary))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::data::card::CardSource;
    use crate::data::sessions::SessionsSource;

    #[test]
    fn a_created_project_has_connections_folders_and_a_session() {
        let mut sample = Sample::default();
        let draft = NewProject {
            name: "sample-app".to_owned(),
            primary: "claude-3".to_owned(),
            device: "desk-linux".to_owned(),
            folder: "~/work/sample-app".to_owned(),
            extra_connections: vec!["codex-1".to_owned()],
            extra: vec![("console-linux".to_owned(), "~/builds".to_owned())],
            system: "Standard build".to_owned(),
            idea: String::new(),
        };
        let created = sample.create_project(&draft);
        let sessions = sample.sessions();
        let session = sessions.iter().find(|s| Ok(&s.id) == created.as_ref());
        let place = session.map(|s| (s.project.as_deref(), s.device.as_str(), s.dir.as_str()));
        let primary = (Some("sample-app"), "desk-linux", "~/work/sample-app");
        assert_eq!(place, Some(primary));
        let info = sample.card_info("sample-app");
        let links = info.iter().flat_map(|i| &i.links);
        assert_eq!(links.map(|l| &l.id).collect::<Vec<_>>(), ["claude-3", "codex-1"]);
        let folders = info.iter().flat_map(|i| &i.folders);
        let folders: Vec<_> = folders.map(|f| (f.dir.as_str(), f.primary)).collect();
        assert_eq!(folders, [("~/work/sample-app", true), ("~/builds", false)]);
        assert!(sample.folder_exists("desk-linux", "~/work/sample-app"));
        let rows = sample.projects();
        let row = rows.iter().find(|p| p.name == "sample-app");
        assert_eq!(row.map(|p| p.sessions), Some(1));
        assert_eq!(sample.create_project(&draft), Err(Refusal::Already));
    }

    #[test]
    fn a_folder_is_created_on_its_device() {
        let mut sample = Sample::default();
        let created = sample.create_folder("desk-linux", "~/work", "new-site");
        assert_eq!(created, Ok("~/work/new-site".to_owned()));
        assert!(sample.folder_exists("desk-linux", "~/work/new-site"));
        assert!(!sample.folder_exists("console-linux", "~/work/new-site"));
        assert_eq!(
            sample.folders("desk-linux", "~/work"),
            ["kapel", "new-site", "shop-bot"]
        );
        let again = sample.create_folder("desk-linux", "~/work", "new-site");
        assert_eq!(again, Err(Refusal::Already));
        let nested = sample.create_folder("desk-linux", "~/work", "a/b");
        assert_eq!(nested, Err(Refusal::Invalid));
        let orphan = sample.create_folder("desk-linux", "~/missing", "new-site");
        assert_eq!(orphan, Err(Refusal::NotFound));
    }
}
