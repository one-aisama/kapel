//! Build loop: one step answers give-out and line start, gate and review result, rework, merge outcome, full run (R-091).

use crate::base::draft_in;
use crate::batchstart::review_waiting;
use crate::counter::{on_merge_failed, record_counter};
use crate::counteract::{counteract, hold_at_limit};
use crate::gated::{diff_red, end_run, gated, no_hand_in, unclear};
use crate::gatepath::{GateInput, GatePathError};
use crate::gateresult::settle_at_gate;
use crate::giveout::GiveOutError;
use crate::handin::accept_hand_in;
use crate::idleunits::idle_units;
use crate::inbox::waiting_from_events;
use crate::linestart::{Executor, LineStart, StartLineError, open_run, start_line};
use crate::mergeapply::{apply_merge, finish_and_give_out};
use crate::pick::{LoopContext, enlist, give_out_ready, record_system, statuses};
use crate::projectlife::{ProjectLifeError, leave_merge_queue};
use crate::runevents::{record_codemap_built, record_merge_finished};
use crate::settingslog::{SettingsLogError, settings_from_events};
use crate::silence::last_movement;
use crate::status::{MoveRecordError, record_move_in};
use crate::subcenterstart::start_subcenter_step;
use crate::systemgate::SystemLogError;
use crate::unitcounter::unit_counter;
use crate::usageguard::check_usage;
use crate::weakreview::start_weakening_review;
use kapel_core::core::{Core, CoreError};
use kapel_device::card::Os;
use kapel_gate::mark::{Fingerprint, GateMark};
use kapel_gate::review::Verdict;
use kapel_gate::steps::{Gate, StepResult};
use kapel_journal::{Recorded, State};
use kapel_merge::queue::{Admitted, Failed};
use kapel_metrics::kind;
use kapel_model::{Role, RunOutcome, UnitStatus};
use kapel_plan::{MoveProof, Refusal, RefusalKind, UsageReading};
use kapel_project::archiveeffects::gives_out;
use kapel_runs::run::RunId;
use serde_json::json;
use std::collections::HashMap;
use std::path::PathBuf;

/// What the center asks for when it starts a sub-center (R-016).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SubcenterAsk {
    pub items: Vec<String>,
    pub areas: Vec<String>,
    pub worktree_roots: Vec<PathBuf>,
    pub line_cap: u32,
}

/// What the loop is told; each signal is answered by one step.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Signal {
    Next,
    /// The executor's run of a unit ended with this gate result and review verdict for `tip`.
    Worked {
        unit: String,
        mark: GateMark,
        verdict: Verdict,
        tip: Fingerprint,
    },
    /// The gate of one system ended for `commit` of a unit, reviewed with this verdict (R-133).
    Gated {
        unit: String,
        repo: PathBuf,
        base: String,
        commit: String,
        env_version: String,
        system: Os,
        gate: Gate,
        verdict: Verdict,
    },
    /// The diff checks of `commit` of a unit were red: the attempt ends with no review (R-050).
    DiffRed {
        unit: String,
        steps: Vec<StepResult>,
        commit: String,
        env_version: String,
    },
    /// The executor's session hands in `commit` as the result of `unit` (R-015).
    HandedIn {
        session: String,
        unit: String,
        commit: String,
    },
    /// The executor's turn of a unit ended with no commit handed in (R-015).
    NoHandIn {
        unit: String,
    },
    /// The owner's view is unclear to the run of a unit: the unit waits and the center is to ask (R-019).
    Unclear {
        unit: String,
        question: String,
    },
    /// The center decided that a running unit with no open run gets another run.
    Rework {
        unit: String,
    },
    /// The admitted units were merged; `codemap_built`: the caller's program rebuilt the code map for this merge.
    Merged {
        admitted: Admitted,
        codemap_built: bool,
    },
    /// The merge check of a queued unit was red: the unit goes back to rework.
    MergeFailed(Failed),
    /// The full run after the merge of a unit ended: a green one finishes the unit and starts its dependents.
    FullRun {
        unit: String,
        green: bool,
    },
    /// The center asks for a sub-center with its own scope (R-016).
    StartSubcenter(SubcenterAsk),
    /// A change of `unit` at `commit` weakens tests: a separate reviewer judges the findings (R-054).
    WeakeningReview {
        unit: String,
        commit: String,
        findings: Vec<String>,
    },
}

/// One thing a step did.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum StepOutcome {
    Started {
        unit: String,
        run: RunId,
    },
    StartFailed {
        unit: String,
        reason: String,
    },
    /// No device can take the unit's run yet: it waits in the run list (R-068).
    Waiting {
        unit: String,
        run: RunId,
    },
    Refused {
        unit: String,
        refusals: Vec<Refusal>,
    },
    /// A unit is ready, but this new project gets none before a ready skeleton (R-110).
    AwaitingSkeleton {
        project: String,
    },
    /// A handed-in result is accepted.
    HandedIn {
        unit: String,
        commit: String,
    },
    /// A handed-in result is not accepted; the journal has the refusal (R-015).
    ResultRefused {
        unit: String,
        reason: String,
    },
    /// A reviewer started on an accepted result (R-057).
    ReviewStarted {
        unit: String,
        session: String,
    },
    /// No reviewer started on an accepted result.
    ReviewRejected {
        unit: String,
        reason: String,
    },
    /// A sub-center started and its scope is in the journal (R-016).
    SubcenterStarted {
        session: String,
    },
    /// No sub-center started (R-016).
    SubcenterRejected {
        reason: String,
    },
    Queued {
        unit: String,
    },
    Merged {
        unit: String,
    },
    Done {
        unit: String,
    },
    /// A failed gate, review, merge or full run: a decision event for the center.
    NeedsCenter {
        unit: String,
    },
    Idle,
}

/// Why a step could not be finished.
#[derive(Debug)]
pub enum LoopError {
    Move(MoveRecordError),
    Core(CoreError),
    /// The unit is not running, or its open run does not fit the signal: `Worked`, `Gated`, `DiffRed`, `NoHandIn` and `Unclear` need one, `Rework` none.
    NotRunning(String),
    /// The question of an unclear view of this unit is blank.
    BlankQuestion(String),
    /// A red diff signal of this unit with no step other than green.
    NoFailedStep(String),
    /// An admitted or removed unit is not in the merge queue.
    NotQueued(String),
    /// The unit of a full run is not merged.
    NotMerged(String),
    /// A hand-in from a session that this project did not give a unit.
    UnknownSession(String),
    /// The project is archived: a signal that would start a session records nothing (R-134).
    ProjectArchived(String),
    SystemLog(SystemLogError),
    /// The journaled settings of the unit counter were not rebuilt.
    Settings(SettingsLogError),
    GatePath(GatePathError),
    /// A unit of an archived project did not leave the merge queue (R-134).
    ProjectLife(ProjectLifeError),
}

impl From<ProjectLifeError> for LoopError {
    fn from(e: ProjectLifeError) -> Self {
        Self::ProjectLife(e)
    }
}

impl From<SystemLogError> for LoopError {
    fn from(e: SystemLogError) -> Self {
        Self::SystemLog(e)
    }
}

impl From<SettingsLogError> for LoopError {
    fn from(e: SettingsLogError) -> Self {
        Self::Settings(e)
    }
}

impl From<GatePathError> for LoopError {
    fn from(e: GatePathError) -> Self {
        Self::GatePath(e)
    }
}

impl From<MoveRecordError> for LoopError {
    fn from(e: MoveRecordError) -> Self {
        Self::Move(e)
    }
}

impl From<StartLineError> for LoopError {
    fn from(e: StartLineError) -> Self {
        match e {
            StartLineError::NotRunning(unit) => Self::NotRunning(unit),
            StartLineError::Record(e) => Self::Move(e),
        }
    }
}

impl From<CoreError> for LoopError {
    fn from(e: CoreError) -> Self {
        Self::Core(e)
    }
}

/// Answers one signal of the build loop; a step with nothing to report is `Idle` (R-091).
pub fn step(
    core: &mut Core,
    ctx: &LoopContext,
    executor: &mut dyn Executor,
    reading: UsageReading,
    signal: Signal,
) -> Result<Vec<StepOutcome>, LoopError> {
    let mut outcomes = review_waiting(core, ctx.plan, ctx.project, executor)?;
    // Only a `Next` looks for idle units: any other signal may be the movement of one.
    if matches!(signal, Signal::Next) {
        core.batch(|core| stick_idle(core, ctx.project, ctx.now_ms))?;
    }
    match signal {
        Signal::Next => {
            let picked = core.batch(|core| give_out_ready(core, ctx, reading))?;
            if picked.awaiting_skeleton {
                let project = ctx.project.to_string();
                outcomes.push(StepOutcome::AwaitingSkeleton { project });
            }
            let refused = picked.refused.into_iter();
            outcomes.extend(refused.map(|(unit, refusals)| StepOutcome::Refused { unit, refusals }));
            if let Some(unit) = picked.unit {
                outcomes.push(start(core, ctx.project, executor, unit)?);
            }
        }
        Signal::Worked {
            unit,
            mark,
            verdict,
            tip,
        } => outcomes.push(core.batch(|core| {
            let settled = worked(core, ctx.project, unit, &mark, &verdict, &tip)?;
            keep_out_of_queue(core, ctx.project, settled)
        })?),
        Signal::Gated {
            unit,
            repo,
            base,
            commit,
            env_version,
            system,
            gate,
            verdict,
        } => {
            let asked = kapel_plan::asked_requirements(ctx.plan, &unit);
            let input = GateInput {
                parents: asked.ids,
                own: asked.own,
                project: ctx.project,
                unit: &unit,
                repo: &repo,
                base: &base,
                commit: &commit,
                env_version: &env_version,
            };
            outcomes.push(core.batch(|core| {
                let settled = gated(core, ctx, &input, system, &gate, &verdict)?;
                keep_out_of_queue(core, ctx.project, settled)
            })?);
        }
        Signal::DiffRed {
            unit,
            steps,
            commit,
            env_version,
        } => {
            let tip = Fingerprint::of(&commit, &env_version);
            outcomes.push(core.batch(|core| diff_red(core, ctx.project, unit, steps, tip))?);
        }
        Signal::HandedIn { session, unit, commit } => {
            outcomes.extend(accept_hand_in(core, ctx, executor, &session, unit, commit)?);
        }
        Signal::NoHandIn { unit } => outcomes.push(core.batch(|core| no_hand_in(core, ctx.project, unit))?),
        Signal::Unclear { unit, question } => {
            outcomes.push(core.batch(|core| unclear(core, ctx.project, unit, &question))?);
        }
        Signal::Rework { unit } => {
            refuse_archived(core, ctx.project)?;
            let events = core.events_after(0);
            if !is_running(events, ctx.project, &unit) || open_run(events, ctx.project, &unit).is_some() {
                return Err(LoopError::NotRunning(unit));
            }
            let reason = format!("Usage reached the stop threshold: unit {unit} gets no new run.");
            let stop = core.batch(|core| {
                let stop = check_usage(core, reading, ctx.settings, ctx.running_subcenters)?;
                if stop.refuse_give_out {
                    // The journal must tell this refusal from a rework on its way (R-064).
                    let data = json!({"reason": reason});
                    core.record(draft_in(
                        ctx.project,
                        "rework_refused",
                        Role::Program,
                        Some(&unit),
                        data,
                    ))?;
                }
                Ok::<_, CoreError>(stop)
            })?;
            outcomes.push(if stop.refuse_give_out {
                let refusal = Refusal {
                    kind: RefusalKind::UsageThreshold,
                    reason,
                };
                StepOutcome::Refused {
                    unit,
                    refusals: vec![refusal],
                }
            } else {
                start(core, ctx.project, executor, unit)?
            });
        }
        Signal::Merged {
            admitted,
            codemap_built,
        } => outcomes.extend(core.batch(|core| merge(core, ctx.project, &admitted, codemap_built))?),
        Signal::MergeFailed(failed) => outcomes.push(core.batch(|core| merge_failed(core, ctx, &failed))?),
        Signal::FullRun { unit, green } => {
            outcomes.extend(full_run(core, ctx, executor, reading, unit, green)?);
        }
        Signal::StartSubcenter(ask) => {
            refuse_archived(core, ctx.project)?;
            outcomes.extend(start_subcenter_step(core, ctx.project, executor, &ask)?);
        }
        Signal::WeakeningReview { unit, commit, findings } => {
            outcomes.push(start_weakening_review(
                core,
                ctx.project,
                executor,
                unit,
                commit,
                &findings,
            )?);
        }
    }
    if outcomes.is_empty() {
        outcomes.push(StepOutcome::Idle);
    }
    Ok(outcomes)
}

/// Moves each running unit idle at `now` (ms) to Stuck, the facts for the analysis journaled first (R-119).
/// A unit that waits by design is left: one with no open run, one whose hand-in waits for its review or gate,
/// and one the owner is asked about.
pub fn stick_idle(core: &mut Core, project: &str, now: u64) -> Result<(), LoopError> {
    let events = core.events_after(0);
    let minutes = settings_from_events(events, project)?
        .get("no_movement_minutes")
        .unwrap_or(60);
    let mut known: Vec<_> = statuses(core, project).into_iter().collect();
    known.sort_by(|a, b| a.0.cmp(&b.0));
    let asked = waiting_from_events(events);
    for id in idle_units(events, project, &known, now, minutes) {
        let events = core.events_after(0);
        let of_unit = || {
            let own = events.iter().map(Recorded::event).rev();
            own.filter(|e| e.project == project && e.unit.as_deref() == Some(&id))
        };
        let handed_in = of_unit()
            .find(|e| e.kind == "result_handed_in" || e.kind == kind::RUN_STARTED)
            .is_some_and(|e| e.kind == "result_handed_in");
        let owner = asked
            .iter()
            .any(|i| i.project == project && i.waits_unit.as_deref() == Some(&id));
        if handed_in || owner || !is_running(events, project, &id) || open_run(events, project, &id).is_none() {
            continue;
        }
        let counter = unit_counter(events, project, &id)?.counter;
        let last: Vec<_> = of_unit().take(5).map(|e| e.kind.clone()).collect();
        let idle = last_movement(events, project, &id).map_or(0, |at| now.saturating_sub(at) / 60_000);
        let steps = counter.since_cut.concat();
        let facts =
            json!({"failures": counter.failures, "failed_steps": steps, "last_events": last, "minutes_idle": idle});
        core.record(draft_in(project, "stuck_facts", Role::Program, Some(&id), facts))?;
        end_run(core, project, &id, RunOutcome::NoResult, UnitStatus::Stuck)?;
        let reason = json!({"reason": "no_movement_time"});
        core.record(draft_in(project, "unit_stuck", Role::Program, Some(&id), reason))?;
        hold_at_limit(core, project, &id, "no_movement_time")?;
    }
    Ok(())
}

/// Refuses a signal that would start a session in an archived project (R-134).
pub(crate) fn refuse_archived(core: &Core, project: &str) -> Result<(), LoopError> {
    if gives_out(project, core.events_after(0)) {
        Ok(())
    } else {
        Err(LoopError::ProjectArchived(project.to_string()))
    }
}

pub(crate) fn is_running(events: &[Recorded], project: &str, unit: &str) -> bool {
    State::from_events(events).status_in(project, unit) == Some(UnitStatus::Running)
}

fn is_queued(events: &[Recorded], project: &str, unit: &str) -> bool {
    State::from_events(events).status_in(project, unit) == Some(UnitStatus::InMergeQueue)
}

/// Ends the open run of a running unit and settles its gate result and review verdict.
fn worked(
    core: &mut Core,
    project: &str,
    unit: String,
    mark: &GateMark,
    verdict: &Verdict,
    tip: &Fingerprint,
) -> Result<StepOutcome, LoopError> {
    end_run(core, project, &unit, mark.outcome(), UnitStatus::AtGate)?;
    let settled = settle_at_gate(core, project, &unit, mark, verdict, tip)?;
    Ok(if settled == UnitStatus::InMergeQueue {
        StepOutcome::Queued { unit }
    } else {
        StepOutcome::NeedsCenter { unit }
    })
}

/// A going run may finish while its project is archived: a unit it queued leaves the merge queue at once and goes
/// to the center (R-134). The caller batches this with the settling (R-099).
fn keep_out_of_queue(core: &mut Core, project: &str, settled: StepOutcome) -> Result<StepOutcome, LoopError> {
    match settled {
        StepOutcome::Queued { unit } if !gives_out(project, core.events_after(0)) => {
            leave_merge_queue(core, project, &unit)?;
            Ok(StepOutcome::NeedsCenter { unit })
        }
        other => Ok(other),
    }
}

/// Records the failed merge of a queued unit and makes it running, so that it can be reworked.
fn merge_failed(core: &mut Core, ctx: &LoopContext, failed: &Failed) -> Result<StepOutcome, LoopError> {
    let project = ctx.project;
    let unit = failed.removed.unit.clone();
    if !is_queued(core.events_after(0), project, &unit) {
        return Err(LoopError::NotQueued(unit));
    }
    let action = on_merge_failed(core, project, failed, &starters(core.events_after(0), project))?;
    record_counter(core, project, &unit, &action)?;
    if is_queued(core.events_after(0), project, &unit) {
        let proof = MoveProof {
            merged: false,
            full_run_green: false,
        };
        record_move_in(core, project, &unit, UnitStatus::Running, Role::Program, &proof)?;
    }
    counteract(core, project, &unit)?;
    Ok(StepOutcome::NeedsCenter { unit })
}

/// Applies a green merge of queued units and records what the metrics read.
fn merge(
    core: &mut Core,
    project: &str,
    admitted: &Admitted,
    codemap_built: bool,
) -> Result<Vec<StepOutcome>, LoopError> {
    let state = State::from_events(core.events_after(0));
    let mut entries = admitted.merged.iter();
    if let Some(entry) = entries.find(|e| state.status_in(project, &e.unit) != Some(UnitStatus::InMergeQueue)) {
        return Err(LoopError::NotQueued(entry.unit.clone()));
    }
    apply_merge(core, project, admitted, &starters(core.events_after(0), project))?;
    for entry in &admitted.merged {
        record_merge_finished(core, project, &entry.unit)?;
    }
    if codemap_built && !admitted.merged.is_empty() {
        record_codemap_built(core, project)?;
    }
    let units = admitted.merged.iter().map(|e| e.unit.clone());
    Ok(units.map(|unit| StepOutcome::Merged { unit }).collect())
}

/// Answers the full run of a merged unit: green finishes it and starts every unit it gives out. The Done move and
/// the give-outs are one batch before the first line start (R-099). An error of a give-out (other than a refusal) or
/// of a line start does not stop the other starts; after all of them the first error in give-out order is returned.
/// In an archived project the unit is only finished and nothing is given out (R-134).
fn full_run(
    core: &mut Core,
    ctx: &LoopContext,
    executor: &mut dyn Executor,
    reading: UsageReading,
    unit: String,
    green: bool,
) -> Result<Vec<StepOutcome>, LoopError> {
    let results = core.batch(|core| {
        if State::from_events(core.events_after(0)).status_in(ctx.project, &unit) != Some(UnitStatus::Merged) {
            return Err(LoopError::NotMerged(unit.clone()));
        }
        if !green {
            return Ok(None);
        }
        enlist(core, ctx.project, ctx.plan)?;
        if !gives_out(ctx.project, core.events_after(0)) {
            let proof = MoveProof {
                merged: true,
                full_run_green: green,
            };
            record_move_in(core, ctx.project, &unit, UnitStatus::Done, Role::Program, &proof)?;
            return Ok(Some(Vec::new()));
        }
        let results = finish_and_give_out(
            core,
            ctx.project,
            ctx.plan,
            &unit,
            green,
            ctx.inputs,
            reading,
            ctx.settings,
            ctx.running_subcenters,
        )?;
        for (id, _) in results.iter().filter(|(_, result)| result.is_ok()) {
            record_system(core, ctx.project, id)?;
        }
        Ok(Some(results))
    })?;
    let Some(results) = results else {
        return Ok(vec![StepOutcome::NeedsCenter { unit }]);
    };
    let mut outcomes = vec![StepOutcome::Done { unit }];
    let mut failure = None;
    for (unit, result) in results {
        match result {
            Ok(()) => match start(core, ctx.project, executor, unit) {
                Ok(outcome) => outcomes.push(outcome),
                Err(e) => failure = failure.or(Some(e.into())),
            },
            Err(GiveOutError::Refused(refusals)) => outcomes.push(StepOutcome::Refused { unit, refusals }),
            Err(GiveOutError::Move(e)) => failure = failure.or(Some(LoopError::Move(e))),
            Err(GiveOutError::Core(e)) => failure = failure.or(Some(LoopError::Core(e))),
        }
    }
    match failure {
        Some(e) => Err(e),
        None => Ok(outcomes),
    }
}

/// The session that started each unit, from `active_started`; the latest wins.
fn starters(events: &[Recorded], project: &str) -> HashMap<String, String> {
    let started = events.iter().map(Recorded::event);
    started
        .filter(|e| e.kind == "active_started" && e.project == project)
        .filter_map(|e| {
            let by = e.data.as_ref()?.get("started_by")?.as_str()?;
            Some((e.unit.clone()?, by.to_string()))
        })
        .collect()
}

/// Starts the line of a running unit and tells how it went.
fn start(
    core: &mut Core,
    project: &str,
    executor: &mut dyn Executor,
    unit: String,
) -> Result<StepOutcome, StartLineError> {
    Ok(match start_line(core, project, executor, &unit)? {
        LineStart::Started(run) => StepOutcome::Started { unit, run },
        LineStart::Failed(reason) => StepOutcome::StartFailed { unit, reason },
        LineStart::Waiting(run) => StepOutcome::Waiting { unit, run },
    })
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use crate::active::active_now;
    use crate::centercase::{Case, CaseKind};
    use crate::centerfacts::case_prompt;
    use crate::giveout::GiveOutInputs;
    use crate::inbox::record_item;
    use crate::linestart::{ExecutorStart, Rejected};
    use crate::runevents::record_run_finished;
    use crate::settingslog::change_setting;
    use crate::status::status_event_in;
    use crate::testdir::TestDir;
    use crate::unitdiff::tests::{commit, repository};
    use kapel_env::class::{Class, Element, ElementKind, Topic};
    use kapel_env::package::{Package, Version};
    use kapel_gate::review::ReviewerFacts;
    use kapel_gate::steps::{Gate, StepResult};
    use kapel_journal::Who;
    use kapel_merge::queue::Entry;
    use kapel_metrics::settings::Settings;
    use kapel_plan::{PlanFile, RefusalKind, parse_plan};
    use kapel_project::archive::{archive_project, return_project};
    use kapel_project::card::{ProjectKind, register};
    use kapel_project::projectsystem::switch_system;
    use kapel_project::registry::registration_event;
    use kapel_project::systemuse::system_of_unit;
    use kapel_sessions::{Effort, Permissions, RoleVariant, SessionRecord, SystemRef};
    use kapel_system::record::Author;
    use kapel_system::store::SystemStore;
    use kapel_system::system::System;
    use kapel_word::{InboxItem, InboxKind};
    use serde_json::json;

    pub(crate) const PLAN: &str = r#"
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

    /// Fails with the given reason; without one it starts an executor session.
    pub(crate) struct StandIn(pub(crate) Option<&'static str>);

    impl Executor for StandIn {
        fn start(&mut self, _unit: &str) -> Result<ExecutorStart, String> {
            if let Some(reason) = self.0 {
                return Err(reason.into());
            }
            let session = SessionRecord {
                number: "S-1".into(),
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
                started_by: Some("S-0".into()),
                connection: None,
            };
            Ok(ExecutorStart {
                session,
                device: "dev-a".into(),
            })
        }
    }

    #[test]
    fn a_unit_idle_over_the_threshold_is_stuck_with_facts_for_the_center() -> Result<(), Box<dyn std::error::Error>> {
        for (minutes, before, idle) in [
            (29, "", false),
            (31, "", true),
            (31, "handed_in", false),
            (31, "asked", false),
            (31, "no_run", false),
        ] {
            let dir = TestDir::new("buildloop", &format!("idle{minutes}{before}"))?;
            let mut core = Core::open(&dir.join("j.jsonl"))?;
            let plan = parse_plan(PLAN).map_err(|e| format!("{e:?}"))?;
            let inputs = GiveOutInputs {
                base_tip: Some("abc".into()),
                env_version_checked: true,
                known_requirements: vec!["R-1".into()],
            };
            let ctx = LoopContext {
                plan: &plan,
                project: "demo",
                inputs: &inputs,
                settings: &Settings::default(),
                running_subcenters: &[],
                now_ms: 0,
            };
            let reading = UsageReading { percent: 10 };
            step(&mut core, &ctx, &mut StandIn(None), reading, Signal::Next).map_err(|e| format!("{e:?}"))?;
            if before == "handed_in" {
                let handed = draft_in("demo", "result_handed_in", Role::Executor, Some("U-1"), json!({}));
                core.record(handed)?;
            }
            if before == "asked" {
                let mut item = InboxItem::new("q-1", "demo", InboxKind::CenterQuestion, "t", "U-1")
                    .map_err(|e| format!("{e:?}"))?;
                item.waits_unit = Some("U-1".into());
                record_item(&mut core, &item)?;
            }
            if before == "no_run" {
                let (run, device) = open_run(core.events_after(0), "demo", "U-1").ok_or("no run")?;
                record_run_finished(&mut core, "demo", run, "U-1", Some(&device), RunOutcome::NoResult)?;
            }
            let mut settings = Settings::default();
            change_setting(
                &mut core,
                &mut settings,
                "demo",
                "no_movement_minutes",
                30,
                "owner",
                "w",
                1,
            )?;
            let quiet_since = core.events_after(0).last().map(Recorded::at_ms).ok_or("empty")?;
            let ctx = LoopContext {
                now_ms: quiet_since + minutes * 60_000,
                ..ctx
            };
            step(&mut core, &ctx, &mut StandIn(None), reading, Signal::Next).map_err(|e| format!("{e:?}"))?;
            let events = core.events_after(0);
            let kinds = |kind: &str| events.iter().filter(|r| r.event().kind == kind).count();
            let status = core.units().iter().find(|u| u.id == "U-1").and_then(|u| u.status);
            assert_eq!(status == Some(UnitStatus::Stuck), idle);
            assert_eq!(open_run(events, "demo", "U-1").is_none(), idle || before == "no_run");
            assert_eq!(
                (kinds("unit_stuck"), kinds("stuck_facts")),
                (usize::from(idle), usize::from(idle))
            );
            let case = Case {
                unit: "U-1".into(),
                kind: CaseKind::Stuck,
                seq: 0,
            };
            let prompt = case_prompt(events, "demo", &plan, &case, &[], "/code");
            assert_eq!(prompt.contains("no_movement_time"), idle);
            assert_eq!(prompt.contains("stuck_facts {\"failed_steps\":[],\"failures\":0"), idle);
        }
        Ok(())
    }

    #[test]
    fn a_failed_start_is_reported_and_retried_until_the_unit_is_stuck() -> Result<(), Box<dyn std::error::Error>> {
        let dir = TestDir::new("buildloop", "fail")?;
        let mut core = Core::open(&dir.join("j.jsonl"))?;
        let plan = parse_plan(PLAN).map_err(|e| format!("{e:?}"))?;
        let inputs = GiveOutInputs {
            base_tip: Some("abc".into()),
            env_version_checked: true,
            known_requirements: vec!["R-1".into()],
        };
        let ctx = LoopContext {
            plan: &plan,
            project: "demo",
            inputs: &inputs,
            settings: &Settings::default(),
            running_subcenters: &[],
            now_ms: 0,
        };
        let mut send = |signal: Signal| {
            let reading = UsageReading { percent: 10 };
            let done = step(&mut core, &ctx, &mut StandIn(Some("no launch")), reading, signal);
            done.map_err(|e| format!("{e:?}"))
        };
        let failed = StepOutcome::StartFailed {
            unit: "U-1".into(),
            reason: "no launch".into(),
        };
        let rework = || Signal::Rework { unit: "U-1".into() };
        assert_eq!(send(Signal::Next)?, std::slice::from_ref(&failed));
        assert_eq!(send(Signal::Next)?, [StepOutcome::Idle]);
        assert_eq!(send(rework())?, std::slice::from_ref(&failed));
        assert_eq!(send(rework())?, [failed]);
        assert!(send(rework()).is_err());
        let status = core.units().iter().find(|u| u.id == "U-1").and_then(|u| u.status);
        assert_eq!(status, Some(UnitStatus::Stuck));
        Ok(())
    }

    #[test]
    fn a_started_line_is_reported_recorded_once_and_then_is_idle() -> Result<(), Box<dyn std::error::Error>> {
        let dir = TestDir::new("buildloop", "started")?;
        let mut core = Core::open(&dir.join("j.jsonl"))?;
        let plan = parse_plan(PLAN).map_err(|e| format!("{e:?}"))?;
        let inputs = GiveOutInputs {
            base_tip: Some("abc".into()),
            env_version_checked: true,
            known_requirements: vec!["R-1".into()],
        };
        let ctx = LoopContext {
            plan: &plan,
            project: "demo",
            inputs: &inputs,
            settings: &Settings::default(),
            running_subcenters: &[],
            now_ms: 0,
        };
        let mut next = || {
            let reading = UsageReading { percent: 10 };
            let done = step(&mut core, &ctx, &mut StandIn(None), reading, Signal::Next);
            done.map_err(|e| format!("{e:?}"))
        };
        let started = StepOutcome::Started {
            unit: "U-1".into(),
            run: RunId(1),
        };
        assert_eq!(next()?, [started]);
        assert_eq!(next()?, [StepOutcome::Idle]);
        let status = core.units().iter().find(|u| u.id == "U-1").and_then(|u| u.status);
        assert_eq!(status, Some(UnitStatus::Running));
        // A project without a system records nothing new (R-135).
        assert!(!core.events_after(0).iter().any(|r| r.event().kind == "unit_given_out"));
        let recorded = core.events_after(0).len();
        let rework = Signal::Rework { unit: "U-1".into() };
        let reading = UsageReading { percent: 10 };
        let open = step(&mut core, &ctx, &mut StandIn(None), reading, rework);
        assert!(matches!(open, Err(LoopError::NotRunning(u)) if u == "U-1"));
        assert_eq!(core.events_after(0).len(), recorded);
        // The session event and the run events must name U-1.
        for (kind, unit) in [
            ("run_queued", Some("U-1")),
            ("session_created", Some("U-1")),
            ("run_started", Some("U-1")),
        ] {
            let events = core.events_after(0).iter().map(|r| r.event());
            let units: Vec<_> = events.filter(|e| e.kind == kind).map(|e| e.unit.as_deref()).collect();
            assert_eq!(units, [unit], "{kind}");
        }
        Ok(())
    }

    #[test]
    fn usage_at_stop_refuses_the_unit_and_starts_no_session() -> Result<(), Box<dyn std::error::Error>> {
        let dir = TestDir::new("buildloop", "usage")?;
        let mut core = Core::open(&dir.join("j.jsonl"))?;
        let plan = parse_plan(PLAN).map_err(|e| format!("{e:?}"))?;
        let inputs = GiveOutInputs {
            base_tip: Some("abc".into()),
            env_version_checked: true,
            known_requirements: vec!["R-1".into()],
        };
        let ctx = LoopContext {
            plan: &plan,
            project: "demo",
            inputs: &inputs,
            settings: &Settings::default(),
            running_subcenters: &[],
            now_ms: 0,
        };
        let reading = UsageReading { percent: 99 };
        let done = step(&mut core, &ctx, &mut StandIn(None), reading, Signal::Next);
        let done = done.map_err(|e| format!("{e:?}"))?;
        let [StepOutcome::Refused { unit, refusals }] = done.as_slice() else {
            return Err(format!("not one refusal: {done:?}").into());
        };
        assert_eq!(unit, "U-1");
        assert!(refusals.iter().any(|r| r.kind == RefusalKind::UsageThreshold));
        let started = ["run_queued", "session_created", "run_started"];
        let events = core.events_after(0);
        assert!(!events.iter().any(|r| started.contains(&r.event().kind.as_str())));
        let status = core.units().iter().find(|u| u.id == "U-1").and_then(|u| u.status);
        assert_eq!(status, Some(UnitStatus::InList));
        Ok(())
    }

    #[test]
    fn worked_ends_the_run_once_and_queues_or_calls_the_center() -> Result<(), Box<dyn std::error::Error>> {
        for (name, accepted) in [("accepted", true), ("rejected", false)] {
            let dir = TestDir::new("buildloop", name)?;
            let mut core = Core::open(&dir.join("j.jsonl"))?;
            let plan = parse_plan(PLAN).map_err(|e| format!("{e:?}"))?;
            let inputs = GiveOutInputs {
                base_tip: Some("abc".into()),
                env_version_checked: true,
                known_requirements: vec!["R-1".into()],
            };
            let ctx = LoopContext {
                plan: &plan,
                project: "demo",
                inputs: &inputs,
                settings: &Settings::default(),
                running_subcenters: &[],
                now_ms: 0,
            };
            let send = |core: &mut Core, signal| {
                let reading = UsageReading { percent: 10 };
                step(core, &ctx, &mut StandIn(None), reading, signal)
            };
            send(&mut core, Signal::Next).map_err(|e| format!("{e:?}"))?;
            let tip = Fingerprint::of("abc", "1");
            let green = StepResult {
                name: "test".into(),
                exit: Some(0),
            };
            let facts = ReviewerFacts {
                reviewer_session: "r".into(),
                executor_session: "e".into(),
                reviewer_started_at: 2,
                commit_at: 1,
                history_items: 0,
            };
            let verdict = Verdict::record(&facts, tip.clone(), accepted, "text");
            let worked = Signal::Worked {
                unit: "U-1".into(),
                mark: GateMark::from_gate(&Gate { steps: vec![green] }, tip.clone()),
                verdict: verdict.map_err(|e| format!("{e:?}"))?,
                tip,
            };
            let done = send(&mut core, worked.clone()).map_err(|e| format!("{e:?}"))?;
            let unit = "U-1".to_string();
            let (want, status) = if accepted {
                (StepOutcome::Queued { unit }, UnitStatus::InMergeQueue)
            } else {
                (StepOutcome::NeedsCenter { unit }, UnitStatus::Running)
            };
            assert_eq!(done, [want]);
            assert_eq!(
                State::from_events(core.events_after(0)).status_in("demo", "U-1"),
                Some(status)
            );
            let settled = core.events_after(0).iter().rev().map(Recorded::event);
            let settled = settled.skip_while(|e| e.kind != "status").take(3);
            let projects: Vec<&str> = settled.map(|e| e.project.as_str()).collect();
            assert_eq!(projects, ["demo"; 3]);
            let times = kapel_metrics::run_times(core.events_after(0));
            assert!(matches!(times.as_slice(), [t] if t.run == "1" && t.finished_ms.is_some()));
            assert!(active_now(core.events_after(0)).is_empty());
            let recorded = core.events_after(0).len();
            let again = send(&mut core, worked);
            assert!(matches!(again, Err(LoopError::NotRunning(u)) if u == "U-1"));
            assert_eq!(core.events_after(0).len(), recorded);
            if accepted {
                continue;
            }
            let rework = Signal::Rework { unit: "U-1".into() };
            let full = UsageReading { percent: 99 };
            let refused = step(&mut core, &ctx, &mut StandIn(None), full, rework.clone());
            let refused = refused.map_err(|e| format!("{e:?}"))?;
            let [StepOutcome::Refused { unit, refusals }] = refused.as_slice() else {
                return Err(format!("not one refusal: {refused:?}").into());
            };
            assert_eq!(unit, "U-1");
            assert!(matches!(refusals.as_slice(), [r] if r.kind == RefusalKind::UsageThreshold));
            let after = core.events_after(0).iter().skip(recorded);
            let kinds: Vec<_> = after.map(|r| r.event().kind.as_str()).collect();
            assert_eq!(kinds, ["usage_stop", "waiting_notice", "rework_refused"]);
            let reworked = send(&mut core, rework).map_err(|e| format!("{e:?}"))?;
            let unit = "U-1".to_string();
            assert_eq!(reworked, [StepOutcome::Started { unit, run: RunId(2) }]);
        }
        Ok(())
    }

    #[test]
    fn merged_applies_a_queued_unit_once_and_refuses_an_unqueued_one() -> Result<(), Box<dyn std::error::Error>> {
        for (name, built) in [("built", true), ("unbuilt", false)] {
            let dir = TestDir::new("buildloop", name)?;
            let mut core = Core::open(&dir.join("j.jsonl"))?;
            let plan = parse_plan(PLAN).map_err(|e| format!("{e:?}"))?;
            let inputs = GiveOutInputs {
                base_tip: Some("abc".into()),
                env_version_checked: true,
                known_requirements: vec!["R-1".into()],
            };
            let ctx = LoopContext {
                plan: &plan,
                project: "demo",
                inputs: &inputs,
                settings: &Settings::default(),
                running_subcenters: &[],
                now_ms: 0,
            };
            let send = |core: &mut Core, signal| {
                let reading = UsageReading { percent: 10 };
                step(core, &ctx, &mut StandIn(None), reading, signal)
            };
            send(&mut core, Signal::Next).map_err(|e| format!("{e:?}"))?;
            let tip = Fingerprint::of("abc", "1");
            let green = StepResult {
                name: "test".into(),
                exit: Some(0),
            };
            let facts = ReviewerFacts {
                reviewer_session: "r".into(),
                executor_session: "e".into(),
                reviewer_started_at: 2,
                commit_at: 1,
                history_items: 0,
            };
            let verdict = Verdict::record(&facts, tip.clone(), true, "text");
            let worked = Signal::Worked {
                unit: "U-1".into(),
                mark: GateMark::from_gate(&Gate { steps: vec![green] }, tip.clone()),
                verdict: verdict.map_err(|e| format!("{e:?}"))?,
                tip,
            };
            send(&mut core, worked).map_err(|e| format!("{e:?}"))?;
            let merged = |units: &[&str]| {
                let entry = |unit: &&str| Entry {
                    unit: unit.to_string(),
                    change: "c1".into(),
                };
                Signal::Merged {
                    admitted: Admitted {
                        merged: units.iter().map(entry).collect(),
                    },
                    codemap_built: built,
                }
            };
            let recorded = core.events_after(0).len();
            let unqueued = send(&mut core, merged(&["U-1", "U-2"]));
            assert!(matches!(unqueued, Err(LoopError::NotQueued(u)) if u == "U-2"));
            assert_eq!(core.events_after(0).len(), recorded);
            let done = send(&mut core, merged(&["U-1"])).map_err(|e| format!("{e:?}"))?;
            assert_eq!(done, [StepOutcome::Merged { unit: "U-1".into() }]);
            let events = core.events_after(0);
            assert_eq!(
                State::from_events(events).status_in("demo", "U-1"),
                Some(UnitStatus::Merged)
            );
            let by: Vec<_> = events
                .iter()
                .map(Recorded::event)
                .filter(|e| e.kind == "merged")
                .collect();
            assert!(matches!(by.as_slice(), [e] if e.data.as_ref().is_some_and(|d| d["started_by"] == "S-0")));
            let times = kapel_metrics::codemap_times(events, "demo");
            assert_eq!((times.merged_ms.len(), times.built_ms.len()), (1, usize::from(built)));
        }
        Ok(())
    }

    #[test]
    fn a_failed_merge_calls_the_center_and_allows_a_rework() -> Result<(), Box<dyn std::error::Error>> {
        let dir = TestDir::new("buildloop", "mergefailed")?;
        let mut core = Core::open(&dir.join("j.jsonl"))?;
        // The first failure of the unit reaches this threshold.
        change_setting(
            &mut core,
            &mut Settings::default(),
            "demo",
            "stuck_red_attempts",
            1,
            "owner",
            "w",
            1,
        )?;
        let plan = parse_plan(PLAN).map_err(|e| format!("{e:?}"))?;
        let inputs = GiveOutInputs {
            base_tip: Some("abc".into()),
            env_version_checked: true,
            known_requirements: vec!["R-1".into()],
        };
        let ctx = LoopContext {
            plan: &plan,
            project: "demo",
            inputs: &inputs,
            settings: &Settings::default(),
            running_subcenters: &[],
            now_ms: 0,
        };
        let send = |core: &mut Core, signal| {
            let reading = UsageReading { percent: 10 };
            step(core, &ctx, &mut StandIn(None), reading, signal)
        };
        send(&mut core, Signal::Next).map_err(|e| format!("{e:?}"))?;
        let failed = Signal::MergeFailed(Failed {
            removed: Entry {
                unit: "U-1".into(),
                change: "c1".into(),
            },
            recheck: vec![],
            counter_delta: 1,
        });
        let recorded = core.events_after(0).len();
        let unqueued = send(&mut core, failed.clone());
        assert!(matches!(unqueued, Err(LoopError::NotQueued(u)) if u == "U-1"));
        assert_eq!(core.events_after(0).len(), recorded);
        let tip = Fingerprint::of("abc", "1");
        let green = StepResult {
            name: "test".into(),
            exit: Some(0),
        };
        let facts = ReviewerFacts {
            reviewer_session: "r".into(),
            executor_session: "e".into(),
            reviewer_started_at: 2,
            commit_at: 1,
            history_items: 0,
        };
        let verdict = Verdict::record(&facts, tip.clone(), true, "text");
        let worked = Signal::Worked {
            unit: "U-1".into(),
            mark: GateMark::from_gate(&Gate { steps: vec![green] }, tip.clone()),
            verdict: verdict.map_err(|e| format!("{e:?}"))?,
            tip,
        };
        send(&mut core, worked.clone()).map_err(|e| format!("{e:?}"))?;
        let recorded = core.events_after(0).len();
        let early = send(&mut core, Signal::Rework { unit: "U-1".into() });
        assert!(matches!(early, Err(LoopError::NotRunning(u)) if u == "U-1"));
        assert_eq!(core.events_after(0).len(), recorded);
        let done = send(&mut core, failed.clone()).map_err(|e| format!("{e:?}"))?;
        assert_eq!(done, [StepOutcome::NeedsCenter { unit: "U-1".into() }]);
        let events = core.events_after(0);
        assert_eq!(
            State::from_events(events).status_in("demo", "U-1"),
            Some(UnitStatus::Running)
        );
        let kinds: Vec<_> = events.iter().map(|r| r.event().kind.as_str()).collect();
        assert!(kinds.contains(&"merge_failed"));
        assert_eq!(kinds.iter().filter(|k| **k == "cut_finer_due").count(), 1);
        assert!(!kinds.contains(&"merge_finished"));
        let rework = Signal::Rework { unit: "U-1".into() };
        let reworked = send(&mut core, rework).map_err(|e| format!("{e:?}"))?;
        let unit = "U-1".to_string();
        assert_eq!(reworked, [StepOutcome::Started { unit, run: RunId(2) }]);
        send(&mut core, worked).map_err(|e| format!("{e:?}"))?;
        send(&mut core, failed).map_err(|e| format!("{e:?}"))?;
        let events = core.events_after(0);
        let counted = events.iter().map(Recorded::event).filter(|e| e.kind == "unit_counter");
        let counted: Vec<_> = counted.map(|e| (e.unit.as_deref(), e.data.clone())).collect();
        // The journaled threshold of 1 makes every failed merge a due cut, not the default of 3.
        let cut = json!({"failures": 0, "action": "cut_finer"});
        assert_eq!(
            counted,
            [(Some("U-1"), Some(cut.clone())), (Some("U-1"), Some(cut.clone()))]
        );
        let case = Case {
            unit: "U-1".into(),
            kind: CaseKind::RolledBack,
            seq: 1,
        };
        let facts = case_prompt(events, "demo", &plan, &case, &[], "/code");
        assert!(facts.contains(&format!("unit_counter {cut}\n")));
        Ok(())
    }

    #[test]
    fn a_full_run_finishes_the_unit_and_gives_out_or_refuses_its_dependent() -> Result<(), Box<dyn std::error::Error>> {
        for (name, green, percent) in [("green", true, 10), ("red", false, 10), ("full", true, 99)] {
            let dir = TestDir::new("buildloop", name)?;
            let mut core = Core::open(&dir.join("j.jsonl"))?;
            let second = r#"
                [[unit]]
                id = "U-2"
                item = "P-1"
                title = "t"
                files = ["b.rs"]
                size = 50
                check = "cargo test"
                what = "w"
                deps = ["U-1"]
            "#;
            let plan = parse_plan(&format!("{PLAN}{second}")).map_err(|e| format!("{e:?}"))?;
            let inputs = GiveOutInputs {
                base_tip: Some("abc".into()),
                env_version_checked: true,
                known_requirements: vec!["R-1".into()],
            };
            let ctx = LoopContext {
                plan: &plan,
                project: "demo",
                inputs: &inputs,
                settings: &Settings::default(),
                running_subcenters: &[],
                now_ms: 0,
            };
            let send = |core: &mut Core, percent, signal| {
                let done = step(core, &ctx, &mut StandIn(None), UsageReading { percent }, signal);
                done.map_err(|e| format!("{e:?}"))
            };
            send(&mut core, 10, Signal::Next)?;
            let tip = Fingerprint::of("abc", "1");
            let passed = StepResult {
                name: "test".into(),
                exit: Some(0),
            };
            let facts = ReviewerFacts {
                reviewer_session: "r".into(),
                executor_session: "e".into(),
                reviewer_started_at: 2,
                commit_at: 1,
                history_items: 0,
            };
            let verdict = Verdict::record(&facts, tip.clone(), true, "text");
            let worked = Signal::Worked {
                unit: "U-1".into(),
                mark: GateMark::from_gate(&Gate { steps: vec![passed] }, tip.clone()),
                verdict: verdict.map_err(|e| format!("{e:?}"))?,
                tip,
            };
            send(&mut core, 10, worked)?;
            let full = Signal::FullRun {
                unit: "U-1".into(),
                green,
            };
            let recorded = core.events_after(0).len();
            let reading = UsageReading { percent };
            let early = step(&mut core, &ctx, &mut StandIn(None), reading, full.clone());
            assert!(matches!(early, Err(LoopError::NotMerged(u)) if u == "U-1"));
            assert_eq!(core.events_after(0).len(), recorded);
            let entry = Entry {
                unit: "U-1".into(),
                change: "c1".into(),
            };
            let merged = Signal::Merged {
                admitted: Admitted { merged: vec![entry] },
                codemap_built: true,
            };
            send(&mut core, 10, merged)?;
            let recorded = core.events_after(0).len();
            let done = send(&mut core, percent, full)?;
            let finished = StepOutcome::Done { unit: "U-1".into() };
            let status = State::from_events(core.events_after(0)).status_in("demo", "U-2");
            if !green {
                assert_eq!(done, [StepOutcome::NeedsCenter { unit: "U-1".into() }]);
                assert_eq!(core.events_after(0).len(), recorded);
                assert_eq!(status, Some(UnitStatus::InList));
            } else if percent == 10 {
                let unit = "U-2".to_string();
                assert_eq!(done, [finished, StepOutcome::Started { unit, run: RunId(2) }]);
                assert_eq!(status, Some(UnitStatus::Running));
                let first = State::from_events(core.events_after(0)).status_in("demo", "U-1");
                assert_eq!(first, Some(UnitStatus::Done));
            } else {
                let [first, StepOutcome::Refused { unit, refusals }] = done.as_slice() else {
                    return Err(format!("not done and a refusal: {done:?}").into());
                };
                assert_eq!((first, unit.as_str()), (&finished, "U-2"));
                assert!(refusals.iter().any(|r| r.kind == RefusalKind::UsageThreshold));
                assert_eq!(status, Some(UnitStatus::InList));
                let mut after = core.events_after(0).iter().skip(recorded);
                assert!(!after.any(|r| r.event().kind == "session_created"));
            }
        }
        Ok(())
    }

    /// Collects the units it launches. U-2 is refused by a blank admitted starter; when `late`, it is launched instead
    /// with a session that has no number and no starter.
    struct BadSecond {
        late: bool,
        launched: Vec<String>,
    }

    impl Executor for BadSecond {
        fn admit(&mut self, unit: &str, _events: &[Recorded]) -> Result<Option<String>, Rejected> {
            Ok((unit == "U-2" && !self.late).then(String::new))
        }

        fn start(&mut self, unit: &str) -> Result<ExecutorStart, String> {
            self.launched.push(unit.to_string());
            let mut started = StandIn(None).start(unit)?;
            if self.late && unit == "U-2" {
                started.session.number = String::new();
                started.session.started_by = None;
            }
            Ok(started)
        }
    }

    type Stepped = (Result<Vec<StepOutcome>, LoopError>, Vec<(String, String)>);

    /// A green full run of U-1 that gives out U-2 and U-3; gives the answer and the run and active starts.
    fn full_run_of_two(executor: &mut BadSecond) -> Result<Stepped, Box<dyn std::error::Error>> {
        let dir = TestDir::new("buildloop", if executor.late { "startfails" } else { "refused" })?;
        let mut core = Core::open(&dir.join("j.jsonl"))?;
        let dependents = [("U-2", "b.rs"), ("U-3", "c.rs")].map(|(id, file)| {
            format!(
                "[[unit]]\nid = \"{id}\"\nitem = \"P-1\"\ntitle = \"t\"\nfiles = [\"{file}\"]\nsize = 50\n\
                 check = \"cargo test\"\nwhat = \"w\"\ndeps = [\"U-1\"]\n"
            )
        });
        let plan = parse_plan(&format!("{PLAN}\n{}", dependents.concat())).map_err(|e| format!("{e:?}"))?;
        let inputs = GiveOutInputs {
            base_tip: Some("abc".into()),
            env_version_checked: true,
            known_requirements: vec!["R-1".into()],
        };
        let ctx = LoopContext {
            plan: &plan,
            project: "demo",
            inputs: &inputs,
            settings: &Settings::default(),
            running_subcenters: &[],
            now_ms: 0,
        };
        let proof = MoveProof {
            merged: true,
            full_run_green: false,
        };
        use UnitStatus::{AtGate, InList, InMergeQueue, Merged, Running};
        for to in [InList, Running, AtGate, InMergeQueue, Merged] {
            record_move_in(&mut core, "demo", "U-1", to, Role::Program, &proof).map_err(|e| format!("{e:?}"))?;
        }
        let full = Signal::FullRun {
            unit: "U-1".into(),
            green: true,
        };
        let reading = UsageReading { percent: 10 };
        let done = step(&mut core, &ctx, executor, reading, full);
        let events = core.events_after(0).iter().map(Recorded::event);
        let started = events.filter(|e| e.kind == "run_started" || e.kind == "active_started");
        let started = started.map(|e| (e.kind.clone(), e.unit.clone().unwrap_or_default()));
        Ok((done, started.collect()))
    }

    #[test]
    fn a_failed_line_start_in_a_full_run_keeps_the_other_units() -> Result<(), Box<dyn std::error::Error>> {
        let u3 = [("run_started", "U-3"), ("active_started", "U-3")].map(|(k, u)| (k.to_string(), u.to_string()));
        let mut executor = BadSecond {
            late: false,
            launched: Vec::new(),
        };
        let (done, started) = full_run_of_two(&mut executor)?;
        let done = done.map_err(|e| format!("{e:?}"))?;
        assert!(matches!(
            done.as_slice(),
            [
                StepOutcome::Done { .. },
                StepOutcome::StartFailed { unit: refused, .. },
                StepOutcome::Started { unit: next, .. },
            ] if refused == "U-2" && next == "U-3"
        ));
        assert_eq!(executor.launched, ["U-3"]);
        assert_eq!(started, u3);
        let mut executor = BadSecond {
            late: true,
            launched: Vec::new(),
        };
        let (done, started) = full_run_of_two(&mut executor)?;
        assert!(matches!(
            done,
            Err(LoopError::Move(MoveRecordError::Core(CoreError::JournalFault(_))))
        ));
        assert_eq!(executor.launched, ["U-2", "U-3"]);
        // The failed record after the launch of U-2 rolls its whole batch back, `run_started` too (R-099).
        assert_eq!(started, u3);
        Ok(())
    }

    #[test]
    fn a_switch_of_the_system_is_followed_from_the_next_give_out() -> Result<(), Box<dyn std::error::Error>> {
        let dir = TestDir::new("buildloop", "systemswitch")?;
        let mut core = Core::open(&dir.join("j.jsonl"))?;
        let more = [("U-2", "b.rs", ""), ("U-3", "c.rs", "\"U-2\"")].map(|(id, file, deps)| {
            format!(
                "[[unit]]\nid = \"{id}\"\nitem = \"P-1\"\ntitle = \"t\"\nfiles = [\"{file}\"]\nsize = 50\n\
                 check = \"cargo test\"\nwhat = \"w\"\ndeps = [{deps}]\n"
            )
        });
        let plan = parse_plan(&format!("{PLAN}\n{}", more.concat())).map_err(|e| format!("{e:?}"))?;
        let inputs = GiveOutInputs {
            base_tip: Some("abc".into()),
            env_version_checked: true,
            known_requirements: vec!["R-1".into()],
        };
        let ctx = LoopContext {
            plan: &plan,
            project: "demo",
            inputs: &inputs,
            settings: &Settings::default(),
            running_subcenters: &[],
            now_ms: 0,
        };
        let who = |role| Who {
            role,
            session: Some("s1".into()),
            env: None,
            model: None,
        };
        let author = Author::new(who(Role::Center)).map_err(|e| format!("{e:?}"))?;
        let package = Package {
            version: Version(1),
            elements: vec![Element {
                id: "a".into(),
                kind: ElementKind::Guard,
                class: Class::Quality,
                topic: Topic::Other,
                enabled: true,
                text: "x".into(),
            }],
            docs: vec![],
        };
        let mut store = SystemStore::default();
        for name in ["web", "docs"] {
            let system = System {
                name: name.into(),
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
            store.create(system, &author).map_err(|e| format!("{e:?}"))?;
        }
        let card = register(1, "demo", ProjectKind::Existing, &package).map_err(|e| format!("{e:?}"))?;
        core.record(registration_event(&card, who(Role::Owner))?)?;
        let switch = |core: &mut Core, system| -> Result<(), Box<dyn std::error::Error>> {
            let event = switch_system("demo", core.events_after(0), who(Role::Owner), system, &store);
            core.record(event.map_err(|e| format!("{e:?}"))?)?;
            Ok(())
        };
        let send = |core: &mut Core, signal| {
            let reading = UsageReading { percent: 10 };
            let done = step(core, &ctx, &mut StandIn(None), reading, signal);
            done.map_err(|e| format!("{e:?}"))
        };
        switch(&mut core, "web")?;
        send(&mut core, Signal::Next)?;
        switch(&mut core, "docs")?;
        send(&mut core, Signal::Next)?;
        let proof = MoveProof {
            merged: true,
            full_run_green: false,
        };
        for to in [UnitStatus::AtGate, UnitStatus::InMergeQueue, UnitStatus::Merged] {
            record_move_in(&mut core, "demo", "U-2", to, Role::Program, &proof).map_err(|e| format!("{e:?}"))?;
        }
        let full = Signal::FullRun {
            unit: "U-2".into(),
            green: true,
        };
        send(&mut core, full)?;
        let events = core.events_after(0);
        assert_eq!(
            State::from_events(events).status_in("demo", "U-1"),
            Some(UnitStatus::Running)
        );
        assert_eq!(
            State::from_events(events).status_in("demo", "U-3"),
            Some(UnitStatus::Running)
        );
        let systems = ["U-1", "U-2", "U-3"].map(|unit| system_of_unit("demo", unit, events));
        assert_eq!(systems, ["web", "docs", "docs"].map(|s| Some(s.to_string())));
        Ok(())
    }

    type Fallible<T = ()> = Result<T, Box<dyn std::error::Error>>;

    /// `PLAN` with a second unit that depends on U-1.
    fn dependent_plan() -> Fallible<PlanFile> {
        let second = "[[unit]]\nid = \"U-2\"\nitem = \"P-1\"\ntitle = \"t\"\nfiles = [\"b.rs\"]\nsize = 50\n\
             check = \"cargo test\"\nwhat = \"w\"\ndeps = [\"U-1\"]\n";
        Ok(parse_plan(&format!("{PLAN}\n{second}")).map_err(|e| format!("{e:?}"))?)
    }

    fn owner() -> Who {
        Who {
            role: Role::Owner,
            session: None,
            env: None,
            model: None,
        }
    }

    fn register_demo(core: &mut Core) -> Fallible {
        let element = Element {
            id: "a".into(),
            kind: ElementKind::Guard,
            class: Class::Quality,
            topic: Topic::Other,
            enabled: true,
            text: "x".into(),
        };
        let package = Package {
            version: Version(1),
            elements: vec![element],
            docs: vec![],
        };
        let card = register(1, "demo", ProjectKind::Existing, &package).map_err(|e| format!("{e:?}"))?;
        core.record(registration_event(&card, owner())?)?;
        Ok(())
    }

    /// The owner archives the project "demo" or brings it back.
    fn set_archived(core: &mut Core, archived: bool) -> Fallible {
        let events = core.events_after(0);
        let event = if archived {
            archive_project("demo", events, owner())
        } else {
            return_project("demo", events, owner(), &SystemStore::default())
        };
        core.record(event.map_err(|e| format!("{e:?}"))?)?;
        Ok(())
    }

    fn send(core: &mut Core, ctx: &LoopContext, signal: Signal) -> Fallible<Vec<StepOutcome>> {
        let reading = UsageReading { percent: 10 };
        let done = step(core, ctx, &mut StandIn(None), reading, signal);
        Ok(done.map_err(|e| format!("{e:?}"))?)
    }

    /// Gives out the next unit, which must be U-1, and moves it to Merged.
    fn merge_first(core: &mut Core, ctx: &LoopContext) -> Fallible {
        send(core, ctx, Signal::Next)?;
        let proof = MoveProof {
            merged: true,
            full_run_green: false,
        };
        for to in [UnitStatus::AtGate, UnitStatus::InMergeQueue, UnitStatus::Merged] {
            record_move_in(core, "demo", "U-1", to, Role::Program, &proof).map_err(|e| format!("{e:?}"))?;
        }
        Ok(())
    }

    #[test]
    fn a_unit_id_shared_by_two_projects_is_read_per_project() -> Fallible {
        let dir = TestDir::new("buildloop", "shared-id")?;
        let mut core = Core::open(&dir.join("j.jsonl"))?;
        let proof = MoveProof {
            merged: false,
            full_run_green: false,
        };
        for to in [UnitStatus::InList, UnitStatus::Running] {
            record_move_in(&mut core, "a", "U-1", to, Role::Program, &proof).map_err(|e| format!("{e:?}"))?;
        }
        let first = status_event_in("b", "U-1", None, UnitStatus::InList, Role::Program, &proof);
        let first = first.map_err(|e| format!("{e:?}"))?;
        core.record(first)?;
        let events = core.events_after(0);
        assert!(is_running(events, "a", "U-1"));
        assert!(!is_running(events, "b", "U-1"));
        assert!(!is_queued(events, "a", "U-1"));
        let state = State::from_events(events);
        assert_eq!(state.status_in("b", "U-1"), Some(UnitStatus::InList));
        Ok(())
    }

    #[test]
    fn an_archived_project_gets_no_give_out_until_it_returns() -> Fallible {
        let dir = TestDir::new("buildloop", "archived")?;
        let mut core = Core::open(&dir.join("j.jsonl"))?;
        let plan = dependent_plan()?;
        let inputs = GiveOutInputs {
            base_tip: Some("abc".into()),
            env_version_checked: true,
            known_requirements: vec!["R-1".into()],
        };
        let ctx = LoopContext {
            plan: &plan,
            project: "demo",
            inputs: &inputs,
            settings: &Settings::default(),
            running_subcenters: &[],
            now_ms: 0,
        };
        register_demo(&mut core)?;
        merge_first(&mut core, &ctx)?;
        set_archived(&mut core, true)?;
        let full = Signal::FullRun {
            unit: "U-1".into(),
            green: true,
        };
        let done = send(&mut core, &ctx, full)?;
        assert_eq!(done, [StepOutcome::Done { unit: "U-1".into() }]);
        let recorded = core.events_after(0).len();
        assert_eq!(send(&mut core, &ctx, Signal::Next)?, [StepOutcome::Idle]);
        assert_eq!(core.events_after(0).len(), recorded);
        let state = State::from_events(core.events_after(0));
        assert_eq!(state.status_in("demo", "U-1"), Some(UnitStatus::Done));
        assert_eq!(state.status_in("demo", "U-2"), Some(UnitStatus::InList));
        set_archived(&mut core, false)?;
        let started = StepOutcome::Started {
            unit: "U-2".into(),
            run: RunId(2),
        };
        assert_eq!(send(&mut core, &ctx, Signal::Next)?, [started]);
        Ok(())
    }

    #[test]
    fn an_archived_project_starts_no_new_session() -> Fallible {
        let dir = TestDir::new("buildloop", "archivedsessions")?;
        let mut core = Core::open(&dir.join("j.jsonl"))?;
        let plan = dependent_plan()?;
        let inputs = GiveOutInputs {
            base_tip: Some("abc".into()),
            env_version_checked: true,
            known_requirements: vec!["R-1".into()],
        };
        let ctx = LoopContext {
            plan: &plan,
            project: "demo",
            inputs: &inputs,
            settings: &Settings::default(),
            running_subcenters: &[],
            now_ms: 0,
        };
        let refused = |core: &mut Core, signal| {
            let recorded = core.events_after(0).len();
            let reading = UsageReading { percent: 10 };
            let answer = step(core, &ctx, &mut StandIn(None), reading, signal);
            assert!(
                matches!(&answer, Err(LoopError::ProjectArchived(p)) if p == "demo"),
                "{answer:?}"
            );
            assert_eq!(core.events_after(0).len(), recorded);
        };
        register_demo(&mut core)?;
        send(&mut core, &ctx, Signal::Next)?;
        set_archived(&mut core, true)?;
        let hand_in = Signal::HandedIn {
            session: "S-1".into(),
            unit: "U-1".into(),
            commit: "c1".into(),
        };
        refused(&mut core, hand_in);
        let ask = SubcenterAsk {
            items: vec!["P-1".into()],
            areas: vec![],
            worktree_roots: vec![],
            line_cap: 1,
        };
        refused(&mut core, Signal::StartSubcenter(ask));
        // A going run finishes while the project is archived, but gets no further run.
        let tip = Fingerprint::of("abc", "1");
        let green = StepResult {
            name: "test".into(),
            exit: Some(0),
        };
        let facts = ReviewerFacts {
            reviewer_session: "r".into(),
            executor_session: "e".into(),
            reviewer_started_at: 2,
            commit_at: 1,
            history_items: 0,
        };
        let verdict = Verdict::record(&facts, tip.clone(), false, "text");
        let worked = Signal::Worked {
            unit: "U-1".into(),
            mark: GateMark::from_gate(&Gate { steps: vec![green] }, tip.clone()),
            verdict: verdict.map_err(|e| format!("{e:?}"))?,
            tip,
        };
        let center = StepOutcome::NeedsCenter { unit: "U-1".into() };
        assert_eq!(send(&mut core, &ctx, worked)?, [center]);
        let rework = Signal::Rework { unit: "U-1".into() };
        refused(&mut core, rework.clone());
        set_archived(&mut core, false)?;
        let started = StepOutcome::Started {
            unit: "U-1".into(),
            run: RunId(2),
        };
        assert_eq!(send(&mut core, &ctx, rework)?, [started]);
        Ok(())
    }

    #[test]
    fn a_unit_settled_in_an_archived_project_does_not_stay_in_the_merge_queue() -> Fallible {
        let repo = repository("loop-archived-queue")?;
        std::fs::write(repo.join("lib.rs"), "//! A unit.\n")?;
        let base = commit(&repo)?;
        std::fs::write(repo.join("lib.rs"), "//! A unit.\npub fn added() {}\n")?;
        let head = commit(&repo)?;
        let mut settings = Settings::default();
        settings.change_list("required_systems", &["linux".to_string()], "owner", "start", 1)?;
        for (by_system, archived) in [(false, true), (false, false), (true, true), (true, false)] {
            let case = format!("queue-{by_system}-{archived}");
            let dir = TestDir::new("buildloop", &case)?;
            let mut core = Core::open(&dir.join("j.jsonl"))?;
            let plan = parse_plan(PLAN).map_err(|e| format!("{e:?}"))?;
            let inputs = GiveOutInputs {
                base_tip: Some("abc".into()),
                env_version_checked: true,
                known_requirements: vec!["R-1".into()],
            };
            let ctx = LoopContext {
                plan: &plan,
                project: "demo",
                inputs: &inputs,
                settings: &settings,
                running_subcenters: &[],
                now_ms: 0,
            };
            register_demo(&mut core)?;
            send(&mut core, &ctx, Signal::Next)?;
            if archived {
                set_archived(&mut core, true)?;
            }
            let tip = Fingerprint::of(&head, "1");
            let gate = Gate {
                steps: vec![StepResult {
                    name: "test".into(),
                    exit: Some(0),
                }],
            };
            let facts = ReviewerFacts {
                reviewer_session: "r".into(),
                executor_session: "e".into(),
                reviewer_started_at: 2,
                commit_at: 1,
                history_items: 0,
            };
            let verdict = Verdict::record(&facts, tip.clone(), true, "text").map_err(|e| format!("{e:?}"))?;
            let signal = if by_system {
                Signal::Gated {
                    unit: "U-1".into(),
                    repo: repo.to_path_buf(),
                    base: base.clone(),
                    commit: head.clone(),
                    env_version: "1".into(),
                    system: Os::Linux,
                    gate,
                    verdict,
                }
            } else {
                Signal::Worked {
                    unit: "U-1".into(),
                    mark: GateMark::from_gate(&gate, tip.clone()),
                    verdict,
                    tip,
                }
            };
            let done = send(&mut core, &ctx, signal)?;
            let unit = "U-1".to_string();
            let (want, status) = if archived {
                (StepOutcome::NeedsCenter { unit }, UnitStatus::Running)
            } else {
                (StepOutcome::Queued { unit }, UnitStatus::InMergeQueue)
            };
            assert_eq!(done, [want], "{case}");
            let events = core.events_after(0);
            assert_eq!(
                State::from_events(events).status_in("demo", "U-1"),
                Some(status),
                "{case}"
            );
            let left = events.iter().map(Recorded::event).filter(|e| e.kind == "queue_left");
            let left: Vec<_> = left.map(|e| (e.project.as_str(), e.unit.as_deref())).collect();
            let want_left = if archived { vec![("demo", Some("U-1"))] } else { vec![] };
            assert_eq!(left, want_left, "{case}");
        }
        Ok(())
    }
}
