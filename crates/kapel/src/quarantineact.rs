//! Unstable tests are quarantined, each with a drafted plan item to fix it (R-150).

use kapel_core::core::Core;
use kapel_env::declared::Value;
use kapel_model::Role;
use kapel_wire::declaredvalue::effective_settings;
use kapel_wire::plan::plan_change_event;
use kapel_wire::quarantinelog::{record_quarantine, replay};
use kapel_wire::wave::last_wave;
use serde_json::json;

/// Quarantines each unstable test of `project` that was never quarantined, with a drafted plan item
/// of the project's current wave; does nothing unless the setting `flaky_quarantine` is on.
/// A refused test does not stop the others: the first refusal is returned after all were tried.
pub(crate) fn quarantine_unstable(core: &mut Core, project: &str) -> Result<(), String> {
    let events = core.events_after(0);
    let settings = effective_settings(events, project).unwrap_or_default();
    let on = settings.iter().any(|one| {
        let set = &one.setting;
        set.declaration.name == "flaky_quarantine" && set.current == Value::Text("on".to_owned())
    });
    if !on {
        return Ok(());
    }
    let mut unstable = replay(events, project).0.unstable();
    // A test released from quarantine is not taken out again.
    unstable.retain(|test| {
        !events.iter().map(|recorded| recorded.event()).any(|event| {
            let named = event.data.as_ref().is_some_and(|data| data["test"] == test.as_str());
            event.project == project && event.kind == "test_quarantined" && named
        })
    });
    let wave = last_wave(events, project).map_or(1, |last| last.wave);
    let mut refused = Ok(());
    for test in unstable {
        let id = format!("unstable-{}", core.next_seq().map_err(|e| format!("{e:?}"))?);
        let parent = ["kapel:R-150".to_owned()];
        let mut event = plan_change_event(project, "added", &id, &parent, Role::Program);
        if let Some(data) = &mut event.data {
            data["title"] = json!(format!("Fix unstable test: {test}"));
            data["wave"] = json!(wave);
            data["view"] = json!(false);
        }
        let known = std::slice::from_ref(&id);
        // One write: a refused quarantine leaves no draft behind.
        let written = core.batch(|core| {
            core.record(event)?;
            record_quarantine(core, project, &test, &id, known, on)
        });
        refused = refused.and(written.map_err(|e| e.to_string()));
    }
    refused
}

#[cfg(test)]
mod tests {
    use kapel_env::change::Actor;
    use kapel_journal::Who;
    use kapel_project::card::ProjectKind;

    use super::*;
    use crate::recover::program_event;
    use crate::testdir::TestDir;

    #[test]
    fn an_unstable_test_gets_one_draft_and_one_quarantine_only_while_on() -> Result<(), Box<dyn std::error::Error>> {
        let owner = Who {
            role: Role::Owner,
            session: None,
            env: None,
            model: None,
        };
        let dir = TestDir::new("quarantineact", "unstable")?;
        let mut core = Core::open(&dir.join("j.jsonl"))?;
        crate::firststart::prepare(&mut core)?;
        let kind = ProjectKind::New;
        let registered = crate::wire_register::register_event(core.events_after(0), "demo", kind, owner.clone())?;
        core.record(registered.ok_or("registered twice")?.1)?;
        kapel_wire::projectlife::switch_project_system(&mut core, "demo", owner, "default")
            .map_err(|e| format!("{e:?}"))?;
        for pass in [true, false] {
            let mut event = program_event("demo", "test_outcome", None);
            event.data = Some(json!({"test": "t1", "input": "abc", "pass": pass}));
            core.record(event)?;
        }
        let set = |core: &mut Core, value: &str| -> Result<(), Box<dyn std::error::Error>> {
            let all = effective_settings(core.events_after(0), "demo")?;
            let settings: Vec<_> = all.into_iter().map(|one| one.setting).collect();
            let value = Value::Text(value.to_owned());
            let name = "flaky_quarantine";
            kapel_wire::declaredlog::override_setting(core, "demo", &settings, name, value, &Actor::Center, "test")?;
            Ok(())
        };
        set(&mut core, "off")?;
        let before = core.events_after(0).len();
        quarantine_unstable(&mut core, "demo")?;
        assert_eq!(core.events_after(0).len(), before);
        set(&mut core, "on")?;
        quarantine_unstable(&mut core, "demo")?;
        quarantine_unstable(&mut core, "demo")?;
        let of_kind = |core: &Core, kind: &str| -> Vec<_> {
            let events = core.events_after(0).iter().map(|recorded| recorded.event());
            events
                .filter(|e| e.kind == kind)
                .filter_map(|e| e.data.clone())
                .collect()
        };
        let drafts = of_kind(&core, "plan_change");
        let quarantines = of_kind(&core, "test_quarantined");
        assert_eq!((drafts.len(), quarantines.len()), (1, 1));
        assert_eq!(drafts[0]["title"], "Fix unstable test: t1");
        assert_eq!(drafts[0]["parent"], json!(["kapel:R-150"]));
        assert_eq!(quarantines[0]["item"], drafts[0]["item"]);
        // A blank test name is refused and sorts first; the test after it is still quarantined.
        for (test, pass) in [(" ", true), (" ", false), ("t2", true), ("t2", false)] {
            let mut event = program_event("demo", "test_outcome", None);
            event.data = Some(json!({"test": test, "input": "abc", "pass": pass}));
            core.record(event)?;
        }
        assert!(quarantine_unstable(&mut core, "demo").is_err());
        let drafts = of_kind(&core, "plan_change");
        let quarantines = of_kind(&core, "test_quarantined");
        assert_eq!((drafts.len(), quarantines.len()), (2, 2));
        assert_eq!(drafts[1]["title"], "Fix unstable test: t2");
        assert_eq!(quarantines[1]["test"], "t2");
        assert_eq!(quarantines[1]["item"], drafts[1]["item"]);
        Ok(())
    }
}
