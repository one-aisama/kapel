//! A shared, cloneable list of the ssh devices of a running core.

use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

use kapel_device::sshconfig::SshDevice;

/// The ssh devices of a running core; clones see each other's changes.
#[derive(Debug, Clone, Default)]
pub struct DeviceList(Arc<Mutex<Vec<SshDevice>>>);

impl From<Vec<SshDevice>> for DeviceList {
    fn from(devices: Vec<SshDevice>) -> Self {
        DeviceList(Arc::new(Mutex::new(devices)))
    }
}

impl DeviceList {
    fn lock(&self) -> MutexGuard<'_, Vec<SshDevice>> {
        self.0.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// The device of this id, when the list holds one.
    pub fn find(&self, id: &str) -> Option<SshDevice> {
        self.lock().iter().find(|d| d.id.as_str() == id).cloned()
    }

    /// Adds the device; a device of the same id is replaced.
    pub fn push(&self, device: SshDevice) {
        let mut devices = self.lock();
        match devices.iter_mut().find(|d| d.id == device.id) {
            Some(slot) => *slot = device,
            None => devices.push(device),
        }
    }

    /// Sets the admitted projects of a device; false when there is no such device.
    pub fn set_projects(&self, id: &str, projects: Vec<String>) -> bool {
        match self.lock().iter_mut().find(|d| d.id.as_str() == id) {
            Some(device) => {
                device.projects = projects;
                true
            }
            None => false,
        }
    }

    pub fn to_vec(&self) -> Vec<SshDevice> {
        self.lock().clone()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use kapel_device::card::{DeviceId, Kind};
    use kapel_device::ssh::SshTarget;

    fn device(id: &str, root: &str) -> Result<SshDevice, String> {
        let target = SshTarget::new("user", "host", std::env::temp_dir().join("test-key"), None)
            .map_err(|e| format!("{e:?}"))?;
        Ok(SshDevice {
            id: DeviceId::new(id).map_err(|e| format!("{e:?}"))?,
            target,
            root: root.into(),
            projects: Vec::new(),
            env_version: "1".into(),
            kind: Kind::Own,
            limiter: Vec::new(),
            busy_code: 78,
        })
    }

    #[test]
    fn a_clone_sees_a_pushed_device_and_changed_projects() -> Result<(), String> {
        let list = DeviceList::from(vec![device("a", "/one")?]);
        let clone = list.clone();
        list.push(device("b", "/two")?);
        assert_eq!(clone.to_vec().len(), 2);
        assert!(clone.set_projects("b", vec!["p".into()]));
        assert_eq!(list.find("b").map(|d| d.projects), Some(vec!["p".to_string()]));
        assert!(!list.set_projects("none", Vec::new()));
        assert_eq!(list.find("none"), None);
        Ok(())
    }

    #[test]
    fn a_push_of_the_same_id_replaces() -> Result<(), String> {
        let list = DeviceList::default();
        list.push(device("a", "/one")?);
        list.push(device("a", "/two")?);
        assert_eq!(list.to_vec().len(), 1);
        assert_eq!(list.find("a").map(|d| d.root), Some("/two".to_string()));
        Ok(())
    }
}
