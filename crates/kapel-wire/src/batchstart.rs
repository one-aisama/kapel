//! Starting one reviewer for a group of handed-in small units (R-057).

use crate::base::draft_in;
use crate::buildloop::{LoopError, StepOutcome, refuse_archived};
use crate::linestart::{Executor, Rejected};
use crate::session::{record_created, record_created_for};
use crate::smallreview::{BatchUnitError, SmallReview, small_review};
use kapel_core::core::Core;
use kapel_journal::{Recorded, state::STATUS_KIND};
use kapel_model::Role;
use kapel_plan::PlanFile;
use kapel_project::archiveeffects::gives_out;
use serde_json::json;

/// Asks the executor for one fresh reviewer of the `units` and records the start. A group of one is an
/// ordinary review. The session of a larger group is given no unit; each unit gets a `batch_review_started`
/// event with its number. A rejection records its event, if any, and rejects every unit.
/// An archived project records nothing (R-134), nor does an empty group or an executor without such reviewers.
pub fn start(
    core: &mut Core,
    project: &str,
    executor: &mut dyn Executor,
    units: &[String],
) -> Result<Vec<StepOutcome>, LoopError> {
    refuse_archived(core, project)?;
    let answer = match units {
        [] => None,
        [only] => executor.review(only, core.events_after(0)),
        _ => executor.batch_review(units, core.events_after(0)),
    };
    match answer {
        None => Ok(Vec::new()),
        Some(Ok(record)) => core.batch(|core| {
            if let [only] = units {
                record_created_for(core, &record, project, only)?;
            } else {
                record_created(core, &record, project)?;
                for unit in units {
                    let data = json!({"session": record.number});
                    let event = draft_in(project, "batch_review_started", Role::Program, Some(unit), data);
                    core.record(event)?;
                }
            }
            let started = |unit: &String| StepOutcome::ReviewStarted {
                unit: unit.clone(),
                session: record.number.clone(),
            };
            Ok(units.iter().map(started).collect())
        }),
        Some(Err(Rejected { reason, event })) => {
            if let Some(event) = event {
                let event = event.into_event(core.next_seq()?);
                core.append(event)?;
            }
            let rejected = |unit: &String| StepOutcome::ReviewRejected {
                unit: unit.clone(),
                reason: reason.clone(),
            };
            Ok(units.iter().map(rejected).collect())
        }
    }
}

/// The units one reviewer takes now that `unit` is handed in; `None`: it waits for its batch. A unit that gets no
/// batch review is reviewed alone; unless it was refused as not eligible, `review_batch_unreadable` records why.
fn ask(
    core: &mut Core,
    plan: &PlanFile,
    project: &str,
    executor: &dyn Executor,
    unit: &str,
) -> Result<Option<Vec<String>>, LoopError> {
    let diff = |unit: &str, commit: &str| executor.unit_diff(unit, commit);
    match small_review(plan, core.events_after(0), project, unit, &diff) {
        Ok(SmallReview::Wait) => Ok(None),
        Ok(SmallReview::Group(group)) => Ok(Some(group.into_iter().map(|u| u.id).collect())),
        Err(why) => {
            if !matches!(why, BatchUnitError::Refused(_)) {
                let data = json!({"reason": why.to_string()});
                let event = draft_in(project, "review_batch_unreadable", Role::Program, Some(unit), data);
                core.record(event)?;
            }
            Ok(Some(vec![unit.to_string()]))
        }
    }
}

/// Reviews the accepted hand-in of `unit`: records `review_waits_batch` and starts nothing, or starts the reviewer.
pub(crate) fn review_handed_in(
    core: &mut Core,
    plan: &PlanFile,
    project: &str,
    executor: &mut dyn Executor,
    unit: &str,
) -> Result<Vec<StepOutcome>, LoopError> {
    let Some(units) = ask(core, plan, project, executor, unit)? else {
        let waits = draft_in(project, "review_waits_batch", Role::Program, Some(unit), json!({}));
        core.record(waits)?;
        return Ok(Vec::new());
    };
    start(core, project, executor, &units)
}

/// The units whose latest hand-in still waits for its batch: no reviewer, rejection or status move followed.
fn waits(events: &[Recorded], project: &str) -> Vec<String> {
    let mut waiting = Vec::new();
    let ours = events.iter().map(Recorded::event).filter(|e| e.project == project);
    for e in ours {
        let Some(unit) = &e.unit else { continue };
        let begins = match e.kind.as_str() {
            "review_waits_batch" => true,
            "result_handed_in" | "batch_review_started" | "batch_review_rejected" | STATUS_KIND => false,
            "session_created" if e.who.role == Role::Reviewer => false,
            _ => continue,
        };
        waiting.retain(|other| other != unit);
        if begins {
            waiting.push(unit.clone());
        }
    }
    waiting
}

/// Starts the reviews of the waiting units that wait no longer, for one because a companion stopped running
/// without a hand-in. A rejected start records `batch_review_rejected` per unit, which ends the wait.
/// Nothing happens in an archived project (R-134).
pub(crate) fn review_waiting(
    core: &mut Core,
    plan: &PlanFile,
    project: &str,
    executor: &mut dyn Executor,
) -> Result<Vec<StepOutcome>, LoopError> {
    let mut outcomes = Vec::new();
    if !gives_out(project, core.events_after(0)) {
        return Ok(outcomes);
    }
    for unit in waits(core.events_after(0), project) {
        // An earlier group of this loop may have taken the unit.
        if !waits(core.events_after(0), project).contains(&unit) {
            continue;
        }
        let Some(units) = ask(core, plan, project, executor, &unit)? else {
            continue;
        };
        let answered = start(core, project, executor, &units)?;
        if let Some(StepOutcome::ReviewRejected { reason, .. }) = answered.first() {
            core.batch(|core| {
                for unit in &units {
                    let data = json!({"reason": reason});
                    let event = draft_in(project, "batch_review_rejected", Role::Program, Some(unit), data);
                    core.record(event)?;
                }
                Ok::<_, LoopError>(())
            })?;
        }
        outcomes.extend(answered);
    }
    Ok(outcomes)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::buildloop::{Signal, step};
    use crate::giveout::GiveOutInputs;
    use crate::linestart::ExecutorStart;
    use crate::pick::LoopContext;
    use crate::sessionexec::SessionExecutor;
    use crate::sessionexec::tests::StandIn;
    use crate::status::record_move_in;
    use crate::testdir::TestDir;
    use crate::unitdiff::UnitDiffError;
    use kapel_env::coderules::CodeRules;
    use kapel_journal::Recorded;
    use kapel_metrics::settings::Settings;
    use kapel_model::UnitStatus;
    use kapel_plan::{MoveProof, UsageReading, parse_plan};
    use kapel_sessions::SessionRecord;

    const PLAN: &str = r#"
wave = 1
item = [{ id = "P-001", title = "Item", parent = ["R-1"], wave = 1 }]
unit = [
  { id = "U-001", item = "P-001", title = "One", files = [], size = 10, what = "one" },
  { id = "U-002", item = "P-001", title = "Two", files = [], size = 10, what = "two" },
]
"#;

    #[test]
    fn a_group_gets_one_session_without_a_unit_or_one_rejection() -> Result<(), Box<dyn std::error::Error>> {
        for (name, folder) in [("started", None), ("rejected", Some("wt"))] {
            let dir = TestDir::new("batchstart", name)?;
            let mut core = Core::open(&dir.join("j.jsonl"))?;
            let units = ["U-001".to_string(), "U-002".to_string()];
            for unit in &units {
                let data = json!({"unit": unit, "commit": "c1"});
                core.record(draft_in("p", "result_handed_in", Role::Executor, Some(unit), data))?;
            }
            let stand_in = StandIn {
                folder: folder.map_or_else(|| dir.to_string_lossy().into_owned(), str::to_string),
                number: "S-2".into(),
                launched: Vec::new(),
                write_roots: 0,
                gifts: Vec::new(),
            };
            let plan = parse_plan(PLAN).map_err(|e| format!("{e:?}"))?;
            let rules = CodeRules::new(Vec::new()).map_err(|e| format!("{e:?}"))?;
            let mut executor = SessionExecutor::new(stand_in, "p".into(), plan, rules, None);
            let before = core.events_after(0).len();
            let outcomes = start(&mut core, "p", &mut executor, &units).map_err(|e| format!("{e:?}"))?;
            let recorded = core.events_after(0).iter().skip(before).map(|r| r.event());
            let recorded: Vec<_> = recorded.map(|e| (e.kind.as_str(), e.unit.as_deref())).collect();
            if folder.is_some() {
                assert_eq!(recorded, [("session_start_rejected", None)]);
                let rejected = outcomes.iter().map(|o| match o {
                    StepOutcome::ReviewRejected { unit, .. } => Some(unit.as_str()),
                    _ => None,
                });
                assert!(rejected.eq([Some("U-001"), Some("U-002")]), "{outcomes:?}");
                continue;
            }
            let started = units.clone().map(|unit| StepOutcome::ReviewStarted {
                unit,
                session: "S-2".into(),
            });
            assert_eq!(outcomes, started);
            let of_unit = |unit| ("batch_review_started", Some(unit));
            assert_eq!(
                recorded,
                [("session_created", None), of_unit("U-001"), of_unit("U-002")]
            );
            let last = core.events_after(0).last().ok_or("no event")?;
            assert_eq!(last.event().data, Some(json!({"session": "S-2"})));
        }
        Ok(())
    }

    /// Every unit's commit adds one line under tests; keeps the units of each batch reviewer asked for.
    struct Batching {
        reviewer: SessionRecord,
        batches: Vec<Vec<String>>,
        refusal: Option<&'static str>,
    }

    impl Executor for Batching {
        fn start(&mut self, unit: &str) -> Result<ExecutorStart, String> {
            let mut session = self.reviewer.clone();
            (session.number, session.role) = (unit.replace('U', "S"), Role::Executor);
            let device = session.device.clone();
            Ok(ExecutorStart { session, device })
        }

        fn review(&mut self, unit: &str, _events: &[Recorded]) -> Option<Result<SessionRecord, Rejected>> {
            self.batches.push(vec![unit.to_string()]);
            Some(match self.refusal {
                Some(reason) => Err(Rejected {
                    reason: reason.into(),
                    event: None,
                }),
                None => Ok(self.reviewer.clone()),
            })
        }

        fn unit_diff(&self, unit: &str, _commit: &str) -> Result<String, UnitDiffError> {
            Ok(format!(
                "--- /dev/null\n+++ b/m/tests/{unit}.rs\n@@ -0,0 +1 @@\n+fn f() {{}}\n"
            ))
        }

        fn batch_review(&mut self, units: &[String], _events: &[Recorded]) -> Option<Result<SessionRecord, Rejected>> {
            self.batches.push(units.to_vec());
            Some(Ok(self.reviewer.clone()))
        }
    }

    #[test]
    fn an_unreadable_diff_is_recorded_and_an_ordinary_refusal_is_not() -> Result<(), Box<dyn std::error::Error>> {
        let dir = TestDir::new("batchstart", "unreadable")?;
        let mut core = Core::open(&dir.join("j.jsonl"))?;
        let mut plan = parse_plan(PLAN).map_err(|e| format!("{e:?}"))?;
        let mut handed_in = draft_in("p", "result_handed_in", Role::Executor, Some("U-001"), json!({}));
        handed_in.commit = Some("c1".into());
        core.record(handed_in)?;
        let mut blind = crate::buildloop::tests::StandIn(None);
        review_handed_in(&mut core, &plan, "p", &mut blind, "U-001").map_err(|e| format!("{e:?}"))?;
        let last = core.events_after(0).last().ok_or("no event")?.event();
        assert_eq!(
            (last.kind.as_str(), last.unit.as_deref()),
            ("review_batch_unreadable", Some("U-001"))
        );
        let reason = "cannot run git: this executor reads no unit diffs";
        assert_eq!(last.data, Some(json!({"reason": reason})));
        plan.settings.small_review_lines = 0;
        let mut reviewer = crate::buildloop::tests::StandIn(None).start("U-001")?.session;
        reviewer.folder = dir.to_string_lossy().into_owned();
        reviewer.role = Role::Reviewer;
        let mut executor = Batching {
            reviewer,
            batches: Vec::new(),
            refusal: None,
        };
        let before = core.events_after(0).len();
        review_handed_in(&mut core, &plan, "p", &mut executor, "U-001").map_err(|e| format!("{e:?}"))?;
        // A group of one is an ordinary review: its session is of the unit.
        let recorded = core.events_after(0).iter().skip(before).map(Recorded::event);
        let recorded: Vec<_> = recorded.map(|e| (e.kind.as_str(), e.unit.as_deref())).collect();
        assert_eq!(recorded, [("session_created", Some("U-001"))]);
        assert_eq!(executor.batches, [["U-001"]]);
        Ok(())
    }

    #[test]
    fn the_first_hand_in_waits_and_the_second_starts_one_reviewer_for_both() -> Result<(), Box<dyn std::error::Error>> {
        let dir = TestDir::new("batchstart", "step")?;
        let mut core = Core::open(&dir.join("j.jsonl"))?;
        let files = PLAN.replacen("files = []", r#"files = ["m/tests/U-001.rs"]"#, 1);
        let plan = parse_plan(&files.replacen("files = []", r#"files = ["m/tests/U-002.rs"]"#, 1));
        let plan = plan.map_err(|e| format!("{e:?}"))?;
        let mut session = crate::buildloop::tests::StandIn(None).start("U-001")?.session;
        session.folder = dir.to_string_lossy().into_owned();
        let proof = MoveProof {
            merged: false,
            full_run_green: false,
        };
        for (unit, number) in [("U-001", "S-1"), ("U-002", "S-2")] {
            for to in [UnitStatus::InList, UnitStatus::Running] {
                record_move_in(&mut core, "p", unit, to, Role::Program, &proof).map_err(|e| format!("{e:?}"))?;
            }
            session.number = number.into();
            record_created_for(&mut core, &session, "p", unit)?;
        }
        session.number = "S-3".into();
        session.role = Role::Reviewer;
        let mut executor = Batching {
            reviewer: session,
            batches: Vec::new(),
            refusal: None,
        };
        let inputs = GiveOutInputs {
            base_tip: None,
            env_version_checked: true,
            known_requirements: Vec::new(),
        };
        let ctx = LoopContext {
            plan: &plan,
            project: "p",
            inputs: &inputs,
            settings: &Settings::default(),
            running_subcenters: &[],
            now_ms: 0,
        };
        let mut hand_in = |session: &str, unit: &str| {
            let before = core.events_after(0).len();
            let signal = Signal::HandedIn {
                session: session.into(),
                unit: unit.into(),
                commit: "c1".into(),
            };
            let reading = UsageReading { percent: 10 };
            let outcomes = step(&mut core, &ctx, &mut executor, reading, signal).map_err(|e| format!("{e:?}"))?;
            let recorded = core.events_after(0).iter().skip(before);
            let kinds: Vec<_> = recorded.map(|r| r.event().kind.clone()).collect();
            Ok::<_, String>((outcomes, kinds, executor.batches.clone()))
        };
        let accepted = |unit: &str| StepOutcome::HandedIn {
            unit: unit.into(),
            commit: "c1".into(),
        };
        let (outcomes, kinds, batches) = hand_in("S-1", "U-001")?;
        assert_eq!(outcomes, [accepted("U-001")]);
        assert_eq!(kinds, ["result_handed_in", "review_waits_batch"]);
        assert!(batches.is_empty(), "{batches:?}");
        let (outcomes, kinds, batches) = hand_in("S-2", "U-002")?;
        let started = |unit: &str| StepOutcome::ReviewStarted {
            unit: unit.into(),
            session: "S-3".into(),
        };
        assert_eq!(outcomes, [accepted("U-002"), started("U-001"), started("U-002")]);
        let batch = "batch_review_started";
        assert_eq!(kinds, ["result_handed_in", "session_created", batch, batch]);
        assert_eq!(batches, [["U-001", "U-002"]]);
        Ok(())
    }

    #[test]
    fn the_companion_ends_without_a_hand_in_and_the_waiting_unit_is_reviewed() -> Result<(), Box<dyn std::error::Error>>
    {
        for (name, refusal) in [("reviewed", None), ("refused", Some("no reviewer"))] {
            let dir = TestDir::new("batchstart", name)?;
            let mut core = Core::open(&dir.join("j.jsonl"))?;
            let mut text = PLAN.to_string();
            for unit in ["U-001", "U-002"] {
                let planned = format!(r#"check = "cargo test", files = ["m/tests/{unit}.rs"]"#);
                text = text.replacen("files = []", &planned, 1);
            }
            let plan = parse_plan(&text).map_err(|e| format!("{e:?}"))?;
            let mut reviewer = crate::buildloop::tests::StandIn(None).start("U-001")?.session;
            reviewer.folder = dir.to_string_lossy().into_owned();
            (reviewer.number, reviewer.role) = ("S-3".into(), Role::Reviewer);
            let mut executor = Batching {
                reviewer,
                batches: Vec::new(),
                refusal,
            };
            let inputs = GiveOutInputs {
                base_tip: Some("abc".into()),
                env_version_checked: true,
                known_requirements: vec!["R-1".into()],
            };
            let ctx = LoopContext {
                plan: &plan,
                project: "p",
                inputs: &inputs,
                settings: &Settings::default(),
                running_subcenters: &[],
                now_ms: 0,
            };
            let mut send = |core: &mut Core, signal| {
                let reading = UsageReading { percent: 10 };
                let done = step(core, &ctx, &mut executor, reading, signal);
                done.map_err(|e| format!("{e:?}"))
            };
            send(&mut core, Signal::Next)?;
            send(&mut core, Signal::Next)?;
            let hand_in = Signal::HandedIn {
                session: "S-001".into(),
                unit: "U-001".into(),
                commit: "c1".into(),
            };
            assert_eq!(send(&mut core, hand_in)?.len(), 1);
            let gone = Signal::NoHandIn { unit: "U-002".into() };
            let center = StepOutcome::NeedsCenter { unit: "U-002".into() };
            assert_eq!(send(&mut core, gone)?, [center]);
            let unit = "U-001".to_string();
            let answered = match refusal {
                None => StepOutcome::ReviewStarted {
                    unit,
                    session: "S-3".into(),
                },
                Some(reason) => StepOutcome::ReviewRejected {
                    unit,
                    reason: reason.into(),
                },
            };
            assert_eq!(send(&mut core, Signal::Next)?, [answered]);
            let recorded = core.events_after(0).len();
            let rejections = core.events_after(0).iter();
            let rejections = rejections.filter(|r| r.event().kind == "batch_review_rejected");
            assert_eq!(rejections.count(), usize::from(refusal.is_some()));
            assert_eq!(send(&mut core, Signal::Next)?, [StepOutcome::Idle]);
            assert_eq!(core.events_after(0).len(), recorded);
            assert_eq!(executor.batches, [["U-001"]]);
        }
        Ok(())
    }
}
