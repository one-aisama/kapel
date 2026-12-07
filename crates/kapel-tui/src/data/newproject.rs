//! Data and actions of the new project steps (R-125).

use crate::data::Refusal;

/// A new project as its steps have filled it in (R-142).
#[derive(Clone, Default, PartialEq, Eq, Debug)]
pub struct NewProject {
    pub name: String,
    /// The id of the primary connection; the start happens on it.
    pub primary: String,
    /// The device of the primary folder.
    pub device: String,
    /// The primary folder on that device.
    pub folder: String,
    /// The ids of the additional connections.
    pub extra_connections: Vec<String>,
    /// The additional devices, each with its folder: (device, folder).
    pub extra: Vec<(String, String)>,
    /// The name of the system the project is built by.
    pub system: String,
    /// What the project is about; may be empty.
    pub idea: String,
}

/// What the new project steps reads and does.
pub trait NewProjectSource {
    /// The names of the sub-folders of `path` on the device.
    fn folders(&self, _device: &str, _path: &str) -> Vec<String> {
        Vec::new()
    }

    /// Whether the folder at `path` is there on the device.
    fn folder_exists(&self, _device: &str, _path: &str) -> bool {
        false
    }

    /// Creates the folder `name` inside `parent` on the device. Returns the
    /// path of the new folder.
    fn create_folder(&mut self, _device: &str, _parent: &str, _name: &str) -> Result<String, Refusal> {
        Err(Refusal::Unavailable)
    }

    /// Creates the project and starts its creation session in the primary
    /// folder. Returns the id of the session.
    fn create_project(&mut self, _project: &NewProject) -> Result<String, Refusal> {
        Err(Refusal::Unavailable)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    struct Empty;
    impl NewProjectSource for Empty {}

    #[test]
    fn defaults_are_empty_or_unavailable() {
        let mut source = Empty;
        assert!(source.folders("laptop", "/work").is_empty());
        assert!(!source.folder_exists("laptop", "/work"));
        assert_eq!(
            source.create_folder("laptop", "/work", "sample-app"),
            Err(Refusal::Unavailable)
        );
        assert_eq!(source.create_project(&NewProject::default()), Err(Refusal::Unavailable));
    }
}
