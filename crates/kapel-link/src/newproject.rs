//! The step order of a new project, shared by the TUI and the core (R-142).

use crate::{DeviceFolder, NewProject};

/// One step of creating a project.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Step {
    Name,
    Connection,
    Device,
    Folder,
    ExtraConnections,
    ExtraDevices,
    System,
}

/// The steps in the order they are taken.
pub const STEPS: [Step; 7] = [
    Step::Name,
    Step::Connection,
    Step::Device,
    Step::Folder,
    Step::ExtraConnections,
    Step::ExtraDevices,
    Step::System,
];

/// What the steps have collected so far.
#[derive(Debug, Clone, Default)]
pub struct Draft {
    pub name: String,
    pub connection: String,
    pub device: String,
    pub device_by_hand: bool,
    pub folder: String,
    /// `None` means the step is not taken yet.
    pub extra_connections: Option<Vec<String>>,
    /// `None` means the step is not taken yet.
    pub extra_devices: Option<Vec<DeviceFolder>>,
    pub system: String,
}

impl Draft {
    pub fn set_name(&mut self, name: String) {
        self.name = name;
    }

    /// Sets the primary connection; its device is the default until one is chosen by hand.
    pub fn set_connection(&mut self, name: String, its_device: String) {
        self.connection = name;
        if !self.device_by_hand {
            self.change_device(its_device);
        }
    }

    pub fn choose_device(&mut self, device: String) {
        self.device_by_hand = true;
        self.change_device(device);
    }

    /// A folder belongs to its device, so another device clears it.
    fn change_device(&mut self, device: String) {
        if self.device != device {
            self.device = device;
            self.folder.clear();
        }
    }

    pub fn set_folder(&mut self, folder: String) {
        self.folder = folder;
    }

    pub fn set_extra_connections(&mut self, connections: Vec<String>) {
        self.extra_connections = Some(connections);
    }

    pub fn set_extra_devices(&mut self, devices: Vec<DeviceFolder>) {
        self.extra_devices = Some(devices);
    }

    pub fn set_system(&mut self, system: String) {
        self.system = system;
    }

    /// The first step still to be taken.
    pub fn next_step(&self) -> Option<Step> {
        let required = [
            (Step::Name, &self.name),
            (Step::Connection, &self.connection),
            (Step::Device, &self.device),
            (Step::Folder, &self.folder),
        ];
        if let Some((step, _)) = required.into_iter().find(|(_, value)| value.trim().is_empty()) {
            Some(step)
        } else if self.extra_connections.is_none() {
            Some(Step::ExtraConnections)
        } else if self.extra_devices.is_none() {
            Some(Step::ExtraDevices)
        } else if self.system.is_empty() {
            Some(Step::System)
        } else {
            None
        }
    }

    /// The collected project, or the step that is missing.
    pub fn finish(&self) -> Result<NewProject, Step> {
        match self.next_step() {
            Some(step) => Err(step),
            None => Ok(NewProject {
                name: self.name.clone(),
                connection: self.connection.clone(),
                device: self.device.clone(),
                folder: self.folder.clone(),
                extra_connections: self.extra_connections.clone().unwrap_or_default(),
                extra_devices: self.extra_devices.clone().unwrap_or_default(),
                system: self.system.clone(),
                idea: String::new(),
            }),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_steps_come_in_this_order() {
        let mut draft = Draft::default();
        for step in STEPS {
            assert_eq!(draft.finish(), Err(step));
            let value = "v".to_string();
            match step {
                Step::Name => draft.set_name(value),
                Step::Connection => draft.set_connection(value, String::new()),
                Step::Device => draft.choose_device(value),
                Step::Folder => draft.set_folder(value),
                Step::ExtraConnections => draft.set_extra_connections(Vec::new()),
                Step::ExtraDevices => draft.set_extra_devices(Vec::new()),
                Step::System => draft.set_system(value),
            }
        }
        assert!(draft.finish().is_ok());
        draft.set_name("  ".to_string());
        assert_eq!(draft.next_step(), Some(Step::Name));
    }

    #[test]
    fn a_connection_sets_the_device_until_it_is_chosen_by_hand() {
        let mut draft = Draft::default();
        draft.set_connection("a".to_string(), "one".to_string());
        draft.set_connection("b".to_string(), "two".to_string());
        assert_eq!(draft.device, "two");
        draft.choose_device("three".to_string());
        draft.set_connection("c".to_string(), "one".to_string());
        assert_eq!((draft.connection.as_str(), draft.device.as_str()), ("c", "three"));
    }

    #[test]
    fn a_changed_device_clears_the_folder() {
        let mut draft = Draft::default();
        draft.set_connection("a".to_string(), "one".to_string());
        draft.set_folder("f".to_string());
        draft.set_connection("b".to_string(), "one".to_string());
        assert_eq!(draft.folder, "f");
        draft.set_connection("c".to_string(), "two".to_string());
        assert_eq!(draft.folder, "");
        draft.set_folder("f".to_string());
        draft.choose_device("two".to_string());
        assert_eq!(draft.folder, "f");
        draft.choose_device("three".to_string());
        assert_eq!(draft.folder, "");
    }
}
