//! The re-check of a stored rules core is journaled (R-085, R-106, R-099).

use crate::base::draft;
use crate::settingslog::{CORE_LIMIT, SettingsLogError, write_setting};
use kapel_core::core::{Core, CoreError};
use kapel_env::rulescore::CoreCheck;
use kapel_metrics::Settings;
use kapel_model::Role;
use kapel_project::corecheck::{RecheckError, recheck_core};
use kapel_project::rulessource::OwnRules;
use serde_json::json;

const KIND: &str = "rules_core_checked";

/// Why a re-check of the rules core gave no verdict or was not journaled.
#[derive(Debug, thiserror::Error)]
pub enum RulesCheckError {
    /// The core cannot be checked again; the journal keeps this as red.
    #[error("the rules core cannot be checked again: {0:?}")]
    Recheck(RecheckError),
    #[error(transparent)]
    Core(#[from] CoreError),
    /// The change of the limit was refused or not written.
    #[error(transparent)]
    Setting(#[from] SettingsLogError),
}

/// The entry point to call when the code rules change: checks the project's stored rules core again
/// and journals the result. `None`, with nothing recorded, while the Principles step is not passed.
pub fn recheck_rules_core(
    core: &mut Core,
    project: &str,
    own_rules: Option<OwnRules>,
    settings: &Settings,
) -> Result<Option<CoreCheck>, RulesCheckError> {
    let checked = recheck_core(project, core.events_after(0), own_rules, settings);
    let data = match &checked {
        Ok(None) => return Ok(None),
        Ok(Some(check)) => json!({ "lines": check.lines, "limit": check.limit, "red": check.is_red() }),
        Err(error) => json!({ "red": true, "error": format!("{error:?}") }),
    };
    let mut event = draft(KIND, Role::Program, None, data);
    event.project = project.to_string();
    core.record(event)?;
    checked.map_err(RulesCheckError::Recheck)
}

/// Changes `rules_core_limit` and re-checks the stored rules core in one batch (R-085, R-106).
/// A failed re-check keeps the change and its red record, and the settings hold the new value;
/// a refused change or a failed write records nothing and leaves the settings as before.
#[allow(
    clippy::too_many_arguments,
    reason = "the fields of a change, where it goes and the own rules"
)]
pub fn change_core_limit(
    core: &mut Core,
    settings: &mut Settings,
    project: &str,
    new: u64,
    who: &str,
    why: &str,
    at_ms: u64,
    own_rules: Option<OwnRules>,
) -> Result<Option<CoreCheck>, RulesCheckError> {
    let mut next = settings.clone();
    let checked = core.batch(|core| {
        write_setting(core, &mut next, project, CORE_LIMIT, new, who, why, at_ms)?;
        match recheck_rules_core(core, project, own_rules, &next) {
            // Passed on as a value: an `Err` here would roll both records back.
            Err(RulesCheckError::Recheck(error)) => Ok(Err(error)),
            other => other.map(Ok),
        }
    })?;
    *settings = next;
    checked.map_err(RulesCheckError::Recheck)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::settingslog::settings_from_events;
    use crate::testdir::TestDir;
    use kapel_env::class::{Class, Element, ElementKind, Topic};
    use kapel_env::package::{Package, Version};
    use kapel_journal::Who;
    use kapel_project::card::{ProjectKind, register};
    use kapel_project::registry::registration_event;
    use kapel_project::rulescore::RulesCore;
    use kapel_project::steplog::step_event;
    use kapel_project::template::Step;
    use serde_json::Value;

    type R = Result<(), Box<dyn std::error::Error>>;

    fn who() -> Who {
        Who {
            role: Role::Program,
            session: None,
            env: None,
            model: None,
        }
    }

    /// A journal with the new project "p" registered and its Description step passed.
    fn open(name: &str) -> Result<(TestDir, Core), Box<dyn std::error::Error>> {
        let dir = TestDir::new("rulescheck", name)?;
        let mut core = Core::open(&dir.join("j.jsonl"))?;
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
        let reg = register(1, "p", ProjectKind::New, &default).map_err(|e| format!("{e:?}"))?;
        core.record(registration_event(&reg, who())?)?;
        core.record(step_event("p", Step::Description, who()))?;
        Ok((dir, core))
    }

    fn pass_principles(core: &mut Core, data: Value) -> Result<(), CoreError> {
        let mut event = step_event("p", Step::Principles, who());
        event.data = Some(data);
        core.record(event).map(drop)
    }

    /// The data of every journaled re-check, after checking its role and project.
    fn checks(core: &Core) -> Vec<Option<Value>> {
        let events = core.events_after(0).iter().map(|r| r.event());
        events
            .filter(|e| e.kind == KIND)
            .inspect(|e| assert_eq!((e.who.role, e.project.as_str()), (Role::Program, "p")))
            .map(|e| e.data.clone())
            .collect()
    }

    #[test]
    fn green_is_recorded_and_a_lower_limit_records_red() -> R {
        let (_dir, mut core) = open("verdicts")?;
        let mut settings = Settings::default();
        let early = recheck_rules_core(&mut core, "p", None, &settings)?;
        assert_eq!((early, checks(&core)), (None, vec![]));
        let principles = vec!["tests first".to_string()];
        let built = RulesCore::for_template(&principles, None).map_err(|e| format!("{e:?}"))?;
        let CoreCheck { lines, limit } = built.check(&settings);
        let data = json!({ "step": Step::Principles, "core": "kept", "principles": principles });
        pass_principles(&mut core, data)?;
        let green = recheck_rules_core(&mut core, "p", None, &settings)?;
        assert_eq!(green, Some(CoreCheck { lines, limit }));
        let lower = lines - 1;
        settings.change("rules_core_limit", u64::try_from(lower)?, "center", "test", 1)?;
        let red = recheck_rules_core(&mut core, "p", None, &settings)?;
        assert_eq!(red, Some(CoreCheck { lines, limit: lower }));
        let expected = [
            json!({ "lines": lines, "limit": limit, "red": false }),
            json!({ "lines": lines, "limit": lower, "red": true }),
        ];
        assert_eq!(checks(&core), expected.map(Some));
        Ok(())
    }

    #[test]
    fn a_failed_recheck_is_recorded_red_and_returned() -> R {
        let (_dir, mut core) = open("unkept")?;
        pass_principles(&mut core, json!({ "step": Step::Principles }))?;
        let checked = recheck_rules_core(&mut core, "p", None, &Settings::default());
        let error = RecheckError::NoStoredPrinciples;
        assert!(matches!(checked, Err(RulesCheckError::Recheck(e)) if e == error));
        let expected = json!({ "red": true, "error": "NoStoredPrinciples" });
        assert_eq!(checks(&core), vec![Some(expected)]);
        Ok(())
    }

    #[test]
    fn lowering_the_limit_records_the_change_and_a_red_check() -> R {
        let (dir, mut core) = open("lower")?;
        let data = json!({ "step": Step::Principles, "core": "kept", "principles": ["tests first"] });
        pass_principles(&mut core, data)?;
        let mut s = Settings::default();
        let before = core.events_after(0).len();
        let checked = change_core_limit(&mut core, &mut s, "p", 1, "center", "shorter", 1, None)?;
        assert!(checked.is_some_and(|c| c.is_red() && c.limit == 1));
        drop(core);
        let core = Core::open(&dir.join("j.jsonl"))?;
        let added = core
            .events_after(0)
            .iter()
            .skip(before)
            .map(|r| r.event().kind.as_str());
        let added: Vec<&str> = added.take(2).collect();
        assert_eq!(added, ["setting_changed", KIND]);
        assert!(matches!(checks(&core).as_slice(), [Some(d)] if d["red"] == true));
        assert_eq!(settings_from_events(core.events_after(0), "p")?, s);
        assert_eq!(s.get(CORE_LIMIT), Some(1));
        Ok(())
    }

    #[test]
    fn a_refused_limit_change_records_nothing() -> R {
        let (_dir, mut core) = open("refused")?;
        pass_principles(&mut core, json!({ "step": Step::Principles }))?;
        let mut s = Settings::default();
        let before = core.events_after(0).len();
        for (new, who, why) in [(200, "center", "same"), (1, "", "why"), (1, "center", " ")] {
            let refused = change_core_limit(&mut core, &mut s, "p", new, who, why, 1, None);
            assert!(matches!(
                refused,
                Err(RulesCheckError::Setting(SettingsLogError::Settings(_)))
            ));
        }
        assert_eq!((s, core.events_after(0).len()), (Settings::default(), before));
        Ok(())
    }

    #[test]
    fn a_failed_write_of_the_limit_leaves_settings_and_journal() -> R {
        let (dir, mut core) = open("failed-write")?;
        let data = json!({ "step": Step::Principles, "core": "kept", "principles": ["tests first"] });
        pass_principles(&mut core, data)?;
        let mut last = draft("note", Role::Program, None, json!({}));
        last.seq = u64::MAX;
        core.append(last)?;
        let mut s = Settings::default();
        let before = core.events_after(0).len();
        let stored = std::fs::read(dir.join("j.jsonl"))?;
        let checked = change_core_limit(&mut core, &mut s, "p", 150, "center", "shorter", 1, None);
        assert!(matches!(
            checked,
            Err(RulesCheckError::Setting(SettingsLogError::Core(_)))
        ));
        assert_eq!((s, core.events_after(0).len()), (Settings::default(), before));
        assert_eq!(std::fs::read(dir.join("j.jsonl"))?, stored);
        Ok(())
    }

    #[test]
    fn a_failed_recheck_keeps_the_change_and_its_red_record() -> R {
        let (dir, mut core) = open("changed-unkept")?;
        pass_principles(&mut core, json!({ "step": Step::Principles }))?;
        let mut s = Settings::default();
        let before = core.events_after(0).len();
        let checked = change_core_limit(&mut core, &mut s, "p", 150, "center", "shorter", 1, None);
        let error = RecheckError::NoStoredPrinciples;
        assert!(matches!(checked, Err(RulesCheckError::Recheck(e)) if e == error));
        drop(core);
        let core = Core::open(&dir.join("j.jsonl"))?;
        let added = core
            .events_after(0)
            .iter()
            .skip(before)
            .map(|r| r.event().kind.as_str());
        let added: Vec<&str> = added.take(2).collect();
        assert_eq!(added, ["setting_changed", KIND]);
        let expected = json!({ "red": true, "error": "NoStoredPrinciples" });
        assert_eq!(checks(&core), vec![Some(expected)]);
        assert_eq!(settings_from_events(core.events_after(0), "p")?, s);
        assert_eq!(s.get(CORE_LIMIT), Some(150));
        Ok(())
    }
}
