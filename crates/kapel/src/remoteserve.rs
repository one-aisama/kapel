//! The ssh devices of `kapel serve`: the `--device` driver and the wiring of a fleet (R-005, R-060, R-061).

use crate::devbeat::{Alive, LocalAlive, SshAlive};
use crate::drive::Driver;
use crate::feed::LocalFeed;
use crate::fleet::FleetAlive;
use crate::fleetharness::FleetHarness;
use crate::harness::LocalHarness;
use crate::localconfig::local_config_text;
use crate::placer::Placer;
use crate::projectfiles::load_project;
use crate::remoteclone::RemoteRepo;
use crate::remoteconnect::connect;
use crate::remoteharness::RemoteHarness;
use crate::serve::{ServeOptions, build_with};
use kapel_core::core::Core;
use kapel_device::SshDevice;
use kapel_env::coderules::CodeRules;
use kapel_plan::PlanFile;
use kapel_wire::linestart::Executor;
use kapel_wire::sessionexec::SessionExecutor;
use std::collections::BTreeMap;
use std::path::PathBuf;
use std::sync::Arc;

/// The driver of `serve --project --device`: connects the device, then builds with its repository.
pub fn remote_driver(core: &mut Core, project: PathBuf, device: &str) -> Result<Driver, String> {
    let config_text = local_config_text(&|name| std::env::var(name).ok())?;
    let remote = connect(core, &config_text, device, &load_project(&project)?.file.name)?;
    let claude = "claude".to_string();
    build_with(
        core,
        ServeOptions {
            project,
            config_text,
            claude,
        },
        None,
        Some(remote),
    )
}

/// Where the sessions of a served project run: the pinned device, else the fleet, else this device.
pub struct Places {
    pub remote: Option<Arc<RemoteRepo>>,
    /// Empty with a pinned device.
    pub fleet: BTreeMap<String, Arc<RemoteRepo>>,
    /// The ssh devices of the local config.
    pub devices: Vec<SshDevice>,
}

/// The session executor of those places and the feed that reads from them; a fleet also gives the placer
/// for the driver. A session cut off from its silent ssh device is retried (R-060, R-063, R-064).
pub fn wire(
    local: LocalHarness,
    feed: LocalFeed,
    places: Places,
    (name, plan, rules): (String, PlanFile, CodeRules),
) -> (Box<dyn Executor + Send>, LocalFeed, Option<Placer>) {
    let Places { remote, fleet, devices } = places;
    let ssh = SshAlive { devices };
    if let Some(remote) = remote {
        let harness = RemoteHarness {
            local,
            remote: remote.clone(),
        };
        let executor = Box::new(SessionExecutor::new(harness, name, plan, rules, None));
        return (executor, feed.with_remote(remote).with_alive(Box::new(ssh)), None);
    }
    if fleet.is_empty() {
        let executor = Box::new(SessionExecutor::new(local, name, plan, rules, None));
        return (executor, feed, None);
    }
    let placer = Placer::default();
    let harness = FleetHarness::new(local, fleet.clone(), placer.clone());
    let executor = Box::new(SessionExecutor::new(harness, name, plan, rules, None));
    let feed = feed.with_fleet(fleet).with_alive(Box::new(FleetAlive { ssh }));
    (executor, feed, Some(placer))
}

/// The desk's sign of life of a serve without a pinned device: the fleet's when the driver places lines (R-063).
pub fn desk_alive(driver: &Driver) -> Box<dyn Alive + Send> {
    if !driver.places() {
        return Box::new(LocalAlive);
    }
    let devices = driver.ssh_devices().to_vec();
    Box::new(FleetAlive {
        ssh: SshAlive { devices },
    })
}
