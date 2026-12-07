//! The rows of the connect and systems pages, folded from the journal (R-120, R-136, R-137, R-138).

use kapel_core::pages::Refusal;
use kapel_device::DeviceCard;
use kapel_journal::Recorded;
use kapel_link::{ConnectionRecordRow, ConnectionRow, DeviceDraft, DeviceRow, SystemRow};
use kapel_project::{connections::project_connections, systemuse::users_of};
use kapel_sessions::Registry;
use kapel_system::connection::Connections;
use kapel_system::envlink::Environments;
use kapel_system::feed::Harness;
use kapel_wire::{
    connectionchoice::connection_choices, envjournal::role_uses, envsessions::open_sessions,
    systemword::systems_from_journal,
};
use std::collections::{BTreeMap, BTreeSet};

/// One row for every device of the journal, withdrawn ones too, sorted by id; a device with a card in `cards` carries it.
pub fn devices(events: &[Recorded], cards: &[DeviceCard]) -> Vec<DeviceRow> {
    let mut states = BTreeMap::new();
    for event in events.iter().map(Recorded::event) {
        let state = match event.kind.as_str() {
            "device_added" | "device_reconnected" => "checking",
            "device_confirmed" => "in_pool",
            "device_rejected" => "rejected",
            "device_vanished" => "vanished",
            "device_retired" => "retired",
            _ => continue,
        };
        if let Some(id) = &event.device {
            states.insert(id, state);
        }
    }
    let row = |(id, state): (&String, &str)| {
        let row = DeviceRow {
            id: id.clone(),
            state: state.into(),
            ..DeviceRow::default()
        };
        let Some(card) = cards.iter().find(|card| card.id.as_str() == id) else {
            return row;
        };
        DeviceRow {
            os: format!("{:?}", card.os).to_lowercase(),
            os_version: card.os_version.clone(),
            memory_mib: card.memory_mib,
            programs: card.programs.keys().cloned().collect(),
            projects: card.projects.clone(),
            kind: format!("{:?}", card.kind).to_lowercase(),
            ..row
        }
    };
    states.into_iter().map(row).collect()
}

/// Refuses a new device form with a blank field.
pub(crate) fn filled(draft: &DeviceDraft) -> Result<(), Refusal> {
    let fields = [
        ("name", &draft.name),
        ("address", &draft.address),
        ("user", &draft.user),
        ("key file path", &draft.key_path),
        ("work folder", &draft.work_folder),
    ];
    match fields.iter().find(|(_, value)| value.trim().is_empty()) {
        Some((field, _)) => Err(Refusal::Refused(format!("the {field} is blank"))),
        None => Ok(()),
    }
}

/// Whether `harness` on `device` cannot be used: the latest check of the device `local` found no Claude Code there.
pub(crate) fn missing_here(events: &[Recorded], harness: &str, device: &str) -> bool {
    if harness != "claude_code" || device != "local" {
        return false;
    }
    let check = events.iter().rev().map(Recorded::event).find(|event| {
        event.device.as_deref() == Some(device) && matches!(event.kind.as_str(), "device_confirmed" | "device_rejected")
    });
    let rejected = check.filter(|event| event.kind == "device_rejected");
    let reason = rejected.and_then(|event| event.data.as_ref()?.get("reason")?.as_str());
    reason.is_some_and(|reasons| reasons.split(',').any(|reason| reason == "claude_missing"))
}

/// The model and the effort the owner chose for a connection; empty while none is chosen.
pub(crate) fn chosen(events: &[Recorded], name: &str) -> (String, String) {
    let (model, effort) = connection_choices(events).remove(name).unwrap_or_default();
    (model.unwrap_or_default(), effort.unwrap_or_default())
}

/// One row for every environment that can be connected.
pub fn connections(events: &[Recorded]) -> Vec<ConnectionRow> {
    let links = Environments::from_events(events);
    let (uses, open) = (role_uses(events), open_sessions(events));
    let choices = connection_choices(events);
    Harness::CONNECTABLE
        .map(Harness::name)
        .into_iter()
        .map(|name| {
            let projects: BTreeSet<&String> = uses
                .iter()
                .filter(|held| held.environment == name && !held.project_archived)
                .map(|held| &held.project)
                .collect();
            let (model, effort) = choices.get(name).cloned().unwrap_or_default();
            ConnectionRow {
                name: name.into(),
                connected: links.is_connected(name) && !missing_here(events, name, "local"),
                projects: projects.into_iter().cloned().collect(),
                open_sessions: open.iter().filter(|s| s.environment == name).map(|_| 1).sum(),
                harness: name.into(),
                device: String::new(),
                login: String::new(),
                model: model.unwrap_or_default(),
                effort: effort.unwrap_or_default(),
            }
        })
        .collect()
}

/// The number of sessions not yet ended that run on the connection `name`.
pub fn open_on_connection(sessions: &Registry, name: &str) -> u32 {
    sessions
        .list()
        .into_iter()
        .filter(|entry| {
            entry.state.is_none_or(|state| !state.is_terminal()) && entry.record.connection.as_deref() == Some(name)
        })
        .map(|_| 1)
        .sum()
}

/// One row for every connection the project lists, the primary first; none while it has no listing (R-140).
pub fn connection_records(events: &[Recorded], project: &str) -> Vec<ConnectionRecordRow> {
    let Some(listing) = project_connections(project, events) else {
        return Vec::new();
    };
    let links = Environments::from_events(events);
    let (added, sessions) = (Connections::from_events(events), Registry::from_events(events));
    let row = |name: &str| {
        let record = added.get(name);
        ConnectionRecordRow {
            name: name.to_string(),
            harness: record.map(|c| c.harness.clone()).unwrap_or_default(),
            login: record.map(|c| c.login.clone()).unwrap_or_default(),
            device: record.map(|c| c.device.clone()).unwrap_or_default(),
            connected: record.is_some_and(|c| links.is_connected(&c.harness)),
            primary: name == listing.primary,
            open_sessions: open_on_connection(&sessions, name),
        }
    };
    listing.order().into_iter().map(row).collect()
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
    use crate::backend::Backend;
    use crate::live::{Job, Live, NoLive};
    use kapel_core::core::Core;
    use kapel_core::pages::Pages;
    use kapel_link::{Action, DeviceCheck, Page, Query};
    use kapel_project::connections::CONNECTIONS_SET;
    use kapel_system::connection::{Connection, added_event};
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
    fn a_rejected_device_and_its_missing_claude_show_until_confirmed() -> R {
        let dir = TestDir(std::env::temp_dir().join(format!("kapel-pages-rejected-{}", std::process::id())));
        std::fs::create_dir_all(&dir.0)?;
        let mut core = Core::open(&dir.0.join("j.jsonl"))?;
        core.record(link_event(LinkKind::Connected, "claude_code"))?;
        let missing = "memory_overstated,claude_missing";
        for (kind, device, reason, state, connected) in [
            ("device_rejected", "far", missing, "rejected", true),
            ("device_rejected", "local", missing, "rejected", false),
            ("device_added", "local", "", "checking", false),
            ("device_confirmed", "far", "", "in_pool", false),
            ("device_confirmed", "local", "", "in_pool", true),
            (
                "device_rejected",
                "local",
                "claude_version_not_pinned",
                "rejected",
                true,
            ),
        ] {
            let data = json!({"reason": reason});
            put(&mut core, "kapel", kind, "program", Some(device), data)?;
            let rows = devices(core.events_after(0), &[]);
            let row = rows.iter().find(|row| row.id == device).ok_or("no row")?;
            assert_eq!(row.state, state);
            let rows = connections(core.events_after(0));
            let claude = rows.iter().find(|row| row.name == "claude_code").ok_or("no claude")?;
            assert_eq!(claude.connected, connected, "{kind} {device} {reason}");
        }
        Ok(())
    }

    #[test]
    fn a_device_card_fills_the_row_and_a_device_without_one_stays_empty() -> R {
        let dir = TestDir(std::env::temp_dir().join(format!("kapel-pages-connect-card-{}", std::process::id())));
        std::fs::create_dir_all(&dir.0)?;
        let mut core = Core::open(&dir.0.join("j.jsonl"))?;
        for device in ["d1", "d2"] {
            put(&mut core, "kapel", "device_added", "program", Some(device), json!({}))?;
        }
        let text = "[[device]]\nid = \"d1\"\nos = \"linux\"\nos_version = \"1.0\"\nmemory_mib = 1024\n\
                    env_version = \"0.1\"\nprojects = [\"p\"]\nkind = \"cloud\"\n\
                    [device.processor]\ncores = 2\nmodel = \"x\"\n[device.programs]\ngit = \"2.50\"\n";
        let cards = kapel_device::parse_devices(text).map_err(|e| format!("{e:?}"))?;
        let rows = devices(core.events_after(0), &cards);
        let first = DeviceRow {
            id: "d1".into(),
            state: "checking".into(),
            os: "linux".into(),
            os_version: "1.0".into(),
            memory_mib: 1024,
            programs: vec!["git".into()],
            projects: vec!["p".into()],
            kind: "cloud".into(),
        };
        let second = DeviceRow {
            id: "d2".into(),
            state: "checking".into(),
            ..DeviceRow::default()
        };
        assert_eq!(rows, [first, second]);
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
        let rows = devices(core.events_after(0), &[]).into_iter();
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
            model: String::new(),
            effort: String::new(),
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

    #[test]
    fn the_connection_records_of_a_project_show_its_listed_ones_the_primary_first() -> R {
        let dir = TestDir(std::env::temp_dir().join(format!("kapel-pages-records-{}", std::process::id())));
        std::fs::create_dir_all(&dir.0)?;
        let mut core = Core::open(&dir.0.join("j.jsonl"))?;
        let package = json!({"version": 1, "elements": [], "docs": []});
        let card = json!({"number": 1, "name": "p", "kind": "new", "package": 1});
        let data = json!({"card": card, "package": package});
        put(&mut core, "p", "project_registered", "owner", None, data)?;
        for name in ["a", "b", "c"] {
            core.record(added_event(&Connection {
                name: name.into(),
                harness: "claude_code".into(),
                login: format!("login-{name}"),
                device: "d1".into(),
            }))?;
        }
        core.record(link_event(LinkKind::Connected, "claude_code"))?;
        let session = json!({
            "number": "1", "device": "d1", "folder": "f", "role": "executor", "model": "m",
            "effort": "low", "permissions": "default", "variant": "executor",
            "system": {"name": "web", "package_version": "1"}, "connection": "c",
        });
        put(&mut core, "p", "session_created", "executor", None, session)?;
        let mut backend = Backend::new(NoLive);
        let query = Query::ConnectionRecords { project: "p".into() };
        assert_eq!(backend.page_at(&core, &query, 0), Ok(Page::ConnectionRecords(vec![])));
        let set = Action::SetProjectConnections {
            project: "p".into(),
            connections: vec!["a".into(), "c".into()],
            primary: "c".into(),
        };
        backend.act(&mut core, &set).map_err(|e| format!("{e:?}"))?;
        let row = |name: &str, primary: bool, open_sessions: u32| ConnectionRecordRow {
            name: name.into(),
            harness: "claude_code".into(),
            login: format!("login-{name}"),
            device: "d1".into(),
            connected: true,
            primary,
            open_sessions,
        };
        let expected = vec![row("c", true, 1), row("a", false, 0)];
        assert_eq!(backend.page_at(&core, &query, 0), Ok(Page::ConnectionRecords(expected)));
        let unknown = Query::ConnectionRecords { project: "nope".into() };
        let refused = backend.page_at(&core, &unknown, 0);
        assert!(matches!(refused, Err(Refusal::Refused(_))), "{refused:?}");
        Ok(())
    }

    #[test]
    fn a_connection_without_a_record_or_a_connected_harness_shows_as_not_connected() -> R {
        let dir = TestDir(std::env::temp_dir().join(format!("kapel-pages-unconnected-{}", std::process::id())));
        std::fs::create_dir_all(&dir.0)?;
        let mut core = Core::open(&dir.0.join("j.jsonl"))?;
        let package = json!({"version": 1, "elements": [], "docs": []});
        let card = json!({"number": 1, "name": "p", "kind": "new", "package": 1});
        let data = json!({"card": card, "package": package});
        put(&mut core, "p", "project_registered", "owner", None, data)?;
        core.record(added_event(&Connection {
            name: "a".into(),
            harness: "claude_code".into(),
            login: "login-a".into(),
            device: "d1".into(),
        }))?;
        core.record(link_event(LinkKind::Connected, "claude_code"))?;
        core.record(link_event(LinkKind::Disconnected, "claude_code"))?;
        // The owner's action refuses an unknown name, so the listing is recorded as it stands.
        let listing = json!({"connections": ["unadded", "a"], "primary": "unadded"});
        put(&mut core, "p", CONNECTIONS_SET, "owner", None, listing)?;
        let row = |name: &str, harness: &str, login: &str, device: &str, primary: bool| ConnectionRecordRow {
            name: name.into(),
            harness: harness.into(),
            login: login.into(),
            device: device.into(),
            connected: false,
            primary,
            open_sessions: 0,
        };
        let expected = [
            row("unadded", "", "", "", true),
            row("a", "claude_code", "login-a", "d1", false),
        ];
        assert_eq!(connection_records(core.events_after(0), "p"), expected);
        Ok(())
    }

    /// A stand-in probe that answers the drafted name as the processor.
    struct Probe;

    fn found(draft: &DeviceDraft) -> DeviceCheck {
        DeviceCheck {
            os: "linux".into(),
            memory_mib: 2048,
            processor: draft.name.clone(),
            programs: vec!["git".into()],
        }
    }

    impl Live for Probe {
        fn check_device(&mut self, draft: &DeviceDraft) -> Result<DeviceCheck, Refusal> {
            Ok(found(draft))
        }

        fn check_device_job(&mut self, draft: &DeviceDraft) -> Option<Job<Result<DeviceCheck, Refusal>>> {
            let check = found(draft);
            Some(Box::new(move || Ok(check)))
        }

        fn connect_device(&mut self, _core: &mut Core, draft: &DeviceDraft) -> Result<u64, Refusal> {
            Ok(draft.name.len() as u64)
        }
    }

    #[test]
    fn a_filled_draft_is_probed_and_a_blank_field_is_refused() -> R {
        let dir = TestDir(std::env::temp_dir().join(format!("kapel-pages-check-device-{}", std::process::id())));
        std::fs::create_dir_all(&dir.0)?;
        let mut core = Core::open(&dir.0.join("j.jsonl"))?;
        let mut backend = Backend::new(Probe);
        let draft = DeviceDraft {
            name: "n".into(),
            address: "a".into(),
            user: "u".into(),
            key_path: "k".into(),
            work_folder: "w".into(),
        };
        let connect = Action::ConnectDevice { draft: draft.clone() };
        let done = backend.act(&mut core, &connect);
        assert!(done.is_ok_and(|done| done.seq == Some(1)));
        let none = Backend::new(NoLive).act(&mut core, &connect);
        assert!(matches!(none, Err(Refusal::Unavailable(_))), "{none:?}");
        let query = Query::CheckDevice { draft: draft.clone() };
        let expected = Ok(Page::DeviceCheck(found(&draft)));
        assert_eq!(backend.page_at(&core, &query, 0), expected);
        let later = backend.later_at(&core, &query).ok_or("no later page")?;
        assert_eq!(later(), expected);
        let none = Backend::new(NoLive).page_at(&core, &query, 0);
        assert!(matches!(none, Err(Refusal::Unavailable(_))), "{none:?}");
        let blanks: [fn(&mut DeviceDraft); 5] = [
            |d| d.name.clear(),
            |d| d.address = " ".into(),
            |d| d.user.clear(),
            |d| d.key_path.clear(),
            |d| d.work_folder.clear(),
        ];
        for blank in blanks {
            let mut draft = draft.clone();
            blank(&mut draft);
            let refused = backend.act(&mut core, &Action::ConnectDevice { draft: draft.clone() });
            assert!(matches!(refused, Err(Refusal::Refused(_))), "{refused:?}");
            let query = Query::CheckDevice { draft };
            assert!(backend.later_at(&core, &query).is_none());
            let refused = backend.page_at(&core, &query, 0);
            assert!(matches!(refused, Err(Refusal::Refused(_))), "{refused:?}");
        }
        Ok(())
    }
}
