//! Template steps kept in the journal: the step event, progress and recording (R-109).

use crate::baselinelog::current;
use crate::card::ProjectKind;
use crate::registry::registry;
use crate::rulescore::RulesCore;
use crate::rulessource::RulesSource;
use crate::stepcheck::{Evidence, StepError, advance};
use crate::template::{Progress, Step};
use kapel_journal::{Event, Recorded, Who};
use serde::Deserialize;

const STEP_DONE: &str = "project_step_done";
const CREATED: &str = "project_created";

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
    replay(project, events).progress
}

/// The number kept by the base version step event that `progress` counts.
pub fn first_baseline(project: &str, events: &[Recorded]) -> Option<u32> {
    replay(project, events).baseline
}

/// The current baseline: the latest made one, else the number of the counted base version step event.
pub fn baseline(project: &str, events: &[Recorded]) -> Option<u32> {
    current(project, events)
}

/// The rules core kept by the Principles step event that `progress` counts.
pub fn rules_core(project: &str, events: &[Recorded]) -> Option<String> {
    replay(project, events).rules_core
}

/// The principles the rules core was built from, kept by the same event as `rules_core`.
pub fn principles(project: &str, events: &[Recorded]) -> Option<Vec<String>> {
    replay(project, events).principles
}

/// The set that core was built from, kept by the same event as `rules_core`; None also for an unreadable value.
pub fn rules_source(project: &str, events: &[Recorded]) -> Option<RulesSource> {
    replay(project, events).rules_source
}

/// What the step events give: the progress and what its counted events keep.
#[derive(Default)]
struct Replay {
    progress: Progress,
    baseline: Option<u32>,
    rules_core: Option<String>,
    principles: Option<Vec<String>>,
    rules_source: Option<RulesSource>,
}

/// Folds the step events of the project.
fn replay(project: &str, events: &[Recorded]) -> Replay {
    let mut replayed = Replay::default();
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
        let kept = |key| event.data.as_ref().and_then(|data| data.get(key));
        if let Some(Ok(step)) = kept("step").map(Step::deserialize) {
            // A step out of order or repeated is refused and changes nothing.
            if replayed.progress.complete(step).is_err() {
                continue;
            }
            if step == Step::BaseVersion {
                replayed.baseline = kept("baseline")
                    .and_then(serde_json::Value::as_u64)
                    .and_then(|number| u32::try_from(number).ok());
            }
            if step == Step::Principles {
                let core = kept("core").and_then(serde_json::Value::as_str);
                replayed.rules_core = core.map(str::to_string);
                replayed.principles = kept("principles").and_then(|list| Vec::deserialize(list).ok());
                replayed.rules_source = RulesSource::read(kept("rules_source"));
            }
        }
    }
    replayed
}

/// Why a step is not recorded.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum RecordStepError {
    NotRegistered,
    /// An existing project that the program did not add: the template is not run for it.
    ExistingProject,
    Step(StepError),
    /// The structure is tied to another baseline than the one the journal keeps.
    OtherBaseline,
}

/// Checks the next step of the project's template; returns the event for the caller to append.
/// The project is a new one, or an existing one added by the program: its `project_created` event is in the journal.
pub fn record(project: &str, events: &[Recorded], who: Who, evidence: &Evidence) -> Result<Event, RecordStepError> {
    let registered = registry(events).into_iter().find(|reg| reg.card.name == project);
    let added = || {
        let mut all = events.iter().map(Recorded::event);
        all.any(|event| event.kind == CREATED && event.project == project)
    };
    match registered.map(|reg| reg.card.kind) {
        None => Err(RecordStepError::NotRegistered),
        Some(ProjectKind::Existing) if !added() => Err(RecordStepError::ExistingProject),
        Some(ProjectKind::New | ProjectKind::Existing) => {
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
            if let Evidence::Principles {
                principles, code_rules, ..
            } = *evidence
            {
                let core = RulesCore::for_template(principles, code_rules.map(|own| own.rules()))
                    .map_err(|_| RecordStepError::Step(StepError::BuiltInRulesBroken))?;
                let source = RulesSource::of(code_rules);
                event.data = Some(serde_json::json!({
                    "step": step, "core": core.text(), "principles": principles, "rules_source": source,
                }));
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
    use kapel_env::generalrules::general_code_rules;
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

    /// The event the program writes when it adds a project.
    fn created(name: &str) -> Event {
        Event {
            kind: CREATED.to_string(),
            data: None,
            ..step_event(name, Step::Description, who())
        }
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
        // The creation event of another project does not count for "old".
        let written = vec![registered(1, "old", ProjectKind::Existing)?, created("other")];
        let events = journaled("refusals", written)?;
        let sample = Sample::sound();
        let [first, ..] = sample.evidence();
        let unknown = record("p", &events, who(), &first);
        assert_eq!(unknown, Err(RecordStepError::NotRegistered));
        let existing = record("old", &events, who(), &first);
        assert_eq!(existing, Err(RecordStepError::ExistingProject));
        Ok(())
    }

    #[test]
    fn record_accepts_an_existing_project_added_by_the_program() -> Outcome {
        let mut written = vec![created("old"), registered(1, "old", ProjectKind::Existing)?];
        let sample = Sample::sound();
        for evidence in sample.evidence().iter().take(2) {
            let events = journaled("added", written.clone())?;
            written.push(record("old", &events, who(), evidence).map_err(|e| format!("{e:?}"))?);
        }
        let events = journaled("added-kept", written)?;
        assert_eq!(progress("old", &events).next(), Some(Step::Requirements));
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
        assert_eq!(advance(&mut advanced, &principles), Err(over.clone()));
        assert_eq!(advanced, before);
        let refused = record("p", &events, who(), &principles);
        assert_eq!(refused, Err(RecordStepError::Step(over.clone())));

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
    fn the_journal_keeps_the_rules_core_without_project_only_rules() -> Outcome {
        let mut sample = Sample::sound();
        let mut rules = sample.code_rules.rules().to_vec();
        for rule in &mut rules {
            rule.text = format!("text of {}", rule.id);
        }
        sample.code_rules = CodeRules::new(rules).map_err(|e| format!("{e:?}"))?;
        // "r" is registered before the steps of "p", so those come after its registration too.
        let mut written = vec![
            registered(1, "p", ProjectKind::New)?,
            registered(2, "r", ProjectKind::New)?,
        ];
        for evidence in sample.evidence().iter().take(2) {
            let events = journaled("core-kept", written.clone())?;
            assert_eq!(rules_core("p", &events), None);
            written.push(record("p", &events, who(), evidence).map_err(|e| format!("{e:?}"))?);
        }
        let events = journaled("core-kept", written.clone())?;
        let core = rules_core("p", &events).ok_or("no rules core")?;
        for held in ["tests first", "general-rule", "text of general-rule"] {
            assert!(core.contains(held), "{held}");
        }
        for absent in ["own-rule", "text of own-rule"] {
            assert!(!core.contains(absent), "{absent}");
        }
        assert_eq!(rules_core("q", &events), None);
        assert_eq!(rules_core("r", &events), None);

        let data = serde_json::json!({ "step": Step::Principles, "core": "other" });
        let repeated = Event {
            data: Some(data),
            ..step_event("p", Step::Principles, who())
        };
        written.push(repeated.clone());
        let events = journaled("core-repeated", written.clone())?;
        assert_eq!(rules_core("p", &events), Some(core));
        // The counted event is now one without a core.
        written.splice(3..4, [step_event("p", Step::Principles, who())]);
        let events = journaled("core-missing", written)?;
        assert_eq!(rules_core("p", &events), None);
        Ok(())
    }

    #[test]
    fn without_own_rules_the_principles_step_builds_the_core_with_the_built_in_set() -> Outcome {
        let written = vec![
            registered(1, "p", ProjectKind::New)?,
            step_event("p", Step::Description, who()),
        ];
        let events = journaled("built-in-core", written.clone())?;
        let mut sample = Sample::sound();
        let built_in = general_code_rules().map_err(|e| format!("{e:?}"))?;
        let expected = RulesCore::build(&sample.principles, &built_in);
        let evidence = Evidence::Principles {
            principles: &sample.principles,
            code_rules: None,
            settings: &sample.settings,
        };
        assert!(evidence.passes());
        let event = record("p", &events, who(), &evidence).map_err(|e| format!("{e:?}"))?;
        let source = event.data.as_ref().and_then(|data| data.get("rules_source"));
        assert_eq!(source, Some(&serde_json::json!({ "set": "built_in" })));
        let events = journaled("built-in-core-kept", [written.clone(), vec![event]].concat())?;
        assert_eq!(rules_core("p", &events).as_deref(), Some(expected.text()));

        let lines = expected.check(&sample.settings).lines;
        let limit = lines - 1;
        sample
            .settings
            .change("rules_core_limit", u64::try_from(limit)?, "center", "test", 1)
            .map_err(|e| format!("{e:?}"))?;
        let evidence = Evidence::Principles {
            principles: &sample.principles,
            code_rules: None,
            settings: &sample.settings,
        };
        assert!(!evidence.passes());
        let events = journaled("built-in-core-over", written)?;
        let over = StepError::CoreOverLimit(CoreCheck { lines, limit });
        let refused = record("p", &events, who(), &evidence);
        assert_eq!(refused, Err(RecordStepError::Step(over)));
        Ok(())
    }

    #[test]
    fn the_journal_keeps_the_principles_of_the_rules_core() -> Outcome {
        let mut sample = Sample::sound();
        sample.principles = vec!["tests first\n\nthen the code".into(), "small units".into()];
        let [first, second, ..] = sample.evidence();
        let mut written = vec![registered(1, "p", ProjectKind::New)?];
        let events = journaled("principles-early", written.clone())?;
        written.push(record("p", &events, who(), &first).map_err(|e| format!("{e:?}"))?);
        let events = journaled("principles-before", written.clone())?;
        assert_eq!(principles("p", &events), None);
        written.push(record("p", &events, who(), &second).map_err(|e| format!("{e:?}"))?);
        let events = journaled("principles-kept", written.clone())?;
        assert_eq!(principles("p", &events), Some(sample.principles.clone()));

        let counted = |data| Event {
            data: Some(data),
            ..step_event("p", Step::Principles, who())
        };
        written.push(counted(
            serde_json::json!({ "step": Step::Principles, "principles": ["other"] }),
        ));
        let events = journaled("principles-repeated", written.clone())?;
        assert_eq!(principles("p", &events), Some(sample.principles.clone()));

        for data in [
            serde_json::json!({ "step": Step::Principles, "core": "x" }),
            serde_json::json!({ "step": Step::Principles, "principles": ["tests first", 1] }),
        ] {
            // The replaced event is the counted one; the repeated one stays after it.
            written.splice(2..3, [counted(data)]);
            let events = journaled("principles-broken", written.clone())?;
            assert_eq!(progress("p", &events).next(), Some(Step::Requirements));
            assert_eq!(principles("p", &events), None);
        }
        Ok(())
    }

    #[test]
    fn the_journal_keeps_the_source_of_the_rules_core() -> Outcome {
        let sample = Sample::sound();
        let written = vec![
            registered(1, "p", ProjectKind::New)?,
            step_event("p", Step::Description, who()),
        ];
        let events = journaled("source-before", written.clone())?;
        assert_eq!(rules_source("p", &events), None);
        let built_in = Evidence::Principles {
            principles: &sample.principles,
            code_rules: None,
            settings: &sample.settings,
        };
        let own = RulesSource::Own {
            name: "sample-rules".into(),
        };
        let own_evidence = sample.principles_evidence(&sample.principles);
        for (evidence, source) in [(built_in, RulesSource::BuiltIn), (own_evidence, own)] {
            let event = record("p", &events, who(), &evidence).map_err(|e| format!("{e:?}"))?;
            let events = journaled("source-kept", [written.clone(), vec![event]].concat())?;
            assert_eq!(rules_source("p", &events), Some(source));
        }

        let counted = |data| Event {
            data: Some(data),
            ..step_event("p", Step::Principles, who())
        };
        let repeated = counted(serde_json::json!({
            "step": Step::Principles, "rules_source": { "set": "own", "name": "other" },
        }));
        let broken = serde_json::json!({ "step": Step::Principles, "rules_source": null });
        for (first, source) in [
            (step_event("p", Step::Principles, who()), Some(RulesSource::BuiltIn)),
            (counted(broken), None),
        ] {
            let events = [written.clone(), vec![first, repeated.clone()]].concat();
            let events = journaled("source-counted", events)?;
            assert_eq!(rules_source("p", &events), source);
        }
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
                let made = crate::baselinelog::event("p", who.clone(), &events, "other", "what", "why");
                journal.append(made.map_err(|e| format!("{e:?}"))?)?;
                let events = read_all(&path)?.events;
                assert_eq!(baseline("p", &events), Some(2));
                let mut structure = sample.structure.clone();
                structure.tie(1);
                let old = Evidence::Structure {
                    structure: &structure,
                    baseline: 1,
                };
                let refused = record("p", &events, who.clone(), &old);
                assert_eq!(refused, Err(RecordStepError::OtherBaseline));
                structure.tie(2);
                let current = Evidence::Structure {
                    structure: &structure,
                    baseline: 2,
                };
                let event = record("p", &events, who.clone(), &current).map_err(|e| format!("{e:?}"))?;
                journal.append(event)?;
                continue;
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
