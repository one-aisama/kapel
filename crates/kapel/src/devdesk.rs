//! The device desk: the pool, the run list, upkeep and the next start decision of the loop (R-060, R-062, R-063, R-067, R-068, R-072).

use crate::devbeat::{Alive, Beater};
use crate::devcard::admit_to_local;
use crate::devload::{LoadBeat, MeasuredLoads, Meter};
use crate::devloss::sweep;
use crate::devpool::DevicePool;
use crate::devreturn::{Recheck, Returns};
use crate::fleetpackages::FleetPackages;
use crate::linewait::LineWait;
use crate::placer::{Offer, Placer, avoided};
use crate::poolcheck::PoolChecks;
use crate::runmirror::RunMirror;
use crate::runorder::{next_waiting, rule_from_settings};
use crate::runplace::{Decision, first_to_start};
use crate::runwait::Waits;
use kapel_core::core::{Core, CoreError};
use kapel_device::fit::{Load, admits};
use kapel_device::silent::heartbeat_withdrawn;
use kapel_device::waitreason::WaitReason;
use kapel_device::{DeviceCard, DeviceId, PoolState};
use kapel_metrics::settings::Settings;
use kapel_runs::device::DeviceView;
use kapel_runs::list::{Run, RunList};
use kapel_runs::run::{Requirements, RunId};
use kapel_wire::deviceroom::{places, running_runs};
use kapel_wire::inbox::{record_withdrawal, waiting_from_events};
use kapel_word::{Inbox, InboxItem};
use std::collections::BTreeMap;

/// A run needs at least this share of free processor on its device.
const MIN_FREE_CPU: u8 = 10;

/// What the desk says about the next start: go ahead, or hold it back for a reason.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Verdict {
    Free,
    Waits(WaitReason),
}

pub struct DeviceDesk {
    pub pool: DevicePool,
    pub mirror: RunMirror,
    /// The measured load per device; the meter fills it, without one the caller keeps it current.
    pub loads: BTreeMap<String, Load>,
    pub inbox: Inbox,
    beater: Beater,
    waits: Waits,
    line: LineWait,
    meter: Option<(Box<dyn Meter + Send>, LoadBeat)>,
    measured: MeasuredLoads,
    alive: Box<dyn Alive + Send>,
    recheck: Option<(Box<dyn Recheck + Send>, Returns)>,
    pool_check: Option<PoolChecks>,
    project: String,
    sessions: Option<String>,
    placer: Option<Placer>,
    packages: Option<FleetPackages>,
    /// The devices vanished at the start whose card may still come.
    awaited: Vec<String>,
    /// A run limiter decides the load: the measured processor share no longer holds a run.
    limiter: bool,
}

impl DeviceDesk {
    /// Takes the pool, the run list and the open questions from the journal.
    pub fn open(core: &mut Core, project: &str, alive: Box<dyn Alive + Send>) -> Result<Self, CoreError> {
        let events = core.events_after(0);
        let mut inbox = Inbox::default();
        for item in waiting_from_events(events).iter().filter(|w| w.project == project) {
            let kind = serde_json::from_value(serde_json::Value::String(item.kind.clone())).ok();
            let subject = item.waits_unit.as_deref().unwrap_or("-");
            if let Some(Ok(item)) = kind.map(|k| InboxItem::new(&item.id, project, k, &item.title, subject)) {
                let _duplicate = inbox.add(item);
            }
        }
        Ok(Self {
            pool: DevicePool::rebuild(events, project),
            mirror: RunMirror::from_events(events, project),
            loads: BTreeMap::new(),
            inbox,
            beater: Beater::default(),
            waits: Waits::default(),
            line: LineWait::default(),
            meter: None,
            measured: MeasuredLoads::default(),
            alive,
            recheck: None,
            pool_check: None,
            project: project.to_owned(),
            sessions: None,
            placer: None,
            packages: None,
            awaited: Vec::new(),
            limiter: false,
        })
    }

    /// R-062, R-083: names the device the sessions run on; while it is not in the pool or its package is blocked
    /// every tick holds the line.
    pub fn sessions_on(mut self, device: &str) -> Self {
        self.sessions = Some(device.to_owned());
        self
    }

    /// R-067: with a run limiter the limiter's busy answer at the start of a run is the wait for the processor, so the
    /// measured processor share holds no run; memory floor, places and admission still do.
    pub fn with_limiter(mut self, on: bool) -> Self {
        self.limiter = on;
        self
    }

    /// R-067: every tick measures the load of the devices that are due.
    pub fn with_meter(mut self, meter: Box<dyn Meter + Send>) -> Self {
        self.meter = Some((meter, LoadBeat::default()));
        self
    }

    /// R-067: the loads of the in-pool devices whose last measurement succeeded, kept current by every tick.
    pub fn measured_loads(&self) -> MeasuredLoads {
        self.measured.clone()
    }

    /// R-062, R-063: a vanished device that answers again is checked and taken back when it passes, on this tick or,
    /// with a check that runs as a job, on a later one.
    pub fn with_recheck(mut self, check: Box<dyn Recheck + Send>) -> Self {
        self.recheck = Some((check, Returns::default()));
        let pool = &self.pool.pool;
        let admitted = |name: &String| {
            let card = DeviceId::new(name.as_str()).ok().and_then(|id| pool.card(&id));
            card.is_some_and(|card| admits(card, &self.project))
        };
        self.awaited = self.vanished().into_iter().filter(admitted).collect();
        self
    }

    /// R-062: every tick checks the due devices of the pool again; one that fails the check leaves the pool.
    pub fn with_pool_check(mut self, check: Box<dyn Recheck + Send>) -> Self {
        self.pool_check = Some(PoolChecks::new(check));
        self
    }

    /// R-063, R-067: every tick offers the devices to the placer; while none can take a new line, the line waits.
    pub fn with_placer(mut self, placer: Placer) -> Self {
        self.placer = Some(placer);
        self
    }

    /// R-083: every tick checks the due packages of the fleet; the offer names the blocked devices.
    pub fn with_packages(mut self, packages: FleetPackages) -> Self {
        self.packages = Some(packages);
        self
    }

    /// One round: the pool from the journal, the run list, the sign of life, the device loss, the load and the next start.
    pub fn tick(&mut self, core: &mut Core, settings: &Settings, now: u64) -> Result<Verdict, CoreError> {
        let silent = setting(settings, "device_silent_secs");
        if silent == 0 {
            let fault = "device_silent_secs must not be zero".to_owned();
            return Err(CoreError::JournalFault(fault));
        }
        self.rebuild_pool(core);
        self.mirror.follow(core, &self.pool.pool)?;
        self.withdraw_stale(core)?;
        let vanished = self.vanished();
        let probe = setting(settings, "device_probe_secs");
        self.beater.tick(&mut self.pool.pool, self.alive.as_mut(), now, probe);
        self.take_back(core, &vanished)?;
        self.beater.spare(&mut self.pool.pool, now);
        sweep(core, &mut self.pool.pool, &mut self.mirror, now, silent)?;
        if let Some(checks) = &mut self.pool_check {
            let every = setting(settings, "device_check_secs");
            if checks.tick(core, &self.pool.pool, now, every)? {
                self.rebuild_pool(core);
            }
        }
        if let Some((meter, beat)) = &mut self.meter {
            let every = setting(settings, "device_load_secs");
            beat.tick(&self.pool.pool, meter.as_mut(), &mut self.loads, now, every);
            let ids = self.pool.pool.in_pool_ids().into_iter();
            let good = ids.filter(|id| beat.is_good(id));
            let shown = good.filter_map(|id| Some((id.to_owned(), *self.loads.get(id)?)));
            self.measured.publish(shown.collect());
        }
        if let Some(packages) = &mut self.packages {
            let every = setting(settings, "device_check_secs");
            packages.tick(core, &self.project, now, every);
        }
        self.publish(core, settings);
        // While a card is not in, a missing device is not yet known: the line is held without a word.
        let early = self.awaits_cards();
        let absent = |device: &String| !self.pool.pool.in_pool_ids().into_iter().any(|id| id == device);
        let blocked = self.packages.as_ref().map(FleetPackages::blocked).unwrap_or_default();
        let unfit = |device: &String| absent(device) || blocked.contains(device);
        let said = |reason: &WaitReason| !(early && *reason == WaitReason::NoDevice);
        if self.sessions.as_ref().is_some_and(unfit) {
            let reason = Some(WaitReason::NoDevice).filter(said);
            self.line.note(core, &self.project, reason)?;
            return Ok(Verdict::Waits(WaitReason::NoDevice));
        }
        let verdict = self.decide(core, settings, now, early)?;
        let stuck = if verdict == Verdict::Free {
            self.unplaceable()
        } else {
            None
        };
        self.line.note(core, &self.project, stuck.filter(said))?;
        Ok(stuck.map_or(verdict, Verdict::Waits))
    }

    /// Whether a device that was vanished at the start still has its probe or check ahead; one that has its
    /// card, left the pool or failed is not awaited again.
    fn awaits_cards(&mut self) -> bool {
        let (pool, beater, recheck) = (&self.pool.pool, &self.beater, &self.recheck);
        self.awaited.retain(|name| {
            let state = DeviceId::new(name.as_str()).ok().and_then(|id| pool.state(&id));
            matches!(state, Some(PoolState::Vanished | PoolState::Checking))
                && !beater.silent(name)
                && !recheck.as_ref().is_some_and(|(_, returns)| returns.failed(name))
        });
        !self.awaited.is_empty()
    }

    /// The devices of the pool and their cards; a device no run of any project is on shows all its processor free
    /// (R-067: other programs' load never holds a run forever), a measured one below the memory floor is busy.
    fn offered(&self, core: &Core, settings: &Settings) -> (Vec<DeviceView>, BTreeMap<String, DeviceCard>) {
        let floor = setting(settings, "device_min_free_memory_mb");
        let events = core.events_after(0);
        let mut views = self.pool.views(&self.loads);
        for view in &mut views {
            let idle = DeviceId::new(view.name.as_str()).is_ok_and(|id| running_runs(events, &id) == 0);
            if self.limiter || idle {
                view.free_cpu_percent = 100;
            }
            if self.loads.contains_key(&view.name) && view.free_memory_mb < floor {
                view.free_cpu_percent = 0;
            }
        }
        let card = |name: &str| self.pool.pool.card(&DeviceId::new(name).ok()?).cloned();
        let cards = views
            .iter()
            .filter_map(|v| Some((v.name.clone(), card(&v.name)?)))
            .collect();
        (views, cards)
    }

    /// R-067: the views, where a device whose running runs of all projects reach its places is busy.
    fn with_full_busy(core: &Core, mut views: Vec<DeviceView>) -> Vec<DeviceView> {
        let events = core.events_after(0);
        for view in &mut views {
            let Ok(id) = DeviceId::new(view.name.as_str()) else {
                continue;
            };
            if places(events, &id).is_some_and(|places| running_runs(events, &id) >= places as usize) {
                view.free_cpu_percent = 0;
            }
        }
        views
    }

    /// R-063, R-067, R-115: gives the placer, if there is one, the latest offer.
    fn publish(&self, core: &Core, settings: &Settings) {
        let Some(placer) = &self.placer else {
            return;
        };
        let (views, mut cards) = self.offered(core, settings);
        let events = core.events_after(0);
        admit_waiting(&mut cards, &RunMirror::of_all_projects(events).list);
        let ids: Vec<DeviceId> = views
            .iter()
            .filter_map(|v| DeviceId::new(v.name.as_str()).ok())
            .collect();
        // The places of a device are shared by all projects, so its runs of all projects are counted.
        let running = ids
            .iter()
            .map(|id| (id.as_str().to_owned(), running_runs(events, id)))
            .collect();
        let places = ids
            .iter()
            .filter_map(|id| Some((id.as_str().to_owned(), places(events, id)?)))
            .collect();
        placer.publish(Offer {
            views,
            cards,
            running,
            places,
            avoid: avoided(events, &self.project),
            min_free_cpu: MIN_FREE_CPU,
            blocked: self.packages.as_ref().map(FleetPackages::blocked).unwrap_or_default(),
        });
    }

    /// R-067, R-072: why a new line, which has no run yet, waits when the placer has no device for it. One that only
    /// finds every fitting device full does not wait: it is given out and its run queues (R-137).
    fn unplaceable(&self) -> Option<WaitReason> {
        let placer = self.placer.as_ref()?;
        let needs = Requirements::default();
        // No unit is named "", so nothing is avoided: `must_hold` says that only places are missing.
        if placer.can_take(&self.project, &needs) || placer.must_hold(&self.project, "", &needs) {
            return None;
        }
        let pool = &self.pool.pool;
        let admitting = pool.in_pool_ids().into_iter().any(|name| {
            let card = DeviceId::new(name).ok().and_then(|id| pool.card(&id));
            card.is_some_and(|card| admits(card, &self.project))
        });
        Some(if admitting {
            WaitReason::Busy
        } else {
            WaitReason::NoDevice
        })
    }

    /// R-060, R-066, R-067: the waiting runs of this project that have a unit, in the order they should start, as
    /// long as each is the first run of all projects that a device offered now fits. With a placer it must be able
    /// to take the run; without one only the session device, if named, runs sessions.
    pub fn startable(&self, core: &Core, settings: &Settings, now: u64) -> Result<Vec<(RunId, String)>, CoreError> {
        let all = RunMirror::of_all_projects(core.events_after(0)).list;
        let (mut views, mut cards) = self.offered(core, settings);
        admit_waiting(&mut cards, &all);
        views.retain(|view| self.sessions.as_ref().is_none_or(|device| *device == view.name));
        let views = Self::with_full_busy(core, views);
        let fits = |run: &&Run| match &self.placer {
            Some(placer) => placer.can_take(&run.project.0, &run.requirements),
            None => matches!(
                first_to_start(&all, &views, &cards, &[run.id], MIN_FREE_CPU),
                Some((_, Decision::Go(_)))
            ),
        };
        let ordered = order(&all, settings, now)?.into_iter();
        let waiting = ordered.filter_map(|id| all.runs().iter().find(|run| run.id == id));
        let ours = waiting.filter(fits).take_while(|run| run.project.0 == self.project);
        Ok(ours
            .filter_map(|run| Some((run.id, self.unit_of(core, run.id)?)))
            .collect())
    }

    /// R-068: the run has started: its wait is forgotten and a question about a device for it is withdrawn.
    pub fn started(&mut self, core: &mut Core, run: RunId) -> Result<(), CoreError> {
        self.waits.cleared(run);
        let id = format!("device-for-run-{}", run.0);
        if waiting_from_events(core.events_after(0)).iter().any(|w| w.id == id) {
            record_withdrawal(core, &self.project, &id, "the run started")?;
        }
        Ok(())
    }

    /// R-068: a question about a device for a run that left the list, as one a restart closed, is withdrawn.
    fn withdraw_stale(&self, core: &mut Core) -> Result<(), CoreError> {
        let listed = |number: u64| self.mirror.list.runs().iter().any(|run| run.id == RunId(number));
        let stale = |id: &str| {
            let number = id.strip_prefix("device-for-run-").and_then(|n| n.parse().ok());
            number.is_some_and(|number| !listed(number))
        };
        let open = waiting_from_events(core.events_after(0)).into_iter();
        let gone = open.filter(|item| item.project == self.project && stale(&item.id));
        for item in gone.collect::<Vec<_>>() {
            record_withdrawal(core, &self.project, &item.id, "the run no longer waits")?;
        }
        Ok(())
    }

    /// The unit the journal names for the run.
    fn unit_of(&self, core: &Core, run: RunId) -> Option<String> {
        let number = run.0.to_string();
        let mut events = core.events_after(0).iter().map(|r| r.event());
        let queued = events.rfind(|e| e.project == self.project && e.run.as_deref() == Some(&number));
        queued?.unit.clone()
    }

    /// R-060, R-066, R-067, R-068, R-072: judges the waiting runs of all projects in their order and journals why
    /// those of this project wait while none can be placed. One that no device fits or that only finds its devices
    /// full holds nothing back; one that waits for a busy device holds the next start. Starts nothing.
    fn decide(&mut self, core: &mut Core, settings: &Settings, now: u64, early: bool) -> Result<Verdict, CoreError> {
        let all = RunMirror::of_all_projects(core.events_after(0)).list;
        let (open, mut cards) = self.offered(core, settings);
        admit_waiting(&mut cards, &all);
        let views = Self::with_full_busy(core, open.clone());
        let own = |id: RunId| all.runs().iter().any(|r| r.id == id && r.project.0 == self.project);
        let goes = |views: &[DeviceView], id: RunId| {
            let first = first_to_start(&all, views, &cards, &[id], MIN_FREE_CPU);
            matches!(first, Some((_, Decision::Go(_))))
        };
        let mut order = order(&all, settings, now)?;
        // A run of another project that can go is started by its own desk and must not hide a wait of this one.
        order.retain(|id| own(*id) || !goes(&views, *id));
        while let Some((run, Decision::Wait(reason, need))) = first_to_start(&all, &views, &cards, &order, MIN_FREE_CPU)
        {
            if own(run) && !(early && reason == WaitReason::NoDevice) {
                let unit = self.unit_of(core, run).unwrap_or_else(|| "-".to_owned());
                self.waits
                    .note(core, &mut self.inbox, &self.project, run, &unit, reason, Some(&need))?;
            }
            if reason != WaitReason::NoDevice && !goes(&open, run) {
                return Ok(Verdict::Waits(reason));
            }
            order.retain(|id| *id != run);
        }
        Ok(Verdict::Free)
    }

    fn vanished(&self) -> Vec<String> {
        let pool = &self.pool.pool;
        let gone = |name: &&str| DeviceId::new(*name).is_ok_and(|id| pool.state(&id) == Some(PoolState::Vanished));
        pool.all_ids().into_iter().filter(gone).map(str::to_owned).collect()
    }

    /// R-062, R-063: the devices of `vanished` that answered are checked and ended checks are journaled; the
    /// round sees those taken back.
    fn take_back(&mut self, core: &mut Core, vanished: &[String]) -> Result<(), CoreError> {
        let Some((check, returns)) = &mut self.recheck else {
            return Ok(());
        };
        let back = returns.bring_back(core, &self.pool.pool, vanished, check.as_mut())?;
        if !back.is_empty() {
            self.mirror.follow(core, &self.pool.pool)?;
            self.rebuild_pool(core);
        }
        Ok(())
    }

    /// The pool from the journal again, keeping each later sign of life: a rebuild knows only journal times.
    fn rebuild_pool(&mut self, core: &Core) {
        let mut fresh = DevicePool::rebuild(core.events_after(0), &self.project);
        for name in self.pool.pool.all_ids() {
            let Ok(id) = DeviceId::new(name) else { continue };
            let Some(at) = self.pool.pool.last_seen(&id).max(fresh.pool.last_seen(&id)) else {
                continue;
            };
            let _unknown = fresh
                .pool
                .touch(&id, at)
                .or_else(|_retired| heartbeat_withdrawn(&mut fresh.pool, &id, at));
        }
        self.pool = fresh;
    }
}

/// R-066: the waiting runs of the list in the order they should start, with the weights of their projects.
fn order(list: &RunList, settings: &Settings, now: u64) -> Result<Vec<RunId>, CoreError> {
    let projects: Vec<String> = list.runs().iter().map(|run| run.project.0.clone()).collect();
    let rule = rule_from_settings(settings, &projects).map_err(CoreError::JournalFault)?;
    Ok(next_waiting(list, now, &rule))
}

/// R-060: the local device admits the project of every waiting run.
fn admit_waiting(cards: &mut BTreeMap<String, DeviceCard>, list: &RunList) {
    if let Some(card) = cards.get_mut("local") {
        for run in list.runs() {
            admit_to_local(card, &run.project.0);
        }
    }
}

/// The value of a setting; one the settings do not hold has the built-in default.
fn setting(settings: &Settings, name: &str) -> u64 {
    let value = settings.get(name).or_else(|| Settings::default_of(name));
    value.unwrap_or_default()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::devjournal::card_data;
    use kapel_model::RunOutcome;
    use kapel_model::testdir::TestDir;
    use kapel_runs::run::{RunId, RunKind};
    use kapel_wire::device::device_event;
    use kapel_wire::runevents::{record_run_finished, record_run_queued, record_run_queued_with, record_run_started};
    use serde_json::json;

    type R = Result<(), Box<dyn std::error::Error>>;

    struct Answers(bool);

    impl Alive for Answers {
        fn alive(&mut self, _device: &str) -> bool {
            self.0
        }
    }

    /// Gives its loads one per measurement.
    struct Reports(std::vec::IntoIter<Load>);

    impl Meter for Reports {
        fn measure(&mut self, _card: &DeviceCard) -> Option<Load> {
            self.0.next()
        }
    }

    /// Answers every check of a returned device with the same outcome.
    struct Checks(Result<(), &'static str>);

    impl Recheck for Checks {
        fn recheck(&mut self, card: &DeviceCard) -> Option<Result<serde_json::Value, String>> {
            Some(self.0.map(|()| card_data(card)).map_err(str::to_owned))
        }
    }

    /// A time far after every journal time.
    const LATE: u64 = u64::MAX / 4;

    /// A journal with the device `a` in the pool and run 1 going on it.
    fn journal(tag: &str) -> Result<(TestDir, Core), Box<dyn std::error::Error>> {
        let dir = TestDir::new(&format!("devdesk-{tag}"))?;
        let mut core = Core::open(&dir.join("journal.jsonl"))?;
        let id = DeviceId::new("a").map_err(|e| e.to_string())?;
        let data = json!({
            "os": "linux", "os_version": "1", "memory_mib": 8000, "cores": 4, "cpu_model": "m",
            "programs": {"git": "2"}, "env_version": "1", "projects": ["p"], "kind": "own",
        });
        core.record(device_event("device_added", &id, data))?;
        core.record(device_event("device_confirmed", &id, json!({})))?;
        record_run_queued(&mut core, "p", RunId(1), "U-1")?;
        record_run_started(&mut core, "p", RunId(1), "U-1", "a")?;
        Ok((dir, core))
    }

    fn vanished(core: &Core) -> usize {
        let events = core.events_after(0).iter();
        events.filter(|r| r.event().kind == "device_vanished").count()
    }

    #[test]
    fn a_fresh_desk_is_free_and_keeps_the_sign_of_life_between_probes() -> R {
        let (_dir, mut core) = journal("fresh")?;
        let mut desk = DeviceDesk::open(&mut core, "p", Box::new(Answers(true)))?;
        let settings = Settings::default();
        assert_eq!(desk.tick(&mut core, &settings, LATE)?, Verdict::Free);
        assert_eq!(desk.tick(&mut core, &settings, LATE + 10)?, Verdict::Free);
        assert_eq!(vanished(&core), 0);
        Ok(())
    }

    #[test]
    fn an_unconfirmed_session_device_holds_the_line_until_it_is_confirmed() -> R {
        let (_dir, mut core) = journal("session")?;
        let id = DeviceId::new("local").map_err(|e| e.to_string())?;
        let data = json!({
            "os": "linux", "os_version": "1", "memory_mib": 8000, "cores": 4, "cpu_model": "m",
            "programs": {"git": "2"}, "env_version": "1", "projects": ["p"], "kind": "own",
        });
        core.record(device_event("device_added", &id, data))?;
        record_run_queued(&mut core, "p", RunId(2), "U-2")?;
        let desk = DeviceDesk::open(&mut core, "p", Box::new(Answers(true)))?;
        let mut desk = desk.sessions_on("local");
        let settings = Settings::default();
        let before = core.events_after(0).len();
        let held = desk.tick(&mut core, &settings, 5)?;
        assert_eq!(held, Verdict::Waits(WaitReason::NoDevice));
        assert_eq!(core.events_after(0).len(), before + 1);
        core.record(device_event("device_confirmed", &id, json!({})))?;
        assert_eq!(desk.tick(&mut core, &settings, 15)?, Verdict::Free);
        Ok(())
    }

    #[cfg(unix)]
    #[test]
    fn an_unanswered_or_blocked_package_of_the_session_device_holds_the_line() -> R {
        use crate::remoteclone::tests::{Fixture, LOCAL_SH};
        use crate::remoteenv::{ensure, tests::project};
        let (_dir, mut core) = journal("package")?;
        join(&mut core, "dev-a", "p")?;
        let stand = Fixture::new("desk-package", LOCAL_SH);
        let remote = std::sync::Arc::new(stand.remote());
        ensure(&remote, &project(3))?;
        let fleet = BTreeMap::from([("dev-a".to_owned(), remote.clone())]);
        let packages = FleetPackages::new(&fleet, project(2))?;
        let desk = DeviceDesk::open(&mut core, "p", Box::new(Answers(true)))?;
        let mut desk = desk.sessions_on("dev-a").with_packages(packages);
        let settings = Settings::default();
        let held = Verdict::Waits(WaitReason::NoDevice);
        assert_eq!(desk.tick(&mut core, &settings, LATE)?, held);
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(30);
        let answered = |core: &Core| core.events_after(0).iter().any(|r| r.event().kind == "unit_withheld");
        while !answered(&core) {
            assert!(std::time::Instant::now() < deadline, "no answer");
            assert_eq!(desk.tick(&mut core, &settings, LATE)?, held);
        }
        std::fs::remove_dir_all(stand.0.join("root"))?;
        ensure(&remote, &project(2))?;
        let every = setting(&settings, "device_check_secs");
        while desk.tick(&mut core, &settings, LATE + every)? != Verdict::Free {
            assert!(std::time::Instant::now() < deadline, "still held");
        }
        Ok(())
    }

    #[test]
    fn the_offer_counts_the_runs_of_all_projects_against_the_places_of_the_journal() -> R {
        let (_dir, mut core) = journal("places")?;
        record_run_started(&mut core, "q", RunId(2), "U-2", "a")?;
        let placer = Placer::default();
        let desk = DeviceDesk::open(&mut core, "p", Box::new(Answers(true)))?;
        let mut desk = desk.with_placer(placer.clone());
        desk.tick(&mut core, &Settings::default(), 5)?;
        assert_eq!(placer.offer().places, BTreeMap::from([("a".to_owned(), 4)]));
        assert_eq!(placer.offer().running, BTreeMap::from([("a".to_owned(), 2)]));
        Ok(())
    }

    #[test]
    fn a_desk_starts_its_run_only_when_it_is_the_first_of_all_projects_that_fits() -> R {
        for placed in [false, true] {
            let (_dir, mut core) = journal(&format!("everyone-{placed}"))?;
            // The latest check of the local device was made by the project q.
            join(&mut core, "local", "q")?;
            record_run_queued(&mut core, "q", RunId(2), "U-2")?;
            record_run_queued(&mut core, "p", RunId(3), "U-3")?;
            let mut desks = Vec::new();
            for project in ["p", "q"] {
                let mut desk = DeviceDesk::open(&mut core, project, Box::new(Answers(true)))?;
                if placed {
                    desk = desk.with_placer(Placer::default());
                }
                desk.tick(&mut core, &Settings::default(), 5)?;
                desks.push(desk);
            }
            let started = |core: &Core, settings: &Settings| -> Result<Vec<Vec<RunId>>, CoreError> {
                let each = desks.iter().map(|desk| desk.startable(core, settings, 5));
                each.map(|ready| Ok(ready?.into_iter().map(|(run, _)| run).collect()))
                    .collect()
            };
            let mut settings = Settings::default();
            assert_eq!(started(&core, &settings)?, [vec![RunId(3)], vec![]]);
            settings
                .change("project_weight_q", 3, "owner", "more for q", 1)
                .map_err(|e| e.to_string())?;
            assert_eq!(started(&core, &settings)?, [vec![], vec![RunId(2)]]);
        }
        Ok(())
    }

    #[test]
    fn a_run_of_another_project_that_fits_no_device_holds_nothing_back() -> R {
        let (_dir, mut core) = journal("unfit-other")?;
        let windows = Requirements {
            os: Some(kapel_runs::run::Os::Windows),
            ..Requirements::default()
        };
        record_run_queued_with(&mut core, "q", RunId(2), "U-2", RunKind::HoldsOtherWork, &windows)?;
        record_run_queued(&mut core, "p", RunId(3), "U-3")?;
        let mut desk = DeviceDesk::open(&mut core, "p", Box::new(Answers(true)))?;
        let before = core.events_after(0).len();
        assert_eq!(desk.tick(&mut core, &Settings::default(), 5)?, Verdict::Free);
        assert_eq!(core.events_after(0).len(), before);
        assert!(desk.inbox.open_items().is_empty());
        let ready = desk.startable(&core, &Settings::default(), 5)?;
        assert_eq!(ready, [(RunId(3), "U-3".to_owned())]);
        Ok(())
    }

    #[test]
    fn a_run_of_another_project_that_waits_for_a_busy_device_holds_the_next_start() -> R {
        for own_waits in [false, true] {
            let (_dir, mut core) = journal(&format!("busy-other-{own_waits}"))?;
            join(&mut core, "b", "q")?;
            record_run_queued(&mut core, "q", RunId(4), "U-4")?;
            record_run_started(&mut core, "q", RunId(4), "U-4", "b")?;
            record_run_queued(&mut core, "q", RunId(2), "U-2")?;
            if own_waits {
                record_run_queued(&mut core, "p", RunId(3), "U-3")?;
            }
            let mut desk = DeviceDesk::open(&mut core, "p", Box::new(Answers(true)))?;
            let busy = Load {
                busy_cores: 4,
                ..Load::default()
            };
            // The own run waits for `a`; while only the other project waits, `a` is free and `b` is busy.
            desk.loads.insert(if own_waits { "a" } else { "b" }.to_owned(), busy);
            let verdict = desk.tick(&mut core, &Settings::default(), LATE)?;
            assert_eq!(verdict, Verdict::Waits(WaitReason::Busy));
            let events = core.events_after(0).iter().map(|r| r.event());
            let waits: Vec<_> = events
                .filter(|e| e.kind == "run_waits")
                .map(|e| (e.project.as_str(), e.unit.as_deref()))
                .collect();
            let expected: &[_] = if own_waits { &[("p", Some("U-3"))] } else { &[] };
            assert_eq!(waits, expected);
        }
        Ok(())
    }

    #[test]
    fn a_run_of_another_project_that_only_finds_its_devices_full_holds_nothing_back() -> R {
        let (_dir, mut core) = journal("full-other")?;
        let id = DeviceId::new("a").map_err(|e| e.to_string())?;
        let data = json!({
            "os": "linux", "os_version": "1", "memory_mib": 8000, "cores": 1, "cpu_model": "m",
            "programs": {"git": "2"}, "env_version": "1", "projects": ["p", "q"], "kind": "own",
        });
        core.record(device_event("device_added", &id, data))?;
        core.record(device_event("device_confirmed", &id, json!({})))?;
        record_run_queued(&mut core, "q", RunId(2), "U-2")?;
        let mut desk = DeviceDesk::open(&mut core, "p", Box::new(Answers(true)))?;
        let before = core.events_after(0).len();
        assert_eq!(desk.tick(&mut core, &Settings::default(), LATE)?, Verdict::Free);
        assert_eq!(core.events_after(0).len(), before);
        Ok(())
    }

    #[test]
    fn a_silent_device_is_lost_and_its_run_waits_again() -> R {
        let (_dir, mut core) = journal("lost")?;
        let mut desk = DeviceDesk::open(&mut core, "p", Box::new(Answers(false)))?;
        let settings = Settings::default();
        desk.tick(&mut core, &settings, 5)?;
        assert_eq!((vanished(&core), desk.mirror.list.runs().len()), (0, 0));
        desk.tick(&mut core, &settings, LATE)?;
        assert_eq!((vanished(&core), desk.mirror.list.runs().len()), (1, 1));
        assert!(desk.mirror.list.running_on("a").is_empty());
        Ok(())
    }

    #[test]
    fn a_busy_device_holds_a_queued_run_with_one_event() -> R {
        let (_dir, mut core) = journal("busy")?;
        record_run_queued(&mut core, "p", RunId(2), "U-2")?;
        let mut desk = DeviceDesk::open(&mut core, "p", Box::new(Answers(true)))?;
        let load = Load {
            used_memory_mib: 0,
            busy_cores: 4,
            sessions: 1,
        };
        desk.loads.insert("a".to_owned(), load);
        let settings = Settings::default();
        let first = desk.tick(&mut core, &settings, LATE)?;
        let second = desk.tick(&mut core, &settings, LATE + 10)?;
        assert_eq!([first, second], [Verdict::Waits(WaitReason::Busy); 2]);
        let events = core.events_after(0).iter().map(|r| r.event());
        let waits: Vec<_> = events
            .filter(|e| e.kind == "run_waits")
            .map(|e| e.unit.as_deref())
            .collect();
        assert_eq!(waits, [Some("U-2")]);
        Ok(())
    }

    #[test]
    fn a_device_with_no_free_place_is_busy_for_a_queued_run_and_holds_back_no_new_line() -> R {
        for placed in [false, true] {
            let (_dir, mut core) = journal(&format!("full-{placed}"))?;
            let id = DeviceId::new("a").map_err(|e| e.to_string())?;
            let data = json!({
                "os": "linux", "os_version": "1", "memory_mib": 8000, "cores": 1, "cpu_model": "m",
                "programs": {"git": "2"}, "env_version": "1", "projects": ["p"], "kind": "own",
            });
            core.record(device_event("device_added", &id, data))?;
            core.record(device_event("device_confirmed", &id, json!({})))?;
            record_run_queued(&mut core, "p", RunId(2), "U-2")?;
            let mut desk = DeviceDesk::open(&mut core, "p", Box::new(Answers(true)))?;
            if placed {
                desk = desk.with_placer(Placer::default());
            }
            let settings = Settings::default();
            assert_eq!(desk.tick(&mut core, &settings, LATE)?, Verdict::Free);
            assert!(desk.startable(&core, &settings, LATE)?.is_empty());
            let events = core.events_after(0).iter().map(|r| r.event());
            let waits: Vec<_> = events
                .filter(|e| e.kind == "run_waits")
                .map(|e| (e.unit.as_deref(), e.data.clone()))
                .collect();
            assert_eq!(
                waits,
                [(Some("U-2"), Some(json!({"reason": WaitReason::Busy.label()})))]
            );
            record_run_finished(&mut core, "p", RunId(1), "U-1", Some("a"), RunOutcome::Green)?;
            desk.tick(&mut core, &settings, LATE + 10)?;
            let ready = desk.startable(&core, &settings, LATE + 10)?;
            assert_eq!(ready, [(RunId(2), "U-2".to_owned())]);
        }
        Ok(())
    }

    /// A journal where run 1 is over and run 2 waits, on a 4-core device the other programs load with 8 cores.
    fn loaded_idle(tag: &str, load: Load) -> Result<(Core, DeviceDesk), Box<dyn std::error::Error>> {
        let (_dir, mut core) = journal(tag)?;
        record_run_finished(&mut core, "p", RunId(1), "U-1", Some("a"), RunOutcome::Green)?;
        record_run_queued(&mut core, "p", RunId(2), "U-2")?;
        let mut desk = DeviceDesk::open(&mut core, "p", Box::new(Answers(true)))?;
        desk.loads.insert("a".to_owned(), load);
        Ok((core, desk))
    }

    #[test]
    fn load_of_other_programs_does_not_hold_a_run_on_a_device_without_runs() -> R {
        let load = Load {
            busy_cores: 8,
            ..Load::default()
        };
        let (mut core, mut desk) = loaded_idle("idle-load", load)?;
        let settings = Settings::default();
        assert_eq!(desk.tick(&mut core, &settings, LATE)?, Verdict::Free);
        let ready = desk.startable(&core, &settings, LATE)?;
        assert_eq!(ready, [(RunId(2), "U-2".to_owned())]);
        Ok(())
    }

    #[test]
    fn the_same_load_holds_a_run_while_a_run_is_on_the_device() -> R {
        let (_dir, mut core) = journal("running-load")?;
        record_run_queued(&mut core, "p", RunId(2), "U-2")?;
        let mut desk = DeviceDesk::open(&mut core, "p", Box::new(Answers(true)))?;
        let load = Load {
            busy_cores: 8,
            ..Load::default()
        };
        desk.loads.insert("a".to_owned(), load);
        let settings = Settings::default();
        assert_eq!(desk.tick(&mut core, &settings, LATE)?, Verdict::Waits(WaitReason::Busy));
        assert!(desk.startable(&core, &settings, LATE)?.is_empty());
        Ok(())
    }

    #[test]
    fn a_device_below_the_memory_floor_waits_even_without_runs() -> R {
        let load = Load {
            used_memory_mib: 7489,
            busy_cores: 8,
            ..Load::default()
        };
        let (mut core, mut desk) = loaded_idle("idle-memory", load)?;
        let settings = Settings::default();
        assert_eq!(desk.tick(&mut core, &settings, LATE)?, Verdict::Waits(WaitReason::Busy));
        assert!(desk.startable(&core, &settings, LATE)?.is_empty());
        Ok(())
    }

    #[test]
    fn a_full_measured_load_holds_a_queued_run_until_the_next_measurement() -> R {
        let (_dir, mut core) = journal("measured")?;
        record_run_queued(&mut core, "p", RunId(2), "U-2")?;
        let full = Load {
            used_memory_mib: 8000,
            busy_cores: 4,
            sessions: 1,
        };
        let meter = Reports(vec![full, Load::default()].into_iter());
        let desk = DeviceDesk::open(&mut core, "p", Box::new(Answers(true)))?;
        let mut desk = desk.with_meter(Box::new(meter));
        let settings = Settings::default();
        let first = desk.tick(&mut core, &settings, LATE)?;
        let early = desk.tick(&mut core, &settings, LATE + 29)?;
        assert_eq!([first, early], [Verdict::Waits(WaitReason::Busy); 2]);
        assert_eq!(desk.tick(&mut core, &settings, LATE + 30)?, Verdict::Free);
        let events = core.events_after(0).iter();
        assert_eq!(events.filter(|r| r.event().kind == "run_waits").count(), 1);
        Ok(())
    }

    #[test]
    fn a_limiter_lets_a_run_start_on_a_device_whose_cores_are_busy() -> R {
        for limiter in [true, false] {
            let (_dir, mut core) = journal(&format!("limiter-{limiter}"))?;
            record_run_queued(&mut core, "p", RunId(2), "U-2")?;
            let placer = Placer::default();
            let desk = DeviceDesk::open(&mut core, "p", Box::new(Answers(true)))?;
            let mut desk = desk.with_limiter(limiter).with_placer(placer.clone());
            let busy_cores = 18;
            desk.loads.insert(
                "a".to_owned(),
                Load {
                    busy_cores,
                    ..Load::default()
                },
            );
            let verdict = desk.tick(&mut core, &Settings::default(), LATE)?;
            let ready = desk.startable(&core, &Settings::default(), LATE)?;
            let taken = placer.can_take("p", &Requirements::default());
            let (free, starts) = if limiter {
                (Verdict::Free, 1)
            } else {
                (Verdict::Waits(WaitReason::Busy), 0)
            };
            assert_eq!((verdict, ready.len(), taken), (free, starts, limiter));
        }
        Ok(())
    }

    #[test]
    fn a_limiter_keeps_the_memory_floor() -> R {
        let (_dir, mut core) = journal("limiter-floor")?;
        record_run_queued(&mut core, "p", RunId(2), "U-2")?;
        let used_memory_mib = 7489;
        let meter = Reports(
            vec![Load {
                used_memory_mib,
                ..Load::default()
            }]
            .into_iter(),
        );
        let desk = DeviceDesk::open(&mut core, "p", Box::new(Answers(true)))?;
        let mut desk = desk.with_limiter(true).with_meter(Box::new(meter));
        let below = desk.tick(&mut core, &Settings::default(), LATE)?;
        assert_eq!(below, Verdict::Waits(WaitReason::Busy));
        Ok(())
    }

    #[test]
    fn free_memory_below_the_floor_is_busy() -> R {
        let (_dir, mut core) = journal("floor")?;
        record_run_queued(&mut core, "p", RunId(2), "U-2")?;
        let used = |used_memory_mib| Load {
            used_memory_mib,
            ..Load::default()
        };
        let meter = Reports(vec![used(7489), used(7488)].into_iter());
        let desk = DeviceDesk::open(&mut core, "p", Box::new(Answers(true)))?;
        let mut desk = desk.with_meter(Box::new(meter));
        let settings = Settings::default();
        let below = desk.tick(&mut core, &settings, LATE)?;
        assert_eq!(below, Verdict::Waits(WaitReason::Busy));
        assert_eq!(desk.tick(&mut core, &settings, LATE + 30)?, Verdict::Free);
        Ok(())
    }

    /// Two ticks over a journal where device `a` vanished and answers again: the pool and the events after the loss.
    fn returned(tag: &str, check: Checks) -> Result<(Vec<String>, Vec<String>), Box<dyn std::error::Error>> {
        let (_dir, mut core) = journal(tag)?;
        let id = DeviceId::new("a").map_err(|e| e.to_string())?;
        core.record(device_event("device_vanished", &id, json!({})))?;
        let before = core.events_after(0).len();
        let desk = DeviceDesk::open(&mut core, "p", Box::new(Answers(true)))?;
        let mut desk = desk.with_recheck(Box::new(check));
        let settings = Settings::default();
        desk.tick(&mut core, &settings, LATE)?;
        desk.tick(&mut core, &settings, LATE + 30)?;
        let pool = desk.pool.pool.in_pool_ids().into_iter().map(str::to_owned).collect();
        let events = core.events_after(0).iter().skip(before);
        let kinds = events.map(|r| r.event().kind.clone());
        Ok((pool, kinds.filter(|kind| kind.starts_with("device_")).collect()))
    }

    #[test]
    fn a_vanished_device_that_passes_the_check_is_back_in_the_pool() -> R {
        let (pool, kinds) = returned("back", Checks(Ok(())))?;
        assert_eq!(pool, ["a"]);
        assert_eq!(kinds, ["device_added", "device_confirmed"]);
        Ok(())
    }

    #[test]
    fn a_vanished_device_that_fails_the_check_stays_out() -> R {
        let (pool, kinds) = returned("refused", Checks(Err("memory_overstated")))?;
        assert!(pool.is_empty());
        assert_eq!(kinds, ["device_rejected"]);
        Ok(())
    }

    /// Adds a confirmed device that admits `project`.
    fn join(core: &mut Core, name: &str, project: &str) -> R {
        let id = DeviceId::new(name).map_err(|e| e.to_string())?;
        let data = json!({
            "os": "linux", "os_version": "1", "memory_mib": 8000, "cores": 4, "cpu_model": "m",
            "programs": {"git": "2"}, "env_version": "1", "projects": [project], "kind": "own",
        });
        core.record(device_event("device_added", &id, data))?;
        core.record(device_event("device_confirmed", &id, json!({})))?;
        Ok(())
    }

    #[test]
    fn the_offer_is_published_with_the_running_counts_and_the_avoided_devices() -> R {
        let (_dir, mut core) = journal("offer")?;
        join(&mut core, "b", "p")?;
        record_run_queued(&mut core, "p", RunId(2), "U-2")?;
        let b = DeviceId::new("b").map_err(|e| e.to_string())?;
        core.record(device_event("run_returned", &b, json!({"run": 2})))?;
        let placer = Placer::default();
        let desk = DeviceDesk::open(&mut core, "p", Box::new(Answers(true)))?;
        let mut desk = desk.with_placer(placer.clone());
        assert_eq!(desk.tick(&mut core, &Settings::default(), LATE)?, Verdict::Free);
        assert_eq!(placer.pick("p", "U-2", &Requirements::default())?, "a");
        assert_eq!(placer.pick("p", "U-9", &Requirements::default())?, "b");
        Ok(())
    }

    #[test]
    fn no_fitting_device_holds_the_next_start_until_one_is_free() -> R {
        let (_dir, mut core) = journal("unfit")?;
        let below_floor = Load {
            used_memory_mib: 7489,
            ..Load::default()
        };
        let meter = Reports(vec![below_floor, Load::default()].into_iter());
        let desk = DeviceDesk::open(&mut core, "p", Box::new(Answers(true)))?;
        let mut desk = desk.with_meter(Box::new(meter)).with_placer(Placer::default());
        let settings = Settings::default();
        let before = core.events_after(0).len();
        let held = desk.tick(&mut core, &settings, LATE)?;
        assert_eq!(held, Verdict::Waits(WaitReason::Busy));
        assert_eq!(core.events_after(0).len(), before + 1);
        assert_eq!(desk.tick(&mut core, &settings, LATE + 30)?, Verdict::Free);
        Ok(())
    }

    #[test]
    fn without_an_admitting_device_only_a_desk_with_a_placer_holds_the_start() -> R {
        let path_dir = TestDir::new("devdesk-none")?;
        let path = path_dir.join("test.jsonl");
        let mut core = Core::open(&path)?;
        join(&mut core, "c", "other")?;
        let settings = Settings::default();
        let before = core.events_after(0).len();
        let mut plain = DeviceDesk::open(&mut core, "p", Box::new(Answers(true)))?;
        assert_eq!(plain.tick(&mut core, &settings, LATE)?, Verdict::Free);
        let mut placing = plain.with_placer(Placer::default());
        let held = placing.tick(&mut core, &settings, LATE + 10)?;
        assert_eq!(held, Verdict::Waits(WaitReason::NoDevice));
        assert_eq!(core.events_after(0).len(), before + 1);
        Ok(())
    }

    fn run_waits(core: &Core) -> Vec<Option<String>> {
        let events = core.events_after(0).iter();
        let waits = events.filter(|r| r.event().kind == "run_waits");
        waits
            .map(|r| r.event().data.as_ref()?["reason"].as_str().map(String::from))
            .collect()
    }

    #[test]
    fn a_line_with_no_admitting_device_journals_its_wait_once_per_stretch() -> R {
        let path_dir = TestDir::new("devdesk-wait")?;
        let path = path_dir.join("test.jsonl");
        let mut core = Core::open(&path)?;
        let settings = Settings::default();
        let desk = DeviceDesk::open(&mut core, "p", Box::new(Answers(true)))?;
        let mut desk = desk.with_placer(Placer::default());
        let reason = Some(WaitReason::NoDevice.label().to_string());
        let first = desk.tick(&mut core, &settings, LATE)?;
        assert_eq!(first, Verdict::Waits(WaitReason::NoDevice));
        assert_eq!(run_waits(&core), vec![reason.clone()]);
        desk.tick(&mut core, &settings, LATE + 1)?;
        assert_eq!(run_waits(&core), vec![reason.clone()]);
        join(&mut core, "b", "p")?;
        assert_eq!(desk.tick(&mut core, &settings, LATE + 2)?, Verdict::Free);
        let b = DeviceId::new("b").map_err(|e| e.to_string())?;
        core.record(device_event("device_vanished", &b, json!({})))?;
        desk.tick(&mut core, &settings, LATE + 3)?;
        assert_eq!(run_waits(&core), vec![reason.clone(), reason]);
        Ok(())
    }

    /// Its check is a job that says what the test sends.
    struct Held(Option<std::sync::mpsc::Receiver<Option<Result<serde_json::Value, String>>>>);

    impl Recheck for Held {
        fn recheck(&mut self, _card: &DeviceCard) -> Option<Result<serde_json::Value, String>> {
            None
        }

        fn job(&mut self, _card: &DeviceCard) -> Option<crate::devreturn::RecheckJob> {
            let wait = self.0.take()?;
            Some(Box::new(move || wait.recv().unwrap_or(None)))
        }
    }

    #[test]
    fn nothing_is_journaled_or_asked_while_a_card_may_still_come() -> R {
        let data = json!({
            "os": "linux", "os_version": "1", "memory_mib": 8000, "cores": 4, "cpu_model": "m",
            "programs": {"git": "2"}, "env_version": "1", "projects": ["p"], "kind": "own",
        });
        let cases = [
            ("passed", true, "device_vanished", Some(Ok(data.clone()))),
            (
                "refused",
                true,
                "device_vanished",
                Some(Err("memory_overstated".to_owned())),
            ),
            ("no-answer", true, "device_vanished", None),
            ("silent", false, "device_vanished", None),
            ("reconnected", true, "device_reconnected", None),
        ];
        for (tag, answers, last, outcome) in cases {
            let path_dir = TestDir::new(&format!("devdesk-cards-{tag}"))?;
            let path = path_dir.join("test.jsonl");
            let mut core = Core::open(&path)?;
            let id = DeviceId::new("a").map_err(|e| e.to_string())?;
            core.record(device_event("device_added", &id, data.clone()))?;
            core.record(device_event("device_confirmed", &id, json!({})))?;
            if last == "device_reconnected" {
                core.record(device_event("device_retired", &id, json!({})))?;
            }
            core.record(device_event(last, &id, json!({})))?;
            let windows = Requirements {
                os: Some(kapel_runs::run::Os::Windows),
                ..Requirements::default()
            };
            record_run_queued_with(&mut core, "p", RunId(2), "U-2", RunKind::HoldsOtherWork, &windows)?;
            let desk = DeviceDesk::open(&mut core, "p", Box::new(Answers(answers)))?;
            let (release, wait) = std::sync::mpsc::channel();
            let mut desk = desk
                .with_recheck(Box::new(Held(Some(wait))))
                .with_placer(Placer::default());
            let settings = Settings::default();
            if answers && last == "device_vanished" {
                let before = core.events_after(0).len();
                for now in [LATE, LATE + 1] {
                    desk.tick(&mut core, &settings, now)?;
                }
                assert_eq!(core.events_after(0).len(), before, "{tag}");
                assert!(desk.inbox.open_items().is_empty(), "{tag}");
                release.send(outcome)?;
            }
            let started = std::time::Instant::now();
            while run_waits(&core).is_empty() && started.elapsed().as_secs() < 10 {
                desk.tick(&mut core, &settings, LATE + 2)?;
                std::thread::yield_now();
            }
            assert!(!run_waits(&core).is_empty(), "{tag}");
            assert_eq!(desk.inbox.open_items().len(), 1, "{tag}");
        }
        Ok(())
    }

    #[test]
    fn only_a_good_measurement_of_a_pooled_device_is_shared() -> R {
        let (_dir, mut core) = journal("shared")?;
        join(&mut core, "b", "p")?;
        let good = Load {
            used_memory_mib: 100,
            ..Load::default()
        };
        let meter = Reports(vec![good].into_iter());
        let desk = DeviceDesk::open(&mut core, "p", Box::new(Answers(true)))?;
        let mut desk = desk.with_meter(Box::new(meter));
        let shared = desk.measured_loads();
        let settings = Settings::default();
        desk.tick(&mut core, &settings, LATE)?;
        assert_eq!(shared.snapshot(), BTreeMap::from([("a".to_owned(), good)]));
        assert!(desk.loads.contains_key("b"));
        let a = DeviceId::new("a").map_err(|e| e.to_string())?;
        core.record(device_event("device_retired", &a, json!({})))?;
        desk.tick(&mut core, &settings, LATE + 10)?;
        assert!(shared.snapshot().is_empty());
        Ok(())
    }

    #[test]
    fn a_restart_gives_the_same_pool_and_list() -> R {
        let (_dir, mut core) = journal("restart")?;
        record_run_queued(&mut core, "p", RunId(2), "U-2")?;
        let shape = |d: DeviceDesk| {
            let runs = (d.mirror.list.runs().to_vec(), d.mirror.list.running_on("a"));
            (d.pool.views(&BTreeMap::new()), runs)
        };
        let first = shape(DeviceDesk::open(&mut core, "p", Box::new(Answers(true)))?);
        let again = shape(DeviceDesk::open(&mut core, "p", Box::new(Answers(true)))?);
        assert_eq!((first.0.len(), first.1.0.len()), (1, 1));
        assert_eq!(first, again);
        Ok(())
    }
}
