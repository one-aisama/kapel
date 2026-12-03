//! Sample data of the new project steps.

use super::Sample;
use crate::data::Refusal;
use crate::data::newproject::NewProjectSource;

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
}

#[cfg(test)]
mod tests {
    use super::*;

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
