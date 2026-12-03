//! Sample data of the devices.

use super::Sample;
use crate::data::Refusal;
use crate::data::devices::{DeviceInfo, DeviceSource};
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
                busy: 0,
                slots,
                mem_used_gb,
                mem_total_gb,
                cpu_percent,
                programs: list(programs),
                projects: list(projects),
                withdrawn: false,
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
            device.busy = on.filter(|j| j.state == JobState::Active).count();
        }
        devices
    }

    /// Live jobs go to the first device still connected; without one they stay.
    fn withdraw_device(&mut self, name: &str) -> Result<usize, Refusal> {
        let devices = &mut self.devices.devices;
        let found = devices.iter_mut().find(|d| d.name == name);
        let device = found.ok_or(Refusal::NotFound)?;
        if device.withdrawn {
            return Err(Refusal::Already);
        }
        device.withdrawn = true;
        let Some(target) = devices.iter().find(|d| !d.withdrawn) else {
            return Ok(0);
        };
        let jobs = self.processes.jobs.iter_mut();
        let mut moved = 0;
        for job in jobs.filter(|j| j.device == name && j.state.live()) {
            job.device.clone_from(&target.name);
            moved += 1;
        }
        Ok(moved)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::data::processes::ProcessSource;

    #[test]
    fn withdraw_moves_the_live_jobs_to_another_device() {
        let mut sample = Sample::default();
        assert_eq!(sample.withdraw_device("desk-linux"), Ok(3));
        let jobs = sample.jobs();
        let on_desk: Vec<_> = jobs.iter().filter(|j| j.device == "desk-linux").collect();
        assert!(!on_desk.is_empty() && on_desk.iter().all(|j| !j.state.live()));
        let busy: Vec<_> = sample.machines().iter().map(|m| (m.busy, m.withdrawn)).collect();
        assert_eq!(busy, [(0, true), (4, false), (0, false)]);
    }

    #[test]
    fn withdraw_twice_is_already() {
        let mut sample = Sample::default();
        assert_eq!(sample.withdraw_device("laptop-windows"), Ok(1));
        assert_eq!(sample.withdraw_device("laptop-windows"), Err(Refusal::Already));
        assert_eq!(sample.withdraw_device("unknown"), Err(Refusal::NotFound));
    }
}
