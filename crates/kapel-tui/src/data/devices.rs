//! Data and actions of the devices (R-125).

use crate::data::Refusal;

/// Where a device that is not withdrawn stands with the pool.
#[derive(Clone, Copy, Default, PartialEq, Eq, Debug)]
pub enum Presence {
    #[default]
    Online,
    /// Not taken into the pool until it passes the check.
    Checking,
    /// It stopped answering.
    Vanished,
    /// The source names a state this interface does not know.
    Unknown,
}

/// A connected device.
#[derive(Clone, PartialEq, Eq, Debug)]
pub struct DeviceInfo {
    pub name: String,
    pub os: String,
    pub address: String,
    pub user: String,
    pub key_path: String,
    /// Slots taken by active jobs; a figure the source does not carry is `None`.
    pub busy: Option<usize>,
    pub slots: Option<usize>,
    pub mem_used_gb: Option<u32>,
    pub mem_total_gb: Option<u32>,
    pub cpu_percent: Option<u32>,
    /// The programs found on the device.
    pub programs: Vec<String>,
    /// The names of the projects that use the device.
    pub projects: Vec<String>,
    /// A cloud device; otherwise the device is the user's own.
    pub cloud: bool,
    pub withdrawn: bool,
    /// Counts only while the device is not withdrawn.
    pub presence: Presence,
}

/// What is entered to connect a device.
#[derive(Clone, Default, PartialEq, Eq, Debug)]
pub struct DeviceDraft {
    pub name: String,
    pub address: String,
    pub user: String,
    /// Path of the key file, never the key itself.
    pub key: String,
    pub work_folder: String,
}

/// What a check of a draft found on the device.
#[derive(Clone, PartialEq, Eq, Debug)]
pub struct DeviceCheck {
    pub os: String,
    pub memory: String,
    pub processor: String,
    /// Programs by name and whether each was found; a source may list only the found ones.
    pub programs: Vec<(String, bool)>,
}

/// What the devices reads and does.
pub trait DeviceSource {
    /// All devices the source knows.
    fn devices(&self) -> Vec<DeviceInfo> {
        Vec::new()
    }

    /// Withdraws the device with this name; gives the number of jobs moved off it, if known.
    fn withdraw_device(&mut self, _name: &str) -> Result<Option<usize>, Refusal> {
        Err(Refusal::Unavailable)
    }

    /// Brings the withdrawn device with this name back.
    fn reconnect_device(&mut self, _name: &str) -> Result<(), Refusal> {
        Err(Refusal::Unavailable)
    }

    /// Sets the number of places of the device with this name.
    fn set_places(&mut self, _name: &str, _places: usize) -> Result<(), Refusal> {
        Err(Refusal::Unavailable)
    }

    /// Sets the projects the device with this name is available to.
    fn admit_device(&mut self, _device: &str, _projects: &[String]) -> Result<(), Refusal> {
        Err(Refusal::Unavailable)
    }

    /// Looks at the device a draft describes without connecting it.
    fn check_device(&self, _draft: &DeviceDraft) -> Result<DeviceCheck, Refusal> {
        Err(Refusal::Unavailable)
    }

    /// Connects the device a draft describes.
    fn connect_device(&mut self, _draft: &DeviceDraft) -> Result<(), Refusal> {
        Err(Refusal::Unavailable)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    struct Empty;
    impl DeviceSource for Empty {}

    #[test]
    fn a_source_without_devices_lists_none_and_refuses_actions() {
        let mut source = Empty;
        let draft = DeviceDraft::default();
        assert!(source.devices().is_empty());
        assert_eq!(source.withdraw_device("builder"), Err(Refusal::Unavailable));
        assert_eq!(source.reconnect_device("builder"), Err(Refusal::Unavailable));
        assert_eq!(source.set_places("builder", 2), Err(Refusal::Unavailable));
        assert_eq!(source.admit_device("builder", &[]), Err(Refusal::Unavailable));
        assert_eq!(source.check_device(&draft), Err(Refusal::Unavailable));
        assert_eq!(source.connect_device(&draft), Err(Refusal::Unavailable));
    }
}
