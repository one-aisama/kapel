//! The leading lines of a center answer by which the center acts on the project (R-087, R-089, R-144, R-155).

use crate::base::draft_in;
use crate::centerapply::ApplyError;
use crate::centergap::object;
use crate::declaredlog::{DeclaredLogError, override_setting_in};
use crate::declaredvalue::effective_settings;
use crate::helpwire::{HelpError, judge, mark_not_helped};
use crate::rulereport::record_one;
use crate::systemword::systems_from_journal;
use crate::violation::record_violation;
use kapel_core::core::Core;
use kapel_env::change::Actor;
use kapel_env::class::ElementKind;
use kapel_env::declared::Value;
use kapel_env::declaredchange::Refusal;
use kapel_env::rulefollowup::{Checkability, FollowUp, RULE_CLARIFIED, follow_up};
use kapel_env::violation::{FoundBy, RULE_VIOLATED, Violation};
use kapel_journal::Recorded;
use kapel_metrics::kind::CHECK_MARKED;
use kapel_model::Role;
use kapel_plan::PlanFile;
use kapel_project::projectsystem::current_system;
use serde::Deserialize;

/// A change of a setting of the project, with the center's reason.
#[derive(Debug, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SettingChange {
    pub name: String,
    pub value: Value,
    pub reason: String,
}

/// A "did not help" mark of a check, with the center's reason.
#[derive(Debug, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct NotHelped {
    pub check: String,
    pub reason: String,
}

/// The event with the ids of the rules from the project's own `code_rules` files, in `ids`.
pub const PROJECT_CODE_RULES: &str = "project_code_rules";

/// A violation of a text rule that the center found.
#[derive(Debug, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Violated {
    pub rule: String,
    pub place: String,
    pub who: String,
    /// The new text of a rule that cannot be checked mechanically; given with `reason` or not at all.
    pub clarified: Option<String>,
    pub reason: Option<String>,
}

/// What the center does besides its decision.
#[derive(Debug, PartialEq)]
pub enum Act {
    Setting(SettingChange),
    NotHelped(NotHelped),
    Violation(Violated),
}

/// Reads the JSON object of a `SETTING:` line.
pub(crate) fn setting(body: &str) -> Result<Act, String> {
    object("SETTING", body).map(Act::Setting)
}

/// Reads the JSON object of a `NOT_HELPED:` line.
pub(crate) fn not_helped(body: &str) -> Result<Act, String> {
    object("NOT_HELPED", body).map(Act::NotHelped)
}

/// Reads the JSON object of a `VIOLATION:` line.
pub(crate) fn violation(body: &str) -> Result<Act, String> {
    let found: Violated = object("VIOLATION", body)?;
    let filled = |text: &String| !text.trim().is_empty();
    match (&found.clarified, &found.reason) {
        (None, None) => Ok(Act::Violation(found)),
        (Some(text), Some(why)) if filled(text) && filled(why) => Ok(Act::Violation(found)),
        _ => Err("a VIOLATION line takes clarified and reason together, none blank, or neither".to_string()),
    }
}

/// Applies the acts of the case `cause`, answered in `session`, in order; a value already in force and a mark already recorded for the
/// case, a rule and place the center already recorded, and a clarified text already recorded for the rule, are
/// skipped, so a repeated answer records nothing twice.
pub fn apply(
    core: &mut Core,
    project: &str,
    session: &str,
    plan: &PlanFile,
    cause: u64,
    acts: &[Act],
) -> Result<(), ApplyError> {
    for act in acts {
        match act {
            Act::Setting(change) => set(core, project, session, change)?,
            Act::NotHelped(mark) => mark_once(core, project, cause, mark)?,
            Act::Violation(found) => violated_once(core, project, plan, found)?,
        }
    }
    Ok(())
}

fn set(core: &mut Core, project: &str, session: &str, change: &SettingChange) -> Result<(), ApplyError> {
    let effective = effective_settings(core.events_after(0), project).map_err(|e| ApplyError::Failed(e.to_string()))?;
    let settings: Vec<_> = effective.into_iter().map(|e| e.setting).collect();
    let (name, value) = (&change.name, change.value.clone());
    let (center, why, session) = (&Actor::Center, &change.reason, Some(session));
    match override_setting_in(core, project, &settings, name, value, center, why, session) {
        Ok(()) | Err(DeclaredLogError::Refused(Refusal::SameValue)) => Ok(()),
        Err(e @ DeclaredLogError::Refused(_)) => Err(ApplyError::Refused(format!("the setting `{name}`: {e}"))),
        Err(e) => Err(ApplyError::Failed(e.to_string())),
    }
}

fn mark_once(core: &mut Core, project: &str, cause: u64, mark: &NotHelped) -> Result<(), ApplyError> {
    let NotHelped { check, reason } = mark;
    let events = core.events_after(0);
    let marked = events.iter().position(|r| {
        let e = r.event();
        e.kind == CHECK_MARKED
            && e.project == project
            && e.cause == Some(cause)
            && e.data.as_ref().is_some_and(|d| d["check"] == check.as_str())
    });
    // A recorded mark may still lack its judge; a verdict recorded after it shows that the judge succeeded.
    let done = match marked {
        None => mark_not_helped(core, project, check, reason, Role::Center, Some(cause)),
        Some(at) => {
            let judged = events.iter().skip(at).map(|r| r.event()).any(|e| {
                ["check_switched_off", "security_check_needs_fix"].contains(&e.kind.as_str())
                    && e.project == project
                    && e.data.as_ref().is_some_and(|d| d["check_id"] == check.as_str())
            });
            if judged {
                return Ok(());
            }
            judge(core, project, check)
        }
    };
    done.map_err(|e| match e {
        HelpError::Mark(why) => ApplyError::Refused(format!("the mark of `{check}`: {why}")),
        other => ApplyError::Failed(other.to_string()),
    })
}

/// The ids of the rules of the project's system and of its own `code_rules` files.
pub(crate) fn system_rules(events: &[Recorded], project: &str) -> Result<Vec<String>, ApplyError> {
    let store = systems_from_journal(events).map_err(|e| ApplyError::Failed(format!("{e:?}")))?;
    let entry = current_system(project, events).and_then(|name| store.get(&name));
    let mut known: Vec<String> = entry.map_or_else(Vec::new, |entry| {
        let system = entry.system();
        let elements = system.package.elements.iter().filter(|e| e.kind == ElementKind::Rule);
        let parts = system.rules.iter().map(|part| part.id.clone());
        parts.chain(elements.map(|e| e.id.clone())).collect()
    });
    let own = events
        .iter()
        .rev()
        .map(|r| r.event())
        .find(|e| e.project == project && e.kind == PROJECT_CODE_RULES);
    let ids = own.and_then(|e| e.data.as_ref()?["ids"].as_array());
    known.extend(
        ids.into_iter()
            .flatten()
            .filter_map(|id| id.as_str().map(str::to_owned)),
    );
    Ok(known)
}

/// Whether this finder already recorded a violation of the rule at the place.
pub(crate) fn already_recorded(events: &[Recorded], project: &str, rule: &str, place: &str, by: FoundBy) -> bool {
    events.iter().map(|r| r.event()).any(|e| {
        e.kind == RULE_VIOLATED
            && e.project == project
            && e.data
                .as_ref()
                .is_some_and(|d| d["rule"] == rule && d["place"] == place && d["found_by"] == by.name())
    })
}

fn violated_once(core: &mut Core, project: &str, plan: &PlanFile, found: &Violated) -> Result<(), ApplyError> {
    let Violated {
        rule,
        place,
        who,
        clarified,
        reason,
    } = found;
    let events = core.events_after(0);
    let known = system_rules(events, project)?;
    if !known.contains(rule) {
        let why = format!("unknown rule `{rule}`; the known ids are: {}", known.join(", "));
        return Err(ApplyError::Refused(why));
    }
    let violation = Violation::new(rule, place, who, FoundBy::CenterAnalysis)
        .map_err(|e| ApplyError::Refused(format!("the violation of `{rule}`: {e}")))?;
    let recorded = already_recorded(events, project, rule, place, FoundBy::CenterAnalysis);
    let told = clarified.as_ref().is_some_and(|text| {
        events.iter().map(|r| r.event()).any(|e| {
            e.kind == RULE_CLARIFIED
                && e.project == project
                && e.data
                    .as_ref()
                    .is_some_and(|d| d["rule"] == rule.as_str() && d["clarified_text"] == text.as_str())
        })
    });
    if recorded && (clarified.is_none() || told) {
        return Ok(());
    }
    let how = match (clarified, reason) {
        (Some(text), Some(why)) => Checkability::NotMechanical {
            clarified_text: text.clone(),
            reason: why.clone(),
        },
        _ => Checkability::Mechanical,
    };
    let failed = |e: String| ApplyError::Failed(e);
    core.batch(|core| {
        if told {
            return record_violation(core, project, &violation).map_err(|e| failed(e.to_string()));
        }
        if !recorded {
            return record_one(core, project, plan, plan.wave, &violation, &how).map_err(|e| failed(e.to_string()));
        }
        let next = follow_up(&violation, &how, &[], "", plan.wave).map_err(|e| failed(format!("{e:?}")))?;
        if let FollowUp::ClarifyRule(event) = next {
            let draft = draft_in(project, &event.kind, Role::Center, None, event.data);
            core.record(draft).map_err(|e| failed(e.to_string()))?;
        }
        Ok(())
    })
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use crate::centeranswer::ANSWER_FORMAT;
    use crate::centergap::split_lines;
    use crate::declaredlog::replay_overrides;
    use crate::helpwire::record_trigger;
    use crate::newprojectrecord::fixtures::{package, system};
    use crate::projectlife::switch_project_system;
    use crate::rulereport::rule_items;
    use crate::systemword::{Asked, create_system};
    use crate::testdir::TestDir;
    use kapel_env::class::{Class, Element};
    use kapel_journal::Who;
    use kapel_plan::parse_plan;
    use kapel_project::card::{ProjectKind, register};
    use kapel_project::registry::registration_event;
    use kapel_system::record::Author;

    pub(crate) type R<T = ()> = Result<T, Box<dyn std::error::Error>>;

    fn declared(name: &str, class: Class) -> Element {
        let text = format!(
            "name = '{name}'\ngroup = 'net'\ndomain = {{ values = ['off', 'on'] }}\ndefault = 'on'\nreason = 'safe'"
        );
        Element {
            id: name.into(),
            kind: ElementKind::Setting,
            class,
            text,
            ..package().elements.remove(0)
        }
    }

    pub(crate) fn project(name: &str) -> R<(TestDir, Core)> {
        let dir = TestDir::new("centeracts", name)?;
        let mut core = Core::open(&dir.join("j.jsonl"))?;
        let who = |role| Who {
            role,
            session: Some("s1".into()),
            env: None,
            model: None,
        };
        let author = Author::new(who(Role::Center)).map_err(|e| format!("{e:?}"))?;
        let asked = Asked {
            project: "p",
            actor: &Actor::Center,
            author: &author,
        };
        let mut web = system();
        web.package.elements.push(declared("tls", Class::Security));
        web.package.elements.push(declared("mutants", Class::Quality));
        web.package.elements.push(Element {
            id: "style".into(),
            kind: ElementKind::Check,
            class: Class::Quality,
            ..package().elements.remove(0)
        });
        web.package.elements.push(Element {
            id: "no-unwrap".into(),
            kind: ElementKind::Rule,
            class: Class::Quality,
            ..package().elements.remove(0)
        });
        create_system(&mut core, asked, web).map_err(|e| format!("{e:?}"))?;
        let card = register(1, "p", ProjectKind::New, &package()).map_err(|e| format!("{e:?}"))?;
        core.record(registration_event(&card, who(Role::Owner))?)?;
        switch_project_system(&mut core, "p", who(Role::Owner), "web")?;
        Ok((dir, core))
    }

    fn plan() -> R<PlanFile> {
        Ok(parse_plan("wave = 1").map_err(|e| format!("{e:?}"))?)
    }

    fn example(tag: &str) -> R<Vec<Act>> {
        let line = ANSWER_FORMAT.lines().find(|l| l.starts_with(tag));
        Ok(split_lines(line.ok_or("no example")?)?.3)
    }

    #[test]
    fn a_quality_setting_is_changed_once_by_the_center_with_the_reason() -> R {
        let (_dir, mut core) = project("quality")?;
        let acts = example("SETTING:")?;
        apply(&mut core, "p", "s-1", &plan()?, 1, &acts).map_err(|e| format!("{e:?}"))?;
        apply(&mut core, "p", "s-1", &plan()?, 1, &acts).map_err(|e| format!("{e:?}"))?;
        let history = replay_overrides(core.events_after(0), "p")?.history;
        let got: Vec<_> = history.iter().map(|c| &c.accepted).collect();
        let [change] = got.as_slice() else {
            return Err(format!("one change expected: {got:?}").into());
        };
        assert_eq!((change.name.as_str(), &change.who), ("mutants", &Actor::Center));
        assert_eq!(change.became, Value::Text("off".into()));
        assert_eq!(change.why, "the runs are too slow on this device");
        let events = core.events_after(0).iter().map(|r| r.event());
        let sessions: Vec<_> = events
            .filter(|e| e.kind == "declared_setting_changed")
            .map(|e| e.who.session.as_deref())
            .collect();
        assert_eq!(sessions, [Some("s-1")]);
        Ok(())
    }

    #[test]
    fn a_security_setting_and_a_blank_reason_are_refused_and_record_nothing() -> R {
        let (_dir, mut core) = project("refused")?;
        let before = core.events_after(0).len();
        let cases = [
            ("tls", "slow", "a security setting needs the owner's word"),
            ("mutants", " ", "the change needs a reason"),
        ];
        for (name, reason, why) in cases {
            let line = format!("SETTING: {{\"name\":\"{name}\",\"value\":\"off\",\"reason\":\"{reason}\"}}");
            let got = apply(&mut core, "p", "s-1", &plan()?, 1, &split_lines(&line)?.3);
            assert!(
                matches!(&got, Err(ApplyError::Refused(r)) if r.contains(why)),
                "{got:?}"
            );
        }
        assert_eq!(core.events_after(0).len(), before);
        Ok(())
    }

    #[test]
    fn a_mark_is_journaled_once_and_switches_a_quality_check_off() -> R {
        let (_dir, mut core) = project("mark")?;
        record_trigger(&mut core, "p", "style")?;
        record_trigger(&mut core, "p", "style")?;
        let acts = example("NOT_HELPED:")?;
        apply(&mut core, "p", "s-1", &plan()?, 1, &acts).map_err(|e| format!("{e:?}"))?;
        apply(&mut core, "p", "s-1", &plan()?, 1, &acts).map_err(|e| format!("{e:?}"))?;
        let events = core.events_after(0).iter().map(|r| r.event());
        let marks: Vec<_> = events.clone().filter(|e| e.kind == CHECK_MARKED).collect();
        let [mark] = marks.as_slice() else {
            return Err(format!("one mark expected: {marks:?}").into());
        };
        assert_eq!((mark.who.role, mark.cause), (Role::Center, Some(1)));
        assert_eq!(events.filter(|e| e.kind == "check_switched_off").count(), 1);
        Ok(())
    }

    #[test]
    fn a_repeated_mark_that_was_never_judged_switches_the_check_off_once() -> R {
        let (_dir, mut core) = project("unjudged")?;
        record_trigger(&mut core, "p", "style")?;
        let data = serde_json::json!({"check": "style", "reason": "noise"});
        let mut mark = draft_in("p", CHECK_MARKED, Role::Center, None, data);
        mark.cause = Some(1);
        core.record(mark)?;
        let acts = example("NOT_HELPED:")?;
        apply(&mut core, "p", "s-1", &plan()?, 1, &acts).map_err(|e| format!("{e:?}"))?;
        apply(&mut core, "p", "s-1", &plan()?, 1, &acts).map_err(|e| format!("{e:?}"))?;
        let kinds = core.events_after(0).iter().map(|r| r.event().kind.as_str());
        assert_eq!(kinds.clone().filter(|k| *k == CHECK_MARKED).count(), 1);
        assert_eq!(kinds.filter(|k| *k == "check_switched_off").count(), 1);
        Ok(())
    }

    #[test]
    fn a_mark_of_a_check_without_a_trigger_is_refused_and_records_nothing() -> R {
        let (_dir, mut core) = project("untriggered")?;
        let before = core.events_after(0).len();
        let got = apply(&mut core, "p", "s-1", &plan()?, 1, &example("NOT_HELPED:")?);
        assert!(
            matches!(&got, Err(ApplyError::Refused(r)) if r.ends_with(": there would be more marks than times the check was triggered")),
            "{got:?}"
        );
        assert_eq!(core.events_after(0).len(), before);
        Ok(())
    }

    #[test]
    fn a_violation_is_recorded_once_with_its_item_and_an_unknown_rule_is_refused() -> R {
        let (_dir, mut core) = project("violation")?;
        let acts = example("VIOLATION:")?;
        apply(&mut core, "p", "s-1", &plan()?, 1, &acts).map_err(|e| format!("{e:?}"))?;
        apply(&mut core, "p", "s-1", &plan()?, 2, &acts).map_err(|e| format!("{e:?}"))?;
        let events = core.events_after(0).iter().map(|r| r.event());
        let found: Vec<_> = events.filter(|e| e.kind == RULE_VIOLATED).collect();
        let [event] = found.as_slice() else {
            return Err(format!("one violation expected: {found:?}").into());
        };
        assert_eq!(event.who.role, Role::Center);
        let want = serde_json::json!({"rule": "no-unwrap", "place": "src/parse.rs", "who": "executor", "found_by": "center_analysis"});
        assert_eq!(event.data, Some(want));
        let items = rule_items(core.events_after(0), "p");
        let parents: Vec<_> = items.iter().map(|i| i.parent.clone()).collect();
        assert_eq!(parents, [["no-unwrap"]]);
        let before = core.events_after(0).len();
        let line = "VIOLATION: {\"rule\":\"nope\",\"place\":\"a.rs\",\"who\":\"executor\"}";
        let got = apply(&mut core, "p", "s-1", &plan()?, 1, &split_lines(line)?.3);
        assert!(
            matches!(&got, Err(ApplyError::Refused(r)) if r.contains("no-unwrap")),
            "{got:?}"
        );
        assert_eq!(core.events_after(0).len(), before);
        Ok(())
    }

    #[test]
    fn a_violation_of_an_own_code_rule_is_accepted_and_an_unknown_id_still_refused() -> R {
        let (_dir, mut core) = project("own-rule")?;
        let data = serde_json::json!({"ids": ["own-rule"]});
        core.record(draft_in("p", PROJECT_CODE_RULES, Role::Program, None, data))?;
        let line = "VIOLATION: {\"rule\":\"own-rule\",\"place\":\"a.rs\",\"who\":\"executor\"}";
        apply(&mut core, "p", "s-1", &plan()?, 1, &split_lines(line)?.3).map_err(|e| format!("{e:?}"))?;
        let items = rule_items(core.events_after(0), "p");
        let parents: Vec<_> = items.iter().map(|i| i.parent.clone()).collect();
        assert_eq!(parents, [["own-rule"]]);
        let line = line.replace("own-rule", "nope");
        let got = apply(&mut core, "p", "s-1", &plan()?, 1, &split_lines(&line)?.3);
        assert!(
            matches!(&got, Err(ApplyError::Refused(r)) if r.contains("no-unwrap") && r.contains("own-rule")),
            "{got:?}"
        );
        Ok(())
    }

    #[test]
    fn a_clarified_violation_adds_no_item_and_half_a_pair_is_refused() -> R {
        let (_dir, mut core) = project("clarified")?;
        let line = ANSWER_FORMAT
            .lines()
            .find(|l| l.starts_with("VIOLATION:") && l.contains("clarified"));
        let acts = split_lines(line.ok_or("no example")?)?.3;
        apply(&mut core, "p", "s-1", &plan()?, 1, &acts).map_err(|e| format!("{e:?}"))?;
        let events = core.events_after(0).iter().map(|r| r.event());
        assert_eq!(events.filter(|e| e.kind == "rule_clarified").count(), 1);
        assert!(rule_items(core.events_after(0), "p").is_empty());
        for half in ["\"clarified\":\"new text\"", "\"reason\":\"judgement\""] {
            let line = format!("VIOLATION: {{\"rule\":\"no-unwrap\",\"place\":\"a.rs\",\"who\":\"executor\",{half}}}");
            let got = split_lines(&line).err();
            assert!(got.as_ref().is_some_and(|e| e.contains("together")), "{got:?}");
        }
        Ok(())
    }

    #[test]
    fn a_later_clarification_of_a_recorded_violation_is_recorded_once() -> R {
        let (_dir, mut core) = project("later")?;
        let plain = example("VIOLATION:")?;
        let line = "VIOLATION: {\"rule\":\"no-unwrap\",\"place\":\"src/parse.rs\",\"who\":\"executor\",\"clarified\":\"new text\",\"reason\":\"judgement\"}";
        let clarified = split_lines(line)?.3;
        for acts in [&plain, &clarified, &clarified] {
            apply(&mut core, "p", "s-1", &plan()?, 1, acts).map_err(|e| format!("{e:?}"))?;
        }
        let kinds = core.events_after(0).iter().map(|r| r.event().kind.as_str());
        assert_eq!(kinds.clone().filter(|k| *k == RULE_CLARIFIED).count(), 1);
        assert_eq!(kinds.filter(|k| *k == RULE_VIOLATED).count(), 1);
        Ok(())
    }
}
