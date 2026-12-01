//! The stored rules core checked again against the current rules and limit (R-085).

use crate::rulescore::RulesCore;
use crate::steplog::{principles, progress};
use crate::template::Step;
use kapel_env::coderules::CodeRules;
use kapel_env::rulescore::CoreCheck;
use kapel_journal::Recorded;
use kapel_metrics::Settings;

/// Why a passed Principles step cannot be checked again.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RecheckError {
    /// The step's event keeps no readable principles or no non-blank one (an empty list or only blank
    /// strings), so the core cannot be rebuilt: `record` never writes such an event.
    NoStoredPrinciples,
    /// No code rules were given and the built-in general set cannot be loaded (R-095).
    BuiltInRulesBroken,
}

/// Rebuilds the core from the journaled principles and the current code rules (`None` means the
/// built-in general set, as at the Principles step) and checks it against the current settings;
/// `None` while the Principles step is not passed. Only reads.
pub fn recheck_core(
    project: &str,
    events: &[Recorded],
    code_rules: Option<&CodeRules>,
    settings: &Settings,
) -> Result<Option<CoreCheck>, RecheckError> {
    if matches!(
        progress(project, events).next(),
        Some(Step::Description | Step::Principles)
    ) {
        return Ok(None);
    }
    let kept = principles(project, events).ok_or(RecheckError::NoStoredPrinciples)?;
    if kept.iter().all(|principle| principle.trim().is_empty()) {
        return Err(RecheckError::NoStoredPrinciples);
    }
    let core = RulesCore::for_template(&kept, code_rules).map_err(|_| RecheckError::BuiltInRulesBroken)?;
    Ok(Some(core.check(settings)))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::card::{ProjectKind, register};
    use crate::registry::registration_event;
    use crate::sample::Sample;
    use crate::stepcheck::Evidence;
    use crate::steplog::{record, rules_core, step_event};
    use kapel_env::class::{Class, Element, ElementKind, Topic};
    use kapel_env::coderules::{CodeRule, RuleScope};
    use kapel_env::package::{Package, Version};
    use kapel_journal::{Event, Journal, Who, read_all};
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

    /// Registers the new projects "p" and "r", writes the events through a journal and reads all back.
    fn journaled(name: &str, events: Vec<Event>) -> Result<Vec<Recorded>, Box<dyn std::error::Error>> {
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
        let registered = |number, project| -> Result<Event, Box<dyn std::error::Error>> {
            let reg = register(number, project, ProjectKind::New, &default).map_err(|e| format!("{e:?}"))?;
            Ok(registration_event(&reg, who())?)
        };
        let registrations = [registered(1, "p")?, registered(2, "r")?];
        let dir = std::env::temp_dir().join(format!("kapel-project-recheck-{name}-{}", std::process::id()));
        std::fs::create_dir_all(&dir)?;
        let path = dir.join("journal.jsonl");
        let _ = std::fs::remove_file(&path);
        let mut journal = Journal::open(&path)?;
        for event in registrations.into_iter().chain(events) {
            journal.append(event)?;
        }
        let read = read_all(&path)?.events;
        std::fs::remove_dir_all(&dir)?;
        Ok(read)
    }

    /// The sample's code rules with another text for the rules of one scope.
    fn with_text(sample: &Sample, scope: RuleScope, text: &str) -> Result<CodeRules, Box<dyn std::error::Error>> {
        let changed = |rule: &CodeRule| match rule.scope == scope {
            true => CodeRule {
                text: text.into(),
                ..rule.clone()
            },
            false => rule.clone(),
        };
        let rules = sample.code_rules.rules().iter().map(changed).collect();
        Ok(CodeRules::new(rules).map_err(|e| format!("{e:?}"))?)
    }

    #[test]
    fn the_stored_core_follows_the_current_rules_and_limit() -> Outcome {
        let mut sample = Sample::sound();
        let mut written = Vec::new();
        for evidence in sample.evidence().iter().take(2) {
            let events = journaled("steps", written.clone())?;
            let early = recheck_core("p", &events, Some(&sample.code_rules), &sample.settings);
            assert_eq!(early, Ok(None));
            written.push(record("p", &events, who(), evidence).map_err(|e| format!("{e:?}"))?);
        }
        let events = journaled("passed", written)?;
        let other = recheck_core("q", &events, Some(&sample.code_rules), &sample.settings);
        assert_eq!(other, Ok(None));
        let stepless = recheck_core("r", &events, Some(&sample.code_rules), &sample.settings);
        assert_eq!(stepless, Ok(None));
        assert_eq!(principles("r", &events), None);
        let lines = rules_core("p", &events).ok_or("no rules core")?.lines().count();
        let unchanged = recheck_core("p", &events, Some(&sample.code_rules), &sample.settings);
        assert_eq!(unchanged, Ok(Some(CoreCheck { lines, limit: 200 })));
        assert_eq!(unchanged.map(|check| check.map(|c| c.is_red())), Ok(Some(false)));

        for (limit, red) in [(lines - 1, true), (lines, false)] {
            let value = u64::try_from(limit)?;
            let changed = sample.settings.change("rules_core_limit", value, "center", "test", 1);
            assert_eq!(changed, Ok(()));
            let check = recheck_core("p", &events, Some(&sample.code_rules), &sample.settings);
            assert_eq!(check, Ok(Some(CoreCheck { lines, limit })));
            assert_eq!(check.map(|check| check.map(|c| c.is_red())), Ok(Some(red)));
        }

        let general = with_text(&sample, RuleScope::General, "one\ntwo\nthree")?;
        let longer = recheck_core("p", &events, Some(&general), &sample.settings);
        let expected = CoreCheck {
            lines: lines + 2,
            limit: lines,
        };
        assert_eq!(longer, Ok(Some(expected)));
        assert!(expected.is_red());
        let own = with_text(&sample, RuleScope::ProjectOnly, "one\ntwo\nthree")?;
        let same = recheck_core("p", &events, Some(&own), &sample.settings);
        assert_eq!(same, Ok(Some(CoreCheck { lines, limit: lines })));
        Ok(())
    }

    #[test]
    fn a_passed_step_without_principles_is_an_error() -> Outcome {
        let sample = Sample::sound();
        let done = [Step::Description, Step::Principles].map(|step| step_event("p", step, who()));
        let events = journaled("unkept", done.to_vec())?;
        let check = recheck_core("p", &events, Some(&sample.code_rules), &sample.settings);
        assert_eq!(check, Err(RecheckError::NoStoredPrinciples));
        Ok(())
    }

    #[test]
    fn stored_principles_need_a_non_blank_one() -> Outcome {
        let sample = Sample::sound();
        let rechecked = |name, list: &[&str]| -> Result<_, Box<dyn std::error::Error>> {
            let data = serde_json::json!({ "step": Step::Principles, "principles": list });
            let kept = Event {
                data: Some(data),
                ..step_event("p", Step::Principles, who())
            };
            let events = journaled(name, vec![step_event("p", Step::Description, who()), kept])?;
            Ok(recheck_core("p", &events, Some(&sample.code_rules), &sample.settings))
        };
        assert_eq!(rechecked("empty", &[])?, Err(RecheckError::NoStoredPrinciples));
        assert_eq!(
            rechecked("blank", &["", " \t\n"])?,
            Err(RecheckError::NoStoredPrinciples)
        );
        let mixed = rechecked("mixed", &[" ", "tests first"])?;
        let core = RulesCore::build(&["tests first".into()], &sample.code_rules);
        assert_eq!(mixed, Ok(Some(core.check(&sample.settings))));
        Ok(())
    }

    #[test]
    fn a_core_recorded_with_the_built_in_set_is_rechecked_with_it() -> Outcome {
        let sample = Sample::sound();
        let settings = Settings::default();
        let [description, ..] = sample.evidence();
        let built_in = Evidence::Principles {
            principles: &sample.principles,
            code_rules: None,
            settings: &settings,
        };
        let mut written = Vec::new();
        for evidence in [description, built_in] {
            let events = journaled("built-in-steps", written.clone())?;
            written.push(record("p", &events, who(), &evidence).map_err(|e| format!("{e:?}"))?);
        }
        let events = journaled("built-in-passed", written)?;
        let lines = rules_core("p", &events).ok_or("no rules core")?.lines().count();
        let check = recheck_core("p", &events, None, &settings);
        assert_eq!(check, Ok(Some(CoreCheck { lines, limit: 200 })));
        assert_eq!(check.map(|check| check.map(|c| c.is_red())), Ok(Some(false)));
        Ok(())
    }
}
