//! The step that starts the separate review of weakened tests of a change (R-054, R-057).

use crate::base::draft_in;
use crate::buildloop::{LoopError, StepOutcome, refuse_archived};
use crate::linestart::{Executor, Rejected};
use crate::session::record_created_for;
use kapel_core::core::Core;
use kapel_model::Role;
use serde_json::json;

/// Asks the executor for a fresh reviewer of the `findings` and records the start.
/// An archived project records nothing (R-134); a rejection records its event, if any.
pub(crate) fn start_weakening_review(
    core: &mut Core,
    project: &str,
    executor: &mut dyn Executor,
    unit: String,
    commit: String,
    findings: &[String],
) -> Result<StepOutcome, LoopError> {
    refuse_archived(core, project)?;
    match executor.weakening_review(&unit, findings, core.events_after(0)) {
        Some(Ok(record)) => {
            record_created_for(core, &record, project, &unit)?;
            let session = record.number;
            let data = json!({"session": session, "commit": commit});
            let mut event = draft_in(project, "weakening_review_started", Role::Program, Some(&unit), data);
            event.commit = Some(commit);
            core.record(event)?;
            Ok(StepOutcome::ReviewStarted { unit, session })
        }
        Some(Err(Rejected { reason, event })) => {
            if let Some(event) = event {
                let event = event.into_event(core.next_seq()?);
                core.append(event)?;
            }
            Ok(StepOutcome::ReviewRejected { unit, reason })
        }
        None => Ok(StepOutcome::ReviewRejected {
            unit,
            reason: "this executor starts no reviewers".into(),
        }),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::buildloop::{Signal, step};
    use crate::giveout::GiveOutInputs;
    use crate::pick::LoopContext;
    use crate::sessionexec::SessionExecutor;
    use crate::sessionexec::tests::StandIn;
    use crate::testdir::TestDir;
    use kapel_env::coderules::CodeRules;
    use kapel_metrics::settings::Settings;
    use kapel_plan::{UsageReading, parse_plan};

    const PLAN: &str = r#"
wave = 1
item = [{ id = "P-001", title = "Item", parent = ["R-1"], wave = 1 }]
unit = [{ id = "U-001", item = "P-001", title = "One", files = [], size = 10, what = "one" }]
"#;

    /// The outcomes of a step and the kind and unit of each event it recorded.
    type Recording = (Vec<StepOutcome>, Vec<(String, Option<String>)>);

    /// Starts the review in `folder` after a hand-in of `c1`.
    fn review_in(name: &str, folder: &str) -> Result<Recording, Box<dyn std::error::Error>> {
        let dir = TestDir::new("weakreview", name)?;
        let mut core = Core::open(&dir.join("j.jsonl"))?;
        let data = json!({"unit": "U-001", "commit": "c1"});
        core.record(draft_in("p", "result_handed_in", Role::Executor, Some("U-001"), data))?;
        let plan = parse_plan(PLAN).map_err(|e| format!("{e:?}"))?;
        let rules = CodeRules::new(Vec::new()).map_err(|e| format!("{e:?}"))?;
        let stand_in = StandIn {
            folder: folder.replace("TMP", &dir.to_string_lossy()),
            number: "S-2".into(),
            launched: Vec::new(),
            write_roots: 0,
            gifts: Vec::new(),
        };
        let mut executor = SessionExecutor::new(stand_in, "p".into(), plan.clone(), rules, None);
        let inputs = GiveOutInputs {
            base_tip: None,
            env_version_checked: true,
            known_requirements: Vec::new(),
        };
        let settings = Settings::default();
        let ctx = LoopContext {
            plan: &plan,
            project: "p",
            inputs: &inputs,
            settings: &settings,
            running_subcenters: &[],
            now_ms: 0,
        };
        let signal = Signal::WeakeningReview {
            unit: "U-001".into(),
            commit: "c1".into(),
            findings: vec!["test x deleted".into()],
        };
        let before = core.events_after(0).len();
        let outcomes =
            step(&mut core, &ctx, &mut executor, UsageReading { percent: 10 }, signal).map_err(|e| format!("{e:?}"))?;
        let kinds = core
            .events_after(0)
            .iter()
            .skip(before)
            .map(|r| (r.event().kind.clone(), r.event().unit.clone()))
            .collect();
        Ok((outcomes, kinds))
    }

    #[test]
    fn a_started_review_records_the_session_and_the_start_with_its_commit() -> Result<(), Box<dyn std::error::Error>> {
        let (outcomes, kinds) = review_in("started", "TMP")?;
        let started = StepOutcome::ReviewStarted {
            unit: "U-001".into(),
            session: "S-2".into(),
        };
        assert_eq!(outcomes, [started]);
        let of_unit = |kind: &str| (kind.to_string(), Some("U-001".to_string()));
        assert_eq!(kinds, ["session_created", "weakening_review_started"].map(of_unit));
        Ok(())
    }

    #[test]
    fn a_rejected_review_records_the_rejection() -> Result<(), Box<dyn std::error::Error>> {
        let (outcomes, kinds) = review_in("rejected", "wt")?;
        assert!(matches!(outcomes.as_slice(), [StepOutcome::ReviewRejected { .. }]));
        let kinds: Vec<_> = kinds.iter().map(|(kind, _)| kind.as_str()).collect();
        assert_eq!(kinds, ["session_start_rejected"]);
        Ok(())
    }
}
