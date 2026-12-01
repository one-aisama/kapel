//! Template steps kept in the journal: the step event, progress and recording (R-109).

use crate::card::ProjectKind;
use crate::registry::registry;
use crate::stepcheck::{Evidence, StepError, advance};
use crate::template::{Progress, Step};
use kapel_journal::{Event, Recorded, Who};
use serde::Deserialize;

const STEP_DONE: &str = "project_step_done";

/// Builds the event of a passed step; the journal writer sets `seq`.
pub fn step_event(project: &str, step: Step, who: Who) -> Event {
    Event {
        seq: 0,
        kind: STEP_DONE.to_string(),
        project: project.to_string(),
        who,
        unit: None,
        attempt: None,
        run: None,
        device: None,
        commit: None,
        package_version: None,
        outcome: None,
        cause: None,
        data: Some(serde_json::json!({ "step": step })),
    }
}

/// The project's template progress: its step events after its registration, in order.
pub fn progress(project: &str, events: &[Recorded]) -> Progress {
    replay(project, events).0
}

/// The number kept by the base version step event that `progress` counts.
pub fn baseline(project: &str, events: &[Recorded]) -> Option<u32> {
    replay(project, events).1
}

/// Folds the step events into the progress and the number of the counted base version.
fn replay(project: &str, events: &[Recorded]) -> (Progress, Option<u32>) {
    let mut baseline = None;
    let mut progress = Progress::default();
    let after_registration = events
        .iter()
        .skip_while(|event| {
            !registry(std::slice::from_ref(*event))
                .iter()
                .any(|reg| reg.card.name == project)
        })
        .map(Recorded::event)
        .filter(|event| event.kind == STEP_DONE && event.project == project);
    for event in after_registration {
        let step = event.data.as_ref().and_then(|data| data.get("step"));
        if let Some(Ok(step)) = step.map(Step::deserialize) {
            // A step out of order or repeated is refused and changes nothing.
            if progress.complete(step).is_ok() && step == Step::BaseVersion {
                let number = event.data.as_ref().and_then(|data| data.get("baseline"));
                baseline = number
                    .and_then(serde_json::Value::as_u64)
                    .and_then(|number| u32::try_from(number).ok());
            }
        }
    }
    (progress, baseline)
}

/// Why a step is not recorded.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RecordStepError {
    NotRegistered,
    /// The template is for new projects only.
    ExistingProject,
    Step(StepError),
    /// The structure is tied to another baseline than the one the journal keeps.
    OtherBaseline,
}

/// Checks the next step of a new project; returns the event for the caller to append.
pub fn record(project: &str, events: &[Recorded], who: Who, evidence: &Evidence) -> Result<Event, RecordStepError> {
    let registered = registry(events).into_iter().find(|reg| reg.card.name == project);
    match registered.map(|reg| reg.card.kind) {
        None => Err(RecordStepError::NotRegistered),
        Some(ProjectKind::Existing) => Err(RecordStepError::ExistingProject),
        Some(ProjectKind::New) => {
            let step = advance(&mut progress(project, events), evidence).map_err(RecordStepError::Step)?;
            if let Evidence::Structure { baseline: tied, .. } = *evidence
                && baseline(project, events) != Some(tied)
            {
                return Err(RecordStepError::OtherBaseline);
            }
            let mut event = step_event(project, step, who);
            if let Evidence::BaseVersion { number, .. } = *evidence {
                event.data = Some(serde_json::json!({ "step": step, "baseline": number }));
            }
            Ok(event)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::registry::{register_next, registration_event};
    use crate::sample::Sample;
    use crate::template::OrderError;
    use kapel_env::class::{Class, Element, ElementKind, Topic};
    use kapel_env::package::{Package, Version};
    use kapel_journal::{Journal, read_all};
    use kapel_model::Role;

    #[test]
    fn a_new_project_journals_nine_steps_in_order_and_refuses_a_skip() -> Result<(), Box<dyn std::error::Error>> {
        let default = Package {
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
        let reg = register_next(&[], "p", ProjectKind::New, &default).map_err(|e| format!("{e:?}"))?;
        let who = Who {
            role: Role::Program,
            session: None,
            env: None,
            model: None,
        };
        let dir = std::env::temp_dir().join(format!("kapel-project-steplog-{}", std::process::id()));
        std::fs::create_dir_all(&dir)?;
        let path = dir.join("journal.jsonl");
        let _ = std::fs::remove_file(&path);
        let mut journal = Journal::open(&path)?;
        journal.append(registration_event(&reg, who.clone())?)?;

        let sample = Sample::sound();
        for (index, evidence) in sample.evidence().iter().enumerate() {
            let events = read_all(&path)?.events;
            if let Some(later) = sample.evidence().get(index + 1) {
                let expected = evidence.step();
                let skipped = StepError::Order(OrderError::Skipped { expected });
                let refused = record("p", &events, who.clone(), later);
                assert_eq!(refused, Err(RecordStepError::Step(skipped)));
            }
            if evidence.step() == Step::Structure {
                assert_eq!(baseline("p", &events), Some(1));
                let mut structure = sample.structure.clone();
                structure.tie(2);
                let other = Evidence::Structure {
                    structure: &structure,
                    baseline: 2,
                };
                let refused = record("p", &events, who.clone(), &other);
                assert_eq!(refused, Err(RecordStepError::OtherBaseline));
            }
            let event = record("p", &events, who.clone(), evidence).map_err(|e| format!("{e:?}"))?;
            journal.append(event)?;
        }
        let events = read_all(&path)?.events;
        std::fs::remove_dir_all(&dir)?;

        let steps: Vec<Step> = events
            .iter()
            .map(Recorded::event)
            .filter(|event| event.kind == "project_step_done")
            .filter_map(|event| event.data.as_ref())
            .map(|data| Step::deserialize(&data["step"]))
            .collect::<Result<_, _>>()?;
        assert_eq!(steps, Step::all());
        let position = |wanted| steps.iter().position(|step| *step == wanted);
        assert!(position(Step::Stack) > position(Step::BaseVersion));
        assert_eq!(progress("p", &events).next(), None);
        Ok(())
    }
}
