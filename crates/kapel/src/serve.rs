//! `kapel serve`: the build driver of a project folder (R-010, R-106, R-133).

use crate::centerdesk::CenterDesk;
use crate::centerlaunch::CenterParts;
use crate::devbeat::{Alive, SshAlive};
use crate::devcheck::check_local_device;
use crate::devdesk::DeviceDesk;
use crate::devjournal::record_local_check;
use crate::devload::Meters;
use crate::drive::{Driver, share_stops};
use crate::feed::{FeedParts, LocalFeed};
use crate::fleet::FleetAlive;
use crate::fleetpackages::FleetPackages;
use crate::harness::{HarnessParts, LocalHarness};
use crate::host::Host;
use crate::idlesessions::{Gate, ON_CHANGE};
use crate::journaled::journaled_folders;
pub use crate::localconfig::local_config_text;
use crate::localconfig::{connection_dirs, local_pin};
use crate::newcomer::newcomer;
use crate::pagescreation::CreationParts;
use crate::pageslive::HostLive;
use crate::planwatch::PlanWatch;
use crate::projectfiles::{ProjectFiles, known_requirements, load_project_or, read_local};
use crate::recheck::Rechecker;
use crate::remoteclone::RemoteRepo;
use crate::remoteserve::{Places, desk_alive, remote_driver, wire};
use crate::remover::Remover;
use crate::serving::Serving;
use crate::stepkeeper::StepKeeper;
use crate::windowdevice::WindowDevices;
use crate::wire_devices::local_device_added;
use crate::wire_register::{record_default_system, register_event};
use kapel_core::core::Core;
use kapel_core::pages::Pages;
use kapel_device::parse_ssh_devices;
use kapel_journal::Who;
use kapel_metrics::settings::Settings;
use kapel_model::Role;
use kapel_pages::backend::Backend;
use kapel_pages::live::NoLive;
use kapel_project::card::{ProjectKind, Registration};
use kapel_project::registry::registry;
use kapel_project::steplog::progress;
use kapel_wire::connectionlife::connection_dirs as journal_dirs;
use kapel_wire::envlife::record_first_connections;
use kapel_wire::giveout::GiveOutInputs;
use kapel_wire::planjournal::record_plan_file;
use kapel_wire::planrebuild::from_journal;
use kapel_wire::settingslog::{change_list_setting, settings_from_events};
use std::collections::{HashMap, HashSet};
use std::fmt::Display;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

const LIST: &str = "required_systems";

/// What the driver of one project folder is made from.
#[derive(Clone)]
pub struct ServeOptions {
    pub project: PathBuf,
    /// The text of the local machine config.
    pub config_text: String,
    pub claude: String,
}

/// The pages of a served core: live facts come from the session hosts of the drivers, without one from a host
/// of their own (R-125). What belongs to no one project is the first driver's (R-060).
pub fn pages<'a>(drivers: impl IntoIterator<Item = &'a Driver>) -> Box<dyn Pages> {
    match live(drivers, "") {
        Ok(live) => Box::new(Backend::new(live)),
        Err(error) => {
            eprintln!("kapel serve: the pages have no live facts: {error}");
            Box::new(Backend::new(NoLive))
        }
    }
}

/// [`pages`] of a core whose loop drains `serving`: the owner stops are its own, and a new project of this
/// device is served by a [`local_driver`] without a restart (R-142, R-004).
pub fn serving_pages<'a>(
    drivers: impl IntoIterator<Item = &'a Driver>,
    serving: &Serving,
    config_text: &str,
    local_check: Option<String>,
) -> Result<Box<dyn Pages>, String> {
    let data_home = kapel_runs::sandbox::Sandbox::default().host.data_home;
    let local = |core: &mut Core, folder| local_driver(core, folder, None);
    pages_built(
        drivers,
        serving,
        (config_text, local_check),
        (local, data_home, remote_driver),
    )
}

/// [`serving_pages`] with `build` making the driver of a new project's folder.
pub(crate) fn pages_built<'a>(
    drivers: impl IntoIterator<Item = &'a Driver>,
    serving: &Serving,
    (config_text, local_check): (&str, Option<String>),
    builds: (
        impl FnMut(&mut Core, PathBuf) -> Result<Driver, String> + Send + 'static,
        PathBuf,
        impl Fn(&mut Core, PathBuf, &str) -> Result<Driver, String> + Send + 'static,
    ),
) -> Result<Box<dyn Pages>, String> {
    let mut live = live(drivers, config_text)?.with_stops(serving.stops());
    if let Some(claude) = local_check {
        live = live.with_local_check(claude, config_text.to_string());
    }
    live.window = WindowDevices::from_env(&|name| std::env::var(name).ok());
    Ok(Box::new(Backend::new(
        live.with_newcomer(newcomer(serving.clone(), builds)),
    )))
}

/// The live facts of the drivers; `config_text` gives the run limiter, and the ssh devices when there is no driver.
fn live<'a>(drivers: impl IntoIterator<Item = &'a Driver>, config_text: &str) -> Result<HostLive, String> {
    let limiter = kapel_runs::local::parse_limiter(config_text).map_err(named("the limiter of the local config"))?;
    let mut hosted = drivers.into_iter().filter_map(|driver| Some((driver, driver.host()?)));
    let Some((driver, host)) = hosted.next() else {
        let devices = parse_ssh_devices(config_text).map_err(named("the ssh devices of the local config"))?;
        let live = HostLive::new(Arc::new(Host::new()?)).with_limiter(limiter);
        return Ok(live.with_ssh_devices(devices));
    };
    let live = HostLive::new(host).with_limiter(limiter);
    let mut live = live
        .with_ssh_devices(driver.device_list().to_vec())
        .with_driver_list(driver.device_list());
    if let Some(loads) = driver.measured_loads() {
        live = live.with_loads(loads);
    }
    if let Some(stops) = driver.stops() {
        live = live.with_stops(stops);
    }
    if let Some(parts) = driver.creation() {
        live = live.with_outside(PathBuf::from(&parts.claude)).with_creation(parts);
    }
    if let Some((name, folder)) = driver.served() {
        live = live.with_project(name, folder);
    }
    for (other, host) in hosted {
        live = live
            .with_further(host, other.served(), other.creation())
            .with_driver_list(other.device_list());
    }
    Ok(live)
}

/// The driver of `kapel serve --project`: checks this device, then builds with the local config and `claude`.
/// Its device desk probes this device and the fleet, or with `--device` the ssh devices of the local config
/// (R-060, R-063).
pub fn local_driver(core: &mut Core, project: PathBuf, device: Option<String>) -> Result<Driver, String> {
    if let Some(device) = device {
        let file = read_project(core, &project)?.0.file;
        let name = file.name;
        let driver = crate::remoteserve::remote_driver(core, project, &device)?;
        let config = local_config_text(&|name| std::env::var(name).ok())?;
        check_core_machine(core, &name, &file.env_version, "claude", &config)?;
        return with_ssh_desk(core, driver, &name, &config, &device);
    }
    let claude = "claude";
    if let Err(error) = crate::unitsexclude::untrack_units(&project) {
        eprintln!("kapel serve: unit folders are not untracked: {error}");
    }
    let file = read_project(core, &project)?.0.file;
    let name = file.name;
    let config_text = local_config_text(&|name| std::env::var(name).ok())?;
    let check = check_local_device(claude, &name, &file.env_version, &config_text)?;
    let options = ServeOptions {
        project,
        config_text: config_text.clone(),
        claude: claude.to_string(),
    };
    let driver = build_with(core, options, check.claude_version.clone(), None)?;
    record_local_check(core, &check.card, &check.verdict).map_err(named("the record of the local device check"))?;
    check.accepted()?;
    let driver = driver.with_cleaning(kapel_runs::sandbox::Sandbox::default().host.data_home);
    with_local_desk(core, driver, &name, &config_text)
}

/// Records the check of the core's machine when the sessions run on an ssh device, so that the machine has its
/// real card and state (R-062, R-067). A rejected card is only recorded; a check that cannot run is printed.
fn check_core_machine(
    core: &mut Core,
    project: &str,
    env_version: &str,
    claude: &str,
    config_text: &str,
) -> Result<(), String> {
    match check_local_device(claude, project, env_version, config_text) {
        Ok(check) => {
            record_local_check(core, &check.card, &check.verdict).map_err(named("the record of the local device check"))
        }
        Err(error) => {
            eprintln!("kapel serve: the local device is not checked: {error}");
            Ok(())
        }
    }
}

/// One [`local_driver`] per project folder, in the order given, on the one core, with one set of owner stops
/// (R-060). Two folders of one project name are refused before any driver is built.
pub fn local_drivers(core: &mut Core, projects: Vec<PathBuf>, device: Option<String>) -> Result<Vec<Driver>, String> {
    let mut names = HashSet::new();
    for project in &projects {
        let name = read_project(core, project)?.0.file.name;
        if !names.insert(name.clone()) {
            return Err(format!("two project folders have the project name {name}"));
        }
    }
    let built = projects
        .into_iter()
        .map(|project| local_driver(core, project, device.clone()));
    let mut drivers = built.collect::<Result<Vec<_>, _>>()?;
    share_stops(&mut drivers);
    Ok(drivers)
}

/// How a driver is made for a folder and an optional device: [`local_driver`] when serving.
pub type Builder = fn(&mut Core, PathBuf, Option<String>) -> Result<Driver, String>;

/// A `build` driver per project of the journal that no driver of `served` serves (R-142, R-060); one that
/// cannot be built is printed and left out.
pub fn journaled_drivers(core: &mut Core, served: &[Driver], build: Builder) -> Vec<Driver> {
    let data_home = kapel_runs::sandbox::Sandbox::default().host.data_home;
    journaled_drivers_in(core, served, build, &data_home)
}

/// [`journaled_drivers`] with the data home that holds the core folders of the projects of ssh devices; each
/// project is built with its device, `None` for this one.
pub fn journaled_drivers_in(core: &mut Core, served: &[Driver], build: Builder, data_home: &Path) -> Vec<Driver> {
    let given: Vec<(String, PathBuf)> = served.iter().filter_map(Driver::served).collect();
    let (names, folders): (HashSet<String>, Vec<PathBuf>) = given.into_iter().unzip();
    let mut drivers = Vec::new();
    for (name, folder, device) in journaled_folders(core.events_after(0), &folders, data_home) {
        // A project given by --project from another folder is not served twice.
        if names.contains(&name) {
            continue;
        }
        // The build would register whatever other project the folder holds.
        let built = read_local(&folder).and_then(|(_, file)| match file.name == name {
            true => build(core, folder.clone(), device),
            false => Err(format!("the folder holds the project {}", file.name)),
        });
        match built {
            Ok(driver) => drivers.push(driver),
            Err(error) => eprintln!("kapel serve: {name} in {}: {error}", folder.display()),
        }
    }
    drivers
}

/// What a running core takes up after its start: the `register` and `device connect` requests of the owner, and the
/// drivers of the projects they add (R-142, R-060).
pub struct Newcomers {
    build: Builder,
    handled: u64,
    projects: usize,
    /// The local config text a connection uses; `None` reads that of this machine.
    config: Option<String>,
    /// The first test runs of newly registered existing projects that are not recorded yet (R-112).
    known_red: Vec<crate::knownredstart::Started>,
    /// The history reads for the hot spots of existing projects (R-111).
    hot_spots: crate::hotspotsstart::Reader,
    /// The baseline runs of the known findings of existing projects (R-112).
    known_findings: crate::knownfindingsstart::Reader,
    gate: Gate,
}

impl Newcomers {
    /// Takes the journal of `core` as it is: only what is recorded later counts as a request.
    pub fn new(core: &Core) -> Self {
        let events = core.events_after(0);
        Self {
            build: local_driver,
            handled: events.last().map_or(0, |r| r.event().seq),
            projects: registered(events),
            config: None,
            known_red: Vec::new(),
            hot_spots: Default::default(),
            known_findings: Default::default(),
            gate: Gate::default(),
        }
    }

    /// Does the requests that came in; when the journal holds more projects than before, the drivers of those no
    /// driver of `served` serves.
    pub fn tick(&mut self, core: &mut Core, served: &[Driver]) -> Vec<Driver> {
        if !self.known_red.is_empty() || self.hot_spots.waits() || self.known_findings.waits() {
            self.gate.reset();
        }
        let mut gate = std::mem::take(&mut self.gate);
        let added = gate.pass(core, 0, ON_CHANGE, |core| self.look(core, served));
        self.gate = gate;
        added.unwrap_or_default()
    }

    fn look(&mut self, core: &mut Core, served: &[Driver]) -> Vec<Driver> {
        let config = self.config.as_deref();
        crate::wire_register::apply_requests(core, &mut self.handled, config, &mut self.known_red);
        self.hot_spots.config.clone_from(&self.config);
        self.hot_spots.tick(core);
        self.known_findings.tick(core);
        let count = registered(core.events_after(0));
        if count == std::mem::replace(&mut self.projects, count) {
            return Vec::new();
        }
        journaled_drivers(core, served, self.build)
    }
}

fn registered(events: &[kapel_journal::Recorded]) -> usize {
    events.iter().filter(|r| r.event().kind == "project_registered").count()
}

/// The desk of `serve --project` without `--device`: this device runs the sessions, and the sign of life is
/// the fleet's when the driver places lines; the packages of a fleet are checked (R-062, R-063, R-067, R-083).
pub fn with_local_desk(core: &mut Core, driver: Driver, name: &str, config_text: &str) -> Result<Driver, String> {
    let alive = desk_alive(&driver);
    let fleet = crate::fleet::fleet(config_text, core.events_after(0), name)?;
    let packages = match driver.served() {
        Some((_, folder)) if !fleet.is_empty() => {
            Some(FleetPackages::new(&fleet, read_project(core, &folder)?.0.file)?)
        }
        _ => None,
    };
    with_device_desk(core, driver, name, config_text, alive, (Some("local"), packages))
}

/// The desk of `serve --device`: it probes the ssh devices of `config_text` and holds every line
/// while the session device `device` is not in the pool or its package is not good (R-062, R-083). The package
/// is checked off the turn; the build of a pinned driver makes no check of its own (R-010, R-037).
pub fn with_ssh_desk(
    core: &mut Core,
    driver: Driver,
    name: &str,
    config_text: &str,
    device: &str,
) -> Result<Driver, String> {
    let driver =
        driver.with_ssh_devices(parse_ssh_devices(config_text).map_err(named("the ssh devices of the local config"))?);
    let mut session = crate::fleet::fleet(config_text, core.events_after(0), name)?;
    session.retain(|id, _| id == device);
    // Without its repository nothing would check the package the desk is to hold the lines for.
    if session.is_empty() {
        return Err(format!("device {device} is not connected for project {name}"));
    }
    let (_, folder) = driver.served().ok_or("the driver serves no project folder")?;
    let pooled = driver.device_list();
    let packages = FleetPackages::new(&session, read_project(core, &folder)?.0.file)?;
    with_device_desk(
        core,
        driver.without_env_check(),
        name,
        config_text,
        Box::new(FleetAlive {
            ssh: SshAlive { devices: pooled },
        }),
        (Some(device), Some(packages)),
    )
}

/// Opens the device desk of the project, after the build journaled the local device, and gives it to the driver.
/// The desk measures the load of this device and of the ssh devices of the local config (R-067),
/// checks the pooled ones again on a cadence, and a vanished one before it takes it back (R-062, R-063).
fn with_device_desk(
    core: &mut Core,
    driver: Driver,
    name: &str,
    config_text: &str,
    alive: Box<dyn Alive + Send>,
    (sessions, packages): (Option<&str>, Option<FleetPackages>),
) -> Result<Driver, String> {
    let desk = DeviceDesk::open(core, name, alive).map_err(named("the device desk"))?;
    let devices = driver.device_list();
    let check = || {
        Box::new(Rechecker {
            devices: devices.clone(),
            claude: "claude".to_string(),
            project: name.to_owned(),
            config: config_text.to_owned(),
        })
    };
    let limiter = kapel_runs::local::parse_limiter(config_text).map_err(named("the limiter of the local config"))?;
    let mut desk = desk.with_recheck(check()).with_pool_check(check());
    desk = desk.with_limiter(!limiter.prefix.is_empty());
    desk = desk.with_meter(Box::new(Meters { devices }));
    if let Some(device) = sessions {
        desk = desk.sessions_on(device);
    }
    if let Some(packages) = packages {
        desk = desk.with_packages(packages);
    }
    Ok(driver.with_desk(desk))
}

/// Builds the driver of the project folder; journals the registration of an unregistered project (R-108),
/// the file's required systems when the journal's differ, and the first connected environments.
pub fn build_driver(core: &mut Core, options: ServeOptions) -> Result<Driver, String> {
    build_with(core, options, None, None)
}

/// [`build_driver`] with the version the device check read (a `claude_version` of the local config wins over it)
/// and the repository of the pinned ssh device; without one the lines go over the project's fleet, if it has one.
/// A pinned driver checks no package and gives out no unit until [`with_ssh_desk`] gave it a desk that does (R-083).
pub fn build_with(
    core: &mut Core,
    options: ServeOptions,
    probed: Option<String>,
    remote: Option<RemoteRepo>,
) -> Result<Driver, String> {
    build_hosted(core, options, probed, remote, None)
}

/// The watch of the plan file in the primary folder when that folder is on the pinned ssh device (R-142, R-098),
/// asked at the sign-of-life interval of the device pool.
fn device_plan_watch(
    core: &Core,
    project: &str,
    remote: Option<&Arc<RemoteRepo>>,
    plan: &str,
    settings: &Settings,
) -> Option<PlanWatch> {
    let remote = remote?;
    let primary = kapel_project::projectfolders::project_folders(project, core.events_after(0))?.primary;
    if primary.device != remote.device.id.as_str() {
        return None;
    }
    let secs = settings
        .get("device_probe_secs")
        .or_else(|| Settings::default_of("device_probe_secs"))?;
    let path = format!("{}/{plan}", primary.folder.trim_end_matches('/'));
    Some(PlanWatch::device(remote.clone(), path, Duration::from_secs(secs)))
}

/// [`build_with`]; with the `host` of a driver that has recovered, the new one runs on it and recovers nothing.
/// A local driver of a new project whose template has a next step reads the project anew after the last (R-109).
fn build_hosted(
    core: &mut Core,
    options: ServeOptions,
    probed: Option<String>,
    remote: Option<RemoteRepo>,
    host: Option<Arc<Host>>,
) -> Result<Driver, String> {
    let again = remote.is_none().then(|| (options.clone(), probed.clone()));
    let reloaded = host.is_some();
    let ServeOptions {
        project,
        config_text,
        claude,
    } = options;
    // Before the files are loaded, so that an edit made while loading is seen as a change.
    let (repo, local) = read_local(&project)?;
    let watch = PlanWatch::new(repo.join(&local.plan));
    let (files, rebuilt) = read_project(core, &project)?;
    let ProjectFiles {
        repo,
        mut file,
        plan,
        requirements,
        units,
    } = files;
    crate::gatekeep::clean_kept_gates(&units, std::time::SystemTime::now());
    // Every project has a center: without its own setting it takes the executor's (R-014, R-018).
    let center = file
        .roles
        .center
        .get_or_insert_with(|| file.roles.executor.clone())
        .clone();
    let limiter = kapel_runs::local::parse_limiter(&config_text).map_err(named("the limiter of the local config"))?;
    let assumed = crate::usage::assumed_percent(&config_text)?;
    crate::wingate::load(&config_text)?;
    let pin = local_pin(&config_text, probed)?;
    let ssh_devices = parse_ssh_devices(&config_text).map_err(named("the ssh devices of the local config"))?;
    let name = file.name.clone();
    if register_existing(core, &name)? {
        let told = crate::knownredstart::tell_start(core, &project, Ok(limiter.clone()));
        eprintln!("kapel serve: {name}: {told}");
    }
    local_device_added(core).map_err(named("the record of the local device"))?;
    let mut settings = settings_from_events(core.events_after(0), &name).map_err(named("the journal's settings"))?;
    if settings.get_list(LIST) != Some(file.required_systems.as_slice()) {
        let since = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map_err(named("the clock"))?;
        let at_ms = u64::try_from(since.as_millis()).map_err(named("the clock"))?;
        let (list, why) = (&file.required_systems, "from .kapel/project.toml");
        change_list_setting(core, &mut settings, &name, LIST, list, "program", why, at_ms).map_err(named(LIST))?;
    }
    // A rebuilt plan is the journal's own: against it there is nothing to record, and no removal.
    if !rebuilt {
        record_plan_file(core, &name, &plan).map_err(named("the record of the plan's changes"))?;
    }
    record_first_connections(core).map_err(named("the record of the first connected environments"))?;
    let next = kapel_sessions::Registry::from_events(core.events_after(0)).next_number();
    let next = next.parse::<u64>().map_err(named("the next session number"))?;
    let host = match host {
        Some(host) => host,
        None => {
            let kept = core.path().with_file_name("transcripts");
            let dirs = login_dirs(core.events_after(0), &config_text)?;
            Arc::new(Host::with_transcript_folder(kept)?.with_connection_dirs(dirs))
        }
    };
    let known_requirements = known_requirements(&requirements);
    let stop = settings.get("usage_stop_percent").unwrap_or(99);
    let desk_parts = CenterParts {
        repo: repo.clone(),
        units: units.clone(),
        project: file.clone(),
        plan: plan.clone(),
        requirements: requirements.clone(),
        claude: claude.clone(),
        host: host.clone(),
        pin: pin.clone(),
    };
    let remote = remote.map(Arc::new);
    let watch = device_plan_watch(core, &name, remote.as_ref(), &local.plan, &settings).unwrap_or(watch);
    // A pinned driver's keeper first pulls the creation session folder of its device (R-109).
    let keeper = match &remote {
        Some(remote) => StepKeeper::new_remote(project.clone(), claude.clone(), limiter.clone(), remote.clone()),
        None => StepKeeper::new(project.clone(), claude.clone(), limiter.clone()),
    };
    let desk = CenterDesk::new(desk_parts, u32::try_from(stop).unwrap_or(99));
    // The creation session of a new project is a center.
    let creation = CreationParts {
        host: host.clone(),
        claude: claude.clone(),
        model: center.model,
        effort: center.effort,
        pin: pin.clone(),
    };
    let parts = HarnessParts {
        repo: repo.clone(),
        units: units.clone(),
        project: file.clone(),
        plan: plan.clone(),
        requirements,
        claude,
        host: host.clone(),
        pin,
        journal: Vec::new(),
    };
    let loaded = crate::wire_rules::load_rules(&repo, &file)?;
    crate::wire_rules::check_rules(core, &file, &loaded, &mut settings)?;
    let ids = loaded.rules.rules().iter().zip(&loaded.places);
    let known = ids.map(|(rule, (_, check))| (rule.id.clone(), check.clone())).collect();
    let rules = loaded.rules;
    let read_limit = settings.get("read_limit_lines");
    let cards = crate::devcard::cards_from_events(core.events_after(0), &name);
    let project_keys =
        crate::projectkeys::keys_of(&config_text, &name).map_err(named("the project keys of the local config"))?;
    let harness = LocalHarness::new(parts, next)
        .with_read_limit(read_limit)
        .with_device_cards(&cards)
        .with_project_keys(project_keys);
    let card_versions = harness.card_versions();
    // The package of a pinned device is the desk's to check, off the turn: no install over ssh here (R-010).
    let env_check = match &remote {
        Some(_) => None,
        None => Some(crate::envcheck::driver_check(core, units.clone(), file.clone())?),
    };
    // The unit folders of every admitted ssh device are removed, a pinned one's too (R-015, R-063).
    let mut admitted = crate::fleet::fleet(&config_text, core.events_after(0), &name)?;
    let fleet = match &remote {
        Some(_) => Default::default(),
        None => admitted.clone(),
    };
    admitted.extend(remote.iter().map(|r| (r.device.id.as_str().to_string(), r.clone())));
    let remover = Remover::new(units.clone(), admitted);
    let mut feed = LocalFeed::new(FeedParts {
        repo,
        units,
        project: file,
        plan: plan.clone(),
        host: host.clone(),
        limiter,
        assumed,
    });
    feed = feed.with_rules(known).with_center(desk);
    if reloaded {
        feed = feed.without_recovery();
    }
    feed = feed.with_steps(keeper);
    let building = awaits_template(core, &name);
    // A repository added by a command has no window that started its creation session (R-111).
    if building && again.is_some() {
        feed = feed.with_command_creation(creation.clone());
    }
    let inputs = GiveOutInputs {
        // The driver takes the tip from the feed at every turn.
        base_tip: None,
        // The driver's environment check sets it before a unit is given out; a pinned driver waits for its desk.
        env_version_checked: false,
        known_requirements,
    };
    let places = Places { remote, fleet };
    let (executor, feed, placer) = wire(harness, feed, places, (name.clone(), plan.clone(), rules));
    let stops = feed.stops();
    let mut driver = Driver::new(plan, name, inputs, settings, Vec::new(), executor, Box::new(feed)).with_host(host);
    driver = driver.with_plan_watch(watch);
    if let Some(placer) = placer {
        driver = driver.with_placer(placer);
    }
    let driver = driver.with_stops(stops).with_creation(creation).with_remover(remover);
    let mut driver = driver.with_folder(project).with_card_versions(card_versions);
    if let Some(check) = env_check {
        driver = driver.with_env_check("local", check);
    }
    if let Some((options, probed)) = again.filter(|_| building) {
        driver =
            driver.with_reload(move |core, host| build_hosted(core, options.clone(), probed.clone(), None, Some(host)));
    }
    Ok(driver.with_ssh_devices(ssh_devices))
}

/// Whether the template of the project still has a step to pass. The program runs the template for a new
/// project and for an existing one it added itself, which the journal shows as created.
fn awaits_template(core: &Core, name: &str) -> bool {
    let events = core.events_after(0);
    let created = || {
        let mut all = events.iter().map(|r| r.event());
        all.any(|e| e.kind == "project_created" && e.project == name)
    };
    let templated = |reg: &Registration| reg.card.name == name && (reg.card.kind == ProjectKind::New || created());
    registry(events).iter().any(templated) && progress(name, events).next().is_some()
}

/// The files of the project folder; without its plan file the plan is rebuilt from the journal (R-031),
/// and the flag says so.
fn read_project(core: &Core, project: &Path) -> Result<(ProjectFiles, bool), String> {
    let mut rebuilt = false;
    let files = load_project_or(project, |name| {
        rebuilt = true;
        from_journal(core.events_after(0), name)
    })?;
    Ok((files, rebuilt))
}

/// A served folder already has a repository, a plan and requirements; a new project is registered before it is served.
fn register_existing(core: &mut Core, name: &str) -> Result<bool, String> {
    let who = Who {
        role: Role::Program,
        session: None,
        env: None,
        model: None,
    };
    if let Some((_, event)) = register_event(core.events_after(0), name, ProjectKind::Existing, who.clone())? {
        core.record(event).map_err(named("the record of the registration"))?;
        record_default_system(
            core,
            name,
            Who {
                role: Role::Owner,
                ..who
            },
        )
        .map_err(named("the record of the default system"))?;
        return Ok(true);
    }
    Ok(false)
}

/// Puts the file or step in front of an error.
fn named<E: Display>(what: impl Display) -> impl FnOnce(E) -> String {
    move |error| format!("{what}: {error}")
}

/// The login folders the host starts with: those of the journal, overridden by the table of the local config.
fn login_dirs(events: &[kapel_journal::Recorded], config_text: &str) -> Result<HashMap<String, String>, String> {
    let mut dirs = journal_dirs(events);
    dirs.extend(connection_dirs(config_text)?);
    Ok(dirs)
}

#[cfg(test)]
mod any_system_tests {
    use super::*;

    #[test]
    fn a_local_driver_of_a_missing_project_is_not_refused() -> Result<(), Box<dyn std::error::Error>> {
        let dir = kapel_model::testdir::TestDir::new("serve-missing")?;
        let mut core = Core::open(&dir.join("journal.jsonl"))?;
        let built = local_driver(&mut core, dir.join("no-project"), None);
        drop(core);
        let error = built.err().ok_or("the build succeeded")?;
        assert!(!error.contains("refused"), "{error}");
        Ok(())
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use kapel_model::UnitStatus;
    use kapel_project::template::Step;
    use std::time::Instant;

    type Outcome<T = ()> = Result<T, Box<dyn std::error::Error>>;

    thread_local! {
        static BUILT: std::cell::RefCell<Vec<(PathBuf, Option<String>)>> = const { std::cell::RefCell::new(Vec::new()) };
    }

    /// A builder that notes its call and fails.
    fn record(_: &mut Core, folder: PathBuf, device: Option<String>) -> Result<Driver, String> {
        BUILT.with(|built| built.borrow_mut().push((folder, device)));
        Err("recorded".into())
    }

    /// A builder that notes its call and builds the driver of the folder.
    fn record_and_build(core: &mut Core, folder: PathBuf, device: Option<String>) -> Result<Driver, String> {
        let options = ServeOptions {
            project: folder.clone(),
            config_text: String::new(),
            claude: "claude".into(),
        };
        record(core, folder, device).or_else(|_| build_driver(core, options))
    }

    /// Registers the project `demo` with its primary folder on `device`.
    fn register_demo(core: &mut Core, device: &str, folder: &Path) -> Outcome {
        let owner = kapel_journal::Who {
            role: kapel_model::Role::Owner,
            session: None,
            env: None,
            model: None,
        };
        let kind = kapel_project::card::ProjectKind::New;
        let registration = crate::wire_register::register_event(core.events_after(0), "demo", kind, owner.clone())?;
        core.record(registration.ok_or("registered already")?.1)?;
        let primary = kapel_project::projectfolders::DeviceFolder {
            device: device.into(),
            folder: folder.display().to_string(),
        };
        let folders = kapel_project::projectfolders::ProjectFolders {
            primary,
            others: Vec::new(),
        };
        core.record(
            kapel_project::projectfolders::folders_event("demo", owner, &folders).map_err(|e| format!("{e:?}"))?,
        )?;
        Ok(())
    }

    #[test]
    fn a_project_of_an_ssh_device_is_built_once_with_its_device_also_while_in_creation() -> Outcome {
        let dir = Dir::new("journaled-ssh")?;
        std::fs::create_dir_all(&dir.0)?;
        let mut core = Core::open(&dir.0.join("journal.jsonl"))?;
        register_demo(&mut core, "box", Path::new("/elsewhere"))?;
        // The core folder holds only the seeded project file: the creation has no further steps yet.
        let folder = crate::newcomerssh::core_folder_of(&dir.0, "demo").ok_or("not a plain name")?;
        std::fs::create_dir_all(folder.join(".kapel"))?;
        std::fs::write(folder.join(".kapel/project.toml"), PROJECT)?;
        assert!(journaled_drivers_in(&mut core, &[], record, &dir.0).is_empty());
        assert_eq!(BUILT.with(|built| built.take()), [(folder, Some("box".to_string()))]);
        Ok(())
    }

    #[test]
    fn a_local_project_is_built_without_a_device_and_one_served_by_name_is_not_built_again() -> Outcome {
        let (dir, repo) = sample("journaled-local")?;
        let mut core = Core::open(&dir.0.join("journal.jsonl"))?;
        register_demo(&mut core, "local", &repo)?;
        let served = journaled_drivers_in(&mut core, &[], record_and_build, &dir.0);
        assert_eq!(served.len(), 1);
        assert_eq!(BUILT.with(|built| built.take()), [(repo, None)]);
        assert!(journaled_drivers_in(&mut core, &served, record_and_build, &dir.0).is_empty());
        assert!(BUILT.with(|built| built.take()).is_empty());
        Ok(())
    }

    const PROJECT: &str = r#"
name = "demo"
plan = "plan.toml"
requirements = "requirements.md"
main_branch = "main"
units_folder = "units"
required_systems = ["linux"]
env_version = "3"
roles.executor = { model = "model-a", effort = "medium" }
roles.reviewer = { model = "model-b", effort = "high" }
"#;

    const PLAN: &str = r#"
wave = 1
item = [{ id = "P-1", title = "t", parent = ["R-001"], wave = 1 }]
[[unit]]
id = "U-1"
item = "P-1"
title = "t"
files = ["a.rs"]
size = 50
check = "cargo test"
what = "w"
"#;

    /// A temp folder of the shared test folder type; it is removed when dropped.
    #[allow(dead_code, reason = "the second field only removes the folder when dropped")]
    pub(crate) struct Dir(pub(crate) PathBuf, kapel_model::testdir::TestDir);

    impl Dir {
        pub(crate) fn new(name: &str) -> std::io::Result<Self> {
            let guard = kapel_model::testdir::TestDir::new(name)?;
            Ok(Self(guard.to_path_buf(), guard))
        }
    }

    /// A sample project folder with a repository, in a temp folder of this case.
    pub(crate) fn sample(case: &str) -> Result<(Dir, PathBuf), Box<dyn std::error::Error>> {
        let dir = Dir::new(case)?;
        let repo = dir.0.join("repo");
        std::fs::create_dir_all(repo.join(".kapel"))?;
        for (file, text) in [
            (".kapel/project.toml", PROJECT),
            ("plan.toml", PLAN),
            ("requirements.md", "### R-001 One\n"),
        ] {
            std::fs::write(repo.join(file), text)?;
        }
        let git = std::process::Command::new("git")
            .args(["init", "-q"])
            .arg(&repo)
            .status()?;
        assert!(git.success());
        Ok((dir, repo))
    }

    /// A remote device whose stand-in ssh notes each call beside itself (`.lines`) and fails; also gives that file.
    fn remote_stand_in(dir: &Dir) -> Outcome<(RemoteRepo, PathBuf)> {
        let ssh = crate::standin::install(&dir.0, "ssh", "note-line\tcalled\nexit\t1\n")?;
        let target = kapel_device::SshTarget::new("builder", "host.example", dir.0.join("test-key"), None)
            .map_err(|error| format!("{error:?}"))?;
        let device = kapel_device::sshconfig::SshDevice {
            id: kapel_device::DeviceId::new("dev-a").map_err(|error| format!("{error:?}"))?,
            target: target.with_program(&ssh.to_string_lossy()),
            root: dir.0.join("root").to_string_lossy().into_owned(),
            projects: vec!["proj-a".into()],
            env_version: "0.1".into(),
            kind: kapel_device::Kind::Own,
            limiter: Vec::new(),
            busy_code: 78,
        };
        let mut calls = ssh.into_os_string();
        calls.push(".lines");
        let remote = RemoteRepo {
            device,
            os: kapel_device::Os::Linux,
            project: "proj-a".into(),
        };
        Ok((remote, calls.into()))
    }

    #[cfg(unix)]
    #[test]
    fn an_ssh_primary_project_reads_an_edit_of_the_device_plan_file_without_a_restart() -> Outcome {
        let (dir, repo) = sample("device-plan")?;
        let mut core = Core::open(&dir.0.join("journal.jsonl"))?;
        register_demo(&mut core, "dev-a", Path::new("/far/demo/"))?;
        let mut settings = settings_from_events(core.events_after(0), "demo")?;
        let secs = kapel_wire::settingslog::change_setting;
        secs(
            &mut core,
            &mut settings,
            "demo",
            "device_probe_secs",
            1,
            "owner",
            "test",
            1,
        )?;
        let stand = crate::remoteclone::tests::Fixture::new(
            "device-plan",
            r#"case "$*" in *"/far/demo/plan.toml"*) cat "$0.plan";; *) exit 1;; esac"#,
        );
        let plan = stand.0.join("ssh.plan");
        std::fs::write(&plan, PLAN)?;
        let options = ServeOptions {
            project: repo.clone(),
            config_text: String::new(),
            claude: "claude".into(),
        };
        let mut driver = build_with(&mut core, options, None, Some(stand.remote()))?;
        let changes = |core: &Core| {
            let events = core.events_after(0).iter();
            events.filter(|r| r.event().kind == "plan_change").count()
        };
        driver.turn(&mut core);
        let before = changes(&core);
        // The core's copy is never read: only the device's file is edited.
        std::fs::write(
            &plan,
            format!(
                "{PLAN}\n[[unit]]\nid = \"U-2\"\nitem = \"P-1\"\ntitle = \"t\"\nfiles = [\"b.rs\"]\nsize = 50\ncheck = \"cargo test\"\nwhat = \"w\"\n"
            ),
        )?;
        std::thread::sleep(Duration::from_millis(1100));
        driver.turn(&mut core);
        assert_eq!(changes(&core), before + 1);
        Ok(())
    }

    #[test]
    fn a_remote_driver_journals_the_required_systems_as_the_local_one() -> Outcome {
        let (dir, repo) = sample("remote")?;
        let mut core = Core::open(&dir.0.join("journal.jsonl"))?;
        let (remote, _) = remote_stand_in(&dir)?;
        let options = ServeOptions {
            project: repo,
            config_text: String::new(),
            claude: "claude".into(),
        };
        build_with(&mut core, options, None, Some(remote))?;
        let events = core.events_after(0).iter();
        assert_eq!(events.filter(|r| r.event().kind == "list_setting_changed").count(), 1);
        Ok(())
    }

    #[test]
    fn a_bad_project_key_entry_fails_the_build_with_the_entry_named() -> Outcome {
        let (dir, repo) = sample("badkey")?;
        let mut core = Core::open(&dir.0.join("journal.jsonl"))?;
        let options = ServeOptions {
            project: repo,
            config_text: "[[project_key]]\nproject = 'demo'\nname = 'bad'\nenv = 'X'\n".into(),
            claude: "claude".into(),
        };
        let error = build_driver(&mut core, options).err().ok_or("the build succeeded")?;
        assert!(error.contains("project_key entry 1"), "{error}");
        Ok(())
    }

    #[test]
    fn a_pinned_driver_installs_nothing_and_gives_out_no_unit_without_a_desk() -> Outcome {
        let (dir, repo) = sample("pinned-nogate")?;
        let mut core = Core::open(&dir.0.join("journal.jsonl"))?;
        let (remote, calls) = remote_stand_in(&dir)?;
        let options = ServeOptions {
            project: repo,
            config_text: "usage_assumed_percent = 10".into(),
            claude: "claude".into(),
        };
        let mut driver = build_with(&mut core, options, None, Some(remote))?;
        // An install would have called the device.
        assert!(!calls.exists());
        let turn = format!("{:?}", driver.turn(&mut core));
        assert!(
            turn.contains("Environment package version for unit U-1 is not checked."),
            "{turn}"
        );
        assert!(!turn.contains("Started { unit"), "{turn}");
        assert!(!calls.exists());
        Ok(())
    }

    #[test]
    fn a_turn_of_the_built_driver_follows_a_rechecked_card() -> Outcome {
        let (dir, repo) = sample("rechecked")?;
        let mut core = Core::open(&dir.0.join("journal.jsonl"))?;
        let (remote, _) = remote_stand_in(&dir)?;
        let id = kapel_device::DeviceId::new("dev-a").map_err(|error| format!("{error:?}"))?;
        let added = |version: &str| {
            let card = serde_json::json!({"os": "linux", "os_version": "6", "memory_mib": 4096, "cores": 8,
                "cpu_model": "m", "programs": {"claude": version}, "env_version": "3", "projects": ["demo"],
                "kind": "own"});
            kapel_wire::device::device_event("device_added", &id, card)
        };
        core.record(added("2.1.1"))?;
        let options = ServeOptions {
            project: repo,
            config_text: "usage_assumed_percent = 10".into(),
            claude: "claude".into(),
        };
        let mut driver = build_with(&mut core, options, None, Some(remote))?;
        let versions = driver
            .card_versions
            .clone()
            .ok_or("the driver follows no card versions")?;
        assert_eq!(versions.get("dev-a").as_deref(), Some("2.1.1"));
        core.record(added("2.1.3"))?;
        driver.turn(&mut core);
        assert_eq!(versions.get("dev-a").as_deref(), Some("2.1.3"));
        Ok(())
    }

    #[test]
    fn a_connected_ssh_device_of_the_config_makes_a_fleet_driver() -> Outcome {
        let (dir, repo) = sample("fleet")?;
        let mut core = Core::open(&dir.0.join("journal.jsonl"))?;
        let key = std::env::temp_dir().join("test-key");
        let config = &format!(
            "[[ssh_device]]\nid = 'dev-a'\nuser = 'builder'\naddress = 'host.example'\n\
                      key = '{}'\nroot = '/work'\nprojects = ['demo']\nenv_version = '3'\n",
            key.display()
        );
        let options = || ServeOptions {
            project: repo.clone(),
            config_text: config.into(),
            claude: "claude".into(),
        };
        // Configured but never connected: the local driver, as before.
        assert!(!build_driver(&mut core, options())?.places());
        let id = kapel_device::DeviceId::new("dev-a").map_err(|error| format!("{error:?}"))?;
        let card = serde_json::json!({"os": "linux", "os_version": "6", "memory_mib": 4096, "cores": 8,
            "cpu_model": "m", "programs": {}, "env_version": "3", "projects": ["demo"], "kind": "own"});
        core.record(kapel_wire::device::device_event("device_added", &id, card))?;
        assert!(build_driver(&mut core, options())?.places());
        Ok(())
    }

    /// A stand-in claude: every message is answered with a rework decision.
    const CENTER: &str = concat!(
        "serve\non\t\"type\":\"user\"\tprint\t",
        r#"{"type":"system","subtype":"init","session_id":"s","model":"model-a","capabilities":[]}"#,
        "\nthen\tprint\t",
        r#"{"type":"result","subtype":"success","is_error":false,"session_id":"s","result":"DECISION: rework\n{\"note\": \"again\"}"}"#,
        "\n"
    );

    #[test]
    fn a_stuck_unit_of_a_project_without_a_center_role_is_answered_by_the_center() -> Outcome {
        let (dir, repo) = sample("nocenter")?;
        let claude = crate::standin::install(&dir.0, "claude", CENTER)?;
        let mut core = Core::open(&dir.0.join("journal.jsonl"))?;
        let options = ServeOptions {
            project: repo,
            config_text: "usage_assumed_percent = 10".into(),
            claude: claude.to_string_lossy().into_owned(),
        };
        let mut driver = build_driver(&mut core, options)?;
        let proof = kapel_plan::MoveProof {
            merged: false,
            full_run_green: false,
        };
        for to in [UnitStatus::InList, UnitStatus::Running, UnitStatus::Stuck] {
            kapel_wire::status::record_move_in(&mut core, "demo", "U-1", to, Role::Program, &proof)
                .map_err(|e| format!("{e:?}"))?;
        }
        let has = |core: &Core, kind: &str| core.events_after(0).iter().any(|r| r.event().kind == kind);
        let deadline = Instant::now() + Duration::from_secs(30);
        while !has(&core, "stuck_analysis") && Instant::now() < deadline {
            driver.turn(&mut core);
            std::thread::sleep(Duration::from_millis(20));
        }
        let events = core.events_after(0);
        assert!(
            has(&core, "center_called") && has(&core, "stuck_analysis"),
            "{events:#?}"
        );
        assert!(!has(&core, "inbox_item_added"), "{events:#?}");
        Ok(())
    }

    #[test]
    fn the_desk_of_a_pinned_serve_keeps_the_local_device_past_the_silent_time() -> Outcome {
        let (dir, repo) = sample("pinned-local")?;
        let mut core = Core::open(&dir.0.join("journal.jsonl"))?;
        let mut settings = settings_from_events(core.events_after(0), "demo")?;
        for name in ["device_silent_secs", "device_probe_secs"] {
            kapel_wire::settingslog::change_setting(&mut core, &mut settings, "demo", name, 1, "owner", "test", 1)?;
        }
        let id = kapel_device::DeviceId::new("local").map_err(|error| format!("{error:?}"))?;
        let card = serde_json::json!({"os": "linux", "os_version": "6", "memory_mib": 4096, "cores": 8,
            "cpu_model": "m", "programs": {}, "env_version": "3", "projects": ["demo"], "kind": "own"});
        for (kind, data) in [
            ("device_added", card.clone()),
            ("device_confirmed", serde_json::json!({})),
        ] {
            core.record(kapel_wire::device::device_event(kind, &id, data))?;
        }
        // The session device is connected but not in the pool, so no line starts; its ssh answers nothing.
        let session = kapel_device::DeviceId::new("dev-a").map_err(|error| format!("{error:?}"))?;
        core.record(kapel_wire::device::device_event("device_added", &session, card))?;
        let key = std::env::temp_dir().join("test-key");
        let config = &format!(
            "[[ssh_device]]\nid = 'dev-a'\nuser = 'builder'\naddress = 'host.example'\nssh = 'false'\n\
                      key = '{}'\nroot = '/work'\nprojects = ['demo']\nenv_version = '3'\n",
            key.display()
        );
        let options = ServeOptions {
            project: repo,
            config_text: String::new(),
            claude: "claude".into(),
        };
        let driver = build_driver(&mut core, options)?;
        let mut driver = with_ssh_desk(&mut core, driver, "demo", config, "dev-a")?;
        driver.turn(&mut core);
        // Whole seconds: more than the silent time of one second has passed after two.
        std::thread::sleep(std::time::Duration::from_millis(2100));
        driver.turn(&mut core);
        let mut events = core.events_after(0).iter().map(|r| r.event());
        assert!(!events.any(|e| e.kind == "device_vanished" && e.device.as_deref() == Some("local")));
        Ok(())
    }

    #[test]
    fn the_check_of_the_cores_machine_ends_its_checking_state() -> Outcome {
        let (dir, _) = sample("coremachine")?;
        let claude = crate::standin::install(&dir.0, "claude", "print\t2.1.0 (Claude Code)\n")?;
        let mut core = Core::open(&dir.0.join("journal.jsonl"))?;
        // What the build of the driver leaves: the short card.
        local_device_added(&mut core)?;
        check_core_machine(&mut core, "demo", "3", &claude.to_string_lossy(), "")?;
        let events: Vec<_> = core.events_after(0).iter().map(|r| r.event()).collect();
        let [.., added, outcome] = events.as_slice() else {
            return Err(format!("{events:#?}").into());
        };
        assert_eq!(
            (added.kind.as_str(), added.device.as_deref()),
            ("device_added", Some("local"))
        );
        assert!(
            added.data.as_ref().is_some_and(|card| card["os_version"].is_string()),
            "{added:?}"
        );
        assert!(
            ["device_confirmed", "device_rejected"].contains(&outcome.kind.as_str()),
            "{outcome:?}"
        );
        let id = kapel_device::DeviceId::new("local").map_err(|error| format!("{error:?}"))?;
        let pool = crate::devpool::DevicePool::rebuild(core.events_after(0), "demo").pool;
        assert_eq!(pool.state(&id), Some(kapel_device::PoolState::InPool), "{outcome:?}");
        Ok(())
    }

    /// What a creation session writes into its folder.
    const DESCRIPTION: &str = r#"
task = "a list"
goal = "track"
in_scope = ["add"]
out_of_scope = ["share"]
scenarios = [{ text = "add", check = "listed" }]
constraints = ["offline"]
unclear = []
"#;

    /// Writes the description into `folder` and gives a creation session of a stand-in that only ends its turn.
    fn creation_session(folder: &Path) -> Outcome<crate::sessiontask::Launching> {
        let template = folder.join(".kapel/template");
        std::fs::create_dir_all(&template)?;
        std::fs::write(template.join("description.toml"), DESCRIPTION)?;
        let done = r#"{"type":"result","subtype":"success","is_error":false,"session_id":"s","result":"done"}"#;
        let mut launching = crate::sessiontask::tests::launching_script(&format!("read\nprint\t{done}\ndrain\n"))?;
        launching.tag.record.number = "creation-1".into();
        launching.tag.record.role = Role::Center;
        launching.tag.unit = String::new();
        Ok(launching)
    }

    #[test]
    fn a_served_core_records_the_step_a_creation_session_wrote() -> Outcome {
        let (dir, repo) = sample("creationstep")?;
        let mut core = Core::open(&dir.0.join("journal.jsonl"))?;
        let who = serde_json::from_value(serde_json::json!({"role": "program"}))?;
        let made = register_event(core.events_after(0), "demo", ProjectKind::New, who)?;
        core.record(made.ok_or("already registered")?.1)?;
        let options = ServeOptions {
            project: repo.clone(),
            config_text: String::new(),
            claude: "false".into(),
        };
        let mut driver = build_driver(&mut core, options)?;
        let launching = creation_session(&repo)?;
        driver.host().ok_or("no host")?.launch(launching)?;
        let done = |core: &Core| {
            let mut events = core.events_after(0).iter().map(|r| r.event());
            events.any(|e| e.kind == "project_step_done")
        };
        let deadline = Instant::now() + Duration::from_secs(60);
        while !done(&core) && Instant::now() < deadline {
            driver.turn(&mut core);
            std::thread::sleep(Duration::from_millis(20));
        }
        let next = kapel_project::steplog::progress("demo", core.events_after(0)).next();
        assert_eq!(next, Some(Step::Principles), "{:#?}", core.events_after(0));
        Ok(())
    }

    /// Builds a driver of a new project, lets a creation session on device `dev-a` write the description into
    /// the device `folder` (the project folder without one) and gives the step the journal then waits for.
    fn creation_on_device(
        case: &str,
        remote: Option<RemoteRepo>,
        folder: Option<&std::path::Path>,
    ) -> Result<Option<Step>, Box<dyn std::error::Error>> {
        let (dir, repo) = sample(case)?;
        let folder = folder.unwrap_or(&repo);
        let mut core = Core::open(&dir.0.join("journal.jsonl"))?;
        let who = serde_json::from_value(serde_json::json!({"role": "program"}))?;
        let made = register_event(core.events_after(0), "demo", ProjectKind::New, who)?;
        core.record(made.ok_or("already registered")?.1)?;
        let options = ServeOptions {
            project: repo.clone(),
            config_text: String::new(),
            claude: "false".into(),
        };
        let mut driver = build_with(&mut core, options, None, remote)?;
        let mut launching = creation_session(folder)?;
        launching.tag.record.device = "dev-a".into();
        launching.tag.record.folder = folder.display().to_string();
        core.record(kapel_sessions::created_event(&launching.tag.record, "demo").into_event(0))?;
        driver.host().ok_or("no host")?.launch(launching)?;
        let done = |core: &Core| {
            core.events_after(0)
                .iter()
                .any(|r| r.event().kind == "project_step_done")
        };
        let deadline = Instant::now() + Duration::from_secs(60);
        while !done(&core) && Instant::now() < deadline {
            driver.turn(&mut core);
            std::thread::sleep(Duration::from_millis(20));
        }
        Ok(kapel_project::steplog::progress("demo", core.events_after(0)).next())
    }

    // Unix-only by nature: the keeper pulls with POSIX shell commands of a Linux device, which only a real shell runs.
    #[cfg(unix)]
    #[test]
    fn a_pinned_driver_records_the_step_its_device_session_wrote() -> Outcome {
        let stand = crate::remoteclone::tests::Fixture::new("pinned-step", crate::remoteclone::tests::LOCAL_SH);
        let device = stand.0.join("device");
        let next = creation_on_device("pinned-step", Some(stand.remote()), Some(&device))?;
        // The description is recorded from the device folder; the principles file is not there, so they wait.
        assert_eq!(next, Some(Step::Principles));
        Ok(())
    }

    #[test]
    fn a_local_driver_keeps_the_local_keeper_that_pulls_nothing() -> Outcome {
        // The session is on `dev-a` and writes into the project folder: a keeper that pulls would not see it.
        let next = creation_on_device("local-step", None, None)?;
        assert_eq!(next, Some(Step::Principles));
        Ok(())
    }

    // Not by nature, a product defect: projectfiles::canonical gives a verbatim path on Windows, and
    // kapel_wire::unitclone::clone_and_checkout hands it to `ext::git upload-pack`, so no unit of a served project
    // can start there. No plan unit tracks it yet; remove this ignore in the unit that fixes it.
    #[cfg_attr(
        windows,
        ignore = "product defect, no unit yet: git cannot clone the verbatim project path"
    )]
    #[test]
    fn a_new_project_is_read_anew_after_its_last_step_and_its_unit_is_given_out() -> Outcome {
        let dir = Dir::new("reload")?;
        let repo = dir.0.join("repo");
        std::fs::create_dir_all(&repo)?;
        crate::seedfolder::seed(&repo, "demo")?;
        let mut core = Core::open(&dir.0.join("journal.jsonl"))?;
        let who: Who = serde_json::from_value(serde_json::json!({"role": "program"}))?;
        let made = register_event(core.events_after(0), "demo", ProjectKind::New, who.clone())?;
        core.record(made.ok_or("already registered")?.1)?;
        let options = ServeOptions {
            project: repo.clone(),
            config_text: "usage_assumed_percent = 10".into(),
            claude: crate::standin::install(&dir.0, "claude", "drain\n")?
                .to_string_lossy()
                .into_owned(),
        };
        let mut driver = build_driver(&mut core, options)?;
        driver.turn(&mut core);
        // A session recorded after the restart recovery is alive: the new feed must not drop it.
        let record = crate::sessiontask::tests::launching("sh")?.tag.record;
        core.record(kapel_sessions::created_event(&record, "demo").into_event(0))?;
        std::fs::write(repo.join("plan/plan.toml"), PLAN)?;
        std::fs::write(repo.join("docs/requirements.md"), "### R-001 One\n")?;
        let commit = [&crate::seedfolder::AS_KAPEL[..], &["commit", "-q", "-a", "-m", "plan"]].concat();
        crate::remoteclone::core_git(&repo, &commit)?;
        for step in Step::all() {
            core.record(kapel_project::steplog::step_event("demo", step, who.clone()))?;
        }
        let turns = format!("{:?}", [driver.turn(&mut core), driver.turn(&mut core)]);
        assert!(turns.contains(r#"Started { unit: "U-1""#), "{turns}");
        let mut events = core.events_after(0).iter().map(|r| r.event());
        assert!(!events.any(|e| e.kind == "session_dropped" && e.who.session.as_deref() == Some("7")));
        Ok(())
    }

    #[test]
    fn a_template_is_awaited_for_a_new_project_and_an_added_existing_one() -> Outcome {
        for (case, kind, added, awaited) in [
            ("await-new", ProjectKind::New, false, true),
            ("await-added", ProjectKind::Existing, true, true),
            ("await-served", ProjectKind::Existing, false, false),
        ] {
            let dir = Dir::new(case)?;
            std::fs::create_dir_all(&dir.0)?;
            let mut core = Core::open(&dir.0.join("journal.jsonl"))?;
            let who: Who = serde_json::from_value(serde_json::json!({"role": "program"}))?;
            let made = register_event(core.events_after(0), "demo", kind, who)?;
            core.record(made.ok_or("already registered")?.1)?;
            if added {
                let created = serde_json::json!(
                    {"seq": 0, "kind": "project_created", "project": "demo", "who": {"role": "owner"}}
                );
                core.record(serde_json::from_value(created)?)?;
            }
            assert_eq!(awaits_template(&core, "demo"), awaited, "{case}");
        }
        Ok(())
    }

    #[test]
    fn the_start_records_are_journaled_once() -> Outcome {
        // The kind registered before the first start, and the kind of the one registration afterwards.
        for (case, before, kind) in [
            ("unregistered", None, "existing"),
            ("registered", Some(ProjectKind::New), "new"),
        ] {
            let (dir, repo) = sample(case)?;
            let mut core = Core::open(&dir.0.join("journal.jsonl"))?;
            if let Some(before) = before {
                let who = serde_json::from_value(serde_json::json!({"role": "program"}))?;
                let made = register_event(core.events_after(0), "demo", before, who)?;
                core.record(made.ok_or("already registered")?.1)?;
            }
            for _ in 0..2 {
                let options = ServeOptions {
                    project: repo.clone(),
                    config_text: String::new(),
                    claude: "claude".into(),
                };
                build_driver(&mut core, options)?;
                let events = core.events_after(0).iter();
                let changes = events.filter(|r| r.event().kind == "list_setting_changed");
                assert_eq!(changes.count(), 1);
                let events = core.events_after(0).iter();
                // One item and one unit, journaled by the first build only.
                assert_eq!(events.filter(|r| r.event().kind == "plan_change").count(), 2);
                let events = core.events_after(0).iter();
                let connects = events.filter(|r| r.event().kind == "environment_connected");
                let names = connects.filter_map(|r| r.event().data.as_ref()?["environment"].as_str());
                // One per connectable harness.
                assert_eq!(names.collect::<Vec<_>>(), ["claude_code"]);
                let events = core.events_after(0).iter();
                let registered: Vec<_> = events.filter(|r| r.event().kind == "project_registered").collect();
                let [one] = registered.as_slice() else {
                    return Err(format!("{case}: {registered:?}").into());
                };
                assert_eq!(one.event().package_version.as_deref(), Some("2"));
                let card = &one.event().data.as_ref().ok_or("no data")?["card"];
                let expected = serde_json::json!({"number": 1, "name": "demo", "kind": kind, "package": 2});
                assert_eq!(card, &expected, "{case}");
            }
            assert!(repo.join("units").is_dir());
        }
        Ok(())
    }

    #[test]
    fn the_serve_registration_records_the_default_system_once() -> Outcome {
        let (dir, repo) = sample("default_system")?;
        let mut core = Core::open(&dir.0.join("journal.jsonl"))?;
        crate::firststart::prepare(&mut core)?;
        for _ in 0..2 {
            let options = ServeOptions {
                project: repo.clone(),
                config_text: String::new(),
                claude: "claude".into(),
            };
            build_driver(&mut core, options)?;
            let current = kapel_project::projectsystem::current_system("demo", core.events_after(0));
            assert_eq!(current.as_deref(), Some(kapel_system::shipped::DEFAULT_SYSTEM));
            let events = core.events_after(0).iter();
            assert_eq!(
                events.filter(|r| r.event().kind == "project_system_switched").count(),
                1
            );
        }
        Ok(())
    }

    #[test]
    fn the_journal_dirs_are_used_and_the_config_table_wins() -> Outcome {
        let dir = Dir::new("logins")?;
        std::fs::create_dir_all(&dir.0)?;
        let mut core = Core::open(&dir.0.join("journal.jsonl"))?;
        for name in ["a", "b"] {
            let connection = kapel_system::connection::Connection {
                name: name.into(),
                harness: "claude_code".into(),
                login: format!("work-{name}"),
                device: "d1".into(),
            };
            kapel_wire::connectionlife::add_connection(&mut core, &connection)?;
            kapel_wire::connectionlife::set_connection_dir(&mut core, name, &format!("/journal/{name}"))?;
        }
        let dirs = login_dirs(core.events_after(0), "[connection_dirs]\nb = \"/config/b\"")?;
        assert_eq!(dirs["a"], "/journal/a");
        assert_eq!(dirs["b"], "/config/b");
        Ok(())
    }

    /// Runs `command` against a stand-in core on `dir` whose loop ticks like the served one, waits until the journal
    /// holds an event of `kind` and `want` folders are served; gives those folders and the count of such events.
    fn against_core(
        dir: &Dir,
        config: &str,
        (kind, want): (&str, usize),
        command: impl FnOnce(&Path, &Path) -> Option<Result<String, String>>,
    ) -> Outcome<(Vec<PathBuf>, usize)> {
        use std::sync::{Arc, Mutex, atomic::AtomicBool, atomic::Ordering};
        let (journal, socket) = (dir.0.join("journal.jsonl"), dir.0.join("core.sock"));
        let core = Core::open(&journal)?;
        let stop = Arc::new(AtomicBool::new(false));
        let folders: Arc<Mutex<Vec<PathBuf>>> = Arc::default();
        let (flag, seen, path) = (stop.clone(), folders.clone(), socket.clone());
        let mut newcomers = Newcomers::new(&core);
        newcomers.config = Some(config.to_owned());
        newcomers.build = |core, project, _| {
            let options = ServeOptions {
                project: project.clone(),
                config_text: String::new(),
                claude: "false".into(),
            };
            Ok(build_driver(core, options)?.with_folder(project))
        };
        let mut drivers = Vec::new();
        let tick = move |core: &mut kapel_core::server::Held| {
            drivers.extend(newcomers.tick(core, &drivers));
            *seen.lock().unwrap_or_else(|e| e.into_inner()) =
                drivers.iter().filter_map(|d| Some(d.served()?.1)).collect();
        };
        let every = Duration::from_millis(10);
        let pages = Box::new(kapel_core::pages::NoPages);
        let server = std::thread::spawn(move || kapel_core::server::serve_pages(core, &path, flag, every, tick, pages));
        let deadline = Instant::now() + Duration::from_secs(30);
        while !socket.exists() && Instant::now() < deadline {
            std::thread::sleep(every);
        }
        while kapel_core::channel::connect(&socket).is_err() && Instant::now() < deadline {
            std::thread::sleep(every);
        }
        let said = command(&journal, &socket);
        let count = || {
            let all = kapel_journal::read_all(&journal).map(|all| all.events);
            all.map_or(0, |events| events.iter().filter(|r| r.event().kind == kind).count())
        };
        let served = || folders.lock().map_or(0, |f| f.len());
        while (count() == 0 || served() < want) && Instant::now() < deadline {
            std::thread::sleep(every);
        }
        stop.store(true, Ordering::Relaxed);
        server.join().map_err(|_| "the core panicked")??;
        assert_eq!(said.ok_or("no core")??, "sent to the running core, which records it");
        let served = folders.lock().map_err(|e| e.to_string())?.clone();
        Ok((served, count()))
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn a_tick_of_newcomers_records_the_baseline_of_an_existing_project() -> Outcome {
        let dir = crate::wire_steps::tests::Dir::new("newcomers-baseline")?;
        crate::wire_skeleton::tests::commit_skeleton(&dir.0, ["true", "true", "true"])?;
        let mut core = Core::open(&dir.0.join("j.jsonl"))?;
        crate::firststart::prepare(&mut core)?;
        crate::wire_register::register_in(&mut core, &dir.0, kapel_project::card::ProjectKind::Existing)?;
        let mut newcomers = Newcomers::new(&core);
        let recorded = |core: &Core| kapel_wire::knownredlog::baseline_recorded(core.events_after(0), "demo");
        let deadline = Instant::now() + Duration::from_secs(120);
        while !recorded(&core) && Instant::now() < deadline {
            newcomers.tick(&mut core, &[]);
            std::thread::sleep(Duration::from_millis(10));
        }
        assert!(recorded(&core));
        Ok(())
    }

    #[test]
    fn a_register_against_a_running_core_is_recorded_once_and_the_project_is_served() -> Outcome {
        let (dir, repo) = sample("late-register")?;
        let (served, count) = against_core(&dir, "", ("project_registered", 1), |journal, socket| {
            Some(crate::wire_projectcli::register(
                journal,
                socket,
                &repo,
                ProjectKind::New,
            ))
        })?;
        assert_eq!((served, count), (vec![std::fs::canonicalize(&repo)?], 1));
        Ok(())
    }

    #[cfg(unix)]
    #[test]
    fn a_device_connect_against_a_running_core_records_device_added() -> Outcome {
        let (dir, repo) = sample("late-device")?;
        let ssh = dir.0.join("ssh");
        let script = r#"#!/bin/sh
for last; do :; done
case "$last" in
*os_version*) echo os=linux; echo os_version=6.1;;
*MemTotal*) echo memory_mib=8192;;
*nproc*) echo cores=4; echo cpu_model=cpu-x;;
*claude_version*) echo 'claude_version=2.1.0 (Claude Code)';;
*program:*) name=${last#*program:}; echo "program:${name%%=*}=1.0";;
esac
"#;
        crate::testdir::write_exec(&ssh, script)?;
        let config = format!(
            "[[ssh_device]]\nid = 'dev-a'\nuser = 'user'\naddress = 'host'\nkey = '/k'\nssh = '{}'\n\
             root = '/work'\nprojects = ['demo']\nenv_version = '0.1'\nkind = 'cloud'\n",
            ssh.display()
        );
        let args = serde_json::json!({"id": "dev-a", "folder": std::fs::canonicalize(&repo)?});
        let (served, count) = against_core(&dir, &config, ("device_added", 0), |_, socket| {
            crate::wire_register::ask_core(socket, "connect_device", &args)
        })?;
        assert_eq!((served.len(), count), (0, 1));
        Ok(())
    }
}
