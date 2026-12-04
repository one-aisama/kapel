//! The owner's archive, return and system switch of a project (R-134, R-135).

use crate::live::Live;
use kapel_core::core::Core;
use kapel_core::pages::Refusal;
use kapel_journal::Who;
use kapel_link::Done;
use kapel_model::Role;
use kapel_runs::list::RunList;
use kapel_wire::projectlife::{ProjectLifeError, archive_project, return_project, switch_project_system};

fn owner() -> Who {
    Who {
        role: Role::Owner,
        session: None,
        env: None,
        model: None,
    }
}

fn refusal(error: ProjectLifeError) -> Refusal {
    match error {
        ProjectLifeError::Core(e) => Refusal::Unavailable(e.to_string()),
        other => Refusal::Refused(other.to_string()),
    }
}

/// The answer naming the last journal event of `kind` in the project.
fn done(core: &Core, project: &str, kind: &str) -> Done {
    let events = core.events_after(0).iter().map(|r| r.event());
    let mut seq = events.filter(|e| e.project == project && e.kind == kind).map(|e| e.seq);
    Done { seq: seq.next_back() }
}

/// Archives the project, then has `live` stop the sessions it closed.
pub fn archive(core: &mut Core, list: &mut RunList, live: &mut dyn Live, project: &str) -> Result<Done, Refusal> {
    let archived = archive_project(core, list, project, owner()).map_err(refusal)?;
    live.close_sessions(&archived.closed_sessions);
    live.left_queue(project, &archived.left_queue);
    Ok(done(core, project, "project_archived"))
}

/// Brings an archived project back.
pub fn return_back(core: &mut Core, project: &str) -> Result<Done, Refusal> {
    return_project(core, project, owner()).map_err(refusal)?;
    Ok(done(core, project, "project_returned"))
}

/// Switches the system the project is built by.
pub fn switch(core: &mut Core, project: &str, system: &str) -> Result<Done, Refusal> {
    switch_project_system(core, project, owner(), system).map_err(refusal)?;
    Ok(done(core, project, "project_system_switched"))
}

#[cfg(test)]
mod tests {
    use super::*;
    use kapel_env::class::{Class, Element, ElementKind, Topic};
    use kapel_env::package::{Package, Version};
    use kapel_model::UnitStatus;
    use kapel_plan::MoveProof;
    use kapel_project::card::{ProjectKind, register};
    use kapel_project::registry::registration_event;
    use kapel_wire::status::record_move_in;
    use serde_json::json;
    use std::path::PathBuf;

    type R = Result<(), Box<dyn std::error::Error>>;

    /// A temp folder that is removed on drop.
    struct TestDir(PathBuf);

    impl Drop for TestDir {
        fn drop(&mut self) {
            drop(std::fs::remove_dir_all(&self.0));
        }
    }

    /// Remembers which sessions it was told to close.
    struct Spy(Vec<String>, Vec<String>);

    impl Live for Spy {
        fn close_sessions(&mut self, numbers: &[String]) {
            self.0.extend(numbers.iter().cloned());
        }
        fn left_queue(&mut self, project: &str, units: &[String]) {
            self.1.extend(units.iter().map(|unit| format!("{project}/{unit}")));
        }
    }

    /// A journal with the project "p" and its open session "1".
    fn journal(dir: &TestDir) -> Result<Core, Box<dyn std::error::Error>> {
        std::fs::create_dir_all(&dir.0)?;
        let mut core = Core::open(&dir.0.join("j.jsonl"))?;
        let element = Element {
            id: "a".into(),
            kind: ElementKind::Guard,
            class: Class::Quality,
            topic: Topic::Other,
            enabled: true,
            text: "x".into(),
        };
        let package = Package {
            version: Version(1),
            elements: vec![element],
            docs: vec![],
        };
        let card = register(1, "p", ProjectKind::Existing, &package).map_err(|e| format!("{e:?}"))?;
        core.record(registration_event(&card, owner())?)?;
        let data = json!({
            "number": "1", "device": "d", "folder": "f", "role": "executor", "model": "m",
            "effort": "low", "permissions": "default", "variant": "executor",
            "system": {"name": "web", "package_version": "1"}, "started_by": null,
        });
        for kind in ["session_created", "session_init"] {
            let who = json!({"role": "executor", "session": "1"});
            let event = json!({"seq": 0, "kind": kind, "project": "p", "who": who, "data": data});
            core.record(serde_json::from_value(event)?)?;
        }
        Ok(core)
    }

    #[test]
    fn archive_tells_live_which_units_left_the_merge_queue() -> R {
        let dir = TestDir(std::env::temp_dir().join(format!("kapel-pages-leftqueue-{}", std::process::id())));
        let mut core = journal(&dir)?;
        let queued = json!({"seq": 0, "kind": "run_queued", "project": "p", "unit": "U-1", "who": {"role": "program"}, "data": {}});
        core.record(serde_json::from_value(queued)?)?;
        let proof = MoveProof {
            merged: false,
            full_run_green: false,
        };
        for to in [
            UnitStatus::InList,
            UnitStatus::Running,
            UnitStatus::AtGate,
            UnitStatus::InMergeQueue,
        ] {
            record_move_in(&mut core, "p", "U-1", to, Role::Program, &proof).map_err(|e| format!("{e:?}"))?;
        }
        let mut spy = Spy(Vec::new(), Vec::new());
        archive(&mut core, &mut RunList::default(), &mut spy, "p").map_err(|e| format!("{e:?}"))?;
        assert_eq!(spy.1, ["p/U-1"]);
        Ok(())
    }

    #[test]
    fn archive_and_return_follow_the_owner_and_a_bad_switch_journals_nothing() -> R {
        let dir = TestDir(std::env::temp_dir().join(format!("kapel-pages-lifecycle-{}", std::process::id())));
        let mut core = journal(&dir)?;
        let (mut list, mut spy) = (RunList::default(), Spy(Vec::new(), Vec::new()));
        let archived = archive(&mut core, &mut list, &mut spy, "p").map_err(|e| format!("{e:?}"))?;
        assert_eq!(spy.0, ["1"]);
        assert!(archived.seq.is_some_and(|s| s > 0));
        let again = archive(&mut core, &mut list, &mut spy, "p");
        assert!(matches!(again, Err(Refusal::Refused(_))), "{again:?}");
        let back = return_back(&mut core, "p").map_err(|e| format!("{e:?}"))?;
        assert!(back.seq > archived.seq);
        let before = core.events_after(0).len();
        let bad = switch(&mut core, "p", "nowhere");
        assert!(matches!(bad, Err(Refusal::Refused(_))), "{bad:?}");
        assert_eq!(core.events_after(0).len(), before);
        Ok(())
    }
}
