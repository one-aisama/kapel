//! Starting the line of a given-out unit: executor session and run events (R-091, R-016).

use crate::active::{ActiveKind, record_active_started};
use crate::base::draft_in;
use crate::buildloop::SubcenterAsk;
use crate::device::device_event;
use crate::deviceroom::has_room;
use crate::runevents::{
    next_run_id, record_run_finished, record_run_queued_with, record_run_refused, record_run_started,
};
use crate::session::record_created_for;
use crate::settingslog::device_loss_retries;
use crate::status::{MoveRecordError, record_move_in};
use kapel_core::core::{Core, CoreError};
use kapel_device::DeviceId;
use kapel_journal::{Event, Recorded, State};
use kapel_metrics::kind;
use kapel_model::{Role, RunOutcome, UnitStatus};
use kapel_plan::MoveProof;
use kapel_runs::outcome::DEVICE_LOST;
use kapel_runs::run::{Requirements, RunId, RunKind};
use kapel_sessions::{NewEvent, Scope, SessionRecord};
use serde_json::json;

/// The kind of the event of a failed start, and the cause of a run returned by it.
const START_FAILED: &str = "start_failed";

/// The executor session that was launched and the device it runs on.
#[derive(Debug, Clone)]
pub struct ExecutorStart {
    pub session: SessionRecord,
    pub device: String,
}

/// A start refused before anything was launched, with the event that records the refusal.
#[derive(Debug, Clone)]
pub struct Rejected {
    pub reason: String,
    pub event: Option<NewEvent>,
}

/// Launches the executor session of a unit; the error is the reason it did not start.
pub trait Executor {
    /// The kind and requirements of the unit's run; the error is why the run is refused (R-065, R-069).
    fn needs(&self, _unit: &str) -> Result<(RunKind, Requirements), String> {
        Ok((RunKind::Short, Requirements::default()))
    }

    /// Every check that can refuse the start, run before anything is launched; `Some` is the starting session.
    #[allow(clippy::result_large_err, reason = "a refusal carries its journal event by value")]
    fn admit(&mut self, _unit: &str, _events: &[Recorded]) -> Result<Option<String>, Rejected> {
        Ok(None)
    }

    /// Whether no device can take the unit's run now, so it waits in the run list (R-067, R-068).
    fn must_wait(&mut self, _unit: &str) -> bool {
        false
    }

    /// The only device this executor's runs can go to, if there is just one; a run waits for room on it (R-064, R-067).
    fn sole_device(&self) -> Option<String> {
        None
    }

    /// The device the admitted start of the unit is aimed at; asked before `start`. `None`: it is not known.
    fn target(&self, _unit: &str) -> Option<String> {
        None
    }

    fn start(&mut self, unit: &str) -> Result<ExecutorStart, String>;

    /// Replaces the plan that later starts are made from; by default this executor keeps none (R-031).
    fn replan(&mut self, _plan: &kapel_plan::PlanFile) {}

    /// Starts a reviewer of a unit whose result was accepted; `None`: this executor starts no reviewers.
    fn review(&mut self, _unit: &str, _events: &[Recorded]) -> Option<Result<SessionRecord, Rejected>> {
        None
    }

    /// Starts the separate reviewer of weakened tests of a unit's latest hand-in; `None`: this executor starts none.
    fn weakening_review(
        &mut self,
        _unit: &str,
        _findings: &[String],
        _events: &[Recorded],
    ) -> Option<Result<SessionRecord, Rejected>> {
        None
    }

    /// Starts a sub-center next to the `existing` scopes; `None`: this executor starts no sub-centers.
    fn subcenter(
        &mut self,
        _ask: &SubcenterAsk,
        _existing: &[Scope],
        _events: &[Recorded],
    ) -> Option<Result<(SessionRecord, Scope), Rejected>> {
        None
    }
}

/// How the start of a line ended.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum LineStart {
    Started(RunId),
    Failed(String),
    /// The run is only queued: nothing is admitted or launched (R-068).
    Waiting(RunId),
}

/// Why a line was not started or its start was not fully recorded.
#[derive(Debug)]
pub enum StartLineError {
    /// The journal does not show the unit as running.
    NotRunning(String),
    /// A journal write or a status move failed.
    Record(MoveRecordError),
}

impl From<MoveRecordError> for StartLineError {
    fn from(e: MoveRecordError) -> Self {
        Self::Record(e)
    }
}

impl From<CoreError> for StartLineError {
    fn from(e: CoreError) -> Self {
        Self::Record(e.into())
    }
}

/// Starts the line of a running unit and refuses any other one (R-091). A run whose requirements are refused is only
/// recorded as refused and leaves the unit stuck (R-069). A started line is recorded as active with its
/// starting session (R-016); a failed start finishes the run with no result and orphans the unit, to be given out again,
/// until its retries are used up; then it leaves the unit stuck (R-064). A start that is
/// not admitted launches nothing, queues no run and leaves the unit stuck too (R-015). What is written after the launch,
/// and what a failed or refused start writes, is each one all-or-nothing batch (R-099). A run that must wait, or whose
/// sole device has no room for it, is only queued and its unit stays running; `start_waiting` launches it later
/// (R-068, R-115). A unit with a queued run gets no second one: the run of `waiting_run`, or else an earlier one still
/// queued, is handed to `start_waiting`.
pub fn start_line(
    core: &mut Core,
    project: &str,
    executor: &mut dyn Executor,
    unit: &str,
) -> Result<LineStart, StartLineError> {
    require_running(core, project, unit)?;
    let events = core.events_after(0);
    let earlier = || queued_runs(events, project, unit).first().copied();
    if let Some(run) = waiting_run(events, project, unit).or_else(earlier) {
        return start_waiting(core, project, executor, unit, run);
    }
    let (run_kind, needs) = match executor.needs(unit) {
        Ok(needs) => needs,
        Err(reason) => {
            let run = next_run_id(core.events_after(0));
            return Ok(core.batch(|core| {
                record_run_refused(core, project, run, unit, &reason)?;
                leave_stuck(core, project, unit, reason)
            })?);
        }
    };
    if is_held(core, project, executor, unit) {
        let run = next_run_id(core.events_after(0));
        record_run_queued_with(core, project, run, unit, run_kind, &needs)?;
        return Ok(LineStart::Waiting(run));
    }
    let starter = match admit(core, executor, unit) {
        Ok(starter) => starter,
        Err(rejected) => return refuse(core, project, unit, None, rejected),
    };
    let run = next_run_id(core.events_after(0));
    record_run_queued_with(core, project, run, unit, run_kind, &needs)?;
    launch(core, project, executor, unit, run, starter)
}

/// Launches a run that `start_line` left waiting; a refusal or failure ends it with no result, as in `start_line`
/// (R-068). A run that is still held back stays waiting and nothing is written (R-067, R-115). A run that is not
/// queued for the unit is refused: nothing is admitted, launched or written, and the answer is `Waiting`, so that a
/// caller going through a run list passes on to its next run.
pub fn start_waiting(
    core: &mut Core,
    project: &str,
    executor: &mut dyn Executor,
    unit: &str,
    run: RunId,
) -> Result<LineStart, StartLineError> {
    require_running(core, project, unit)?;
    let queued = queued_runs(core.events_after(0), project, unit).contains(&run);
    if !queued || is_held(core, project, executor, unit) {
        return Ok(LineStart::Waiting(run));
    }
    match admit(core, executor, unit) {
        Ok(starter) => launch(core, project, executor, unit, run, starter),
        Err(rejected) => refuse(core, project, unit, Some(run), rejected),
    }
}

/// In queue order, the runs queued for the unit that were not started, finished or cancelled since (R-068).
fn queued_runs(events: &[Recorded], project: &str, unit: &str) -> Vec<RunId> {
    let mut queued = Vec::new();
    for event in events.iter().map(Recorded::event).filter(|e| e.project == project) {
        let named = event.run.as_deref().and_then(|run| run.parse().ok());
        let gone = match event.kind.as_str() {
            kind::RUN_QUEUED if event.unit.as_deref() == Some(unit) => {
                queued.extend(named.map(RunId));
                continue;
            }
            kind::RUN_STARTED | kind::RUN_FINISHED => named,
            "run_cancelled" => event.data.as_ref().and_then(|data| data.get("run")?.as_u64()),
            _ => continue,
        };
        queued.retain(|run| gone != Some(run.0));
    }
    queued
}

/// Whether the unit's run cannot start now: it must wait, or the sole device has no room for it (R-064, R-067).
fn is_held(core: &Core, project: &str, executor: &mut dyn Executor, unit: &str) -> bool {
    if executor.must_wait(unit) {
        return true;
    }
    let sole = executor.sole_device().and_then(|name| DeviceId::new(&name).ok());
    sole.is_some_and(|device| !has_room(core.events_after(0), project, unit, &device))
}

fn require_running(core: &Core, project: &str, unit: &str) -> Result<(), StartLineError> {
    if State::from_events(core.events_after(0)).status_in(project, unit) != Some(UnitStatus::Running) {
        return Err(StartLineError::NotRunning(unit.to_string()));
    }
    Ok(())
}

/// The executor's admission; a blank starting session is refused too.
#[allow(clippy::result_large_err, reason = "a refusal carries its journal event by value")]
fn admit(core: &Core, executor: &mut dyn Executor, unit: &str) -> Result<Option<String>, Rejected> {
    match executor.admit(unit, core.events_after(0)) {
        Ok(Some(by)) if by.trim().is_empty() => Err(Rejected {
            reason: "an active item needs the session that started it".into(),
            event: None,
        }),
        other => other,
    }
}

/// Records a start that was not admitted; a run that was already queued ends with no result.
fn refuse(
    core: &mut Core,
    project: &str,
    unit: &str,
    queued: Option<RunId>,
    Rejected { reason, event }: Rejected,
) -> Result<LineStart, StartLineError> {
    Ok(core.batch(|core| {
        if let Some(event) = event {
            let event = event.into_event(core.next_seq()?);
            core.append(event)?;
        }
        if let Some(run) = queued {
            record_run_finished(core, project, run, unit, None, RunOutcome::NoResult)?;
        }
        leave_stuck(core, project, unit, reason)
    })?)
}

/// Starts the queued and admitted run and records how it went.
fn launch(
    core: &mut Core,
    project: &str,
    executor: &mut dyn Executor,
    unit: &str,
    run: RunId,
    starter: Option<String>,
) -> Result<LineStart, StartLineError> {
    let target = executor.target(unit);
    match executor.start(unit) {
        Ok(ExecutorStart { session, device }) => {
            let own = session.started_by.as_deref().filter(|by| !by.trim().is_empty());
            let started_by = starter.as_deref().or(own).unwrap_or(&session.number);
            let id = run.0.to_string();
            core.batch(|core| {
                record_created_for(core, &session, project, unit)?;
                record_run_started(core, project, run, unit, &device)?;
                record_active_started(core, project, ActiveKind::Line, &id, Some(unit), started_by)
            })?;
            Ok(LineStart::Started(run))
        }
        Err(reason) => Ok(start_failed(core, project, unit, run, target, reason)?),
    }
}

/// Records a failed launch in one batch: a remote `target` gets its run returned, the run ends with no result, and
/// the unit is orphaned while its retries last, then stuck (R-064, R-015, R-099).
fn start_failed(
    core: &mut Core,
    project: &str,
    unit: &str,
    run: RunId,
    target: Option<String>,
    reason: String,
) -> Result<LineStart, MoveRecordError> {
    core.batch(|core| {
        let remote = target.as_deref().filter(|device| *device != "local");
        if let Some(id) = remote.and_then(|device| DeviceId::new(device).ok()) {
            let data = json!({"run": run.0, "cause": START_FAILED});
            core.record(device_event(kind::RUN_RETURNED, &id, data))?;
        }
        let data = json!({"reason": reason});
        let mut failed = draft_in(project, START_FAILED, Role::Program, Some(unit), data);
        failed.run = Some(run.0.to_string());
        failed.device = target;
        core.record(failed)?;
        record_run_finished(core, project, run, unit, None, RunOutcome::NoResult)?;
        let retries = device_loss_retries(core.events_after(0), project);
        if failures(core.events_after(0), project, unit) as u64 > retries {
            return leave_stuck(core, project, unit, reason);
        }
        let data = json!({"reason": "start failed"});
        core.record(draft_in(project, "unit_orphaned", Role::Program, Some(unit), data))?;
        Ok(LineStart::Failed(reason))
    })
}

/// The failed starts of the unit plus its runs returned because their device was lost.
pub fn failures(events: &[Recorded], project: &str, unit: &str) -> usize {
    let all = || events.iter().map(Recorded::event);
    let own = || all().filter(|e| e.project == project && e.unit.as_deref() == Some(unit));
    let queued = |run: u64| own().any(|e| e.kind == kind::RUN_QUEUED && e.run == Some(run.to_string()));
    let lost = |e: &&Event| {
        let field = |name| e.data.as_ref().and_then(|data| data.get(name));
        e.kind == kind::RUN_RETURNED
            && field("cause").and_then(|cause| cause.as_str()) == Some(DEVICE_LOST)
            && field("run").and_then(|run| run.as_u64()).is_some_and(queued)
    };
    own().filter(|e| e.kind == START_FAILED).count() + all().filter(lost).count()
}

/// Leaves the unit stuck and gives the failed start with its reason.
fn leave_stuck(core: &mut Core, project: &str, unit: &str, reason: String) -> Result<LineStart, MoveRecordError> {
    let proof = MoveProof {
        merged: false,
        full_run_green: false,
    };
    record_move_in(core, project, unit, UnitStatus::Stuck, Role::Program, &proof)?;
    Ok(LineStart::Failed(reason))
}

/// The run and device of the latest started run of the unit that has not finished since (R-091).
pub fn open_run(events: &[Recorded], project: &str, unit: &str) -> Option<(RunId, String)> {
    let mut finished = Vec::new();
    for event in events
        .iter()
        .rev()
        .map(Recorded::event)
        .filter(|e| e.project == project)
    {
        if event.kind == kind::RUN_FINISHED {
            finished.push(event.run.as_deref());
        } else if event.kind == kind::RUN_STARTED
            && event.unit.as_deref() == Some(unit)
            && !finished.contains(&event.run.as_deref())
        {
            let run = event.run.as_deref()?.parse().ok()?;
            return Some((RunId(run), event.device.clone()?));
        }
    }
    None
}

/// The latest queued run of the unit, if it has not been started, finished or cancelled since (R-065).
pub fn waiting_run(events: &[Recorded], project: &str, unit: &str) -> Option<RunId> {
    let mut gone = Vec::new();
    for event in events
        .iter()
        .rev()
        .map(Recorded::event)
        .filter(|e| e.project == project)
    {
        let run = || event.run.as_deref()?.parse::<u64>().ok();
        match event.kind.as_str() {
            kind::RUN_STARTED | kind::RUN_FINISHED => gone.extend(run()),
            "run_cancelled" => gone.extend(event.data.as_ref().and_then(|data| data.get("run")?.as_u64())),
            kind::RUN_QUEUED if event.unit.as_deref() == Some(unit) => {
                return run().filter(|run| !gone.contains(run)).map(RunId);
            }
            _ => {}
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::active::active_now;
    use crate::status::record_move_in;
    use crate::testdir::TestDir;
    use kapel_sessions::{Effort, Permissions, RoleVariant, SystemRef};

    type R = Result<(), Box<dyn std::error::Error>>;

    struct StandIn(Result<ExecutorStart, String>);

    impl Executor for StandIn {
        fn start(&mut self, _unit: &str) -> Result<ExecutorStart, String> {
            self.0.clone()
        }
    }

    fn started(started_by: Option<&str>) -> ExecutorStart {
        ExecutorStart {
            session: SessionRecord {
                number: "S-2".into(),
                device: "dev-a".into(),
                folder: "f".into(),
                role: Role::Executor,
                model: "m1".into(),
                effort: Effort::Low,
                permissions: Permissions::Default,
                system: SystemRef {
                    name: "sys".into(),
                    package_version: "1.2".into(),
                },
                variant: RoleVariant::Executor,
                resumes: None,
                started_by: started_by.map(str::to_string),
                connection: None,
            },
            device: "dev-a".into(),
        }
    }

    /// Answers the admission with `answer` and counts the launches.
    struct Admitting {
        answer: Result<Option<String>, Rejected>,
        launched: u32,
    }

    impl Executor for Admitting {
        fn admit(&mut self, _unit: &str, _events: &[Recorded]) -> Result<Option<String>, Rejected> {
            self.answer.clone()
        }

        fn start(&mut self, _unit: &str) -> Result<ExecutorStart, String> {
            self.launched += 1;
            Ok(started(Some("S-1")))
        }
    }

    type Ran = (TestDir, Core, LineStart, Vec<String>);

    /// Starts the line of a running unit; gives the result and the kinds the start recorded.
    fn run(name: &str, executor: &mut dyn Executor) -> Result<Ran, Box<dyn std::error::Error>> {
        let dir = TestDir::new("linestart", name)?;
        let mut core = Core::open(&dir.join("j.jsonl"))?;
        let proof = MoveProof {
            merged: false,
            full_run_green: false,
        };
        for to in [UnitStatus::InList, UnitStatus::Running] {
            record_move_in(&mut core, "p", "U-1", to, Role::Program, &proof).map_err(|e| format!("{e:?}"))?;
        }
        let before = core.events_after(0).len();
        let result = start_line(&mut core, "p", executor, "U-1").map_err(|e| format!("{e:?}"))?;
        let recorded = core.events_after(0).iter().skip(before);
        let kinds = recorded.map(|r| r.event().kind.clone()).collect();
        Ok((dir, core, result, kinds))
    }

    #[test]
    fn a_started_line_is_recorded_in_order_and_is_active() -> R {
        for (name, by, want) in [
            ("own", None, "S-2"),
            ("by", Some("S-1"), "S-1"),
            ("blank", Some(" "), "S-2"),
        ] {
            let (_dir, core, result, kinds) = run(name, &mut StandIn(Ok(started(by))))?;
            assert_eq!(result, LineStart::Started(RunId(1)));
            assert_eq!(
                kinds,
                ["run_queued", "session_created", "run_started", "active_started"]
            );
            let mut events = core.events_after(0).iter().map(Recorded::event);
            let run_started = events.find(|e| e.kind == kind::RUN_STARTED).ok_or("no run_started")?;
            assert_eq!(run_started.device.as_deref(), Some("dev-a"));
            let active = active_now(core.events_after(0));
            let line = active.first().ok_or("no active line")?;
            assert_eq!((line.kind, line.id.as_str()), (ActiveKind::Line, "1"));
            assert_eq!((line.unit.as_deref(), line.started_by.as_str()), (Some("U-1"), want));
        }
        Ok(())
    }

    /// Holds its runs back while `true`.
    struct Busy(bool);

    impl Executor for Busy {
        fn must_wait(&mut self, _unit: &str) -> bool {
            self.0
        }

        fn start(&mut self, _unit: &str) -> Result<ExecutorStart, String> {
            Ok(started(Some("S-1")))
        }
    }

    #[test]
    fn a_unit_with_a_queued_run_gets_no_second_one() -> R {
        let (_dir, mut core, first, _kinds) = run("twice", &mut Busy(true))?;
        let again = |core: &mut Core, held| start_line(core, "p", &mut Busy(held), "U-1").map_err(|e| format!("{e:?}"));
        let second = again(&mut core, true)?;
        assert_eq!(
            (first, second),
            (LineStart::Waiting(RunId(1)), LineStart::Waiting(RunId(1)))
        );
        let queued = |core: &Core| {
            let events = core.events_after(0).iter().map(Recorded::event);
            events.filter(|e| e.kind == kind::RUN_QUEUED).count()
        };
        assert_eq!(queued(&core), 1);
        assert_eq!(again(&mut core, false)?, LineStart::Started(RunId(1)));
        assert_eq!(queued(&core), 1);
        record_run_finished(&mut core, "p", RunId(1), "U-1", Some("dev-a"), RunOutcome::NoResult)?;
        assert_eq!(again(&mut core, true)?, LineStart::Waiting(RunId(2)));
        assert_eq!(queued(&core), 2);
        Ok(())
    }

    #[test]
    fn a_waiting_run_is_only_queued_and_later_started_under_its_number() -> R {
        let (_dir, mut core, result, kinds) = run("waiting", &mut Busy(true))?;
        assert_eq!(result, LineStart::Waiting(RunId(1)));
        assert_eq!(kinds, ["run_queued"]);
        let status = State::from_events(core.events_after(0)).status_in("p", "U-1");
        assert_eq!(status, Some(UnitStatus::Running));
        let before = core.events_after(0).len();
        let still = start_waiting(&mut core, "p", &mut Busy(true), "U-1", RunId(1)).map_err(|e| format!("{e:?}"))?;
        assert_eq!(
            (still, core.events_after(0).len()),
            (LineStart::Waiting(RunId(1)), before)
        );
        let later = start_waiting(&mut core, "p", &mut Busy(false), "U-1", RunId(1)).map_err(|e| format!("{e:?}"))?;
        assert_eq!(later, LineStart::Started(RunId(1)));
        assert_eq!(
            open_run(core.events_after(0), "p", "U-1"),
            Some((RunId(1), "dev-a".into()))
        );
        Ok(())
    }

    #[test]
    fn a_waiting_unit_keeps_its_one_queued_run_when_it_is_started_again() -> R {
        let (_dir, mut core, _result, _kinds) = run("again", &mut Busy(true))?;
        let before = core.events_after(0).len();
        let again = start_line(&mut core, "p", &mut Busy(true), "U-1").map_err(|e| format!("{e:?}"))?;
        assert_eq!(
            (again, core.events_after(0).len()),
            (LineStart::Waiting(RunId(1)), before)
        );
        let free = start_line(&mut core, "p", &mut Busy(false), "U-1").map_err(|e| format!("{e:?}"))?;
        assert_eq!(free, LineStart::Started(RunId(1)));
        let recorded = core.events_after(0).iter().skip(before);
        let kinds: Vec<_> = recorded.map(|r| r.event().kind.as_str()).collect();
        assert_eq!(kinds, ["session_created", "run_started", "active_started"]);
        Ok(())
    }

    #[test]
    fn a_run_that_is_not_queued_for_the_unit_is_not_started() -> R {
        let mut executor = Admitting {
            answer: Ok(Some("S-9".into())),
            launched: 0,
        };
        let (_dir, mut core, _result, _kinds) = run("unqueued", &mut executor)?;
        let needs = Requirements::default();
        // Run 1 is started; 2 is another unit's, 3 another project's, 4 finished, 5 cancelled, 6 unknown.
        for (project, id, unit) in [("p", 2, "U-2"), ("q", 3, "U-1"), ("p", 4, "U-1"), ("p", 5, "U-1")] {
            record_run_queued_with(&mut core, project, RunId(id), unit, RunKind::Short, &needs)?;
        }
        record_run_finished(&mut core, "p", RunId(4), "U-1", None, RunOutcome::NoResult)?;
        let cancelled = json!({"run": 5});
        core.record(draft_in("p", "run_cancelled", Role::Program, Some("U-1"), cancelled))?;
        let before = core.events_after(0).len();
        for id in 1..=6 {
            let refused = start_waiting(&mut core, "p", &mut executor, "U-1", RunId(id));
            assert_eq!(refused.map_err(|e| format!("{e:?}"))?, LineStart::Waiting(RunId(id)));
        }
        assert_eq!((executor.launched, core.events_after(0).len()), (1, before));
        Ok(())
    }

    /// Its runs can only go to `dev-a`.
    struct Sole;

    impl Executor for Sole {
        fn sole_device(&self) -> Option<String> {
            Some("dev-a".into())
        }

        fn start(&mut self, _unit: &str) -> Result<ExecutorStart, String> {
            Ok(started(Some("S-1")))
        }
    }

    #[test]
    fn a_unit_returned_from_the_sole_device_waits_until_the_device_is_confirmed() -> R {
        let (_dir, mut core, _result, _kinds) = run("returned", &mut Sole)?;
        let device = DeviceId::new("dev-a").map_err(|e| format!("{e:?}"))?;
        let lost = json!({"run": 1, "cause": DEVICE_LOST});
        core.record(device_event(kind::RUN_RETURNED, &device, lost))?;
        let before = core.events_after(0).len();
        let queued = start_line(&mut core, "p", &mut Sole, "U-1").map_err(|e| format!("{e:?}"))?;
        assert_eq!(queued, LineStart::Waiting(RunId(2)));
        let still = start_waiting(&mut core, "p", &mut Sole, "U-1", RunId(2)).map_err(|e| format!("{e:?}"))?;
        assert_eq!(still, LineStart::Waiting(RunId(2)));
        let recorded = core.events_after(0).iter().skip(before);
        let kinds: Vec<_> = recorded.map(|r| r.event().kind.as_str()).collect();
        assert_eq!(kinds, ["run_queued"]);
        core.record(device_event("device_confirmed", &device, json!({})))?;
        let later = start_waiting(&mut core, "p", &mut Sole, "U-1", RunId(2)).map_err(|e| format!("{e:?}"))?;
        assert_eq!(later, LineStart::Started(RunId(2)));
        Ok(())
    }

    #[test]
    fn the_next_run_waits_while_the_one_place_of_the_sole_device_is_taken() -> R {
        let (_dir, mut core, _result, _kinds) = run("places", &mut Sole)?;
        let device = DeviceId::new("dev-a").map_err(|e| format!("{e:?}"))?;
        core.record(device_event("device_added", &device, json!({"cores": 1})))?;
        let proof = MoveProof {
            merged: false,
            full_run_green: false,
        };
        for to in [UnitStatus::InList, UnitStatus::Running] {
            record_move_in(&mut core, "p", "U-2", to, Role::Program, &proof).map_err(|e| format!("{e:?}"))?;
        }
        let next = start_line(&mut core, "p", &mut Sole, "U-2").map_err(|e| format!("{e:?}"))?;
        assert_eq!(next, LineStart::Waiting(RunId(2)));
        record_run_finished(&mut core, "p", RunId(1), "U-1", Some("dev-a"), RunOutcome::Green)?;
        let later = start_waiting(&mut core, "p", &mut Sole, "U-2", RunId(2)).map_err(|e| format!("{e:?}"))?;
        assert_eq!(later, LineStart::Started(RunId(2)));
        Ok(())
    }

    #[test]
    fn a_unit_that_is_not_running_is_refused_before_anything_happens() -> R {
        struct Counting(u32);
        impl Executor for Counting {
            fn start(&mut self, _unit: &str) -> Result<ExecutorStart, String> {
                self.0 += 1;
                Err("called".into())
            }
        }
        let listed: &[UnitStatus] = &[UnitStatus::InList];
        let stuck: &[UnitStatus] = &[UnitStatus::InList, UnitStatus::Running, UnitStatus::Stuck];
        for (name, moves) in [("listed", listed), ("stuck", stuck)] {
            let dir = TestDir::new("linestart", name)?;
            let mut core = Core::open(&dir.join("j.jsonl"))?;
            let proof = MoveProof {
                merged: false,
                full_run_green: false,
            };
            for to in moves {
                record_move_in(&mut core, "p", "U-1", *to, Role::Program, &proof).map_err(|e| format!("{e:?}"))?;
            }
            let before = core.events_after(0).len();
            let mut executor = Counting(0);
            let result = start_line(&mut core, "p", &mut executor, "U-1");
            assert!(matches!(result, Err(StartLineError::NotRunning(u)) if u == "U-1"));
            assert_eq!((executor.0, core.events_after(0).len()), (0, before));
        }
        Ok(())
    }

    /// Every launch fails; the start is aimed at the given device.
    struct Aimed(&'static str);

    impl Executor for Aimed {
        fn target(&self, _unit: &str) -> Option<String> {
            Some(self.0.into())
        }

        fn start(&mut self, _unit: &str) -> Result<ExecutorStart, String> {
            Err("no launch".into())
        }
    }

    #[test]
    fn a_failed_start_orphans_the_unit_until_its_retries_are_used_up() -> R {
        let (_dir, mut core, result, kinds) = run("fail", &mut Aimed("dev-a"))?;
        assert_eq!(result, LineStart::Failed("no launch".into()));
        let want = [
            "run_queued",
            "run_returned",
            "start_failed",
            "run_finished",
            "unit_orphaned",
        ];
        assert_eq!(kinds, want);
        let status = |core: &Core| State::from_events(core.events_after(0)).status_in("p", "U-1");
        assert_eq!(status(&core), Some(UnitStatus::Running));
        let of_kind = |core: &Core, kind: &str| {
            let mut events = core.events_after(0).iter().map(Recorded::event);
            events.find(|e| e.kind == kind).cloned().ok_or("no event")
        };
        let returned = of_kind(&core, "run_returned")?;
        assert_eq!(returned.device.as_deref(), Some("dev-a"));
        assert_eq!(returned.data, Some(json!({"run": 1, "cause": "start_failed"})));
        let failed = of_kind(&core, "start_failed")?;
        assert_eq!(
            (failed.run.as_deref(), failed.device.as_deref()),
            (Some("1"), Some("dev-a"))
        );
        assert_eq!(failed.data, Some(json!({"reason": "no launch"})));
        assert_eq!(of_kind(&core, "run_finished")?.outcome, Some(RunOutcome::NoResult));
        // A run of the unit lost with its device counts too: the next failure is the last retry's end.
        let lost = json!({"run": 1, "cause": DEVICE_LOST});
        core.record(device_event(
            kind::RUN_RETURNED,
            &DeviceId::new("dev-a").map_err(|e| format!("{e:?}"))?,
            lost,
        ))?;
        let before = core.events_after(0).len();
        start_line(&mut core, "p", &mut Aimed("local"), "U-1").map_err(|e| format!("{e:?}"))?;
        let recorded = core.events_after(0).iter().skip(before);
        let kinds: Vec<_> = recorded.map(|r| r.event().kind.as_str()).collect();
        let stuck = kapel_journal::state::STATUS_KIND;
        assert_eq!(kinds, ["run_queued", "start_failed", "run_finished", stuck]);
        assert_eq!(status(&core), Some(UnitStatus::Stuck));
        Ok(())
    }

    #[test]
    fn a_refused_admission_launches_nothing_records_its_event_and_leaves_the_unit_stuck() -> R {
        let event = NewEvent {
            kind: "start_rejected".into(),
            project: "p".into(),
            who: kapel_journal::Who {
                role: Role::Program,
                session: None,
                env: None,
                model: None,
            },
            device: "dev-a".into(),
            package_version: None,
            data: serde_json::json!({}),
        };
        let refusal = Rejected {
            reason: "not admitted".into(),
            event: Some(event),
        };
        let blank = "an active item needs the session that started it";
        let stuck = kapel_journal::state::STATUS_KIND;
        for (name, answer, reason, want) in [
            ("refused", Err(refusal), "not admitted", vec!["start_rejected", stuck]),
            ("empty", Ok(Some(String::new())), blank, vec![stuck]),
            ("spaces", Ok(Some(" \t".into())), blank, vec![stuck]),
        ] {
            let mut executor = Admitting { answer, launched: 0 };
            let (_dir, core, result, kinds) = run(name, &mut executor)?;
            assert_eq!(result, LineStart::Failed(reason.into()));
            assert_eq!(
                (executor.launched, kinds),
                (0, want.iter().map(ToString::to_string).collect())
            );
            let status = State::from_events(core.events_after(0)).status_in("p", "U-1");
            assert_eq!(status, Some(UnitStatus::Stuck));
        }
        Ok(())
    }

    #[test]
    fn the_admitted_starter_is_the_starter_of_the_line() -> R {
        let mut executor = Admitting {
            answer: Ok(Some("S-9".into())),
            launched: 0,
        };
        let (_dir, core, result, _kinds) = run("admitted", &mut executor)?;
        assert_eq!((result, executor.launched), (LineStart::Started(RunId(1)), 1));
        let active = active_now(core.events_after(0));
        assert_eq!(active.first().map(|a| a.started_by.as_str()), Some("S-9"));
        Ok(())
    }
}
