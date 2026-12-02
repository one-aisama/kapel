//! The owner's creation of a project step by step, and what it can be created with (R-142).

use crate::connect::{connections, devices, systems};
use crate::live::Live;
use kapel_core::core::Core;
use kapel_core::pages::Refusal;
use kapel_journal::{Event, Recorded, Who};
use kapel_link::{Done, NewProject, NewProjectChoices};
use kapel_project::card::ProjectKind;
use kapel_project::registry::{register_next, registration_event, registry};
use kapel_wire::{projectlife::switch_project_system, systemword::systems_from_journal};
use serde_json::json;

/// Connected connections, devices not withdrawn, systems not archived.
pub fn choices(events: &[Recorded]) -> NewProjectChoices {
    let systems = systems(events).unwrap_or_default();
    NewProjectChoices {
        connections: connections(events).into_iter().filter(|c| c.connected).collect(),
        devices: devices(events).into_iter().filter(|d| d.state != "retired").collect(),
        systems: systems.into_iter().filter(|s| !s.archived).map(|s| s.name).collect(),
    }
}

/// Registers the project, sets its system and journals its creation in one batch, then starts the creation session;
/// a refused start is journaled and the project stays created.
pub fn create(core: &mut Core, live: &mut dyn Live, new: &NewProject) -> Result<Done, Refusal> {
    let refused = |why: &str| Refusal::Refused(why.to_string());
    let steps = [&new.name, &new.connection, &new.device, &new.folder, &new.system];
    if steps.iter().any(|step| step.trim().is_empty()) {
        return Err(refused("a step of the new project is blank"));
    }
    let events = core.events_after(0);
    let rows = connections(events);
    let connected = |name: &String| rows.iter().any(|row| row.connected && row.name == *name);
    if !connected(&new.connection) || !new.extra_connections.iter().all(connected) {
        return Err(refused("a connection is not connected"));
    }
    let store = systems_from_journal(events).map_err(|e| Refusal::Refused(format!("{e:?}")))?;
    let Some(entry) = store.get(&new.system).filter(|entry| !entry.is_archived()) else {
        return Err(refused("no such system"));
    };
    let package = entry.system().package.clone();
    let existing = registry(events);
    if existing.iter().any(|reg| reg.card.name == new.name) {
        return Err(refused("the name is registered"));
    }
    let seq = core.batch(|core| -> Result<u64, Box<dyn std::error::Error>> {
        let who: Who = serde_json::from_value(json!({"role": "owner"}))?;
        let reg = register_next(&existing, &new.name, ProjectKind::New, &package).map_err(|e| format!("{e:?}"))?;
        let seq = core.record(registration_event(&reg, who.clone())?)?.event().seq;
        switch_project_system(core, &new.name, who.clone(), &new.system)?;
        let who = serde_json::to_value(who)?;
        let created = json!({"seq": 0, "kind": "project_created", "project": new.name, "who": who, "data": new});
        core.record(serde_json::from_value::<Event>(created)?)?;
        Ok(seq)
    });
    let seq = seq.map_err(|e| Refusal::Unavailable(e.to_string()))?;
    if let Err(Refusal::Refused(reason) | Refusal::Unavailable(reason)) = live.start_creation_session(core, new) {
        let failed = json!({"seq": 0, "kind": "creation_session_failed", "project": new.name,
            "who": {"role": "program"}, "data": {"reason": reason}});
        let failed = serde_json::from_value::<Event>(failed).map_err(|e| Refusal::Unavailable(e.to_string()))?;
        // The project is created; a failed append sets the journal fault, which the core keeps.
        drop(core.record(failed));
    }
    Ok(Done { seq: Some(seq) })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{backend::Backend, live::NoLive};
    use kapel_link::{DeviceFolder, Page, Query};
    use kapel_system::envlink::{LinkKind, link_event};
    use serde_json::{Value, json};

    type R = Result<(), Box<dyn std::error::Error>>;

    /// A temp folder that is removed on drop.
    struct TestDir(std::path::PathBuf);

    impl Drop for TestDir {
        fn drop(&mut self) {
            drop(std::fs::remove_dir_all(&self.0));
        }
    }

    fn put(core: &mut Core, kind: &str, device: Option<&str>, data: Value) -> R {
        let event = json!({"seq": 0, "kind": kind, "project": "k", "who": {"role": "center", "session": "s1"}, "device": device, "data": data});
        core.record(serde_json::from_value(event)?)?;
        Ok(())
    }

    #[test]
    fn choices_leave_out_what_cannot_be_used() -> R {
        let dir = TestDir(std::env::temp_dir().join(format!("kapel-pages-create-{}", std::process::id())));
        std::fs::create_dir_all(&dir.0)?;
        let mut core = Core::open(&dir.0.join("j.jsonl"))?;
        let package = json!({"version": 1, "elements": [], "docs": []});
        for name in ["web", "old"] {
            let content = json!({"name": name, "logic": "l", "steps": [], "rules": [], "utilities": [], "hooks": [],
                "watchers": [], "counters": [], "plan_template": "t", "package": package});
            put(
                &mut core,
                "system_created",
                None,
                json!({"system": name, "content": content}),
            )?;
        }
        put(&mut core, "system_archived", None, json!({"system": "old"}))?;
        put(&mut core, "device_confirmed", Some("d1"), json!({}))?;
        put(&mut core, "device_retired", Some("d2"), json!({}))?;
        core.record(link_event(LinkKind::Connected, "claude_code"))?;
        let chosen = choices(core.events_after(0));
        let names: Vec<&str> = chosen.connections.iter().map(|c| c.name.as_str()).collect();
        let ids: Vec<&str> = chosen.devices.iter().map(|d| d.id.as_str()).collect();
        assert_eq!(
            (names, ids, chosen.systems),
            (["claude_code"].into(), ["d1"].into(), ["web".to_string()].into())
        );
        core.record(link_event(LinkKind::Disconnected, "claude_code"))?;
        let chosen = choices(core.events_after(0));
        assert_eq!(
            (chosen.connections.len(), chosen.devices.len(), chosen.systems),
            (0, 1, ["web".to_string()].into())
        );
        Ok(())
    }

    /// Remembers the creation sessions it was asked to start, and whether the project was already recorded.
    struct Spy(Vec<(String, bool)>);

    impl Live for Spy {
        fn start_creation_session(&mut self, core: &mut Core, new: &NewProject) -> Result<(), Refusal> {
            let mut events = core.events_after(0).iter().map(|r| r.event());
            let recorded = events.any(|e| e.kind == "project_created" && e.project == new.name);
            self.0.push((new.name.clone(), recorded));
            Ok(())
        }
    }

    #[test]
    fn a_created_project_shows_and_a_bad_step_journals_nothing() -> R {
        let dir = TestDir(std::env::temp_dir().join(format!("kapel-pages-created-{}", std::process::id())));
        std::fs::create_dir_all(&dir.0)?;
        let mut core = Core::open(&dir.0.join("j.jsonl"))?;
        let guard =
            json!({"id": "a", "kind": "guard", "class": "quality", "topic": "other", "enabled": true, "text": "x"});
        let package = json!({"version": 1, "elements": [guard], "docs": []});
        let system = json!({"name": "web", "logic": "l", "steps": [], "rules": [], "utilities": [], "hooks": [],
            "watchers": [], "counters": [], "plan_template": "t", "package": package});
        put(
            &mut core,
            "system_created",
            None,
            json!({"system": "web", "content": system}),
        )?;
        let new = NewProject {
            name: "p".into(),
            connection: "claude_code".into(),
            device: "d1".into(),
            folder: "/work/p".into(),
            extra_connections: vec![],
            extra_devices: vec![DeviceFolder {
                device: "d1".into(),
                folder: "/work/q".into(),
            }],
            system: "web".into(),
        };
        let mut spy = Spy(Vec::new());
        assert!(matches!(create(&mut core, &mut spy, &new), Err(Refusal::Refused(_))));
        core.record(link_event(LinkKind::Connected, "claude_code"))?;
        let before = core.events_after(0).len();
        for bad in [
            NewProject {
                folder: " ".into(),
                ..new.clone()
            },
            NewProject {
                extra_connections: vec!["x".into()],
                ..new.clone()
            },
        ] {
            assert!(matches!(create(&mut core, &mut spy, &bad), Err(Refusal::Refused(_))));
        }
        assert_eq!(core.events_after(0).len(), before);
        assert!(
            create(&mut core, &mut spy, &new)
                .map_err(|e| format!("{e:?}"))?
                .seq
                .is_some()
        );
        assert_eq!(spy.0, [("p".to_string(), true)]);
        let after = core.events_after(0).len();
        assert!(matches!(create(&mut core, &mut spy, &new), Err(Refusal::Refused(_))));
        assert_eq!(core.events_after(0).len(), after);
        let mut backend = Backend::new(NoLive);
        let Page::Projects(rows) = backend
            .page_at(&core, &Query::Projects, 0)
            .map_err(|e| format!("{e:?}"))?
        else {
            return Err("no projects page".into());
        };
        assert_eq!(rows[0].system.as_deref(), Some("web"));
        let info = Query::ProjectInfo { project: "p".into() };
        let Page::ProjectInfo(info) = backend.page_at(&core, &info, 0).map_err(|e| format!("{e:?}"))? else {
            return Err("no info".into());
        };
        let folders: Vec<&str> = info.folders.iter().map(|f| f.folder.as_str()).collect();
        assert_eq!(folders, ["/work/p", "/work/q"]);
        let unhosted = NewProject {
            name: "q".into(),
            ..new
        };
        let done = create(&mut core, &mut NoLive, &unhosted).map_err(|e| format!("{e:?}"))?;
        assert!(done.seq.is_some());
        let last = core.events_after(0).last().ok_or("empty journal")?.event();
        assert_eq!(
            (last.kind.as_str(), last.project.as_str(), &last.data),
            (
                "creation_session_failed",
                "q",
                &Some(json!({"reason": "no live session host"}))
            )
        );
        Ok(())
    }
}
