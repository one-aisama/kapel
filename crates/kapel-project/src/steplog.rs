//! Template steps kept in the journal: the step event, progress and recording (R-109).

use crate::card::ProjectKind;
use crate::registry::registry;
use crate::stepcheck::{Evidence, StepError, advance};
use crate::template::{Progress, Step};
use kapel_journal::{Event, Recorded, Who};
use serde::Deserialize;

const STEP_DONE: &str = "project_step_done";

/// Builds the event of a passed step with `seq` 0; `Journal::append` assigns no number and writes `seq` as given.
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
    use crate::card::register;
    use crate::registry::registration_event;
    use crate::sample::Sample;
    use crate::template::OrderError;
    use kapel_env::class::{Class, Element, ElementKind, Topic};
    use kapel_env::coderules::{CodeRules, RuleScope};
    use kapel_env::package::{Package, Version};
    use kapel_env::rulescore::CoreCheck;
    use kapel_journal::{Journal, read_all};
    use kapel_model::Role;

    type Outcome = Result<(), Box<dyn std::error::Error>>;

    fn who() -> Who {
        Who {
            role: Role::Program,
            session: None,
            env: None,
            model: None,
        }
    }

    /// The registration event of a project, under the given number.
    fn registered(number: u32, name: &str, kind: ProjectKind) -> Result<Event, Box<dyn std::error::Error>> {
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
        let reg = register(number, name, kind, &default).map_err(|e| format!("{e:?}"))?;
        Ok(registration_event(&reg, who())?)
    }

    /// Writes the events through a journal in a temp folder and reads them back.
    fn journaled(name: &str, events: Vec<Event>) -> Result<Vec<Recorded>, Box<dyn std::error::Error>> {
        let dir = std::env::temp_dir().join(format!("kapel-project-{name}-{}", std::process::id()));
        std::fs::create_dir_all(&dir)?;
        let path = dir.join("journal.jsonl");
        let _ = std::fs::remove_file(&path);
        let mut journal = Journal::open(&path)?;
        for event in events {
            journal.append(event)?;
        }
        let read = read_all(&path)?.events;
        std::fs::remove_dir_all(&dir)?;
        Ok(read)
    }

    #[test]
    fn record_refuses_an_unknown_and_an_existing_project() -> Outcome {
        let events = journaled("refusals", vec![registered(1, "old", ProjectKind::Existing)?])?;
        let sample = Sample::sound();
        let [first, ..] = sample.evidence();
        let unknown = record("p", &events, who(), &first);
        assert_eq!(unknown, Err(RecordStepError::NotRegistered));
        let existing = record("old", &events, who(), &first);
        assert_eq!(existing, Err(RecordStepError::ExistingProject));
        Ok(())
    }

    #[test]
    fn progress_ignores_foreign_early_broken_and_disordered_step_events() -> Outcome {
        let done = |step| step_event("p", step, who());
        let with_data = |step, data| Event { data, ..done(step) };
        let based = |number: u32| {
            let data = serde_json::json!({ "step": Step::BaseVersion, "baseline": number });
            with_data(Step::BaseVersion, Some(data))
        };
        let mut written = vec![
            registered(1, "q", ProjectKind::New)?,
            done(Step::Description),
            registered(2, "p", ProjectKind::New)?,
            step_event("q", Step::Description, who()),
            with_data(Step::Description, None),
            with_data(Step::Description, Some(serde_json::json!({ "other": 1 }))),
            with_data(Step::Description, Some(serde_json::json!({ "step": "unknown" }))),
            done(Step::Principles),
            based(7),
        ];
        let events = journaled("ignored", written.clone())?;
        assert_eq!(progress("p", &events), Progress::default());
        assert_eq!(baseline("p", &events), None);

        written.extend([
            done(Step::Description),
            done(Step::Description),
            done(Step::Requirements),
            done(Step::Principles),
        ]);
        let events = journaled("disordered", written.clone())?;
        assert_eq!(progress("p", &events).next(), Some(Step::Requirements));

        written.extend([
            done(Step::Requirements),
            done(Step::ViewConfirmation),
            based(1),
            based(2),
        ]);
        let events = journaled("repeated", written)?;
        assert_eq!(progress("p", &events).next(), Some(Step::Stack));
        assert_eq!(baseline("p", &events), Some(1));
        Ok(())
    }

    #[test]
    fn the_principles_step_is_refused_while_the_rules_core_is_over_its_limit() -> Outcome {
        let written = vec![
            registered(1, "p", ProjectKind::New)?,
            step_event("p", Step::Description, who()),
        ];
        let events = journaled("core-limit", written)?;
        let before = progress("p", &events);
        let mut sample = Sample::sound();
        // The principle, a blank, the heading, a blank, the general rule's id and its text.
        sample
            .settings
            .change("rules_core_limit", 5, "center", "test", 1)
            .unwrap();
        let [_, principles, ..] = sample.evidence();
        let over = StepError::CoreOverLimit(CoreCheck { lines: 6, limit: 5 });
        let mut advanced = before.clone();
        assert!(!principles.passes());
        assert_eq!(advance(&mut advanced, &principles), Err(over));
        assert_eq!(advanced, before);
        let refused = record("p", &events, who(), &principles);
        assert_eq!(refused, Err(RecordStepError::Step(over)));

        sample
            .settings
            .change("rules_core_limit", 6, "center", "test", 2)
            .unwrap();
        let [_, at_limit, ..] = sample.evidence();
        assert_eq!(advance(&mut advanced, &at_limit), Ok(Step::Principles));
        assert!(record("p", &events, who(), &at_limit).is_ok());

        let mut rules = sample.code_rules.rules().to_vec();
        for rule in rules.iter_mut().filter(|rule| rule.scope == RuleScope::ProjectOnly) {
            rule.text = "placeholder line\n".repeat(50);
        }
        sample.code_rules = CodeRules::new(rules).unwrap();
        let [_, long_own_rule, ..] = sample.evidence();
        assert!(record("p", &events, who(), &long_own_rule).is_ok());

        sample
            .settings
            .change("rules_core_limit", 5, "center", "test", 3)
            .unwrap();
        let [_, lowered, ..] = sample.evidence();
        assert_eq!(record("p", &events, who(), &lowered), Err(RecordStepError::Step(over)));
        sample
            .settings
            .change("rules_core_limit", 7, "center", "test", 4)
            .unwrap();
        let [_, raised, ..] = sample.evidence();
        assert!(record("p", &events, who(), &raised).is_ok());
        Ok(())
    }

    #[test]
    fn a_new_project_journals_nine_steps_in_order_and_refuses_a_skip() -> Result<(), Box<dyn std::error::Error>> {
        let who = who();
        let dir = std::env::temp_dir().join(format!("kapel-project-steplog-{}", std::process::id()));
        std::fs::create_dir_all(&dir)?;
        let path = dir.join("journal.jsonl");
        let _ = std::fs::remove_file(&path);
        let mut journal = Journal::open(&path)?;
        journal.append(registered(1, "p", ProjectKind::New)?)?;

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
