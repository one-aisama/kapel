//! The live new project steps: the folders of a device and the creation of folders and projects (R-142).

use kapel_link::{Action, DeviceFolder, Folders, Page, Query};

use super::Live;
use crate::data::Refusal;
use crate::data::newproject::{NewProject, NewProjectSource};

/// The name the pages give to the home folder of a device.
const HOME: &str = "~";

impl Live {
    /// The listing of a folder; the link takes an empty path for the home folder.
    fn listing(&self, device: &str, path: &str) -> Option<Folders> {
        let query = Query::Folders {
            device: device.to_owned(),
            path: path.to_owned(),
        };
        match self.page(&query) {
            Some(Page::Folders(found)) => Some(found),
            _ => None,
        }
    }

    /// The path as the link takes it: the home folder of the pages becomes the one the device names.
    fn full(&self, device: &str, path: &str) -> Result<String, Refusal> {
        match path.strip_prefix(HOME) {
            Some(rest) if rest.is_empty() || rest.starts_with('/') => {
                let home = self.listing(device, "").ok_or(Refusal::Unavailable)?;
                Ok(format!("{}{rest}", home.path))
            }
            _ => Ok(path.to_owned()),
        }
    }

    /// The listing of a folder as the pages name it.
    fn browsed(&self, device: &str, path: &str) -> Option<Folders> {
        self.listing(device, &self.full(device, path).ok()?)
    }
}

impl NewProjectSource for Live {
    fn folders(&self, device: &str, path: &str) -> Vec<String> {
        self.browsed(device, path)
            .map(|found| found.entries)
            .unwrap_or_default()
    }

    /// A folder is there when the device lists it.
    fn folder_exists(&self, device: &str, path: &str) -> bool {
        self.browsed(device, path).is_some()
    }

    fn create_folder(&mut self, device: &str, parent: &str, name: &str) -> Result<String, Refusal> {
        let path = format!("{}/{name}", self.full(device, parent)?);
        let device = device.to_owned();
        self.act_saying(&Action::CreateFolder { device, path })?;
        Ok(format!("{parent}/{name}"))
    }

    /// The link answers with the request, not with a session, so the id stays empty.
    fn create_project(&mut self, project: &NewProject) -> Result<String, Refusal> {
        let extra = project.extra.iter().map(|(device, folder)| {
            Ok(DeviceFolder {
                device: device.clone(),
                folder: self.full(device, folder)?,
            })
        });
        let linked = kapel_link::NewProject {
            name: project.name.clone(),
            connection: project.primary.clone(),
            device: project.device.clone(),
            folder: self.full(&project.device, &project.folder)?,
            extra_connections: project.extra_connections.clone(),
            extra_devices: extra.collect::<Result<_, Refusal>>()?,
            system: project.system.clone(),
        };
        self.act_saying(&Action::CreateProject { project: linked })?;
        Ok(String::new())
    }
}

#[cfg(test)]
mod tests {
    use kapel_link::{Done, LinkError};

    use super::super::tests::live;
    use super::*;

    fn home() -> Result<Page, LinkError> {
        Ok(Page::Folders(Folders {
            path: "/h".to_owned(),
            entries: vec!["work".to_owned()],
        }))
    }

    #[test]
    fn folders_are_listed_and_a_new_one_is_sent() {
        let (mut source, sent) = live(home(), Ok(Done { seq: None }));
        assert_eq!(source.folders("d", "~/work"), ["work"]);
        assert!(source.folder_exists("d", "~"));
        assert_eq!(source.create_folder("d", "~/work", "a"), Ok("~/work/a".to_owned()));
        assert_eq!(source.create_folder("d", "/h", "b"), Ok("/h/b".to_owned()));
        let made = |path: &str| Action::CreateFolder {
            device: "d".to_owned(),
            path: path.to_owned(),
        };
        assert_eq!(*sent.borrow(), [made("/h/work/a"), made("/h/b")]);
    }

    #[test]
    fn a_project_is_sent_with_full_folders() {
        let (mut source, sent) = live(home(), Ok(Done { seq: None }));
        let project = NewProject {
            name: "p".to_owned(),
            primary: "c".to_owned(),
            device: "d".to_owned(),
            folder: "~/p".to_owned(),
            extra_connections: vec!["e".to_owned()],
            extra: vec![("d".to_owned(), "/other".to_owned())],
            system: "s".to_owned(),
        };
        assert_eq!(source.create_project(&project), Ok(String::new()));
        let linked = kapel_link::NewProject {
            name: "p".to_owned(),
            connection: "c".to_owned(),
            device: "d".to_owned(),
            folder: "/h/p".to_owned(),
            extra_connections: vec!["e".to_owned()],
            extra_devices: vec![DeviceFolder {
                device: "d".to_owned(),
                folder: "/other".to_owned(),
            }],
            system: "s".to_owned(),
        };
        assert_eq!(*sent.borrow(), [Action::CreateProject { project: linked }]);
    }

    #[test]
    fn a_failed_link_shows_no_folders_and_refuses() {
        let reason = "no".to_owned();
        let refused = LinkError::Refused { reason: reason.clone() };
        let unavailable = LinkError::Unavailable { reason: reason.clone() };
        for error in [refused, unavailable] {
            let (mut source, _) = live(home(), Err(error));
            let said = Refusal::Said(reason.clone());
            assert_eq!(source.create_folder("d", "/h", "a"), Err(said.clone()));
            assert_eq!(source.create_project(&NewProject::default()), Err(said));
        }
        let error = LinkError::Transport {
            reason: "down".to_owned(),
        };
        let (mut source, sent) = live(Err(error.clone()), Err(error));
        assert!(source.folders("d", "/h").is_empty() && !source.folder_exists("d", "/h"));
        assert_eq!(source.create_folder("d", "~", "a"), Err(Refusal::Unavailable));
        assert!(sent.borrow().is_empty());
        assert_eq!(source.create_folder("d", "/h", "a"), Err(Refusal::Unavailable));
        let project = NewProject {
            folder: "/h".to_owned(),
            ..NewProject::default()
        };
        assert_eq!(source.create_project(&project), Err(Refusal::Unavailable));
    }
}
