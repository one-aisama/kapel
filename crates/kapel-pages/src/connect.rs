//! The rows of the connect and systems pages, folded from the journal (R-120, R-136, R-137, R-138).

use kapel_journal::Recorded;
use kapel_link::{ConnectionRow, DeviceRow, SystemRow};
use kapel_project::systemuse::users_of;
use kapel_system::envlink::Environments;
use kapel_system::feed::Harness;
use kapel_wire::{envjournal::role_uses, envsessions::open_sessions, systemword::systems_from_journal};
use std::collections::{BTreeMap, BTreeSet};

/// One row for every device of the journal, withdrawn ones too, sorted by id.
pub fn devices(events: &[Recorded]) -> Vec<DeviceRow> {
    let mut states = BTreeMap::new();
    for event in events.iter().map(Recorded::event) {
        let state = match event.kind.as_str() {
            "device_added" | "device_reconnected" => "checking",
            "device_confirmed" => "in_pool",
            "device_vanished" => "vanished",
            "device_retired" => "retired",
            _ => continue,
        };
        if let Some(id) = &event.device {
            states.insert(id, state);
        }
    }
    let row = |(id, state): (&String, &str)| DeviceRow {
        id: id.clone(),
        state: state.into(),
    };
    states.into_iter().map(row).collect()
}

/// One row for every environment that can be connected.
pub fn connections(events: &[Recorded]) -> Vec<ConnectionRow> {
    let links = Environments::from_events(events);
    let (uses, open) = (role_uses(events), open_sessions(events));
    Harness::CONNECTABLE
        .map(Harness::name)
        .into_iter()
        .map(|name| {
            let projects: BTreeSet<&String> = uses
                .iter()
                .filter(|held| held.environment == name && !held.project_archived)
                .map(|held| &held.project)
                .collect();
            ConnectionRow {
                name: name.into(),
                connected: links.is_connected(name),
                projects: projects.into_iter().cloned().collect(),
                open_sessions: open.iter().filter(|s| s.environment == name).map(|_| 1).sum(),
                harness: name.into(),
                device: String::new(),
                login: String::new(),
            }
        })
        .collect()
}

/// One row for every system, archived ones too, sorted by name.
pub fn systems(events: &[Recorded]) -> Result<Vec<SystemRow>, String> {
    let store = systems_from_journal(events).map_err(|error| format!("{error:?}"))?;
    let rows = store.names().into_iter().filter_map(|name| {
        let entry = store.get(name)?;
        Some(SystemRow {
            name: name.into(),
            archived: entry.is_archived(),
            projects: users_of(name, events),
            copied_from: entry.origin().map(|origin| origin.system.clone()),
        })
    });
    Ok(rows.collect())
}

#[cfg(test)]
mod tests {
    use super::*;
    use kapel_core::core::Core;
    use kapel_system::envlink::{LinkKind, link_event};
    use serde_json::{Value, json};
    use std::path::PathBuf;

    type R = Result<(), Box<dyn std::error::Error>>;

    /// A temp folder that is removed on drop.
    struct TestDir(PathBuf);

    impl Drop for TestDir {
        fn drop(&mut self) {
            drop(std::fs::remove_dir_all(&self.0));
        }
    }

    /// Records an event of `project` made by `role`, about `device` when there is one.
    fn put(core: &mut Core, project: &str, kind: &str, role: &str, device: Option<&str>, data: Value) -> R {
        let who = json!({"role": role, "session": "s1"});
        let event = json!({"seq": 0, "kind": kind, "project": project, "who": who, "device": device, "data": data});
        core.record(serde_json::from_value(event)?)?;
        Ok(())
    }

    #[test]
    fn the_rows_follow_the_journal() -> R {
        let dir = TestDir(std::env::temp_dir().join(format!("kapel-pages-connect-{}", std::process::id())));
        std::fs::create_dir_all(&dir.0)?;
        let mut core = Core::open(&dir.0.join("j.jsonl"))?;
        for step in ["added e", "vanished c", "confirmed b", "retired a", "reconnected d"] {
            let (kind, device) = step.split_once(' ').ok_or("no device")?;
            let kind = format!("device_{kind}");
            put(&mut core, "kapel", &kind, "program", Some(device), json!({}))?;
        }
        let rows = devices(core.events_after(0)).into_iter();
        let states: Vec<String> = rows.map(|row| format!("{} {}", row.id, row.state)).collect();
        assert_eq!(
            states,
            ["a retired", "b in_pool", "c vanished", "d checking", "e checking"]
        );

        let package = json!({"version": 1, "elements": [], "docs": []});
        for (number, name) in [(1, "p"), (2, "gone")] {
            let card = json!({"number": number, "name": name, "kind": "new", "package": 1});
            let data = json!({"card": card, "package": package});
            put(&mut core, name, "project_registered", "owner", None, data)?;
        }
        put(&mut core, "gone", "project_archived", "owner", None, json!({}))?;
        let session = json!({
            "number": "1", "device": "d", "folder": "f", "role": "executor", "model": "m",
            "effort": "low", "permissions": "default", "variant": "executor",
            "system": {"name": "web", "package_version": "1"},
        });
        put(&mut core, "p", "session_created", "executor", None, session)?;
        core.record(link_event(LinkKind::Connected, "claude_code"))?;
        let mut row = ConnectionRow {
            name: "claude_code".into(),
            connected: true,
            projects: vec!["p".into()],
            open_sessions: 1,
            harness: "claude_code".into(),
            device: String::new(),
            login: String::new(),
        };
        assert_eq!(connections(core.events_after(0)), std::slice::from_ref(&row));
        core.record(link_event(LinkKind::Disconnected, "claude_code"))?;
        row.connected = false;
        assert_eq!(connections(core.events_after(0)), [row]);

        let content = |name: &str| {
            json!({
                "name": name, "logic": "l", "steps": [], "rules": [], "utilities": [], "hooks": [],
                "watchers": [], "counters": [], "plan_template": "t", "package": package,
            })
        };
        let data = json!({"system": "web", "content": content("web")});
        put(&mut core, "p", "system_created", "center", None, data)?;
        let origin = json!({"system": "web", "version": 1});
        let data = json!({"system": "docs", "origin": origin, "content": content("docs")});
        put(&mut core, "p", "system_copied", "center", None, data)?;
        let (web, docs) = (json!({"system": "web"}), json!({"system": "docs"}));
        put(&mut core, "p", "project_system_switched", "owner", None, web)?;
        put(&mut core, "p", "system_archived", "owner", None, docs)?;
        let expected = json!([
            {"name": "docs", "archived": true, "projects": [], "copied_from": "web"},
            {"name": "web", "archived": false, "projects": ["p"], "copied_from": null},
        ]);
        assert_eq!(serde_json::to_value(systems(core.events_after(0))?)?, expected);
        put(&mut core, "p", "system_created", "center", None, json!({}))?;
        assert!(systems(core.events_after(0)).is_err_and(|error| error.contains("Replay")));
        Ok(())
    }
}
