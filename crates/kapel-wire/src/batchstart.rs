//! Starting one reviewer for a group of handed-in small units (R-057).

use crate::base::draft_in;
use crate::buildloop::{LoopError, StepOutcome, refuse_archived};
use crate::linestart::{Executor, Rejected};
use crate::session::{record_created, record_created_for};
use crate::smallreview::{SmallReview, small_review};
use kapel_core::core::Core;
use kapel_model::Role;
use kapel_plan::PlanFile;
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
/// batch review, for one because its diff is not read, is reviewed alone.
fn ask(core: &Core, plan: &PlanFile, project: &str, executor: &dyn Executor, unit: &str) -> Option<Vec<String>> {
    let diff = |unit: &str, commit: &str| executor.unit_diff(unit, commit);
    match small_review(plan, core.events_after(0), project, unit, &diff) {
        Ok(SmallReview::Wait) => None,
        Ok(SmallReview::Group(group)) => Some(group.into_iter().map(|u| u.id).collect()),
        Err(_) => Some(vec![unit.to_string()]),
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
    let Some(units) = ask(core, plan, project, executor, unit) else {
        let waits = draft_in(project, "review_waits_batch", Role::Program, Some(unit), json!({}));
        core.record(waits)?;
        return Ok(Vec::new());
    };
    start(core, project, executor, &units)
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
    }

    impl Executor for Batching {
        fn start(&mut self, _unit: &str) -> Result<ExecutorStart, String> {
            Err("no executor starts here".into())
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
}
