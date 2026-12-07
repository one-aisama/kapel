//! A crashed gate step is recorded; a crashed system check also returns its system's package (R-096, R-117).

use kapel_core::core::Core;
use kapel_project::systemuse::system_of_unit;
use kapel_runs::local::Crashed;
use kapel_wire::guardcrash::{check_crashed, guard_crashed_without_package};
use kapel_wire::systemchecks::system_checks_when;
use kapel_wire::systemword::systems_from_journal;

/// The package version of the unit's system as the journal has it now.
pub fn package_version(project: &str, unit: &str, events: &[kapel_journal::Recorded]) -> Option<u32> {
    let name = system_of_unit(project, unit, events)?;
    let store = systems_from_journal(events).ok()?;
    Some(store.get(&name)?.system().version().0)
}

/// Records every crashed step of a gate; `version` is the one its checks were read from.
pub fn record_crashes(core: &mut Core, project: &str, unit: &str, version: Option<u32>, crashed: &[Crashed]) {
    let system = system_of_unit(project, unit, core.events_after(0));
    for step in crashed {
        let id = step.step.strip_prefix("system check ");
        let done = match (id, &system, version) {
            (Some(id), Some(system), Some(ran)) => check_crashed(core, project, system, id, Some(step.exit), ran),
            _ => guard_crashed_without_package(core, project, &step.step, &format!("exit {}", step.exit)),
        };
        if let Err(error) = done {
            eprintln!("kapel: the crash of {:?} is not recorded: {error:?}", step.step);
        }
    }
}

/// Records every crashed step of a full run once: a system check for the first of `units` whose
/// system holds it. `seen` is the length of the journal the steps of the run were read from.
pub fn record_full_crashes(core: &mut Core, project: &str, units: &[String], seen: usize, crashed: &[Crashed]) {
    for step in crashed {
        let events = &core.events_after(0)[..seen];
        let owner = step.step.strip_prefix("system check ").and_then(|id| {
            units.iter().find(|unit| {
                system_checks_when(project, unit, events, &|_| true)
                    .is_ok_and(|checks| checks.iter().any(|check| check.id == id))
            })
        });
        // No unit has no system: the crash is then one of a guard without a package.
        let unit = owner.map_or("", String::as_str);
        let version = package_version(project, unit, events);
        record_crashes(core, project, unit, version, std::slice::from_ref(step));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testdir::TestDir;
    use kapel_env::change::Actor;
    use kapel_env::package::{Package, Version};
    use kapel_journal::Who;
    use kapel_model::Role;
    use kapel_system::edit::Edit;
    use kapel_system::{record::Author, system::System};
    use kapel_wire::systemword::{Asked, change_system, create_system};

    #[test]
    fn a_crashed_check_is_recorded_and_its_system_rolls_back() -> Result<(), Box<dyn std::error::Error>> {
        let dir = TestDir::new("kapel-guard", "crash")?;
        let mut core = Core::open(&dir.join("j.jsonl"))?;
        let who = Who {
            role: Role::Center,
            session: Some("s7".into()),
            env: None,
            model: None,
        };
        let author = Author::new(who).map_err(|e| format!("{e:?}"))?;
        let asked = Asked {
            project: "p",
            actor: &Actor::Center,
            author: &author,
        };
        let package = Package {
            version: Version(1),
            elements: vec![],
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
            package,
        };
        create_system(&mut core, asked, web).map_err(|e| format!("{e:?}"))?;
        change_system(&mut core, asked, "web", &Edit::SetLogic("worse".into()), "tweak")
            .map_err(|e| format!("{e:?}"))?;
        let given = serde_json::json!({"seq": 0, "kind": "unit_given_out", "project": "p", "unit": "U-1",
            "who": {"role": "program"}, "data": {"system": "web"}});
        core.record(serde_json::from_value(given)?)?;
        let version = package_version("p", "U-1", core.events_after(0));
        assert_eq!(version, Some(2));
        let step = |step: &str| Crashed {
            step: step.to_owned(),
            exit: -9,
        };
        record_crashes(
            &mut core,
            "p",
            "U-1",
            version,
            &[step("system check style"), step("build")],
        );
        let kinds: Vec<_> = core.events_after(0).iter().map(|r| r.event().kind.as_str()).collect();
        let count = |kind: &str| kinds.iter().filter(|k| **k == kind).count();
        assert_eq!((count("guard_crashed"), count("package_restore_failed")), (2, 0));
        assert_eq!(count("package_restored"), 1);
        let restored = package_version("p", "U-1", core.events_after(0));
        assert_eq!(restored, Some(3));
        Ok(())
    }
}
