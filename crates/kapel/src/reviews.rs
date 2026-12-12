//! Pending reviews: the gate and the review of a handed-in commit join into the Gated signal (R-050, R-057, R-058).

use std::cell::OnceCell;
use std::collections::BTreeMap;
use std::mem::take;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{Receiver, Sender, channel};
use std::thread::JoinHandle;
use std::time::{SystemTime, UNIX_EPOCH};

use kapel_core::core::{Core, CoreError};
use kapel_device::card::Os;
use kapel_gate::reviewtask::parse_verdict;
use kapel_gate::steps::Gate;
use kapel_journal::{Event, Recorded, Who};
use kapel_model::{Role, RunOutcome};
use kapel_runs::host::Host;
use kapel_runs::local::{GateRun, Step};
use kapel_runs::run::{Requirements, RunId};
use kapel_sessions::RejectReason;
use kapel_wire::buildloop::Signal;
use kapel_wire::gatefp::gate_env_key;
use kapel_wire::linestart::open_run;
use kapel_wire::reviewfacts::unit_verdict;
use kapel_wire::settingslog::settings_from_events;
use kapel_wire::systemchecks::{SystemCheck, system_checks_at};
use kapel_wire::systemgate::required_systems;

use crate::addedrefusal;
use crate::gatecache::{self, GateInput};
use crate::gatejob::{quarantined, tracked_files};
use crate::gatejudge::KnownJudge;
use crate::gaterun;
use crate::gatetests;
use crate::limiterwait::{FIRST_WAIT_SECS, SlotDesk, is_busy};
use crate::mutantrun::MutantAsk;
use crate::othersystems::OtherSystems;
use crate::placer::Placer;
use crate::remoteclone::RemoteRepo;
use crate::remoteenvfit;
use crate::remotestepjournal::{self, Notes};
use crate::retryfit::place_fit;
use crate::retryplace::{self, LOCAL_DEVICE, device_name};
use crate::reviewanswers::{self, Answer};
use crate::reviewjournal::accepted_hand_in;
use crate::touched;
use crate::verdictfile;
use crate::wire_toolmiss::{note_missed_steps, withdraw_found_tools};
use crate::wire_weakening::{Next, next, second_reviewer};

/// The ssh devices, by id.
type Fleet = BTreeMap<String, Arc<RemoteRepo>>;
/// The fleet, the capacity and the needs of each unit a try is placed by.
type Placing<'a> = (&'a Fleet, Option<&'a Placer>, &'a BTreeMap<String, Requirements>);

/// What every pending review of one project shares.
pub struct ReviewCtx<'a> {
    pub repo: &'a Path,
    pub project: &'a str,
    pub env_version: &'a str,
    pub system: Os,
}

/// Starts the gate of a unit's commit; gets the journal, as the core is borrowed during the call,
/// the flag that cancels the gate, and where the gate sends the name of each step it starts.
pub type SpawnGate<'a> =
    dyn FnMut(&[Recorded], &str, &str, Arc<AtomicBool>, Sender<String>) -> JoinHandle<GateRun> + 'a;

/// A [`SpawnGate`] of a test whose gate tells no step names.
#[cfg(test)]
type SilentSpawnGate<'a> = dyn FnMut(&[Recorded], &str, &str, Arc<AtomicBool>) -> JoinHandle<GateRun> + 'a;

/// The name and command of each step the gate of a unit would run now.
pub type GateCommands<'a> = dyn Fn(&[Recorded], &str) -> Vec<(String, String)> + 'a;

/// The gate steps of a unit on another required system, given the checks of the unit's system.
pub type SystemSteps<'a> = dyn Fn(Os, &str, Vec<SystemCheck>) -> Vec<(Step, bool)> + 'a;

struct Pending {
    commit: String,
    base: String,
    data_home: PathBuf,
    /// The paths the commit changes against the base, read once; `None` inside when they cannot be told.
    changed: OnceCell<Option<Vec<String>>>,
    thread: Option<JoinHandle<GateRun>>,
    /// Set to stop the running gate.
    cancel: Arc<AtomicBool>,
    /// The names of the steps the running gate has started and that are not journaled yet.
    started: Option<Receiver<String>>,
    /// What the running gate on a device tells besides its result.
    notes: Option<Receiver<Notes>>,
    /// The open entry of the running gate in the run list.
    run: Option<RunId>,
    /// The device the latest started gate runs on.
    device: String,
    /// The wait for the limiter, kept from the first busy answer until an attempt that is not busy.
    wait: Option<SlotDesk>,
    gate: Option<Gate>,
    /// What the running gate was started on.
    input: Option<GateInput>,
    /// The package version of the unit's system when the gate started.
    version: Option<u32>,
    /// The reviewer's number, whether it passed the commit, and its reasons.
    answer: Option<(String, bool, String)>,
    /// Whether the second reviewer of weakened tests was asked for, and its verdict and reasons.
    asked: bool,
    second: Option<(bool, String)>,
    /// Whether the verdict file was already written for this hand-in.
    filed: bool,
}

/// The pending review of each unit.
#[derive(Default)]
pub struct Reviews {
    pending: BTreeMap<String, Pending>,
    /// The unit and commit of each cancelled gate that is not journaled yet.
    cancelled: Vec<(String, String)>,
    /// The gates of the required systems other than the local one.
    others: OtherSystems,
    /// The devices a further try of a unit gate may run on.
    fleet: Fleet,
    /// The device pool capacity a further try is placed by (R-067).
    capacity: Option<Placer>,
    /// What a run of each unit needs by the plan (R-067).
    needs: BTreeMap<String, Requirements>,
    /// The mutants of a gate retried on another device, with the units folder as `folder`; none
    /// when the project has no `[mutants]`.
    mutants: Option<MutantAsk>,
    /// The runs of replaced gates that are not ended yet.
    replaced: Vec<RunId>,
    /// Whether the gate runs left open by the previous process were ended.
    swept: bool,
}

impl Reviews {
    pub(crate) fn resting(&self) -> bool {
        self.swept && self.pending.is_empty() && self.cancelled.is_empty() && self.replaced.is_empty()
    }

    /// The devices the gates of other required systems and the further tries of unit gates run on.
    pub fn set_fleet(&mut self, fleet: Fleet) {
        self.fleet = fleet.clone();
        self.others = OtherSystems::new(fleet);
    }

    /// Sets the capacity a further try of a gate is placed by, so a busy device is skipped (R-067).
    pub fn set_capacity(&mut self, capacity: Option<Placer>) {
        self.capacity = capacity;
    }

    /// Sets what each unit needs, so a further try skips a device that lacks it (R-067).
    pub fn set_needs(&mut self, needs: BTreeMap<String, Requirements>) {
        self.needs = needs;
    }

    /// Whether a capacity is set.
    #[cfg(all(test, unix))]
    pub(crate) fn has_capacity(&self) -> bool {
        self.capacity.is_some()
    }

    /// Sets the mutants a green gate retried on another device runs here (R-056).
    pub fn set_mutants(&mut self, mutants: Option<MutantAsk>) {
        self.mutants = mutants;
    }

    pub fn handed_in(&mut self, unit: &str, commit: &str, base: &str) {
        let review = Pending {
            commit: commit.to_owned(),
            base: base.to_owned(),
            data_home: Host::from_env().data_home,
            changed: OnceCell::new(),
            thread: None,
            cancel: Arc::default(),
            started: None,
            notes: None,
            run: None,
            device: LOCAL_DEVICE.to_owned(),
            wait: None,
            gate: None,
            input: None,
            version: None,
            answer: None,
            asked: false,
            second: None,
            filed: false,
        };
        let Some(old) = self.pending.insert(unit.to_owned(), review) else {
            return;
        };
        self.replaced.extend(old.run);
        if old.thread.is_some_and(|thread| !thread.is_finished()) {
            old.cancel.store(true, Ordering::Relaxed);
            self.cancelled.push((unit.to_owned(), old.commit));
        }
    }

    /// Gives the pending review of a unit the answers journaled before a restart; a second one was asked for.
    pub fn restore(&mut self, unit: &str, (first, second): (Option<Answer>, Option<Answer>)) {
        let (Some(review), Some(first)) = (self.pending.get_mut(unit), first) else {
            return;
        };
        review.answer = Some((first.session, first.passed, first.reasons));
        review.asked = second.is_some();
        review.second = second.map(|answer| (answer.passed, answer.reasons));
    }

    /// The changed paths of each pending unit whose paths can be told, for the checks of its gate (R-145).
    pub fn changed(&self, repo: &Path) -> BTreeMap<String, Vec<String>> {
        let known = |(unit, review): (&String, &Pending)| Some((unit.clone(), review.paths(repo)?.to_vec()));
        self.pending.iter().filter_map(known).collect()
    }

    pub fn waits_for_review(&self, unit: &str) -> bool {
        let waits = |review: &Pending| review.answer.is_none() || (review.asked && review.second.is_none());
        self.pending.get(unit).is_some_and(waits)
    }

    /// Stores the verdict of the reviewer. No readable answer is never a pass: the unit goes to the center.
    pub fn answer(
        &mut self,
        core: &mut Core,
        ctx: &ReviewCtx,
        unit: &str,
        reviewer: &str,
        text: Option<&str>,
    ) -> Option<Signal> {
        let (review, is_second) = self.open_to(core, ctx, unit, reviewer)?;
        let Some((accepted, reasons)) = text.and_then(parse_verdict) else {
            return Some(self.give_up(core, ctx, unit, "the reviewer gave no readable verdict"));
        };
        let (project, commit) = (ctx.project, review.commit.as_str());
        let had_reasons = !reasons.is_empty();
        let reasons = addedrefusal::filtered(core, ctx, unit, commit, reasons);
        if !accepted && had_reasons && reasons.is_empty() {
            return Some(self.give_up(core, ctx, unit, addedrefusal::ONLY_UNNAMED));
        }
        reviewanswers::record(core, project, unit, commit, reviewer, is_second, accepted, &reasons);
        if is_second {
            review.second = Some((accepted, reasons));
        } else {
            review.answer = Some((reviewer.to_owned(), accepted, reasons));
        }
        None
    }

    /// A reviewer whose session start was rejected: the review fails and names the rejection (R-008).
    pub fn refused(
        &mut self,
        core: &mut Core,
        ctx: &ReviewCtx,
        unit: &str,
        reviewer: &str,
        why: &RejectReason,
    ) -> Option<Signal> {
        self.open_to(core, ctx, unit, reviewer)?;
        let lacking = |missing: &[String]| format!("missing capabilities: {}", missing.join(", "));
        let why = match why {
            RejectReason::VersionMismatch { pinned, seen, missing } if missing.is_empty() => {
                format!("version mismatch, pinned {pinned}, seen {seen}")
            }
            RejectReason::VersionMismatch { pinned, seen, missing } => {
                format!("version mismatch, pinned {pinned}, seen {seen}, {}", lacking(missing))
            }
            RejectReason::MissingCapabilities(missing) => lacking(missing),
        };
        let reason = format!("the reviewer session was rejected: {why}");
        Some(self.give_up(core, ctx, unit, &reason))
    }

    /// The pending review this reviewer may still answer, and whether it is the second reviewer.
    fn open_to(&mut self, core: &Core, ctx: &ReviewCtx, unit: &str, reviewer: &str) -> Option<(&mut Pending, bool)> {
        let review = self.pending.get_mut(unit)?;
        let second = second_reviewer(core.events_after(0), ctx.project, unit, &review.commit);
        let is_second = second.as_deref() == Some(reviewer);
        (review.answer.is_none() || is_second).then_some((review, is_second))
    }

    /// Drops the review of a unit and records why it failed.
    fn give_up(&mut self, core: &mut Core, ctx: &ReviewCtx, unit: &str, reason: &str) -> Signal {
        if let Some(review) = self.pending.remove(unit) {
            review.abandon(core, ctx.project);
        }
        failed(core, ctx, unit, reason)
    }

    #[cfg(test)]
    pub(crate) fn advance(&mut self, core: &mut Core, ctx: &ReviewCtx, spawn: &mut SilentSpawnGate<'_>) -> Vec<Signal> {
        let mut spawn = |events: &[Recorded], unit: &str, commit: &str, cancel, _| spawn(events, unit, commit, cancel);
        let step = || kapel_runs::local::Step {
            name: "s".into(),
            run: "true".into(),
            heavy: false,
            timeout_secs: 60,
        };
        let elsewhere = |_, _: &str, _| vec![(step(), false)];
        self.advance_reusing(core, ctx, &|_, _| Vec::new(), &elsewhere, &mut spawn)
    }

    /// Moves every pending review as far as the journal and its gate thread allow.
    /// A gate already journaled for the same input is taken without a start (R-055).
    pub fn advance_reusing(
        &mut self,
        core: &mut Core,
        ctx: &ReviewCtx,
        commands: &GateCommands<'_>,
        steps: &SystemSteps<'_>,
        spawn: &mut SpawnGate<'_>,
    ) -> Vec<Signal> {
        if !self.swept {
            self.swept = noted(gaterun::end_left(core, ctx.project)).is_some();
        }
        for run in take(&mut self.replaced) {
            noted(gaterun::end(core, ctx.project, run, RunOutcome::NoResult));
        }
        for (unit, commit) in take(&mut self.cancelled) {
            let data = serde_json::json!({"commit": commit});
            let mut event = program_event(ctx, "run_cancelled", &unit, data);
            event.commit = Some(commit);
            record(core, event);
        }
        let mut signals = Vec::new();
        for (unit, mut review) in take(&mut self.pending) {
            match review.step(
                core,
                ctx,
                &unit,
                commands,
                (
                    &mut self.others,
                    ((&self.fleet, self.capacity.as_ref(), &self.needs), &self.mutants),
                    steps,
                ),
                spawn,
            ) {
                Ok(Some(signal)) => {
                    if matches!(signal, Signal::WeakeningReview { .. }) {
                        self.pending.insert(unit, review);
                    }
                    signals.push(signal);
                }
                Ok(None) => {
                    self.pending.insert(unit, review);
                }
                Err(reason) => {
                    review.abandon(core, ctx.project);
                    signals.push(failed(core, ctx, &unit, &reason));
                }
            }
        }
        signals
    }
}

impl Pending {
    fn paths(&self, repo: &Path) -> Option<&[String]> {
        let read = || touched::changed(repo, &self.base, &self.commit);
        self.changed.get_or_init(read).as_deref()
    }

    /// Stops the gate of a review that is dropped, and ends its run.
    fn abandon(mut self, core: &mut Core, project: &str) {
        self.cancel.store(true, Ordering::Relaxed);
        self.end_run(core, project, RunOutcome::NoResult);
    }

    fn end_run(&mut self, core: &mut Core, project: &str, outcome: RunOutcome) {
        if let Some(run) = self.run.take() {
            noted(gaterun::end(core, project, run, outcome));
        }
    }

    fn journal_started(&self, core: &mut Core, ctx: &ReviewCtx, unit: &str) {
        if let Some(names) = &self.started {
            gatetests::started(core, ctx, unit, &self.commit, names);
        }
    }

    /// Starts the gate on the device of this try: the first one and those placed here through
    /// `spawn`, the others as the steps of the local system on their fleet device (R-064).
    fn launch(
        &mut self,
        events: &[Recorded],
        ctx: &ReviewCtx,
        unit: &str,
        (fleet, mutants, steps): (Placing<'_>, &Option<MutantAsk>, &SystemSteps<'_>),
        spawn: &mut SpawnGate<'_>,
    ) -> Result<(), String> {
        let remote = place_unit(
            fleet,
            (events, ctx.project),
            ctx.system,
            unit,
            self.attempt(events, ctx, unit),
        );
        self.device = device_name(remote.as_deref()).to_owned();
        let Some(remote) = remote else {
            let (sender, started) = channel();
            self.thread = Some(spawn(events, unit, &self.commit, self.cancel.clone(), sender));
            self.started = Some(started);
            return Ok(());
        };
        let checks =
            system_checks_at(ctx.project, unit, events, ctx.repo, &self.base).map_err(|error| error.to_string())?;
        let steps = steps(ctx.system, unit, touched::applying(checks, self.paths(ctx.repo)));
        let steps = steps.into_iter().map(|(step, _)| step).collect();
        let (repo, commit) = (ctx.repo.to_path_buf(), self.commit.clone());
        let judge = self.judge(events, ctx);
        let (told, notes) = channel();
        self.notes = Some(notes);
        self.thread = Some(retryplace::spawn_retry_gate(
            remote,
            repo,
            unit.to_owned(),
            commit,
            steps,
            (self.cancel.clone(), judge),
            (
                mutants.as_ref().map(|ask| MutantAsk {
                    base: self.base.clone(),
                    commit: self.commit.clone(),
                    folder: ask.folder.join(format!("gate-{unit}-mutants")),
                    store: ask.folder.join(format!("{unit}.mutants.json")),
                    ..ask.clone()
                }),
                told,
            ),
        ));
        self.started = None;
        Ok(())
    }

    /// The number of gate retries journaled for this commit of the unit.
    fn attempt(&self, events: &[Recorded], ctx: &ReviewCtx, unit: &str) -> u64 {
        let tries = events.iter().map(Recorded::event).filter(|e| {
            e.kind == gatecache::RETRIED
                && e.project == ctx.project
                && e.unit.as_deref() == Some(unit)
                && e.commit.as_deref() == Some(self.commit.as_str())
        });
        tries.count() as u64
    }

    /// The known red judgment of the gate of this unit on a device, as the unit gate has it (R-112).
    fn judge(&self, events: &[Recorded], ctx: &ReviewCtx) -> Option<KnownJudge> {
        let from = quarantined(events, ctx.project);
        let lint = from
            .known
            .as_ref()
            .map(|_| (tracked_files(ctx.repo), self.paths(ctx.repo).map(<[String]>::to_vec)));
        KnownJudge::of(from, lint)
    }

    /// The Gated signal once gate and answer are both there; an error ends the review without one.
    fn step(
        &mut self,
        core: &mut Core,
        ctx: &ReviewCtx,
        unit: &str,
        commands: &GateCommands<'_>,
        (others, (fleet, mutants), steps): (&mut OtherSystems, (Placing<'_>, &Option<MutantAsk>), &SystemSteps<'_>),
        spawn: &mut SpawnGate<'_>,
    ) -> Result<Option<Signal>, String> {
        if !accepted_hand_in(core.events_after(0), ctx.project, unit, &self.commit)? {
            return Ok(None);
        }
        if self.gate.is_none() {
            match self.thread.take() {
                None if self.wait.as_mut().is_some_and(|desk| desk.due(now_secs()).is_empty()) => {}
                None => {
                    self.version = crate::wire_guard::package_version(ctx.project, unit, core.events_after(0));
                    let events = core.events_after(0);
                    let (names, commands): (Vec<_>, Vec<_>) = commands(events, unit).into_iter().unzip();
                    let commands =
                        crate::gatejob::keyed(commands, mutants.as_ref().map(|ask| (&ask.commands, &ask.pick)));
                    self.input = GateInput::of(ctx, &self.base, unit, events, commands, &self.data_home);
                    let find = |input: &GateInput| input.find(events, ctx.project, &self.commit);
                    self.gate = self.input.as_ref().and_then(find);
                    if self.gate.is_none() {
                        self.launch(events, ctx, unit, (fleet, mutants, steps), spawn)?;
                        if self.run.is_none() {
                            self.run = noted(gaterun::begin(core, ctx.project, unit, &self.device));
                        }
                        gatetests::planned(core, ctx, unit, &self.commit, &names);
                    }
                }
                Some(thread) if thread.is_finished() => {
                    let joined = thread.join();
                    self.journal_started(core, ctx, unit);
                    // A busy limiter keeps the run open: the next try is the same run.
                    if !joined.as_ref().is_ok_and(is_busy) {
                        let outcome = joined.as_ref().map_or(RunOutcome::NoResult, |run| run.gate.outcome());
                        self.end_run(core, ctx.project, outcome);
                    }
                    let Ok(run) = joined else {
                        gatetests::panicked(core, ctx, unit, &self.commit);
                        return Err("the gate thread panicked".to_owned());
                    };
                    gatetests::finished(core, ctx, unit, &self.commit, &run.gate);
                    let device = Some(self.device.as_str()).filter(|device| *device != LOCAL_DEVICE);
                    let tools = &run.missing_tools;
                    crate::wire_toolmiss::record_unit_missing_tools(core, ctx.project, unit, tools, device);
                    note_missed_steps(core, ctx.project, &run.missing_tools, &run.gate);
                    let notes = self.notes.take().and_then(|notes| notes.try_recv().ok());
                    let notes = notes.unwrap_or_default();
                    remotestepjournal::journal(core, ctx.project, (unit, &self.commit), notes.ends);
                    if let Some(reason) = &notes.unfit {
                        remoteenvfit::note_once(core, ctx, unit, &self.device, reason);
                    } else if notes.made {
                        remoteenvfit::note_made(core, ctx, unit, &self.device);
                    }
                    // The local run journals its own reasons; a device run has none else on the way.
                    for missed in run.unstarted.iter().filter(|_| self.device != LOCAL_DEVICE) {
                        let output = format!("no result: {}", missed.text);
                        let data = serde_json::json!({"step": missed.step, "exit": null, "output": output});
                        let mut event = program_event(ctx, "gate_step_output", unit, data);
                        event.commit = Some(self.commit.clone());
                        record(core, event);
                    }
                    withdraw_found_tools(core, ctx.project, &run.gate);
                    if is_busy(&run) {
                        self.slot_busy(core, ctx, unit, fleet);
                        return Ok(None);
                    }
                    self.wait = None;
                    if let Some(output) = run.prepare_output {
                        let data = serde_json::json!({"output": output, "gate": "unit"});
                        let mut event = program_event(ctx, "prepare_failed", unit, data);
                        event.commit = Some(self.commit.clone());
                        record(core, event);
                    }
                    crate::wire_guard::record_crashes(core, ctx.project, unit, self.version, &run.crashed);
                    crate::wire_help::record_triggers(core, ctx.project, &run.gate);
                    let stored = |input: &GateInput| input.data(&run.gate, core.events_after(0), &self.commit);
                    if let Some(data) = self.input.as_ref().and_then(stored) {
                        let mut event = program_event(ctx, "unit_gate_ran", unit, data);
                        event.commit = Some(self.commit.clone());
                        event.device = Some(self.device.clone());
                        record(core, event);
                    }
                    if run.gate.outcome() == RunOutcome::NoResult && self.retried(core, ctx, unit, fleet) {
                        return Ok(None);
                    }
                    self.gate = Some(run.gate);
                }
                running => {
                    self.thread = running;
                    self.journal_started(core, ctx, unit);
                }
            }
        }
        let (Some(gate), Some((reviewer, passed, reasons))) = (&self.gate, &self.answer) else {
            return Ok(None);
        };
        let checks = system_checks_at(ctx.project, unit, core.events_after(0), ctx.repo, &self.base)
            .map_err(|error| error.to_string())?;
        let env_version = match &self.input {
            Some(input) => input.env_version().to_owned(),
            None => gate_env_key(ctx.env_version, &checks),
        };
        let ctx = &ReviewCtx {
            env_version: &env_version,
            ..*ctx
        };
        let project = ctx.project;
        let verdict = unit_verdict(
            core.events_after(0),
            project,
            unit,
            &self.commit,
            &env_version,
            reviewer,
            *passed,
            reasons,
        )
        .map_err(|error| error.to_string())?;
        if !self.filed {
            self.filed = true;
            if let Err(error) = verdictfile::write(ctx.repo, unit, &self.commit, &verdict) {
                eprintln!("kapel: the verdict file of unit {unit} is not written: {error}");
            }
        }
        // Other systems are judged only for a unit that could pass: a refused or red one returns at once.
        let could_pass = verdict.accepted() && gate.outcome() == RunOutcome::Green;
        // A list that cannot be read is refused where the unit is settled.
        let settings = settings_from_events(core.events_after(0), project)
            .ok()
            .filter(|_| could_pass);
        if let Some(required) = settings.and_then(|settings| required_systems(&settings).ok()) {
            let changed = self.paths(ctx.repo);
            let steps = |system| steps(system, unit, touched::applying(checks.clone(), changed));
            let required = required.systems();
            let judge = self.judge(core.events_after(0), ctx);
            if !others.ready(
                core,
                ctx,
                (unit, &self.commit),
                (required, ctx.system),
                (&steps, judge.as_ref()),
            ) {
                return Ok(None);
            }
        }
        if verdict.accepted() {
            let unit_commit = (unit, self.commit.as_str(), self.base.as_str());
            match next(core, ctx, unit_commit, self.asked, self.second.as_ref())? {
                Next::Gated => {}
                Next::Wait => return Ok(None),
                Next::Ask(signal) => {
                    self.asked = true;
                    return Ok(Some(*signal));
                }
            }
        }
        Ok(Some(Signal::Gated {
            unit: unit.to_owned(),
            repo: ctx.repo.to_path_buf(),
            base: self.base.clone(),
            commit: self.commit.clone(),
            env_version: env_version.clone(),
            system: ctx.system,
            gate: gate.clone(),
            verdict,
        }))
    }

    /// Whether the gate without a result is to be started again: journaled as gate_retried, and
    /// never without that record. The unit's failure counter does not grow (R-064).
    fn retried(&self, core: &mut Core, ctx: &ReviewCtx, unit: &str, fleet: Placing<'_>) -> bool {
        let Some(number) = gatecache::next_try(core.events_after(0), ctx.project, unit, &self.commit) else {
            return false;
        };
        let data = serde_json::json!({"try": number});
        let mut event = program_event(ctx, gatecache::RETRIED, unit, data);
        event.commit = Some(self.commit.clone());
        event.device = Some(
            device_name(place_unit(fleet, (core.events_after(0), ctx.project), ctx.system, unit, number).as_deref())
                .to_owned(),
        );
        record(core, event)
    }

    /// A busy limiter is no gate result: the wait starts anew and is journaled once per hand-in.
    fn slot_busy(&mut self, core: &mut Core, ctx: &ReviewCtx, unit: &str, fleet: Placing<'_>) {
        let events = core.events_after(0);
        crate::busyseen::note_now(
            &self.device,
            crate::busyseen::setting(events, ctx.project, "busy_device_memory_secs"),
        );
        let next = place_unit(
            fleet,
            (events, ctx.project),
            ctx.system,
            unit,
            self.attempt(events, ctx, unit),
        );
        let elsewhere = device_name(next.as_deref()) != self.device;
        let latest = || {
            let own = events.iter().rev().map(Recorded::event);
            let mut own = own.filter(|e| e.project == ctx.project && e.unit.as_deref() == Some(unit));
            own.find_map(|e| e.run.as_deref()?.parse().ok()).map(RunId)
        };
        let run = open_run(events, ctx.project, unit).map(|(run, _)| run).or_else(latest);
        if self.wait.is_none() {
            let mut event = program_event(ctx, "run_waits", unit, serde_json::json!({"reason": "limiter busy"}));
            event.run = run.map(|run| run.0.to_string());
            record(core, event);
        }
        // Run numbers start at 1; 0 stands for a unit without a journaled run.
        let run = run.unwrap_or(RunId(0));
        let desk = self.wait.get_or_insert_with(|| SlotDesk::new(FIRST_WAIT_SECS));
        desk.free(run);
        if elsewhere {
            desk.busy_at_once(run, now_secs());
        } else {
            desk.busy(run, now_secs());
        }
    }
}

/// The device of this try of the unit's gate, by what the unit needs.
fn place_unit(
    (fleet, capacity, needs): Placing<'_>,
    (events, project): (&[Recorded], &str),
    system: Os,
    unit: &str,
    number: u64,
) -> Option<Arc<RemoteRepo>> {
    let needs = needs.get(unit).cloned().unwrap_or_default();
    let fleet = remoteenvfit::usable(fleet, events, project);
    place_fit(&fleet, system, number, capacity, &needs)
}

fn now_secs() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |since| since.as_secs())
}

/// Records why the review of a unit ended without a gate result, and sends the unit to the center.
fn failed(core: &mut Core, ctx: &ReviewCtx, unit: &str, reason: &str) -> Signal {
    let data = serde_json::json!({"reason": reason});
    record(core, program_event(ctx, "review_failed", unit, data));
    Signal::NoHandIn { unit: unit.to_owned() }
}

pub(crate) fn program_event(ctx: &ReviewCtx, kind: &str, unit: &str, data: serde_json::Value) -> Event {
    Event {
        seq: 0,
        kind: kind.to_owned(),
        project: ctx.project.to_owned(),
        who: Who {
            role: Role::Program,
            session: None,
            env: None,
            model: None,
        },
        unit: Some(unit.to_owned()),
        attempt: None,
        run: None,
        device: None,
        commit: None,
        package_version: None,
        outcome: None,
        cause: None,
        data: Some(data),
    }
}

/// The value of a gate run record; a failed one is told, and the review goes on without it.
fn noted<T>(written: Result<T, CoreError>) -> Option<T> {
    written
        .inspect_err(|error| eprintln!("kapel: a gate run is not recorded: {error}"))
        .ok()
}

/// A journal fault stays set in the core; the review goes on. False when the event is not recorded.
pub(crate) fn record(core: &mut Core, event: Event) -> bool {
    let (kind, unit) = (event.kind.clone(), event.unit.clone());
    let written = core.record(event);
    if let Err(error) = &written {
        eprintln!("kapel: {kind} of unit {unit:?} is not recorded: {error}");
    }
    written.is_ok()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::runmirror::RunMirror;
    use kapel_gate::steps::StepResult;
    use kapel_model::testdir::TestDir;
    use kapel_wire::settingslog::change_list_setting;
    use serde_json::{Value, json};
    use std::error::Error;
    use std::path::PathBuf;

    type R = Result<(), Box<dyn Error>>;

    /// A core on a journal in a temp folder, which is removed on drop.
    struct Temp(TestDir, Core);

    impl Temp {
        fn new(label: &str) -> Result<Self, Box<dyn Error>> {
            let dir = TestDir::new(&format!("reviews-{label}"))?;
            real_repo(&dir)?;
            let core = Core::open(&dir.join("j.jsonl"))?;
            Ok(Self(dir, core))
        }

        fn write(&mut self, kind: &str, role: &str, data: Value) -> R {
            let event = json!({"seq": 0, "kind": kind, "project": "p", "who": {"role": role}, "data": data});
            self.1.record(serde_json::from_value(event)?)?;
            Ok(())
        }

        fn hand_in(&mut self) -> R {
            let data = json!({"unit": "U-1", "commit": "c1", "session": "1"});
            self.write("result_handed_in", "executor", data)
        }
    }

    /// A small repository in `dir` whose refs `b0` and `c1` are the base and the commit of an empty change.
    fn real_repo(dir: &Path) -> R {
        git(dir, &["init", "-q"])?;
        for tag in ["b0", "c1"] {
            git(dir, &["commit", "-q", "--allow-empty", "-m", tag])?;
            git(dir, &["tag", "-f", tag])?;
        }
        Ok(())
    }

    fn ctx() -> ReviewCtx<'static> {
        ReviewCtx {
            repo: Path::new("repo"),
            project: "p",
            env_version: "env-1",
            system: Os::Linux,
        }
    }

    fn green() -> Gate {
        let name = "test".to_owned();
        Gate {
            steps: vec![StepResult { name, exit: Some(0) }],
        }
    }

    fn green_run() -> GateRun {
        GateRun {
            gate: green(),
            prepare_output: None,
            crashed: Vec::new(),
            limiter_busy: false,
            unstarted: Vec::new(),
            missing_tools: Vec::new(),
            missing_steps: Vec::new(),
        }
    }

    fn handed_in() -> Reviews {
        let mut reviews = Reviews::default();
        reviews.handed_in("U-1", "c1", "b0");
        reviews
    }

    #[test]
    fn the_gate_starts_after_the_journalled_hand_in_and_joins_a_pass() -> R {
        let (mut temp, mut reviews) = (Temp::new("pass")?, handed_in());
        let dir = temp.0.to_path_buf();
        let ctx = ReviewCtx { repo: &dir, ..ctx() };
        let mut spawned = Vec::new();
        let mut spawn = |_: &[Recorded], unit: &str, commit: &str, _: Arc<AtomicBool>| {
            spawned.push(format!("{unit} {commit}"));
            std::thread::spawn(green_run)
        };
        assert_eq!(reviews.advance(&mut temp.1, &ctx, &mut spawn), []);
        assert!(reviews.pending["U-1"].thread.is_none());
        temp.hand_in()?;
        temp.write(
            "session_created",
            "reviewer",
            json!({"number": "2", "role": "reviewer"}),
        )?;
        assert!(reviews.waits_for_review("U-1"));
        let early = reviews.answer(&mut temp.1, &ctx, "U-1", "2", Some("VERDICT: pass\nfine"));
        assert_eq!((early, reviews.waits_for_review("U-1")), (None, false));
        let mut signals = Vec::new();
        while signals.is_empty() {
            signals = reviews.advance(&mut temp.1, &ctx, &mut spawn);
            std::thread::yield_now();
        }
        assert!(
            matches!(signals.as_slice(), [Signal::Gated { unit, base, commit, gate, verdict, .. }]
            if unit == "U-1" && base == "b0" && commit == "c1" && *gate == green() && verdict.accepted())
        );
        assert_eq!(spawned, ["U-1 c1"]);
        assert!(reviews.pending.is_empty());
        Ok(())
    }

    #[test]
    fn the_mirror_of_the_run_list_sees_the_gate_run_start_and_leave() -> R {
        let (mut temp, mut reviews) = (Temp::new("runlist")?, handed_in());
        temp.hand_in()?;
        let pool = kapel_device::Pool::new();
        let mut mirror = RunMirror::from_events(temp.1.events_after(0), "p");
        let (release, held) = std::sync::mpsc::channel::<()>();
        let mut held = Some(held);
        let mut spawn = |_: &[Recorded], _: &str, _: &str, _: Arc<AtomicBool>| {
            let held = held.take();
            std::thread::spawn(move || {
                let _released = held.map(|held| held.recv());
                green_run()
            })
        };
        reviews.advance(&mut temp.1, &ctx(), &mut spawn);
        mirror.follow(&mut temp.1, &pool)?;
        assert_eq!(mirror.list.running_on("local"), [RunId(1)]);
        release.send(())?;
        while reviews.pending["U-1"].gate.is_none() {
            reviews.advance(&mut temp.1, &ctx(), &mut spawn);
            std::thread::yield_now();
        }
        mirror.follow(&mut temp.1, &pool)?;
        assert!(mirror.list.running_on("local").is_empty() && mirror.list.runs().is_empty());
        let events = temp.1.events_after(0).iter().map(Recorded::event);
        let runs: Vec<_> = events.filter(|e| e.run.is_some()).collect();
        assert!(runs.iter().all(|e| e.unit.is_none()));
        assert_eq!(runs.last().and_then(|e| e.outcome), Some(RunOutcome::Green));
        Ok(())
    }

    #[test]
    fn a_gate_run_left_open_by_a_restart_is_ended_at_the_first_turn() -> R {
        let mut temp = Temp::new("left")?;
        let run = gaterun::begin(&mut temp.1, "p", "U-1", "local")?;
        Reviews::default().advance(&mut temp.1, &ctx(), &mut |_, _, _, _| std::thread::spawn(green_run));
        let mirror = RunMirror::from_events(temp.1.events_after(0), "p");
        assert!(mirror.list.running_on("local").is_empty());
        let last = temp.1.events_after(0).last().map(Recorded::event);
        let last = last.and_then(|e| Some((e.run.clone()?, e.outcome?)));
        assert_eq!(last, Some((run.0.to_string(), RunOutcome::NoResult)));
        Ok(())
    }

    #[test]
    fn a_failed_prepare_is_recorded_once_and_only_with_its_output() -> R {
        for (label, output) in [("prepare", Some("no network")), ("silent", None)] {
            let (mut temp, mut reviews) = (Temp::new(label)?, handed_in());
            temp.hand_in()?;
            let mut spawn = |_: &[Recorded], _: &str, _: &str, _: Arc<AtomicBool>| {
                let prepare_output = output.map(str::to_owned);
                std::thread::spawn(|| GateRun {
                    gate: green(),
                    prepare_output,
                    crashed: Vec::new(),
                    limiter_busy: false,
                    unstarted: Vec::new(),
                    missing_tools: Vec::new(),
                    missing_steps: Vec::new(),
                })
            };
            while reviews.pending["U-1"].gate.is_none() {
                reviews.advance(&mut temp.1, &ctx(), &mut spawn);
                std::thread::yield_now();
            }
            // A later pass of the same review, still without an answer, records nothing more.
            assert_eq!(reviews.advance(&mut temp.1, &ctx(), &mut spawn), []);
            let events = temp.1.events_after(0).iter().map(Recorded::event);
            let got: Vec<_> = events
                .filter(|event| event.kind == "prepare_failed")
                .map(|e| {
                    (
                        e.who.role,
                        e.project.as_str(),
                        e.unit.as_deref(),
                        e.commit.as_deref(),
                        &e.data,
                    )
                })
                .collect();
            let data = output.map(|output| Some(json!({"output": output, "gate": "unit"})));
            let want: Vec<_> = data
                .iter()
                .map(|data| (Role::Program, "p", Some("U-1"), Some("c1"), data))
                .collect();
            assert_eq!(got, want);
        }
        Ok(())
    }

    #[test]
    fn an_unreadable_answer_sends_the_unit_to_the_center_and_is_recorded() -> R {
        let (mut temp, mut reviews) = (Temp::new("unreadable")?, handed_in());
        let signal = reviews.answer(&mut temp.1, &ctx(), "U-1", "2", Some("looks good"));
        assert_eq!(signal, Some(Signal::NoHandIn { unit: "U-1".into() }));
        let last = temp.1.events_after(0).last().map(Recorded::event);
        let last = last.map(|e| (e.kind.as_str(), e.who.role, e.unit.as_deref()));
        assert_eq!(last, Some(("review_failed", Role::Program, Some("U-1"))));
        assert_eq!(reviews.answer(&mut temp.1, &ctx(), "U-1", "2", None), None);
        Ok(())
    }

    #[test]
    fn a_rejected_reviewer_with_missing_capabilities_names_them() -> R {
        let (mut temp, mut reviews) = (Temp::new("refused")?, handed_in());
        let why = RejectReason::MissingCapabilities(vec!["a".into(), "b".into()]);
        let signal = reviews.refused(&mut temp.1, &ctx(), "U-1", "2", &why);
        assert_eq!(signal, Some(Signal::NoHandIn { unit: "U-1".into() }));
        let last = temp.1.events_after(0).last().map(Recorded::event);
        let reason = last.and_then(|e| e.data.as_ref()).map(|data| data["reason"].clone());
        let want = "the reviewer session was rejected: missing capabilities: a, b";
        assert_eq!(reason, Some(json!(want)));
        assert_eq!(reviews.refused(&mut temp.1, &ctx(), "U-1", "2", &why), None);
        Ok(())
    }

    #[test]
    fn a_reviewer_refused_for_its_version_also_names_the_missing_capabilities() -> R {
        for (missing, tail) in [
            (vec!["a".into(), "b".into()], ", missing capabilities: a, b"),
            (Vec::new(), ""),
        ] {
            let (mut temp, mut reviews) = (Temp::new("refused-version")?, handed_in());
            let (pinned, seen) = ("2".into(), "1".into());
            let why = RejectReason::VersionMismatch { pinned, seen, missing };
            reviews.refused(&mut temp.1, &ctx(), "U-1", "2", &why);
            let last = temp.1.events_after(0).last().map(Recorded::event);
            let reason = last.and_then(|e| e.data.as_ref()).map(|data| data["reason"].clone());
            let want = format!("the reviewer session was rejected: version mismatch, pinned 2, seen 1{tail}");
            assert_eq!(reason, Some(json!(want)));
        }
        Ok(())
    }

    #[test]
    fn a_readable_answer_is_stored_and_the_unit_no_longer_waits_for_a_review() -> R {
        let (mut temp, mut reviews) = (Temp::new("readable")?, handed_in());
        assert!(reviews.waits_for_review("U-1"));
        let signal = reviews.answer(&mut temp.1, &ctx(), "U-1", "2", Some("VERDICT: pass\nfine"));
        assert_eq!((signal, reviews.waits_for_review("U-1")), (None, false));
        Ok(())
    }

    #[test]
    fn an_answered_review_is_journaled_and_read_back_for_its_commit_only() -> R {
        let (mut temp, mut reviews) = (Temp::new("answered")?, handed_in());
        reviews.answer(&mut temp.1, &ctx(), "U-1", "2", Some("VERDICT: pass\nfine"));
        let events = temp.1.events_after(0);
        let want = reviewanswers::Answer {
            session: "2".into(),
            passed: true,
            reasons: "fine".into(),
        };
        assert_eq!(reviewanswers::read(events, "p", "U-1", "c1"), (Some(want), None));
        assert_eq!(reviewanswers::read(events, "p", "U-1", "c2"), (None, None));
        Ok(())
    }

    #[test]
    fn a_rejected_reviewer_start_sends_the_unit_to_the_center() -> R {
        let (mut temp, mut reviews) = (Temp::new("rejected")?, handed_in());
        temp.hand_in()?;
        temp.write("session_start_rejected", "reviewer", json!({"unit": "U-1"}))?;
        let signals = reviews.advance(&mut temp.1, &ctx(), &mut |_, _, _, _| std::thread::spawn(green_run));
        assert_eq!(signals, [Signal::NoHandIn { unit: "U-1".into() }]);
        Ok(())
    }

    #[test]
    fn a_crashed_system_check_is_recorded_and_the_unit_is_not_passed() -> R {
        use kapel_env::change::Actor;
        use kapel_env::package::{Package, Version};
        use kapel_runs::local::Crashed;
        use kapel_system::{edit::Edit, record::Author, system::System};
        use kapel_wire::systemword::{Asked, change_system, create_system};
        let (mut temp, mut reviews) = (Temp::new("crash")?, handed_in());
        let who = Who {
            role: Role::Center,
            session: Some("s7".into()),
            env: None,
            model: None,
        };
        let author = Author::new(who).map_err(|e| format!("{e:?}"))?;
        let asked = Asked {
            project: "p",
            actor: &Actor::Center,
            author: &author,
        };
        let package = Package {
            version: Version(1),
            elements: vec![],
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
            package,
        };
        create_system(&mut temp.1, asked, web).map_err(|e| format!("{e:?}"))?;
        change_system(&mut temp.1, asked, "web", &Edit::SetLogic("worse".into()), "tweak")
            .map_err(|e| format!("{e:?}"))?;
        let given = json!({"seq": 0, "kind": "unit_given_out", "project": "p", "unit": "U-1",
            "who": {"role": "program"}, "data": {"system": "web"}});
        temp.1.record(serde_json::from_value(given)?)?;
        temp.hand_in()?;
        let mut spawn = |_: &[Recorded], _: &str, _: &str, _: Arc<AtomicBool>| {
            std::thread::spawn(|| GateRun {
                gate: Gate {
                    steps: vec![StepResult {
                        name: "system check style".into(),
                        exit: Some(-9),
                    }],
                },
                prepare_output: None,
                crashed: vec![Crashed {
                    step: "system check style".into(),
                    exit: -9,
                }],
                limiter_busy: false,
                unstarted: Vec::new(),
                missing_tools: Vec::new(),
                missing_steps: Vec::new(),
            })
        };
        while reviews.pending["U-1"].gate.is_none() {
            reviews.advance(&mut temp.1, &ctx(), &mut spawn);
            std::thread::yield_now();
        }
        let kinds: Vec<_> = temp.1.events_after(0).iter().map(|r| r.event().kind.clone()).collect();
        assert!(kinds.contains(&"guard_crashed".to_owned()));
        assert!(kinds.contains(&"package_restored".to_owned()));
        assert_ne!(reviews.pending["U-1"].gate, Some(green()));
        Ok(())
    }

    #[test]
    fn a_unit_gate_notes_the_steps_of_a_missed_tool_and_its_green_repeat_withdraws_the_item() -> R {
        let (mut temp, mut reviews) = (Temp::new("toolback")?, handed_in());
        temp.hand_in()?;
        let mut runs = 0;
        let mut spawn = |_: &[Recorded], _: &str, _: &str, _: Arc<AtomicBool>| {
            runs += 1;
            let mut run = green_run();
            if runs == 1 {
                run.gate.steps[0].exit = None;
                run.missing_tools = vec!["bandit".to_owned()];
            }
            std::thread::spawn(move || run)
        };
        while reviews.pending.get("U-1").is_some_and(|p| p.gate.is_none()) {
            reviews.advance(&mut temp.1, &ctx(), &mut spawn);
            std::thread::yield_now();
        }
        let kinds: Vec<_> = temp.1.events_after(0).iter().map(|r| r.event().kind.as_str()).collect();
        assert!(kinds.contains(&"tool_missing_steps"));
        assert!(kinds.contains(&"inbox_item_withdrawn"));
        Ok(())
    }

    #[test]
    fn a_busy_limiter_is_a_wait_and_the_gate_is_retried() -> R {
        let (mut temp, mut reviews) = (Temp::new("busy")?, handed_in());
        let dir = temp.0.to_path_buf();
        let ctx = ReviewCtx { repo: &dir, ..ctx() };
        temp.hand_in()?;
        let started = json!({"seq": 0, "kind": "run_started", "project": "p", "unit": "U-1", "run": "7",
            "device": "d", "who": {"role": "program"}});
        temp.1.record(serde_json::from_value(started)?)?;
        let reviewer = json!({"number": "2", "role": "reviewer"});
        temp.write("session_created", "reviewer", reviewer)?;
        reviews.answer(&mut temp.1, &ctx, "U-1", "2", Some("VERDICT: pass\nfine"));
        let mut spawned = 0;
        let mut spawn = |_: &[Recorded], _: &str, _: &str, _: Arc<AtomicBool>| {
            spawned += 1;
            let limiter_busy = spawned < 3;
            std::thread::spawn(move || GateRun {
                limiter_busy,
                ..green_run()
            })
        };
        for _ in 0..2 {
            assert_eq!(reviews.advance(&mut temp.1, &ctx, &mut spawn), []);
            while reviews.pending["U-1"].thread.is_some() {
                assert_eq!(reviews.advance(&mut temp.1, &ctx, &mut spawn), []);
                std::thread::yield_now();
            }
            // Before the wait is due nothing starts.
            assert_eq!(reviews.advance(&mut temp.1, &ctx, &mut spawn), []);
            assert!(reviews.pending["U-1"].thread.is_none() && reviews.pending["U-1"].gate.is_none());
            // Move the start of the wait into the past.
            let review = reviews.pending.get_mut("U-1").ok_or("no review")?;
            let desk = review.wait.as_mut().ok_or("no wait")?;
            desk.free(RunId(7));
            desk.busy(RunId(7), 0);
        }
        let mut signals = Vec::new();
        while signals.is_empty() {
            signals = reviews.advance(&mut temp.1, &ctx, &mut spawn);
            std::thread::yield_now();
        }
        assert!(matches!(signals.as_slice(), [Signal::Gated { gate, .. }] if *gate == green()));
        assert_eq!(spawned, 3);
        let events = temp.1.events_after(0).iter().map(Recorded::event);
        let waits: Vec<_> = events.filter(|e| e.kind == "run_waits").collect();
        let waits: Vec<_> = waits.iter().map(|e| (e.run.as_deref(), &e.data)).collect();
        assert_eq!(waits, [(Some("7"), &Some(json!({"reason": "limiter busy"})))]);
        Ok(())
    }

    #[test]
    fn five_busy_attempts_are_one_run_one_wait_and_growing_pauses() -> R {
        let (mut temp, mut reviews) = (Temp::new("busy-five")?, handed_in());
        temp.hand_in()?;
        let reviewer = json!({"number": "2", "role": "reviewer"});
        temp.write("session_created", "reviewer", reviewer)?;
        reviews.answer(&mut temp.1, &ctx(), "U-1", "2", Some("VERDICT: pass\nfine"));
        let mut spawned = 0;
        let mut spawn = |_: &[Recorded], _: &str, _: &str, _: Arc<AtomicBool>| {
            spawned += 1;
            let limiter_busy = spawned <= 5;
            std::thread::spawn(move || GateRun {
                limiter_busy,
                ..green_run()
            })
        };
        let mut pauses = Vec::new();
        for _ in 0..5 {
            reviews.advance(&mut temp.1, &ctx(), &mut spawn);
            while reviews.pending["U-1"].thread.is_some() {
                reviews.advance(&mut temp.1, &ctx(), &mut spawn);
                std::thread::yield_now();
            }
            let desk = reviews.pending.get_mut("U-1").and_then(|review| review.wait.as_mut());
            let desk = desk.ok_or("no wait")?;
            pauses.push(desk.threshold_secs);
            // Move the start of the wait into the past.
            desk.free(RunId(1));
            desk.busy(RunId(1), 0);
            desk.threshold_secs = pauses[pauses.len() - 1];
        }
        let mut signals = Vec::new();
        while signals.is_empty() {
            signals = reviews.advance(&mut temp.1, &ctx(), &mut spawn);
            std::thread::yield_now();
        }
        assert_eq!(pauses, [10, 20, 40, 60, 60]);
        let events: Vec<_> = temp.1.events_after(0).iter().map(Recorded::event).collect();
        let count = |kind: &str| events.iter().filter(|e| e.kind == kind).count();
        assert_eq!(
            (count("run_queued"), count("run_waits"), count("run_finished")),
            (1, 1, 1)
        );
        assert_eq!(
            events.iter().find(|e| e.kind == "run_finished").and_then(|e| e.outcome),
            Some(RunOutcome::Green)
        );
        Ok(())
    }

    #[test]
    fn a_gate_without_a_result_is_started_again_up_to_the_limit() -> R {
        for (label, lost, starts) in [("lost-once", 1, 2), ("lost-always", usize::MAX, 3)] {
            let (mut temp, mut reviews) = (Temp::new(label)?, handed_in());
            let dir = temp.0.to_path_buf();
            let ctx = ReviewCtx { repo: &dir, ..ctx() };
            temp.hand_in()?;
            let reviewer = json!({"number": "2", "role": "reviewer"});
            temp.write("session_created", "reviewer", reviewer)?;
            reviews.answer(&mut temp.1, &ctx, "U-1", "2", Some("VERDICT: pass\nfine"));
            let mut spawned = 0;
            let mut spawn = |_: &[Recorded], _: &str, _: &str, _: Arc<AtomicBool>| {
                spawned += 1;
                let mut run = green_run();
                if spawned <= lost {
                    run.gate.steps[0].exit = None;
                }
                std::thread::spawn(move || run)
            };
            let mut signals = Vec::new();
            while signals.is_empty() {
                signals = reviews.advance(&mut temp.1, &ctx, &mut spawn);
                std::thread::yield_now();
            }
            let want = if starts > lost {
                RunOutcome::Green
            } else {
                RunOutcome::NoResult
            };
            assert!(matches!(signals.as_slice(), [Signal::Gated { gate, .. }] if gate.outcome() == want));
            assert_eq!(spawned, starts);
            let events = temp.1.events_after(0).iter().map(Recorded::event);
            let retried: Vec<_> = events.filter(|e| e.kind == "gate_retried").collect();
            let retried: Vec<_> = retried
                .iter()
                .map(|e| (e.unit.as_deref(), e.commit.as_deref(), &e.data))
                .collect();
            let tries: Vec<_> = (1..starts).map(|number| Some(json!({"try": number}))).collect();
            let want: Vec<_> = tries.iter().map(|data| (Some("U-1"), Some("c1"), data)).collect();
            assert_eq!(retried, want);
        }
        Ok(())
    }

    #[test]
    #[cfg(target_os = "linux")]
    fn a_gate_without_a_result_is_retried_on_a_fleet_device_when_there_is_one() -> R {
        use crate::placer::Offer;
        use crate::remoteclone::tests::{Fixture, LOCAL_SH};
        use kapel_runs::device::DeviceView;
        let cases = [
            ("moved", 1, false, 1, "dev-a"),
            ("stays", 0, false, 2, "local"),
            ("busy", 1, true, 2, "local"),
            ("lacks", 1, false, 2, "local"),
        ];
        for (label, devices, busy, starts, device) in cases {
            let (mut temp, fixture) = (Temp::new(label)?, Fixture::new(&format!("reviews-{label}"), LOCAL_SH));
            let (commit, repo) = (fixture.commit(), fixture.0.join("repo"));
            let data = json!({"unit": "U-1", "commit": commit, "session": "1"});
            temp.write("result_handed_in", "executor", data)?;
            temp.write(
                "session_created",
                "reviewer",
                json!({"number": "2", "role": "reviewer"}),
            )?;
            let ctx = ReviewCtx { repo: &repo, ..ctx() };
            let mut reviews = Reviews::default();
            let fleet = std::iter::repeat_with(|| ("dev-a".to_owned(), Arc::new(fixture.remote())));
            reviews.set_fleet(fleet.take(devices).collect());
            let lacks = label == "lacks";
            if lacks {
                let needs = Requirements::from_json(r#"{"programs":["cc"]}"#).map_err(|e| format!("{e:?}"))?;
                reviews.set_needs([("U-1".to_owned(), needs)].into());
            }
            if busy || lacks {
                let placer = Placer::default();
                let view = DeviceView {
                    name: "dev-a".to_owned(),
                    os: kapel_runs::run::Os::Linux,
                    programs: Default::default(),
                    total_memory_mb: 1024,
                    free_memory_mb: 1024,
                    free_cpu_percent: if busy { 5 } else { 80 },
                };
                placer.publish(Offer {
                    views: vec![view],
                    min_free_cpu: 10,
                    ..Offer::default()
                });
                reviews.set_capacity(Some(placer));
            }
            reviews.handed_in("U-1", &commit, &commit);
            reviews.answer(&mut temp.1, &ctx, "U-1", "2", Some("VERDICT: pass\nfine"));
            let steps = |_, _: &str, _| {
                let step = Step {
                    name: "test".into(),
                    run: "true".into(),
                    heavy: false,
                    timeout_secs: 60,
                };
                vec![(step, false)]
            };
            let mut spawned = 0;
            let mut spawn = |_: &[Recorded], _: &str, _: &str, _: Arc<AtomicBool>, _| {
                spawned += 1;
                let mut run = green_run();
                if spawned == 1 {
                    run.gate.steps[0].exit = None;
                }
                std::thread::spawn(move || run)
            };
            let mut signals = Vec::new();
            while signals.is_empty() {
                signals = reviews.advance_reusing(&mut temp.1, &ctx, &|_, _| Vec::new(), &steps, &mut spawn);
                std::thread::yield_now();
            }
            assert!(matches!(signals.as_slice(), [Signal::Gated { gate, .. }] if *gate == green()));
            assert_eq!(spawned, starts);
            let events = temp.1.events_after(0).iter().map(Recorded::event);
            let named = events.filter(|e| e.device.is_some());
            let named: Vec<_> = named
                .map(|e| (e.kind.as_str(), e.device.as_deref().unwrap_or("")))
                .collect();
            let want = [
                ("run_started", "local"),
                ("run_finished", "local"),
                ("gate_retried", device),
                ("run_started", device),
                ("run_finished", device),
                ("unit_gate_ran", device),
            ];
            assert_eq!(named, want);
        }
        Ok(())
    }

    #[test]
    #[cfg(target_os = "linux")]
    fn a_unit_gate_whose_local_limiter_is_busy_goes_to_the_fleet_device_next_step_with_the_wait_due_at_once() -> R {
        use crate::remoteclone::tests::{Fixture, LOCAL_SH};
        let (mut temp, fixture) = (Temp::new("moved-busy")?, Fixture::new("reviews-moved-busy", LOCAL_SH));
        let (commit, repo) = (fixture.commit(), fixture.0.join("repo"));
        let data = json!({"unit": "U-1", "commit": commit, "session": "1"});
        temp.write("result_handed_in", "executor", data)?;
        temp.write(
            "session_created",
            "reviewer",
            json!({"number": "2", "role": "reviewer"}),
        )?;
        let ctx = ReviewCtx { repo: &repo, ..ctx() };
        let mut reviews = Reviews::default();
        reviews.set_fleet([("dev-a".to_owned(), Arc::new(fixture.remote()))].into());
        reviews.handed_in("U-1", &commit, &commit);
        reviews.answer(&mut temp.1, &ctx, "U-1", "2", Some("VERDICT: pass\nfine"));
        let steps = |_, _: &str, _| {
            let step = Step {
                name: "test".into(),
                run: "true".into(),
                heavy: false,
                timeout_secs: 60,
            };
            vec![(step, false)]
        };
        let mut spawned = 0;
        let mut spawn = |_: &[Recorded], _: &str, _: &str, _: Arc<AtomicBool>, _| {
            spawned += 1;
            std::thread::spawn(|| GateRun {
                limiter_busy: true,
                ..green_run()
            })
        };
        let mut advance = |reviews: &mut Reviews, temp: &mut Temp| {
            reviews.advance_reusing(&mut temp.1, &ctx, &|_, _| Vec::new(), &steps, &mut spawn)
        };
        assert!(advance(&mut reviews, &mut temp).is_empty());
        while reviews.pending["U-1"].thread.is_some() {
            assert!(advance(&mut reviews, &mut temp).is_empty());
            std::thread::yield_now();
        }
        assert!(reviews.pending["U-1"].wait.is_some());
        assert!(advance(&mut reviews, &mut temp).is_empty());
        assert!(
            reviews.pending["U-1"].thread.is_some(),
            "the gate was launched without the first pause"
        );
        assert_eq!(reviews.pending["U-1"].device, "dev-a");
        let events = temp.1.events_after(0).iter().map(Recorded::event);
        assert_eq!(events.filter(|e| e.kind == "gate_retried").count(), 0);
        assert_eq!(spawned, 1);
        Ok(())
    }

    #[test]
    #[cfg(target_os = "linux")]
    fn the_reason_of_a_device_step_with_no_result_is_journaled_once() -> R {
        use crate::mutantlist::ListAsk;
        use crate::remoteclone::tests::{Fixture, LOCAL_SH};
        use kapel_runs::local::Unstarted;
        for (label, device) in [("device", true), ("local", false)] {
            let (mut temp, fixture) = (Temp::new(label)?, Fixture::new(&format!("reviews-{label}"), LOCAL_SH));
            let (commit, repo) = (fixture.commit(), fixture.0.join("repo"));
            temp.write(
                "result_handed_in",
                "executor",
                json!({"unit": "U-1", "commit": commit, "session": "1"}),
            )?;
            temp.write(
                "session_created",
                "reviewer",
                json!({"number": "2", "role": "reviewer"}),
            )?;
            let ctx = ReviewCtx { repo: &repo, ..ctx() };
            let mut reviews = Reviews::default();
            if device {
                reviews.set_fleet([("dev-a".to_owned(), Arc::new(fixture.remote()))].into());
                reviews.set_mutants(Some(MutantAsk {
                    list: ListAsk {
                        project: "p".into(),
                        limiter: Default::default(),
                        timeout: 30,
                    },
                    repo: PathBuf::new(),
                    folder: temp.0.join("mutants"),
                    base: String::new(),
                    commit: String::new(),
                    commands: kapel_project::fastchecks::Mutants {
                        coverage: "c".into(),
                        candidates: "d".into(),
                        run: "r".into(),
                        timeout: 30,
                    },
                    store: PathBuf::new(),
                    pick: Default::default(),
                }));
            }
            reviews.handed_in("U-1", &commit, &commit);
            reviews.answer(&mut temp.1, &ctx, "U-1", "2", Some("VERDICT: pass\nfine"));
            let steps = |_, _: &str, _| {
                let step = Step {
                    name: "test".into(),
                    run: "true".into(),
                    heavy: false,
                    timeout_secs: 60,
                };
                vec![(step, false)]
            };
            let mut spawned = 0;
            let mut spawn = |_: &[Recorded], _: &str, _: &str, _: Arc<AtomicBool>, _| {
                spawned += 1;
                let mut run = green_run();
                if device {
                    run.gate.steps[0].exit = None;
                } else {
                    let (step, text) = ("mutants".to_owned(), "the limiter is gone".to_owned());
                    run.unstarted.push(Unstarted { step, text });
                }
                std::thread::spawn(move || run)
            };
            let mut signals = Vec::new();
            while signals.is_empty() {
                signals = reviews.advance_reusing(&mut temp.1, &ctx, &|_, _| Vec::new(), &steps, &mut spawn);
                std::thread::yield_now();
            }
            let events = temp.1.events_after(0).iter().map(Recorded::event);
            let told: Vec<_> = events.filter(|e| e.kind == "gate_step_output").collect();
            let told: Vec<_> = told.iter().map(|e| (e.commit.as_deref(), e.data.as_ref())).collect();
            if device {
                let [(first, Some(ran)), (commit_of, Some(data))] = told.as_slice() else {
                    return Err(format!("{told:?}").into());
                };
                assert_eq!(
                    (*first, &ran["step"], &ran["exit"]),
                    (Some(commit.as_str()), &json!("test"), &json!(0))
                );
                assert_eq!(
                    (*commit_of, &data["step"], &data["exit"]),
                    (Some(commit.as_str()), &json!("mutants"), &Value::Null)
                );
                assert!(
                    data["output"]
                        .as_str()
                        .is_some_and(|text| text.starts_with("no result: "))
                );
            } else {
                assert!(told.is_empty());
            }
        }
        Ok(())
    }

    #[test]
    #[cfg(target_os = "linux")]
    fn a_gate_placed_on_a_device_is_judged_by_the_known_red_of_an_existing_project() -> R {
        use crate::remoteclone::tests::{Fixture, LOCAL_SH};
        use kapel_project::card::ProjectKind;
        let cases = [
            (ProjectKind::Existing, "a", RunOutcome::Green),
            (ProjectKind::Existing, "b", RunOutcome::Red),
            (ProjectKind::New, "a", RunOutcome::Red),
        ];
        for (number, (kind, failing, want)) in cases.into_iter().enumerate() {
            let temp = Temp::new(&format!("judged-{number}"));
            let (mut temp, fixture) = (temp?, Fixture::new(&format!("reviews-judged-{number}"), LOCAL_SH));
            let (commit, repo) = (fixture.commit(), fixture.0.join("repo"));
            let owner = kapel_journal::Who {
                role: kapel_model::Role::Owner,
                session: None,
                env: None,
                model: None,
            };
            let registered = crate::wire_register::register_event(temp.1.events_after(0), "p", kind, owner)?;
            temp.1.record(registered.ok_or("registered twice")?.1)?;
            let red = ["a".to_owned()];
            if kind == ProjectKind::Existing {
                kapel_wire::knownredlog::record_known_red(&mut temp.1, "p", &commit, &red)?;
            }
            let data = json!({"unit": "U-1", "commit": commit, "session": "1"});
            temp.write("result_handed_in", "executor", data)?;
            let role = json!({"number": "2", "role": "reviewer"});
            temp.write("session_created", "reviewer", role)?;
            let ctx = ReviewCtx { repo: &repo, ..ctx() };
            let mut reviews = Reviews::default();
            reviews.set_fleet([("dev-a".to_owned(), Arc::new(fixture.remote()))].into());
            reviews.handed_in("U-1", &commit, &commit);
            reviews.answer(&mut temp.1, &ctx, "U-1", "2", Some("VERDICT: pass\nfine"));
            let run = format!("echo 'test-outcome: {failing} | fail'; false");
            let steps = |_, _: &str, _| {
                let step = Step {
                    name: "test".into(),
                    run: run.clone(),
                    heavy: false,
                    timeout_secs: 60,
                };
                vec![(step, false)]
            };
            let mut spawn = |_: &[Recorded], _: &str, _: &str, _: Arc<AtomicBool>, _| {
                let mut run = green_run();
                run.gate.steps[0].exit = None;
                std::thread::spawn(move || run)
            };
            let mut signals = Vec::new();
            while signals.is_empty() {
                signals = reviews.advance_reusing(&mut temp.1, &ctx, &|_, _| Vec::new(), &steps, &mut spawn);
                std::thread::yield_now();
            }
            assert!(matches!(signals.as_slice(), [Signal::Gated { gate, .. }] if gate.outcome() == want));
        }
        Ok(())
    }

    fn git(dir: &Path, args: &[&str]) -> Result<String, Box<dyn Error>> {
        let who = ["-c", "user.name=t", "-c", "user.email=t"];
        let out = std::process::Command::new("git")
            .current_dir(dir)
            .args(who)
            .args(args)
            .output()?;
        Ok(String::from_utf8(out.stdout)?.trim().to_owned())
    }

    fn advance(temp: &mut Temp, reviews: &mut Reviews, until_signal: bool) -> Vec<Signal> {
        let ctx = ReviewCtx { repo: &temp.0, ..ctx() };
        let mut spawn = |_: &[Recorded], _: &str, _: &str, _: Arc<AtomicBool>| std::thread::spawn(green_run);
        loop {
            let signals = reviews.advance(&mut temp.1, &ctx, &mut spawn);
            if !until_signal || !signals.is_empty() {
                return signals;
            }
            std::thread::yield_now();
        }
    }

    /// A unit that deletes its only test, passed by reviewer 2, and the second reviewer 3 started.
    fn asked(label: &str) -> Result<(Temp, Reviews), Box<dyn Error>> {
        let mut temp = Temp::new(label)?;
        let dir = temp.0.to_path_buf();
        git(&dir, &["init", "-q"])?;
        std::fs::write(dir.join("a.rs"), "#[test]\nfn a() {\n    assert!(x);\n}\n")?;
        git(&dir, &["add", "-A"])?;
        git(&dir, &["commit", "-qm", "base"])?;
        let base = git(&dir, &["rev-parse", "HEAD"])?;
        std::fs::write(dir.join("a.rs"), "fn b() {}\n")?;
        git(&dir, &["commit", "-qam", "unit"])?;
        let commit = git(&dir, &["rev-parse", "HEAD"])?;
        temp.write(
            "result_handed_in",
            "executor",
            json!({"unit": "U-1", "commit": commit, "session": "1"}),
        )?;
        temp.write(
            "session_created",
            "reviewer",
            json!({"number": "2", "role": "reviewer"}),
        )?;
        let mut reviews = Reviews::default();
        reviews.handed_in("U-1", &commit, &base);
        let answer = reviews.answer(&mut temp.1, &ctx(), "U-1", "2", Some("VERDICT: pass\nfine"));
        assert_eq!(answer, None);
        let signals = advance(&mut temp, &mut reviews, true);
        assert!(matches!(signals.as_slice(), [Signal::WeakeningReview { .. }]));
        temp.write(
            "session_created",
            "reviewer",
            json!({"number": "3", "role": "reviewer"}),
        )?;
        let started = json!({"session": "3", "commit": commit});
        let event = json!({"seq": 0, "kind": "weakening_review_started", "project": "p", "unit": "U-1",
            "commit": commit, "who": {"role": "program"}, "data": started});
        temp.1.record(serde_json::from_value(event)?)?;
        Ok((temp, reviews))
    }

    fn weakening_reviews(temp: &Temp) -> Vec<Option<bool>> {
        let events = temp.1.events_after(0).iter().map(Recorded::event);
        let found = events.filter(|e| e.kind == "weakening_review");
        found
            .map(|e| e.data.as_ref().and_then(|d| d["accepted"].as_bool()))
            .collect()
    }

    #[test]
    fn an_accepted_second_answer_records_the_weakening_review_and_gives_gated() -> R {
        let (mut temp, mut reviews) = asked("second-pass")?;
        let answer = reviews.answer(&mut temp.1, &ctx(), "U-1", "3", Some("VERDICT: pass\nok"));
        assert_eq!(answer, None);
        let signals = advance(&mut temp, &mut reviews, false);
        assert!(matches!(signals.as_slice(), [Signal::Gated { verdict, .. }] if verdict.accepted()));
        assert_eq!(weakening_reviews(&temp), [Some(true)]);
        Ok(())
    }

    #[test]
    fn the_ordinary_reviewer_cannot_answer_for_the_second_one() -> R {
        let (mut temp, mut reviews) = asked("second-number")?;
        let answer = reviews.answer(&mut temp.1, &ctx(), "U-1", "2", Some("VERDICT: pass\nagain"));
        assert_eq!(answer, None);
        assert_eq!(advance(&mut temp, &mut reviews, false), []);
        assert_eq!(
            (reviews.waits_for_review("U-1"), weakening_reviews(&temp)),
            (true, vec![])
        );
        Ok(())
    }

    #[test]
    fn a_failed_second_answer_never_opens_the_weakened_tests_step() -> R {
        let (mut temp, mut reviews) = asked("second-fail")?;
        let commit = git(&temp.0, &["rev-parse", "HEAD"])?;
        reviews.answer(&mut temp.1, &ctx(), "U-1", "3", Some("VERDICT: fail\nweak"));
        advance(&mut temp, &mut reviews, false);
        let events = temp.1.events_after(0);
        let reviewed = crate::wire_weakening::already_reviewed(events, "p", "U-1", &commit, "env-1");
        assert_eq!((weakening_reviews(&temp), reviewed), (vec![Some(false)], false));
        Ok(())
    }

    /// Reviews unit U-1 once more under the journal as it is, and gives the Gated signal's env_version.
    fn gated_env(temp: &mut Temp) -> Result<String, Box<dyn Error>> {
        let mut reviews = handed_in();
        assert_eq!(
            reviews.answer(&mut temp.1, &ctx(), "U-1", "2", Some("VERDICT: pass\nfine")),
            None
        );
        match advance(temp, &mut reviews, true).as_slice() {
            [Signal::Gated { env_version, .. }] => Ok(env_version.clone()),
            other => Err(format!("{other:?}").into()),
        }
    }

    #[test]
    fn the_gated_env_version_equals_the_key_stored_before_the_run_prepared_an_environment() -> R {
        let mut temp = Temp::new("stored-key")?;
        temp.hand_in()?;
        temp.write(
            "session_created",
            "reviewer",
            json!({"number": "2", "role": "reviewer"}),
        )?;
        let home = temp.0.join("home");
        let mut reviews = handed_in();
        reviews.pending.get_mut("U-1").ok_or("no review")?.data_home = home.clone();
        let ctx = ReviewCtx { repo: &temp.0, ..ctx() };
        let store = kapel_runs::store::ProjectStore::new(&home, ctx.project.as_ref()).ok_or("no store")?;
        let venv = store.root().join("deps/py-x");
        let mut spawn = |_: &[Recorded], _: &str, _: &str, _: Arc<AtomicBool>| {
            let venv = venv.clone();
            std::thread::spawn(move || {
                let site = venv.join("lib/python3.12/site-packages/pytest.dist-info");
                let made = std::fs::create_dir_all(site).and_then(|()| std::fs::write(venv.join("done"), ""));
                assert!(made.is_ok());
                green_run()
            })
        };
        assert_eq!(
            reviews.answer(&mut temp.1, &ctx, "U-1", "2", Some("VERDICT: pass\nfine")),
            None
        );
        let gated = loop {
            if let [Signal::Gated { env_version, .. }] = reviews.advance(&mut temp.1, &ctx, &mut spawn).as_slice() {
                break env_version.clone();
            }
            std::thread::sleep(std::time::Duration::from_millis(5));
        };
        let mut events = temp.1.events_after(0).iter().map(Recorded::event);
        let stored = events.rfind(|e| e.kind == "unit_gate_ran");
        let stored = stored.and_then(|e| e.data.as_ref()).ok_or("no stored gate")?;
        let checks = system_checks_at("p", "U-1", temp.1.events_after(0), &temp.0, "b0")?;
        let after = crate::gateenv::key(&ctx, &checks, &home);
        assert_eq!(stored["env_version"], gated);
        assert_ne!(gated, after);
        Ok(())
    }

    #[test]
    fn a_changed_check_text_gives_another_gate_fingerprint() -> R {
        use kapel_env::change::{Actor, Change};
        use kapel_env::class::{Class, Element, ElementKind, Topic};
        use kapel_env::package::{Package, Version};
        use kapel_gate::mark::{Fingerprint, GateMark};
        use kapel_gate::results::RunDecision;
        use kapel_gate::systemstore::OsResultStore;
        use kapel_system::{record::Author, system::System};
        use kapel_wire::systemword::{Asked, change_system_guard, create_system};

        let mut temp = Temp::new("checks")?;
        let who = Who {
            role: Role::Center,
            session: Some("s7".into()),
            env: None,
            model: None,
        };
        let author = Author::new(who).map_err(|e| format!("{e:?}"))?;
        let asked = Asked {
            project: "p",
            actor: &Actor::Center,
            author: &author,
        };
        let element = Element {
            id: "tests".into(),
            kind: ElementKind::Check,
            class: Class::Quality,
            topic: Topic::Other,
            enabled: true,
            text: "run tests".into(),
        };
        let package = Package {
            version: Version(1),
            elements: vec![element],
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
            package,
        };
        create_system(&mut temp.1, asked, web).map_err(|e| format!("{e:?}"))?;
        let given = json!({"seq": 0, "kind": "unit_given_out", "project": "p", "unit": "U-1",
            "who": {"role": "program"}, "data": {"system": "web"}});
        temp.1.record(serde_json::from_value(given)?)?;
        temp.hand_in()?;
        temp.write(
            "session_created",
            "reviewer",
            json!({"number": "2", "role": "reviewer"}),
        )?;
        let first = gated_env(&mut temp)?;
        let edit = Change::Edit {
            new_text: "run more tests".into(),
        };
        change_system_guard(&mut temp.1, asked, "web", "tests", edit, "stricter").map_err(|e| format!("{e:?}"))?;
        let second = gated_env(&mut temp)?;
        assert_ne!(first, second);
        assert!(first.starts_with("env-1+checks:") && second.starts_with("env-1+checks:"));
        let mut store = OsResultStore::default();
        let old = Fingerprint::of("c1", &first);
        store.record(Os::Linux, GateMark::from_gate(&green(), old.clone()));
        assert_ne!(store.decide(Os::Linux, &old), RunDecision::Start);
        assert_eq!(
            store.decide(Os::Linux, &Fingerprint::of("c1", &second)),
            RunDecision::Start
        );
        Ok(())
    }

    #[test]
    fn a_second_hand_in_cancels_the_first_gate() -> R {
        let (mut temp, mut reviews) = (Temp::new("cancel")?, handed_in());
        temp.hand_in()?;
        let mut flags = Vec::new();
        let mut spawn = |_: &[Recorded], _: &str, _: &str, cancel: Arc<AtomicBool>| {
            flags.push(cancel.clone());
            std::thread::spawn(move || {
                while !cancel.load(Ordering::Relaxed) {
                    std::thread::yield_now();
                }
                green_run()
            })
        };
        reviews.advance(&mut temp.1, &ctx(), &mut spawn);
        reviews.handed_in("U-1", "c2", "b0");
        reviews.advance(&mut temp.1, &ctx(), &mut spawn);
        assert!(flags.len() == 1 && flags[0].load(Ordering::Relaxed));
        let events = temp.1.events_after(0).iter().map(Recorded::event);
        let cancelled: Vec<_> = events.filter(|e| e.kind == "run_cancelled").collect();
        let cancelled: Vec<_> = cancelled
            .iter()
            .map(|e| (e.unit.as_deref(), e.commit.as_deref()))
            .collect();
        assert_eq!(cancelled, [(Some("U-1"), Some("c1"))]);
        Ok(())
    }

    #[test]
    fn a_second_hand_in_of_the_same_input_takes_the_journaled_gate() -> R {
        let mut temp = Temp::new("reuse")?;
        temp.hand_in()?;
        temp.write(
            "session_created",
            "reviewer",
            json!({"number": "2", "role": "reviewer"}),
        )?;
        let dir = temp.0.to_path_buf();
        let mut spawned = 0;
        let mut spawn = |_: &[Recorded], _: &str, _: &str, _: Arc<AtomicBool>, _| {
            spawned += 1;
            std::thread::spawn(green_run)
        };
        for env_version in ["env-1", "env-1", "env-2"] {
            let ctx = ReviewCtx {
                repo: &dir,
                env_version,
                ..ctx()
            };
            let mut reviews = handed_in();
            reviews.answer(&mut temp.1, &ctx, "U-1", "2", Some("VERDICT: pass\nfine"));
            let mut signals = Vec::new();
            while signals.is_empty() {
                signals = reviews.advance_reusing(
                    &mut temp.1,
                    &ctx,
                    &|_, _| vec![("test".into(), "run test".into())],
                    &|_, _, _| Vec::new(),
                    &mut spawn,
                );
                std::thread::yield_now();
            }
            assert!(matches!(signals.as_slice(), [Signal::Gated { gate, .. }] if *gate == green()));
        }
        assert_eq!(spawned, 2);
        let events = temp.1.events_after(0).iter().map(Recorded::event);
        let ran = events.filter(|e| e.kind == "unit_gate_ran");
        let devices: Vec<_> = ran.map(|e| e.device.as_deref()).collect();
        assert_eq!(devices, [Some("local"); 2]);
        Ok(())
    }

    #[test]
    fn the_gatejob_key_keeps_a_gate_stored_without_mutants_from_being_reused() -> R {
        use crate::mutantlist::ListAsk;
        let mut temp = Temp::new("mutant-key")?;
        temp.hand_in()?;
        temp.write(
            "session_created",
            "reviewer",
            json!({"number": "2", "role": "reviewer"}),
        )?;
        let ask = |run: &str| MutantAsk {
            list: ListAsk {
                project: "p".into(),
                limiter: Default::default(),
                timeout: 30,
            },
            repo: PathBuf::new(),
            folder: PathBuf::new(),
            base: String::new(),
            commit: String::new(),
            commands: kapel_project::fastchecks::Mutants {
                coverage: "c".into(),
                candidates: "d".into(),
                run: run.into(),
                timeout: 30,
            },
            store: PathBuf::new(),
            pick: Default::default(),
        };
        let mut spawned = 0;
        let mut spawn = |_: &[Recorded], _: &str, _: &str, _: Arc<AtomicBool>, _| {
            spawned += 1;
            std::thread::spawn(green_run)
        };
        for mutants in [None, Some(ask("a")), Some(ask("a"))] {
            let mut reviews = handed_in();
            reviews.set_mutants(mutants);
            reviews.answer(&mut temp.1, &ctx(), "U-1", "2", Some("VERDICT: pass\nfine"));
            let mut signals = Vec::new();
            while signals.is_empty() {
                let commands = &|_: &_, _: &_| vec![("test".into(), "run test".into())];
                signals = reviews.advance_reusing(&mut temp.1, &ctx(), commands, &|_, _, _| Vec::new(), &mut spawn);
                std::thread::yield_now();
            }
        }
        assert_eq!(spawned, 2);
        Ok(())
    }

    /// U-1 handed in under two required systems with no device for the second, answered by reviewer 2.
    fn two_systems(label: &str, answer: &str) -> Result<(Temp, Reviews), Box<dyn Error>> {
        let (mut temp, mut reviews) = (Temp::new(label)?, handed_in());
        let both = ["linux".to_owned(), "windows".to_owned()];
        let mut settings = Default::default();
        change_list_setting(
            &mut temp.1,
            &mut settings,
            "p",
            "required_systems",
            &both,
            "owner",
            "both",
            1,
        )?;
        temp.hand_in()?;
        temp.write(
            "session_created",
            "reviewer",
            json!({"number": "2", "role": "reviewer"}),
        )?;
        reviews.answer(&mut temp.1, &ctx(), "U-1", "2", Some(answer));
        Ok((temp, reviews))
    }

    #[test]
    fn a_second_required_system_without_a_device_keeps_the_unit_pending() -> R {
        let (mut temp, mut reviews) = two_systems("second-system", "VERDICT: pass\nfine")?;
        while reviews.pending["U-1"].gate.is_none() {
            assert_eq!(advance(&mut temp, &mut reviews, false), []);
            std::thread::yield_now();
        }
        assert_eq!(advance(&mut temp, &mut reviews, false), []);
        assert!(reviews.pending.contains_key("U-1"));
        Ok(())
    }

    #[test]
    fn a_refused_or_red_unit_does_not_wait_for_a_second_system() -> R {
        let cases = [
            ("other-refused", "VERDICT: fail\nno", 0),
            ("other-red", "VERDICT: pass\nfine", 1),
        ];
        for (label, answer, exit) in cases {
            let (mut temp, mut reviews) = two_systems(label, answer)?;
            let mut spawn = |_: &[Recorded], _: &str, _: &str, _: Arc<AtomicBool>| {
                std::thread::spawn(move || {
                    let mut run = green_run();
                    run.gate.steps[0].exit = Some(exit);
                    run
                })
            };
            let dir = temp.0.to_path_buf();
            let ctx = ReviewCtx { repo: &dir, ..ctx() };
            let mut signals = reviews.advance(&mut temp.1, &ctx, &mut spawn);
            while reviews.pending.get("U-1").is_some_and(|review| review.gate.is_none()) {
                std::thread::yield_now();
                signals = reviews.advance(&mut temp.1, &ctx, &mut spawn);
            }
            assert!(
                matches!(signals.as_slice(), [Signal::Gated { .. }]),
                "{label}: {signals:?}"
            );
            assert!(reviews.pending.is_empty(), "{label}");
            let mut events = temp.1.events_after(0).iter().map(Recorded::event);
            assert!(!events.any(|e| e.kind == "inbox_item_added"), "{label}");
        }
        Ok(())
    }
}
