//! Check triggers and "did not help" marks in the journal; no inbox item is made (R-089, R-097).

use crate::base::draft_in;
use crate::settingslog::settings_from_events;
use crate::systemword::systems_from_journal;
use kapel_core::core::{Core, CoreError};
use kapel_env::change::Actor;
use kapel_env::class::ElementKind;
use kapel_env::helpcount::{CheckStats, DEFAULT_LIMIT_PERCENT, MarkError, Verdict, evaluate};
use kapel_journal::{Recorded, Who};
use kapel_metrics::kind::{CHECK_MARKED, CHECK_TRIGGERED};
use kapel_model::Role;
use kapel_system::change::ChangeError;
use kapel_system::record::Author;
use kapel_system::switch::SwitchError;
use serde_json::json;
use std::fmt;

/// Why a mark was not recorded.
#[derive(Debug)]
pub enum HelpError {
    Mark(MarkError),
    Journal(CoreError),
    /// The systems in the journal could not be replayed or the element could not be switched off.
    Switch(String),
}

impl fmt::Display for HelpError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            HelpError::Mark(why) => why.fmt(f),
            HelpError::Journal(why) => why.fmt(f),
            HelpError::Switch(cause) => write!(f, "the check could not be judged or switched off: {cause}"),
        }
    }
}

/// A refused switch in words.
fn switch_words(error: SwitchError) -> String {
    match error {
        SwitchError::UnknownName(name) => format!("there is no system named {name}"),
        SwitchError::Archived => "the system is archived".into(),
        SwitchError::BlankWhy => "the reason of the change is blank".into(),
        SwitchError::UnknownElement(id) => format!("the system has no element {id}"),
        SwitchError::NoChange => "the element is already in the requested state".into(),
        SwitchError::Refused(why) => why.to_string(),
        SwitchError::Save(ChangeError::Hook(breach)) => format!("a hook change breaks the class rules: {breach}"),
        SwitchError::Save(ChangeError::VersionOverflow) => "the system has no next version number".into(),
        SwitchError::Save(_) => "the new version of the system could not be saved".into(),
    }
}

/// Records that the check ran and found something.
pub fn record_trigger(core: &mut Core, project: &str, check: &str) -> Result<(), CoreError> {
    let data = json!({"check": check});
    core.record(draft_in(project, CHECK_TRIGGERED, Role::Program, None, data))
        .map(drop)
}

/// Records a "did not help" mark when it has a reason and a trigger to belong to (R-089, R-097).
pub fn mark_not_helped(
    core: &mut Core,
    project: &str,
    check: &str,
    reason: &str,
    role: Role,
    cause: Option<u64>,
) -> Result<(), HelpError> {
    let mut stats = stats_of(core, project, check);
    stats.mark_not_helped(reason).map_err(HelpError::Mark)?;
    let mut marked = draft_in(
        project,
        CHECK_MARKED,
        role,
        None,
        json!({"check": check, "reason": reason}),
    );
    marked.cause = cause;
    core.record(marked).map_err(HelpError::Journal)?;
    judge(core, project, check)
}

/// The triggers and marks of one check in the journal of one project.
fn stats_of(core: &Core, project: &str, check: &str) -> CheckStats {
    let of_project: Vec<Recorded> = core
        .events_after(0)
        .iter()
        .filter(|r| r.event().project == project)
        .cloned()
        .collect();
    let counts = kapel_metrics::check_counts(&of_project);
    let count = |names: &[String]| u32::try_from(names.iter().filter(|n| *n == check).count()).unwrap_or(u32::MAX);
    CheckStats {
        triggers: count(&counts.triggers),
        not_helped: count(&counts.marks),
        marks: vec![],
    }
}

/// After a mark: a quality check above the limit is switched off with a record; a security check stays on and
/// only gets the needs-fix record (R-089).
pub fn judge(core: &mut Core, project: &str, check: &str) -> Result<(), HelpError> {
    let limit_percent = settings_from_events(core.events_after(0), project)
        .ok()
        .and_then(|s| s.get("check_not_helped_percent"))
        .and_then(|v| u32::try_from(v).ok())
        .unwrap_or(DEFAULT_LIMIT_PERCENT);
    let stats = stats_of(core, project, check);
    let mut store = systems_from_journal(core.events_after(0)).map_err(|e| HelpError::Switch(e.to_string()))?;
    let found = store.names().into_iter().find_map(|name| {
        let entry = store.get(name)?;
        let mut elements = entry.system().package.elements.iter();
        let element = elements.find(|e| e.id == check && e.kind == ElementKind::Check && e.enabled)?;
        Some((name.to_string(), element.clone()))
    });
    let Some((system, element)) = found else {
        return Ok(());
    };
    let record = match evaluate(&element, &stats, limit_percent) {
        Verdict::Fine => return Ok(()),
        Verdict::SecurityProtected { event } => event,
        Verdict::SwitchOff { record } => {
            let who = Who {
                role: Role::Center,
                session: Some(check.to_string()),
                env: None,
                model: None,
            };
            let author = Author::new(who.clone()).map_err(|e| HelpError::Switch(e.to_string()))?;
            let changed = store.switch_element(&system, check, false, &Actor::Center, "check did not help", &author);
            let draft = changed.map_err(|e| HelpError::Switch(switch_words(e)))?;
            let seq = core.next_seq().map_err(HelpError::Journal)?;
            core.append(draft.into_event(seq, project))
                .map_err(HelpError::Journal)?;
            record
        }
    };
    let draft = draft_in(project, &record.kind, Role::Program, None, record.data);
    core.record(draft).map(drop).map_err(HelpError::Journal)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::projectlife::switch_project_system;
    use crate::settingslog::change_setting;
    use crate::systemchecks::system_checks_when;
    use crate::systemword::{Asked, create_system};
    use crate::testdir::TestDir;
    use kapel_env::class::{Class, Element, ElementKind, Topic};
    use kapel_env::package::{Package, Version};
    use kapel_project::card::{ProjectKind, register};
    use kapel_project::registry::registration_event;
    use kapel_project::systemuse::given_out_event;
    use kapel_system::system::System;

    fn kinds(core: &Core) -> Vec<&str> {
        core.events_after(0).iter().map(|r| r.event().kind.as_str()).collect()
    }

    #[test]
    fn a_mark_after_a_trigger_is_recorded_and_counted_without_an_inbox_item() -> Result<(), Box<dyn std::error::Error>>
    {
        let dir = TestDir::new("helpwire", "mark")?;
        let mut core = Core::open(&dir.join("j.jsonl"))?;
        record_trigger(&mut core, "kapel", "style")?;
        mark_not_helped(&mut core, "kapel", "style", "noise", Role::Center, None).map_err(|e| format!("{e:?}"))?;
        let counts = kapel_metrics::check_counts(core.events_after(0));
        assert_eq!(
            (counts.triggers, counts.marks),
            (vec!["style".to_string()], vec!["style".to_string()])
        );
        assert!(!kinds(&core).iter().any(|k| k.starts_with("inbox_item")));
        Ok(())
    }

    #[test]
    fn a_blank_reason_and_a_mark_without_a_trigger_record_nothing() -> Result<(), Box<dyn std::error::Error>> {
        let dir = TestDir::new("helpwire", "refuse")?;
        let mut core = Core::open(&dir.join("j.jsonl"))?;
        record_trigger(&mut core, "kapel", "style")?;
        let before = core.events_after(0).len();
        let blank = mark_not_helped(&mut core, "kapel", "style", " ", Role::Center, None);
        assert!(matches!(blank, Err(HelpError::Mark(MarkError::EmptyReason))));
        let none = mark_not_helped(&mut core, "kapel", "leaks", "noise", Role::Center, None);
        assert!(matches!(none, Err(HelpError::Mark(MarkError::MoreMarksThanTriggers))));
        assert_eq!(core.events_after(0).len(), before);
        let told = HelpError::Mark(MarkError::EmptyReason).to_string();
        assert_eq!(told, "a mark needs a reason");
        Ok(())
    }

    #[test]
    fn a_failed_switch_tells_its_cause_in_words() -> Result<(), Box<dyn std::error::Error>> {
        let dir = TestDir::new("helpwire", "cause")?;
        let mut core = Core::open(&dir.join("j.jsonl"))?;
        core.record(draft_in("kapel", "system_changed", Role::Center, None, json!({})))?;
        let told = judge(&mut core, "kapel", "style").err().ok_or("judged")?.to_string();
        assert_eq!(
            told,
            "the check could not be judged or switched off: event 2: the author has no session number"
        );
        let refused = SwitchError::Refused(kapel_env::change::ChangeError::OwnerWordRequired);
        assert_eq!(switch_words(refused), "the owner's word is required");
        let unknown = SwitchError::UnknownElement("style".into());
        assert_eq!(switch_words(unknown), "the system has no element style");
        Ok(())
    }

    /// A journal with system "web" holding one quality check, triggered 100 times and marked `marks` times.
    fn core_with_check(name: &str, class: Class, marks: u32) -> Result<(TestDir, Core), Box<dyn std::error::Error>> {
        let dir = TestDir::new("helpwire", name)?;
        let mut core = Core::open(&dir.join("j.jsonl"))?;
        let topic = if class == Class::Security {
            Topic::Secrets
        } else {
            Topic::Other
        };
        let element = Element {
            id: "style".into(),
            kind: ElementKind::Check,
            class,
            topic,
            enabled: true,
            text: "run style".into(),
        };
        let package = Package {
            version: Version(1),
            elements: vec![element],
            docs: vec![],
        };
        let web = System {
            name: "web".into(),
            logic: "build in steps".into(),
            steps: vec![],
            rules: vec![],
            utilities: vec![],
            hooks: vec![],
            watchers: vec![],
            counters: vec![],
            plan_template: "template".into(),
            package: package.clone(),
        };
        let who = Who {
            role: Role::Center,
            session: Some("s1".into()),
            env: None,
            model: None,
        };
        let author = Author::new(who.clone()).map_err(|e| format!("{e:?}"))?;
        let asked = Asked {
            project: "kapel",
            actor: &Actor::Center,
            author: &author,
        };
        create_system(&mut core, asked, web).map_err(|e| format!("{e:?}"))?;
        let reg = register(1, "kapel", ProjectKind::New, &package);
        let owner = Who {
            role: Role::Owner,
            ..who
        };
        core.record(registration_event(&reg.map_err(|e| format!("{e:?}"))?, owner.clone())?)?;
        switch_project_system(&mut core, "kapel", owner, "web").map_err(|e| format!("{e:?}"))?;
        let given = given_out_event("kapel", "U-1", core.events_after(0)).ok_or("no record")?;
        core.record(given)?;
        for _ in 0..100 {
            record_trigger(&mut core, "kapel", "style")?;
        }
        for _ in 0..marks {
            mark_not_helped(&mut core, "kapel", "style", "noise", Role::Center, None).map_err(|e| format!("{e:?}"))?;
        }
        Ok((dir, core))
    }

    fn count(core: &Core, kind: &str) -> usize {
        kinds(core).iter().filter(|k| **k == kind).count()
    }

    #[test]
    fn eleven_marks_of_a_hundred_switch_a_quality_check_off_with_a_record() -> Result<(), Box<dyn std::error::Error>> {
        let (_dir, mut core) = core_with_check("eleven", Class::Quality, 10)?;
        mark_not_helped(&mut core, "kapel", "style", "noise", Role::Center, None).map_err(|e| format!("{e:?}"))?;
        assert_eq!(count(&core, "check_switched_off"), 1);
        assert!(system_checks_when("kapel", "U-1", core.events_after(0), &|_| false)?.is_empty());
        judge(&mut core, "kapel", "style").map_err(|e| format!("{e:?}"))?;
        assert_eq!(count(&core, "check_switched_off"), 1);
        Ok(())
    }

    #[test]
    fn a_raised_limit_from_the_settings_leaves_the_check_on() -> Result<(), Box<dyn std::error::Error>> {
        let (_dir, mut core) = core_with_check("raised", Class::Quality, 10)?;
        let mut settings = kapel_metrics::settings::Settings::default();
        let name = "check_not_helped_percent";
        change_setting(&mut core, &mut settings, "kapel", name, 20, "owner", "noisy checks", 1)?;
        mark_not_helped(&mut core, "kapel", "style", "noise", Role::Center, None).map_err(|e| format!("{e:?}"))?;
        assert_eq!(count(&core, "check_switched_off"), 0);
        assert_eq!(
            system_checks_when("kapel", "U-1", core.events_after(0), &|_| false)?.len(),
            1
        );
        Ok(())
    }

    #[test]
    fn ten_marks_of_a_hundred_do_nothing() -> Result<(), Box<dyn std::error::Error>> {
        let (_dir, mut core) = core_with_check("ten", Class::Quality, 9)?;
        mark_not_helped(&mut core, "kapel", "style", "noise", Role::Center, None).map_err(|e| format!("{e:?}"))?;
        assert_eq!(count(&core, "check_switched_off"), 0);
        assert_eq!(
            system_checks_when("kapel", "U-1", core.events_after(0), &|_| false)?.len(),
            1
        );
        Ok(())
    }

    #[test]
    fn a_security_check_stays_on_and_gets_the_needs_fix_record() -> Result<(), Box<dyn std::error::Error>> {
        let (_dir, mut core) = core_with_check("security", Class::Security, 10)?;
        mark_not_helped(&mut core, "kapel", "style", "noise", Role::Center, None).map_err(|e| format!("{e:?}"))?;
        assert_eq!(count(&core, "security_check_needs_fix"), 1);
        assert_eq!(count(&core, "check_switched_off"), 0);
        assert_eq!(
            system_checks_when("kapel", "U-1", core.events_after(0), &|_| false)?.len(),
            1
        );
        Ok(())
    }
}
