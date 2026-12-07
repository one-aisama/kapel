//! The owner's creation of a project step by step, and what it can be created with (R-142).

use crate::connect::{chosen, devices, missing_here, open_on_connection, systems};
use crate::live::Live;
use kapel_core::core::Core;
use kapel_core::pages::Refusal;
use kapel_journal::{Event, Recorded, Who};
use kapel_link::{ConnectionRow, Done, NewProject, NewProjectChoices};
use kapel_model::Role;
use kapel_project::card::ProjectKind;
use kapel_project::connections::{check_list, project_connections, set_connections};
use kapel_project::projectfolders::{DeviceFolder, ProjectFolders, folders_event};
use kapel_project::registry::{register_next, registration_event, registry};
use kapel_sessions::Registry;
use kapel_system::connection::Connections;
use kapel_system::envlink::Environments;
use kapel_system::shipped::DEFAULT_SYSTEM;
use kapel_wire::{projectlife::switch_project_system, systemword::systems_from_journal};
use serde_json::json;

/// One row for every added connection whose harness environment is connected.
fn connected_records(events: &[Recorded]) -> Vec<ConnectionRow> {
    let links = Environments::from_events(events);
    let (projects, sessions) = (registry(events), Registry::from_events(events));
    let added = Connections::from_events(events);
    let usable = added
        .list()
        .iter()
        .filter(|c| links.is_connected(&c.harness) && !missing_here(events, &c.harness, &c.device));
    let row = usable.map(|c| {
        let lists = |project: &&String| {
            project_connections(project, events).is_some_and(|set| set.connections.contains(&c.name))
        };
        let (model, effort) = chosen(events, &c.name);
        ConnectionRow {
            name: c.name.clone(),
            connected: true,
            projects: projects
                .iter()
                .map(|reg| &reg.card.name)
                .filter(lists)
                .cloned()
                .collect(),
            open_sessions: open_on_connection(&sessions, &c.name),
            harness: c.harness.clone(),
            device: c.device.clone(),
            login: c.login.clone(),
            model,
            effort,
        }
    });
    row.collect()
}

/// Connected connections, devices not withdrawn, systems not archived with the default one first.
pub fn choices(events: &[Recorded]) -> NewProjectChoices {
    let mut systems = systems(events).unwrap_or_default();
    systems.sort_by_key(|s| s.name != DEFAULT_SYSTEM);
    NewProjectChoices {
        connections: connected_records(events),
        devices: devices(events, &[])
            .into_iter()
            .filter(|d| d.state != "retired")
            .collect(),
        systems: systems.into_iter().filter(|s| !s.archived).map(|s| s.name).collect(),
    }
}

/// Records the project, then starts the creation session at once; a folder that cannot be seeded is refused first.
pub fn create(core: &mut Core, live: &mut dyn Live, new: &NewProject) -> Result<Done, Refusal> {
    live.folder_fit(new)?;
    let seq = record(core, new)?;
    let started = live.start_creation_session(core, new);
    finish(core, &new.name, seq, started)
}

/// Registers the project, sets its connections, system and folders and journals its creation in one batch;
/// gives the seq of the registration.
pub fn record(core: &mut Core, new: &NewProject) -> Result<u64, Refusal> {
    let refused = |why: &str| Refusal::Refused(why.to_string());
    let steps = [
        ("name", &new.name),
        ("connection", &new.connection),
        ("device", &new.device),
        ("folder", &new.folder),
        ("system", &new.system),
    ];
    if let Some((step, _)) = steps.iter().find(|(_, value)| value.trim().is_empty()) {
        let why = match *step {
            "connection" => "no connection is chosen, connect an IDE on the Connect page".to_string(),
            step => format!("the step {step} of the new project is blank"),
        };
        return Err(Refusal::Refused(why));
    }
    let events = core.events_after(0);
    let listed: Vec<String> = std::iter::once(&new.connection)
        .chain(&new.extra_connections)
        .cloned()
        .collect();
    let added = Connections::from_events(events);
    let known: Vec<&str> = added.list().iter().map(|c| c.name.as_str()).collect();
    check_list(&known, &listed, &new.connection).map_err(|e| Refusal::Refused(e.to_string()))?;
    let rows = connected_records(events);
    if !listed.iter().all(|name| rows.iter().any(|row| row.name == *name)) {
        return Err(refused("a connection is not connected"));
    }
    let who = Who {
        role: Role::Owner,
        session: None,
        env: None,
        model: None,
    };
    let on = |device: &String, folder: &String| DeviceFolder {
        device: device.clone(),
        folder: folder.clone(),
    };
    let folders = ProjectFolders {
        primary: on(&new.device, &new.folder),
        others: new.extra_devices.iter().map(|d| on(&d.device, &d.folder)).collect(),
    };
    let folders = folders_event(&new.name, who.clone(), &folders).map_err(|e| Refusal::Refused(e.to_string()))?;
    let store = systems_from_journal(events).map_err(|e| Refusal::Refused(e.to_string()))?;
    let Some(entry) = store.get(&new.system).filter(|entry| !entry.is_archived()) else {
        return Err(refused("no such system"));
    };
    let package = entry.system().package.clone();
    let existing = registry(events);
    if existing.iter().any(|reg| reg.card.name == new.name) {
        return Err(refused("the name is registered"));
    }
    let seq = core.batch(|core| -> Result<u64, Box<dyn std::error::Error>> {
        let reg = register_next(&existing, &new.name, ProjectKind::New, &package).map_err(|e| e.to_string())?;
        let seq = core.record(registration_event(&reg, who.clone())?)?.event().seq;
        let set = set_connections(&new.name, core.events_after(0), who.clone(), &listed, &new.connection)?;
        core.record(set)?;
        switch_project_system(core, &new.name, who.clone(), &new.system)?;
        core.record(folders)?;
        let who = serde_json::to_value(who)?;
        let created = json!({"seq": 0, "kind": "project_created", "project": new.name, "who": who, "data": new});
        core.record(serde_json::from_value::<Event>(created)?)?;
        Ok(seq)
    });
    seq.map_err(|e| Refusal::Unavailable(e.to_string()))
}

/// Answers the creation with its seq; a session that did not start is journaled and answered as a refusal of the same
/// kind with its reason, and the project stays created.
pub fn finish(core: &mut Core, project: &str, seq: u64, started: Result<(), Refusal>) -> Result<Done, Refusal> {
    let Err(refusal) = started else {
        return Ok(Done { seq: Some(seq) });
    };
    let (kind, reason): (fn(String) -> Refusal, String) = match refusal {
        Refusal::Refused(reason) => (Refusal::Refused, reason),
        Refusal::Unavailable(reason) => (Refusal::Unavailable, reason),
    };
    let failed = json!({"seq": 0, "kind": "creation_session_failed", "project": project,
        "who": {"role": "program"}, "data": {"reason": reason}});
    let failed = serde_json::from_value::<Event>(failed).map_err(|e| Refusal::Unavailable(e.to_string()))?;
    // The project is created; a failed append sets the journal fault, which the core keeps.
    drop(core.record(failed));
    Err(kind(format!(
        "the project was created, but its creation session did not start: {reason}"
    )))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::backend::Backend;
    use crate::live::{CreationEnd, Job, NoLive};
    use kapel_core::pages::Pages;
    use kapel_link::{Action, DeviceFolder, Page, Query};
    use kapel_project::projectfolders::project_folders;
    use kapel_system::connection::{Connection, added_event};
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

    fn add(core: &mut Core, name: &str) -> R {
        core.record(added_event(&Connection {
            name: name.into(),
            harness: "claude_code".into(),
            login: name.into(),
            device: "d1".into(),
        }))?;
        Ok(())
    }

    #[test]
    fn choices_leave_out_what_cannot_be_used() -> R {
        let dir = TestDir(std::env::temp_dir().join(format!("kapel-pages-create-{}", std::process::id())));
        std::fs::create_dir_all(&dir.0)?;
        let mut core = Core::open(&dir.0.join("j.jsonl"))?;
        let package = json!({"version": 1, "elements": [], "docs": []});
        for name in ["web", "old", "default", "alpha"] {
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
        add(&mut core, "conn-a")?;
        core.record(link_event(LinkKind::Connected, "claude_code"))?;
        let chosen = choices(core.events_after(0));
        let listed = ["default", "alpha", "web"].map(String::from).to_vec();
        let names: Vec<&str> = chosen.connections.iter().map(|c| c.name.as_str()).collect();
        let ids: Vec<&str> = chosen.devices.iter().map(|d| d.id.as_str()).collect();
        assert_eq!(
            (names, ids, chosen.systems),
            (["conn-a"].into(), ["d1"].into(), listed.clone())
        );
        core.record(link_event(LinkKind::Disconnected, "claude_code"))?;
        let chosen = choices(core.events_after(0));
        assert_eq!(
            (chosen.connections.len(), chosen.devices.len(), chosen.systems),
            (0, 1, listed)
        );
        Ok(())
    }

    #[test]
    fn choices_of_two_accounts_of_one_harness_give_their_devices_and_labels() -> R {
        let dir = TestDir(std::env::temp_dir().join(format!("kapel-pages-accounts-{}", std::process::id())));
        std::fs::create_dir_all(&dir.0)?;
        let mut core = Core::open(&dir.0.join("j.jsonl"))?;
        for (name, login, device) in [("conn-a", "work", "d1"), ("conn-b", "home", "d2")] {
            core.record(added_event(&Connection {
                name: name.into(),
                harness: "claude_code".into(),
                login: login.into(),
                device: device.into(),
            }))?;
        }
        core.record(link_event(LinkKind::Connected, "claude_code"))?;
        let rows = choices(core.events_after(0)).connections;
        let got: Vec<[&str; 4]> = rows
            .iter()
            .map(|c| [&*c.name, &*c.harness, &*c.device, &*c.login])
            .collect();
        assert_eq!(
            got,
            [
                ["conn-a", "claude_code", "d1", "work"],
                ["conn-b", "claude_code", "d2", "home"],
            ]
        );
        Ok(())
    }

    #[test]
    fn choices_leave_out_claude_on_this_device_while_it_is_missing() -> R {
        let dir = TestDir(std::env::temp_dir().join(format!("kapel-pages-missing-{}", std::process::id())));
        std::fs::create_dir_all(&dir.0)?;
        let mut core = Core::open(&dir.0.join("j.jsonl"))?;
        for (name, device) in [("here", "local"), ("there", "d1")] {
            core.record(added_event(&Connection {
                name: name.into(),
                harness: "claude_code".into(),
                login: name.into(),
                device: device.into(),
            }))?;
        }
        core.record(link_event(LinkKind::Connected, "claude_code"))?;
        let names = |core: &Core| -> Vec<String> {
            let rows = choices(core.events_after(0)).connections;
            rows.into_iter().map(|row| row.name).collect()
        };
        put(
            &mut core,
            "device_rejected",
            Some("local"),
            json!({"reason": "claude_missing"}),
        )?;
        assert_eq!(names(&core), ["there"]);
        put(&mut core, "device_confirmed", Some("local"), json!({}))?;
        assert_eq!(names(&core), ["here", "there"]);
        Ok(())
    }

    #[test]
    fn the_refusal_of_a_blank_step_names_it() -> R {
        let dir = TestDir(std::env::temp_dir().join(format!("kapel-pages-blank-{}", std::process::id())));
        std::fs::create_dir_all(&dir.0)?;
        let mut core = Core::open(&dir.0.join("j.jsonl"))?;
        let full = NewProject {
            name: "p".into(),
            connection: "conn-a".into(),
            device: "d1".into(),
            folder: "/work/p".into(),
            extra_connections: Vec::new(),
            extra_devices: Vec::new(),
            system: "web".into(),
            idea: String::new(),
        };
        let blank = |step: &str| format!("the step {step} of the new project is blank");
        let connection = "no connection is chosen, connect an IDE on the Connect page".to_string();
        for (new, why) in [
            (
                NewProject {
                    name: " ".into(),
                    ..full.clone()
                },
                blank("name"),
            ),
            (
                NewProject {
                    connection: String::new(),
                    ..full.clone()
                },
                connection,
            ),
            (
                NewProject {
                    device: String::new(),
                    ..full.clone()
                },
                blank("device"),
            ),
            (
                NewProject {
                    folder: " ".into(),
                    ..full.clone()
                },
                blank("folder"),
            ),
            (
                NewProject {
                    system: String::new(),
                    idea: String::new(),
                    ..full
                },
                blank("system"),
            ),
        ] {
            assert_eq!(record(&mut core, &new), Err(Refusal::Refused(why)));
        }
        Ok(())
    }

    fn web_system(core: &mut Core) -> R {
        let guard =
            json!({"id": "a", "kind": "guard", "class": "quality", "topic": "other", "enabled": true, "text": "x"});
        let package = json!({"version": 1, "elements": [guard], "docs": []});
        let system = json!({"name": "web", "logic": "l", "steps": [], "rules": [], "utilities": [], "hooks": [],
            "watchers": [], "counters": [], "plan_template": "t", "package": package});
        put(
            core,
            "system_created",
            None,
            json!({"system": "web", "content": system}),
        )
    }

    /// Defers the start of a creation session to a job whose end is refused, if it sees the project recorded.
    struct Slow;

    impl Live for Slow {
        fn creation_job(&mut self, events: &[Recorded], new: &NewProject) -> Option<Job<CreationEnd>> {
            let mut events = events.iter().map(|r| r.event());
            let recorded = events.any(|e| e.kind == "project_created" && e.project == new.name);
            let end: CreationEnd = Box::new(|_: &mut Core| Err(Refusal::Refused("no start".to_string())));
            recorded.then(|| Box::new(move || end) as Job<CreationEnd>)
        }
    }

    #[test]
    fn the_project_is_journaled_before_the_deferred_start_and_a_failed_start_after_it() -> R {
        let dir = TestDir(std::env::temp_dir().join(format!("kapel-pages-deferred-{}", std::process::id())));
        std::fs::create_dir_all(&dir.0)?;
        let mut core = Core::open(&dir.0.join("j.jsonl"))?;
        web_system(&mut core)?;
        add(&mut core, "conn-a")?;
        core.record(link_event(LinkKind::Connected, "claude_code"))?;
        let new = NewProject {
            name: "p".into(),
            connection: "conn-a".into(),
            device: "d1".into(),
            folder: "/work/p".into(),
            extra_connections: Vec::new(),
            extra_devices: Vec::new(),
            system: "web".into(),
            idea: String::new(),
        };
        let action = Action::CreateProject { project: new.clone() };
        let mut backend = Backend::new(Slow);
        let slow = backend.act_later(&mut core, &action).ok_or("no slow action")?;
        let events = core.events_after(0);
        let registered = events.iter().find(|r| r.event().kind == "project_registered");
        let seq = registered.ok_or("not registered")?.event().seq;
        let last = events.last().ok_or("empty journal")?.event();
        assert_eq!(last.kind, "project_created");
        let why = "the project was created, but its creation session did not start: no start";
        assert_eq!(slow()(&mut core), Err(Refusal::Refused(why.to_string())));
        assert!(core.events_after(0).iter().any(|r| r.event().seq == seq));
        let last = core.events_after(0).last().ok_or("empty journal")?.event();
        assert_eq!(
            (last.kind.as_str(), &last.data),
            ("creation_session_failed", &Some(json!({"reason": "no start"})))
        );
        let before = core.events_after(0).len();
        let again = backend.act_later(&mut core, &action).ok_or("no answer")?;
        assert!(matches!(again()(&mut core), Err(Refusal::Refused(_))));
        assert_eq!(core.events_after(0).len(), before);
        let unhosted = Action::CreateProject {
            project: NewProject {
                name: "q".into(),
                ..new
            },
        };
        let at_once = Backend::new(NoLive)
            .act_later(&mut core, &unhosted)
            .ok_or("no answer")?;
        let last = core.events_after(0).last().ok_or("empty journal")?.event();
        assert_eq!(
            (last.kind.as_str(), &last.data),
            (
                "creation_session_failed",
                &Some(json!({"reason": "no live session host"}))
            )
        );
        let why = "the project was created, but its creation session did not start: no live session host";
        assert_eq!(at_once()(&mut core), Err(Refusal::Unavailable(why.to_string())));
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

    /// Refuses every folder.
    struct Unfit;

    impl Live for Unfit {
        fn folder_fit(&mut self, _new: &NewProject) -> Result<(), Refusal> {
            Err(Refusal::Refused("the folder cannot be used: no".into()))
        }
    }

    #[test]
    fn a_folder_that_does_not_fit_leaves_the_journal_without_the_project() -> R {
        let dir = TestDir(std::env::temp_dir().join(format!("kapel-pages-unfit-{}", std::process::id())));
        std::fs::create_dir_all(&dir.0)?;
        let mut core = Core::open(&dir.0.join("j.jsonl"))?;
        web_system(&mut core)?;
        add(&mut core, "conn-a")?;
        core.record(link_event(LinkKind::Connected, "claude_code"))?;
        let new = NewProject {
            name: "p".into(),
            connection: "conn-a".into(),
            device: "d1".into(),
            folder: "/work/p".into(),
            extra_connections: Vec::new(),
            extra_devices: Vec::new(),
            system: "web".into(),
            idea: String::new(),
        };
        let before = core.events_after(0).len();
        let why = "the folder cannot be used: no".to_string();
        assert_eq!(create(&mut core, &mut Unfit, &new), Err(Refusal::Refused(why.clone())));
        let mut backend = Backend::new(Unfit);
        let later = backend.act_later(&mut core, &Action::CreateProject { project: new });
        assert_eq!(later.ok_or("no answer")?()(&mut core), Err(Refusal::Refused(why)));
        assert_eq!(core.events_after(0).len(), before);
        Ok(())
    }

    #[test]
    fn a_created_project_shows_and_a_bad_step_journals_nothing() -> R {
        let dir = TestDir(std::env::temp_dir().join(format!("kapel-pages-created-{}", std::process::id())));
        std::fs::create_dir_all(&dir.0)?;
        let mut core = Core::open(&dir.0.join("j.jsonl"))?;
        web_system(&mut core)?;
        let new = NewProject {
            name: "p".into(),
            connection: "conn-a".into(),
            device: "d1".into(),
            folder: "/work/p".into(),
            extra_connections: vec!["conn-b".into()],
            extra_devices: vec![DeviceFolder {
                device: "d2".into(),
                folder: "/work/q".into(),
            }],
            system: "web".into(),
            idea: String::new(),
        };
        add(&mut core, "conn-a")?;
        add(&mut core, "conn-b")?;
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
                extra_connections: vec!["claude_code".into()],
                ..new.clone()
            },
            NewProject {
                extra_connections: vec!["conn-a".into()],
                ..new.clone()
            },
            NewProject {
                device: "d2".into(),
                ..new.clone()
            },
            NewProject {
                extra_devices: vec![DeviceFolder {
                    device: "d2".into(),
                    folder: " ".into(),
                }],
                ..new.clone()
            },
        ] {
            assert!(matches!(create(&mut core, &mut spy, &bad), Err(Refusal::Refused(_))));
        }
        assert_eq!(core.events_after(0).len(), before);
        for (device, folder, why) in [
            ("d2", " ", "a device or a folder of the project is blank"),
            ("d1", "/work/q", "the device d1 is listed more than once"),
        ] {
            let mut bad = new.clone();
            bad.extra_devices = vec![DeviceFolder {
                device: device.into(),
                folder: folder.into(),
            }];
            let told = create(&mut core, &mut spy, &bad);
            assert_eq!(told, Err(Refusal::Refused(why.to_string())));
        }
        assert!(
            create(&mut core, &mut spy, &new)
                .map_err(|e| format!("{e:?}"))?
                .seq
                .is_some()
        );
        assert_eq!(spy.0, [("p".to_string(), true)]);
        let events = core.events_after(0);
        let set = project_connections("p", events).ok_or("no connections")?;
        assert_eq!((set.order(), set.connections.len()), (vec!["conn-a", "conn-b"], 2));
        let set = project_folders("p", events).ok_or("no folders")?;
        assert_eq!(
            (set.primary.folder.as_str(), set.others[0].device.as_str()),
            ("/work/p", "d2")
        );
        let rows = choices(events).connections;
        assert!(rows.iter().all(|row| row.projects == ["p"] && row.open_sessions == 0));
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
        let done = create(&mut core, &mut NoLive, &unhosted);
        assert!(matches!(done, Err(Refusal::Unavailable(_))), "{done:?}");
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
