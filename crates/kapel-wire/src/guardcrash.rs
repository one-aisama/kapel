//! A crashed check is recorded and its system package returns to the previous version (R-096, R-117).

use kapel_core::core::Core;
use kapel_journal::Who;
use kapel_model::Role;
use kapel_system::record::Author;
use kapel_system::restore::RestoreRefused;
use serde_json::json;

use crate::base::draft_in;
use crate::failure::record_guard_crash;
use crate::systemword::{LiveError, systems_from_journal};

/// Records only the crash of a guard that has no package to return; `why` joins the guard name.
pub fn guard_crashed_without_package(core: &mut Core, project: &str, guard: &str, why: &str) -> Result<(), LiveError> {
    let named = format!("{guard}: {why}");
    record_guard_crash(core, project, &named, None)
        .map(drop)
        .map_err(LiveError::Journal)
}

/// Records the crash of `check_id` and returns `system` to the version before `ran_version`.
/// A report for a version that is no longer current records nothing more (R-096, R-117).
pub fn check_crashed(
    core: &mut Core,
    project: &str,
    system: &str,
    check_id: &str,
    exit: Option<i32>,
    ran_version: u32,
) -> Result<(), LiveError> {
    record_guard_crash(core, project, check_id, exit).map_err(LiveError::Journal)?;
    let mut store = systems_from_journal(core.events_after(0)).map_err(LiveError::History)?;
    let who = Who {
        role: Role::Center,
        session: Some(check_id.to_string()),
        env: None,
        model: None,
    };
    let why = format!("check {check_id} crashed");
    let attempt = Author::new(who)
        .map_err(|e| format!("{e:?}"))
        .map(|author| store.restore_previous(system, ran_version, &why, &author));
    let (kind, data) = match attempt {
        Ok(Err(RestoreRefused::NotCurrent)) => return Ok(()),
        Ok(Ok(draft)) => {
            let to = draft.package_version.parse::<u32>().ok();
            let data = json!({"system": system, "from": ran_version, "to": to, "check": check_id});
            let seq = core.next_seq().map_err(LiveError::Journal)?;
            core.append(draft.into_event(seq, project))
                .map_err(LiveError::Journal)?;
            ("package_restored", data)
        }
        Ok(Err(refused)) => (
            "package_restore_failed",
            json!({"system": system, "check": check_id, "reason": format!("{refused:?}")}),
        ),
        Err(reason) => (
            "package_restore_failed",
            json!({"system": system, "check": check_id, "reason": reason}),
        ),
    };
    core.record(draft_in(project, kind, Role::Program, None, data))
        .map(drop)
        .map_err(LiveError::Journal)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::systemword::{Asked, change_system, create_system};
    use crate::testdir::TestDir;
    use kapel_env::change::Actor;
    use kapel_env::package::{Package, Version};
    use kapel_system::edit::Edit;
    use kapel_system::system::System;

    /// A journal with system "web" at version 1, or at version 2 after one change.
    fn core_with_web(name: &str, changed: bool) -> Result<(TestDir, Core), Box<dyn std::error::Error>> {
        let dir = TestDir::new("guardcrash", name)?;
        let mut core = Core::open(&dir.join("journal.jsonl"))?;
        let who = Who {
            role: Role::Center,
            session: Some("s7".into()),
            env: None,
            model: None,
        };
        let author = Author::new(who).map_err(|e| format!("{e:?}"))?;
        let asked = Asked {
            project: "kapel",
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
        if changed {
            change_system(&mut core, asked, "web", &Edit::SetLogic("worse".into()), "tweak")
                .map_err(|e| format!("{e:?}"))?;
        }
        Ok((dir, core))
    }

    fn count(core: &Core, kind: &str) -> usize {
        core.events_after(0).iter().filter(|r| r.event().kind == kind).count()
    }

    #[test]
    fn a_crash_restores_the_previous_version_once() -> Result<(), Box<dyn std::error::Error>> {
        let (_dir, mut core) = core_with_web("once", true)?;
        for _ in 0..2 {
            check_crashed(&mut core, "web", "web", "c1", Some(3), 2).map_err(|e| format!("{e:?}"))?;
        }
        assert_eq!((count(&core, "guard_crashed"), count(&core, "system_changed")), (2, 2));
        assert_eq!(count(&core, "package_restored"), 1);
        assert_eq!(count(&core, "package_restore_failed"), 0);
        let restored = core
            .events_after(0)
            .iter()
            .find(|r| r.event().kind == "package_restored");
        let data = restored.map(|r| r.event().data.clone()).flatten();
        assert_eq!(data, Some(json!({"system": "web", "from": 2, "to": 3, "check": "c1"})));
        let store = systems_from_journal(core.events_after(0)).map_err(|e| format!("{e:?}"))?;
        assert_eq!(store.get("web").map(|e| e.system().version().0), Some(3));
        Ok(())
    }

    #[test]
    fn with_no_previous_version_the_failure_is_recorded() -> Result<(), Box<dyn std::error::Error>> {
        let (_dir, mut core) = core_with_web("none", false)?;
        check_crashed(&mut core, "web", "web", "c1", None, 1).map_err(|e| format!("{e:?}"))?;
        guard_crashed_without_package(&mut core, "web", "g2", "no package").map_err(|e| format!("{e:?}"))?;
        assert_eq!(
            (count(&core, "guard_crashed"), count(&core, "package_restore_failed")),
            (2, 1)
        );
        assert_eq!(
            (count(&core, "system_changed"), count(&core, "package_restored")),
            (0, 0)
        );
        Ok(())
    }
}
