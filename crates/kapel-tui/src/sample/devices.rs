//! Sample data of the devices.

use super::Sample;
use crate::data::Refusal;
use crate::data::devices::{DeviceCheck, DeviceDraft, DeviceInfo, DeviceSource};
use crate::data::processes::JobState;

/// Name, system, slots, memory used and total in GB, processor percent, programs, projects.
type Row = (
    &'static str,
    &'static str,
    usize,
    u32,
    u32,
    u32,
    &'static str,
    &'static str,
);

const ROWS: [Row; 3] = [
    (
        "desk-linux",
        "Linux",
        16,
        31,
        62,
        22,
        "git, cargo, node, Claude Code",
        "shop-bot, crm-sync, kapel",
    ),
    (
        "console-linux",
        "Linux",
        6,
        9,
        16,
        41,
        "git, cargo, node, Codex",
        "shop-bot, crm-sync",
    ),
    (
        "laptop-windows",
        "Windows",
        1,
        7,
        16,
        12,
        "git, node, cargo",
        "crm-sync",
    ),
];

/// The programs a check looks for, and whether the sample device has each.
const CHECKED: [(&str, bool); 4] = [("claude", true), ("git", true), ("bwrap", true), ("socat", false)];

/// The system every checked sample device runs.
const CHECKED_OS: &str = "Linux";

/// The parts of a comma separated list.
fn list(text: &str) -> Vec<String> {
    text.split(", ").map(str::to_owned).collect()
}

/// Sample state of the devices.
pub struct State {
    /// The devices; their busy slots are counted when the list is read.
    devices: Vec<DeviceInfo>,
}

impl Default for State {
    fn default() -> Self {
        let devices = ROWS.map(
            |(name, os, slots, mem_used_gb, mem_total_gb, cpu_percent, programs, projects)| DeviceInfo {
                name: name.to_owned(),
                os: os.to_owned(),
                address: format!("{name}.local"),
                user: "build".to_owned(),
                key_path: "~/.ssh/id_ed25519".to_owned(),
                busy: Some(0),
                slots: Some(slots),
                mem_used_gb: Some(mem_used_gb),
                mem_total_gb: Some(mem_total_gb),
                cpu_percent: Some(cpu_percent),
                programs: list(programs),
                projects: list(projects),
                cloud: false,
                withdrawn: false,
                presence: Default::default(),
            },
        );
        Self {
            devices: devices.into(),
        }
    }
}

impl DeviceSource for Sample {
    fn devices(&self) -> Vec<DeviceInfo> {
        let mut devices = self.devices.devices.clone();
        for device in &mut devices {
            let on = self.processes.jobs.iter().filter(|j| j.device == device.name);
            device.busy = Some(on.filter(|j| j.state == JobState::Active).count());
        }
        devices
    }

    /// Live jobs go to the first device still connected; without one they stay.
    fn withdraw_device(&mut self, name: &str) -> Result<Option<usize>, Refusal> {
        let devices = &mut self.devices.devices;
        let found = devices.iter_mut().find(|d| d.name == name);
        let device = found.ok_or(Refusal::NotFound)?;
        if device.withdrawn {
            return Err(Refusal::Already);
        }
        device.withdrawn = true;
        let Some(target) = devices.iter().find(|d| !d.withdrawn) else {
            return Ok(Some(0));
        };
        let jobs = self.processes.jobs.iter_mut();
        let mut moved = 0;
        for job in jobs.filter(|j| j.device == name && j.state.live()) {
            job.device.clone_from(&target.name);
            moved += 1;
        }
        Ok(Some(moved))
    }

    /// The jobs moved off the device stay where they went.
    fn reconnect_device(&mut self, name: &str) -> Result<(), Refusal> {
        let found = self.devices.devices.iter_mut().find(|d| d.name == name);
        let device = found.ok_or(Refusal::NotFound)?;
        if !device.withdrawn {
            return Err(Refusal::Already);
        }
        device.withdrawn = false;
        Ok(())
    }

    fn set_places(&mut self, name: &str, places: usize) -> Result<(), Refusal> {
        let found = self.devices.devices.iter_mut().find(|d| d.name == name);
        found.ok_or(Refusal::NotFound)?.slots = Some(places);
        Ok(())
    }

    fn admit_device(&mut self, device: &str, projects: &[String]) -> Result<(), Refusal> {
        let found = self.devices.devices.iter_mut().find(|d| d.name == device);
        found.ok_or(Refusal::NotFound)?.projects = projects.to_vec();
        Ok(())
    }

    /// The sample finds the same on every draft, with one program missing.
    fn check_device(&self, _draft: &DeviceDraft) -> Result<DeviceCheck, Refusal> {
        Ok(DeviceCheck {
            os: CHECKED_OS.to_owned(),
            memory: "32 GB".to_owned(),
            processor: "8 cores".to_owned(),
            programs: CHECKED.map(|(name, found)| (name.to_owned(), found)).into(),
        })
    }

    /// An empty name or key path gets a default; a name already listed is refused.
    fn connect_device(&mut self, draft: &DeviceDraft) -> Result<(), Refusal> {
        let or = |text: &str, default: &str| match text.trim() {
            "" => default.to_owned(),
            text => text.to_owned(),
        };
        let name = or(&draft.name, "new-device");
        if self.devices.devices.iter().any(|d| d.name == name) {
            return Err(Refusal::Already);
        }
        let found = CHECKED.iter().filter(|(_, found)| *found);
        self.devices.devices.push(DeviceInfo {
            name,
            os: CHECKED_OS.to_owned(),
            address: draft.address.trim().to_owned(),
            user: draft.user.trim().to_owned(),
            key_path: or(&draft.key, "~/.ssh/id_ed25519"),
            busy: Some(0),
            slots: Some(2),
            mem_used_gb: Some(0),
            mem_total_gb: Some(32),
            cpu_percent: Some(0),
            programs: found.map(|(program, _)| (*program).to_owned()).collect(),
            projects: Vec::new(),
            cloud: false,
            withdrawn: false,
            presence: Default::default(),
        });
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::data::processes::ProcessSource;

    #[test]
    fn withdraw_moves_the_live_jobs_to_another_device() {
        let mut sample = Sample::default();
        assert_eq!(sample.withdraw_device("desk-linux"), Ok(Some(3)));
        let jobs = sample.jobs();
        let on_desk: Vec<_> = jobs.iter().filter(|j| j.device == "desk-linux").collect();
        assert!(!on_desk.is_empty() && on_desk.iter().all(|j| !j.state.live()));
        let busy: Vec<_> = sample.machines().iter().map(|m| (m.busy, m.withdrawn)).collect();
        assert_eq!(busy, [(Some(0), true), (Some(4), false), (Some(0), false)]);
    }

    #[test]
    fn withdraw_twice_is_already() {
        let mut sample = Sample::default();
        assert_eq!(sample.withdraw_device("laptop-windows"), Ok(Some(1)));
        assert_eq!(sample.withdraw_device("laptop-windows"), Err(Refusal::Already));
        assert_eq!(sample.withdraw_device("unknown"), Err(Refusal::NotFound));
    }

    #[test]
    fn reconnect_brings_a_withdrawn_device_back() {
        let mut sample = Sample::default();
        assert_eq!(sample.reconnect_device("laptop-windows"), Err(Refusal::Already));
        assert_eq!(sample.withdraw_device("laptop-windows"), Ok(Some(1)));
        assert_eq!(sample.reconnect_device("laptop-windows"), Ok(()));
        assert!(sample.devices().iter().all(|d| !d.withdrawn));
        assert_eq!(sample.reconnect_device("unknown"), Err(Refusal::NotFound));
    }

    #[test]
    fn set_places_changes_the_slots_of_a_device() {
        let mut sample = Sample::default();
        assert_eq!(sample.set_places("laptop-windows", 3), Ok(()));
        assert_eq!(sample.devices()[2].slots, Some(3));
        assert_eq!(sample.set_places("unknown", 3), Err(Refusal::NotFound));
    }

    #[test]
    fn admit_stores_the_projects_of_a_device() {
        let mut sample = Sample::default();
        let projects = ["kapel".to_owned()];
        assert_eq!(sample.admit_device("laptop-windows", &projects), Ok(()));
        assert_eq!(sample.devices()[2].projects, projects);
        assert_eq!(sample.admit_device("unknown", &projects), Err(Refusal::NotFound));
    }

    #[test]
    fn connect_adds_a_device_with_the_found_programs() {
        let mut sample = Sample::default();
        let draft = DeviceDraft {
            name: "build-box".to_owned(),
            ..DeviceDraft::default()
        };
        let check = sample.check_device(&draft);
        let missing = check.map(|c| c.programs.iter().filter(|(_, found)| !found).count());
        assert_eq!(missing, Ok(1));
        assert_eq!(sample.connect_device(&draft), Ok(()));
        let devices = sample.devices();
        let added = devices.last().map(|d| (d.name.as_str(), d.programs.join(", ")));
        assert_eq!(added, Some(("build-box", "claude, git, bwrap".to_owned())));
        assert_eq!(sample.connect_device(&draft), Err(Refusal::Already));
    }
}
