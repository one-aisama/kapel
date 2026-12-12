//! Build loop driver: one scheduled turn answers the pending signals and asks for the next unit (R-010, R-091).

use crate::cardversions::CardVersions;
use crate::cleaning::Cleaner;
use crate::devdesk::{DeviceDesk, Verdict};
use crate::devlist::DeviceList;
use crate::devload::MeasuredLoads;
use crate::host::Host;
use crate::idlesessions::{Gate, ON_CHANGE};
use crate::journalgate::JournalGate;
use crate::localready::LocalWatch;
use crate::ownerstops::OwnerStops;
use crate::pagescreation::CreationParts;
use crate::placer::Placer;
use crate::planwatch::PlanWatch;
use crate::quiet::Quiet;
use crate::remover::Remover;
use crate::serve::Newcomers;
use crate::serving::Serving;
use crate::wire_health::{HealthWatch, health_tick};
use kapel_core::core::Core;
use kapel_core::pages::Pages;
use kapel_core::server::{Held, serve_pages};
use kapel_core::turnmark;
use kapel_device::SshDevice;
use kapel_journal::{Event, State};
use kapel_metrics::settings::Settings;
use kapel_model::UnitStatus;
use kapel_plan::{PlanFile, UsageDecision, UsageReading};
use kapel_project::archiveeffects::gives_out;
use kapel_project::steplog::progress;
use kapel_project::template::Step;
use kapel_wire::buildloop::{LoopError, Signal, StepOutcome, step, stick_idle};
use kapel_wire::giveout::GiveOutInputs;
use kapel_wire::inbox::{record_item, record_withdrawal, waiting_from_events};
use kapel_wire::linestart::{Executor, LineStart, open_run, start_waiting};
use kapel_wire::pick::LoopContext;
use kapel_wire::planjournal::record_plan_file;
use kapel_word::{InboxItem, InboxKind};
use serde_json::Value;
use std::io;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::AtomicBool;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

/// How often the serving command turns the driver.
pub const TURN: Duration = Duration::from_secs(2);

/// Serves the core until `stop` is set; the drivers, one per project, are also turned every `every` in the order
/// given, with or without clients (R-010, R-060).
/// `pages` answers the page queries and owner actions of the clients (R-125).
pub fn serve_loop(
    core: Core,
    socket: &Path,
    stop: Arc<AtomicBool>,
    every: Duration,
    drivers: impl IntoIterator<Item = Driver>,
    pages: Box<dyn Pages>,
) -> io::Result<()> {
    serve_loop_serving(core, socket, stop, every, drivers, pages, Serving::default(), None)
}

/// [`serve_loop`] that also drains `serving` at every tick: the drivers added there are turned with the others,
/// and its owner stops reach the feeds of all of them (R-060, R-134).
#[allow(
    clippy::too_many_arguments,
    reason = "the one entry of the serve loop; a bundle would only move the list"
)]
pub fn serve_loop_serving(
    core: Core,
    socket: &Path,
    stop: Arc<AtomicBool>,
    every: Duration,
    drivers: impl IntoIterator<Item = Driver>,
    pages: Box<dyn Pages>,
    serving: Serving,
    mut local: Option<LocalWatch>,
) -> io::Result<()> {
    let mut drivers: Vec<Driver> = drivers.into_iter().collect();
    let mut newcomers = Newcomers::new(&core);
    let mut watch = HealthWatch::default();
    let tick = move |core: &mut Held| {
        let mut part = turnmark::part("health_tick");
        health_tick(core, &mut watch, !drivers.is_empty());
        core.yield_to_requests();
        part.next("local watch");
        if let Some(local) = &mut local {
            local.tick(core);
        }
        core.yield_to_requests();
        part.next("serving drain");
        serving.drain(&mut drivers);
        core.yield_to_requests();
        part.next("newcomers");
        let added = newcomers.tick(core, &drivers);
        drivers.extend(added);
        for driver in &mut drivers {
            core.yield_to_requests();
            part.next(&format!("driver {}", driver.project));
            report(&driver.turn(core));
        }
    };
    serve_pages(core, socket, stop, every, tick, pages)
}

/// Gives the projects one set of owner stops, kept by the first driver for the pages: at its turn what an owner
/// action wrote there is handed to the feed of every project, so that an archive reaches the right one
/// (R-060, R-134). Session numbers are unique over the projects, and a feed passes over those of others.
pub fn share_stops(drivers: &mut [Driver]) {
    let feeds: Vec<OwnerStops> = drivers.iter().filter_map(Driver::stops).collect();
    if let Some(first) = drivers.first_mut() {
        first.stops = Some(OwnerStops::default());
        first.feeds = feeds;
    }
}

/// Prints to stderr, one line each, what a turn could not do or leaves to the center.
fn report(results: &[Result<Vec<StepOutcome>, LoopError>]) {
    use StepOutcome::{NeedsCenter, Refused, StartFailed};
    for result in results {
        match result {
            Err(e) => eprintln!("kapel serve: {e:?}"),
            Ok(outcomes) => outcomes
                .iter()
                .filter(|o| {
                    matches!(o, StartFailed { .. } | Refused { .. } | NeedsCenter { .. }) || is_refused_subcenter(o)
                })
                .for_each(|o| eprintln!("kapel serve: {o:?}")),
        }
    }
}

/// What a turn reads from outside.
pub trait Feed: Send {
    /// The usage meter now; `None` when it cannot be read. Reading may record a journal event.
    fn reading(&mut self, core: &mut Core) -> Option<UsageReading>;
    /// What happened since the last turn, e.g. a finished worker; the feed records what it saw in a session stream.
    fn signals(&mut self, core: &mut Core) -> Vec<Signal>;
    /// The commit the main branch is at now.
    fn base_tip(&mut self) -> Option<String>;
    /// The plan was replaced by one with the center's cuts (R-031).
    fn replan(&mut self, _plan: &PlanFile) {}
}

/// The version check of the environment package on the device (R-083): `None` when the version is the expected
/// one, otherwise the program event `unit_withheld` that says why not.
pub type EnvCheck = Box<dyn FnMut() -> Option<Event> + Send>;

/// The environment check and what it answered last.
pub(crate) struct EnvGate {
    check: EnvCheck,
    /// The device the check looks at, as its events name it.
    device: String,
    pub(crate) withheld: bool,
    /// Package version and data of the withheld answer that is already in the journal.
    recorded: Option<(Option<String>, Option<Value>)>,
}

impl EnvGate {
    pub(crate) fn new(device: &str, check: EnvCheck) -> Self {
        Self {
            check,
            device: device.to_string(),
            withheld: false,
            recorded: None,
        }
    }

    /// Asks the check and records a new withheld answer, with an inbox item of `project` when only the owner can
    /// repair the package (R-017); true when the version is the expected one, and then such items are withdrawn.
    fn pass(&mut self, core: &mut Core, project: &str) -> bool {
        let answer = (self.check)();
        self.settle(core, project, answer)
    }

    /// [`EnvGate::pass`] for an answer already at hand.
    pub(crate) fn settle(&mut self, core: &mut Core, project: &str, answer: Option<Event>) -> bool {
        self.withheld = answer.is_some();
        let Some(event) = answer else {
            self.recorded = None;
            withdraw_items(core, project, &self.device);
            return true;
        };
        let key = (event.package_version.clone(), event.data.clone());
        if self.recorded.as_ref() != Some(&key) {
            let item = owner_item(project, &event);
            match core.record(event) {
                Ok(_) => {
                    self.recorded = Some(key);
                    if let Some(item) = item {
                        ask_owner(core, &item);
                    }
                }
                Err(error) => eprintln!("kapel serve: a withheld unit is not recorded: {error}"),
            }
        }
        false
    }
}

/// The start of a package item's id; the length of the project name shows where it ends and the device starts.
fn item_head(project: &str, device: &str) -> String {
    format!("environment-package-{}-{project}-{device}", project.len())
}

/// The inbox item for a withheld answer that has `needs_owner`; its id stays the same across restarts.
fn owner_item(project: &str, event: &Event) -> Option<InboxItem> {
    let data = event.data.as_ref()?;
    let why = data.get("needs_owner")?.as_str()?;
    let device = event.device.as_deref()?;
    let version = event.package_version.as_deref().unwrap_or("none");
    let state = match (why, data.get("expected")) {
        ("newer", Some(expected)) => format!("newer than the project (installed {version}, expected {expected})"),
        _ => why.to_string(),
    };
    let id = format!("{}-{why}-{version}", item_head(project, device));
    let title = format!("Environment package on device {device}: {state}");
    InboxItem::new(&id, project, InboxKind::DeviceNeeded, &title, device).ok()
}

/// Journals the item unless one with the same id still waits.
fn ask_owner(core: &mut Core, item: &InboxItem) {
    if waiting_from_events(core.events_after(0))
        .iter()
        .any(|w| w.id == item.id)
    {
        return;
    }
    if let Err(error) = record_item(core, item) {
        eprintln!("kapel serve: a withheld unit is not listed in the notifications: {error}");
    }
}

/// Withdraws the waiting package items of `project` and `device`, whose ids [`owner_item`] made.
fn withdraw_items(core: &mut Core, project: &str, device: &str) {
    let head = item_head(project, device);
    let mut items = waiting_from_events(core.events_after(0));
    // The id ends with the reason and the version; all before them must name this device, not a longer name.
    items.retain(|w| w.project == project && w.id.rsplitn(3, '-').nth(2) == Some(head.as_str()));
    for item in items {
        if let Err(error) = record_withdrawal(core, project, &item.id, "the environment check passes") {
            eprintln!("kapel serve: a notification of a repaired package is not withdrawn: {error}");
        }
    }
}

/// Withdraws the waiting notices of the plan file of `project`; false when one stays to be tried again.
fn withdraw_plan_notices(core: &mut Core, project: &str) -> bool {
    let head = format!("plan/{project}/");
    let mut items = waiting_from_events(core.events_after(0));
    items.retain(|w| w.project == project && w.id.starts_with(&head));
    let mut all = true;
    for item in items {
        if let Err(error) = record_withdrawal(core, project, &item.id, "the plan file parses again") {
            eprintln!("kapel serve: a notification of the plan file is not withdrawn: {error}");
            all = false;
        }
    }
    all
}

/// The system clock in seconds since the Unix epoch; 0 when it is before the epoch.
fn system_secs() -> u64 {
    let since = SystemTime::now().duration_since(UNIX_EPOCH);
    since.map_or(0, |since| since.as_secs())
}

/// Builds the driver of the same project anew on the given session host.
type Reload = Box<dyn FnMut(&mut Core, Arc<Host>) -> Result<Driver, String> + Send>;

/// Drives the build loop of one project, one scheduled turn at a time.
pub struct Driver {
    /// The view of `base` the loop builds from.
    plan: PlanFile,
    /// The plan as loaded; every view is computed from it and the journal (R-031).
    base: PlanFile,
    /// The requirement ids as loaded.
    requirements: Vec<String>,
    project: String,
    inputs: GiveOutInputs,
    settings: Settings,
    /// The last settings error printed, so that it is printed once.
    settings_error: Option<String>,
    /// The live sub-centers of the journal, read anew at every turn (R-016).
    running_subcenters: Vec<String>,
    /// The last journal seq after a turn that refused a sub-center; while it holds, no start is tried again.
    refused_at: Option<u64>,
    executor: Box<dyn Executor + Send>,
    feed: Box<dyn Feed>,
    journal: JournalGate,
    /// Last journal seq, reading and base tip after a `Next` that started nothing; while all hold, `Next` is skipped.
    unchanged: Option<(u64, UsageReading, Option<String>)>,
    /// Set only by [`Driver::with_cleaning`]; without it the driver never touches the stores.
    cleaner: Option<Cleaner>,
    /// Set only by [`Driver::with_remover`]; without it no unit folder is removed.
    remover: Option<Remover>,
    /// When the idle units were last looked for, in the clock's seconds.
    idle_checked: u64,
    /// The seconds handed to the remover and the loop; the system clock unless [`Driver::with_clock`] set another.
    clock: Box<dyn Fn() -> u64 + Send>,
    /// Set only by [`Driver::with_env_check`]; without it `inputs.env_version_checked` stays as built.
    env: Option<EnvGate>,
    /// Set only by [`Driver::with_card_versions`]; each turn they follow the journal.
    pub(crate) card_versions: Option<CardVersions>,
    /// The session host the executor and the feed run on, if they run on one.
    host: Option<Arc<Host>>,
    /// The owner stops of the feed, if given to [`Driver::with_stops`].
    stops: Option<OwnerStops>,
    /// The same stops as given, which [`share_stops`] leaves in place, for [`Serving`].
    feed_stops: Option<OwnerStops>,
    /// The owner stops of all feeds that `stops` is handed on to, set by [`share_stops`].
    feeds: Vec<OwnerStops>,
    /// The folder of the project, if given to [`Driver::with_folder`].
    folder: Option<PathBuf>,
    /// The ssh devices given to [`Driver::with_ssh_devices`].
    ssh_devices: DeviceList,
    /// What a creation session starts with, if given to [`Driver::with_creation`].
    creation: Option<Arc<CreationParts>>,
    /// Set only by [`Driver::with_desk`]; without it no start waits for a device.
    desk: Option<DeviceDesk>,
    /// The placer given to [`Driver::with_placer`], for the desk.
    placer: Option<Placer>,
    /// The last desk error printed, so that it is printed once.
    desk_error: Option<String>,
    /// The last error of marking the units of a held start, printed so that it is printed once.
    hold_error: Option<String>,
    /// Set only by [`Driver::with_reload`]; dropped once it gave a driver.
    reload: Option<Reload>,
    /// The last journal seq after a failed reload; while it holds, none is tried again.
    reload_failed_at: Option<u64>,
    /// Set only by [`Driver::with_plan_watch`]; without it the plan stays as loaded.
    watch: Option<PlanWatch>,
    /// The record of `base` failed and is still to be made.
    unrecorded: bool,
    /// The plan file parsed and its waiting notices are still to be withdrawn.
    notices_due: bool,
    /// The last view of `refresh_plan`, kept while the journal and `generation` stay the same (R-010).
    kept: Option<kapel_wire::planview::PlanView>,
    quiet: Quiet,
    gates: DriveGates,
    /// What the desk said last.
    held: bool,
    /// Whether the project gives out, as last folded.
    archived: bool,
    /// One per pure record pass of `turn`: outlinecheck, fixplan, wavekeeper, deadruns, itemstatus (R-010).
    passes: [Quiet; 5],
    /// Bumped wherever `base` or `requirements` is assigned.
    generation: u64,
    /// How many times `refresh_plan` folded the journal.
    #[cfg(test)]
    folds: usize,
}

#[derive(Default)]
struct DriveGates {
    reload: Gate,
    fresh: Gate,
    remover: Gate,
    desk: Gate,
    settings: Gate,
    archived: Gate,
    running: Gate,
    start: Gate,
    held: Gate,
    substop: Gate,
}

/// The device desk collects its probes and loads, which arrive with no journal event.
const DESK_BEAT: Duration = Duration::from_secs(5);

#[cfg(test)]
thread_local! {
    /// How many times a guarded record pass was due on this thread.
    static PASSES_RUN: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

/// Whether record pass `i` is due: its journal, the plan's unit count or its 10 s cap moved since it finished.
fn pass_due(passes: &[Quiet; 5], core: &Core, units: usize, i: usize) -> bool {
    let due = passes[i].due(core, units as u64, ON_CHANGE);
    if due {
        crate::idlesessions::count_pass();
    }
    #[cfg(test)]
    if due {
        PASSES_RUN.with(|n| n.set(n.get() + 1));
    }
    due
}

impl Driver {
    pub fn new(
        plan: PlanFile,
        project: String,
        inputs: GiveOutInputs,
        settings: Settings,
        running_subcenters: Vec<String>,
        executor: Box<dyn Executor + Send>,
        feed: Box<dyn Feed>,
    ) -> Self {
        Self {
            base: plan.clone(),
            requirements: inputs.known_requirements.clone(),
            plan,
            project,
            inputs,
            settings,
            settings_error: None,
            running_subcenters,
            refused_at: None,
            executor,
            feed,
            journal: JournalGate::default(),
            unchanged: None,
            idle_checked: 0,
            cleaner: None,
            remover: None,
            clock: Box::new(system_secs),
            env: None,
            card_versions: None,
            host: None,
            stops: None,
            feed_stops: None,
            feeds: Vec::new(),
            folder: None,
            ssh_devices: DeviceList::default(),
            creation: None,
            desk: None,
            placer: None,
            desk_error: None,
            hold_error: None,
            reload: None,
            reload_failed_at: None,
            watch: None,
            unrecorded: false,
            notices_due: true,
            kept: None,
            quiet: Quiet::default(),
            gates: DriveGates::default(),
            held: false,
            archived: false,
            passes: Default::default(),
            generation: 0,
            #[cfg(test)]
            folds: 0,
        }
    }

    /// Has the environment package version on `device` checked before a unit can be given out (R-083, R-037).
    pub fn with_env_check(mut self, device: &str, check: EnvCheck) -> Self {
        self.env = Some(EnvGate::new(device, check));
        self
    }

    /// Takes the version as checked and drops a check of [`Driver::with_env_check`], for a desk that holds the
    /// lines until the package is good (R-083).
    pub fn without_env_check(mut self) -> Self {
        self.env = None;
        self.inputs.env_version_checked = true;
        self
    }

    /// Has `versions` follow the device cards of the journal, so that a later launch pins by a rechecked card (R-083).
    pub fn with_card_versions(mut self, versions: CardVersions) -> Self {
        self.card_versions = Some(versions);
        self
    }

    /// Switches on the cleaning of the stores under `data_home`, ticked at the start of each turn (R-077).
    pub fn with_cleaning(mut self, data_home: PathBuf) -> Self {
        self.cleaner = Some(Cleaner::new(data_home));
        self
    }

    /// Has the folders of merged and dropped units removed, ticked once each turn (R-015, R-063, R-077).
    pub fn with_remover(mut self, remover: Remover) -> Self {
        self.remover = Some(remover);
        self
    }

    /// Sets the clock, in seconds, whose time the remover and the loop get; the system clock by default (R-063).
    pub fn with_clock(mut self, clock: impl Fn() -> u64 + Send + 'static) -> Self {
        self.clock = Box::new(clock);
        self
    }

    /// Keeps the session host of the executor and the feed, for the pages of the served core (R-125).
    pub fn with_host(mut self, host: Arc<Host>) -> Self {
        self.host = Some(host);
        self
    }

    /// The session host given to [`Driver::with_host`].
    pub fn host(&self) -> Option<Arc<Host>> {
        self.host.clone()
    }

    /// Keeps the owner stops of the feed, for the pages of the served core (R-134).
    pub fn with_stops(mut self, stops: OwnerStops) -> Self {
        stops.serve(&self.project);
        self.feed_stops = Some(stops.clone());
        self.stops = Some(stops);
        self
    }

    /// The owner stops given to [`Driver::with_stops`].
    pub fn stops(&self) -> Option<OwnerStops> {
        self.stops.clone()
    }

    /// The owner stops of this driver's own feed.
    pub(crate) fn feed_stops(&self) -> Option<OwnerStops> {
        self.feed_stops.clone()
    }

    /// Moves the shared owner stops to the feeds of [`share_stops`]; without them `stops` is the feed's own.
    fn hand_on_stops(&self) {
        let Some(shared) = self.stops.as_ref().filter(|_| !self.feeds.is_empty()) else {
            return;
        };
        let (numbers, units) = shared.take();
        for feed in &self.feeds {
            feed.close_sessions(&numbers);
            feed.left_queue(&units);
        }
        // Journaled by one feed, as `Serving::drain` does.
        if let Some(feed) = self.feeds.first() {
            feed.hand_installs(shared.take_installs());
        }
    }

    /// Keeps the folder of the project, for the pages of the served core (R-127).
    pub fn with_folder(mut self, folder: PathBuf) -> Self {
        self.folder = Some(folder);
        self
    }

    /// The name of the project and the folder given to [`Driver::with_folder`].
    pub fn served(&self) -> Option<(String, PathBuf)> {
        Some((self.project.clone(), self.folder.clone()?))
    }

    /// Keeps the ssh devices of the local config, for the pages of the served core (R-142).
    pub fn with_ssh_devices(mut self, devices: Vec<SshDevice>) -> Self {
        self.ssh_devices = devices.into();
        self
    }

    /// The shared list of the ssh devices given to [`Driver::with_ssh_devices`]; a clone sees every later change.
    pub fn device_list(&self) -> DeviceList {
        self.ssh_devices.clone()
    }

    /// Keeps what a creation session starts with, for the pages of the served core (R-142).
    pub fn with_creation(mut self, parts: CreationParts) -> Self {
        self.creation = Some(Arc::new(parts));
        self
    }

    /// The parts given to [`Driver::with_creation`].
    pub fn creation(&self) -> Option<Arc<CreationParts>> {
        self.creation.clone()
    }

    /// Has the project read anew by `reload` at the first turn at which its template has passed the Skeleton step (R-109).
    pub fn with_reload(
        mut self,
        reload: impl FnMut(&mut Core, Arc<Host>) -> Result<Driver, String> + Send + 'static,
    ) -> Self {
        self.reload = Some(Box::new(reload));
        self
    }

    /// Runs the hook of [`Driver::with_reload`] when it is due and takes over what it built.
    fn reload_when_built(&mut self, core: &mut Core) {
        if self.reload_failed_at == Some(last_seq(core)) {
            return;
        }
        let (Some(reload), Some(host)) = (&mut self.reload, &self.host) else {
            return;
        };
        // The Skeleton step gives the derived build, linter and test steps, so the files are read once it passes.
        if progress(&self.project, core.events_after(0))
            .next()
            .is_some_and(|s| s as usize <= Step::Skeleton as usize)
        {
            return;
        }
        match reload(core, host.clone()) {
            Ok(fresh) => self.take_over(fresh),
            Err(e) => {
                eprintln!("kapel serve: the built project {} is not read anew: {e}", self.project);
                self.reload_failed_at = Some(last_seq(core));
            }
        }
    }

    /// Takes from `fresh` what was made from the project's files; the journal gate, the host, the desk, the cleaner,
    /// the remover and the owner stops others write to stay.
    fn take_over(&mut self, fresh: Driver) {
        self.plan = fresh.plan;
        self.base = fresh.base;
        self.watch = fresh.watch;
        self.requirements = fresh.requirements;
        self.generation += 1;
        self.inputs.known_requirements = fresh.inputs.known_requirements;
        self.settings = fresh.settings;
        self.executor = fresh.executor;
        self.feed = fresh.feed;
        // The old gate keeps its record of what it withheld; its check is the one built from the fresh file.
        if let (Some(old), Some(new)) = (&mut self.env, fresh.env) {
            old.check = new.check;
        }
        // The new executor follows these, and the desk offers its devices to the new placer.
        self.card_versions = fresh.card_versions;
        if let Some(placer) = fresh.placer {
            self.desk = self.desk.take().map(|desk| desk.with_placer(placer.clone()));
            self.placer = Some(placer);
        }
        // Whoever holds the old stops still writes there: each turn hands them on to the new feed.
        self.feeds.extend(fresh.feed_stops.clone());
        self.feed_stops = fresh.feed_stops;
        self.unchanged = None;
        self.reload = None;
        // The fresh driver was loaded from the file, and its watch takes that content as read.
        self.notices_due = true;
    }

    /// Has a changed plan file taken as the new plan at the next turn (R-031).
    pub fn with_plan_watch(mut self, watch: PlanWatch) -> Self {
        self.watch = Some(watch);
        self
    }

    /// Takes a changed plan file as the new base and records its changes (R-098); a failed record is
    /// tried again at the next call.
    fn read_changed_plan(&mut self, core: &mut Core) {
        match self.watch.as_mut().and_then(PlanWatch::poll) {
            Some(Ok(plan)) => {
                self.base = plan;
                self.generation += 1;
                self.unchanged = None;
                self.unrecorded = true;
                self.notices_due = true;
            }
            Some(Err(broken)) => {
                let id = format!("plan/{}/{:016x}", self.project, broken.fingerprint);
                let error = broken.error.trim_end();
                let title = format!("the plan file does not parse: {error}; the last read plan stays in force");
                crate::gatenotice::raise_again(core, &self.project, &id, &title, "plan");
                self.notices_due = false;
            }
            None => {}
        }
        if self.notices_due {
            self.notices_due = !withdraw_plan_notices(core, &self.project);
        }
        if !self.unrecorded {
            return;
        }
        match record_plan_file(core, &self.project, &self.base) {
            Ok(_) => self.unrecorded = false,
            Err(e) => eprintln!("kapel serve: the plan's changes are not recorded: {e}"),
        }
    }

    /// Keeps the placer of the harness; a desk given afterwards offers its devices to it (R-067).
    pub fn with_placer(mut self, placer: Placer) -> Self {
        self.placer = Some(placer);
        self
    }

    /// Whether a placer was given to [`Driver::with_placer`]: the lines go over a fleet.
    pub fn places(&self) -> bool {
        self.placer.is_some()
    }

    /// Switches on the device desk, ticked each turn; while it says that the runs wait, no line starts (R-067).
    pub fn with_desk(mut self, mut desk: DeviceDesk) -> Self {
        if let Some(placer) = &self.placer {
            desk = desk.with_placer(placer.clone());
        }
        self.desk = Some(desk);
        self
    }

    /// The loads measured by the desk given to [`Driver::with_desk`], for the pages of the served core (R-120).
    pub fn measured_loads(&self) -> Option<MeasuredLoads> {
        self.desk.as_ref().map(DeviceDesk::measured_loads)
    }

    /// One round of the desk: whether it holds back the next start; a desk that fails holds back nothing.
    fn held_by_desk(&mut self, core: &mut Core) -> bool {
        let Some(desk) = &mut self.desk else {
            return false;
        };
        let since = SystemTime::now().duration_since(UNIX_EPOCH);
        let verdict = since.map_err(|e| e.to_string()).and_then(|now| {
            desk.tick(core, &self.settings, now.as_secs())
                .map_err(|e| e.to_string())
        });
        match verdict {
            Ok(verdict) => {
                self.desk_error = None;
                matches!(verdict, Verdict::Waits(_))
            }
            Err(e) => {
                if self.desk_error.as_deref() != Some(&e) {
                    eprintln!("kapel serve: device desk not ticked: {e}");
                    self.desk_error = Some(e);
                }
                false
            }
        }
    }

    /// Records the plan intake and gives the plan of the journal to the executor and the feed when it changed.
    fn refresh_plan(&mut self, core: &mut Core) -> kapel_wire::planview::PlanView {
        if !self.quiet.due(core, self.generation, ON_CHANGE)
            && let Some(kept) = &self.kept
        {
            return kapel_wire::planview::PlanView {
                plan: kept.plan.clone(),
                rejects: kept.rejects.clone(),
                linked: kept.linked.clone(),
            };
        }
        #[cfg(test)]
        {
            self.folds += 1;
        }
        crate::idlesessions::count_pass();
        let view = {
            let events = core.events_of(&self.project);
            kapel_wire::planview::view(&self.base, events.iter().copied(), &self.project, &self.requirements)
        };
        if let Err(e) = kapel_wire::planintake::record(core, &self.project, &view.rejects) {
            eprintln!("kapel serve: a rejected plan item is not recorded: {e:?}");
        }
        let events = core.events_of(&self.project);
        let mut cut = view.plan.clone();
        // The fix of a part of a cut fix finds its unit only after that cut: added until nothing changes.
        loop {
            let fixed = kapel_wire::fixplan::with_fixes(&cut, events.iter().copied(), &self.project);
            if fixed == cut {
                break;
            }
            cut = fixed;
        }
        if cut != self.plan {
            self.executor.replan(&cut);
            self.feed.replan(&cut);
            self.plan = cut;
            self.unchanged = None;
        }
        let parents = kapel_wire::viewchange::journal_parents(core.events_after(0), &self.project);
        self.executor.reparent(&parents);
        self.kept = Some(kapel_wire::planview::PlanView {
            plan: view.plan.clone(),
            rejects: view.rejects.clone(),
            linked: view.linked.clone(),
        });
        self.quiet.done(core, self.generation);
        view
    }

    /// Answers each signal of the feed in order, then asks for the next unit; without a usage reading does nothing.
    /// The base tip is taken after the signals, so that a merge they report is already in it (R-037).
    /// A `Next` that started nothing is not repeated while the journal, the reading and the base tip stay the same,
    /// so that a usage stop is recorded once (R-039). While the desk holds the start back, `Next` is skipped and the
    /// ready units wait for a place.
    pub fn turn(&mut self, core: &mut Core) -> Vec<Result<Vec<StepOutcome>, LoopError>> {
        let mut part = turnmark::part("hand_on_stops");
        self.hand_on_stops();
        part.next("journal open");
        if !self.journal.open(core, &self.project) {
            return Vec::new();
        }
        part.next("reload");
        let mut reload = std::mem::take(&mut self.gates.reload);
        if self.reload.is_some() {
            reload.pass(core, 0, ON_CHANGE, |core| self.reload_when_built(core));
        }
        self.gates.reload = reload;
        part.next("read_changed_plan");
        self.read_changed_plan(core);
        part.next("fresh runs");
        // A unit stopped by a start refusal gets one run per new build; its center ask is withdrawn with it.
        let project = &self.project;
        let fresh = |core: &mut Core| kapel_wire::freshrun::apply_fresh_runs(core, project);
        match self.gates.fresh.pass(core, 0, ON_CHANGE, fresh) {
            Some(Ok(units)) => {
                for unit in units {
                    eprintln!("kapel serve: the program changed; {unit} was given a fresh run");
                }
            }
            Some(Err(e)) => eprintln!("kapel serve: fresh runs of stuck units are not recorded: {e}"),
            None => {}
        }
        part.next("cleaner");
        if let Some(cleaner) = &mut self.cleaner {
            cleaner.tick(core.events_after(0), &self.project, &self.settings, SystemTime::now());
        }
        part.next("remover");
        if let Some(remover) = &mut self.remover {
            if remover.waits() {
                self.gates.remover.reset();
            }
            let (project, settings, now) = (&self.project, &self.settings, (self.clock)());
            let tick = |core: &mut Core| remover.tick(core, project, settings, now);
            if let Some(Err(e)) = self.gates.remover.pass(core, 0, ON_CHANGE, tick) {
                eprintln!("kapel serve: a removal of unit folders is not recorded: {e}");
            }
        }
        part.next("held_by_desk");
        let mut desk = std::mem::take(&mut self.gates.desk);
        let queued = self.desk.as_ref().is_some_and(|d| !d.mirror.list.runs().is_empty());
        if self.held || queued {
            desk.reset();
            self.gates.start.reset();
        }
        if let Some(found) = desk.pass(core, 0, DESK_BEAT, |core| self.held_by_desk(core)) {
            self.held = found;
        }
        self.gates.desk = desk;
        let held = self.held;
        part.next("reading");
        let Some(reading) = self.feed.reading(core) else {
            return Vec::new();
        };
        part.next("settings refresh");
        let (project, settings, shown) = (&self.project, &mut self.settings, &mut self.settings_error);
        let refresh = |core: &mut Core| crate::wire_settings::refresh(core, project, settings, shown);
        self.gates.settings.pass(core, 0, ON_CHANGE, refresh);
        part.next("refresh_plan");
        // The intake is recorded and the accepted plan given first: the center desk must not see a rejected item.
        self.refresh_plan(core);
        part.next("feed signals");
        let mut signals = self.feed.signals(core);
        // The feed has closed the sessions of an archived project; nothing else is done for it (R-134).
        let project = &self.project;
        let archived = |core: &mut Core| !gives_out(project, core.events_after(0));
        if let Some(found) = self.gates.archived.pass(core, 0, ON_CHANGE, archived) {
            self.archived = found;
        }
        if self.archived {
            return Vec::new();
        }
        if self.refused_at == Some(last_seq(core)) {
            signals.retain(|signal| !matches!(signal, Signal::StartSubcenter(_)));
        }
        // The center's answers of this turn are in the journal now: the rest of the turn runs on the plan with them.
        part.next("refresh_plan");
        let view = self.refresh_plan(core);
        part.next("outlinecheck");
        // The five passes below read only the journal, the plan and the project name: none reads the clock, the
        // host or a session, so each skips while the journal is quiet. `reading` and `base_tip` are not read by them.
        if pass_due(&self.passes, core, self.plan.units.len(), 0) {
            match kapel_wire::outlinecheck::record(core, &self.project, &view.plan) {
                Ok(_) => self.passes[0].done(core, self.plan.units.len() as u64),
                Err(e) => eprintln!("kapel serve: a plan outline finding is not recorded: {e:?}"),
            }
        }
        self.inputs.known_requirements = view.linked;
        part.next("fixplan");
        if pass_due(&self.passes, core, self.plan.units.len(), 1) {
            match kapel_wire::fixplan::record_fixes(core, &self.project, &self.plan) {
                Ok(_) => self.passes[1].done(core, self.plan.units.len() as u64),
                Err(e) => eprintln!("kapel serve: a fix unit is not recorded in the plan changes: {e:?}"),
            }
        }
        part.next("wavekeeper");
        if pass_due(&self.passes, core, self.plan.units.len(), 2) {
            crate::wavekeeper::keep(core, &self.project, &self.plan);
            self.passes[2].done(core, self.plan.units.len() as u64);
        }
        self.inputs.base_tip = self.feed.base_tip();
        let next_due = !held && self.unchanged != Some((last_seq(core), reading, self.inputs.base_tip.clone()));
        part.next("env pass");
        if let Some(env) = &mut self.env
            && (!signals.is_empty() || next_due || env.withheld)
        {
            let was_withheld = env.withheld;
            self.inputs.env_version_checked = env.pass(core, &self.project);
            if was_withheld && self.inputs.env_version_checked {
                self.unchanged = None;
            }
        }
        part.next("substop running");
        let project = &self.project;
        let running = |core: &mut Core| kapel_wire::substop::running(core.events_after(0), project);
        if let Some(found) = self.gates.running.pass(core, 0, ON_CHANGE, running) {
            self.running_subcenters = found;
        }
        let ctx = LoopContext {
            plan: &self.plan,
            project: &self.project,
            inputs: &self.inputs,
            settings: &self.settings,
            running_subcenters: &self.running_subcenters,
            now_ms: (self.clock)().saturating_mul(1000),
        };
        part.next("versions follow");
        if let Some(versions) = &self.card_versions {
            versions.follow(core.events_after(0), &self.project);
        }
        part.next("steps");
        let executor = self.executor.as_mut();
        let steps = signals.into_iter().map(|s| step(core, &ctx, executor, reading, s));
        let mut results: Vec<_> = steps.collect();
        part.next("deadruns");
        if pass_due(&self.passes, core, self.plan.units.len(), 3) {
            match crate::deadruns::close(core, &self.project) {
                Ok(()) => self.passes[3].done(core, self.plan.units.len() as u64),
                Err(e) => eprintln!("kapel serve: a run that will never start is not closed: {e}"),
            }
        }
        part.next("start_first");
        if let Some(desk) = self.desk.as_mut().filter(|_| !held) {
            let env = self.env.as_mut();
            let key = u64::from(reading.percent);
            let start = |core: &mut Core| start_first(desk, env, core, &ctx, executor, reading);
            results.extend(self.gates.start.pass(core, key, DESK_BEAT, start));
        }
        if held {
            let (project, plan, error) = (&self.project, &self.plan, &mut self.hold_error);
            let mark = |core: &mut Core| mark_held(core, project, plan, error);
            self.gates.held.pass(core, 0, ON_CHANGE, mark);
        }
        part.next("itemstatus");
        if pass_due(&self.passes, core, self.plan.units.len(), 4) {
            match kapel_wire::itemstatus::record(core, &self.project, &self.plan) {
                Ok(_) => self.passes[4].done(core, self.plan.units.len() as u64),
                Err(e) => eprintln!("kapel serve: an item status is not recorded: {e}"),
            }
        }
        let seen = |core: &Core| Some((last_seq(core), reading, self.inputs.base_tip.clone()));
        let now = (self.clock)();
        if !held && self.unchanged != seen(core) {
            self.idle_checked = now;
            part.next("next step");
            let next = step(core, &ctx, executor, reading, Signal::Next);
            let started_nothing = next.as_ref().is_ok_and(|outcomes| !outcomes.iter().any(is_start));
            self.unchanged = seen(core).filter(|_| started_nothing);
            results.push(next);
        } else if now.saturating_sub(self.idle_checked) >= 60 {
            // A quiet journal asks for no `Next`, yet its units age (R-119).
            self.idle_checked = now;
            part.next("stick_idle");
            if let Err(e) = core.batch(|core| stick_idle(core, &self.project, ctx.now_ms)) {
                results.push(Err(e));
            }
        }
        if results.iter().flatten().flatten().any(is_refused_subcenter) {
            self.refused_at = Some(last_seq(core));
        }
        // After the steps, so that work which ended in this turn no longer holds its sub-center.
        part.next("substop apply");
        if let Some(host) = &self.host {
            let stop = self.settings.get("usage_stop_percent").unwrap_or(99);
            let stop = u32::try_from(stop).unwrap_or(u32::MAX);
            let (project, percent) = (&self.project, reading.percent);
            let apply = |core: &mut Core| crate::substop::apply(core, project, host, percent, stop);
            if let Some(Err(e)) = self.gates.substop.pass(core, u64::from(percent), ON_CHANGE, apply) {
                eprintln!("kapel serve: a stopped sub-center is not recorded: {e}");
            }
        }
        results
    }
}

/// R-039: the ready units of a start the desk holds back wait for a place; an error is printed once.
fn mark_held(core: &mut Core, project: &str, plan: &PlanFile, printed: &mut Option<String>) {
    let error = kapel_wire::waitslot::hold(core, project, plan)
        .err()
        .map(|e| format!("{e:?}"));
    if let Some(e) = error.as_ref().filter(|_| error != *printed) {
        eprintln!("kapel serve: a unit waiting for a place is not recorded: {e}");
    }
    *printed = error;
}

/// R-066, R-067: tries in order the runs the desk can place whose units are still running, passing over each that
/// must still wait, until one is launched or fails: at most one. None at the usage stop (R-039), in an archived
/// project (R-134) or while the environment check withholds (R-083).
fn start_first(
    desk: &mut DeviceDesk,
    env: Option<&mut EnvGate>,
    core: &mut Core,
    ctx: &LoopContext,
    executor: &mut dyn Executor,
    reading: UsageReading,
) -> Result<Vec<StepOutcome>, LoopError> {
    let stop = ctx.settings.get("usage_stop_percent").unwrap_or(99);
    let usage = kapel_plan::decide(reading, u32::try_from(stop).unwrap_or(u32::MAX));
    if usage == UsageDecision::Stop || !gives_out(ctx.project, core.events_after(0)) {
        return Ok(Vec::new());
    }
    let now = SystemTime::now().duration_since(UNIX_EPOCH).unwrap_or_default();
    // The signals of this turn may have closed runs, as the lines lost with a device.
    desk.mirror.follow(core, &desk.pool.pool)?;
    let startable = desk.startable(core, ctx.settings, now.as_secs())?;
    let state = State::from_events(core.events_after(0));
    let idle = |unit: &str| {
        let running = state.status_in(ctx.project, unit) == Some(UnitStatus::Running);
        running && open_run(core.events_after(0), ctx.project, unit).is_none()
    };
    let startable: Vec<_> = startable.into_iter().filter(|(_, unit)| idle(unit)).collect();
    if startable.is_empty() || !env.map_or(ctx.inputs.env_version_checked, |env| env.pass(core, ctx.project)) {
        return Ok(Vec::new());
    }
    let mut outcomes = Vec::new();
    for (run, unit) in startable {
        match start_waiting(core, ctx.project, executor, &unit, run)? {
            LineStart::Waiting(run) => {
                outcomes.push(StepOutcome::Waiting { unit, run });
                continue;
            }
            LineStart::Started(run) => {
                desk.started(core, run)?;
                outcomes.push(StepOutcome::Started { unit, run });
            }
            LineStart::Failed(reason) => outcomes.push(StepOutcome::StartFailed { unit, reason }),
        }
        break;
    }
    Ok(outcomes)
}

fn last_seq(core: &Core) -> u64 {
    core.events_after(0).last().map_or(0, |r| r.event().seq)
}

fn is_refused_subcenter(outcome: &StepOutcome) -> bool {
    matches!(outcome, StepOutcome::SubcenterRejected { .. })
}

/// Whether a line start was tried, whatever its end.
fn is_start(outcome: &StepOutcome) -> bool {
    matches!(outcome, StepOutcome::Started { .. } | StepOutcome::StartFailed { .. })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::devbeat::LocalAlive;
    use kapel_core::pages::NoPages;
    use kapel_device::DeviceId;
    use kapel_device::fit::Load;
    use kapel_runs::run::{Os, Requirements, RunId, RunKind};
    use kapel_wire::device::device_event;
    use kapel_wire::linestart::ExecutorStart;
    use kapel_wire::runevents::{record_run_queued, record_run_queued_with};
    use std::collections::VecDeque;
    use std::sync::atomic::Ordering;
    use std::time::Instant;

    const PLAN: &str = r#"
        wave = 1
        item = [{ id = "P-1", title = "t", parent = ["R-1"], wave = 1 }]
        [[unit]]
        id = "U-1"
        item = "P-1"
        title = "t"
        files = ["a.rs"]
        size = 50
        check = "cargo test"
        what = "w"
    "#;

    const SESSION: &str = r#"{"number": "S-1", "device": "dev-a", "folder": "f", "role": "executor",
        "model": "m1", "effort": "low", "permissions": "default",
        "system": {"name": "sys", "package_version": "1.2"}, "variant": "executor", "resumes": null}"#;

    struct StandIn;

    impl Executor for StandIn {
        fn start(&mut self, _unit: &str) -> Result<ExecutorStart, String> {
            Ok(ExecutorStart {
                session: serde_json::from_str(SESSION).map_err(|e| e.to_string())?,
                device: "dev-a".into(),
            })
        }
    }

    /// Keeps the journal parents the driver gives it.
    struct Parents(Arc<std::sync::Mutex<Vec<(String, String)>>>);

    impl Executor for Parents {
        fn start(&mut self, _unit: &str) -> Result<ExecutorStart, String> {
            Err("not started".into())
        }

        fn reparent(&mut self, pairs: &[(String, String)]) {
            *self.0.lock().unwrap() = pairs.to_vec();
        }
    }

    #[test]
    fn a_refresh_gives_the_executor_the_parents_of_the_journal() {
        let dir = kapel_model::testdir::TestDir::new("drive-parents").unwrap();
        let mut core = Core::open(&dir.join("journal.jsonl")).unwrap();
        kapel_wire::viewchange::record_request(&mut core, "demo", "new view").unwrap();
        kapel_wire::viewchange::record_retelling(&mut core, "demo", "view-1", "retold", &[46]).unwrap();
        let inputs = GiveOutInputs {
            base_tip: None,
            env_version_checked: true,
            known_requirements: vec!["R-1".into()],
        };
        let seen = Arc::new(std::sync::Mutex::new(Vec::new()));
        let mut driver = Driver::new(
            kapel_plan::parse_plan(PLAN).unwrap(),
            "demo".into(),
            inputs,
            Settings::default(),
            Vec::new(),
            Box::new(Parents(seen.clone())),
            Box::new(Script([Some(10); 1].into(), Vec::new())),
        );
        driver.turn(&mut core);
        let ids: Vec<String> = seen.lock().unwrap().iter().map(|(id, _)| id.clone()).collect();
        assert_eq!(ids, ["view:view-1"]);
    }

    #[test]
    fn a_new_view_or_declined_version_after_a_cached_refresh_reaches_the_executor() {
        for declined in [false, true] {
            let dir = kapel_model::testdir::TestDir::new(&format!("drive-late-{declined}")).unwrap();
            let mut core = Core::open(&dir.join("journal.jsonl")).unwrap();
            let inputs = GiveOutInputs {
                base_tip: None,
                env_version_checked: true,
                known_requirements: vec!["R-1".into()],
            };
            let seen = Arc::new(std::sync::Mutex::new(Vec::new()));
            let mut driver = Driver::new(
                kapel_plan::parse_plan(PLAN).unwrap(),
                "demo".into(),
                inputs,
                Settings::default(),
                Vec::new(),
                Box::new(Parents(seen.clone())),
                Box::new(Script([Some(10); 3].into(), Vec::new())),
            );
            driver.turn(&mut core);
            driver.turn(&mut core);
            assert!(seen.lock().unwrap().is_empty());
            let folds = driver.folds;
            let want = if declined {
                let data = serde_json::json!({"version": "0.2.0", "reason": "too soon"});
                core.record(about("version_declined", "program", "", data)).unwrap();
                "version:0.2.0"
            } else {
                kapel_wire::viewchange::record_request(&mut core, "demo", "new view").unwrap();
                kapel_wire::viewchange::record_retelling(&mut core, "demo", "view-1", "retold", &[46]).unwrap();
                "view:view-1"
            };
            driver.turn(&mut core);
            assert!(driver.folds > folds);
            let ids: Vec<String> = seen.lock().unwrap().iter().map(|(id, _)| id.clone()).collect();
            assert_eq!(ids, [want]);
        }
    }

    /// One scripted reading per turn; the signals are handed out when first taken.
    struct Script(VecDeque<Option<u32>>, Vec<Signal>);

    impl Feed for Script {
        fn reading(&mut self, _core: &mut Core) -> Option<UsageReading> {
            self.0.pop_front().flatten().map(|percent| UsageReading { percent })
        }

        fn signals(&mut self, _core: &mut Core) -> Vec<Signal> {
            std::mem::take(&mut self.1)
        }

        fn base_tip(&mut self) -> Option<String> {
            Some("abc".into())
        }
    }

    /// A steady reading and one scripted base tip per turn.
    struct Tips(VecDeque<Option<&'static str>>);

    impl Feed for Tips {
        fn reading(&mut self, _core: &mut Core) -> Option<UsageReading> {
            Some(UsageReading { percent: 10 })
        }

        fn signals(&mut self, _core: &mut Core) -> Vec<Signal> {
            Vec::new()
        }

        fn base_tip(&mut self) -> Option<String> {
            self.0.pop_front().flatten().map(String::from)
        }
    }

    /// Keeps the plan it is given; the signals tell what the feed's plan and the journal held by then.
    struct Looks(PlanFile, Arc<std::sync::Mutex<Option<(bool, bool)>>>);

    impl Feed for Looks {
        fn reading(&mut self, _core: &mut Core) -> Option<UsageReading> {
            Some(UsageReading { percent: 10 })
        }

        fn signals(&mut self, core: &mut Core) -> Vec<Signal> {
            let held = self.0.items.iter().any(|item| item.id == "P-2");
            let events = core.events_after(0).iter().map(|r| r.event());
            let recorded = events.into_iter().any(|e| e.kind == "plan_item_rejected");
            self.1.lock().unwrap().get_or_insert((held, recorded));
            Vec::new()
        }

        fn base_tip(&mut self) -> Option<String> {
            Some("abc".into())
        }

        fn replan(&mut self, plan: &PlanFile) {
            self.0 = plan.clone();
        }
    }

    #[test]
    fn the_feed_sees_the_accepted_plan_and_the_recorded_intake() {
        let dir = kapel_model::testdir::TestDir::new("drive-intake").unwrap();
        let mut core = Core::open(&dir.join("journal.jsonl")).unwrap();
        let inputs = GiveOutInputs {
            base_tip: None,
            env_version_checked: true,
            known_requirements: vec!["R-1".into()],
        };
        let parentless = PLAN.replace("}]", r#"}, { id = "P-2", title = "t", wave = 1 }]"#);
        let plan = kapel_plan::parse_plan(&parentless).unwrap();
        let seen = Arc::new(std::sync::Mutex::new(None));
        let mut driver = Driver::new(
            plan.clone(),
            "demo".into(),
            inputs,
            Settings::default(),
            Vec::new(),
            Box::new(StandIn),
            Box::new(Looks(plan, seen.clone())),
        );
        driver.turn(&mut core);
        // At the signals the rejected item is out of the feed's plan and the journal holds its rejection.
        assert_eq!(*seen.lock().unwrap(), Some((false, true)));
    }

    /// An event of the project "demo" about U-2 or another unit.
    fn about(kind: &str, role: &str, unit: &str, data: Value) -> Event {
        let json = serde_json::json!({"seq": 0, "kind": kind, "project": "demo", "who": {"role": role}, "unit": unit, "data": data});
        serde_json::from_value(json).unwrap()
    }

    /// Records, as the center's answer, a cut of U-2 into two parts.
    struct Cuts;

    impl Feed for Cuts {
        fn reading(&mut self, _core: &mut Core) -> Option<UsageReading> {
            Some(UsageReading { percent: 10 })
        }

        fn signals(&mut self, core: &mut Core) -> Vec<Signal> {
            let part = |id| serde_json::json!({"title": id, "what": "w", "files": ["a.rs"], "size": 5, "check": "c"});
            let data =
                serde_json::json!({"outcome": "cut", "ids": ["U-2-1", "U-2-2"], "parts": [part("a"), part("b")]});
            let _ = core.record(about("center_decision", "center", "U-2", data));
            let _ = core.record(about(
                "status",
                "program",
                "U-2",
                serde_json::json!({"status": "dropped"}),
            ));
            Vec::new()
        }

        fn base_tip(&mut self) -> Option<String> {
            Some("abc".into())
        }
    }

    #[test]
    fn a_cut_answered_in_the_turn_keeps_the_wave_open() {
        let dir = kapel_model::testdir::TestDir::new("drive-answered-cut").unwrap();
        let mut core = Core::open(&dir.join("journal.jsonl")).unwrap();
        let second = PLAN.to_string() + &PLAN[PLAN.find("[[unit]]").unwrap()..].replace("U-1", "U-2");
        let plan = kapel_plan::parse_plan(&second).unwrap();
        let started = kapel_plan::WaveEvent {
            kind: kapel_plan::WaveEventKind::Started,
            wave: 1,
        };
        core.record(kapel_wire::wave::wave_event(
            "demo",
            started,
            &["U-1".into(), "U-2".into()],
        ))
        .unwrap();
        core.record(about("status", "program", "U-1", serde_json::json!({"status": "done"})))
            .unwrap();
        let inputs = GiveOutInputs {
            base_tip: None,
            env_version_checked: true,
            known_requirements: vec!["R-1".into()],
        };
        let mut driver = Driver::new(
            plan,
            "demo".into(),
            inputs,
            Settings::default(),
            Vec::new(),
            Box::new(StandIn),
            Box::new(Cuts),
        );
        driver.turn(&mut core);
        // U-2 is cut into parts nobody built yet: no wave_ended may be recorded.
        assert!(core.events_after(0).iter().all(|r| r.event().kind != "wave_ended"));
    }

    #[test]
    fn refresh_plan_folds_once_while_the_journal_and_base_stay() {
        let dir = kapel_model::testdir::TestDir::new("drive-refresh").unwrap();
        let mut core = Core::open(&dir.join("journal.jsonl")).unwrap();
        let inputs = GiveOutInputs {
            base_tip: None,
            env_version_checked: true,
            known_requirements: vec!["R-1".into()],
        };
        let mut driver = Driver::new(
            kapel_plan::parse_plan(PLAN).unwrap(),
            "demo".into(),
            inputs,
            Settings::default(),
            Vec::new(),
            Box::new(StandIn),
            Box::new(Script(VecDeque::new(), Vec::new())),
        );
        let first = driver.refresh_plan(&mut core);
        let second = driver.refresh_plan(&mut core);
        assert_eq!(driver.folds, 1);
        assert!(first.plan == second.plan && first.rejects == second.rejects && first.linked == second.linked);
        core.record_owner_command("go", &serde_json::json!({})).unwrap();
        driver.refresh_plan(&mut core);
        assert_eq!(driver.folds, 2);
        driver.refresh_plan(&mut core);
        assert_eq!(driver.folds, 2);
        driver.generation += 1;
        driver.refresh_plan(&mut core);
        assert_eq!(driver.folds, 3);
    }

    #[test]
    fn the_record_passes_skip_while_the_journal_is_quiet() {
        let dir = kapel_model::testdir::TestDir::new("drive-passes").unwrap();
        let mut core = Core::open(&dir.join("journal.jsonl")).unwrap();
        let inputs = GiveOutInputs {
            base_tip: None,
            env_version_checked: true,
            known_requirements: vec!["R-1".into()],
        };
        let readings = std::iter::repeat_n(Some(10), 8).collect();
        let mut driver = Driver::new(
            kapel_plan::parse_plan(PLAN).unwrap(),
            "demo".into(),
            inputs,
            Settings::default(),
            Vec::new(),
            Box::new(StandIn),
            Box::new(Script(readings, Vec::new())),
        );
        let run = || PASSES_RUN.with(|n| n.get());
        // Turns settle: each pass may record its own findings, which makes the next turn run them again.
        for _ in 0..3 {
            driver.turn(&mut core);
        }
        let settled = run();
        driver.turn(&mut core);
        assert_eq!(run(), settled);
        core.record_owner_command("go", &serde_json::json!({})).unwrap();
        driver.turn(&mut core);
        assert!(run() > settled);
        let settled = run();
        driver.turn(&mut core);
        assert_eq!(run(), settled);
        driver.base.units.clear();
        driver.generation += 1;
        driver.turn(&mut core);
        assert!(run() > settled);
    }

    #[test]
    fn a_silent_unit_is_stuck_though_the_journal_stays_quiet() {
        let dir = kapel_model::testdir::TestDir::new("drive-idle").unwrap();
        let mut core = Core::open(&dir.join("journal.jsonl")).unwrap();
        let inputs = GiveOutInputs {
            base_tip: None,
            env_version_checked: true,
            known_requirements: vec!["R-1".into()],
        };
        let later = Arc::new(std::sync::atomic::AtomicU64::new(0));
        let ahead = later.clone();
        let mut driver = Driver::new(
            kapel_plan::parse_plan(PLAN).unwrap(),
            "demo".into(),
            inputs,
            Settings::default(),
            Vec::new(),
            Box::new(StandIn),
            Box::new(Script([Some(10); 3].into(), Vec::new())),
        )
        .with_clock(move || system_secs() + ahead.load(Ordering::SeqCst));
        driver.turn(&mut core);
        driver.turn(&mut core);
        let status = |core: &Core| State::from_events(core.events_after(0)).status_in("demo", "U-1");
        assert_eq!(status(&core), Some(UnitStatus::Running));
        later.store(61 * 60, Ordering::SeqCst);
        driver.turn(&mut core);
        assert_eq!(status(&core), Some(UnitStatus::Stuck));
    }

    #[test]
    fn a_turn_gives_a_fresh_run_to_a_unit_stopped_by_a_refusal_and_withdraws_its_ask() {
        use kapel_model::Role;
        let dir = kapel_model::testdir::TestDir::new("drive-fresh").unwrap();
        let mut core = Core::open(&dir.join("journal.jsonl")).unwrap();
        let proof = kapel_plan::MoveProof {
            merged: false,
            full_run_green: false,
        };
        for to in [UnitStatus::InList, UnitStatus::Running, UnitStatus::Stuck] {
            kapel_wire::status::record_move_in(&mut core, "demo", "U-1", to, Role::Program, &proof).unwrap();
        }
        let put = |core: &mut Core, project: &str, kind: &str, unit: Option<&str>, data: Value| {
            let who = kapel_journal::Who {
                role: Role::Program,
                session: None,
                env: None,
                model: None,
            };
            let event = Event {
                seq: 0,
                kind: kind.to_string(),
                project: project.to_string(),
                who,
                unit: unit.map(str::to_string),
                attempt: None,
                run: None,
                device: None,
                commit: None,
                package_version: None,
                outcome: None,
                cause: None,
                data: Some(data),
            };
            core.record(event).unwrap();
        };
        let started =
            |core: &mut Core, build: &str| put(core, "", "core_started", None, serde_json::json!({"build": build}));
        started(&mut core, "1");
        let refusal = serde_json::json!({"reason": "r", "unit": "U-1"});
        put(&mut core, "demo", "session_start_rejected", Some("U-1"), refusal);
        let decision = serde_json::json!({"outcome": "ask", "item_id": "center-1"});
        put(&mut core, "demo", "center_decision", Some("U-1"), decision);
        let item = serde_json::json!({"id": "center-1", "project": "demo", "kind": "center_question", "title": "t"});
        put(&mut core, "demo", "inbox_item_added", Some("U-1"), item);
        started(&mut core, "2");
        let inputs = GiveOutInputs {
            base_tip: None,
            env_version_checked: true,
            known_requirements: vec!["R-1".into()],
        };
        let mut driver = Driver::new(
            kapel_plan::parse_plan(PLAN).unwrap(),
            "demo".into(),
            inputs,
            Settings::default(),
            Vec::new(),
            Box::new(StandIn),
            Box::new(Script(VecDeque::new(), Vec::new())),
        );
        driver.turn(&mut core);
        let status = State::from_events(core.events_after(0)).status_in("demo", "U-1");
        assert_eq!(status, Some(UnitStatus::InList));
        assert!(waiting_from_events(core.events_after(0)).is_empty());
    }

    #[test]
    fn the_give_out_sees_the_tip_the_feed_gives() {
        let dir = kapel_model::testdir::TestDir::new("drive-tip").unwrap();
        let mut core = Core::open(&dir.join("journal.jsonl")).unwrap();
        // The tip given here is replaced by the one of the feed.
        let inputs = GiveOutInputs {
            base_tip: Some("stale".into()),
            env_version_checked: true,
            known_requirements: vec!["R-1".into()],
        };
        let mut driver = Driver::new(
            kapel_plan::parse_plan(PLAN).unwrap(),
            "demo".into(),
            inputs,
            Settings::default(),
            Vec::new(),
            Box::new(StandIn),
            Box::new(Tips([None, None, Some("abc")].into())),
        );
        let mut turn = || format!("{:?}", driver.turn(&mut core));
        let refused = turn();
        assert!(refused.contains(r#"Refused { unit: "U-1""#), "{refused}");
        assert!(!refused.contains("Started"), "{refused}");
        assert_eq!(turn(), "[]");
        let started = turn();
        assert!(started.starts_with(r#"[Ok([Started { unit: "U-1""#), "{started}");
    }

    #[test]
    fn a_unit_added_to_the_plan_file_of_a_running_driver_is_given_out() {
        let dir = kapel_model::testdir::TestDir::new("drive-watch").unwrap();
        let mut core = Core::open(&dir.join("journal.jsonl")).unwrap();
        let path = dir.join("plan.toml");
        let mut empty = kapel_plan::parse_plan(PLAN).unwrap();
        empty.units.clear();
        std::fs::write(&path, "wave = 1").unwrap();
        let inputs = GiveOutInputs {
            base_tip: None,
            env_version_checked: true,
            known_requirements: vec!["R-1".into()],
        };
        let driver = Driver::new(
            empty,
            "demo".into(),
            inputs,
            Settings::default(),
            Vec::new(),
            Box::new(StandIn),
            Box::new(Tips([Some("abc"); 2].into())),
        );
        let mut driver = driver.with_plan_watch(PlanWatch::new(path.clone()));
        let idle = format!("{:?}", driver.turn(&mut core));
        assert!(!idle.contains("Started"), "{idle}");
        std::fs::write(&path, PLAN).unwrap();
        let started = format!("{:?}", driver.turn(&mut core));
        assert!(started.contains(r#"Started { unit: "U-1""#), "{started}");
        assert_eq!(plan_changes(&core), ["P-1", "U-1"]);
    }

    #[test]
    fn each_broken_content_of_the_plan_file_is_told_once_and_the_old_plan_stays() {
        let dir = kapel_model::testdir::TestDir::new("drive-broken").unwrap();
        let mut core = Core::open(&dir.join("journal.jsonl")).unwrap();
        let path = dir.join("plan.toml");
        std::fs::write(&path, PLAN).unwrap();
        let inputs = GiveOutInputs {
            base_tip: None,
            env_version_checked: true,
            known_requirements: vec!["R-1".into()],
        };
        let plan = kapel_plan::parse_plan(PLAN).unwrap();
        let driver = Driver::new(
            plan.clone(),
            "demo".into(),
            inputs,
            Settings::default(),
            Vec::new(),
            Box::new(StandIn),
            Box::new(Tips(VecDeque::new())),
        );
        let mut driver = driver.with_plan_watch(PlanWatch::new(path.clone()));
        // The good content between two broken ones makes the second be read anew.
        for (content, told) in [
            ("wave = [broken", 1),
            ("wave = 1", 0),
            ("wave = [broken", 1),
            ("wave = [broken again", 2),
        ] {
            let before = driver.base.clone();
            std::fs::write(&path, content).unwrap();
            driver.read_changed_plan(&mut core);
            let waiting = kapel_wire::inbox::waiting_from_events(core.events_after(0));
            assert_eq!(waiting.len(), told, "{content}");
            if content.contains("broken") {
                assert_eq!(driver.base, before);
            }
            for item in &waiting {
                let title = &item.title;
                assert!(title.starts_with("the plan file does not parse: "), "{title}");
                assert!(title.ends_with("; the last read plan stays in force"), "{title}");
            }
        }
        // After a restart the plan was loaded, so the file parsed; another project keeps its notice.
        crate::gatenotice::raise(&mut core, "other", "plan/other/1", "broken", "plan");
        let mut restarted = Driver::new(
            plan,
            "demo".into(),
            driver.inputs.clone(),
            Settings::default(),
            Vec::new(),
            Box::new(StandIn),
            Box::new(Tips(VecDeque::new())),
        );
        restarted.turn(&mut core);
        let waiting = kapel_wire::inbox::waiting_from_events(core.events_after(0));
        let ids: Vec<&str> = waiting.iter().map(|item| item.id.as_str()).collect();
        assert_eq!(ids, ["plan/other/1"]);
    }

    /// The ids of the recorded plan_change events, in journal order.
    fn plan_changes(core: &Core) -> Vec<String> {
        let events = core.events_after(0).iter().map(|r| r.event());
        let changes = events.filter(|e| e.kind == "plan_change");
        changes.filter_map(|e| e.unit.clone()).collect()
    }

    #[test]
    fn a_changed_plan_whose_record_failed_is_recorded_on_a_later_turn() {
        let dir = kapel_model::testdir::TestDir::new("drive-retry").unwrap();
        let mut core = Core::open(&dir.join("journal.jsonl")).unwrap();
        let path = dir.join("plan.toml");
        std::fs::write(&path, "wave = 1").unwrap();
        let inputs = GiveOutInputs {
            base_tip: None,
            env_version_checked: true,
            known_requirements: vec!["R-1".into()],
        };
        let driver = Driver::new(
            kapel_plan::parse_plan("wave = 1").unwrap(),
            "demo".into(),
            inputs,
            Settings::default(),
            Vec::new(),
            Box::new(StandIn),
            Box::new(Tips([Some("abc"); 2].into())),
        );
        let mut driver = driver.with_plan_watch(PlanWatch::new(path.clone()));
        std::fs::write(&path, PLAN).unwrap();
        core.fail_journal_for_tests("disk full");
        driver.read_changed_plan(&mut core);
        assert!(plan_changes(&core).is_empty());
        driver.turn(&mut core);
        assert_eq!(plan_changes(&core), ["P-1", "U-1"]);
        driver.turn(&mut core);
        assert_eq!(plan_changes(&core), ["P-1", "U-1"]);
    }

    #[test]
    fn a_withheld_environment_is_recorded_once_and_the_unit_starts_when_it_passes() {
        let dir = kapel_model::testdir::TestDir::new("drive-env").unwrap();
        let mut core = Core::open(&dir.join("journal.jsonl")).unwrap();
        let inputs = GiveOutInputs {
            base_tip: None,
            env_version_checked: true,
            known_requirements: vec!["R-1".into()],
        };
        let withheld = serde_json::json!({"seq": 0, "kind": "unit_withheld", "project": "demo",
            "who": {"role": "program"}, "package_version": "1", "data": {"reason": "package version"}});
        let withheld: Event = serde_json::from_value(withheld).unwrap();
        let mut answers = VecDeque::from([Some(withheld.clone()), Some(withheld), None]);
        let driver = Driver::new(
            kapel_plan::parse_plan(PLAN).unwrap(),
            "demo".into(),
            inputs,
            Settings::default(),
            Vec::new(),
            Box::new(StandIn),
            Box::new(Tips([Some("abc"); 3].into())),
        );
        let mut driver = driver.with_env_check("local", Box::new(move || answers.pop_front().flatten()));
        let held = format!("{:?}{:?}", driver.turn(&mut core), driver.turn(&mut core));
        assert!(!held.contains("Started"), "{held}");
        let events = core.events_after(0).iter();
        assert_eq!(events.filter(|r| r.event().kind == "unit_withheld").count(), 1);
        let started = format!("{:?}", driver.turn(&mut core));
        assert!(started.starts_with(r#"[Ok([Started { unit: "U-1""#), "{started}");
    }

    #[test]
    fn a_reload_with_a_changed_env_version_makes_the_next_check_use_it() {
        let dir = kapel_model::testdir::TestDir::new("drive-reload-env").unwrap();
        let mut core = Core::open(&dir.join("journal.jsonl")).unwrap();
        let inputs = || GiveOutInputs {
            base_tip: None,
            env_version_checked: true,
            known_requirements: vec!["R-1".into()],
        };
        let make = |check: EnvCheck| {
            let plan = kapel_plan::parse_plan(PLAN).unwrap();
            let tips = Box::new(Tips([Some("abc"); 3].into()));
            let driver = Driver::new(
                plan,
                "demo".into(),
                inputs(),
                Settings::default(),
                Vec::new(),
                Box::new(StandIn),
                tips,
            );
            driver.with_env_check("local", check)
        };
        let withheld = serde_json::json!({"seq": 0, "kind": "unit_withheld", "project": "demo",
            "who": {"role": "program"}, "package_version": "1", "data": {"reason": "package version"}});
        let withheld: Event = serde_json::from_value(withheld).unwrap();
        let mut driver = make(Box::new(move || Some(withheld.clone())));
        let held = format!("{:?}", driver.turn(&mut core));
        assert!(!held.contains("Started"), "{held}");
        driver.take_over(make(Box::new(|| None)));
        let started = format!("{:?}", driver.turn(&mut core));
        assert!(started.starts_with(r#"[Ok([Started { unit: "U-1""#), "{started}");
    }

    #[test]
    fn a_project_that_passed_the_skeleton_step_is_gated_by_the_derived_steps() {
        use kapel_env::package::{Package, Version};
        use kapel_project::card::{ProjectCard, ProjectKind, Registration};
        use kapel_project::registry::registration_event;
        use kapel_project::steplog::step_event;
        let dir = kapel_model::testdir::TestDir::new("drive-skeleton").unwrap();
        let mut core = Core::open(&dir.join("journal.jsonl")).unwrap();
        let who = kapel_journal::Who {
            role: kapel_model::Role::Program,
            session: None,
            env: None,
            model: None,
        };
        let package = Package {
            version: Version(1),
            elements: vec![],
            docs: vec![],
        };
        let card = ProjectCard {
            number: 1,
            name: "demo".into(),
            kind: ProjectKind::New,
            package: Version(1),
        };
        core.record(registration_event(&Registration { card, package }, who.clone()).unwrap())
            .unwrap();
        let reloads = Arc::new(std::sync::atomic::AtomicUsize::new(0));
        let counted = reloads.clone();
        let inputs = GiveOutInputs {
            base_tip: None,
            env_version_checked: true,
            known_requirements: vec!["R-1".into()],
        };
        let driver = Driver::new(
            kapel_plan::parse_plan(PLAN).unwrap(),
            "demo".into(),
            inputs.clone(),
            Settings::default(),
            Vec::new(),
            Box::new(StandIn),
            Box::new(Tips(VecDeque::new())),
        );
        let mut driver = driver
            .with_host(Arc::new(Host::new().unwrap()))
            .with_reload(move |_, _| {
                counted.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
                let plan = kapel_plan::parse_plan(PLAN).map_err(|e| format!("{e:?}"))?;
                let tips = Box::new(Tips(VecDeque::new()));
                Ok(Driver::new(
                    plan,
                    "demo".into(),
                    inputs.clone(),
                    Settings::default(),
                    Vec::new(),
                    Box::new(StandIn),
                    tips,
                ))
            });
        let loads = || reloads.load(std::sync::atomic::Ordering::SeqCst);
        for passed in Step::all().into_iter().take(Step::Skeleton as usize) {
            core.record(step_event("demo", passed, who.clone())).unwrap();
            driver.turn(&mut core);
            assert_eq!(loads(), 0, "{passed:?}");
        }
        core.record(step_event("demo", Step::Skeleton, who)).unwrap();
        driver.turn(&mut core);
        driver.turn(&mut core);
        assert_eq!(loads(), 1);
    }

    #[test]
    fn a_package_only_the_owner_can_repair_waits_in_the_inbox_until_the_check_passes() {
        let dir = kapel_model::testdir::TestDir::new("drive-owner").unwrap();
        let mut core = Core::open(&dir.join("journal.jsonl")).unwrap();
        let plain = serde_json::json!({"seq": 0, "kind": "unit_withheld", "project": "demo",
            "who": {"role": "program"}, "device": "dev-a", "package_version": "3", "data": {"expected": 2}});
        let plain: Event = serde_json::from_value(plain).unwrap();
        let mut newer = plain.clone();
        newer.data = Some(serde_json::json!({"expected": 2, "needs_owner": "newer"}));
        // An item of a device whose name only starts like the checked one.
        let id = "environment-package-4-demo-dev-a-b-newer-3";
        let other = InboxItem::new(id, "demo", InboxKind::DeviceNeeded, "t", "dev-a-b").unwrap();
        record_item(&mut core, &other).unwrap();
        let first = vec![Some(plain), Some(newer.clone())];
        // The second driver is the one after a restart.
        let second = vec![Some(newer.clone()), None, None, Some(newer)];
        for (answers, waiting) in [(first, vec![1, 2]), (second, vec![2, 1, 1, 2])] {
            let inputs = GiveOutInputs {
                base_tip: None,
                env_version_checked: true,
                known_requirements: vec!["R-1".into()],
            };
            // A new tip each turn, so that every turn asks the check.
            let driver = Driver::new(
                kapel_plan::parse_plan(PLAN).unwrap(),
                "demo".into(),
                inputs,
                Settings::default(),
                Vec::new(),
                Box::new(StandIn),
                Box::new(Tips([Some("a"), Some("b"), Some("c"), Some("d")].into())),
            );
            let mut answers = VecDeque::from(answers);
            let mut driver = driver.with_env_check("dev-a", Box::new(move || answers.pop_front().flatten()));
            for items in waiting {
                driver.turn(&mut core);
                assert_eq!(waiting_from_events(core.events_after(0)).len(), items);
            }
        }
        let events = || core.events_after(0).iter().map(|r| r.event().kind.as_str());
        assert_eq!(events().filter(|k| *k == "unit_withheld").count(), 4);
        assert_eq!(events().filter(|k| *k == "inbox_item_added").count(), 3);
        assert_eq!(events().filter(|k| *k == "inbox_item_withdrawn").count(), 1);
        assert_eq!(waiting_from_events(core.events_after(0))[0].id, id);
    }

    #[test]
    fn each_project_gets_its_own_package_item_and_withdraws_only_that() {
        let dir = kapel_model::testdir::TestDir::new("drive-two").unwrap();
        let mut core = Core::open(&dir.join("journal.jsonl")).unwrap();
        let newer = serde_json::json!({"seq": 0, "kind": "unit_withheld", "project": "demo",
            "who": {"role": "program"}, "device": "dev-a", "package_version": "3",
            "data": {"expected": 2, "needs_owner": "newer"}});
        let newer: Event = serde_json::from_value(newer).unwrap();
        let gate = |answers: Vec<Option<Event>>| {
            let mut answers = VecDeque::from(answers);
            EnvGate {
                check: Box::new(move || answers.pop_front().flatten()),
                device: "dev-a".into(),
                withheld: false,
                recorded: None,
            }
        };
        let mut first = gate(vec![Some(newer.clone()), None]);
        let mut second = gate(vec![Some(newer)]);
        let waiting = |core: &Core| {
            let items = waiting_from_events(core.events_after(0));
            items.into_iter().map(|w| w.project).collect::<Vec<_>>()
        };
        assert!(!first.pass(&mut core, "demo"));
        assert!(!second.pass(&mut core, "other"));
        assert_eq!(waiting(&core), ["demo", "other"]);
        assert!(first.pass(&mut core, "demo"));
        assert_eq!(waiting(&core), ["other"]);
    }

    #[test]
    fn a_cut_of_the_center_starts_its_first_part() {
        let dir = kapel_model::testdir::TestDir::new("drive-cut").unwrap();
        let mut core = Core::open(&dir.join("journal.jsonl")).unwrap();
        let part = |id: &str| serde_json::json!({"title": id, "what": "w", "files": ["a.rs"], "size": 5, "check": "cargo test"});
        let data = serde_json::json!({"outcome": "cut", "ids": ["U-1a", "U-1b"], "parts": [part("a"), part("b")]});
        let event = serde_json::json!({"seq": 0, "kind": "center_decision", "project": "demo",
            "who": {"role": "center"}, "unit": "U-1", "data": data});
        core.record(serde_json::from_value(event).unwrap()).unwrap();
        let inputs = GiveOutInputs {
            base_tip: None,
            env_version_checked: true,
            known_requirements: vec!["R-1".into()],
        };
        let mut driver = Driver::new(
            kapel_plan::parse_plan(PLAN).unwrap(),
            "demo".into(),
            inputs,
            Settings::default(),
            Vec::new(),
            Box::new(StandIn),
            Box::new(Tips([Some("abc")].into())),
        );
        let started = format!("{:?}", driver.turn(&mut core));
        assert!(started.starts_with(r#"[Ok([Started { unit: "U-1a""#), "{started}");
    }

    #[test]
    fn a_waiting_desk_holds_back_next_and_a_free_one_starts_the_line() {
        for busy in [true, false] {
            let dir = kapel_model::testdir::TestDir::new(&format!("drive-desk-{busy}")).unwrap();
            let mut core = Core::open(&dir.join("journal.jsonl")).unwrap();
            let id = DeviceId::new("local").unwrap();
            let card = serde_json::json!({
                "os": "linux", "os_version": "1", "memory_mib": 8000, "cores": 4, "cpu_model": "m",
                "programs": {"git": "2"}, "env_version": "1", "projects": ["demo"], "kind": "own",
            });
            core.record(device_event("device_added", &id, card)).unwrap();
            let confirmed = device_event("device_confirmed", &id, serde_json::json!({}));
            core.record(confirmed).unwrap();
            record_run_queued(&mut core, "demo", RunId(1), "U-9").unwrap();
            if busy {
                record_run_queued(&mut core, "other", RunId(7), "U-7").unwrap();
                kapel_wire::runevents::record_run_started(&mut core, "other", RunId(7), "U-7", "local").unwrap();
            }
            let mut desk = DeviceDesk::open(&mut core, "demo", Box::new(LocalAlive)).unwrap();
            if busy {
                let load = Load {
                    used_memory_mib: 0,
                    busy_cores: 4,
                    sessions: 1,
                };
                desk.loads.insert("local".into(), load);
            }
            let inputs = GiveOutInputs {
                base_tip: None,
                env_version_checked: true,
                known_requirements: vec!["R-1".into()],
            };
            let failing = Signal::Rework { unit: "U-9".into() };
            let driver = Driver::new(
                kapel_plan::parse_plan(PLAN).unwrap(),
                "demo".into(),
                inputs,
                Settings::default(),
                Vec::new(),
                Box::new(StandIn),
                Box::new(Script([Some(10)].into(), vec![failing])),
            );
            let placer = Placer::default();
            let mut driver = driver.with_placer(placer.clone()).with_desk(desk);
            let turn = format!("{:?}", driver.turn(&mut core));
            assert!(turn.starts_with(r#"[Err(NotRunning("U-9"))"#), "{turn}");
            assert_eq!(turn.contains(r#"Started { unit: "U-1""#), !busy, "{turn}");
            assert!(driver.unchanged.is_none());
            assert_eq!(placer.can_take("demo", &Requirements::default()), !busy);
        }
    }

    /// A confirmed device with room, admitting `demo`.
    fn join(core: &mut Core, name: &str, os: &str) {
        let id = DeviceId::new(name).unwrap();
        let card = serde_json::json!({
            "os": os, "os_version": "1", "memory_mib": 8000, "cores": 4, "cpu_model": "m",
            "programs": {"git": "2"}, "env_version": "1", "projects": ["demo"], "kind": "own",
        });
        core.record(device_event("device_added", &id, card)).unwrap();
        core.record(device_event("device_confirmed", &id, serde_json::json!({})))
            .unwrap();
    }

    /// [`StandIn`], but the line of `U-9` must wait.
    struct HoldsFirst;

    impl Executor for HoldsFirst {
        fn must_wait(&mut self, unit: &str) -> bool {
            unit == "U-9"
        }

        fn start(&mut self, unit: &str) -> Result<ExecutorStart, String> {
            StandIn.start(unit)
        }
    }

    #[test]
    fn a_run_that_must_still_wait_is_passed_over_and_only_the_next_one_starts() {
        let dir = kapel_model::testdir::TestDir::new("drive-passed-over").unwrap();
        let mut core = Core::open(&dir.join("journal.jsonl")).unwrap();
        join(&mut core, "lin", "linux");
        for (run, unit) in [(1, "U-9"), (2, "U-8"), (3, "U-7")] {
            let mut status = crate::recover::program_event("demo", "status", Some(unit));
            status.data = Some(serde_json::json!({"status": "running"}));
            core.record(status).unwrap();
            record_run_queued(&mut core, "demo", RunId(run), unit).unwrap();
        }
        let desk = DeviceDesk::open(&mut core, "demo", Box::new(LocalAlive)).unwrap();
        let inputs = GiveOutInputs {
            base_tip: None,
            env_version_checked: true,
            known_requirements: vec!["R-1".into()],
        };
        let driver = Driver::new(
            kapel_plan::parse_plan(PLAN).unwrap(),
            "demo".into(),
            inputs,
            Settings::default(),
            Vec::new(),
            Box::new(HoldsFirst),
            Box::new(Tips([Some("abc"); 2].into())),
        );
        let mut driver = driver.with_desk(desk);
        let first = format!("{:?}", driver.turn(&mut core));
        assert!(first.contains(r#"Started { unit: "U-8", run: RunId(2)"#), "{first}");
        assert!(!first.contains(r#"Started { unit: "U-7""#), "{first}");
        let second = format!("{:?}", driver.turn(&mut core));
        assert!(second.contains(r#"Started { unit: "U-7", run: RunId(3)"#), "{second}");
        assert!(open_run(core.events_after(0), "demo", "U-9").is_none());
    }

    #[test]
    fn a_unit_held_back_for_memory_waits_for_a_place_until_the_memory_is_free() {
        let dir = kapel_model::testdir::TestDir::new("drive-memory").unwrap();
        let mut core = Core::open(&dir.join("journal.jsonl")).unwrap();
        join(&mut core, "local", "linux");
        record_run_queued(&mut core, "demo", RunId(1), "U-9").unwrap();
        let mut desk = DeviceDesk::open(&mut core, "demo", Box::new(LocalAlive)).unwrap();
        let full = Load {
            used_memory_mib: 8000,
            busy_cores: 0,
            sessions: 4,
        };
        desk.loads.insert("local".into(), full);
        let inputs = GiveOutInputs {
            base_tip: None,
            env_version_checked: true,
            known_requirements: vec!["R-1".into()],
        };
        let driver = Driver::new(
            kapel_plan::parse_plan(PLAN).unwrap(),
            "demo".into(),
            inputs,
            Settings::default(),
            Vec::new(),
            Box::new(StandIn),
            Box::new(Tips([Some("abc"); 3].into())),
        );
        let mut driver = driver.with_desk(desk);
        let status = |core: &Core| State::from_events(core.events_after(0)).status_in("demo", "U-1");
        let held = format!("{:?}", driver.turn(&mut core));
        assert!(!held.contains("Started"), "{held}");
        assert_eq!(status(&core), Some(UnitStatus::WaitsSlot));
        let before = core.events_after(0).len();
        assert_eq!(format!("{:?}", driver.turn(&mut core)), "[]");
        assert_eq!(core.events_after(0).len(), before);
        driver.desk.as_mut().unwrap().loads.clear();
        let freed = format!("{:?}", driver.turn(&mut core));
        assert!(freed.contains(r#"Started { unit: "U-1""#), "{freed}");
        assert_eq!(status(&core), Some(UnitStatus::Running));
    }

    #[test]
    fn waiting_runs_start_one_per_turn_when_a_device_fits_and_hold_back_no_new_line() {
        let dir = kapel_model::testdir::TestDir::new("drive-waiting").unwrap();
        let mut core = Core::open(&dir.join("journal.jsonl")).unwrap();
        join(&mut core, "lin", "linux");
        let windows = Requirements {
            os: Some(Os::Windows),
            ..Requirements::default()
        };
        // The unit of run 1 is not running.
        for (run, unit) in [(1, "U-7"), (2, "U-9"), (3, "U-8")] {
            if unit != "U-7" {
                let mut status = crate::recover::program_event("demo", "status", Some(unit));
                status.data = Some(serde_json::json!({"status": "running"}));
                core.record(status).unwrap();
            }
            record_run_queued_with(&mut core, "demo", RunId(run), unit, RunKind::Short, &windows).unwrap();
        }
        let desk = DeviceDesk::open(&mut core, "demo", Box::new(LocalAlive)).unwrap();
        let inputs = GiveOutInputs {
            base_tip: None,
            env_version_checked: true,
            known_requirements: vec!["R-1".into()],
        };
        let driver = Driver::new(
            kapel_plan::parse_plan(PLAN).unwrap(),
            "demo".into(),
            inputs,
            Settings::default(),
            Vec::new(),
            Box::new(StandIn),
            Box::new(Tips([Some("abc"); 4].into())),
        );
        let mut driver = driver.with_desk(desk);
        let mut turn = |core: &mut Core| format!("{:?}", driver.turn(core));
        let first = turn(&mut core);
        assert!(first.contains(r#"Started { unit: "U-1""#), "{first}");
        assert_eq!(waiting_from_events(core.events_after(0)).len(), 3);
        join(&mut core, "win", "windows");
        let second = turn(&mut core);
        assert!(second.contains(r#"Started { unit: "U-9", run: RunId(2)"#), "{second}");
        let third = turn(&mut core);
        assert!(third.contains(r#"Started { unit: "U-8", run: RunId(3)"#), "{third}");
        // Only the question of the run that did not start is left.
        let left = waiting_from_events(core.events_after(0));
        assert_eq!((left.len(), left[0].id.as_str()), (1, "device-for-run-1"));
    }

    #[test]
    fn signals_wait_for_a_reading_and_a_usage_stop_is_recorded_once() {
        let dir = kapel_model::testdir::TestDir::new("drive-signals").unwrap();
        let mut core = Core::open(&dir.join("journal.jsonl")).unwrap();
        let inputs = GiveOutInputs {
            base_tip: Some("abc".into()),
            env_version_checked: true,
            known_requirements: vec!["R-1".into()],
        };
        let readings = [None, Some(99), Some(99), Some(99), Some(10), Some(10), Some(10)];
        let failing = Signal::Rework { unit: "U-9".into() };
        let mut driver = Driver::new(
            kapel_plan::parse_plan(PLAN).unwrap(),
            "demo".into(),
            inputs,
            Settings::default(),
            Vec::new(),
            Box::new(StandIn),
            Box::new(Script(readings.into(), vec![failing])),
        );
        let mut turn = || {
            let before = core.events_after(0).len();
            let results = format!("{:?}", driver.turn(&mut core));
            (results, core.events_after(0).len() - before)
        };
        assert_eq!(turn(), ("[]".to_string(), 0));
        let (stopped, recorded) = turn();
        assert!(stopped.starts_with(r#"[Err(NotRunning("U-9")), Ok(["#));
        assert!(recorded > 0);
        assert_eq!(turn(), ("[]".to_string(), 0));
        assert_eq!(turn(), ("[]".to_string(), 0));
        let started = turn().0;
        assert!(started.starts_with(r#"[Ok([Started { unit: "U-1""#));
        // The one record is the item's new status after the start.
        assert_eq!(turn(), ("[Ok([Idle])]".to_string(), 1));
        assert_eq!(turn(), ("[]".to_string(), 0));
        let events = core.events_after(0).iter();
        assert_eq!(events.filter(|r| r.event().kind == "usage_stop").count(), 1);
    }

    #[test]
    fn the_serve_loop_turns_the_driver_with_no_client_connected() {
        let dir = kapel_model::testdir::TestDir::new("drive-loop").unwrap();
        let journal = dir.join("journal.jsonl");
        let core = Core::open(&journal).unwrap();
        let inputs = GiveOutInputs {
            base_tip: Some("abc".into()),
            env_version_checked: true,
            known_requirements: vec!["R-1".into()],
        };
        let driver = Driver::new(
            kapel_plan::parse_plan(PLAN).unwrap(),
            "demo".into(),
            inputs,
            Settings::default(),
            Vec::new(),
            Box::new(StandIn),
            Box::new(Script([Some(10)].into(), Vec::new())),
        );
        let stop = Arc::new(AtomicBool::new(false));
        let (socket, flag) = (dir.join("core.sock"), stop.clone());
        let every = Duration::from_millis(10);
        let server =
            std::thread::spawn(move || serve_loop(core, &socket, flag, every, Some(driver), Box::new(NoPages)));
        let deadline = Instant::now() + Duration::from_secs(10);
        let shows_running = || std::fs::read_to_string(&journal).is_ok_and(|t| t.contains(r#""status":"running""#));
        while !shows_running() && !server.is_finished() && Instant::now() < deadline {
            std::thread::sleep(every);
        }
        stop.store(true, Ordering::Relaxed);
        server.join().unwrap().unwrap();
        let units = Core::open(&journal).unwrap().units();
        let unit = units.iter().find(|u| u.id == "U-1").unwrap();
        assert_eq!(serde_json::to_value(unit.status).unwrap(), "running");
    }

    #[test]
    fn a_driver_turn_leaves_no_part_standing() {
        let dir = kapel_model::testdir::TestDir::new("drive-parts").unwrap();
        let mut core = Core::open(&dir.join("journal.jsonl")).unwrap();
        let inputs = GiveOutInputs {
            base_tip: Some("abc".into()),
            env_version_checked: true,
            known_requirements: vec!["R-1".into()],
        };
        let mut driver = Driver::new(
            kapel_plan::parse_plan(PLAN).unwrap(),
            "demo".into(),
            inputs,
            Settings::default(),
            Vec::new(),
            Box::new(StandIn),
            Box::new(Script([Some(10)].into(), Vec::new())),
        );
        driver.turn(&mut core);
        assert!(turnmark::Marker::global().stand_here().is_empty());
    }

    #[test]
    fn a_driver_added_while_the_loop_runs_is_turned_and_gets_the_shared_stops() {
        let dir = kapel_model::testdir::TestDir::new("drive-serving").unwrap();
        let journal = dir.join("journal.jsonl");
        let core = Core::open(&journal).unwrap();
        let inputs = GiveOutInputs {
            base_tip: Some("abc".into()),
            env_version_checked: true,
            known_requirements: vec!["R-1".into()],
        };
        let feed = OwnerStops::default();
        let driver = Driver::new(
            kapel_plan::parse_plan(PLAN).unwrap(),
            "demo".into(),
            inputs,
            Settings::default(),
            Vec::new(),
            Box::new(StandIn),
            Box::new(Script([Some(10)].into(), Vec::new())),
        );
        let driver = driver.with_stops(feed.clone());
        let serving = Serving::default();
        let stop = Arc::new(AtomicBool::new(false));
        let (socket, flag, handle) = (dir.join("core.sock"), stop.clone(), serving.clone());
        let every = Duration::from_millis(10);
        let server = std::thread::spawn(move || {
            serve_loop_serving(core, &socket, flag, every, None, Box::new(NoPages), handle, None)
        });
        let deadline = Instant::now() + Duration::from_secs(10);
        let waits = |done: &mut dyn FnMut() -> bool| {
            while !done() && !server.is_finished() && Instant::now() < deadline {
                std::thread::sleep(every);
            }
        };
        // The socket shows that the loop runs.
        waits(&mut || dir.join("core.sock").exists());
        serving.add(driver);
        let shows_running = || std::fs::read_to_string(&journal).is_ok_and(|t| t.contains(r#""status":"running""#));
        waits(&mut || shows_running());
        assert!(shows_running());
        serving.stops().close_sessions(&["7".to_owned()]);
        let mut reached = Vec::new();
        waits(&mut || {
            reached.extend(feed.take().0);
            !reached.is_empty()
        });
        stop.store(true, Ordering::Relaxed);
        server.join().unwrap().unwrap();
        assert_eq!(reached, ["7"]);
    }

    #[test]
    fn an_install_of_the_pages_reaches_a_feed_through_the_loop_hand_on() {
        use crate::feed::{FeedParts, LocalFeed};
        use crate::pageslive::HostLive;
        use crate::recover::program_event;
        use kapel_pages::live::Live;
        let dir = kapel_model::testdir::TestDir::new("drive-installs").unwrap();
        std::fs::write(dir.join("U-1.base"), "b0").unwrap();
        let project = r#"
            name = "demo"
            plan = "plan.toml"
            requirements = "requirements.md"
            main_branch = "main"
            units_folder = "units"
            required_systems = ["linux"]
            env_version = "1"
            roles.executor = { model = "model-a", effort = "medium" }
            roles.reviewer = { model = "model-b", effort = "high" }
        "#;
        let mut feed = LocalFeed::new(FeedParts {
            repo: dir.to_path_buf(),
            units: dir.to_path_buf(),
            project: kapel_project::localproject::parse_project(project).unwrap(),
            plan: kapel_plan::parse_plan(PLAN).unwrap(),
            host: Arc::new(Host::new().unwrap()),
            limiter: toml::from_str("").unwrap(),
            assumed: None,
        })
        .without_recovery();
        let mut core = Core::open(&dir.join("journal.jsonl")).unwrap();
        let harmless = kapel_runs::local::Limiter {
            prefix: vec!["true".to_owned()],
            ..Default::default()
        };
        let count = |core: &Core, kind: &str| {
            let events = core.events_after(0);
            events.iter().filter(|r| r.event().kind == kind).count()
        };
        for round in 0..2 {
            let mut put = |kind: &str, unit: Option<&str>, data: serde_json::Value| {
                let mut event = program_event("demo", kind, unit);
                event.data = Some(data);
                core.record(event).unwrap();
            };
            put(
                "result_handed_in",
                Some("U-1"),
                serde_json::json!({"unit": "U-1", "commit": "c1"}),
            );
            put(
                "gate_tool_missing",
                Some("U-1"),
                serde_json::json!({"tool": "cargo-mutants"}),
            );
            put(
                kapel_journal::state::STATUS_KIND,
                Some("U-1"),
                serde_json::json!({"status": "at_gate"}),
            );
            put(
                "inbox_item_answered",
                None,
                serde_json::json!({"item_id": "tool/demo/cargo-mutants"}),
            );
            crate::reviewanswers::record(&mut core, "demo", "U-1", "c1", "2", false, true, "fine");
            let mut drivers = vec![
                Driver::new(
                    kapel_plan::parse_plan(PLAN).unwrap(),
                    "demo".into(),
                    GiveOutInputs {
                        base_tip: None,
                        env_version_checked: true,
                        known_requirements: Vec::new(),
                    },
                    Settings::default(),
                    Vec::new(),
                    Box::new(StandIn),
                    Box::new(Script(VecDeque::new(), Vec::new())),
                )
                .with_stops(feed.stops()),
            ];
            let serving = Serving::default();
            let mut stops = serving.stops();
            if round == 1 {
                share_stops(&mut drivers);
                stops = drivers[0].stops().unwrap();
            }
            let mut live = HostLive::new(Arc::new(Host::new().unwrap()))
                .with_project("demo".into(), dir.to_path_buf())
                .with_stops(stops)
                .with_limiter(harmless.clone());
            assert_eq!(live.tool_answered(&mut core, "demo", "cargo-mutants", true), Ok(()));
            // Only what the loop does each tick: the hand-on, then the feed's turn.
            let deadline = Instant::now() + Duration::from_secs(10);
            while count(&core, "gate_queued_again") <= round && Instant::now() < deadline {
                serving.drain(&mut drivers);
                drivers[0].hand_on_stops();
                feed.signals(&mut core);
                std::thread::yield_now();
            }
            assert_eq!(count(&core, "tool_install_ended"), round + 1);
            assert_eq!(count(&core, "gate_queued_again"), round + 1);
        }
    }

    #[test]
    fn of_two_held_units_with_one_id_only_the_one_of_the_named_project_is_released() {
        let feeds = [OwnerStops::default(), OwnerStops::default()];
        let mut drivers = [("demo", &feeds[0]), ("other", &feeds[1])].map(|(project, feed)| {
            let inputs = GiveOutInputs {
                base_tip: None,
                env_version_checked: true,
                known_requirements: Vec::new(),
            };
            let driver = Driver::new(
                kapel_plan::parse_plan(PLAN).unwrap(),
                project.into(),
                inputs,
                Settings::default(),
                Vec::new(),
                Box::new(StandIn),
                Box::new(Script(VecDeque::new(), Vec::new())),
            );
            driver.with_stops(feed.clone())
        });
        share_stops(&mut drivers);
        let shared = drivers[0].stops().unwrap();
        shared.left_queue(&[("other".to_owned(), "U-1".to_owned())]);
        drivers[0].hand_on_stops();
        let host = Host::new().unwrap();
        let held = feeds.map(|feed| {
            let mut held = std::collections::HashSet::from(["U-1".to_owned()]);
            feed.apply(&host, &mut std::collections::HashSet::new(), &mut held);
            held.len()
        });
        assert_eq!(held, [1, 0]);
    }

    #[test]
    fn two_drivers_of_one_loop_each_give_out_a_unit_of_their_own_project() {
        let dir = kapel_model::testdir::TestDir::new("drive-two-loop").unwrap();
        let journal = dir.join("journal.jsonl");
        let core = Core::open(&journal).unwrap();
        let drivers = [("demo", "U-1"), ("other", "U-2")].map(|(project, unit)| {
            let inputs = GiveOutInputs {
                base_tip: Some("abc".into()),
                env_version_checked: true,
                known_requirements: vec!["R-1".into()],
            };
            Driver::new(
                kapel_plan::parse_plan(&PLAN.replace("U-1", unit)).unwrap(),
                project.into(),
                inputs,
                Settings::default(),
                Vec::new(),
                Box::new(StandIn),
                Box::new(Script([Some(10)].into(), Vec::new())),
            )
        });
        let stop = Arc::new(AtomicBool::new(false));
        let (socket, flag) = (dir.join("core.sock"), stop.clone());
        let every = Duration::from_millis(10);
        let server = std::thread::spawn(move || serve_loop(core, &socket, flag, every, drivers, Box::new(NoPages)));
        let deadline = Instant::now() + Duration::from_secs(10);
        let running = || {
            let text = std::fs::read_to_string(&journal).unwrap_or_default();
            let mut found: Vec<(String, String)> = text
                .lines()
                .filter_map(|line| serde_json::from_str::<Value>(line).ok())
                .filter(|event| event["data"]["status"] == "running")
                .map(|event| (event["project"].to_string(), event["unit"].to_string()))
                .collect();
            found.sort();
            found
        };
        while running().len() < 2 && !server.is_finished() && Instant::now() < deadline {
            std::thread::sleep(every);
        }
        stop.store(true, Ordering::Relaxed);
        server.join().unwrap().unwrap();
        let own = [(r#""demo""#, r#""U-1""#), (r#""other""#, r#""U-2""#)];
        assert_eq!(running(), own.map(|(p, u)| (p.to_string(), u.to_string())));
    }
}
