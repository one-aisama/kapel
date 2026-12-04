//! Starting one reviewer for a group of handed-in small units (R-057).

use crate::base::draft_in;
use crate::buildloop::{LoopError, StepOutcome, refuse_archived};
use crate::linestart::{Executor, Rejected};
use crate::session::{record_created, record_created_for};
use kapel_core::core::Core;
use kapel_model::Role;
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

#[cfg(test)]
mod tests {
    use super::*;
    use crate::sessionexec::SessionExecutor;
    use crate::sessionexec::tests::StandIn;
    use crate::testdir::TestDir;
    use kapel_env::coderules::CodeRules;
    use kapel_plan::parse_plan;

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
}
