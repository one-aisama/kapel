//! The stored rules core checked again against the current rules and limit (R-085).

use crate::rulescore::RulesCore;
use crate::rulessource::{OwnRules, RulesSource};
use crate::steplog::{principles, progress, rules_source};
use crate::template::Step;
use kapel_env::rulescore::CoreCheck;
use kapel_journal::Recorded;
use kapel_metrics::Settings;

/// Why a passed Principles step cannot be checked again.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RecheckError {
    /// The step's event keeps no readable principles or no non-blank one (an empty list or only blank
    /// strings), so the core cannot be rebuilt: `record` never writes such an event.
    NoStoredPrinciples,
    /// The core was built with the built-in general set and it cannot be loaded (R-095).
    BuiltInRulesBroken,
    /// The core was built with an own set and the caller passes none.
    OwnRulesNotGiven,
    /// The core was built with an own set and the caller passes a set of another name.
    OtherOwnRules,
    /// The step's event keeps a value of the set it was built from that cannot be read.
    UnreadableRulesSource,
}

/// Rebuilds the core from the journaled principles with the choice of code rules the journal keeps
/// (R-095) and checks it against the current settings; `None` while the Principles step is not
/// passed. For the built-in set (also an event without the choice) `own_rules` is ignored; for an
/// own set the caller passes the set of that name, whose current content is used (R-085). Only reads.
pub fn recheck_core(
    project: &str,
    events: &[Recorded],
    own_rules: Option<OwnRules>,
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
    let own = match rules_source(project, events).ok_or(RecheckError::UnreadableRulesSource)? {
        RulesSource::BuiltIn => None,
        RulesSource::Own { name } => {
            let given = own_rules.ok_or(RecheckError::OwnRulesNotGiven)?;
            if given.name() != name {
                return Err(RecheckError::OtherOwnRules);
            }
            Some(given.rules())
        }
    };
    let core = RulesCore::for_template(&kept, own).map_err(|_| RecheckError::BuiltInRulesBroken)?;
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
    use kapel_env::coderules::{CodeRule, CodeRules, RuleScope};
    use kapel_env::package::{Package, Version};
    use kapel_journal::{Event, Journal, Who, read_all};
    use kapel_model::Role;
    use serde_json::{Value, json};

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

    /// The set under the name the sample records its own rules with.
    fn named(rules: &CodeRules) -> Option<OwnRules<'_>> {
        OwnRules::new("sample-rules", rules)
    }

    #[test]
    fn the_stored_core_follows_the_current_rules_and_limit() -> Outcome {
        let mut sample = Sample::sound();
        let mut written = Vec::new();
        for evidence in sample.evidence().iter().take(2) {
            let events = journaled("steps", written.clone())?;
            let early = recheck_core("p", &events, named(&sample.code_rules), &sample.settings);
            assert_eq!(early, Ok(None));
            written.push(record("p", &events, who(), evidence).map_err(|e| format!("{e:?}"))?);
        }
        let events = journaled("passed", written)?;
        let other = recheck_core("q", &events, named(&sample.code_rules), &sample.settings);
        assert_eq!(other, Ok(None));
        let stepless = recheck_core("r", &events, named(&sample.code_rules), &sample.settings);
        assert_eq!(stepless, Ok(None));
        assert_eq!(principles("r", &events), None);
        let lines = rules_core("p", &events).ok_or("no rules core")?.lines().count();
        let unchanged = recheck_core("p", &events, named(&sample.code_rules), &sample.settings);
        assert_eq!(unchanged, Ok(Some(CoreCheck { lines, limit: 200 })));
        assert_eq!(unchanged.map(|check| check.map(|c| c.is_red())), Ok(Some(false)));

        for (limit, red) in [(lines - 1, true), (lines, false)] {
            let value = u64::try_from(limit)?;
            let changed = sample.settings.change("rules_core_limit", value, "center", "test", 1);
            assert_eq!(changed, Ok(()));
            let check = recheck_core("p", &events, named(&sample.code_rules), &sample.settings);
            assert_eq!(check, Ok(Some(CoreCheck { lines, limit })));
            assert_eq!(check.map(|check| check.map(|c| c.is_red())), Ok(Some(red)));
        }

        let general = with_text(&sample, RuleScope::General, "one\ntwo\nthree")?;
        let longer = recheck_core("p", &events, named(&general), &sample.settings);
        let expected = CoreCheck {
            lines: lines + 2,
            limit: lines,
        };
        assert_eq!(longer, Ok(Some(expected)));
        assert!(expected.is_red());
        let own = with_text(&sample, RuleScope::ProjectOnly, "one\ntwo\nthree")?;
        let same = recheck_core("p", &events, named(&own), &sample.settings);
        assert_eq!(same, Ok(Some(CoreCheck { lines, limit: lines })));
        let missing = recheck_core("p", &events, None, &sample.settings);
        assert_eq!(missing, Err(RecheckError::OwnRulesNotGiven));
        let renamed = OwnRules::new("other-rules", &sample.code_rules);
        let foreign = recheck_core("p", &events, renamed, &sample.settings);
        assert_eq!(foreign, Err(RecheckError::OtherOwnRules));
        Ok(())
    }

    #[test]
    fn a_passed_step_without_principles_is_an_error() -> Outcome {
        let sample = Sample::sound();
        let done = [Step::Description, Step::Principles].map(|step| step_event("p", step, who()));
        let events = journaled("unkept", done.to_vec())?;
        let check = recheck_core("p", &events, named(&sample.code_rules), &sample.settings);
        assert_eq!(check, Err(RecheckError::NoStoredPrinciples));
        Ok(())
    }

    /// Re-checks, with the sample's own set passed, a Principles event written by hand with this data.
    fn rechecked_by_hand(
        name: &str,
        data: Value,
    ) -> Result<Result<Option<CoreCheck>, RecheckError>, Box<dyn std::error::Error>> {
        let sample = Sample::sound();
        let kept = Event {
            data: Some(data),
            ..step_event("p", Step::Principles, who())
        };
        let events = journaled(name, vec![step_event("p", Step::Description, who()), kept])?;
        Ok(recheck_core("p", &events, named(&sample.code_rules), &sample.settings))
    }

    #[test]
    fn stored_principles_need_a_non_blank_one() -> Outcome {
        let rechecked =
            |name, list: &[&str]| rechecked_by_hand(name, json!({ "step": Step::Principles, "principles": list }));
        assert_eq!(rechecked("empty", &[])?, Err(RecheckError::NoStoredPrinciples));
        assert_eq!(
            rechecked("blank", &["", " \t\n"])?,
            Err(RecheckError::NoStoredPrinciples)
        );
        // The old form of the event, without the choice of rules, means the built-in set.
        let mixed = rechecked("mixed", &[" ", "tests first"])?;
        let core = RulesCore::for_template(&["tests first".into()], None).map_err(|e| format!("{e:?}"))?;
        assert_eq!(mixed, Ok(Some(core.check(&Settings::default()))));
        Ok(())
    }

    #[test]
    fn an_unreadable_rules_source_is_an_error_after_the_principles() -> Outcome {
        let rechecked = |name, list: &[&str]| {
            let source = json!({ "set": "other" });
            rechecked_by_hand(
                name,
                json!({ "step": Step::Principles, "principles": list, "rules_source": source }),
            )
        };
        let broken = rechecked("broken-source", &["tests first"])?;
        assert_eq!(broken, Err(RecheckError::UnreadableRulesSource));
        let blank = rechecked("broken-both", &[" "])?;
        assert_eq!(blank, Err(RecheckError::NoStoredPrinciples));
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
        let longer = with_text(&sample, RuleScope::General, &"line\n".repeat(300))?;
        let ignored = recheck_core("p", &events, named(&longer), &settings);
        assert_eq!(ignored, check);
        Ok(())
    }
}
