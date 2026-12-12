//! The running merges of one project, in queue order: the first one is next to move main (R-074, R-041).

use std::collections::{BTreeMap, HashSet, VecDeque};
use std::hash::{DefaultHasher, Hash, Hasher};
use std::num::NonZero;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, OnceLock};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

use kapel_core::core::{Core, CoreError};
use kapel_env::declared::Value as Setting;
use kapel_journal::Recorded;
use kapel_merge::growth::Kind;
use kapel_merge::trailers::lines;
use kapel_metrics::settings::Settings;
use kapel_model::RunOutcome;
use kapel_plan::ChangeKind;
use kapel_project::projectfolders::project_folders;
use kapel_runs::run::RunId;
use kapel_wire::buildloop::Signal;
use kapel_wire::declaredvalue::effective_settings;
use kapel_wire::fullrun::fold;
use kapel_wire::inbox::{record_item, record_withdrawal, waiting_from_events};
use kapel_wire::mergerun::{finish_move, still_stops_move};
use kapel_wire::mergewindow::window_size;
use kapel_wire::settingslog::settings_from_events;
use kapel_word::{InboxItem, InboxKind};
use serde_json::{Value, json};

use crate::feed::{FeedParts, program_event, steps_of_change, write};
use crate::gaterun;
use crate::localos::local_os;
use crate::mergejob::{Checked, MergeAsk, Ran, Settled, retries, settle_on, spawn_merge_flagged};
use crate::placer::Placer;
use crate::poolcores::free_cores;
use crate::queued::next_queued;
use crate::quiet::Quiet;
use crate::remoteclone::{RemoteRepo, core_git};
use crate::remotefollow::{Follow, follow_main};
use crate::retryfit::place_fit;
use crate::retryplace::device_name;
use crate::runneeds::{needs_of, on_local_os};
use crate::suite::Suites;
use crate::touched;

/// One running merge.
pub(crate) struct Running {
    pub(crate) unit: String,
    pub(crate) thread: JoinHandle<Ran>,
    /// Set by the thread when the limiter is busy; gone once the wait is journaled.
    waited: Option<Arc<AtomicBool>>,
    /// The merge commit the next one starts on, as in [`MergeAsk::prepared`].
    prepared: Arc<OnceLock<Option<String>>>,
    /// The entry of its gate in the run list (R-065).
    run: Option<RunId>,
}

impl Running {
    #[cfg(all(test, target_os = "linux"))]
    pub(crate) fn new(unit: String, thread: JoinHandle<Ran>) -> Self {
        Self {
            unit,
            thread,
            waited: None,
            prepared: Arc::default(),
            run: None,
        }
    }
}

/// The merges in flight, the first one next to move the main branch.
#[derive(Default)]
pub(crate) struct MergeStack {
    pub(crate) running: VecDeque<Running>,
    /// The devices a further try of a merge gate may run on (R-064).
    pub(crate) fleet: BTreeMap<String, Arc<RemoteRepo>>,
    /// The device pool capacity a further try is placed by (R-067).
    pub(crate) capacity: Option<Placer>,
    /// Whether the merge gate runs left open by the previous process are ended.
    swept: bool,
    /// Whether the device folder was brought to main once since the start.
    swept_device: bool,
    /// The units held for the checkout of main, each with the files that stopped its move; no
    /// merge starts while there is one (R-041).
    dirty: BTreeMap<String, Vec<String>>,
    /// The files that stopped the move the owner's notice waits for, also one from before a restart.
    notice: Option<Vec<String>>,
    /// The tracked files of the device folder of an ssh primary folder that stop main from following;
    /// no merge starts while there are any (R-142).
    pub(crate) device_dirty: Option<Vec<String>>,
    /// When the device folder was last asked.
    pub(crate) device_at: Option<Instant>,
    /// Whether the error of asking the held device folder was printed already.
    device_failed: bool,
    /// When the pick of the next merge last found nothing to start (R-010).
    quiet: Quiet,
    /// How often `fill` ran, for the tests.
    #[cfg(test)]
    fills: u32,
}

/// The longest a quiet stack goes without picking, for what the journal does not show (free cores).
const PICK_CAP: Duration = Duration::from_secs(10);

/// How long a device folder held for edits waits before it is asked again.
const RECHECK: Duration = Duration::from_secs(30);

/// How many files the owner's notice names before it only counts the rest.
const NAMED: usize = 3;

impl MergeStack {
    pub(crate) fn resting(&self) -> bool {
        self.swept
            && self.swept_device
            && self.running.is_empty()
            && self.dirty.is_empty()
            && self.notice.is_none()
            && self.device_dirty.is_none()
    }

    /// Settles the first merge when it is finished; one that does not move main drops all on top of
    /// it without a record. Merges start only in a call that settled nothing: until the loop has the
    /// signals of a settled merge, its unit still looks queued (R-041).
    pub(crate) fn step(&mut self, core: &mut Core, parts: &FeedParts, held: &mut HashSet<String>) -> Vec<Signal> {
        if !self.swept {
            // Before any notice about the checkout is made or read (R-118).
            finish_left_move(core, parts);
            self.notice = left_notice(core, parts);
            self.swept = noted(gaterun::end_left_merges(core, &parts.project.name)).is_some();
        }
        crate::dirtyanswer::carry_out(core, parts, &self.fleet);
        crate::lockstale::turn(core, parts, &self.fleet);
        self.release(core, parts, held);
        let asked = self.device_at.is_none_or(|at| at.elapsed() >= RECHECK);
        if !self.swept_device || (self.device_dirty.is_some() && asked) {
            self.swept_device = true;
            self.follow_device(core, parts);
        }
        // Asked before the flags are read: a finished thread has set its flag, if it ever does.
        let finished = self.running.front().is_some_and(|run| run.thread.is_finished());
        for run in &mut self.running {
            let busy = |waited: &mut Arc<AtomicBool>| waited.load(Ordering::Acquire);
            if run.waited.take_if(busy).is_some() {
                let data = json!({"reason": "limiter busy", "gate": "merge"});
                note(core, parts, "run_waits", &run.unit, data);
            }
        }
        let Some(first) = finished.then(|| self.running.pop_front()).flatten() else {
            self.fill_when_due(core, parts, held);
            return Vec::new();
        };
        let ran = first.thread.join().map_err(|_| "the merge thread panicked".to_owned());
        let outcome = match ran.as_ref().map(|ran| &ran.result) {
            Ok(Ok(Checked::Merged { gate, .. })) => gate.outcome(),
            _ => RunOutcome::NoResult,
        };
        end_run(core, parts, first.run, outcome);
        let settled = ran.map_or_else(Settled::Held, |ran| {
            let needs = on_local_os(needs_of(&parts.plan, &first.unit));
            settle_on(core, ran, &self.fleet, self.capacity.as_ref(), &needs)
        });
        let moved = matches!(&settled, Settled::Signals(signals)
            if signals.iter().any(|signal| matches!(signal, Signal::Merged { .. })));
        if moved {
            self.withdraw(core, parts);
            self.follow_device(core, parts);
        } else {
            for dropped in self.running.drain(..) {
                end_run(core, parts, dropped.run, RunOutcome::NoResult);
            }
        }
        match settled {
            Settled::Signals(signals) => return signals,
            Settled::Retry(why) => eprintln!("kapel: the merge of unit {:?} runs again: {why}", first.unit),
            Settled::Held(why) => {
                note(core, parts, "merge_blocked", &first.unit, json!({"reason": why}));
                held.insert(first.unit);
            }
            Settled::Dirty(why, files) => {
                let data = json!({"reason": why, "files": &files});
                note(core, parts, "merge_blocked", &first.unit, data);
                held.insert(first.unit.clone());
                tell(core, &parts.project.name, &files);
                self.notice = Some(files.clone());
                self.dirty.insert(first.unit, files);
            }
            // The picker leaves it out until it enters the queue again (R-134).
            Settled::Left => {}
        }
        Vec::new()
    }

    /// Lets the units held for the checkout of main merge again once it stops no move.
    fn release(&mut self, core: &mut Core, parts: &FeedParts, held: &mut HashSet<String>) {
        if self.dirty.is_empty() && self.notice.is_none() {
            return;
        }
        let mut files: Vec<String> = self.dirty.values().flatten().cloned().collect();
        if files.is_empty() {
            files = self.notice.clone().unwrap_or_default();
        }
        match still_stops_move(&parts.repo, &parts.project.main_branch, &files) {
            // A rollback shares the notice and may have taken it back.
            Ok(true) => tell(core, &parts.project.name, &files),
            Ok(false) => {
                // Only a hold on units ends here; a notice left from before a restart may be the device folder's.
                let units = std::mem::take(&mut self.dirty);
                if !units.is_empty() {
                    note(core, parts, "checkout_clean", "", json!({}));
                }
                for unit in units.into_keys() {
                    held.remove(&unit);
                }
                self.withdraw(core, parts);
            }
            Err(error) => eprintln!("kapel: the checkout of main cannot be asked: {error}"),
        }
    }

    /// Brings main of the device folder of an ssh primary folder to the tip of the core; an edit there
    /// holds the merges like one in the checkout of main, anything else does not (R-142, R-041).
    fn follow_device(&mut self, core: &mut Core, parts: &FeedParts) {
        let name = &parts.project.name;
        let primary = project_folders(name, core.events_after(0)).map(|folders| folders.primary);
        let Some((remote, primary)) = primary.and_then(|primary| Some((self.fleet.get(&primary.device)?, primary)))
        else {
            return;
        };
        let main = &parts.project.main_branch;
        let tip = core_git(&parts.repo, &["rev-parse", &format!("refs/heads/{main}")]);
        let tip = tip.map(|tip| String::from_utf8_lossy(&tip).trim().to_owned());
        let followed = tip.and_then(|tip| follow_main(remote, &parts.repo, &primary.folder, main, &tip));
        self.device_at = Some(Instant::now());
        match followed {
            Ok(Follow::Dirty(files)) => {
                self.device_failed = false;
                if self.device_dirty.is_none() {
                    let data = json!({"reason": "the device folder is not clean", "files": &files});
                    note(core, parts, "merge_blocked", "", data);
                }
                tell(core, name, &files);
                self.device_dirty = Some(files);
                return;
            }
            Ok(Follow::Diverged) => eprintln!("kapel: main of the device folder is not behind the core's main"),
            Ok(Follow::Moved | Follow::Same) => {}
            // A folder held for edits stays held until it is asked successfully.
            Err(error) if self.device_dirty.is_some() => {
                if !std::mem::replace(&mut self.device_failed, true) {
                    eprintln!("kapel: the device folder cannot be asked: {error}");
                }
                return;
            }
            Err(error) => return eprintln!("kapel: main of the device folder cannot follow: {error}"),
        }
        if self.device_dirty.take().is_some() {
            note(core, parts, "checkout_clean", "", json!({}));
            withdraw_notice(core, name);
        }
    }

    /// Takes the owner's notice back, unless none waits.
    fn withdraw(&mut self, core: &mut Core, parts: &FeedParts) {
        if self.notice.take().is_some() {
            withdraw_notice(core, &parts.project.name);
        }
    }

    /// Runs `fill` unless it found nothing to start and neither the journal, the tip of main nor the
    /// held units moved since (R-010); a running merge keeps it due, its commit is no journal event.
    fn fill_when_due(&mut self, core: &mut Core, parts: &FeedParts, held: &HashSet<String>) {
        let tip = core_git(
            &parts.repo,
            &["rev-parse", &format!("refs/heads/{}", parts.project.main_branch)],
        );
        let mut key = DefaultHasher::new();
        tip.ok().hash(&mut key);
        let key = held.iter().fold(key.finish(), |key, unit| {
            let mut one = DefaultHasher::new();
            unit.hash(&mut one);
            key ^ one.finish()
        });
        if !self.running.is_empty() || self.quiet.due(core, key, PICK_CAP) {
            self.fill(core, parts, held);
            if self.running.is_empty() {
                self.quiet.done(core, key);
            } else {
                self.quiet.reset();
            }
        }
    }

    /// Starts queued units while the check window has room, each on top of the prepared commit of
    /// the one before it; none while a red is open (R-074).
    fn fill(&mut self, core: &mut Core, parts: &FeedParts, held: &HashSet<String>) {
        #[cfg(test)]
        {
            self.fills += 1;
        }
        let name = &parts.project.name;
        if !self.dirty.is_empty() || self.device_dirty.is_some() || fold(core, name).open_red.is_some() {
            return;
        }
        let events = core.events_after(0);
        let settings = settings_from_events(events, name).unwrap_or_default();
        let local = std::thread::available_parallelism().map_or(1, NonZero::get);
        let free = free_cores(self.capacity.as_ref(), u32::try_from(local).unwrap_or(u32::MAX));
        let window = window_size(events, name, &settings, free);
        let mut taken = held.clone();
        taken.extend(self.running.iter().map(|run| run.unit.clone()));
        while self.running.len() < window as usize {
            let below = self.running.back().map(|run| run.prepared.get().cloned().flatten());
            // The merge below has no commit to stack on, or not yet.
            if matches!(below, Some(None)) {
                return;
            }
            let events = core.events_after(0);
            let Some((unit, change)) = next_queued(&parts.plan, events, name, &taken) else {
                return;
            };
            taken.insert(unit.clone());
            let tries = retries(events, name, &unit);
            let needs = on_local_os(needs_of(&parts.plan, &unit));
            let place = place_fit(&self.fleet, local_os(), tries, self.capacity.as_ref(), &needs);
            let device = device_name(place.as_deref()).to_owned();
            let mut running = start(parts, events, (unit, change), below.flatten(), (place, &self.fleet));
            running.run = noted(gaterun::begin_merge(core, name, &running.unit, &device));
            self.running.push_back(running);
        }
    }
}

pub(crate) fn notice_id(project: &str) -> String {
    format!("dirty-main-{project}")
}

fn is_waiting(core: &Core, id: &str) -> bool {
    let waiting = waiting_from_events(core.events_after(0));
    waiting.iter().any(|item| item.id == id)
}

/// Tells the owner that `files` hold the merges, once they have held them longer than
/// `dirty_checkout_notice_minutes`, unless such a notice already waits (R-041).
pub(crate) fn tell(core: &mut Core, name: &str, files: &[String]) {
    tell_at(core, name, files, crate::silent::now_ms());
}

/// Whether a hold that began at `start` ms has lasted longer than `limit` ms at `now` ms.
fn held_longer(start: u64, now: u64, limit: u64) -> bool {
    now.saturating_sub(start) > limit
}

/// The recorded time of the first blocked merge with files since the latest merge of main or clean
/// state; none once the owner chose to leave the files (the hold goes on, the notice is not raised).
fn hold_start(events: &[Recorded], name: &str) -> Option<u64> {
    let (mut start, mut left) = (None, false);
    let mut failed = Vec::new();
    for recorded in events.iter().rev() {
        let event = recorded.event();
        if event.project != name {
            continue;
        }
        let files = event.data.as_ref().is_some_and(|data| data["files"].is_array());
        match event.kind.as_str() {
            "main_move_failed" => failed.push(event.data.as_ref().map(|data| data["new"].clone())),
            // A move that failed later is no merge of main: the hold goes on.
            "main_move_started" if failed.contains(&event.data.as_ref().map(|data| data["new"].clone())) => {}
            "main_move_started" | "checkout_clean" => break,
            "merge_blocked" if files => start = Some(recorded.at_ms()),
            crate::dirtyanswer::HANDLED => {
                left |= event
                    .data
                    .as_ref()
                    .is_some_and(|data| matches!(data["result"].as_str(), Some("left" | "kept")))
            }
            _ => {}
        }
    }
    start.filter(|_| !left)
}

pub(crate) fn tell_at(core: &mut Core, name: &str, files: &[String], now: u64) {
    if is_waiting(core, &notice_id(name)) || is_waiting(core, &crate::dirtyanswer::confirm_id(name)) {
        return;
    }
    let events = core.events_after(0);
    let setting = "dirty_checkout_notice_minutes";
    let minutes = settings_from_events(events, name)
        .ok()
        .and_then(|settings| settings.get(setting))
        .or_else(|| Settings::default_of(setting))
        .unwrap_or_default();
    let limit = minutes.saturating_mul(60_000);
    if !hold_start(events, name).is_some_and(|start| held_longer(start, now, limit)) {
        return;
    }
    let mut named = files[..files.len().min(NAMED)].join(", ");
    if files.len() > NAMED {
        named += &format!(" and {} more", files.len() - NAMED);
    }
    raise(
        core,
        name,
        &format!("Merges wait: the main checkout has uncommitted changes in {named}"),
    );
}

/// Puts the owner's notice about the checkout of main into the inbox under `title`.
pub(crate) fn raise(core: &mut Core, name: &str, title: &str) {
    match InboxItem::new(&notice_id(name), name, InboxKind::CenterQuestion, title, name) {
        Ok(mut item) => {
            item.options = ["Commit them", "Discard them", "Leave them, I will handle it"]
                .map(String::from)
                .to_vec();
            let _ = noted(record_item(core, &item));
        }
        Err(error) => eprintln!("kapel: cannot tell the owner about the checkout of main: {error}"),
    }
}

/// Takes the notice of [`tell`] back, if it waits.
pub(crate) fn withdraw_notice(core: &mut Core, name: &str) {
    for id in [notice_id(name), crate::dirtyanswer::confirm_id(name)] {
        if is_waiting(core, &id) {
            let reason = "the checkout of main stops no merge any more";
            noted(record_withdrawal(core, name, &id, reason));
        }
    }
}

/// Finishes the latest journaled move of main that stopped before its checkout followed (R-118).
fn finish_left_move(core: &Core, parts: &FeedParts) {
    let name = &parts.project.name;
    let mut events = core.events_after(0).iter().rev().map(Recorded::event);
    let started = events.find(|e| e.project == *name && e.kind == "main_move_started");
    let Some(data) = started.and_then(|e| e.data.as_ref()) else {
        return;
    };
    let (Some(old), Some(new)) = (data["old"].as_str(), data["new"].as_str()) else {
        return;
    };
    if let Err(error) = finish_move(&parts.repo, &parts.project.main_branch, old, new) {
        eprintln!("kapel: the left move of main cannot be finished: {error}");
    }
}

/// The files of the notice that waits since before a restart: those of the last move it stopped.
fn left_notice(core: &Core, parts: &FeedParts) -> Option<Vec<String>> {
    let name = &parts.project.name;
    if !is_waiting(core, &notice_id(name)) && !is_waiting(core, &crate::dirtyanswer::confirm_id(name)) {
        return None;
    }
    let events = core.events_after(0).iter().rev().map(Recorded::event);
    let mut blocked = events.filter(|e| e.project == *name && e.kind == "merge_blocked");
    let files = blocked.find_map(|e| e.data.as_ref()?["files"].as_array());
    let files = files.into_iter().flatten().filter_map(Value::as_str);
    Some(files.map(str::to_owned).collect())
}

/// Starts the merge of `unit` on top of `base`, or without one on the main branch; its gate runs
/// on `place`, or on this device without one.
fn start(
    parts: &FeedParts,
    events: &[Recorded],
    (unit, change): (String, String),
    base: Option<String>,
    (place, fleet): (Option<Arc<RemoteRepo>>, &BTreeMap<String, Arc<RemoteRepo>>),
) -> Running {
    static NEXT: AtomicU64 = AtomicU64::new(0);
    let number = NEXT.fetch_add(1, Ordering::Relaxed);
    let prepared = Arc::<OnceLock<Option<String>>>::default();
    let changed = touched_by(parts, base.as_deref(), &change);
    let ask = MergeAsk {
        project: parts.project.name.clone(),
        repo: parts.repo.clone(),
        folder: parts
            .units
            .join(format!("merge-{unit}-{}-{number}", std::process::id())),
        main_branch: parts.project.main_branch.clone(),
        env_version: parts.project.env_version.clone(),
        unit: unit.clone(),
        change,
        code_map: parts.project.code_map.as_ref().map(PathBuf::from),
        base,
        prepared: Arc::clone(&prepared),
        suites: Suites::of(&parts.project, events),
        trailers: trailers_of(parts, events, &unit),
        from_journal: crate::gatejob::quarantined(events, &parts.project.name),
    };
    let waited = Arc::new(AtomicBool::new(false));
    let steps = steps_of_change(parts, &unit, events, changed.as_deref());
    let version = crate::wire_guard::package_version(&parts.project.name, &unit, events);
    let flag = Arc::clone(&waited);
    let thread = spawn_merge_flagged(ask, steps, parts.limiter.clone(), version, flag, (place, fleet.clone()));
    Running {
        unit,
        thread,
        waited: Some(waited),
        prepared,
        run: None,
    }
}

/// The trailer lines of the merge commit of `unit` when the effective setting `commit_trailers`
/// is on; `None` when it is off or the project has no system (R-151).
fn trailers_of(parts: &FeedParts, events: &[Recorded], unit: &str) -> Option<String> {
    let settings = effective_settings(events, &parts.project.name).ok()?;
    let on = settings.iter().any(|e| {
        e.setting.declaration.name == "commit_trailers"
            && matches!(&e.setting.current, Setting::Text(text) if text == "on")
    });
    let entry = parts.plan.units.iter().find(|u| u.id == unit).filter(|_| on)?;
    let parents = parts
        .plan
        .items
        .iter()
        .find(|i| i.id == entry.item)
        .map(|i| i.parent.as_slice());
    let kind = match entry.kind {
        Some(ChangeKind::Feature) => Kind::Feature,
        Some(ChangeKind::Breaking) => Kind::Breaking,
        _ => Kind::Fix,
    };
    Some(lines(unit, &entry.item, parents.unwrap_or_default(), Some(kind)))
}

/// The paths `change` touches since it left `base`, or without one the main branch; `None` when
/// they cannot be told.
fn touched_by(parts: &FeedParts, base: Option<&str>, change: &str) -> Option<Vec<String>> {
    let main = || format!("refs/heads/{}", parts.project.main_branch);
    let start = base.map_or_else(main, str::to_owned);
    let args = ["merge-base", "--end-of-options", &start, change];
    let fork = String::from_utf8(core_git(&parts.repo, &args).ok()?).ok()?;
    touched::changed(&parts.repo, fork.trim(), change)
}

/// Ends the run list entry of a merge that is settled or dropped.
fn end_run(core: &mut Core, parts: &FeedParts, run: Option<RunId>, outcome: RunOutcome) {
    if let Some(run) = run {
        noted(gaterun::end(core, &parts.project.name, run, outcome));
    }
}

/// A failed write is only printed, the fault stays set in the core (R-041).
fn noted<T>(written: Result<T, CoreError>) -> Option<T> {
    let print = |error: &CoreError| eprintln!("kapel: an event is not recorded: {error}");
    written.inspect_err(print).ok()
}

fn note(core: &mut Core, parts: &FeedParts, kind: &str, unit: &str, data: Value) {
    write(core, program_event(parts, kind, unit, data));
}

#[cfg(all(test, target_os = "linux"))]
mod tests {
    use super::*;
    use crate::host::Host;
    use crate::mergejob::tests::Temp;
    use crate::runmirror::RunMirror;
    use kapel_env::change::Actor;
    use kapel_env::class::{Class, Element, ElementKind, Topic};
    use kapel_env::package::{Package, Version};
    use kapel_journal::Who;
    use kapel_journal::state::STATUS_KIND;
    use kapel_model::{Role, UnitStatus};
    use kapel_runs::run::Os as RunOs;
    use kapel_system::{record::Author, system::System};
    use kapel_wire::mergeapply::{apply_merge, apply_merge_failure};
    use kapel_wire::systemword::{Asked, create_system};
    use std::collections::HashMap;
    use std::error::Error;
    use std::time::{Duration, Instant};

    #[test]
    fn an_edit_in_the_checkout_of_main_holds_merges_until_it_is_undone() -> Result<(), Box<dyn Error>> {
        let temp = Temp::forked("stack-dirty", "unit.rs")?;
        let project = r#"
            name = "demo"
            plan = "plan.toml"
            requirements = "requirements.md"
            main_branch = "main"
            units_folder = "units"
            required_systems = ["linux"]
            env_version = "1"
            gate = [{ name = "a", run = "true", timeout = 60 }]
            roles.executor = { model = "model-a", effort = "medium" }
            roles.reviewer = { model = "model-b", effort = "high" }
        "#;
        let plan =
            "wave = 1\n[[unit]]\nid = \"U-1\"\nitem = \"P-1\"\ntitle = \"t\"\nfiles = []\nsize = 1\nwhat = \"w\"";
        let parts = FeedParts {
            repo: temp.0.join("repo"),
            units: temp.0.join("units"),
            project: kapel_project::localproject::parse_project(project)?,
            plan: kapel_plan::parse_plan(plan).map_err(|error| format!("{error:?}"))?,
            host: Arc::new(Host::new()?),
            limiter: toml::from_str("")?,
            assumed: None,
        };
        let mut core = Core::open(&temp.0.join("journal.jsonl"))?;
        let handed = json!({"commit": temp.git(&["rev-parse", "unit/U-1"])?});
        write(&mut core, program_event(&parts, "result_handed_in", "U-1", handed));
        let entered = json!({"status": UnitStatus::InMergeQueue});
        write(&mut core, program_event(&parts, STATUS_KIND, "U-1", entered));
        std::fs::write(parts.repo.join("shared"), "owner edit")?;
        let (mut stack, mut held) = (MergeStack::default(), HashSet::new());
        let deadline = Instant::now() + Duration::from_secs(60);
        while held.is_empty() && Instant::now() < deadline {
            assert!(stack.step(&mut core, &parts, &mut held).is_empty());
            std::thread::sleep(Duration::from_millis(10));
        }
        let mut events = core.events_after(0).iter().map(Recorded::event);
        let blocked = events.find(|e| e.kind == "merge_blocked").and_then(|e| e.data.clone());
        let blocked = blocked.ok_or("no merge_blocked")?;
        assert_eq!(blocked["files"], json!(["shared"]));
        assert!(blocked["reason"].as_str().is_some_and(|why| why.contains("not clean")));
        // Even a unit that is not held does not start.
        stack.step(&mut core, &parts, &mut HashSet::new());
        assert!(stack.running.is_empty() && held.contains("U-1"));
        // A restart: the unit is tried and refused again, and the notice stays the only one.
        (stack, held) = (MergeStack::default(), HashSet::new());
        while held.is_empty() && Instant::now() < deadline {
            stack.step(&mut core, &parts, &mut held);
            std::thread::sleep(Duration::from_millis(10));
        }
        let events = core.events_after(0).iter().map(Recorded::event);
        let kinds: Vec<_> = events.map(|e| e.kind.as_str()).collect();
        assert_eq!(kinds.iter().filter(|kind| **kind == "merge_blocked").count(), 2);
        // The hold is young: nothing is raised until it is longer than the setting.
        assert_eq!(kinds.iter().filter(|kind| **kind == "inbox_item_added").count(), 0);
        let late = crate::silent::now_ms() + 16 * 60_000;
        tell_at(&mut core, "demo", &["shared".to_owned()], late);
        let waiting = waiting_from_events(core.events_after(0));
        assert_eq!(waiting[0].id, "dirty-main-demo");
        let title = "Merges wait: the main checkout has uncommitted changes in shared";
        assert_eq!(waiting[0].title, title);
        // Another restart: the notice left by the earlier process goes once the checkout is clean.
        (stack, held) = (MergeStack::default(), HashSet::new());
        temp.git(&["checkout", "-q", "shared"])?;
        stack.step(&mut core, &parts, &mut held);
        assert!(waiting_from_events(core.events_after(0)).is_empty());
        let mut signals = Vec::new();
        while signals.is_empty() && Instant::now() < deadline {
            signals = stack.step(&mut core, &parts, &mut held);
            std::thread::sleep(Duration::from_millis(10));
        }
        assert!(matches!(signals[..], [Signal::Merged { .. }]) && held.is_empty());
        Ok(())
    }

    #[test]
    fn a_quiet_stack_picks_again_only_after_an_event_a_moved_tip_or_a_changed_held_set() -> Result<(), Box<dyn Error>> {
        let temp = Temp::forked("stack-quiet", "unit.rs")?;
        let project = "name = \"demo\"\nplan = \"plan.toml\"\nrequirements = \"requirements.md\"\nmain_branch = \"main\"\n\
            units_folder = \"units\"\nrequired_systems = [\"linux\"]\nenv_version = \"1\"\n\
            roles.executor = { model = \"a\", effort = \"medium\" }\nroles.reviewer = { model = \"b\", effort = \"high\" }";
        let parts = FeedParts {
            repo: temp.0.join("repo"),
            units: temp.0.join("units"),
            project: kapel_project::localproject::parse_project(project)?,
            plan: kapel_plan::parse_plan("wave = 1").map_err(|error| format!("{error:?}"))?,
            host: Arc::new(Host::new()?),
            limiter: toml::from_str("")?,
            assumed: None,
        };
        let mut core = Core::open(&temp.0.join("journal.jsonl"))?;
        let (mut stack, mut held) = (MergeStack::default(), HashSet::new());
        stack.step(&mut core, &parts, &mut held);
        stack.step(&mut core, &parts, &mut held);
        assert_eq!(stack.fills, 1);
        write(&mut core, program_event(&parts, "note", "U-1", json!({})));
        stack.step(&mut core, &parts, &mut held);
        assert_eq!(stack.fills, 2);
        temp.git(&["commit", "-q", "--allow-empty", "-m", "moved"])?;
        stack.step(&mut core, &parts, &mut held);
        stack.step(&mut core, &parts, &mut held);
        assert_eq!(stack.fills, 3);
        held.insert("U-9".to_owned());
        stack.step(&mut core, &parts, &mut held);
        stack.step(&mut core, &parts, &mut held);
        assert_eq!(stack.fills, 4);
        Ok(())
    }

    #[test]
    fn the_notice_of_a_dirty_checkout_waits_for_the_setting_and_goes_with_the_hold() -> Result<(), Box<dyn Error>> {
        assert!(!held_longer(100, 160, 60) && held_longer(100, 161, 60));
        let temp = Temp::forked("stack-notice-wait", "unit.rs")?;
        let project = "name = \"demo\"\nplan = \"p\"\nrequirements = \"r\"\nmain_branch = \"main\"\n\
            units_folder = \"u\"\nrequired_systems = [\"linux\"]\nenv_version = \"1\"\n\
            roles.executor = { model = \"a\", effort = \"medium\" }\nroles.reviewer = { model = \"b\", effort = \"high\" }";
        let parts = FeedParts {
            repo: temp.0.join("repo"),
            units: temp.0.join("units"),
            project: kapel_project::localproject::parse_project(project)?,
            plan: kapel_plan::parse_plan("wave = 1").map_err(|error| format!("{error:?}"))?,
            host: Arc::new(Host::new()?),
            limiter: toml::from_str("")?,
            assumed: None,
        };
        let mut core = Core::open(&temp.0.join("journal.jsonl"))?;
        let files: Vec<String> = ["a", "b", "c", "d"].map(str::to_owned).to_vec();
        note(&mut core, &parts, "merge_blocked", "U-1", json!({"files": &files}));
        let now = crate::silent::now_ms();
        tell_at(&mut core, "demo", &files, now + 60_000);
        assert!(waiting_from_events(core.events_after(0)).is_empty());
        tell_at(&mut core, "demo", &files, now + 16 * 60_000);
        tell_at(&mut core, "demo", &files, now + 17 * 60_000);
        let waiting = waiting_from_events(core.events_after(0));
        let title = "Merges wait: the main checkout has uncommitted changes in a, b, c and 1 more";
        assert_eq!(waiting.len(), 1);
        assert_eq!(waiting[0].title, title);
        let added = core
            .events_after(0)
            .iter()
            .map(Recorded::event)
            .find(|e| e.kind == "inbox_item_added");
        let options = json!(["Commit them", "Discard them", "Leave them, I will handle it"]);
        assert_eq!(
            added.and_then(|e| e.data.as_ref()).map(|d| d["options"].clone()),
            Some(options)
        );
        let listed = kapel_pages::notices::notifications(core.events_after(0), now);
        assert_eq!(listed[0].kind, kapel_link::NotificationKind::Question);
        assert_eq!(
            listed[0].options,
            ["Commit them", "Discard them", "Leave them, I will handle it"]
        );
        withdraw_notice(&mut core, "demo");
        assert!(waiting_from_events(core.events_after(0)).is_empty());
        // A restart: the refused retry journals a failed move and a newer block; the hold keeps its start.
        let first = core
            .events_after(0)
            .iter()
            .find(|r| r.event().kind == "merge_blocked")
            .map(Recorded::at_ms);
        std::thread::sleep(Duration::from_millis(5));
        let moved = json!({"units": ["U-1"], "new": "n1"});
        note(&mut core, &parts, "main_move_started", "U-1", moved);
        note(&mut core, &parts, "main_move_failed", "U-1", json!({"new": "n1"}));
        note(&mut core, &parts, "merge_blocked", "U-1", json!({"files": &files}));
        assert_eq!(hold_start(core.events_after(0), "demo"), first);
        tell_at(&mut core, "demo", &files, first.unwrap_or_default() + 16 * 60_000);
        assert_eq!(waiting_from_events(core.events_after(0)).len(), 1);
        Ok(())
    }

    #[test]
    fn the_first_step_finishes_a_half_done_move_of_main_and_takes_its_notice_back() -> Result<(), Box<dyn Error>> {
        let temp = Temp::forked("stack-half-move", "unit.rs")?;
        let project = "name = \"demo\"\nplan = \"p\"\nrequirements = \"r\"\nmain_branch = \"main\"\n\
            units_folder = \"u\"\nrequired_systems = [\"linux\"]\nenv_version = \"1\"\n\
            roles.executor = { model = \"a\", effort = \"medium\" }\nroles.reviewer = { model = \"b\", effort = \"high\" }";
        let parts = FeedParts {
            repo: temp.0.join("repo"),
            units: temp.0.join("units"),
            project: kapel_project::localproject::parse_project(project)?,
            plan: kapel_plan::parse_plan("wave = 1").map_err(|error| format!("{error:?}"))?,
            host: Arc::new(Host::new()?),
            limiter: toml::from_str("")?,
            assumed: None,
        };
        let mut core = Core::open(&temp.0.join("journal.jsonl"))?;
        let old = temp.git(&["rev-parse", "main"])?;
        let new = temp.git(&["rev-parse", "unit/U-1"])?;
        let moved = json!({"units": ["U-1"], "old": &old, "new": &new});
        write(&mut core, program_event(&parts, "main_move_started", "U-1", moved));
        temp.git(&["update-ref", "refs/heads/main", &new, &old])?;
        // The notice an earlier start made about the checkout that did not follow.
        let blocked = json!({"files": ["unit.rs"]});
        note(&mut core, &parts, "merge_blocked", "U-1", blocked);
        tell_at(
            &mut core,
            "demo",
            &["unit.rs".to_owned()],
            crate::silent::now_ms() + 16 * 60_000,
        );
        assert_eq!(waiting_from_events(core.events_after(0)).len(), 1);
        MergeStack::default().step(&mut core, &parts, &mut HashSet::new());
        assert_eq!(temp.git(&["status", "--porcelain", "--untracked-files=no"])?, "");
        assert!(waiting_from_events(core.events_after(0)).is_empty());
        Ok(())
    }

    #[test]
    fn a_red_second_of_three_stacked_merges_fails_alone_and_the_others_merge() -> Result<(), Box<dyn Error>> {
        let temp = Temp::forked("stack-window", "unit.rs")?;
        for (unit, file) in [("U-2", "bad"), ("U-3", "third.rs")] {
            temp.git(&["checkout", "-q", "-b", &format!("unit/{unit}"), "main"])?;
            std::fs::write(temp.0.join("repo").join(file), unit)?;
            temp.git(&["add", file])?;
            temp.git(&["commit", "-q", "-m", unit])?;
        }
        temp.git(&["checkout", "-q", "main"])?;
        let project = r#"
            name = "demo"
            plan = "plan.toml"
            requirements = "requirements.md"
            main_branch = "main"
            units_folder = "units"
            required_systems = ["linux"]
            env_version = "1"
            gate = [{ name = "slow", run = "sleep 1; test ! -e bad", timeout = 60 }]
            roles.executor = { model = "model-a", effort = "medium" }
            roles.reviewer = { model = "model-b", effort = "high" }
        "#;
        let mut plan = "wave = 1".to_owned();
        for id in ["U-1", "U-2", "U-3"] {
            plan += &format!("\n[[unit]]\nid = \"{id}\"\nitem = \"P-1\"\ntitle = \"t\"\n");
            plan += "files = []\nsize = 1\nwhat = \"w\"\n";
        }
        let parts = FeedParts {
            repo: temp.0.join("repo"),
            units: temp.0.join("units"),
            project: kapel_project::localproject::parse_project(project)?,
            plan: kapel_plan::parse_plan(&plan).map_err(|error| format!("{error:?}"))?,
            host: Arc::new(Host::new()?),
            limiter: toml::from_str("")?,
            assumed: None,
        };
        let mut core = Core::open(&temp.0.join("journal.jsonl"))?;
        for unit in ["U-1", "U-2", "U-3"] {
            let change = temp.git(&["rev-parse", &format!("unit/{unit}")])?;
            let handed = json!({"commit": change});
            write(&mut core, program_event(&parts, "result_handed_in", unit, handed));
            let entered = json!({"status": UnitStatus::InMergeQueue});
            write(&mut core, program_event(&parts, STATUS_KIND, unit, entered));
        }
        let (mut stack, mut held) = (MergeStack::default(), HashSet::new());
        let (mut merged, mut failed, mut at_once) = (Vec::new(), Vec::new(), 0);
        let deadline = Instant::now() + Duration::from_secs(60);
        let pool = kapel_device::Pool::new();
        let mut mirror = RunMirror::from_events(core.events_after(0), "demo");
        let mut listed = 0;
        while merged.len() + failed.len() < 3 && Instant::now() < deadline {
            for signal in stack.step(&mut core, &parts, &mut held) {
                match signal {
                    Signal::Merged { admitted, .. } => {
                        apply_merge(&mut core, "demo", &admitted, &HashMap::new())
                            .map_err(|error| format!("{error:?}"))?;
                        merged.extend(admitted.merged.into_iter().map(|entry| entry.unit));
                    }
                    Signal::MergeFailed(failure) => {
                        apply_merge_failure(&mut core, "demo", &failure, &HashMap::new())
                            .map_err(|error| format!("{error:?}"))?;
                        // As the build loop does: the failed unit goes back to work.
                        let working = json!({"status": UnitStatus::Running});
                        let unit = failure.removed.unit;
                        write(&mut core, program_event(&parts, STATUS_KIND, &unit, working));
                        failed.push(unit);
                    }
                    _ => return Err("an unexpected signal".into()),
                }
            }
            let running = stack.running.iter().filter(|run| !run.thread.is_finished());
            at_once = at_once.max(running.count());
            mirror.follow(&mut core, &pool)?;
            listed = listed.max(mirror.list.running_on("local").len());
            std::thread::sleep(Duration::from_millis(10));
        }
        assert!(at_once >= 2 && listed >= 2);
        mirror.follow(&mut core, &pool)?;
        assert!(mirror.list.running_on("local").is_empty());
        let events = core.events_after(0).iter().map(Recorded::event);
        let runs: Vec<_> = events.filter(|e| e.run.is_some()).collect();
        assert!(runs.iter().all(|e| e.unit.is_none()));
        let marked = |d: &Value| d["merge_gate"] == true && d["kind"] == "holds_other_work";
        assert!(runs.iter().all(|e| e.data.as_ref().is_some_and(marked)));
        let green = |e: &&&kapel_journal::Event| e.outcome == Some(RunOutcome::Green);
        assert_eq!(runs.iter().filter(green).count(), 2);
        assert!(runs.iter().any(|e| e.outcome == Some(RunOutcome::Red)));
        let started = runs.iter().filter(|e| e.kind == "run_started").count();
        assert_eq!(runs.iter().filter(|e| e.outcome.is_some()).count(), started);
        assert_eq!(merged, ["U-1", "U-3"]);
        assert_eq!(failed, ["U-2"]);
        let events = core.events_after(0).iter().map(Recorded::event);
        let bad = ["merge_failed", "merge_blocked", "merge_retried"];
        let records = events.filter(|e| bad.contains(&e.kind.as_str()));
        let records: Vec<_> = records.map(|e| (e.kind.as_str(), e.unit.as_deref())).collect();
        assert_eq!(records, [("merge_failed", Some("U-2"))]);
        let files = temp.git(&["ls-tree", "--name-only", "main"])?;
        assert_eq!(files, "shared\nstart\nthird.rs\nunit.rs");
        assert!(held.is_empty() && stack.running.is_empty());
        Ok(())
    }

    #[test]
    fn the_merge_gate_leaves_out_a_check_whose_paths_the_change_does_not_touch() -> Result<(), Box<dyn Error>> {
        // `unit/U-1` adds `unit.rs`; `shared` is added on main only, after the branch left it.
        let temp = Temp::forked("stack-paths", "unit.rs")?;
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
        let parts = FeedParts {
            repo: temp.0.join("repo"),
            units: temp.0.join("units"),
            project: kapel_project::localproject::parse_project(project)?,
            plan: kapel_plan::parse_plan("wave = 1").map_err(|error| format!("{error:?}"))?,
            host: Arc::new(Host::new()?),
            limiter: toml::from_str("")?,
            assumed: None,
        };
        let mut core = Core::open(&temp.0.join("journal.jsonl"))?;
        let who = Who {
            role: Role::Center,
            session: Some("s1".into()),
            env: None,
            model: None,
        };
        let author = Author::new(who).map_err(|error| format!("{error:?}"))?;
        let asked = Asked {
            project: "demo",
            actor: &Actor::Center,
            author: &author,
        };
        let scripts = ["#kapel paths: unit.rs\ntrue", "#kapel paths: shared\ntrue"];
        let check = |script: &&str| Element {
            id: script.len().to_string(),
            kind: ElementKind::Check,
            class: Class::Quality,
            topic: Topic::Other,
            enabled: true,
            text: (*script).to_owned(),
        };
        let web = System {
            name: "web".into(),
            logic: "build in steps".into(),
            steps: vec![],
            rules: vec![],
            utilities: vec![],
            hooks: vec![],
            watchers: vec![],
            counters: vec![],
            plan_template: "template".into(),
            package: Package {
                version: Version(1),
                elements: scripts.iter().map(check).collect(),
                docs: vec![],
            },
        };
        create_system(&mut core, asked, web).map_err(|error| format!("{error:?}"))?;
        write(
            &mut core,
            program_event(&parts, "unit_given_out", "U-1", json!({"system": "web"})),
        );
        let change = temp.git(&["rev-parse", "unit/U-1"])?;
        for (change, want) in [(change.as_str(), &scripts[..1]), ("no-such-commit", &scripts[..])] {
            let run = start(
                &parts,
                core.events_after(0),
                ("U-1".into(), change.into()),
                None,
                (None, &BTreeMap::new()),
            );
            let ran = run.thread.join().map_err(|_| "the merge thread panicked")?;
            let Checked::Merged { steps, .. } = ran.result? else {
                return Err("no merge".into());
            };
            assert_eq!(steps, want, "{change}");
        }
        Ok(())
    }

    #[test]
    fn a_left_merge_run_is_closed_after_a_restart_and_a_dropped_merge_leaves_none_open() -> Result<(), Box<dyn Error>> {
        let temp = Temp::forked("stack-runs", "unit.rs")?;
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
        let parts = FeedParts {
            repo: temp.0.join("repo"),
            units: temp.0.join("units"),
            project: kapel_project::localproject::parse_project(project)?,
            plan: kapel_plan::parse_plan("wave = 1").map_err(|error| format!("{error:?}"))?,
            host: Arc::new(Host::new()?),
            limiter: toml::from_str("")?,
            assumed: None,
        };
        let mut core = Core::open(&temp.0.join("journal.jsonl"))?;
        gaterun::begin_merge(&mut core, "demo", "U-1", "local")?;
        let unit_gate = gaterun::begin(&mut core, "demo", "U-2", "local")?;
        let (mut stack, mut held) = (MergeStack::default(), HashSet::new());
        stack.step(&mut core, &parts, &mut held);
        let mirror = RunMirror::from_events(core.events_after(0), "demo");
        assert_eq!(mirror.list.running_on("local"), [unit_gate]);
        for unit in ["U-3", "U-4"] {
            // The thread ends without a result, so the first merge is held and the second dropped.
            let thread = std::thread::spawn(|| std::panic::resume_unwind(Box::new(())));
            let mut running = Running::new(unit.to_owned(), thread);
            running.run = Some(gaterun::begin_merge(&mut core, "demo", unit, "local")?);
            stack.running.push_back(running);
        }
        while !stack.running[0].thread.is_finished() {
            std::thread::yield_now();
        }
        stack.step(&mut core, &parts, &mut held);
        let mirror = RunMirror::from_events(core.events_after(0), "demo");
        assert_eq!(mirror.list.running_on("local"), [unit_gate]);
        let events = core.events_after(0).iter().map(Recorded::event);
        let outcomes: Vec<_> = events.filter_map(|e| e.outcome).collect();
        assert_eq!(outcomes, [RunOutcome::NoResult; 3]);
        Ok(())
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn a_merge_moves_the_ssh_primary_folder_and_an_edit_there_holds_the_next_one() -> Result<(), Box<dyn Error>> {
        use crate::remoteclone::tests::{Fixture, LOCAL_SH};
        use kapel_project::card::ProjectKind;
        use kapel_project::projectfolders::{DeviceFolder, ProjectFolders, folders_event};
        let temp = Temp::forked("stack-device", "unit.rs")?;
        let fixture = Fixture::new("stack-device", LOCAL_SH);
        let project = "name = \"demo\"\nplan = \"p\"\nrequirements = \"r\"\nmain_branch = \"main\"\n\
            units_folder = \"units\"\nrequired_systems = [\"linux\"]\nenv_version = \"1\"\n\
            gate = [{ name = \"a\", run = \"true\", timeout = 60 }]\n\
            roles.executor = { model = \"model-a\", effort = \"medium\" }\n\
            roles.reviewer = { model = \"model-b\", effort = \"high\" }\n";
        let plan = "wave = 1\n[[unit]]\nid = \"U-1\"\nitem = \"P-1\"\ntitle = \"t\"\nfiles = []\nsize = 1\nwhat = \"w\"\n\
            [[unit]]\nid = \"U-2\"\nitem = \"P-2\"\ntitle = \"t\"\nfiles = []\nsize = 1\nwhat = \"w\"";
        let parts = FeedParts {
            repo: temp.0.join("repo"),
            units: temp.0.join("units"),
            project: kapel_project::localproject::parse_project(project)?,
            plan: kapel_plan::parse_plan(plan).map_err(|error| format!("{error:?}"))?,
            host: Arc::new(Host::new()?),
            limiter: toml::from_str("")?,
            assumed: None,
        };
        let mut core = Core::open(&temp.0.join("journal.jsonl"))?;
        let owner = Who {
            role: Role::Owner,
            session: None,
            env: None,
            model: None,
        };
        let registered =
            crate::wire_register::register_event(core.events_after(0), "demo", ProjectKind::New, owner.clone())?;
        core.record(registered.ok_or("registered already")?.1)?;
        let primary = DeviceFolder {
            device: "dev-a".into(),
            folder: temp.0.join("dev").display().to_string(),
        };
        let folders = ProjectFolders {
            primary,
            others: Vec::new(),
        };
        core.record(folders_event("demo", owner, &folders).map_err(|e| format!("{e:?}"))?)?;
        core_git(&temp.0, &["clone", "-q", "repo", "dev"])?;
        std::fs::write(temp.0.join("dev/shared"), "edit")?;
        let handed = json!({"commit": temp.git(&["rev-parse", "unit/U-1"])?});
        write(&mut core, program_event(&parts, "result_handed_in", "U-1", handed));
        let entered = json!({"status": UnitStatus::InMergeQueue});
        write(&mut core, program_event(&parts, STATUS_KIND, "U-1", entered));
        let fleet = BTreeMap::from([("dev-a".to_owned(), Arc::new(fixture.remote()))]);
        let mut stack = MergeStack {
            fleet,
            ..MergeStack::default()
        };
        let (mut held, deadline) = (HashSet::new(), Instant::now() + Duration::from_secs(60));
        let mut signals = Vec::new();
        while signals.is_empty() && Instant::now() < deadline {
            signals = stack.step(&mut core, &parts, &mut held);
            std::thread::sleep(Duration::from_millis(10));
        }
        assert!(matches!(signals[..], [Signal::Merged { .. }]));
        assert_eq!(stack.device_dirty, Some(vec!["shared".to_owned()]));
        write(
            &mut core,
            program_event(&parts, STATUS_KIND, "U-1", json!({"status": UnitStatus::Merged})),
        );
        temp.git(&["checkout", "-q", "-b", "unit/U-2"])?;
        std::fs::write(temp.0.join("repo/two.rs"), "two")?;
        temp.git(&["add", "two.rs"])?;
        temp.git(&["commit", "-q", "-m", "two"])?;
        temp.git(&["checkout", "-q", "main"])?;
        let handed = json!({"commit": temp.git(&["rev-parse", "unit/U-2"])?});
        write(&mut core, program_event(&parts, "result_handed_in", "U-2", handed));
        write(
            &mut core,
            program_event(&parts, STATUS_KIND, "U-2", json!({"status": UnitStatus::InMergeQueue})),
        );
        for _ in 0..20 {
            stack.step(&mut core, &parts, &mut held);
            std::thread::sleep(Duration::from_millis(10));
        }
        assert!(waiting_from_events(core.events_after(0)).is_empty() && stack.device_dirty.is_some());
        tell_at(
            &mut core,
            "demo",
            &["shared".to_owned()],
            crate::silent::now_ms() + 16 * 60_000,
        );
        assert_eq!(waiting_from_events(core.events_after(0)).len(), 1);
        assert!(stack.running.is_empty());
        core_git(&temp.0.join("dev"), &["checkout", "-q", "--", "shared"])?;
        stack.device_at = None;
        while !waiting_from_events(core.events_after(0)).is_empty() && Instant::now() < deadline {
            stack.step(&mut core, &parts, &mut held);
            std::thread::sleep(Duration::from_millis(10));
        }
        assert!(stack.device_dirty.is_none() && temp.0.join("dev/unit.rs").exists());
        assert!(
            stack.running.iter().any(|run| run.unit == "U-2")
                || temp.git(&["branch", "--merged", "main"])?.contains("unit/U-2")
        );
        Ok(())
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn a_busy_fleet_device_in_the_offer_gets_the_first_retry_of_a_merge_on_this_device() -> Result<(), Box<dyn Error>> {
        use crate::placer::Offer;
        use crate::remoteclone::tests::{Fixture, LOCAL_SH};
        use kapel_runs::device::DeviceView;
        let temp = Temp::forked("stack-capacity", "unit.rs")?;
        let fixture = Fixture::new("stack-capacity", LOCAL_SH);
        let project = r#"
            name = "demo"
            plan = "plan.toml"
            requirements = "requirements.md"
            main_branch = "main"
            units_folder = "units"
            required_systems = ["linux"]
            env_version = "1"
            gate = [{ name = "a", run = "test -f unit.rs && test -f shared", timeout = 60, heavy = true }]
            roles.executor = { model = "model-a", effort = "medium" }
            roles.reviewer = { model = "model-b", effort = "high" }
        "#;
        let plan =
            "wave = 1\n[[unit]]\nid = \"U-1\"\nitem = \"P-1\"\ntitle = \"t\"\nfiles = []\nsize = 1\nwhat = \"w\"";
        let parts = FeedParts {
            repo: temp.0.join("repo"),
            units: temp.0.join("units"),
            project: kapel_project::localproject::parse_project(project)?,
            plan: kapel_plan::parse_plan(plan).map_err(|error| format!("{error:?}"))?,
            host: Arc::new(Host::new()?),
            // Every heavy run ends like a timeout, which is no result, so the merge is tried again.
            limiter: serde_json::from_value(json!({"limiter": ["bash", "-c", "exit 124"]}))?,
            assumed: None,
        };
        let busy = DeviceView {
            name: "dev-a".to_owned(),
            os: RunOs::Linux,
            programs: Default::default(),
            total_memory_mb: 1024,
            free_memory_mb: 1024,
            free_cpu_percent: 5,
        };
        let placer = Placer::default();
        placer.publish(Offer {
            views: vec![busy],
            min_free_cpu: 10,
            ..Default::default()
        });
        let fleet = BTreeMap::from([("dev-a".to_owned(), Arc::new(fixture.remote()))]);
        let mut stack = MergeStack {
            fleet,
            capacity: Some(placer),
            ..MergeStack::default()
        };
        let mut core = Core::open(&temp.0.join("journal.jsonl"))?;
        let handed = json!({"commit": temp.git(&["rev-parse", "unit/U-1"])?});
        write(&mut core, program_event(&parts, "result_handed_in", "U-1", handed));
        let entered = json!({"status": UnitStatus::InMergeQueue});
        write(&mut core, program_event(&parts, STATUS_KIND, "U-1", entered));
        let (mut held, deadline) = (HashSet::new(), Instant::now() + Duration::from_secs(60));
        let started = |core: &Core| {
            let events = core.events_after(0).iter().map(Recorded::event);
            events
                .filter(|e| e.kind == "run_started")
                .map(|e| e.device.clone())
                .collect::<Vec<_>>()
        };
        while started(&core).len() < 2 && Instant::now() < deadline {
            stack.step(&mut core, &parts, &mut held);
            std::thread::sleep(Duration::from_millis(10));
        }
        assert_eq!(started(&core)[1].as_deref(), Some("local"));
        Ok(())
    }

    #[test]
    fn an_idle_pool_widens_the_window_beyond_the_local_cores_and_a_busy_pool_does_not() -> Result<(), Box<dyn Error>> {
        use crate::placer::Offer;
        use kapel_runs::device::DeviceView;
        use kapel_wire::settingslog::change_setting;
        let local = std::thread::available_parallelism().map_or(1, NonZero::get);
        let temp = Temp::forked("stack-pool-window", "unit.rs")?;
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
        let plan =
            "wave = 1\n[[unit]]\nid = \"U-1\"\nitem = \"P-1\"\ntitle = \"t\"\nfiles = []\nsize = 1\nwhat = \"w\"";
        let parts = FeedParts {
            repo: temp.0.join("repo"),
            units: temp.0.join("units"),
            project: kapel_project::localproject::parse_project(project)?,
            plan: kapel_plan::parse_plan(plan).map_err(|error| format!("{error:?}"))?,
            host: Arc::new(Host::new()?),
            limiter: toml::from_str("")?,
            assumed: None,
        };
        let mut running_after = Vec::new();
        for free_cpu_percent in [100, 0] {
            let mut offer = Offer::default();
            for name in ["dev-a", "dev-b"] {
                let card = format!(
                    "[[device]]\nid = \"{name}\"\nos = \"linux\"\nos_version = \"1\"\nmemory_mib = 1024\n\
                     env_version = \"0.1\"\nprojects = [\"demo\"]\nkind = \"own\"\n\
                     [device.processor]\ncores = 2\nmodel = \"cpu-x\"\n[device.programs]\n"
                );
                offer.cards.insert(
                    name.to_owned(),
                    kapel_device::parse_devices(&card)
                        .map_err(|error| format!("{error:?}"))?
                        .remove(0),
                );
                offer.views.push(DeviceView {
                    name: name.to_owned(),
                    os: RunOs::Linux,
                    programs: Default::default(),
                    total_memory_mb: 1024,
                    free_memory_mb: 1024,
                    free_cpu_percent,
                });
            }
            let placer = Placer::default();
            placer.publish(offer);
            let mut stack = MergeStack {
                capacity: Some(placer),
                ..MergeStack::default()
            };
            let mut core = Core::open(&temp.0.join(format!("journal-{free_cpu_percent}.jsonl")))?;
            let wide = u64::try_from(local)? + 8;
            change_setting(
                &mut core,
                &mut Default::default(),
                "demo",
                "merge_window",
                wide,
                "owner",
                "room",
                1,
            )?;
            let handed = json!({"commit": "c0ffee"});
            write(&mut core, program_event(&parts, "result_handed_in", "U-1", handed));
            let entered = json!({"status": UnitStatus::InMergeQueue});
            write(&mut core, program_event(&parts, STATUS_KIND, "U-1", entered));
            // The merges already running have each prepared their commit, so only the window limits a start.
            for at in 0..local {
                let thread = std::thread::spawn(|| std::panic::resume_unwind(Box::new(())));
                let running = Running::new(format!("F-{at}"), thread);
                running
                    .prepared
                    .set(Some("c0ffee".to_owned()))
                    .map_err(|_| "set twice")?;
                stack.running.push_back(running);
            }
            stack.fill(&mut core, &parts, &HashSet::new());
            running_after.push(stack.running.len());
        }
        assert_eq!(running_after, [local + 1, local]);
        Ok(())
    }

    #[test]
    fn the_merge_ask_has_trailers_naming_both_requirements_unless_the_setting_is_off() -> Result<(), Box<dyn Error>> {
        use kapel_project::card::{ProjectKind, register};
        use kapel_project::registry::registration_event;
        use kapel_wire::projectlife::switch_project_system;
        let project = "name = \"demo\"\nplan = \"p\"\nrequirements = \"r\"\nmain_branch = \"main\"\nunits_folder = \"u\"\n\
            required_systems = [\"linux\"]\nenv_version = \"1\"\n\
            roles.executor = { model = \"a\", effort = \"medium\" }\nroles.reviewer = { model = \"b\", effort = \"high\" }";
        let plan = "wave = 1\n[[item]]\nid = \"P-1\"\ntitle = \"t\"\nparent = [\"R-001\", \"R-002\"]\nwave = 1\n\
            [[unit]]\nid = \"U-1\"\nitem = \"P-1\"\ntitle = \"t\"\nfiles = []\nsize = 1\nwhat = \"w\"\nkind = \"feature\"";
        let parts = FeedParts {
            repo: PathBuf::new(),
            units: PathBuf::new(),
            project: kapel_project::localproject::parse_project(project)?,
            plan: kapel_plan::parse_plan(plan).map_err(|error| format!("{error:?}"))?,
            host: Arc::new(Host::new()?),
            limiter: toml::from_str("")?,
            assumed: None,
        };
        let who = |role| Who {
            role,
            session: Some("s1".into()),
            env: None,
            model: None,
        };
        let mut got = Vec::new();
        for default in ["on", "off"] {
            let temp = Temp::forked("stack-trailers", "unit.rs")?;
            let mut core = Core::open(&temp.0.join("journal.jsonl"))?;
            let text = format!(
                "name = 'commit_trailers'\ngroup = 'release'\ndomain = {{ values = ['off', 'on'] }}\n\
                 default = '{default}'\nreason = 'test'"
            );
            let setting = Element {
                id: "commit_trailers".into(),
                kind: ElementKind::Setting,
                class: Class::Quality,
                topic: Topic::Other,
                enabled: true,
                text,
            };
            let package = Package {
                version: Version(1),
                elements: vec![setting],
                docs: vec![],
            };
            let web = System {
                name: "web".into(),
                logic: "build in steps".into(),
                steps: vec![],
                rules: vec![],
                utilities: vec![],
                hooks: vec![],
                watchers: vec![],
                counters: vec![],
                plan_template: "template".into(),
                package: package.clone(),
            };
            let author = Author::new(who(Role::Center)).map_err(|error| format!("{error:?}"))?;
            let asked = Asked {
                project: "demo",
                actor: &Actor::Center,
                author: &author,
            };
            create_system(&mut core, asked, web).map_err(|error| format!("{error:?}"))?;
            let card = register(1, "demo", ProjectKind::New, &package).map_err(|error| format!("{error:?}"))?;
            core.record(registration_event(&card, who(Role::Owner))?)?;
            switch_project_system(&mut core, "demo", who(Role::Owner), "web")?;
            got.push(trailers_of(&parts, core.events_after(0), "U-1"));
        }
        let on = got[0].as_deref().ok_or("no trailers")?;
        assert!(on.contains("Unit: U-1") && on.contains("Requirements: R-001, R-002") && on.contains("Kind: feature"));
        assert_eq!(got[1], None);
        Ok(())
    }
}
