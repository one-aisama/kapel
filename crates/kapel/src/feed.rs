//! The feed of a local run: session lines become journal events and loop signals (R-007, R-015, R-039, R-058).

use std::collections::{BTreeMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{SystemTime, UNIX_EPOCH};

use kapel_claude::Incoming;
use kapel_core::core::Core;
use kapel_journal::{Event, Recorded, Who};
use kapel_model::{Role, UnitStatus};
use kapel_plan::{PlanFile, UsageReading};
use kapel_project::fastchecks::Mutants;
use kapel_project::localproject::LocalProject;
use kapel_runs::local::{Limiter, Step};
use kapel_sessions::{RejectReason, map_incoming, rejected_event};
use kapel_system::connection::Connections;
use kapel_wire::buildloop::Signal;
use kapel_wire::fullrun::red_steps_of_fix;
use kapel_wire::gatepath::GateInput;
use kapel_wire::guardcrash::guard_crashed_without_package;
use kapel_wire::projectflag::project_flag;
use kapel_wire::session::record_permission_answered;
use kapel_wire::settingslog::settings_from_events;
use kapel_wire::systemchecks::system_checks_when;
use serde_json::{Value, json};

use crate::batchanswer;
use crate::centerdesk::CenterDesk;
use crate::commandcreation::start_command_creation;
use crate::defaultmutants::default_mutants;
use crate::drive::Feed;
use crate::fastdesk::FastDesk;
use crate::findingsjournal::FindingsJournal;
use crate::fullrunner::FullRunner;
use crate::gatejob::{gate_steps, quarantined, spawn_gate_telling, with_system_checks};
use crate::handin_end::{EndedTurn, HandInEnds, Read};
use crate::handindiff::{DiffAnswer, DiffDesk};
use crate::host::{Host, HostEvent, Seen, Tag};
use crate::idlesessions::{Gate, IdleSessions, ON_CHANGE, SilentWatch};
use crate::linebatch::LineBatch;
use crate::localos::local_os;
use crate::lostfeed;
use crate::mergestack::MergeStack;
use crate::mutantlist::ListAsk;
use crate::mutantpick::MutantPick;
use crate::mutantrun::MutantAsk;
use crate::ownerstops::OwnerStops;
use crate::pagescreation::CreationParts;
use crate::pagescreation::continue_lost;
use crate::placer::Placer;
use crate::planguard::refusal;
use crate::quiet::Quiet;
use crate::releasejob::ReleaseJobs;
use crate::remoteclone::RemoteRepo;
use crate::remotefeed::{read_unit, source};
use crate::researchdesk::ResearchDesk;
use crate::resume::Resume;
use crate::reviews::{ReviewCtx, Reviews};
use crate::runneeds::needs_from;
use crate::stepkeeper::StepKeeper;
use crate::subdesk::SubDesk;
use crate::suite::Suites;
use crate::systemsgate::steps_for;
use crate::systemturn::Settled;
use crate::touched;
use crate::turns::{TurnEnd, executor_turn};
use crate::unitdirs::{base_of, main_tip};
use crate::usage::usage_reading;
use crate::wire_rollback::Rollbacks;
use crate::wire_rules::{keeper_steps, report_violations, rules_steps};
use kapel_gate::reviewtask::parse_verdict;
use kapel_metrics::settings::Settings;

/// What the feed of one project is made from.
pub struct FeedParts {
    pub repo: PathBuf,
    pub units: PathBuf,
    pub project: LocalProject,
    pub plan: PlanFile,
    pub host: Arc<Host>,
    pub limiter: Limiter,
    pub assumed: Option<u32>,
}

/// How long a quiet journal may go unread: the usage reading, the files the keeper reads and the limits the center
/// waits for change with the clock.
const QUIET_CAP: std::time::Duration = std::time::Duration::from_secs(60);

/// The merge pick waits for free cores, which the journal does not show.
const QUEUE_CAP: std::time::Duration = std::time::Duration::from_secs(10);

#[derive(Default)]
struct Gates {
    archived: Gate,
    lost: Gate,
    queued: Gate,
    dropped: Gate,
    asks: Gate,
    reviews: Gate,
    cleared: Gate,
    merges: Gate,
    help: Gate,
    full: Gate,
    rollbacks: Gate,
    center: Gate,
    research: Gate,
}

/// The feed of a run on this device.
pub struct LocalFeed {
    parts: FeedParts,
    reviews: Reviews,
    fast: FastDesk,
    diffs: DiffDesk,
    /// Numbers of the sessions nudged, and of those whose end is handled.
    nudged: HashSet<String>,
    /// Numbers of the sessions sent back once for a plan change: a second refusal ends the round.
    plan_sent_back: HashSet<String>,
    pub(crate) finished: HashSet<String>,
    /// What the owner stopped, and the numbers of the sessions stopped so (R-134).
    stops: OwnerStops,
    stopped: HashSet<String>,
    /// The running merges, and the units whose merge is blocked.
    stack: MergeStack,
    pub(crate) held: HashSet<String>,
    resume: Resume,
    /// The ended turns whose hand-in is being read from a remote device (R-010).
    pub(crate) handins: HandInEnds,
    full: FullRunner,
    /// What the red system checks of the gates of handed-in units found (R-145).
    findings: FindingsJournal,
    rollbacks: Rollbacks,
    releases: ReleaseJobs,
    center: Option<CenterDesk>,
    subcenters: SubDesk,
    research: ResearchDesk,
    reading: Option<UsageReading>,
    /// The reading and the template steps skip their folds while the journal is quiet (R-010).
    reading_quiet: Quiet,
    steps_quiet: Quiet,
    gates: Gates,
    /// The sessions of the archived project, as last folded.
    archived: Option<HashSet<String>>,
    silent: SilentWatch,
    idle: IdleSessions,
    /// How many host events were seen: a session changed when it moved.
    heard: u64,
    #[cfg(test)]
    folds: u32,
    /// Each code rule's id and optional check, for the violations a reviewer reports.
    rules: Vec<(String, Option<String>)>,
    remote: Option<Arc<RemoteRepo>>,
    fleet: BTreeMap<String, Arc<RemoteRepo>>,
    /// Keeps the template steps of a new project going (R-109).
    steps: Option<StepKeeper>,
    /// A command's creation session still to be looked at, after the restart recovery (R-111).
    creation: Option<CreationParts>,
}

impl LocalFeed {
    pub fn new(parts: FeedParts) -> Self {
        Self {
            parts,
            reviews: Reviews::default(),
            fast: FastDesk::default(),
            diffs: DiffDesk::default(),
            nudged: HashSet::new(),
            plan_sent_back: HashSet::new(),
            finished: HashSet::new(),
            stops: OwnerStops::default(),
            stopped: HashSet::new(),
            stack: MergeStack::default(),
            held: HashSet::new(),
            resume: Resume::default(),
            handins: HandInEnds::default(),
            full: FullRunner::default(),
            findings: FindingsJournal::default(),
            rollbacks: Rollbacks::default(),
            releases: ReleaseJobs::default(),
            center: None,
            subcenters: SubDesk::default(),
            research: ResearchDesk::default(),
            reading: None,
            reading_quiet: Quiet::default(),
            steps_quiet: Quiet::default(),
            gates: Gates::default(),
            archived: None,
            silent: SilentWatch::default(),
            idle: IdleSessions::default(),
            heard: 0,
            #[cfg(test)]
            folds: 0,
            rules: Vec::new(),
            remote: None,
            fleet: BTreeMap::new(),
            steps: None,
            creation: None,
        }
    }

    /// Reads the hand-in of every executor from the remote unit folder of one pinned device, which
    /// also runs the gates of its system when another one is required (R-053).
    pub fn with_remote(mut self, remote: Arc<RemoteRepo>) -> Self {
        let id = remote.device.id.as_str().to_owned();
        self.stack.fleet = BTreeMap::from([(id, remote.clone())]);
        self.reviews.set_fleet(self.stack.fleet.clone());
        self.full.fleet = self.stack.fleet.clone();
        self.remote = Some(remote);
        self
    }

    /// Reads the hand-in of an executor from the repository of its session's device, by device id.
    pub fn with_fleet(mut self, fleet: BTreeMap<String, Arc<RemoteRepo>>) -> Self {
        self.reviews.set_fleet(fleet.clone());
        self.stack.fleet = fleet.clone();
        self.full.fleet = fleet.clone();
        self.fleet = fleet;
        self
    }

    /// Gives the merge stack the device pool capacity its further tries are placed by (R-067).
    pub fn with_capacity(mut self, placer: Placer) -> Self {
        self.full.capacity = Some(placer.clone());
        self.reviews.set_capacity(Some(placer.clone()));
        self.stack.capacity = Some(placer);
        self
    }

    /// Whether the merge stack, the full runner and the reviews all hold a device pool capacity.
    #[cfg(all(test, unix))]
    pub(crate) fn holds_capacity(&self) -> bool {
        self.stack.capacity.is_some() && self.full.capacity.is_some() && self.reviews.has_capacity()
    }

    /// Tells the feed the code rules a reviewer may report as violated.
    pub fn with_rules(mut self, rules: Vec<(String, Option<String>)>) -> Self {
        self.rules = rules;
        self
    }

    /// Records the template steps of the creation sessions with `keeper` (R-109, R-142).
    pub fn with_steps(mut self, keeper: StepKeeper) -> Self {
        self.steps = Some(keeper);
        self
    }

    /// Starts, once the restart recovery is done, the creation session of a project a command added (R-111).
    pub(crate) fn with_command_creation(mut self, parts: CreationParts) -> Self {
        self.creation = Some(parts);
        self
    }

    /// Records the report of the research `number`, then closes its session.
    fn research_ended(&mut self, core: &mut Core, number: &str, text: Option<&str>) {
        if let Err(e) = self.research.ended(core, &self.parts.project.name, number, text) {
            eprintln!("kapel: the report of the research {number} is not recorded: {e:?}");
        }
        self.parts.host.close(number);
        self.finished.insert(number.to_owned());
    }

    /// Lets the center desk answer the units that wait for the center.
    pub fn with_center(mut self, desk: CenterDesk) -> Self {
        self.center = Some(desk);
        self
    }

    /// For a feed that replaces one of the same run: sessions are alive, so there is no restart recovery (R-010).
    pub fn without_recovery(mut self) -> Self {
        self.resume.skip_recovery();
        self
    }

    /// Where an owner action writes what this run must stop.
    pub fn stops(&self) -> OwnerStops {
        self.stops.clone()
    }

    /// The end of a turn of a session that is not finished yet; `ready` is its hand-in, once read off the turn.
    fn turn_ended(&mut self, core: &mut Core, turn: &EndedTurn, ready: Option<Read>, signals: &mut Vec<Signal>) {
        let EndedTurn {
            tag, text, is_error, ..
        } = turn;
        let (number, unit) = (&tag.record.number, &tag.unit);
        if tag.record.role == Role::Reviewer {
            let (ctx, text) = (context(&self.parts), (!is_error).then_some(text.as_str()));
            for (unit, text) in batchanswer::answers(core.events_after(0), ctx.project, number, unit, text) {
                if let Some(text) = text.as_deref().filter(|text| parse_verdict(text).is_some()) {
                    report_violations(core, ctx.project, &self.parts.plan, &self.rules, text);
                }
                signals.extend(self.reviews.answer(core, &ctx, &unit, number, text.as_deref()));
            }
        } else {
            self.fast.forget(number);
            let parts = &self.parts;
            let base = base_of(&parts.units, unit);
            let known = base.as_deref().ok_or_else(|| format!("unit {unit} has no base"));
            let from =
                known.and_then(|base| Ok((base, source(self.remote.as_ref(), &self.fleet, &tag.record.device)?)));
            let read = match (ready, from) {
                (Some(read), _) => read,
                (None, Ok((base, Some(remote)))) => {
                    let (remote, base, unit) = (Arc::clone(remote), base.to_owned(), unit.clone());
                    let (repo, units) = (parts.repo.clone(), parts.units.clone());
                    let job = move || read_unit(Some(&remote), &repo, &units, &unit, &base);
                    self.handins.ask(core, &parts.project.name, turn.clone(), Box::new(job));
                    return;
                }
                (None, Ok((base, None))) => read_unit(None, &parts.repo, &parts.units, unit, base),
                (None, Err(error)) => Err(error),
            };
            // The text of a turn that ended in an error is not read as unclear.
            let said = if *is_error { "" } else { text };
            let end = executor_turn(read, self.nudged.contains(number), said);
            // A session that closed during the read counts only with a commit or a question.
            if let Some(why) = &turn.closed
                && !matches!(end, TurnEnd::HandIn(_) | TurnEnd::Unclear(_))
            {
                return self.dropped(core, tag, why.clone(), signals);
            }
            match end {
                TurnEnd::HandIn(commit) => {
                    crate::reportcheck::check(core, &parts.project.name, unit, &commit, text);
                    let base = base.unwrap_or_default();
                    // A remote commit is in the core repository too: the read has fetched it.
                    if let Some((kind, data)) = refusal(&parts.repo, &base, &commit, &parts.project.plan, unit, number)
                    {
                        // An open session gets the way out; a failed git check and a closed session end the round.
                        let reason = data["reason"].as_str().unwrap_or_default().to_owned();
                        let back = kind == "result_refused"
                            && turn.closed.is_none()
                            && self.plan_sent_back.insert(number.clone());
                        self.note(core, kind, unit, data);
                        if back {
                            return parts.host.send(number, &reason);
                        }
                        signals.push(Signal::NoHandIn { unit: unit.clone() });
                    } else {
                        let asked = kapel_plan::asked_requirements(&parts.plan, unit);
                        let input = GateInput {
                            project: &parts.project.name,
                            unit,
                            repo: &parts.repo,
                            base: &base,
                            commit: &commit,
                            env_version: &parts.project.env_version,
                            parents: asked.ids,
                            own: asked.own,
                        };
                        let (limits, open) = (&parts.plan.settings, turn.closed.is_none());
                        match self
                            .diffs
                            .judge(core, &parts.project.name, &input, limits, number, open)
                        {
                            // The session stays open until its next turn ends (R-050).
                            DiffAnswer::SendBack(message) => return parts.host.send(number, &message),
                            DiffAnswer::Red(signal) => signals.push(signal),
                            // The session stays open until the fast checks end (R-050).
                            DiffAnswer::Pass if open && self.fast.start(core, parts, number, unit, &commit, &base) => {
                                return;
                            }
                            DiffAnswer::Pass => {
                                self.reviews.handed_in(unit, &commit, &base);
                                let (session, unit) = (number.clone(), unit.clone());
                                signals.push(Signal::HandedIn { session, unit, commit });
                            }
                        }
                    }
                }
                TurnEnd::Unclear(question) => {
                    let unit = unit.clone();
                    signals.push(Signal::Unclear { unit, question });
                }
                TurnEnd::Nudge(message) => {
                    parts.host.send(number, &message);
                    let data = json!({"session": number, "message": message});
                    self.note(core, "executor_nudged", unit, data);
                    self.nudged.insert(number.clone());
                    return;
                }
                TurnEnd::GiveUp(reason) => {
                    self.note(core, "executor_gave_up", unit, json!({"reason": reason}));
                    signals.push(Signal::NoHandIn { unit: unit.clone() });
                }
            }
        }
        self.parts.host.close(number);
        self.finished.insert(number.clone());
    }

    /// Goes on with the turns whose remote hand-in is read now.
    fn remote_ends(&mut self, core: &mut Core, signals: &mut Vec<Signal>) {
        for (turn, read) in self.handins.finished() {
            let number = &turn.tag.record.number;
            if self.finished.contains(number) || self.stopped.contains(number) {
                continue;
            }
            if turn.lost(core.events_after(0)) {
                self.parts.host.close(number);
                self.finished.insert(number.clone());
            } else {
                self.turn_ended(core, &turn, Some(read), signals);
            }
        }
    }

    /// A session that ended before its turn did.
    fn dropped(&mut self, core: &mut Core, tag: &Tag, why: Option<String>, signals: &mut Vec<Signal>) {
        let (number, unit) = (&tag.record.number, &tag.unit);
        let mut event = program_event(&self.parts, "session_dropped", unit, json!({"reason": why}));
        (event.who.role, event.who.session) = (tag.record.role, Some(number.clone()));
        event.unit = unit_of(unit);
        write(core, event);
        // A remote executor cut off before its result is retried, not counted (R-063, R-064).
        if lostfeed::cut_off(core, &self.parts.project.name, tag) {
            self.finished.insert(number.clone());
            return;
        }
        self.abandoned(core, tag, None, signals);
    }

    /// A session that gives no answer any more: the unit goes on without it.
    fn abandoned(&mut self, core: &mut Core, tag: &Tag, rejected: Option<&RejectReason>, signals: &mut Vec<Signal>) {
        let (number, unit) = (&tag.record.number, &tag.unit);
        self.finished.insert(number.clone());
        // A session of no unit ends no line (R-142).
        if unit.is_empty() {
            return;
        }
        if tag.record.role != Role::Reviewer {
            signals.push(Signal::NoHandIn { unit: unit.clone() });
        } else {
            let ctx = context(&self.parts);
            for (unit, none) in batchanswer::answers(core.events_after(0), ctx.project, number, unit, None) {
                if self.reviews.waits_for_review(&unit) {
                    signals.extend(match rejected {
                        Some(why) => self.reviews.refused(core, &ctx, &unit, number, why),
                        None => self.reviews.answer(core, &ctx, &unit, number, none.as_deref()),
                    });
                }
            }
        }
    }

    /// Settles and starts the merges of the project (R-074).
    fn merges(&mut self, core: &mut Core) -> Vec<Signal> {
        self.stack.step(core, &self.parts, &mut self.held)
    }

    /// Ends the sessions that have had nothing to do for the setting (R-091).
    fn end_idle(&mut self, core: &mut Core, now_secs: u64) {
        let (name, plan, host) = (&self.parts.project.name, &self.parts.plan, &self.parts.host);
        for closed in self.idle.sweep(core, name, plan, host, self.heard, now_secs) {
            if closed.subcenter {
                self.subcenters.rest(&closed.number);
            } else {
                if let Some(keeper) = &mut self.steps {
                    keeper.closed(&closed.number);
                }
                self.finished.insert(closed.number);
            }
        }
    }

    fn note(&self, core: &mut Core, kind: &str, unit: &str, data: Value) {
        write(core, program_event(&self.parts, kind, unit, data));
    }
}

impl Feed for LocalFeed {
    fn reading(&mut self, core: &mut Core) -> Option<UsageReading> {
        let _part = kapel_core::turnmark::part("feed reading");
        // The clock and the login folders can change a reading with no event, so a quiet journal is read again after 60 s.
        if !self.reading_quiet.due(core, 0, QUIET_CAP) {
            self.resume.reading(self.reading.as_ref());
            return self.reading;
        }
        #[cfg(test)]
        {
            self.folds += 1;
        }
        crate::idlesessions::count_pass();
        let before = core.events_after(0).len();
        let connections = Connections::from_events(core.events_after(0));
        // The connections whose sessions run under the default login of this device.
        let runs_default = |name: &str| {
            connections.get(name).is_some_and(|c| c.device == "local")
                && self.parts.host.connection_dir(Some(name)).is_none()
        };
        let reading = usage_reading(core, &self.parts.project.name, self.parts.assumed, runs_default).ok();
        self.resume.reading(reading.as_ref());
        if let Some(UsageReading { percent }) = reading {
            let now_secs = SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |d| d.as_secs());
            if let Err(e) = kapel_wire::usagenotice::sync(core, &self.parts.project.name, now_secs, percent) {
                eprintln!("kapel serve: the usage notification is not recorded: {e}");
            }
        }
        self.reading = reading;
        if core.events_after(0).len() == before {
            self.reading_quiet.done(core, 0);
        }
        reading
    }

    fn signals(&mut self, core: &mut Core) -> Vec<Signal> {
        let mut part = kapel_core::turnmark::part("feed signals");
        part.next("archivequiet close");
        let parts = &self.parts;
        let (name, host) = (&parts.project.name, &parts.host);
        // The sessions of an archived project: closed, and nothing of theirs is handled (R-134).
        let stopped = &mut self.stopped;
        let close = |core: &mut Core| crate::archivequiet::close(core.events_after(0), name, host, stopped);
        if let Some(found) = self.gates.archived.pass(core, 0, ON_CHANGE, close) {
            self.archived = found;
        }
        let quiet = self.archived.clone();
        // Not tied to the project: each end is journaled for its own, and the gates of all wait for it.
        part.next("reap_installs");
        self.stops.reap_installs(core);
        let mut signals = Vec::new();
        if quiet.is_none() {
            part.next("release jobs");
            self.releases.step(core, &parts.project, &parts.repo, &parts.limiter);
            part.next("lostfeed signals");
            let finished = &mut self.finished;
            let lost = |core: &mut Core| lostfeed::signals(core, name, host, finished);
            signals = self.gates.lost.pass(core, 0, ON_CHANGE, lost).unwrap_or_default();
            part.next("resume signals");
            signals.extend(self.resume.signals(core, name, &parts.plan));
            part.next("resume reopen");
            self.resume.reopen(&parts.units, &mut self.reviews);
            if self.resume.recovered {
                part.next("queue_answered");
                let reviews = &mut self.reviews;
                self.gates.queued.pass(core, 0, ON_CHANGE, |core| {
                    crate::toolregate::queue_answered(core, name, &parts.plan, &parts.units, reviews);
                });
                // Recorded before the recovery, the session would be dropped by it.
                if let Some(creation) = self.creation.take() {
                    start_command_creation(&creation, core, name);
                }
            }
        }
        part.next("stops apply");
        self.stops.apply(&self.parts.host, &mut self.stopped, &mut self.held);
        if quiet.is_none() {
            part.next("dropped close");
            let stopped = &mut self.stopped;
            let close = |core: &mut Core| crate::dropped::close(core, &parts.repo, name, host, stopped);
            self.gates.dropped.pass(core, 0, ON_CHANGE, close);
            part.next("silent sweep");
            self.silent.sweep(core, name, host, crate::silent::now_ms());
        }
        part.next("host events");
        let mut lines = LineBatch::default();
        for HostEvent { tag, seen } in self.parts.host.drain() {
            self.heard += 1;
            let mut step = kapel_core::turnmark::part("host events: other");
            // Only further lines may come before the waiting events are written.
            if !matches!(seen, Seen::Line(_)) {
                step.next("host events: flush");
                lines.flush(core);
                step.next("host events: other");
            }
            if quiet.as_ref().is_some_and(|own| own.contains(&tag.record.number)) {
                crate::archivequiet::keep_lines(&mut lines, &tag, &self.parts.project.name, &seen);
                continue;
            }
            match seen {
                Seen::Line(line) => {
                    // An owner session is one turn, also one that continues a sub-center (R-004).
                    let owner = tag.unit.is_empty() && tag.record.number.starts_with("owner-");
                    let researching = self.research.owns(&tag.record.number);
                    let subcenter = !owner
                        && !researching
                        && !kapel_wire::research::is_research(&tag.record.number)
                        && tag.record.role == Role::Center
                        && tag.record.started_by.is_some();
                    step.next("host events: map lines");
                    for new in map_incoming(&tag.record, &self.parts.project.name, &line) {
                        let mut event = new.into_event(0);
                        event.unit = unit_of(&tag.unit);
                        // A sub-center lives on after a turn: its session ends when it is closed or dropped (R-016).
                        if subcenter && event.kind == "session_result" {
                            event.kind = "subcenter_turn".into();
                        }
                        lines.push(event);
                    }
                    // A result is handled on a journal that holds every line so far.
                    if matches!(line, Incoming::Result { .. }) {
                        step.next("host events: flush");
                        lines.flush(core);
                    }
                    step.next("host events: steps");
                    // A creation session that ended its turn is due for its next template step (R-109).
                    if let (Incoming::Result { is_error: false, .. }, Some(keeper)) = (&line, &mut self.steps)
                        && tag.unit.is_empty()
                        && tag.record.number.starts_with("creation-")
                    {
                        keeper.turn_ended(&tag.record.number);
                    }
                    step.next("host events: other");
                    if let (Incoming::Result { text, .. }, true) = (&line, researching) {
                        self.research_ended(core, &tag.record.number, Some(text));
                    } else if owner && matches!(line, Incoming::Result { .. }) {
                        self.parts.host.close(&tag.record.number);
                        self.finished.insert(tag.record.number.clone());
                    } else if let Incoming::Result { is_error, .. } = &line
                        && tag.unit.is_empty()
                        && !self.finished.contains(&tag.record.number)
                        && !self.stopped.contains(&tag.record.number)
                        && let Some(settled) = ({
                            step.next("host events: turn ended");
                            crate::systemturn::turn_ended(core, &self.parts.host, &tag, *is_error)
                        })
                    {
                        // A nudged system session lives on: only a closed one is finished (R-011).
                        if settled == Settled::Closed {
                            self.finished.insert(tag.record.number.clone());
                        }
                    } else if let (Incoming::Result { is_error, text, .. }, Some(desk)) = (&line, &mut self.center)
                        && tag.record.role == Role::Center
                    {
                        let number = &tag.record.number;
                        // A sub-center's answer is not the answer to a case of the center desk (R-016).
                        let answers = if !subcenter {
                            desk.turn_ended(core, number, *is_error, text)
                        } else if !self.finished.contains(number) && !self.stopped.contains(number) {
                            self.subcenters.turn_ended(core, desk, number, *is_error, text)
                        } else {
                            Vec::new()
                        };
                        for signal in answers {
                            if let Signal::Rework { unit } = &signal {
                                self.held.remove(unit);
                            }
                            signals.push(signal);
                        }
                    } else if let Incoming::Result { is_error, text, .. } = &line
                        && tag.record.role != Role::Center
                        && !tag.unit.is_empty()
                        && !self.finished.contains(&tag.record.number)
                        && !self.stopped.contains(&tag.record.number)
                    {
                        step.next("host events: turn ended");
                        let turn = EndedTurn::new(&tag, text, *is_error);
                        self.turn_ended(core, &turn, None, &mut signals);
                    }
                }
                // The session goes on with a message of the owner: no turn end is handled (R-125).
                Seen::Followed(line) => {
                    for new in map_incoming(&tag.record, &self.parts.project.name, &line) {
                        let mut event = new.into_event(0);
                        event.unit = unit_of(&tag.unit);
                        if event.kind == "session_result" {
                            event.kind = "owner_turn".into();
                        }
                        write(core, event);
                    }
                }
                Seen::Answered => {
                    if let Err(error) = record_permission_answered(core, &tag.record, &self.parts.project.name) {
                        eprintln!("kapel: an event is not recorded: {error}");
                    }
                }
                Seen::Rejected(reason) => {
                    let new = rejected_event(&tag.record, &self.parts.project.name, &reason);
                    let mut event = new.into_event(0);
                    event.unit = unit_of(&tag.unit);
                    write(core, event);
                    // A stopped executor gives no NoHandIn: its Closed event follows.
                    if tag.record.role == Role::Reviewer || !self.stopped.contains(&tag.record.number) {
                        self.abandoned(core, &tag, Some(&reason), &mut signals);
                    }
                }
                Seen::GuardCrashed(why) => {
                    if let Err(error) =
                        guard_crashed_without_package(core, &self.parts.project.name, "write guard", &why)
                    {
                        eprintln!("kapel: an event is not recorded: {error:?}");
                    }
                }
                Seen::Denied(reason) => crate::guardseen::denied(core, &tag, &self.parts.project.name, &reason),
                Seen::Note(note) => {
                    let unheard = note.kind == "executor_question" && self.parts.project.roles.center.is_none();
                    let request = note.data["request"].as_str().unwrap_or_default().to_string();
                    crate::sessionnotes::journal(core, &self.parts.host, &tag, &self.parts.project.name, note);
                    if unheard {
                        let why = "there is no center; decide within your unit or end the turn";
                        let number = &tag.record.number;
                        crate::sessionnotes::deny_question(&self.parts.host, number, &request, why.into());
                    }
                }
                // An archive that stopped a session of no unit has recorded its end (R-134).
                // A research that ended without a result line is reported as such (R-016).
                Seen::Closed(why) if self.research.owns(&tag.record.number) => {
                    self.research_ended(core, &tag.record.number, None);
                    self.dropped(core, &tag, why, &mut signals);
                }
                Seen::Closed(why) if tag.unit.is_empty() => {
                    if !self.stopped.contains(&tag.record.number) && !self.finished.contains(&tag.record.number) {
                        self.dropped(core, &tag, why, &mut signals);
                    }
                }
                Seen::Closed(why) if tag.record.role == Role::Center => {
                    if let Some(desk) = &mut self.center {
                        desk.dropped(core, &tag.record.number, why);
                    }
                }
                // The archive already ended the line of a stopped executor; a stopped reviewer is dropped.
                Seen::Closed(_) if tag.record.role != Role::Reviewer && self.stopped.contains(&tag.record.number) => {
                    self.finished.insert(tag.record.number);
                }
                Seen::Closed(why) if !self.finished.contains(&tag.record.number) => {
                    // While its hand-in is read, the end of the session waits for the read.
                    if !self.handins.closed(&tag.record.number, &why) {
                        self.dropped(core, &tag, why, &mut signals);
                    }
                }
                Seen::Closed(_) => {}
            }
        }
        part.next("lines flush");
        lines.flush(core);
        if quiet.is_some() {
            return Vec::new();
        }
        part.next("steps advance");
        if let Some(keeper) = &mut self.steps
            && (!keeper.resting() || self.steps_quiet.due(core, 0, QUIET_CAP))
        {
            crate::idlesessions::count_pass();
            if let Err(error) = keeper.advance(core, &self.parts.project.name, &self.parts.host) {
                eprintln!("kapel: the template steps are not kept: {error}");
            } else if keeper.resting() {
                self.steps_quiet.done(core, 0);
            }
        }
        // A creation session lost by a restart is continued, so its messages reach a session (R-004).
        if let (Some(keeper), Some(desk)) = (&mut self.steps, &self.center)
            && let Some((number, message)) = keeper.lost_mail()
        {
            match continue_lost(desk.parts(), core, &number, &message) {
                Ok(record) => keeper.followed(&number, record.number),
                Err(why) => eprintln!("kapel: the session {number} is not continued: {why}"),
            }
        }
        part.next("withdraw_requests");
        let (name, host) = (&self.parts.project.name, &self.parts.host);
        let withdraw = |core: &mut Core| crate::sessionnotes::withdraw_requests(core, host, name);
        self.gates.asks.pass(core, self.heard, ON_CHANGE, withdraw);
        part.next("remote_ends");
        self.remote_ends(core, &mut signals);
        let (reviews, finished) = (&mut self.reviews, &mut self.finished);
        part.next("fast advance");
        signals.extend(self.fast.advance(core, &self.parts, reviews, finished, &self.stopped));
        if !self.reviews.resting() || self.gates.reviews.pass(core, 0, ON_CHANGE, |_| ()).is_some() {
            part.next("mutants");
            let (parts, ctx) = (&self.parts, context(&self.parts));
            let pick = MutantPick::read(
                core.events_after(0),
                &parts.project.name,
                &parts.project.sensitive_paths,
            );
            let mutants = mutants_of(parts.project.mutants.as_ref(), &parts.repo, &pick);
            self.reviews.set_mutants(mutants.clone().map(|commands| MutantAsk {
                list: ListAsk {
                    project: parts.project.name.clone(),
                    limiter: parts.limiter.clone(),
                    timeout: commands.timeout,
                },
                repo: parts.repo.clone(),
                folder: parts.units.clone(),
                base: String::new(),
                commit: String::new(),
                commands,
                store: PathBuf::new(),
                pick: pick.clone(),
            }));
            let planned = parts.plan.units.iter();
            let needs = planned.map(|u| (u.id.clone(), needs_from(u.needs.as_deref())));
            self.reviews.set_needs(needs.collect());
            let changed = self.reviews.changed(&parts.repo);
            let handed_steps = |events: &[Recorded], unit: &str| {
                let changed = changed.get(unit).map(Vec::as_slice);
                steps_of_change(parts, unit, events, changed)
            };
            let commands = |events: &[Recorded], unit: &str| {
                let steps = handed_steps(events, unit).into_iter();
                steps.map(|s| (s.name, s.run)).collect()
            };
            let elsewhere =
                |system, unit: &str, checks| steps_for(system, &parts.project, check_of(parts, unit), Ok(checks));
            part.next("reviews advance");
            signals.extend(self.reviews.advance_reusing(
                core,
                &ctx,
                &commands,
                &elsewhere,
                &mut |events, unit, commit, cancel, started| {
                    let (repo, units) = (parts.repo.clone(), parts.units.clone());
                    let (steps, limiter) = (handed_steps(events, unit), parts.limiter.clone());
                    let (unit, commit) = (unit.to_owned(), commit.to_owned());
                    let project = parts.project.name.clone();
                    let (started, suites) = (Some(started), Suites::of(&parts.project, events));
                    let findings = Some(self.findings.sender());
                    let mutants = mutants.clone();
                    let quarantined = quarantined(events, &parts.project.name);
                    spawn_gate_telling(
                        repo,
                        units,
                        unit,
                        commit,
                        steps,
                        limiter,
                        project,
                        cancel,
                        started,
                        suites,
                        findings,
                        mutants,
                        pick.clone(),
                        quarantined,
                    )
                },
            ));
        }
        part.next("findings record");
        self.findings.record(core, &self.parts.project.name);
        part.next("withdraw_cleared");
        let name = &self.parts.project.name;
        let cleared = |core: &mut Core| crate::gatenotice::withdraw_cleared(core, name);
        self.gates.cleared.pass(core, 0, ON_CHANGE, cleared);
        part.next("merges");
        let queued = core
            .units()
            .into_iter()
            .any(|unit| unit.project == self.parts.project.name && unit.status == Some(UnitStatus::InMergeQueue));
        let mut gate = std::mem::take(&mut self.gates.merges);
        if !self.stack.resting() {
            gate.reset();
        }
        let cap = if queued { QUEUE_CAP } else { ON_CHANGE };
        let merged = gate.pass(core, 0, cap, |core| self.merges(core));
        self.gates.merges = gate;
        signals.extend(merged.into_iter().flatten());
        part.next("apply_not_helped");
        let name = &self.parts.project.name;
        let help = |core: &mut Core| crate::wire_help::apply_not_helped(core, name);
        self.gates.help.pass(core, 0, ON_CHANGE, help);
        part.next("full advance");
        if !self.full.resting() {
            self.gates.full.reset();
        }
        let (full, parts) = (&mut self.full, &self.parts);
        let advanced = self
            .gates
            .full
            .pass(core, 0, ON_CHANGE, |core| full.advance(core, parts));
        signals.extend(advanced.into_iter().flatten());
        part.next("rollbacks step");
        if !self.rollbacks.resting() {
            self.gates.rollbacks.reset();
        }
        let (rollbacks, parts) = (&mut self.rollbacks, &self.parts);
        self.gates.rollbacks.pass(core, 0, ON_CHANGE, |core| {
            let steps = steps(parts, "", core.events_after(0));
            rollbacks.step(core, &parts.repo, &parts.units, &parts.project, &steps, &parts.limiter);
        });
        part.next("center advance");
        if let (Some(desk), Some(reading)) = (&mut self.center, self.reading) {
            let key = u64::from(reading.percent);
            self.gates
                .center
                .pass(core, key, QUIET_CAP, |core| desk.advance(core, reading));
        }
        part.next("research advance");
        if let (Some(desk), Some(reading)) = (&self.center, self.reading) {
            let (research, key) = (&mut self.research, u64::from(reading.percent));
            let advance = |core: &mut Core| research.advance(core, desk.parts(), reading);
            if let Some(Err(e)) = self.gates.research.pass(core, key, ON_CHANGE, advance) {
                eprintln!("kapel: the research desk failed: {e:?}");
            }
        }
        part.next("subdesk");
        if let Some(reading) = self.reading {
            let (parts, finished) = (&self.parts, &mut self.finished);
            let (name, host) = (&parts.project.name, &parts.host);
            if let Err(e) = self
                .subcenters
                .stop_ended(core, name, &parts.plan, host, reading, finished)
            {
                eprintln!("kapel: the ended sub-centers are not stopped: {e}");
            }
            if let Some(desk) = &self.center {
                self.subcenters.advance(core, desk, host);
            }
            signals.extend(
                self.subcenters
                    .next_start(core, &self.parts.project, &self.parts.plan, reading),
            );
        }
        part.next("idle sessions");
        self.end_idle(core, crate::silent::now_ms() / 1000);
        signals
    }

    fn base_tip(&mut self) -> Option<String> {
        main_tip(&self.parts.repo, &self.parts.project.main_branch)
    }

    fn replan(&mut self, plan: &PlanFile) {
        self.parts.plan = plan.clone();
        if let Some(desk) = &mut self.center {
            desk.replan(plan);
        }
    }
}

/// The project's `[mutants]` table, else the default commands of its folder when the setting is declared and not none.
fn mutants_of(table: Option<&Mutants>, folder: &Path, pick: &MutantPick) -> Option<Mutants> {
    let table = table.cloned();
    table.or_else(|| default_mutants(folder).filter(|_| pick.declared && pick.value != "none"))
}

fn context(parts: &FeedParts) -> ReviewCtx<'_> {
    ReviewCtx {
        repo: &parts.repo,
        project: &parts.project.name,
        env_version: &parts.project.env_version,
        system: local_os(),
    }
}

/// The unit's check from the plan; empty without one.
pub(crate) fn check_of<'a>(parts: &'a FeedParts, unit: &str) -> &'a str {
    let entry = parts.plan.units.iter().find(|entry| entry.id == unit);
    entry.map_or("", |entry| &entry.check)
}

/// The time limit of a unit's check when no step declares one.
pub(crate) fn check_timeout(parts: &FeedParts, events: &[Recorded]) -> u64 {
    let name = "gate_check_timeout_secs";
    settings_from_events(events, &parts.project.name)
        .ok()
        .and_then(|settings| settings.get(name))
        .or_else(|| Settings::default_of(name))
        .unwrap_or_default()
}

/// The gate steps of the project, the checks of the unit's system and the unit's check from the plan.
pub(crate) fn steps(parts: &FeedParts, unit: &str, events: &[Recorded]) -> Vec<Step> {
    steps_of_change(parts, unit, events, None)
}

/// [`steps`] without the system checks limited to paths that are not among the `changed` ones (R-145).
/// `when: <key>` is read from the project file at the unit's base, as for the gate env key (R-157).
pub(crate) fn steps_of_change(
    parts: &FeedParts,
    unit: &str,
    events: &[Recorded],
    changed: Option<&[String]>,
) -> Vec<Step> {
    let check = check_of(parts, unit);
    let base = base_of(&parts.units, unit);
    let flag = |key: &str| match &base {
        Some(base) => project_flag(&parts.repo, base, key),
        None => key == "user_interface" && parts.project.user_interface,
    };
    let system =
        system_checks_when(&parts.project.name, unit, events, &flag).map(|checks| touched::applying(checks, changed));
    let limit = check_timeout(parts, events);
    let mut all = rules_steps(&parts.project.name, events);
    let project_steps = gate_steps(&parts.project, check, limit);
    let longest = project_steps
        .iter()
        .map(|step| step.timeout_secs)
        .max()
        .unwrap_or(limit);
    all.extend(keeper_steps(&parts.project.name, events, longest));
    all.extend(with_system_checks(project_steps, check, system, limit));
    // A fix keeps the red steps of its snapshot green (R-079): the ones not yet among the steps follow them.
    for red in red_steps_of_fix(events, &parts.project.name, unit) {
        if !all.iter().any(|step| step.run == red.run) {
            all.push(Step {
                name: red.name,
                run: red.run,
                heavy: true,
                timeout_secs: longest,
            });
        }
    }
    all
}

pub(crate) fn program_event(parts: &FeedParts, kind: &str, unit: &str, data: Value) -> Event {
    Event {
        seq: 0,
        kind: kind.to_owned(),
        project: parts.project.name.clone(),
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

/// The unit an event of a session names: none for a session of no unit.
fn unit_of(unit: &str) -> Option<String> {
    (!unit.is_empty()).then(|| unit.to_owned())
}

/// Records an event with the next seq; a failed write is only printed, the fault stays set in the core.
pub(crate) fn write(core: &mut Core, event: Event) {
    if let Err(error) = core.record(event) {
        eprintln!("kapel: an event is not recorded: {error}");
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::centerlaunch::CenterParts;
    #[cfg(target_os = "linux")]
    use kapel_journal::state::STATUS_KIND;
    use kapel_model::testdir::TestDir;
    use kapel_sessions::{Effort, NewSession, Permissions, SessionRecord, SystemRef};
    use std::process::Command;

    /// A stand-in that starts and ends its turn at the first user line.
    const ANSWERING: &str = concat!(
        "serve\non\t\"type\":\"user\"\tprint\t",
        r#"{"type":"system","subtype":"init","session_id":"s","model":"m","claude_code_version":"2.0"}"#,
        "\nthen\tprint\t",
        r#"{"type":"result","subtype":"success","is_error":false,"session_id":"s","result":"done"}"#,
        "\n"
    );
    /// A stand-in that asks for a permission and ends its turn.
    const ASKING: &str = concat!(
        "serve\non\t\"type\":\"user\"\tprint\t",
        r#"{"type":"system","subtype":"init","session_id":"s","model":"m","claude_code_version":"2.0"}"#,
        "\nthen\tprint\t",
        r#"{"type":"control_request","request_id":"r1","request":{"subtype":"can_use_tool","tool_name":"Bash","input":{}}}"#,
        "\nthen\tprint\t",
        r#"{"type":"result","subtype":"success","is_error":false,"session_id":"s","result":"done"}"#,
        "\n"
    );

    fn picked(value: &str) -> MutantPick {
        MutantPick {
            value: value.to_owned(),
            sensitive: vec!["auth".to_owned()],
            declared: true,
        }
    }

    #[test]
    fn a_project_without_a_table_gets_the_default_commands_unless_the_setting_is_none()
    -> Result<(), Box<dyn std::error::Error>> {
        let dir = TestDir::new("feed-mutants")?;
        assert_eq!(mutants_of(None, &dir, &picked("sensitive_paths")), None);
        std::fs::write(dir.join("Cargo.toml"), "")?;
        let given = mutants_of(None, &dir, &picked("sensitive_paths"));
        assert_eq!(given, default_mutants(&dir));
        assert!(given.is_some());
        assert_eq!(mutants_of(None, &dir, &picked("none")), None);
        assert_eq!(mutants_of(None, &dir, &MutantPick::default()), None);
        let own = Mutants {
            coverage: "c".to_owned(),
            candidates: "l".to_owned(),
            run: "r".to_owned(),
            timeout: 5,
        };
        assert_eq!(mutants_of(Some(&own), &dir, &picked("none")), Some(own));
        Ok(())
    }

    #[test]
    fn merges_starts_nothing_while_a_red_is_open() -> Result<(), Box<dyn std::error::Error>> {
        let dir = TestDir::new("feed-red")?;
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
        let mut feed = LocalFeed::new(FeedParts {
            repo: dir.to_path_buf(),
            units: dir.join("units"),
            project: kapel_project::localproject::parse_project(project)?,
            plan: kapel_plan::parse_plan(plan).map_err(|error| format!("{error:?}"))?,
            host: Arc::new(Host::new()?),
            limiter: toml::from_str("")?,
            assumed: None,
        });
        let mut core = Core::open(&dir.join("journal.jsonl"))?;
        let entered = json!({"status": kapel_model::UnitStatus::InMergeQueue});
        write(&mut core, program_event(&feed.parts, "status", "U-1", entered));
        let handed = json!({"commit": "abc"});
        write(&mut core, program_event(&feed.parts, "result_handed_in", "U-1", handed));
        let red = json!({"number": 1, "units": ["U-1"]});
        write(&mut core, program_event(&feed.parts, "snapshot_red", "U-1", red));
        assert!(feed.merges(&mut core).is_empty());
        assert!(feed.stack.running.is_empty());
        Ok(())
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn a_unit_that_left_the_queue_during_its_merge_is_merged_after_it_enters_again()
    -> Result<(), Box<dyn std::error::Error>> {
        let temp = crate::mergejob::tests::Temp::forked("feed-left", "unit.rs")?;
        let ran = temp.merge(30)?;
        let change = ran.ask.change.clone();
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
        let mut feed = LocalFeed::new(FeedParts {
            repo: temp.0.join("repo"),
            units: temp.0.join("units"),
            project: kapel_project::localproject::parse_project(project)?,
            plan: kapel_plan::parse_plan(plan).map_err(|error| format!("{error:?}"))?,
            host: Arc::new(Host::new()?),
            limiter: toml::from_str("")?,
            assumed: None,
        });
        let mut core = Core::open(&temp.0.join("journal.jsonl"))?;
        let note = |core: &mut Core, kind: &str, data: Value| {
            write(core, program_event(&feed.parts, kind, "U-1", data));
        };
        note(&mut core, "result_handed_in", json!({"commit": change}));
        note(&mut core, "queue_left", json!({}));
        let thread = std::thread::spawn(move || ran);
        while !thread.is_finished() {
            std::thread::yield_now();
        }
        let run = crate::mergestack::Running::new("U-1".to_owned(), thread);
        feed.stack.running.push_back(run);
        let recorded = core.events_after(0).len();
        assert!(feed.merges(&mut core).is_empty());
        assert!(feed.held.is_empty());
        assert_eq!(core.events_after(0).len(), recorded);
        let entered = json!({"status": kapel_model::UnitStatus::InMergeQueue});
        write(&mut core, program_event(&feed.parts, STATUS_KIND, "U-1", entered));
        assert!(feed.merges(&mut core).is_empty());
        let run = feed.stack.running.pop_front().ok_or("no merge started")?;
        assert!(feed.stack.running.is_empty());
        assert_eq!(run.unit, "U-1");
        run.thread.join().map_err(|_| "the merge thread panicked")?;
        Ok(())
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn a_merge_without_a_local_result_is_merged_after_its_gate_is_green_on_a_device()
    -> Result<(), Box<dyn std::error::Error>> {
        use crate::remoteclone::tests::{Fixture, LOCAL_SH};
        let temp = crate::mergejob::tests::Temp::forked("feed-device", "unit.rs")?;
        let fixture = Fixture::new("feed-device", LOCAL_SH);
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
            // Every heavy run on this device ends like a timeout, which is no result.
            limiter: serde_json::from_value(json!({"limiter": ["bash", "-c", "exit 124"]}))?,
            assumed: None,
        };
        let fleet = BTreeMap::from([("dev-a".to_owned(), Arc::new(fixture.remote()))]);
        let mut feed = LocalFeed::new(parts).with_fleet(fleet);
        let mut core = Core::open(&temp.0.join("journal.jsonl"))?;
        let handed = json!({"commit": temp.git(&["rev-parse", "unit/U-1"])?});
        write(&mut core, program_event(&feed.parts, "result_handed_in", "U-1", handed));
        let entered = json!({"status": kapel_model::UnitStatus::InMergeQueue});
        write(&mut core, program_event(&feed.parts, STATUS_KIND, "U-1", entered));
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(60);
        let mut signals = Vec::new();
        while signals.is_empty() && feed.held.is_empty() && std::time::Instant::now() < deadline {
            signals = feed.merges(&mut core);
            std::thread::sleep(std::time::Duration::from_millis(10));
        }
        assert!(matches!(signals.as_slice(), [Signal::Merged { .. }]));
        let events = core.events_after(0).iter().map(Recorded::event);
        let retried = events.filter(|e| e.kind == "merge_retried");
        let devices: Vec<_> = retried.map(|e| e.device.as_deref()).collect();
        assert_eq!(devices, [Some("dev-a")]);
        Ok(())
    }

    // Linux only: the limiter is a bash script.
    #[cfg(target_os = "linux")]
    #[test]
    fn a_busy_limiter_and_one_no_result_still_merge_the_unit_with_one_wait() -> Result<(), Box<dyn std::error::Error>> {
        let temp = crate::mergejob::tests::Temp::forked("feed-retry", "unit.rs")?;
        let project = r#"
            name = "demo"
            plan = "plan.toml"
            requirements = "requirements.md"
            main_branch = "main"
            units_folder = "units"
            required_systems = ["linux"]
            env_version = "1"
            gate = [{ name = "a", run = "true", timeout = 60, heavy = true }]
            roles.executor = { model = "model-a", effort = "medium" }
            roles.reviewer = { model = "model-b", effort = "high" }
        "#;
        let plan =
            "wave = 1\n[[unit]]\nid = \"U-1\"\nitem = \"P-1\"\ntitle = \"t\"\nfiles = []\nsize = 1\nwhat = \"w\"";
        // Busy twice, then it ends like a timeout, which is no result, then it runs the command.
        let script = r#"echo >> "$0"; n=$(wc -l < "$0"); [ $n -gt 2 ] || exit 78; [ $n -gt 3 ] || exit 124; exec "$@""#;
        let calls = temp.0.join("calls").to_string_lossy().into_owned();
        let mut feed = LocalFeed::new(FeedParts {
            repo: temp.0.join("repo"),
            units: temp.0.join("units"),
            project: kapel_project::localproject::parse_project(project)?,
            plan: kapel_plan::parse_plan(plan).map_err(|error| format!("{error:?}"))?,
            host: Arc::new(Host::new()?),
            limiter: serde_json::from_value(json!({"limiter": ["bash", "-c", script, calls]}))?,
            assumed: None,
        });
        let mut core = Core::open(&temp.0.join("journal.jsonl"))?;
        let change = temp.git(&["rev-parse", "unit/U-1"])?;
        write(
            &mut core,
            program_event(&feed.parts, "result_handed_in", "U-1", json!({"commit": change})),
        );
        let entered = json!({"status": kapel_model::UnitStatus::InMergeQueue});
        write(&mut core, program_event(&feed.parts, STATUS_KIND, "U-1", entered));
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(60);
        let mut signals = Vec::new();
        while signals.is_empty() && std::time::Instant::now() < deadline {
            signals = feed.merges(&mut core);
            std::thread::sleep(std::time::Duration::from_millis(10));
        }
        assert!(matches!(signals.as_slice(), [Signal::Merged { .. }]));
        let of_kind = |kind: &str| {
            let events = core.events_after(0).iter().map(Recorded::event);
            let own = events.filter(|e| e.kind == kind && e.unit.as_deref() == Some("U-1"));
            own.filter_map(|e| e.data.clone()).collect::<Vec<_>>()
        };
        assert_eq!(
            of_kind("run_waits"),
            [json!({"reason": "limiter busy", "gate": "merge"})]
        );
        assert_eq!(of_kind("merge_retried"), [json!({"try": 1})]);
        assert!(of_kind("merge_blocked").is_empty() && feed.held.is_empty());
        Ok(())
    }

    #[test]
    fn a_rejected_executor_is_journaled_with_its_unit_and_gives_no_hand_in() -> Result<(), Box<dyn std::error::Error>> {
        let dir = TestDir::new("feed-rejected")?;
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
            units: dir.join("units"),
            project: kapel_project::localproject::parse_project(project)?,
            plan: kapel_plan::parse_plan("wave = 1").map_err(|error| format!("{error:?}"))?,
            host: Arc::new(Host::new()?),
            limiter: toml::from_str("")?,
            assumed: None,
        });
        let mut core = Core::open(&dir.join("journal.jsonl"))?;
        let mut launching = crate::sessiontask::tests::launching_script(ANSWERING)?;
        launching.pin = Some(crate::sessiontask::Pin {
            version: Some("9.9".into()),
            required: Vec::new(),
        });
        feed.parts.host.launch(launching)?;
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(10);
        let mut signals = Vec::new();
        while !(signals.len() == 1 && feed.finished.contains("7")) && std::time::Instant::now() < deadline {
            signals.extend(feed.signals(&mut core));
            std::thread::sleep(std::time::Duration::from_millis(10));
        }
        assert!(matches!(signals.as_slice(), [Signal::NoHandIn { unit }] if unit == "U-001"));
        let events: Vec<&Event> = core.events_after(0).iter().map(|recorded| recorded.event()).collect();
        let rejected = events.iter().find(|event| event.kind == "session_start_rejected");
        let rejected = rejected.ok_or("no rejection in the journal")?;
        assert_eq!(rejected.unit.as_deref(), Some("U-001"));
        assert_eq!(
            rejected.data.as_ref().map(|data| &data["reason"]),
            Some(&json!("version_mismatch"))
        );
        assert!(events.iter().all(|event| event.kind != "session_dropped"));
        Ok(())
    }

    #[test]
    fn a_rejected_reviewer_fails_the_review_with_the_true_reason() -> Result<(), Box<dyn std::error::Error>> {
        let dir = TestDir::new("feed-refused")?;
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
            units: dir.join("units"),
            project: kapel_project::localproject::parse_project(project)?,
            plan: kapel_plan::parse_plan("wave = 1").map_err(|error| format!("{error:?}"))?,
            host: Arc::new(Host::new()?),
            limiter: toml::from_str("")?,
            assumed: None,
        });
        let mut core = Core::open(&dir.join("journal.jsonl"))?;
        // The first call recovers a restart: it comes before the hand-in of this run.
        feed.signals(&mut core);
        feed.reviews.handed_in("U-001", "c1", "b0");
        let mut launching = crate::sessiontask::tests::launching_script(ANSWERING)?;
        launching.tag.record.role = Role::Reviewer;
        launching.pin = Some(crate::sessiontask::Pin {
            version: Some("9.9".into()),
            required: Vec::new(),
        });
        feed.parts.host.launch(launching)?;
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(10);
        let mut signals = Vec::new();
        while signals.is_empty() && std::time::Instant::now() < deadline {
            signals.extend(feed.signals(&mut core));
            std::thread::sleep(std::time::Duration::from_millis(10));
        }
        assert!(matches!(signals.as_slice(), [Signal::NoHandIn { unit }] if unit == "U-001"));
        let mut events = core.events_after(0).iter().map(Recorded::event);
        let failed = events.find(|event| event.kind == "review_failed");
        let reason = failed.and_then(|event| event.data.as_ref()?["reason"].as_str());
        let reason = reason.ok_or("no failed review in the journal")?;
        assert!(reason.starts_with("the reviewer session was rejected: version mismatch, pinned 9.9, seen "));
        Ok(())
    }

    #[test]
    fn a_session_of_no_unit_is_journaled_without_a_unit_and_gives_no_signal() -> Result<(), Box<dyn std::error::Error>>
    {
        let dir = TestDir::new("feed-nounit")?;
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
        let cases = [
            (Role::Executor, None, "session_dropped"),
            (Role::Center, None, "session_dropped"),
            (Role::Executor, Some("9.9"), "session_start_rejected"),
            (Role::Center, Some("9.9"), "session_start_rejected"),
            // An owner session: the feed itself closes it at its result (R-004).
            (Role::Center, None, "session_result"),
        ];
        for (index, (role, version, end)) in cases.into_iter().enumerate() {
            let mut feed = LocalFeed::new(FeedParts {
                repo: dir.to_path_buf(),
                units: dir.join("units"),
                project: kapel_project::localproject::parse_project(project)?,
                plan: kapel_plan::parse_plan("wave = 1").map_err(|error| format!("{error:?}"))?,
                host: Arc::new(Host::new()?),
                limiter: toml::from_str("")?,
                assumed: None,
            });
            let mut core = Core::open(&dir.join(format!("journal-{index}.jsonl")))?;
            // The first call recovers a restart: it comes before any session of this run exists.
            feed.signals(&mut core);
            let mut launching = crate::sessiontask::tests::launching_script(ANSWERING)?;
            (launching.tag.unit, launching.tag.record.role) = (String::new(), role);
            let owner = end == "session_result";
            if owner {
                // A continued sub-center keeps who started it.
                launching.tag.record.number = "owner-3".into();
                launching.tag.record.started_by = Some("1".into());
            }
            launching.pin = version.map(|version| crate::sessiontask::Pin {
                version: Some(version.into()),
                required: Vec::new(),
            });
            feed.parts.host.launch(launching)?;
            let seen = |core: &Core, kind: &str| core.events_after(0).iter().any(|r| r.event().kind == kind);
            let deadline = std::time::Instant::now() + std::time::Duration::from_secs(10);
            let mut signals = Vec::new();
            while !seen(&core, end) && std::time::Instant::now() < deadline {
                signals.extend(feed.signals(&mut core));
                if seen(&core, "session_result") && version.is_none() {
                    feed.parts.host.close("7");
                }
                std::thread::sleep(std::time::Duration::from_millis(10));
            }
            // The Closed event of a rejected session follows its rejection.
            std::thread::sleep(std::time::Duration::from_millis(200));
            signals.extend(feed.signals(&mut core));
            assert!(signals.is_empty(), "{signals:?}");
            assert!(seen(&core, "session_init") && seen(&core, end));
            assert_eq!(seen(&core, "session_dropped"), version.is_none() && !owner);
            if owner {
                let answered = feed.parts.host.answer("owner-3", kapel_sessions::OwnerReply::Allow);
                assert!(answered.is_err_and(|why| why.starts_with("there is no live session")));
            }
            assert!(!seen(&core, "executor_nudged"));
            let mut events = core.events_after(0).iter();
            assert!(events.all(|recorded| recorded.event().unit.is_none()));
        }
        Ok(())
    }

    #[test]
    fn only_a_request_its_rule_answered_is_journaled_as_answered() -> Result<(), Box<dyn std::error::Error>> {
        let dir = TestDir::new("feed-answered")?;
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
        for answers in [true, false] {
            let mut feed = LocalFeed::new(FeedParts {
                repo: dir.to_path_buf(),
                units: dir.join("units"),
                project: kapel_project::localproject::parse_project(project)?,
                plan: kapel_plan::parse_plan("wave = 1").map_err(|error| format!("{error:?}"))?,
                host: Arc::new(Host::new()?),
                limiter: toml::from_str("")?,
                assumed: None,
            });
            // The end of the turn is handled elsewhere: no nudge starts a second turn here.
            feed.finished.insert("7".into());
            let mut core = Core::open(&dir.join(format!("journal-{answers}.jsonl")))?;
            // The first call recovers a restart: it comes before any session of this run exists.
            feed.signals(&mut core);
            let mut launching = crate::sessiontask::tests::launching_script(ASKING)?;
            if answers {
                launching.rule = Box::new(|_| Some(kapel_claude::session::Answer::Allow));
            }
            kapel_wire::session::record_created(&mut core, &launching.tag.record, "demo")?;
            feed.parts.host.launch(launching)?;
            let ended = |core: &Core| core.events_after(0).iter().any(|r| r.event().kind == "session_result");
            let deadline = std::time::Instant::now() + std::time::Duration::from_secs(10);
            while !ended(&core) && std::time::Instant::now() < deadline {
                feed.signals(&mut core);
                std::thread::sleep(std::time::Duration::from_millis(10));
            }
            let kinds: Vec<&str> = core.events_after(0).iter().map(|r| r.event().kind.as_str()).collect();
            let asked = kinds.iter().position(|kind| *kind == "permission_request");
            let asked = asked.ok_or("no request in the journal")?;
            if answers {
                assert_eq!(
                    kinds[asked..],
                    ["permission_request", "permission_answered", "session_result"]
                );
                let registry = kapel_wire::session::registry_of(&core);
                assert!(registry.anomalies().is_empty());
            } else {
                assert_eq!(kinds[asked..], ["permission_request", "session_result"]);
            }
        }
        Ok(())
    }

    #[test]
    fn lines_drained_in_one_turn_are_one_journal_batch() -> Result<(), Box<dyn std::error::Error>> {
        const TALKING: &str = concat!(
            "serve\non\t\"type\":\"user\"\tprint\t",
            r#"{"type":"system","subtype":"init","session_id":"s","model":"m"}"#,
            "\nthen\tprint\t",
            r#"{"type":"control_request","request_id":"r1","request":{"subtype":"can_use_tool","tool_name":"Bash","input":{}}}"#,
            "\n"
        );
        let dir = TestDir::new("feed-batch")?;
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
            units: dir.join("units"),
            project: kapel_project::localproject::parse_project(project)?,
            plan: kapel_plan::parse_plan("wave = 1").map_err(|error| format!("{error:?}"))?,
            host: Arc::new(Host::new()?),
            limiter: toml::from_str("")?,
            assumed: None,
        });
        let journal = dir.join("journal.jsonl");
        let mut core = Core::open(&journal)?;
        // The first call recovers a restart: it comes before any session of this run exists.
        feed.signals(&mut core);
        let before = std::fs::read_to_string(&journal)?.lines().count();
        let launching = crate::sessiontask::tests::launching_script(TALKING)?;
        feed.parts.host.launch(launching)?;
        // The open request shows that the host has read the last line, without draining any.
        let asked = || feed.parts.host.talk("7").is_some_and(|talk| talk.ask.is_some());
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(120);
        while !asked() && std::time::Instant::now() < deadline {
            std::thread::sleep(std::time::Duration::from_millis(10));
        }
        assert!(asked(), "the host has not read the request");
        // The session task takes a command only after it has passed on that line; it refuses this one.
        let refused = feed.parts.host.say("7", "ignored");
        assert_eq!(refused, Err("session 7 takes no messages of the owner".into()));
        let outer = kapel_core::turnmark::part("batch-feed-test");
        feed.signals(&mut core);
        // Every inner step of the host events pass is closed again; only this thread's parts count.
        let stand = kapel_core::turnmark::Marker::global().stand();
        let own: Vec<_> = stand
            .iter()
            .filter(|(name, _)| name.starts_with("batch-feed-test"))
            .collect();
        assert_eq!(own.len(), 1);
        assert_eq!(own[0].0, "batch-feed-test");
        drop(outer);
        let text = std::fs::read_to_string(&journal)?;
        let written = text.lines().skip(before).map(serde_json::from_str::<Value>);
        let written = written.collect::<Result<Vec<_>, _>>()?;
        let kinds: Vec<&Value> = written.iter().map(|line| &line["kind"]).collect();
        assert_eq!(
            kinds,
            ["session_init", "session_started", "rules_loaded", "permission_request"]
        );
        let more: Vec<bool> = written.iter().map(|line| line["more"] == true).collect();
        assert_eq!(more, [true, true, true, false]);
        Ok(())
    }

    #[test]
    fn an_idle_feed_gives_no_signal_the_tip_of_main_and_the_assumed_usage() -> Result<(), Box<dyn std::error::Error>> {
        let dir = TestDir::new("feed")?;
        let git = |args: &[&str]| {
            let mut git = Command::new("git");
            git.arg("-C")
                .arg(&*dir)
                .args(["-c", "user.name=t", "-c", "user.email=t@localhost"]);
            git.args(args).output()
        };
        git(&["init", "-q", "-b", "main"])?;
        git(&["commit", "-q", "--allow-empty", "--no-gpg-sign", "-m", "c"])?;
        let tip = String::from_utf8(git(&["rev-parse", "main"])?.stdout)?
            .trim()
            .to_owned();
        assert!(!tip.is_empty());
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
            units: dir.join("units"),
            project: kapel_project::localproject::parse_project(project)?,
            plan: kapel_plan::parse_plan("wave = 1").map_err(|error| format!("{error:?}"))?,
            host: Arc::new(Host::new()?),
            limiter: toml::from_str("")?,
            assumed: Some(42),
        });
        let mut core = Core::open(&dir.join("journal.jsonl"))?;
        let outer = kapel_core::turnmark::part("idle-feed-test");
        assert!(feed.signals(&mut core).is_empty());
        let stand = kapel_core::turnmark::Marker::global().stand();
        assert!(
            stand
                .iter()
                .filter(|(name, _)| name.starts_with("idle-feed-test"))
                .all(|(name, _)| name == "idle-feed-test")
        );
        drop(outer);
        assert_eq!(feed.base_tip(), Some(tip));
        assert_eq!(feed.reading(&mut core), Some(UsageReading { percent: 42 }));
        // A quiet journal is not folded again; a recorded event makes the next reading fold.
        let folds = feed.folds;
        assert_eq!(feed.reading(&mut core), Some(UsageReading { percent: 42 }));
        assert_eq!(feed.folds, folds);
        core.record_owner_command("go", &serde_json::json!({}))?;
        assert_eq!(feed.reading(&mut core), Some(UsageReading { percent: 42 }));
        assert_eq!(feed.folds, folds + 1);
        Ok(())
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn a_pending_yes_of_an_archived_project_is_not_released() -> Result<(), Box<dyn std::error::Error>> {
        use crate::wire_versions::tests::with_system;
        use kapel_journal::Who;
        use kapel_model::Role;
        use kapel_word::{OwnerWord, Subject, Verdict, WordKind};
        let dir = TestDir::new("feed")?;
        let project = "name = 'p'\nmain_branch = 'main'\nplan = 'plan.toml'\nrequirements = 'r.md'\n\
            env_version = '1'\nunits_folder = 'u'\nrequired_systems = ['linux']\n[roles.executor]\nmodel = 'm'\neffort = 'low'\n\
            [roles.reviewer]\nmodel = 'm'\neffort = 'low'\n";
        let mut feed = LocalFeed::new(FeedParts {
            repo: dir.join("repo"),
            units: dir.join("units"),
            project: kapel_project::localproject::parse_project(project)?,
            plan: kapel_plan::parse_plan("wave = 1").map_err(|error| format!("{error:?}"))?,
            host: Arc::new(Host::new()?),
            limiter: toml::from_str("")?,
            assumed: None,
        });
        let mut core = Core::open(&dir.join("journal.jsonl"))?;
        with_system(&mut core, "p", "stable", "#kapel step: release\ntrue")?;
        let version = kapel_wire::versions::publish_version_noted(&mut core, "p", "abc", &[], &[])?;
        let subject = Subject {
            project: "p".into(),
            target: version.to_string(),
        };
        let word = OwnerWord::new(
            WordKind::Version,
            "yes".into(),
            subject,
            1,
            Some(Verdict::Yes),
            None,
            None,
        );
        kapel_wire::word::record_word(&mut core, &word.map_err(|e| format!("{e:?}"))?)?;
        let owner = Who {
            role: Role::Owner,
            session: None,
            env: None,
            model: None,
        };
        let archive = kapel_project::archive::archive_project("p", core.events_after(0), owner);
        core.record(archive.map_err(|e| format!("{e:?}"))?)?;
        assert!(feed.signals(&mut core).is_empty());
        assert!(feed.releases.running.is_none());
        Ok(())
    }

    #[test]
    fn a_creation_lost_by_a_restart_is_continued_once_with_the_step_note() -> Result<(), Box<dyn std::error::Error>> {
        let dir = crate::wire_steps::tests::Dir::new("feed-lost")?;
        crate::remoteclone::core_git(&dir.0, &["init", "-q", "-b", "main"])?;
        std::fs::remove_file(dir.0.join(".kapel/template/description.toml"))?;
        let mut core = Core::open(&dir.0.join("feed.jsonl"))?;
        let mut seeded = kapel_journal::read_all(&dir.0.join("journal.jsonl"))?.events;
        core.record(seeded.remove(0).event().clone())?;
        let new = NewSession {
            device: "local".into(),
            folder: dir.0.display().to_string(),
            role: Role::Center,
            model: "m".into(),
            effort: Effort::Low,
            permissions: Permissions::Default,
            started_by: None,
        };
        let system = SystemRef {
            name: "web".into(),
            package_version: "1".into(),
        };
        let record = SessionRecord::new(new, system, "creation-1".into())?;
        for (kind, data) in [
            ("session_created", serde_json::to_value(record)?),
            ("session_init", json!({"harness_session": "h1"})),
        ] {
            let who = json!({"role": "program", "session": "creation-1"});
            let event = json!({"seq": 0, "kind": kind, "project": "demo", "who": who, "data": data});
            core.record(serde_json::from_value(event)?)?;
        }
        let line = dir.0.join("claude.line");
        let script = format!("read-note\t\"type\":\"user\"\t{}\ndrain\n", line.display());
        let claude = crate::standin::install(&dir.0, "claude", &script)?;
        let claude = claude.to_string_lossy().into_owned();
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
        let project = kapel_project::localproject::parse_project(project)?;
        let plan = kapel_plan::parse_plan("wave = 1").map_err(|error| format!("{error:?}"))?;
        let host = Arc::new(Host::new()?);
        let desk = CenterDesk::new(
            CenterParts {
                repo: dir.0.clone(),
                units: dir.0.join("units"),
                project: project.clone(),
                plan: plan.clone(),
                requirements: String::new(),
                claude: claude.clone(),
                host: host.clone(),
                pin: None,
            },
            99,
        );
        let keeper = StepKeeper::new(dir.0.clone(), claude, Limiter::default());
        let feed = LocalFeed::new(FeedParts {
            repo: dir.0.clone(),
            units: dir.0.join("units"),
            project,
            plan,
            host,
            limiter: toml::from_str("")?,
            assumed: None,
        });
        let mut feed = feed.with_center(desk).with_steps(keeper);
        let end = std::time::Instant::now() + std::time::Duration::from_secs(20);
        let mut sent = String::new();
        while !sent.ends_with('\n') && std::time::Instant::now() < end {
            feed.signals(&mut core);
            std::thread::sleep(std::time::Duration::from_millis(10));
            sent = std::fs::read_to_string(&line).unwrap_or_default();
        }
        assert!(sent.contains(".kapel/template/description.toml"), "{sent}");
        feed.signals(&mut core);
        let created = |r: &&Recorded| r.event().kind == "session_created";
        assert_eq!(core.events_after(0).iter().filter(created).count(), 2);
        Ok(())
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn the_system_gate_of_a_pinned_serve_runs_on_the_pinned_device() -> Result<(), Box<dyn std::error::Error>> {
        // The stand-in loses every connection: the gate it is picked for ends with no result.
        let fixture = crate::remoteclone::tests::Fixture::new("feed-pinned-gate", "exit 255");
        let (repo, commit) = (fixture.0.join("repo"), fixture.commit());
        let mut remote = fixture.remote();
        remote.os = kapel_device::Os::Windows;
        // The local gate is green: only then are the other systems judged.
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
            gate = [{ name = "ok", run = "true", timeout = 60, windows = true }]
        "#;
        let plan = kapel_plan::parse_plan("wave = 1").map_err(|error| format!("{error:?}"))?;
        let feed = LocalFeed::new(FeedParts {
            repo,
            units: fixture.0.join("units"),
            project: kapel_project::localproject::parse_project(project)?,
            plan: plan.clone(),
            host: Arc::new(Host::new()?),
            limiter: toml::from_str("")?,
            assumed: None,
        });
        let dir = crate::harness::tests::Dir(fixture.0.join("harness"));
        let places = crate::remoteserve::Places {
            remote: Some(Arc::new(remote)),
            fleet: BTreeMap::new(),
        };
        let rules = kapel_env::coderules::CodeRules::new(Vec::new()).map_err(|error| format!("{error:?}"))?;
        let harness = crate::harness::tests::harness(&dir, "claude")?;
        let (_, mut feed, _) = crate::remoteserve::wire(harness, feed, places, ("demo".into(), plan, rules));
        let mut core = Core::open(&fixture.0.join("journal.jsonl"))?;
        let both = ["linux".to_owned(), "windows".to_owned()];
        let mut settings = Default::default();
        kapel_wire::settingslog::change_list_setting(
            &mut core,
            &mut settings,
            "demo",
            "required_systems",
            &both,
            "owner",
            "both",
            1,
        )?;
        // The first call recovers a restart: it comes before the hand-in of this run.
        feed.signals(&mut core);
        let handed = json!({"unit": "U-1", "commit": commit, "session": "1"});
        write(&mut core, program_event(&feed.parts, "result_handed_in", "U-1", handed));
        let reviewer = json!({"number": "2", "role": "reviewer"});
        write(
            &mut core,
            program_event(&feed.parts, "session_created", "U-1", reviewer),
        );
        feed.reviews.handed_in("U-1", &commit, &commit);
        let ctx = context(&feed.parts);
        feed.reviews
            .answer(&mut core, &ctx, "U-1", "2", Some("VERDICT: pass\nfine"));
        let found = |core: &Core| {
            let mut events = core.events_after(0).iter().map(Recorded::event);
            let outcome = events.find(|e| ["system_gate_retried", "run_waits"].contains(&e.kind.as_str()));
            outcome.map(|e| (e.kind.clone(), e.data.clone()))
        };
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(30);
        while found(&core).is_none() && std::time::Instant::now() < deadline {
            feed.signals(&mut core);
            std::thread::sleep(std::time::Duration::from_millis(10));
        }
        let retried = json!({"system": "windows", "try": 1, "device": "dev-a"});
        assert_eq!(found(&core), Some(("system_gate_retried".to_owned(), Some(retried))));
        Ok(())
    }

    #[test]
    fn only_a_project_with_a_user_interface_has_its_checks_in_the_steps() -> Result<(), Box<dyn std::error::Error>> {
        use kapel_env::{
            change::Actor, class::Class, class::ElementKind, class::Topic, package::Package, package::Version,
        };
        use kapel_system::{record::Author, system::System};
        use kapel_wire::systemword::{Asked, create_system};

        let dir = TestDir::new("feed-ui")?;
        let mut core = Core::open(&dir.join("journal.jsonl"))?;
        let element = json!({"id": "ui", "kind": ElementKind::Check, "class": Class::Quality, "topic": Topic::Other,
            "enabled": true, "text": "#kapel when: user_interface\ntrue"});
        let who = json!({"role": "center", "session": "s7"});
        let author = Author::new(serde_json::from_value(who)?).map_err(|error| format!("{error:?}"))?;
        let asked = Asked {
            project: "demo",
            actor: &Actor::Center,
            author: &author,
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
                elements: vec![serde_json::from_value(element)?],
                docs: vec![],
            },
        };
        create_system(&mut core, asked, web).map_err(|error| format!("{error:?}"))?;
        let given = json!({"seq": 0, "kind": "unit_given_out", "project": "demo", "unit": "U-1",
            "who": {"role": "program"}, "data": {"system": "web"}});
        core.record(serde_json::from_value(given)?)?;
        let git = |args: &[&str]| {
            let mut git = std::process::Command::new("git");
            git.arg("-C").arg(&*dir);
            git.args(["-c", "user.name=t", "-c", "user.email=t@t"]).args(args);
            let done = git.output()?;
            let text = String::from_utf8_lossy(&done.stdout).trim().to_owned();
            done.status
                .success()
                .then_some(text)
                .ok_or_else(|| std::io::Error::other("git failed"))
        };
        git(&["init", "-q"])?;
        std::fs::create_dir_all(dir.join(".kapel"))?;
        std::fs::create_dir_all(dir.join("units"))?;
        // The loaded project, the file at the recorded base if there is one, and whether the check runs.
        let cases = [
            (false, None, false),
            (true, None, true),
            (false, Some(true), true),
            (true, Some(false), false),
        ];
        for (has, at_base, want) in cases {
            if let Some(there) = at_base {
                let text = format!("user_interface = {there}\n");
                std::fs::write(dir.join(".kapel/project.toml"), text)?;
                git(&["add", ".kapel"])?;
                git(&["commit", "-qm", "p"])?;
                std::fs::write(dir.join("units/U-1.base"), git(&["rev-parse", "HEAD"])?)?;
            }
            let project = format!(
                r#"
                name = "demo"
                plan = "plan.toml"
                requirements = "requirements.md"
                main_branch = "main"
                units_folder = "units"
                required_systems = ["linux"]
                env_version = "1"
                user_interface = {has}
                roles.executor = {{ model = "model-a", effort = "medium" }}
                roles.reviewer = {{ model = "model-b", effort = "high" }}
            "#
            );
            let parts = FeedParts {
                repo: dir.to_path_buf(),
                units: dir.join("units"),
                project: kapel_project::localproject::parse_project(&project)?,
                plan: kapel_plan::parse_plan("wave = 1").map_err(|error| format!("{error:?}"))?,
                host: Arc::new(Host::new()?),
                limiter: toml::from_str("")?,
                assumed: None,
            };
            let got = steps(&parts, "U-1", core.events_after(0));
            assert_eq!(got.iter().any(|step| step.name == "system check ui"), want);
        }
        Ok(())
    }

    #[test]
    fn a_fix_unit_gets_the_red_steps_of_its_snapshot_once_and_a_plain_unit_does_not()
    -> Result<(), Box<dyn std::error::Error>> {
        let dir = TestDir::new("feed-red")?;
        let mut core = Core::open(&dir.join("journal.jsonl"))?;
        let project = r#"
            name = "demo"
            plan = "plan.toml"
            requirements = "requirements.md"
            main_branch = "main"
            units_folder = "units"
            required_systems = ["linux"]
            env_version = "1"
            gate = [{ name = "g", run = "make g", timeout = 7, heavy = true }]
            roles.executor = { model = "model-a", effort = "medium" }
            roles.reviewer = { model = "model-b", effort = "high" }
        "#;
        let parts = FeedParts {
            repo: dir.to_path_buf(),
            units: dir.join("units"),
            project: kapel_project::localproject::parse_project(project)?,
            plan: kapel_plan::parse_plan("wave = 1").map_err(|error| format!("{error:?}"))?,
            host: Arc::new(Host::new()?),
            limiter: toml::from_str("")?,
            assumed: None,
        };
        let plain = steps(&parts, "U-2", core.events_after(0));
        let record = |core: &mut Core, kind: &str, unit: &str, data: Value| -> Result<(), Box<dyn std::error::Error>> {
            let event = json!({"seq": 0, "kind": kind, "project": "demo", "unit": unit,
                "who": {"role": "program"}, "data": data});
            Ok(core.record(serde_json::from_value(event)?).map(|_| ())?)
        };
        let red = json!({"number": 4, "steps": [{"name": "tests", "run": "make red-only"}]});
        record(&mut core, "snapshot_red", "", red)?;
        record(&mut core, "unit_rolled_back", "U-1", json!({"snapshot": 4}))?;
        record(&mut core, "fix_unit_needed", "U-1", json!({"fix": "U-2"}))?;
        let fix = steps(&parts, "U-2", core.events_after(0));
        assert_eq!(fix.len(), plain.len() + 1);
        assert_eq!(fix.iter().filter(|step| step.run == "make red-only").count(), 1);
        let last = fix.last().ok_or("no steps")?;
        assert!(last.heavy && last.name == "tests" && last.timeout_secs == 7);
        assert_eq!(steps(&parts, "U-3", core.events_after(0)).len(), plain.len());
        // A red step already among the steps is not doubled.
        let known = "make g";
        record(
            &mut core,
            "snapshot_red",
            "",
            json!({"number": 5, "steps": [{"name": "again", "run": known}]}),
        )?;
        record(&mut core, "unit_rolled_back", "U-5", json!({"snapshot": 5}))?;
        record(&mut core, "fix_unit_needed", "U-5", json!({"fix": "U-6"}))?;
        assert_eq!(steps(&parts, "U-6", core.events_after(0)).len(), plain.len());
        Ok(())
    }

    #[test]
    fn a_plan_change_is_sent_back_to_an_open_session_and_ends_the_round_of_a_closed_one()
    -> Result<(), Box<dyn std::error::Error>> {
        let dir = TestDir::new("feed-plan")?;
        std::fs::create_dir_all(dir.join("units"))?;
        let git = |args: &[&str]| {
            let mut git = Command::new("git");
            git.arg("-C")
                .arg(&*dir)
                .args(["-c", "user.name=t", "-c", "user.email=t@localhost"]);
            let done = git.args(args).output()?;
            let text = String::from_utf8_lossy(&done.stdout).trim().to_owned();
            done.status
                .success()
                .then_some(text)
                .ok_or_else(|| std::io::Error::other("git failed"))
        };
        git(&["init", "-q", "-b", "main"])?;
        std::fs::write(dir.join("plan.toml"), "wave = 1\n")?;
        git(&["add", "-A"])?;
        git(&["commit", "-q", "--no-gpg-sign", "-m", "base"])?;
        std::fs::write(dir.join("units/U-001.base"), git(&["rev-parse", "HEAD"])?)?;
        std::fs::write(dir.join("plan.toml"), "wave = 2\n")?;
        git(&["commit", "-qa", "--no-gpg-sign", "-m", "plan"])?;
        let tip = git(&["rev-parse", "HEAD"])?;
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
        for open in [true, false] {
            let heard = dir.join(format!("heard-{open}"));
            let mut feed = LocalFeed::new(FeedParts {
                repo: dir.to_path_buf(),
                units: dir.join("units"),
                project: kapel_project::localproject::parse_project(project)?,
                plan: kapel_plan::parse_plan("wave = 1").map_err(|error| format!("{error:?}"))?,
                host: Arc::new(Host::new()?),
                limiter: toml::from_str("")?,
                assumed: None,
            });
            let mut core = Core::open(&dir.join(format!("journal-{open}.jsonl")))?;
            let script = format!("serve\non\trestore it\tsave-line\t{}\n", heard.display());
            let launching = crate::sessiontask::tests::launching_script(&script)?;
            let mut turn = EndedTurn::new(&launching.tag, "done", false);
            feed.parts.host.launch(launching)?;
            turn.closed = (!open).then_some(None);
            let mut signals = Vec::new();
            feed.turn_ended(
                &mut core,
                &turn,
                Some(Ok(kapel_wire::unitclone::HandInRead::Commit(tip.clone()))),
                &mut signals,
            );
            let refused = core
                .events_after(0)
                .iter()
                .filter(|e| e.event().kind == "result_refused");
            assert_eq!(refused.count(), 1);
            if open {
                let deadline = std::time::Instant::now() + std::time::Duration::from_secs(10);
                while !heard.exists() && std::time::Instant::now() < deadline {
                    std::thread::sleep(std::time::Duration::from_millis(10));
                }
                assert!(std::fs::read_to_string(&heard)?.contains("git checkout"));
                assert!(signals.is_empty() && !feed.finished.contains("7"));
                // The same session is sent back once: a second plan change ends the round.
                feed.turn_ended(
                    &mut core,
                    &turn,
                    Some(Ok(kapel_wire::unitclone::HandInRead::Commit(tip.clone()))),
                    &mut signals,
                );
                assert!(matches!(signals.as_slice(), [Signal::NoHandIn { unit }] if unit == "U-001"));
            } else {
                assert!(matches!(signals.as_slice(), [Signal::NoHandIn { unit }] if unit == "U-001"));
            }
        }
        Ok(())
    }
}
