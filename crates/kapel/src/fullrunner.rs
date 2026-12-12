//! The full run on a snapshot of the main branch after merges, run in a thread of the feed (R-078, R-055).

use std::collections::BTreeMap;
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::thread::JoinHandle;
use std::time::Instant;

use kapel_core::core::{Core, CoreError};
use kapel_journal::Event;
use kapel_merge::bisect::{BisectError, Guilty};
use kapel_merge::version::Version;
use kapel_metrics::settings::Settings;
use kapel_model::RunOutcome;
use kapel_runs::local::{GateRun, Limiter, Step};
use kapel_runs::run::{RunId, RunKind};
use kapel_wire::buildloop::Signal;
use kapel_wire::fullrun::{
    FullRuns, RedStep, fold, full_run_no_result, snapshot_green, snapshot_red_steps, snapshot_taken,
    snapshot_unreproduced,
};
use kapel_wire::mergerun::still_stops_move;
use kapel_wire::releasekeepwire::wanted;
use kapel_wire::runevents::{last_full_run_ms, next_run_id, record_full_run_finished, record_full_run_started_on};
use kapel_wire::settingslog::{device_loss_retries, settings_from_events};
use kapel_wire::unitclone::create_unit_folder;
use serde_json::json;

use crate::busymove::run_over;
use crate::checkretire::journal_retired;
use crate::feed::{FeedParts, program_event};
use crate::fullrunjob::{commit_reverts, full_steps, reused, spawn_judged_run};
use crate::gatejob::{FromJournal, quarantined, tracked_files};
use crate::gatejudge::KnownJudge;
use crate::gaterun;
use crate::latewrites;
use crate::localos::local_os;
use crate::mergejob::{Checked, MergeAsk, Ran, Settled, merge_sandbox};
use crate::mergestack::{tell, withdraw_notice};
use crate::placer::Placer;
use crate::quiet::Quiet;
use crate::redbisect::spawn_bisect;
use crate::remoteclone::RemoteRepo;
use crate::retryfit::place_fit;
use crate::retryplace::{SplitRun, device_name};
use crate::rollbackjob::{gave_no_result, settle_rollback, spawn_rollback};
use crate::runneeds::needs_of_all;
use crate::suite::{Suites, unrun};
use crate::wire_guard::record_full_crashes;
use crate::wire_toolmiss::{note_missed_steps, record_missing_tools, withdraw_found_tools};
use crate::wire_versions::{deferred, keep_fast, published, unversioned_green};

/// A snapshot whose full run is going.
struct Going {
    number: u64,
    /// The number of this try in the run list.
    run: RunId,
    head: String,
    units: Vec<String>,
    /// The steps this try was started with: the commands of its red steps.
    steps: Vec<Step>,
    thread: JoinHandle<GateRun>,
    /// The length of the journal when the steps of this try were read from it.
    seen: usize,
    /// Set by the thread when the limiter is busy; gone once the wait is journaled.
    waited: Option<Arc<AtomicBool>>,
}

/// The bisection of the open red that is going.
struct Bisecting {
    thread: JoinHandle<Result<Guilty, BisectError>>,
    /// The run list entry of the whole bisection: the probes have no core.
    run: Option<RunId>,
    /// Set by a probe when the limiter is busy; gone once the wait is journaled.
    waited: Option<Arc<AtomicBool>>,
}

/// Runs one full run at a time on the snapshot of all units merged since the last one.
#[derive(Default)]
pub struct FullRunner {
    going: Option<Going>,
    /// The head of the snapshot whose tries all gave no result: it is not tried again until a further merge.
    no_result: Option<String>,
    /// The number of the open red that was tried: only a restart tries it again.
    tried: Option<u64>,
    bisecting: Option<Bisecting>,
    /// The commit whose version publish was refused with no journal fault: only a restart tries it again.
    unpublished: Option<String>,
    /// The published versions whose files are still to be kept, as their keeping was put off, each with the time of its next try.
    unkept: Vec<(Version, Instant)>,
    /// Whether the versions the previous process put off are back in `unkept`.
    restored: bool,
    /// The unit being rolled back, its guilty merge commit, the run list entry of this try and the
    /// thread of the revert.
    rolling: Option<(String, String, Option<RunId>, JoinHandle<Ran>)>,
    /// Whether the revert check runs left open by the previous process are ended.
    swept: bool,
    /// The unit, its guilty merge commit and the files of the checkout of main that stopped the
    /// move of its revert.
    dirty: Option<(String, String, Vec<String>)>,
    /// The devices a further try of a full run, of a bisection or of a rollback gate may run on (R-064).
    pub(crate) fleet: BTreeMap<String, Arc<RemoteRepo>>,
    /// The device pool capacity a further try is placed by (R-067).
    pub(crate) capacity: Option<Placer>,
    /// Whether the last fold pass found nothing to do: it is not repeated until the journal moves (R-010).
    quiet: Quiet,
    /// How many times the fold ran.
    #[cfg(test)]
    folds: usize,
}

/// The longest a quiet runner goes without folding.
const FOLD_CAP: std::time::Duration = std::time::Duration::from_secs(10);

impl FullRunner {
    pub(crate) fn resting(&self) -> bool {
        self.swept
            && self.restored
            && self.going.is_none()
            && self.bisecting.is_none()
            && self.rolling.is_none()
            && self.dirty.is_none()
            && self.unkept.is_empty()
    }

    /// Ends a finished full run, or else takes a snapshot and starts its run; the signals come only
    /// after their events are written.
    pub fn advance(&mut self, core: &mut Core, parts: &FeedParts) -> Vec<Signal> {
        let mut part = kapel_core::turnmark::part("full sweep of left runs");
        // Never while a revert is checked or a bisection runs: their own entries are open then.
        if !self.swept && self.rolling.is_none() && self.bisecting.is_none() {
            let reverts = noted(gaterun::end_left_reverts(core, &parts.project.name));
            let bisects = noted(gaterun::end_left_bisects(core, &parts.project.name));
            self.swept = reverts.is_some() && bisects.is_some();
        }
        part.next("full deferred versions");
        if core.journal_fault().is_none() {
            let (name, repo) = (&parts.project.name, &parts.repo);
            if !self.restored && wanted(core.events_after(0), name, "fast") {
                let versions = deferred(core.events_after(0), name).into_iter();
                self.unkept.extend(versions.map(|version| (version, Instant::now())));
            }
            self.restored = true;
            self.unkept.retain_mut(|(version, due)| {
                if Instant::now() < *due {
                    return true;
                }
                let _keep = kapel_core::turnmark::part("full keep fast");
                let wait = keep_fast(core, name, repo, *version, &parts.limiter);
                wait.inspect(|wait| *due = Instant::now() + *wait).is_some()
            });
        }
        part.next("full unversioned green");
        if core.journal_fault().is_none()
            && let Some(commit) = unversioned_green(core.events_after(0), &parts.project.name)
            && self.unpublished.as_ref() != Some(&commit)
        {
            part.next("full publish");
            publish(core, parts, &commit, (&mut self.unpublished, &mut self.unkept));
        }
        part.next("full going run check");
        if let Some(mut going) = self.going.take() {
            // Asked before the flag is read: a finished thread has set it, if it ever does.
            let finished = going.thread.is_finished();
            let data = json!({"reason": "limiter busy", "snapshot": going.number});
            journal_wait(core, parts, &mut going.waited, data);
            if !finished {
                self.going = Some(going);
                return Vec::new();
            }
            return self.finish(core, parts, going);
        }
        // The pass below reads the journal, the plan and `no_result` (changed only here): nothing else needs a key.
        if !self.quiet.due(core, 0, FOLD_CAP) {
            return Vec::new();
        }
        part.next("full fold");
        #[cfg(test)]
        {
            self.folds += 1;
        }
        let runs = fold(core, &parts.project.name);
        if runs.open_red.is_some() {
            self.quiet.reset();
            self.red(core, parts, &runs);
            return Vec::new();
        }
        // The head is the newest main move: after a rollback an older merge commit still holds the guilty change.
        let Some(head) = runs.newest_move.filter(|_| !runs.awaiting.is_empty()) else {
            self.quiet.done(core, 0);
            return Vec::new();
        };
        if self.no_result.as_ref() == Some(&head) {
            self.quiet.done(core, 0);
            return Vec::new();
        }
        self.quiet.reset();
        let units: Vec<String> = runs.awaiting.into_iter().map(|merge| merge.0).collect();
        part.next("full steps");
        journal_retired(core, &parts.project.name, &parts.plan, &units);
        let steps = full_steps(&parts.project, &parts.plan, &units, core.events_after(0));
        part.next("full reused");
        let commands: Vec<String> = steps.iter().map(|step| step.run.clone()).collect();
        let reuse = reused(core.events_after(0), &head, &parts.project.env_version, &commands);
        part.next("full snapshot taken");
        let Ok(number) = snapshot_taken(core, &parts.project.name, &head, &units) else {
            return Vec::new();
        };
        if reuse {
            let versions = (&mut self.unpublished, &mut self.unkept);
            return green(core, parts, number, &head, units, true, versions);
        }
        part.next("full start");
        self.going = Some(start(
            core,
            parts,
            (&self.fleet, self.capacity.as_ref()),
            number,
            head,
            units,
            steps,
        ));
        Vec::new()
    }

    /// Takes the open red one step further: bisection, then the rollback of the guilty unit. A failed
    /// step is journaled and printed, and the red stays open, so the merge queue stays stopped. A red
    /// that does not reproduce is resolved instead, once per head.
    fn red(&mut self, core: &mut Core, parts: &FeedParts, runs: &FullRuns) {
        let _part = kapel_core::turnmark::part("full red");
        let data = runs.open_red.as_ref().and_then(|red| red.data.as_ref());
        let number = data.and_then(|data| data["number"].as_u64()).unwrap_or_default();
        if let Some((unit, change, run, thread)) = self.rolling.take() {
            if !thread.is_finished() {
                self.rolling = Some((unit, change, run, thread));
                return;
            }
            let joined = thread.join();
            if let Some(run) = run {
                let outcome = joined.as_ref().map_or(RunOutcome::NoResult, revert_outcome);
                noted(gaterun::end(core, &parts.project.name, run, outcome));
            }
            let why = match joined {
                Ok(ran) if gave_no_result(&ran) && self.revert_again(core, parts, runs, number, &unit, &change) => {
                    return;
                }
                // A failed settle records `rollback_failed` itself.
                Ok(ran) => match settle_rollback(core, ran, &unit) {
                    Settled::Held(why) | Settled::Retry(why) => why,
                    // No failure: the revert waits for a clean checkout (R-041).
                    Settled::Dirty(why, files) => {
                        let data = json!({"reason": why, "files": &files});
                        record(core, program_event(parts, "merge_blocked", &unit, data));
                        tell(core, &parts.repo, &parts.project.name, &files);
                        self.dirty = Some((unit, change, files));
                        return;
                    }
                    Settled::Signals(_) | Settled::Left => return,
                },
                Err(_) => {
                    let why = "the rollback thread panicked".to_owned();
                    let event = program_event(parts, "rollback_failed", &unit, json!({"reason": why}));
                    record(core, event);
                    why
                }
            };
            eprintln!("kapel: snapshot {number} stays red, the rollback of unit {unit:?} failed: {why}");
        } else if let Some(mut bisecting) = self.bisecting.take() {
            // Asked before the flag is read, as for the full run.
            let finished = bisecting.thread.is_finished();
            let data_of_wait = json!({"reason": "limiter busy", "snapshot": number, "gate": "bisection"});
            journal_wait(core, parts, &mut bisecting.waited, data_of_wait);
            if !finished {
                self.bisecting = Some(bisecting);
                return;
            }
            let found = bisecting
                .thread
                .join()
                .map_err(|_| "the bisect thread panicked".to_owned());
            if let Some(run) = bisecting.run {
                let outcome = if matches!(found, Ok(Ok(_))) {
                    RunOutcome::Green
                } else {
                    RunOutcome::NoResult
                };
                noted(gaterun::end(core, &parts.project.name, run, outcome));
            }
            let head = data.and_then(|data| data["head"].as_str()).unwrap_or_default();
            let inconclusive = matches!(found, Ok(Err(BisectError::Inconclusive)));
            if matches!(found, Ok(Err(BisectError::NotReproducible))) && !runs.unreproduced.iter().any(|h| h == head) {
                if let Err(error) = snapshot_unreproduced(core, &parts.project.name, number, head) {
                    eprintln!("kapel: an event is not recorded: {error}");
                }
                return;
            }
            match found.and_then(|found| found.map_err(|error| format!("{error:?}"))) {
                Ok(guilty) => self.roll_back(core, parts, runs, number, guilty),
                Err(why) => {
                    eprintln!("kapel: snapshot {number} stays red, its bisection failed: {why}");
                    let data = json!({"snapshot": number, "reason": why});
                    let mut event = program_event(parts, "snapshot_bisect_failed", "", data);
                    event.unit = None;
                    record(core, event);
                    let done = bisect_tries(core, &parts.project.name, number);
                    let data = json!({"snapshot": number, "bisection": true});
                    if inconclusive && retry(core, parts, done, data) {
                        self.tried = None;
                    }
                }
            }
        } else if let Some((unit, change, files)) = self.dirty.take() {
            let name = &parts.project.name;
            match still_stops_move(&parts.repo, &parts.project.main_branch, &files) {
                Ok(false) => {
                    withdraw_notice(core, name);
                    latewrites::withdraw_if_clean(core, &parts.repo, name);
                    self.revert(core, parts, runs, number, unit, change);
                    return;
                }
                // Another user of the shared notice may have taken it back.
                Ok(true) => tell(core, &parts.repo, name, &files),
                Err(error) => eprintln!("kapel: the checkout of main cannot be asked: {error}"),
            }
            self.dirty = Some((unit, change, files));
        } else if self.tried != Some(number) {
            self.tried = Some(number);
            let folder = parts.units.join(format!("bisect-{number}-{}", std::process::id()));
            let waited = Arc::new(AtomicBool::new(false));
            let tries = bisect_tries(core, &parts.project.name, number);
            let merged = runs.since_green.iter().map(|(merge, _)| &merge.0);
            let needs = needs_of_all(&parts.plan, merged);
            let place = place_fit(&self.fleet, local_os(), tries, self.capacity.as_ref(), &needs);
            let device = device_name(place.as_deref());
            let run = noted(gaterun::begin_bisect(core, &parts.project.name, device));
            let thread = spawn_bisect(
                parts.repo.clone(),
                folder,
                &runs.since_green,
                &parts.project,
                &parts.plan,
                core.events_after(0),
                &parts.limiter,
                Arc::clone(&waited),
                place,
            );
            self.bisecting = Some(Bisecting {
                thread,
                run,
                waited: Some(waited),
            });
        }
    }

    /// Records the guilty unit and starts its revert, checked with the steps of the other merges.
    fn roll_back(&mut self, core: &mut Core, parts: &FeedParts, runs: &FullRuns, number: u64, guilty: Guilty) {
        let Guilty {
            unit, change, probes, ..
        } = guilty;
        let data = json!({"snapshot": number, "unit": unit, "commit": change, "probes": probes});
        record(core, program_event(parts, "snapshot_bisected", &unit, data));
        self.revert(core, parts, runs, number, unit, change);
    }

    /// Journals one more try of the rollback of `unit` for the red `number` and starts it; false when
    /// the setting device_loss_retries allows no more, or the try cannot be journaled (R-064).
    fn revert_again(
        &mut self,
        core: &mut Core,
        parts: &FeedParts,
        runs: &FullRuns,
        number: u64,
        unit: &str,
        change: &str,
    ) -> bool {
        let done = rollback_tries(core, &parts.project.name, number);
        if done >= device_loss_retries(core.events_after(0), &parts.project.name) {
            return false;
        }
        let needs = needs_of_all(&parts.plan, &others_than(runs, unit));
        let next = place_fit(&self.fleet, local_os(), done + 1, self.capacity.as_ref(), &needs);
        let data = json!({"snapshot": number, "try": done + 1});
        let mut event = program_event(parts, "rollback_retried", unit, data);
        event.device = Some(device_name(next.as_deref()).to_owned());
        if let Err(error) = core.record(event) {
            eprintln!("kapel: an event is not recorded: {error}");
            return false;
        }
        self.revert(core, parts, runs, number, unit.to_owned(), change.to_owned());
        true
    }

    /// Starts the revert of the guilty merge `change` of `unit`; the tries of the red `number` that
    /// the journal holds place its gate on this device or on a device of the fleet (R-064).
    fn revert(
        &mut self,
        core: &mut Core,
        parts: &FeedParts,
        runs: &FullRuns,
        number: u64,
        unit: String,
        change: String,
    ) {
        let tries = rollback_tries(core, &parts.project.name, number);
        let others = others_than(runs, &unit);
        let needs = needs_of_all(&parts.plan, &others);
        let place = place_fit(&self.fleet, local_os(), tries, self.capacity.as_ref(), &needs);
        // The plan check of the guilty unit must not judge its own revert, even when the unit is done.
        let mut plan = parts.plan.clone();
        plan.units.retain(|other| other.id != unit);
        let steps = full_steps(&parts.project, &plan, &others, core.events_after(0));
        let ask = MergeAsk {
            project: parts.project.name.clone(),
            repo: parts.repo.clone(),
            folder: parts
                .units
                .join(format!("rollback-{unit}-{}-{tries}", std::process::id())),
            main_branch: parts.project.main_branch.clone(),
            env_version: parts.project.env_version.clone(),
            unit: unit.clone(),
            change: String::new(),
            code_map: parts.project.code_map.as_ref().map(PathBuf::from),
            base: None,
            prepared: Default::default(),
            suites: Suites::of(&parts.project, core.events_after(0)),
            trailers: None,
            from_journal: quarantined(core.events_after(0), &parts.project.name),
        };
        let device = device_name(place.as_deref());
        let run = noted(gaterun::begin_revert(core, &parts.project.name, &unit, device));
        let thread = spawn_rollback(ask, &unit, &change, steps, parts.limiter.clone(), place);
        self.rolling = Some((unit, change, run, thread));
    }

    fn finish(&mut self, core: &mut Core, parts: &FeedParts, going: Going) -> Vec<Signal> {
        let _part = kapel_core::turnmark::part("full finish");
        let project = &parts.project.name;
        let Going {
            number,
            run,
            head,
            units,
            steps,
            thread,
            seen,
            ..
        } = going;
        let mut red = Vec::new();
        let outcome = thread.join().map_or(RunOutcome::NoResult, |run| {
            record_full_crashes(core, project, &units, seen, &run.crashed);
            record_missing_tools(core, project, &run.missing_tools);
            note_missed_steps(core, project, &run.missing_tools, &run.gate);
            withdraw_found_tools(core, project, &run.gate);
            for name in run.gate.failed_steps() {
                let command = steps.iter().find(|step| step.name == name).map(|step| step.run.clone());
                red.push(RedStep {
                    name: name.to_owned(),
                    run: command.unwrap_or_default(),
                });
            }
            run.gate.outcome()
        });
        if let Err(error) = record_full_run_finished(core, project, run, outcome) {
            eprintln!("kapel: an event is not recorded: {error}");
        }
        let written = match outcome {
            RunOutcome::Green => {
                let versions = (&mut self.unpublished, &mut self.unkept);
                return green(core, parts, number, &head, units, false, versions);
            }
            RunOutcome::Red => snapshot_red_steps(core, project, number, &head, &units, &red),
            RunOutcome::NoResult => full_run_no_result(core, project, number, &head, &units),
        };
        if let Err(error) = written {
            eprintln!("kapel: an event is not recorded: {error}");
        }
        if outcome == RunOutcome::NoResult {
            let done = full_tries(core, &parts.project.name, &head);
            if retry(core, parts, done, json!({"snapshot": number, "head": head})) {
                journal_retired(core, &parts.project.name, &parts.plan, &units);
                let steps = full_steps(&parts.project, &parts.plan, &units, core.events_after(0));
                self.going = Some(start(
                    core,
                    parts,
                    (&self.fleet, self.capacity.as_ref()),
                    number,
                    head,
                    units,
                    steps,
                ));
            } else {
                self.no_result = Some(head);
            }
        }
        Vec::new()
    }
}

/// The units merged since the last green snapshot, less `unit`: what the gate of its revert covers.
fn others_than(runs: &FullRuns, unit: &str) -> Vec<String> {
    let merged = runs.since_green.iter().map(|(merge, _)| merge.0.clone());
    merged.filter(|other| other != unit).collect()
}

/// The outcome of the gate of a checked revert; no result when no gate gave one.
fn revert_outcome(ran: &Ran) -> RunOutcome {
    match &ran.result {
        Ok(Checked::Merged { gate, .. }) => gate.outcome(),
        // `spawn_rollback` hands a red gate on as this error.
        Err(why) if why == "the merge gate is red" => RunOutcome::Red,
        _ => RunOutcome::NoResult,
    }
}

/// Enters one try of the full run of a snapshot into the run list and starts its thread; the number
/// of the try places it on this device or on a device of `fleet` (R-064).
fn start(
    core: &mut Core,
    parts: &FeedParts,
    (fleet, capacity): (&BTreeMap<String, Arc<RemoteRepo>>, Option<&Placer>),
    number: u64,
    head: String,
    units: Vec<String>,
    steps: Vec<Step>,
) -> Going {
    let seen = core.events_after(0).len();
    let started = steps.clone();
    let tries = full_tries(core, &parts.project.name, &head);
    let name = format!("full-{number}-{}-{tries}", std::process::id());
    let (repo, folder, limiter) = (parts.repo.clone(), parts.units.join(name), parts.limiter.clone());
    let project = parts.project.name.clone();
    let run = next_run_id(core.events_after(0));
    let needs = needs_of_all(&parts.plan, &units);
    let remote = place_fit(fleet, local_os(), tries, capacity, &needs);
    let device = device_name(remote.as_deref());
    let kind = full_kind(core, &project);
    if let Err(error) = record_full_run_started_on(core, &project, run, number, kind, device) {
        eprintln!("kapel: an event is not recorded: {error}");
    }
    let waited = Arc::new(AtomicBool::new(false));
    let flag = Arc::clone(&waited);
    let suites = Suites::of(&parts.project, core.events_after(0));
    let thread = match remote {
        Some(remote) => {
            let unit = format!("full-{number}");
            let ask = RemoteTry {
                repo,
                folder,
                head: head.clone(),
                reverts: Vec::new(),
                project,
                unit,
            };
            let journal = quarantined(core.events_after(0), &ask.project);
            spawn_remote_try(remote, ask, steps, limiter, flag, (suites, journal), fleet.clone())
        }
        None => {
            let journal = quarantined(core.events_after(0), &project);
            let job = (repo, folder, head.clone(), Vec::new());
            spawn_judged_run(job, steps, limiter, project, flag, ((suites, journal), fleet.clone()))
        }
    };
    Going {
        number,
        run,
        head,
        units,
        steps: started,
        thread,
        seen,
        waited: Some(waited),
    }
}

/// What a try of a full run, or a probe of a bisection, on another device is made of.
pub(crate) struct RemoteTry {
    pub(crate) repo: PathBuf,
    pub(crate) folder: PathBuf,
    pub(crate) head: String,
    /// The merge commits taken out of `head`.
    pub(crate) reverts: Vec<String>,
    pub(crate) project: String,
    /// The name the gate folder on the device is made from.
    pub(crate) unit: String,
}

/// Runs `steps` on the head less the reverts on `remote`, in a thread. Listed suites are first split into
/// their parts in a clone here, as for a merge gate; no clone, revert or sandbox gives no result (R-064, R-071).
pub(crate) fn spawn_remote_try(
    remote: Arc<RemoteRepo>,
    ask: RemoteTry,
    steps: Vec<Step>,
    limiter: Limiter,
    waited: Arc<AtomicBool>,
    (suites, journal): (Suites, FromJournal),
    fleet: BTreeMap<String, Arc<RemoteRepo>>,
) -> JoinHandle<GateRun> {
    std::thread::spawn(move || {
        if let Err(error) = create_unit_folder(&ask.repo, &ask.folder, "full-run", &ask.head) {
            eprintln!("kapel: no full run for {:?}: {error}", ask.head);
            return unrun(&steps, false);
        }
        let head = commit_reverts(&ask.folder, &ask.head, &ask.reverts)
            .inspect_err(|error| eprintln!("kapel: no run of {:?}, its revert failed: {error}", ask.head));
        let sandbox = merge_sandbox(crate::wingate::sandbox(), &ask.project, &ask.folder);
        let run = match (head, sandbox) {
            (Ok(head), Some(sandbox)) => {
                // The commit of the reverts is only in the clone.
                let job = SplitRun {
                    repo: &ask.folder,
                    folder: &ask.folder,
                    unit: &ask.unit,
                    commit: &head,
                    suites: &suites,
                    // A full run changes no file, so with a known red the linter excuses a red naming tracked files.
                    judge: KnownJudge::of(
                        journal.clone(),
                        journal
                            .known
                            .as_ref()
                            .map(|_| (tracked_files(&ask.folder), Some(Vec::new()))),
                    ),
                };
                run_over(
                    (Some(&remote), &fleet),
                    None,
                    (&job, &steps, (&limiter, &sandbox)),
                    &waited,
                )
            }
            _ => unrun(&steps, false),
        };
        // A failed removal must not change the result of the run.
        drop(std::fs::remove_dir_all(&ask.folder));
        crate::mergejob::remove_reports(&ask.folder);
        run
    })
}

/// The value of the setting `name` for the project, or its default.
fn setting(core: &Core, project: &str, name: &str) -> u64 {
    settings_from_events(core.events_after(0), project)
        .ok()
        .and_then(|settings| settings.get(name))
        .or_else(|| Settings::default_of(name))
        .unwrap_or_default()
}

/// Short when the last finished full run of the project took at most short_run_seconds, else long (R-049).
fn full_kind(core: &Core, project: &str) -> RunKind {
    let limit_ms = setting(core, project, "short_run_seconds").saturating_mul(1000);
    match last_full_run_ms(core.events_after(0), project) {
        Some(took) if took <= limit_ms => RunKind::Short,
        _ => RunKind::Long,
    }
}

/// The further tries of the full run of `head` that the journal holds after its last green or red result.
fn full_tries(core: &Core, project: &str, head: &str) -> u64 {
    let events = core.events_after(0).iter().map(|r| r.event());
    events.filter(|e| e.project == project).fold(0, |done, event| {
        let of_head = event.data.as_ref().is_some_and(|data| data["head"] == head);
        match event.kind.as_str() {
            "snapshot_green" | "snapshot_red" if of_head => 0,
            "full_run_retried" if of_head => done + 1,
            _ => done,
        }
    })
}

/// The further tries of the bisection of the red snapshot `number` that the journal holds.
fn bisect_tries(core: &Core, project: &str, number: u64) -> u64 {
    let events = core.events_after(0).iter().map(|r| r.event());
    let retried = events.filter(|e| e.project == project && e.kind == "full_run_retried");
    let data = retried.filter_map(|e| e.data.as_ref());
    data.filter(|data| data["bisection"] == true && data["snapshot"] == number)
        .fold(0, |done, _| done + 1)
}

/// The further tries of the rollback for the red snapshot `number` that the journal holds.
fn rollback_tries(core: &Core, project: &str, number: u64) -> u64 {
    let events = core.events_after(0).iter().map(|r| r.event());
    let retried = events.filter(|e| e.project == project && e.kind == "rollback_retried");
    let own = retried.filter(|e| e.data.as_ref().is_some_and(|data| data["snapshot"] == number));
    own.fold(0, |done, _| done + 1)
}

/// Journals one more try, described by `data`, of what gave no result, after `done` further tries; false when
/// the setting device_loss_retries allows no more, or the try cannot be journaled (R-064).
fn retry(core: &mut Core, parts: &FeedParts, done: u64, mut data: serde_json::Value) -> bool {
    if done >= device_loss_retries(core.events_after(0), &parts.project.name) {
        return false;
    }
    data["try"] = json!(done + 1);
    let mut event = program_event(parts, "full_run_retried", "", data);
    event.unit = None;
    let written = core.record(event);
    if let Err(error) = &written {
        eprintln!("kapel: an event is not recorded: {error}");
    }
    written.is_ok()
}

/// Marks the snapshot green and publishes the version of its head; each of its units then gets its green full run.
fn green(
    core: &mut Core,
    parts: &FeedParts,
    number: u64,
    head: &str,
    units: Vec<String>,
    reused: bool,
    versions: (&mut Option<String>, &mut Vec<(Version, Instant)>),
) -> Vec<Signal> {
    let _part = kapel_core::turnmark::part("full green");
    if let Err(error) = snapshot_green(core, &parts.project.name, number, head, &units, reused) {
        eprintln!("kapel: an event is not recorded: {error}");
        return Vec::new();
    }
    publish(core, parts, head, versions);
    units
        .into_iter()
        .map(|unit| Signal::FullRun { unit, green: true })
        .collect()
}

/// Publishes the version of `commit`; a refusal that leaves no journal fault is kept in `unpublished`.
fn publish(
    core: &mut Core,
    parts: &FeedParts,
    commit: &str,
    (unpublished, unkept): (&mut Option<String>, &mut Vec<(Version, Instant)>),
) {
    let (name, repo) = (&parts.project.name, &parts.repo);
    if !published(core, &parts.plan, name, repo, commit, &parts.limiter, unkept) && core.journal_fault().is_none() {
        *unpublished = Some(commit.to_owned());
    }
}

/// Journals the wait of a run for the busy limiter once its flag is set, and drops the flag (R-072).
fn journal_wait(core: &mut Core, parts: &FeedParts, waited: &mut Option<Arc<AtomicBool>>, data: serde_json::Value) {
    if waited.as_ref().is_some_and(|flag| flag.load(Ordering::Acquire)) {
        *waited = None;
        let mut event = program_event(parts, "run_waits", "", data);
        event.unit = None;
        record(core, event);
    }
}

/// A failed write is only printed, the fault stays set in the core (R-041).
fn noted<T>(written: Result<T, CoreError>) -> Option<T> {
    let print = |error: &CoreError| eprintln!("kapel: an event is not recorded: {error}");
    written.inspect_err(print).ok()
}

/// Records an event; a failed write is only printed, the fault stays set in the core.
fn record(core: &mut Core, event: Event) {
    if let Err(error) = core.record(event) {
        eprintln!("kapel: an event is not recorded: {error}");
    }
}

#[cfg(all(test, target_os = "linux"))]
mod tests {
    use super::*;
    use crate::host::Host;
    use crate::mergejob::tests::Temp;
    use crate::runmirror::RunMirror;
    use kapel_journal::state::STATUS_KIND;
    use kapel_wire::fullrun::snapshot_red;
    use kapel_wire::inbox::waiting_from_events;
    use std::time::Duration;

    type Outcome = Result<(), Box<dyn std::error::Error>>;

    const PROJECT: &str = r#"
        name = "demo"
        plan = "plan.toml"
        requirements = "requirements.md"
        main_branch = "main"
        units_folder = "units"
        required_systems = ["linux"]
        env_version = "1"
        gate = [{ name = "shared", run = "test -f shared", timeout = 60 }]
        roles = { executor = { model = "a", effort = "medium" }, reviewer = { model = "b", effort = "high" } }
    "#;

    /// A journal with a red snapshot of the merged `U-1`, whose plan check is `check`, and of the
    /// innocent `U-2` merged on top of it when `later`; the runner advances until an event of the kind `last` is written.
    fn red(
        label: &str,
        check: &str,
        later: bool,
        last: &str,
    ) -> Result<(Temp, FeedParts, Core, FullRunner), Box<dyn std::error::Error>> {
        let temp = Temp::forked(label, "unit.rs")?;
        let old = temp.git(&["rev-parse", "main"])?;
        temp.git(&["merge", "--no-ff", "-q", "-m", "Merge U-1", "unit/U-1"])?;
        let mut head = temp.git(&["rev-parse", "main"])?;
        let mut moves = vec![("U-1", old, head.clone())];
        if later {
            temp.git(&["checkout", "-q", "-b", "unit/U-2"])?;
            std::fs::write(temp.0.join("repo/other"), "other")?;
            temp.git(&["add", "other"])?;
            temp.git(&["commit", "-q", "-m", "other"])?;
            temp.git(&["checkout", "-q", "main"])?;
            temp.git(&["merge", "--no-ff", "-q", "-m", "Merge U-2", "unit/U-2"])?;
            let first = std::mem::replace(&mut head, temp.git(&["rev-parse", "main"])?);
            moves.push(("U-2", first, head.clone()));
        }
        let plan = format!(
            "wave = 1\n[[unit]]\nid = \"U-1\"\nitem = \"P-1\"\ntitle = \"t\"\nfiles = []\nsize = 1\nwhat = \"w\"\ncheck = \"{check}\"\n[[unit]]\nid = \"U-2\"\nitem = \"P-1\"\ntitle = \"t\"\nfiles = []\nsize = 1\nwhat = \"w\"\ncheck = \"test -f other\""
        );
        let parts = FeedParts {
            repo: temp.0.join("repo"),
            units: temp.0.join("units"),
            project: kapel_project::localproject::parse_project(PROJECT)?,
            plan: kapel_plan::parse_plan(&plan).map_err(|error| format!("{error:?}"))?,
            host: Arc::new(Host::new()?),
            limiter: toml::from_str("")?,
            assumed: None,
        };
        let mut core = Core::open(&temp.0.join("journal.jsonl"))?;
        let mut units = Vec::new();
        for (unit, old, new) in moves {
            let moved = json!({"units": [unit], "old": old, "new": new});
            record(&mut core, program_event(&parts, "main_move_started", unit, moved));
            let merged = json!({"status": kapel_model::UnitStatus::Merged});
            record(&mut core, program_event(&parts, STATUS_KIND, unit, merged));
            units.push(unit.to_owned());
        }
        snapshot_red(&mut core, &parts.project.name, 1, &head, &units)?;
        let mut runner = FullRunner::default();
        let deadline = Instant::now() + Duration::from_secs(60);
        while !core.events_after(0).iter().any(|r| r.event().kind == last) && Instant::now() < deadline {
            assert!(runner.advance(&mut core, &parts).is_empty());
            std::thread::sleep(Duration::from_millis(10));
        }
        Ok((temp, parts, core, runner))
    }

    /// A journal with the merged `U-1` and no snapshot yet, for a project and the limiter script `script`.
    fn merged(label: &str, project: &str, script: &str) -> Result<(Temp, FeedParts, Core), Box<dyn std::error::Error>> {
        let temp = Temp::forked(label, "unit.rs")?;
        let old = temp.git(&["rev-parse", "main"])?;
        temp.git(&["merge", "--no-ff", "-q", "-m", "Merge U-1", "unit/U-1"])?;
        let head = temp.git(&["rev-parse", "main"])?;
        let calls = temp.0.join("calls").to_string_lossy().into_owned();
        let limiter = json!({"limiter": ["bash", "-c", script, calls]});
        let parts = FeedParts {
            repo: temp.0.join("repo"),
            units: temp.0.join("units"),
            project: kapel_project::localproject::parse_project(project)?,
            plan: kapel_plan::parse_plan("wave = 1").map_err(|error| format!("{error:?}"))?,
            host: Arc::new(Host::new()?),
            limiter: serde_json::from_value(limiter)?,
            assumed: None,
        };
        let mut core = Core::open(&temp.0.join("journal.jsonl"))?;
        let moved = json!({"units": ["U-1"], "old": old, "new": head});
        record(&mut core, program_event(&parts, "main_move_started", "U-1", moved));
        let merged = json!({"status": kapel_model::UnitStatus::Merged});
        record(&mut core, program_event(&parts, STATUS_KIND, "U-1", merged));
        Ok((temp, parts, core))
    }

    /// The data of the events of the kind `kind`.
    fn of_kind(core: &Core, kind: &str) -> Vec<serde_json::Value> {
        let events = core.events_after(0).iter().map(|r| r.event());
        events
            .filter(|e| e.kind == kind)
            .filter_map(|e| e.data.clone())
            .collect()
    }

    #[test]
    fn a_second_advance_on_an_unchanged_journal_does_not_fold_again() -> Outcome {
        let (temp, parts, _merged) = merged("fullrun-quiet", PROJECT, "exit 1")?;
        let mut core = Core::open(&temp.0.join("empty.jsonl"))?;
        let mut runner = FullRunner::default();
        runner.advance(&mut core, &parts);
        let first = runner.folds;
        assert_eq!(first, 1);
        runner.advance(&mut core, &parts);
        assert_eq!(runner.folds, first);
        core.record_owner_command("go", &json!({}))?;
        runner.advance(&mut core, &parts);
        assert_eq!(runner.folds, first + 1);
        Ok(())
    }

    #[test]
    fn an_advance_on_an_idle_runner_leaves_no_part_standing() -> Outcome {
        let (_temp, parts, mut core) = merged("fullrun-idle-marks", PROJECT, "exit 1")?;
        let mut runner = FullRunner::default();
        let outer = kapel_core::turnmark::part("idle-full-test");
        runner.advance(&mut core, &parts);
        let stand = kapel_core::turnmark::Marker::global().stand();
        assert!(
            stand
                .iter()
                .filter(|(name, _)| name.starts_with("idle-full-test"))
                .all(|(name, _)| name == "idle-full-test")
        );
        drop(outer);
        Ok(())
    }

    #[test]
    fn a_green_snapshot_without_a_version_gets_exactly_one_on_the_next_advance() -> Outcome {
        let (temp, parts, mut core) = merged("fullrun-unversioned", PROJECT, "exit 1")?;
        let head = temp.git(&["rev-parse", "main"])?;
        let done = json!({"status": kapel_model::UnitStatus::Done});
        record(&mut core, program_event(&parts, STATUS_KIND, "U-1", done));
        snapshot_green(&mut core, "demo", 1, &head, &["U-1".to_owned()], false)?;
        let mut runner = FullRunner::default();
        for _ in 0..3 {
            assert!(runner.advance(&mut core, &parts).is_empty());
            let versions = of_kind(&core, "version_published");
            assert_eq!(versions.len(), 1);
            assert_eq!(versions[0]["commit"], json!(head));
        }
        Ok(())
    }

    #[test]
    fn a_failed_version_publish_is_not_tried_again_by_the_same_runner() -> Outcome {
        let (temp, parts, mut core) = merged("fullrun-unpublished", PROJECT, "exit 1")?;
        let head = temp.git(&["rev-parse", "main"])?;
        let done = json!({"status": kapel_model::UnitStatus::Done});
        record(&mut core, program_event(&parts, STATUS_KIND, "U-1", done));
        let mut unreadable = program_event(&parts, "version_published", "", json!({}));
        unreadable.unit = None;
        record(&mut core, unreadable);
        snapshot_green(&mut core, "demo", 1, &head, &["U-1".to_owned()], false)?;
        let mut runner = FullRunner::default();
        for _ in 0..2 {
            assert!(runner.advance(&mut core, &parts).is_empty());
            assert_eq!(runner.unpublished.as_ref(), Some(&head));
            assert_eq!(of_kind(&core, "version_published"), [json!({})]);
            assert!(core.journal_fault().is_none());
        }
        // A journal where the publish would pass: only the memory of the runner holds it back.
        let mut readable = Core::open(&temp.0.join("readable.jsonl"))?;
        snapshot_green(&mut readable, "demo", 1, &head, &["U-1".to_owned()], false)?;
        assert!(runner.advance(&mut readable, &parts).is_empty());
        assert!(of_kind(&readable, "version_published").is_empty());
        assert_eq!(runner.unpublished.as_ref(), Some(&head));
        assert!(readable.journal_fault().is_none());
        Ok(())
    }

    #[test]
    fn a_busy_release_check_waits_and_a_new_runner_on_the_journal_tries_it_again() -> Outcome {
        // Busy for the first call, then it runs the command it is given.
        let script = r#"echo >> "$0"; [ "$(wc -l < "$0")" -gt 1 ] || exit 78; exec "$@""#;
        let cases = [
            ("kept", "true", 1),
            ("red", "false", 0),
            ("missing", "echo 'file: dist/none'", 0),
        ];
        for (label, check, kept) in cases {
            let (temp, parts, mut core) = merged(&format!("fullrun-release-{label}"), PROJECT, script)?;
            let head = temp.git(&["rev-parse", "main"])?;
            let check = format!("#kapel step: release\n{check}");
            crate::wire_versions::tests::with_system(&mut core, "demo", "all", &check)?;
            let done = json!({"status": kapel_model::UnitStatus::Done});
            record(&mut core, program_event(&parts, STATUS_KIND, "U-1", done));
            snapshot_green(&mut core, "demo", 1, &head, &["U-1".to_owned()], false)?;
            let mut runner = FullRunner::default();
            // Passes 1 and 2 are close together; a new runner takes over before the passes 3 and 4.
            for (pass, count) in [(1, 0), (2, 0), (3, kept), (4, kept)] {
                if pass > 2 {
                    runner = FullRunner::default();
                }
                assert!(runner.advance(&mut core, &parts).is_empty());
                assert_eq!(of_kind(&core, "release_files_kept").len(), count, "{label} {pass}");
                assert_eq!(runner.unkept.len(), usize::from(pass < 3), "{label} {pass}");
            }
            assert_eq!(of_kind(&core, "release_files_deferred").len(), 1);
            let failed = of_kind(&core, "release_files_failed");
            assert_eq!(failed.len(), 1 - kept);
            assert!(failed.iter().all(|data| data["reason"].is_string()), "{failed:?}");
            if label == "missing" {
                assert!(failed[0].to_string().contains("dist/none"), "{failed:?}");
            }
            // One busy call and one that ran the check: nothing is tried after it.
            assert_eq!(std::fs::read_to_string(temp.0.join("calls"))?.lines().count(), 2);
        }
        Ok(())
    }

    #[test]
    fn a_limiter_busy_twice_gives_a_green_full_run_and_one_wait_event() -> Outcome {
        let heavy = PROJECT.replace("timeout = 60 }", "timeout = 60, heavy = true }");
        // Busy for the first two calls, then it runs the command it is given.
        let script = r#"echo >> "$0"; [ "$(wc -l < "$0")" -gt 2 ] || exit 78; exec "$@""#;
        let (_temp, parts, mut core) = merged("fullrun-busy", &heavy, script)?;
        let mut runner = FullRunner::default();
        let deadline = Instant::now() + Duration::from_secs(60);
        let mut signals = Vec::new();
        while signals.is_empty() && Instant::now() < deadline {
            signals = runner.advance(&mut core, &parts);
            std::thread::sleep(Duration::from_millis(10));
        }
        assert!(matches!(&signals[..], [Signal::FullRun { unit, green: true }] if unit == "U-1"));
        let events = core.events_after(0).iter().map(|r| r.event());
        let waits: Vec<_> = events.filter(|e| e.kind == "run_waits").collect();
        let [wait] = waits[..] else {
            return Err(format!("{} run_waits events", waits.len()).into());
        };
        assert_eq!((wait.project.as_str(), &wait.unit), ("demo", &None));
        assert_eq!(wait.data, Some(json!({"reason": "limiter busy", "snapshot": 1})));
        Ok(())
    }

    #[test]
    fn a_bisection_that_waits_for_a_busy_limiter_gives_one_wait_event() -> Outcome {
        let heavy = PROJECT.replace("timeout = 60 }", "timeout = 60, heavy = true }");
        // Busy for the first two calls, then it runs the command it is given.
        let script = r#"echo >> "$0"; [ "$(wc -l < "$0")" -gt 2 ] || exit 78; exec "$@""#;
        let (temp, parts, mut core) = merged("fullrun-bisect-busy", &heavy, script)?;
        let head = temp.git(&["rev-parse", "main"])?;
        snapshot_red(&mut core, "demo", 1, &head, &["U-1".to_owned()])?;
        let mut runner = FullRunner::default();
        let deadline = Instant::now() + Duration::from_secs(60);
        while of_kind(&core, "snapshot_unreproduced").is_empty() && Instant::now() < deadline {
            assert!(runner.advance(&mut core, &parts).is_empty());
            std::thread::sleep(Duration::from_millis(10));
        }
        assert_eq!(of_kind(&core, "snapshot_unreproduced").len(), 1);
        let events = core.events_after(0).iter().map(|r| r.event());
        let waits: Vec<_> = events.filter(|e| e.kind == "run_waits").collect();
        let [wait] = waits[..] else {
            return Err(format!("{} run_waits events", waits.len()).into());
        };
        assert_eq!((wait.project.as_str(), &wait.unit), ("demo", &None));
        let data = json!({"reason": "limiter busy", "snapshot": 1, "gate": "bisection"});
        assert_eq!(wait.data, Some(data));
        Ok(())
    }

    #[test]
    fn a_red_full_run_records_its_red_steps_with_their_commands_and_not_the_green_ones() -> Outcome {
        let two = PROJECT.replace(
            "timeout = 60 }]",
            r#"timeout = 60 }, { name = "broken", run = "test ! -f unit.rs", timeout = 60 }]"#,
        );
        let (_temp, parts, mut core) = merged("fullrun-red-steps", &two, r#"exec "$@""#)?;
        let mut runner = FullRunner::default();
        let deadline = Instant::now() + Duration::from_secs(60);
        while of_kind(&core, "snapshot_red").is_empty() && Instant::now() < deadline {
            assert!(runner.advance(&mut core, &parts).is_empty());
            std::thread::sleep(Duration::from_millis(10));
        }
        let red = json!([{"name": "broken", "run": "test ! -f unit.rs"}]);
        assert_eq!(of_kind(&core, "snapshot_red")[0]["steps"], red);
        Ok(())
    }

    #[test]
    fn a_full_run_is_in_the_run_list_first_long_then_short() -> Outcome {
        let (temp, parts, mut core) = merged("fullrun-listed", PROJECT, "exit 1")?;
        let head = temp.git(&["rev-parse", "main"])?;
        let pool = kapel_device::Pool::new();
        let mut mirror = RunMirror::from_events(core.events_after(0), "demo");
        let mut runner = FullRunner::default();
        for (number, kind) in [(1, RunKind::Long), (2, RunKind::Short)] {
            let before = core.events_after(0).len();
            assert!(runner.advance(&mut core, &parts).is_empty());
            let events = core.events_after(0);
            let queued = events.iter().skip(before).position(|r| r.event().kind == "run_queued");
            let waiting = RunMirror::from_events(&events[..=before + queued.ok_or("not queued")?], "demo");
            let listed: Vec<_> = waiting.list.runs().iter().map(|r| (r.id, r.kind)).collect();
            assert_eq!(listed, [(RunId(number), kind)]);
            mirror.follow(&mut core, &pool)?;
            assert_eq!(mirror.list.running_on("local"), [RunId(number)]);
            let deadline = Instant::now() + Duration::from_secs(60);
            while runner.advance(&mut core, &parts).is_empty() && Instant::now() < deadline {
                std::thread::sleep(Duration::from_millis(10));
            }
            mirror.follow(&mut core, &pool)?;
            assert!(mirror.list.running_on("local").is_empty() && mirror.list.runs().is_empty());
            let moved = json!({"units": ["U-2"], "old": head, "new": head});
            record(&mut core, program_event(&parts, "main_move_started", "U-2", moved));
            let status = json!({"status": kapel_model::UnitStatus::Merged});
            record(&mut core, program_event(&parts, STATUS_KIND, "U-2", status));
        }
        let data = |number: u64, kind: &str| json!({"snapshot": number, "kind": kind});
        assert_eq!(of_kind(&core, "run_queued"), [data(1, "long"), data(2, "short")]);
        let events = core.events_after(0).iter().map(|r| r.event());
        let ends: Vec<_> = events.filter(|e| e.kind == "run_finished").map(|e| e.outcome).collect();
        assert_eq!(ends, [Some(RunOutcome::Green); 2]);
        Ok(())
    }

    #[test]
    fn a_full_run_with_no_result_once_is_repeated_and_then_green() -> Outcome {
        let heavy = PROJECT.replace("timeout = 60 }", "timeout = 60, heavy = true }");
        // The first call ends like a timeout, which is no result.
        let script = r#"echo >> "$0"; [ "$(wc -l < "$0")" -gt 1 ] || exit 124; exec "$@""#;
        let (temp, parts, mut core) = merged("fullrun-once", &heavy, script)?;
        let mut runner = FullRunner::default();
        let deadline = Instant::now() + Duration::from_secs(60);
        let mut signals = Vec::new();
        while signals.is_empty() && Instant::now() < deadline {
            signals = runner.advance(&mut core, &parts);
            std::thread::sleep(Duration::from_millis(10));
        }
        assert!(matches!(&signals[..], [Signal::FullRun { unit, green: true }] if unit == "U-1"));
        assert_eq!(of_kind(&core, "full_run_no_result").len(), 1);
        let head = temp.git(&["rev-parse", "main"])?;
        let retried = json!({"snapshot": 1, "head": head, "try": 1});
        assert_eq!(of_kind(&core, "full_run_retried"), [retried]);
        assert_eq!(of_kind(&core, "snapshot_taken").len(), 1);
        Ok(())
    }

    #[test]
    fn a_full_run_with_no_result_here_is_green_on_a_device() -> Outcome {
        use crate::remoteclone::tests::{Fixture, LOCAL_SH};
        let heavy = PROJECT.replace("timeout = 60 }", "timeout = 60, heavy = true }");
        // Every heavy run on this device ends like a timeout, which is no result.
        let (temp, parts, mut core) = merged("fullrun-device", &heavy, "exit 124")?;
        let fixture = Fixture::new("fullrun-device", LOCAL_SH);
        let fleet = BTreeMap::from([("dev-a".to_owned(), Arc::new(fixture.remote()))]);
        let mut runner = FullRunner {
            fleet,
            ..FullRunner::default()
        };
        let deadline = Instant::now() + Duration::from_secs(60);
        let mut signals = Vec::new();
        while signals.is_empty() && Instant::now() < deadline {
            signals = runner.advance(&mut core, &parts);
            std::thread::sleep(Duration::from_millis(10));
        }
        assert!(matches!(&signals[..], [Signal::FullRun { unit, green: true }] if unit == "U-1"));
        let head = temp.git(&["rev-parse", "main"])?;
        assert_eq!(fold(&core, "demo").last_green_head, Some(head));
        let events = core.events_after(0).iter().map(|r| r.event());
        let runs = events.filter(|e| e.kind == "run_started" || e.kind == "run_finished");
        let devices: Vec<_> = runs.filter_map(|e| e.device.as_deref()).collect();
        assert_eq!(devices, ["local", "local", "dev-a", "dev-a"]);
        Ok(())
    }

    #[test]
    fn a_full_run_placed_here_moves_to_a_fleet_device_when_the_local_limiter_is_always_busy() -> Outcome {
        use crate::remoteclone::tests::{Fixture, LOCAL_SH};
        let heavy = PROJECT.replace("timeout = 60 }", "timeout = 60, heavy = true }");
        let (temp, parts, mut core) = merged("fullrun-busy-local", &heavy, "exit 78")?;
        let fixture = Fixture::new("fullrun-busy-local", LOCAL_SH);
        let fleet = BTreeMap::from([("dev-a".to_owned(), Arc::new(fixture.remote()))]);
        let mut runner = FullRunner {
            fleet,
            ..FullRunner::default()
        };
        let deadline = Instant::now() + Duration::from_secs(60);
        let mut signals = Vec::new();
        while signals.is_empty() && Instant::now() < deadline {
            signals = runner.advance(&mut core, &parts);
            std::thread::sleep(Duration::from_millis(10));
        }
        assert!(matches!(&signals[..], [Signal::FullRun { unit, green: true }] if unit == "U-1"));
        assert!(of_kind(&core, "full_run_no_result").is_empty());
        let head = temp.git(&["rev-parse", "main"])?;
        assert_eq!(fold(&core, "demo").last_green_head, Some(head));
        Ok(())
    }

    #[test]
    fn a_remote_try_excuses_only_by_a_known_red_and_never_a_lint_red_by_the_quarantine() -> Outcome {
        use crate::remoteclone::tests::{Fixture, LOCAL_SH};
        let fixture = Fixture::new("remote-try-judged", LOCAL_SH);
        let (head, repo) = (fixture.commit(), fixture.0.join("repo"));
        let step = Step {
            name: "lint".into(),
            run: "echo 'test-outcome: a | fail'; echo 'warning: crlf.txt'; false".into(),
            heavy: false,
            timeout_secs: 60,
        };
        let known = kapel_gate::knownred::KnownRed::from_names(&["a".to_owned()]);
        let by_known = FromJournal {
            known: Some(known),
            ..FromJournal::default()
        };
        let by_quarantine = FromJournal {
            quarantined: Some(vec!["b".to_owned()]),
            ..FromJournal::default()
        };
        let remote = Arc::new(fixture.remote());
        for (journal, want) in [(by_known, RunOutcome::Green), (by_quarantine, RunOutcome::Red)] {
            let ask = RemoteTry {
                repo: repo.clone(),
                folder: fixture.0.join("try"),
                head: head.clone(),
                reverts: Vec::new(),
                project: "demo".to_owned(),
                unit: "full-run".to_owned(),
            };
            let (steps, limiter) = (vec![step.clone()], Limiter::default());
            let waited = Arc::new(AtomicBool::new(false));
            let spawned = spawn_remote_try(
                remote.clone(),
                ask,
                steps,
                limiter,
                waited,
                (Suites::default(), journal),
                Default::default(),
            );
            let run = spawned.join().map_err(|_| "the try panicked")?;
            assert_eq!(run.gate.outcome(), want);
        }
        Ok(())
    }

    #[test]
    fn a_busy_fleet_device_in_the_offer_is_skipped_by_the_first_full_run_retry() -> Outcome {
        use crate::placer::Offer;
        use crate::remoteclone::tests::{Fixture, LOCAL_SH};
        use kapel_runs::device::DeviceView;
        let heavy = PROJECT.replace("timeout = 60 }", "timeout = 60, heavy = true }");
        let (_temp, parts, mut core) = merged("fullrun-busy", &heavy, "exit 124")?;
        let fixture = Fixture::new("fullrun-busy", LOCAL_SH);
        let busy = DeviceView {
            name: "dev-a".to_owned(),
            os: kapel_runs::run::Os::Linux,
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
        let mut runner = FullRunner {
            fleet,
            capacity: Some(placer),
            ..FullRunner::default()
        };
        let started = |core: &Core| {
            let events = core.events_after(0).iter().map(|r| r.event());
            let runs = events.filter(|e| e.kind == "run_started");
            runs.map(|e| e.device.clone()).collect::<Vec<_>>()
        };
        let deadline = Instant::now() + Duration::from_secs(60);
        while started(&core).len() < 2 && Instant::now() < deadline {
            runner.advance(&mut core, &parts);
            std::thread::sleep(Duration::from_millis(10));
        }
        assert_eq!(started(&core)[1].as_deref(), Some("local"));
        Ok(())
    }

    #[test]
    fn a_full_run_and_a_bisection_that_never_give_a_result_stop_after_the_limit() -> Outcome {
        let heavy = PROJECT.replace("timeout = 60 }", "timeout = 60, heavy = true }");
        // Every call ends like a timeout.
        let (temp, parts, mut core) = merged("fullrun-never", &heavy, "exit 124")?;
        let mut runner = FullRunner::default();
        let mut until = |core: &mut Core, kind: &str, count: usize| {
            let deadline = Instant::now() + Duration::from_secs(60);
            while of_kind(core, kind).len() < count && Instant::now() < deadline {
                assert!(runner.advance(core, &parts).is_empty());
                std::thread::sleep(Duration::from_millis(10));
            }
            let written = core.events_after(0).len();
            assert!(runner.advance(core, &parts).is_empty());
            assert!(runner.going.is_none() && runner.bisecting.is_none());
            assert_eq!(core.events_after(0).len(), written);
        };
        let head = temp.git(&["rev-parse", "main"])?;
        let full = |try_: u64| json!({"snapshot": 1, "head": head, "try": try_});
        until(&mut core, "full_run_no_result", 3);
        assert_eq!(of_kind(&core, "full_run_retried"), [full(1), full(2)]);
        assert!(of_kind(&core, "snapshot_red").is_empty());
        snapshot_red(&mut core, &parts.project.name, 2, &head, &["U-1".to_owned()])?;
        until(&mut core, "snapshot_bisect_failed", 3);
        let bisection = |try_: u64| json!({"snapshot": 2, "bisection": true, "try": try_});
        assert_eq!(of_kind(&core, "full_run_retried")[2..], [bisection(1), bisection(2)]);
        assert_eq!(of_kind(&core, "snapshot_bisect_failed")[2]["reason"], "Inconclusive");
        Ok(())
    }

    #[test]
    fn a_bisection_with_no_result_here_finds_the_guilty_unit_on_a_device() -> Outcome {
        use crate::remoteclone::tests::{Fixture, LOCAL_SH};
        let heavy = PROJECT.replace("test -f shared", "test ! -f unit.rs");
        let heavy = heavy.replace("timeout = 60 }", "timeout = 60, heavy = true }");
        // Every heavy run on this device ends like a timeout, which is no result.
        let (temp, parts, mut core) = merged("fullrun-bisect-device", &heavy, "exit 124")?;
        let head = temp.git(&["rev-parse", "main"])?;
        snapshot_red(&mut core, "demo", 1, &head, &["U-1".to_owned()])?;
        // The stand-in ssh notes every command it is given.
        let noting = format!(r#"for last; do :; done; printf '%s\n' "$last" >> "$0.log"; {LOCAL_SH}"#);
        let fixture = Fixture::new("fullrun-bisect-device", &noting);
        let fleet = BTreeMap::from([("dev-a".to_owned(), Arc::new(fixture.remote()))]);
        let mut runner = FullRunner {
            fleet,
            ..FullRunner::default()
        };
        let deadline = Instant::now() + Duration::from_secs(60);
        while of_kind(&core, "snapshot_bisected").is_empty() && Instant::now() < deadline {
            assert!(runner.advance(&mut core, &parts).is_empty());
            std::thread::sleep(Duration::from_millis(10));
        }
        assert_eq!(of_kind(&core, "snapshot_bisected")[0]["unit"], "U-1");
        let retried = json!({"snapshot": 1, "bisection": true, "try": 1});
        assert_eq!(of_kind(&core, "full_run_retried"), [retried]);
        // One merge needs one probe, and the step of the second try reached the device.
        let log = std::fs::read_to_string(fixture.0.join("ssh.log"))?;
        let steps = log
            .lines()
            .filter(|line| line.contains("/gate-bisect-") && line.contains("test ! -f unit.rs"));
        assert_eq!(steps.count(), 1, "{log}");
        Ok(())
    }

    #[test]
    fn a_restart_keeps_the_count_of_the_tries_of_a_full_run_and_of_a_bisection() -> Outcome {
        let heavy = PROJECT.replace("timeout = 60 }", "timeout = 60, heavy = true }");
        // Every call ends like a timeout.
        let (temp, parts, mut core) = merged("fullrun-restart", &heavy, "exit 124")?;
        let head = temp.git(&["rev-parse", "main"])?;
        let until = |runner: &mut FullRunner, core: &mut Core, kind: &str, count: usize| {
            let deadline = Instant::now() + Duration::from_secs(60);
            while of_kind(core, kind).len() < count && Instant::now() < deadline {
                assert!(runner.advance(core, &parts).is_empty());
                std::thread::sleep(Duration::from_millis(10));
            }
            assert_eq!(of_kind(core, kind).len(), count);
        };
        let mut first = FullRunner::default();
        until(&mut first, &mut core, "full_run_retried", 1);
        // The try that is going ends before the restart, so that its folder is free again.
        first
            .going
            .take()
            .ok_or("no try is going")?
            .thread
            .join()
            .map_err(|_| "panic")?;
        // The restarted runner has one further try left, the next one only its fresh try.
        for no_results in [3, 4] {
            let mut runner = FullRunner::default();
            until(&mut runner, &mut core, "full_run_no_result", no_results);
            assert!(runner.going.is_none());
            assert_eq!(of_kind(&core, "full_run_retried").len(), 2);
        }
        // The red has the number of a snapshot with a full run try, which the bisection does not count.
        snapshot_red(&mut core, &parts.project.name, 1, &head, &["U-1".to_owned()])?;
        until(&mut FullRunner::default(), &mut core, "full_run_retried", 3);
        for failures in [3, 4] {
            let mut runner = FullRunner::default();
            until(&mut runner, &mut core, "snapshot_bisect_failed", failures);
            assert!(runner.advance(&mut core, &parts).is_empty());
            assert!(runner.bisecting.is_none());
            assert_eq!(of_kind(&core, "full_run_retried").len(), 4);
        }
        Ok(())
    }

    #[test]
    fn a_full_run_notes_the_steps_of_a_missed_tool_and_its_green_repeat_withdraws_the_item() -> Outcome {
        let (_temp, parts, mut core) = merged("fullrun-tool", PROJECT, "exit 1")?;
        let mut runner = FullRunner::default();
        assert!(runner.advance(&mut core, &parts).is_empty());
        // The first run ends as one whose step missed a tool; its repeat is a real green run.
        let missed = std::thread::spawn(|| GateRun {
            gate: kapel_gate::steps::Gate::planned(["shared"]),
            prepare_output: None,
            crashed: Vec::new(),
            limiter_busy: false,
            unstarted: Vec::new(),
            missing_tools: vec!["bandit".to_owned()],
            missing_steps: Vec::new(),
        });
        let going = runner.going.as_mut().ok_or("no full run")?;
        drop(std::mem::replace(&mut going.thread, missed).join());
        let deadline = Instant::now() + Duration::from_secs(60);
        while runner.advance(&mut core, &parts).is_empty() && Instant::now() < deadline {
            std::thread::sleep(Duration::from_millis(10));
        }
        let noted = json!({"tool": "bandit", "steps": ["shared"]});
        assert_eq!(of_kind(&core, "tool_missing_steps"), [noted]);
        assert_eq!(of_kind(&core, "inbox_item_withdrawn").len(), 1);
        Ok(())
    }

    #[test]
    fn a_full_run_step_killed_by_sigkill_is_recorded_as_a_crashed_guard() -> Outcome {
        let killed = PROJECT.replace("test -f shared", "kill -KILL $$");
        let (_temp, parts, mut core) = merged("fullrun-crash", &killed, "exit 1")?;
        let mut runner = FullRunner::default();
        let deadline = Instant::now() + Duration::from_secs(60);
        while of_kind(&core, "guard_crashed").is_empty() && Instant::now() < deadline {
            assert!(runner.advance(&mut core, &parts).is_empty());
            std::thread::sleep(Duration::from_millis(10));
        }
        assert!(!of_kind(&core, "guard_crashed").is_empty());
        Ok(())
    }

    #[test]
    fn an_open_red_is_bisected_and_the_guilty_unit_is_rolled_back() -> Outcome {
        let (_temp, parts, core, _) = red("fullred-found", "test ! -f unit.rs", false, "fix_unit_needed")?;
        let events: Vec<&Event> = core.events_after(0).iter().map(|r| r.event()).collect();
        let bisected = events.iter().find(|event| event.kind == "snapshot_bisected");
        let bisected = bisected.ok_or("no snapshot_bisected")?;
        assert_eq!(bisected.unit.as_deref(), Some("U-1"));
        let data = bisected.data.clone().unwrap_or_default();
        assert_eq!(
            (&data["snapshot"], &data["unit"], &data["probes"]),
            (&json!(1), &json!("U-1"), &json!(1))
        );
        let merged = events.iter().find(|event| event.kind == "main_move_started");
        let merged = merged.and_then(|event| event.data.as_ref()).ok_or("no merge of U-1")?;
        assert_eq!(data["commit"], merged["new"]);
        assert!(events.iter().any(|event| event.kind == "fix_unit_needed"));
        assert!(fold(&core, &parts.project.name).open_red.is_none());
        Ok(())
    }

    #[test]
    fn a_rollback_with_no_result_here_moves_main_after_a_green_gate_on_a_device() -> Outcome {
        use crate::remoteclone::tests::{Fixture, LOCAL_SH};
        let heavy = PROJECT.replace("test -f shared", "test ! -f unit.rs");
        let heavy = heavy.replace("timeout = 60 }", "timeout = 60, heavy = true }");
        // The heavy gate of the revert ends here like a timeout; the probes of the bisection run.
        let script = r#"case "$PWD" in */rollback-*) exit 124;; esac; exec "$@""#;
        let (temp, parts, mut core) = merged("fullrun-rollback-device", &heavy, script)?;
        let head = temp.git(&["rev-parse", "main"])?;
        snapshot_red(&mut core, "demo", 1, &head, &["U-1".to_owned()])?;
        let fixture = Fixture::new("fullrun-rollback-device", LOCAL_SH);
        let fleet = BTreeMap::from([("dev-a".to_owned(), Arc::new(fixture.remote()))]);
        let mut runner = FullRunner {
            fleet,
            ..FullRunner::default()
        };
        let deadline = Instant::now() + Duration::from_secs(60);
        while of_kind(&core, "fix_unit_needed").is_empty() && Instant::now() < deadline {
            assert!(runner.advance(&mut core, &parts).is_empty());
            std::thread::sleep(Duration::from_millis(10));
        }
        assert_eq!(of_kind(&core, "rollback_retried"), [json!({"snapshot": 1, "try": 1})]);
        let mut events = core.events_after(0).iter().map(|r| r.event());
        let retried = events.find(|e| e.kind == "rollback_retried").ok_or("no retry")?;
        assert_eq!(
            (retried.unit.as_deref(), retried.device.as_deref()),
            (Some("U-1"), Some("dev-a"))
        );
        assert!(of_kind(&core, "rollback_failed").is_empty());
        assert_ne!(temp.git(&["rev-parse", "main"])?, head);
        let ends = [
            ("local", RunOutcome::Green),
            ("local", RunOutcome::NoResult),
            ("dev-a", RunOutcome::Green),
        ];
        assert_eq!(finished_runs(&core), ends.map(|(device, end)| (device.to_owned(), end)));
        Ok(())
    }

    #[test]
    fn a_revert_refused_for_a_dirty_checkout_waits_and_moves_main_once_it_is_clean() -> Outcome {
        let project = PROJECT.replace("test -f shared", "test ! -f unit.rs");
        let (temp, parts, mut core) = merged("fullrun-rollback-dirty", &project, "exec \"$@\"")?;
        let head = temp.git(&["rev-parse", "main"])?;
        snapshot_red(&mut core, "demo", 1, &head, &["U-1".to_owned()])?;
        std::fs::write(parts.repo.join("shared"), "owner edit")?;
        let mut runner = FullRunner::default();
        let deadline = Instant::now() + Duration::from_secs(60);
        while of_kind(&core, "merge_blocked").is_empty() && Instant::now() < deadline {
            assert!(runner.advance(&mut core, &parts).is_empty());
            std::thread::sleep(Duration::from_millis(10));
        }
        assert!(runner.advance(&mut core, &parts).is_empty());
        assert!(runner.rolling.is_none());
        assert!(of_kind(&core, "rollback_failed").is_empty());
        assert_eq!(of_kind(&core, "merge_blocked")[0]["files"], json!(["shared"]));
        assert_eq!(of_kind(&core, "inbox_item_added").len(), 1);
        assert_eq!(temp.git(&["rev-parse", "main"])?, head);
        temp.git(&["checkout", "-q", "shared"])?;
        while of_kind(&core, "fix_unit_needed").is_empty() && Instant::now() < deadline {
            assert!(runner.advance(&mut core, &parts).is_empty());
            std::thread::sleep(Duration::from_millis(10));
        }
        assert_ne!(temp.git(&["rev-parse", "main"])?, head);
        assert!(waiting_from_events(core.events_after(0)).is_empty());
        Ok(())
    }

    /// The device and the outcome of every finished run.
    fn finished_runs(core: &Core) -> Vec<(String, RunOutcome)> {
        let events = core.events_after(0).iter().map(|r| r.event());
        let ends = events.filter(|e| e.kind == "run_finished");
        ends.filter_map(|e| Some((e.device.clone()?, e.outcome?))).collect()
    }

    #[test]
    fn the_run_list_sees_the_run_of_a_revert_start_and_leave() -> Outcome {
        let heavy = PROJECT.replace("test -f shared", "test ! -f unit.rs");
        let heavy = heavy.replace("timeout = 60 }", "timeout = 60, heavy = true }");
        // The heavy gate of the revert ends with the given code; the probes of the bisection run.
        for (code, end) in [(0, RunOutcome::Green), (1, RunOutcome::Red)] {
            let script = format!(
                r#"case "$PWD" in */rollback-*) : > .kapel-step-started; [ {code} = 0 ] || exit {code};; esac; exec "$@""#
            );
            let (temp, parts, mut core) = merged(&format!("fullrun-revert-listed-{code}"), &heavy, &script)?;
            let head = temp.git(&["rev-parse", "main"])?;
            snapshot_red(&mut core, "demo", 1, &head, &["U-1".to_owned()])?;
            let mut runner = FullRunner::default();
            let deadline = Instant::now() + Duration::from_secs(60);
            while runner.rolling.is_none() && Instant::now() < deadline {
                assert!(runner.advance(&mut core, &parts).is_empty());
                std::thread::sleep(Duration::from_millis(10));
            }
            let mirror = RunMirror::from_events(core.events_after(0), "demo");
            assert_eq!(mirror.list.running_on("local"), [RunId(2)]);
            while runner.rolling.is_some() && Instant::now() < deadline {
                assert!(runner.advance(&mut core, &parts).is_empty());
                std::thread::sleep(Duration::from_millis(10));
            }
            let mirror = RunMirror::from_events(core.events_after(0), "demo");
            assert!(mirror.list.runs().is_empty() && mirror.list.running_on("local").is_empty());
            assert_eq!(finished_runs(&core)[1..], [("local".to_owned(), end)]);
        }
        Ok(())
    }

    #[test]
    fn a_revert_run_left_open_by_a_restart_is_ended_and_no_other() -> Outcome {
        let (temp, parts, mut core) = merged("fullrun-revert-left", PROJECT, "exit 1")?;
        let done = json!({"status": kapel_model::UnitStatus::Done});
        record(&mut core, program_event(&parts, STATUS_KIND, "U-1", done));
        let head = temp.git(&["rev-parse", "main"])?;
        snapshot_green(&mut core, "demo", 1, &head, &["U-1".to_owned()], false)?;
        gaterun::begin_revert(&mut core, "demo", "U-1", "local")?;
        let rollback = gaterun::begin_rollback(&mut core, "demo", "rollback-0.1.1", "local")?;
        let merge = gaterun::begin_merge(&mut core, "demo", "U-2", "local")?;
        let unit_gate = gaterun::begin(&mut core, "demo", "U-3", "local")?;
        assert!(FullRunner::default().advance(&mut core, &parts).is_empty());
        let mirror = RunMirror::from_events(core.events_after(0), "demo");
        assert_eq!(mirror.list.running_on("local"), [rollback, merge, unit_gate]);
        assert_eq!(finished_runs(&core), [("local".to_owned(), RunOutcome::NoResult)]);
        Ok(())
    }

    #[test]
    fn a_bisection_holds_one_run_list_entry_from_its_start_to_its_end() -> Outcome {
        let (_temp, parts, mut core, mut runner) = red("fullred-listed", "test ! -f unit.rs", true, "run_started")?;
        let mirror = RunMirror::from_events(core.events_after(0), "demo");
        assert!(runner.bisecting.is_some() && mirror.list.running_on("local") == [RunId(1)]);
        let deadline = Instant::now() + Duration::from_secs(60);
        while of_kind(&core, "fix_unit_needed").is_empty() && Instant::now() < deadline {
            runner.advance(&mut core, &parts);
            std::thread::sleep(Duration::from_millis(10));
        }
        let mirror = RunMirror::from_events(core.events_after(0), "demo");
        assert!(mirror.list.runs().is_empty() && mirror.list.running_on("local").is_empty());
        let events = core.events_after(0).iter().map(|r| r.event());
        let ends = events.filter(|e| e.kind == "run_finished" && e.run.as_deref() == Some("1"));
        assert_eq!(ends.map(|e| e.outcome).collect::<Vec<_>>(), [Some(RunOutcome::Green)]);
        Ok(())
    }

    #[test]
    fn a_bisection_run_left_open_by_a_restart_is_ended_and_no_other() -> Outcome {
        let (temp, parts, mut core) = merged("fullrun-bisect-left", PROJECT, "exit 1")?;
        let done = json!({"status": kapel_model::UnitStatus::Done});
        record(&mut core, program_event(&parts, STATUS_KIND, "U-1", done));
        let head = temp.git(&["rev-parse", "main"])?;
        snapshot_green(&mut core, "demo", 1, &head, &["U-1".to_owned()], false)?;
        gaterun::begin_bisect(&mut core, "demo", "local")?;
        let merge = gaterun::begin_merge(&mut core, "demo", "U-2", "local")?;
        let unit_gate = gaterun::begin(&mut core, "demo", "U-3", "local")?;
        assert!(FullRunner::default().advance(&mut core, &parts).is_empty());
        let mirror = RunMirror::from_events(core.events_after(0), "demo");
        assert_eq!(mirror.list.running_on("local"), [merge, unit_gate]);
        assert_eq!(finished_runs(&core), [("local".to_owned(), RunOutcome::NoResult)]);
        Ok(())
    }

    #[test]
    fn a_red_that_does_not_reproduce_is_resolved_and_the_next_full_run_marks_the_units() -> Outcome {
        let (temp, parts, mut core, mut runner) = red("fullred-flaky", "true", false, "snapshot_unreproduced")?;
        assert!(fold(&core, &parts.project.name).open_red.is_none());
        let deadline = Instant::now() + Duration::from_secs(60);
        let mut signals = Vec::new();
        while signals.is_empty() && Instant::now() < deadline {
            signals = runner.advance(&mut core, &parts);
            std::thread::sleep(Duration::from_millis(10));
        }
        assert!(matches!(&signals[..], [Signal::FullRun { unit, green: true }] if unit == "U-1"));
        let head = temp.git(&["rev-parse", "main"])?;
        assert_eq!(fold(&core, &parts.project.name).last_green_head, Some(head));
        Ok(())
    }

    #[test]
    fn a_second_red_of_the_same_head_that_does_not_reproduce_keeps_the_queue_stopped() -> Outcome {
        let (temp, parts, mut core, mut runner) = red("fullred-twice", "true", false, "snapshot_unreproduced")?;
        let head = temp.git(&["rev-parse", "main"])?;
        snapshot_red(&mut core, &parts.project.name, 2, &head, &["U-1".to_owned()])?;
        let failed = |core: &Core| {
            let mut events = core.events_after(0).iter().map(|r| r.event());
            events.find(|e| e.kind == "snapshot_bisect_failed").cloned()
        };
        let deadline = Instant::now() + Duration::from_secs(60);
        while failed(&core).is_none() && Instant::now() < deadline {
            assert!(runner.advance(&mut core, &parts).is_empty());
            std::thread::sleep(Duration::from_millis(10));
        }
        let data = failed(&core)
            .and_then(|event| event.data)
            .ok_or("no snapshot_bisect_failed")?;
        assert_eq!(
            (&data["snapshot"], &data["reason"]),
            (&json!(2), &json!("NotReproducible"))
        );
        let written = core.events_after(0).len();
        assert!(runner.advance(&mut core, &parts).is_empty());
        assert!(runner.going.is_none() && runner.bisecting.is_none());
        assert_eq!(core.events_after(0).len(), written);
        assert!(fold(&core, &parts.project.name).open_red.is_some());
        Ok(())
    }

    #[test]
    fn a_red_after_a_rollback_bisects_to_the_later_breaking_merge() -> Outcome {
        let (temp, mut parts, mut core, mut runner) =
            red("fullred-later", "test ! -f unit.rs", true, "fix_unit_needed")?;
        let head = temp.git(&["rev-parse", "main"])?;
        // U-2 breaks its check only in a tree without U-1, so the probe of its merge must revert U-1.
        let broken = parts.plan.units.iter_mut().find(|unit| unit.id == "U-2");
        broken.ok_or("no U-2")?.check = "test -f unit.rs || test ! -f other".to_owned();
        snapshot_red(&mut core, &parts.project.name, 2, &head, &["U-2".to_owned()])?;
        let bisections = |core: &Core| {
            let events = core.events_after(0).iter().map(|r| r.event());
            let found = events.filter(|e| e.kind == "snapshot_bisected" || e.kind == "snapshot_bisect_failed");
            found.map(|e| (e.kind.clone(), e.unit.clone())).collect::<Vec<_>>()
        };
        let deadline = Instant::now() + Duration::from_secs(60);
        while bisections(&core).len() < 2 && Instant::now() < deadline {
            runner.advance(&mut core, &parts);
            std::thread::sleep(Duration::from_millis(10));
        }
        let want = |unit: &str| ("snapshot_bisected".to_owned(), Some(unit.to_owned()));
        assert_eq!(bisections(&core), [want("U-1"), want("U-2")]);
        Ok(())
    }

    #[test]
    fn after_a_rollback_the_next_snapshot_is_headed_at_the_revert_merge() -> Outcome {
        let (temp, parts, mut core, mut runner) = red("fullred-next", "test ! -f unit.rs", true, "fix_unit_needed")?;
        let revert = temp.git(&["rev-parse", "main"])?;
        let deadline = Instant::now() + Duration::from_secs(60);
        let mut signals = Vec::new();
        while signals.is_empty() && Instant::now() < deadline {
            signals = runner.advance(&mut core, &parts);
            std::thread::sleep(Duration::from_millis(10));
        }
        assert!(matches!(&signals[..], [Signal::FullRun { unit, green: true }] if unit == "U-2"));
        let events: Vec<&Event> = core.events_after(0).iter().map(|r| r.event()).collect();
        let bisected = events.iter().find(|event| event.kind == "snapshot_bisected");
        assert_eq!(bisected.and_then(|event| event.unit.as_deref()), Some("U-1"));
        let green = events.iter().find(|event| event.kind == "snapshot_green");
        let green = green.ok_or("no snapshot_green")?;
        assert_eq!(green.commit.as_deref(), Some(revert.as_str()));
        assert_eq!(green.data.as_ref().map(|data| &data["units"]), Some(&json!(["U-2"])));
        Ok(())
    }
}
