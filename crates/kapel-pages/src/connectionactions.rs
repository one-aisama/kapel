//! The owner's new connection record and the connections of a project (R-140, R-099, R-125).

use crate::connect;
use crate::live::Live;
use kapel_core::core::Core;
use kapel_core::pages::Refusal;
use kapel_journal::Who;
use kapel_link::Done;
use kapel_model::Role;
use kapel_system::connection::{ADDED, Connection};
use kapel_system::feed::Harness;
use kapel_wire::connectionchoice::{ChoiceError, set_connection_choice};
use kapel_wire::connectionlife::{ConnectionLifeError, add_connection, set_connection_dir, set_project_connections};

/// Records the connection when its harness can be connected and its device is listed and not retired.
pub fn add(core: &mut Core, connection: &Connection) -> Result<Done, Refusal> {
    let harness = &connection.harness;
    if !Harness::CONNECTABLE.iter().any(|h| h.name() == harness) {
        return Err(Refusal::Refused(format!("the harness {harness} cannot be connected")));
    }
    let device = &connection.device;
    let mut listed = connect::devices(core.events_after(0), &[]).into_iter();
    if !listed.any(|row| row.id == *device && row.state != "retired") {
        return Err(Refusal::Refused(format!("no device {device} in use")));
    }
    add_connection(core, connection).map_err(refusal)?;
    let mut events = core.events_after(0).iter().map(|r| r.event());
    Ok(Done {
        seq: events.rfind(|e| e.kind == ADDED).map(|e| e.seq),
    })
}

/// Records the connections the project lists from now on and its primary one, as the owner.
pub fn set(core: &mut Core, project: &str, connections: &[String], primary: &str) -> Result<Done, Refusal> {
    let owner = Who {
        role: Role::Owner,
        session: None,
        env: None,
        model: None,
    };
    set_project_connections(core, project, owner, connections, primary).map_err(refusal)?;
    Ok(Done {
        seq: core.events_after(0).last().map(|r| r.event().seq),
    })
}

/// Records the login folder of a connection as the owner, then tells the live hook.
pub fn set_dir(core: &mut Core, live: &mut impl Live, connection: &str, dir: &str) -> Result<Done, Refusal> {
    set_connection_dir(core, connection, dir).map_err(refusal)?;
    live.connection_dir_set(connection, dir);
    Ok(Done {
        seq: core.events_after(0).last().map(|r| r.event().seq),
    })
}

/// Records the owner's model and effort of a connection; a value left out keeps the earlier one (R-013).
pub fn choose(core: &mut Core, connection: &str, model: Option<&str>, effort: Option<&str>) -> Result<Done, Refusal> {
    set_connection_choice(core, connection, model, effort).map_err(|error| match error {
        ChoiceError::Core(e) => Refusal::Unavailable(e.to_string()),
        other => Refusal::Refused(other.to_string()),
    })?;
    Ok(Done {
        seq: core.events_after(0).last().map(|r| r.event().seq),
    })
}

fn refusal(error: ConnectionLifeError) -> Refusal {
    match error {
        ConnectionLifeError::Core(e) => Refusal::Unavailable(e.to_string()),
        other => Refusal::Refused(other.to_string()),
    }
}

#[cfg(test)]
mod tests {
    use crate::backend::Backend;
    use crate::live::{Live, NoLive};
    use kapel_core::core::Core;
    use kapel_core::pages::{Pages, Refusal};
    use kapel_device::DeviceId;
    use kapel_env::package::{Package, Version};
    use kapel_journal::Who;
    use kapel_link::{Action, Done, Page, Query};
    use kapel_model::Role;
    use kapel_project::card::{ProjectCard, ProjectKind, Registration};
    use kapel_project::connections::CONNECTIONS_SET;
    use kapel_project::registry::registration_event;
    use kapel_system::connection::{Connection, added_event};
    use kapel_wire::device::device_event;
    use kapel_wire::envlife::connect_environment;
    use serde_json::json;

    #[test]
    fn an_added_connection_is_offered_and_a_refused_one_writes_nothing() -> Result<(), Box<dyn std::error::Error>> {
        let dir = std::env::temp_dir().join(format!("kapel-pages-connection-{}", std::process::id()));
        std::fs::create_dir_all(&dir)?;
        let mut core = Core::open(&dir.join("j.jsonl"))?;
        for (kind, id) in [
            ("device_added", "d1"),
            ("device_added", "old"),
            ("device_retired", "old"),
        ] {
            core.record(device_event(
                kind,
                &DeviceId::new(id).map_err(|e| e.to_string())?,
                json!({}),
            ))?;
        }
        let action = |name: &str, harness: &str, login: &str, device: &str| Action::AddConnection {
            name: name.into(),
            harness: harness.into(),
            login: login.into(),
            device: device.into(),
        };
        let mut backend = Backend::new(NoLive);
        let done = backend.act(&mut core, &action("main", "claude_code", "work", "d1"));
        let last = core.events_after(0).last().ok_or("empty journal")?.event();
        assert_eq!((last.kind.as_str(), last.who.role), ("connection_added", Role::Owner));
        assert_eq!(done, Ok(Done { seq: Some(last.seq) }));
        connect_environment(&mut core, "claude_code")?;
        let page = backend.page_at(&core, &Query::NewProjectChoices, 0);
        assert!(
            matches!(&page, Ok(Page::NewProjectChoices(c)) if c.connections.iter().any(|row| row.name == "main")),
            "{page:?}"
        );
        let before = core.events_after(0).len();
        for refused in [
            action("main", "claude_code", "home", "d1"),
            action("b", "other", "home", "d1"),
            action("b", "claude_code", "home", "none"),
            action("b", "claude_code", "home", "old"),
        ] {
            let got = backend.act(&mut core, &refused);
            assert!(matches!(got, Err(Refusal::Refused(_))), "{got:?}");
        }
        assert_eq!(core.events_after(0).len(), before);
        std::fs::remove_dir_all(&dir)?;
        Ok(())
    }

    #[test]
    fn the_owner_changes_the_connections_of_a_project_and_its_page_shows_them() -> Result<(), Box<dyn std::error::Error>>
    {
        let dir = std::env::temp_dir().join(format!("kapel-pages-listing-{}", std::process::id()));
        std::fs::create_dir_all(&dir)?;
        let mut core = Core::open(&dir.join("j.jsonl"))?;
        for name in ["a", "b", "c"] {
            core.record(added_event(&Connection {
                name: name.into(),
                harness: "claude_code".into(),
                login: name.into(),
                device: "d1".into(),
            }))?;
        }
        let card = ProjectCard {
            number: 1,
            name: "p".into(),
            kind: ProjectKind::New,
            package: Version(1),
        };
        let package = Package {
            version: Version(1),
            elements: vec![],
            docs: vec![],
        };
        let who = Who {
            role: Role::Owner,
            session: None,
            env: None,
            model: None,
        };
        core.record(registration_event(&Registration { card, package }, who)?)?;
        connect_environment(&mut core, "claude_code")?;
        let action = |project: &str, names: &[&str], primary: &str| Action::SetProjectConnections {
            project: project.into(),
            connections: names.iter().map(ToString::to_string).collect(),
            primary: primary.into(),
        };
        let mut backend = Backend::new(NoLive);
        for (names, primary) in [(["a", "b"], "a"), (["b", "c"], "c")] {
            let done = backend.act(&mut core, &action("p", &names, primary));
            let last = core.events_after(0).last().ok_or("empty journal")?.event();
            assert_eq!((last.kind.as_str(), last.who.role), (CONNECTIONS_SET, Role::Owner));
            assert_eq!(done, Ok(Done { seq: Some(last.seq) }));
        }
        let before = core.events_after(0).len();
        for refused in [
            action("none", &["a"], "a"),
            action("p", &["a", "x"], "a"),
            action("p", &["a", "a"], "a"),
            action("p", &[], "a"),
            action("p", &["a"], "b"),
        ] {
            let got = backend.act(&mut core, &refused);
            assert!(matches!(got, Err(Refusal::Refused(_))), "{got:?}");
        }
        assert_eq!(core.events_after(0).len(), before);
        let query = Query::ProjectSettings { project: "p".into() };
        let page = backend.page_at(&core, &query, 0);
        let Ok(Page::ProjectSettings(settings)) = page else {
            return Err(format!("{page:?}").into());
        };
        let rows: Vec<_> = settings
            .connections
            .iter()
            .map(|r| (r.name.as_str(), r.connected))
            .collect();
        assert_eq!(rows, [("c", true), ("b", true)]);
        std::fs::remove_dir_all(&dir)?;
        Ok(())
    }

    #[derive(Default)]
    struct Hook(std::sync::Arc<std::sync::Mutex<Vec<(String, String)>>>);

    impl Live for Hook {
        fn connection_dir_set(&mut self, connection: &str, dir: &str) {
            if let Ok(mut calls) = self.0.lock() {
                calls.push((connection.to_string(), dir.to_string()));
            }
        }
    }

    #[test]
    fn a_login_folder_is_recorded_and_told_to_the_hook_and_a_refused_one_is_not()
    -> Result<(), Box<dyn std::error::Error>> {
        let dir = std::env::temp_dir().join(format!("kapel-pages-dir-{}", std::process::id()));
        std::fs::create_dir_all(&dir)?;
        let mut core = Core::open(&dir.join("j.jsonl"))?;
        core.record(added_event(&Connection {
            name: "a".into(),
            harness: "claude_code".into(),
            login: "a".into(),
            device: "d1".into(),
        }))?;
        let hook = Hook::default();
        let calls = hook.0.clone();
        let mut backend = Backend::new(hook);
        let login = format!("{}logins/a", if cfg!(windows) { "C:/" } else { "/" });
        let action = |connection: &str, dir: &str| Action::SetConnectionDir {
            connection: connection.into(),
            dir: dir.into(),
        };
        let done = backend.act(&mut core, &action("a", &login));
        let last = core.events_after(0).last().ok_or("empty journal")?.event();
        assert_eq!((last.kind.as_str(), last.who.role), ("connection_dir", Role::Owner));
        assert_eq!(done, Ok(Done { seq: Some(last.seq) }));
        let told = vec![("a".to_string(), login.clone())];
        assert_eq!(*calls.lock().map_err(|e| e.to_string())?, told);
        let before = core.events_after(0).len();
        for refused in [action("none", &login), action("a", "relative"), action("a", " ")] {
            let got = backend.act(&mut core, &refused);
            assert!(matches!(got, Err(Refusal::Refused(_))), "{got:?}");
        }
        assert_eq!(core.events_after(0).len(), before);
        assert_eq!(*calls.lock().map_err(|e| e.to_string())?, told);
        std::fs::remove_dir_all(&dir)?;
        Ok(())
    }

    #[test]
    fn a_choice_shows_on_the_connection_row_and_a_refused_one_writes_nothing() -> Result<(), Box<dyn std::error::Error>>
    {
        let dir = std::env::temp_dir().join(format!("kapel-pages-choice-{}", std::process::id()));
        std::fs::create_dir_all(&dir)?;
        let mut core = Core::open(&dir.join("j.jsonl"))?;
        let row = |core: &Core| {
            let rows = crate::connect::connections(core.events_after(0));
            rows.into_iter()
                .find(|r| r.name == "claude_code")
                .map(|r| (r.model, r.effort))
        };
        assert_eq!(row(&core), Some((String::new(), String::new())));
        let done = super::choose(&mut core, "claude_code", Some("opus"), Some("low"));
        let last = core.events_after(0).last().ok_or("empty journal")?.event();
        assert_eq!(done, Ok(Done { seq: Some(last.seq) }));
        assert_eq!(row(&core), Some(("opus".into(), "low".into())));
        super::choose(&mut core, "claude_code", None, Some("high")).map_err(|e| format!("{e:?}"))?;
        assert_eq!(row(&core), Some(("opus".into(), "high".into())));
        let before = core.events_after(0).len();
        for refused in [
            super::choose(&mut core, "none", Some("m"), None),
            super::choose(&mut core, "claude_code", None, None),
            super::choose(&mut core, "claude_code", Some("a b"), None),
            super::choose(&mut core, "claude_code", None, Some("huge")),
        ] {
            assert!(matches!(refused, Err(Refusal::Refused(_))), "{refused:?}");
        }
        assert_eq!(core.events_after(0).len(), before);
        std::fs::remove_dir_all(&dir)?;
        Ok(())
    }

    #[test]
    fn a_choice_for_an_added_connection_shows_on_the_choices_and_the_settings() -> Result<(), Box<dyn std::error::Error>>
    {
        let dir = std::env::temp_dir().join(format!("kapel-pages-added-choice-{}", std::process::id()));
        std::fs::create_dir_all(&dir)?;
        let mut core = Core::open(&dir.join("j.jsonl"))?;
        let added = Connection {
            name: "a".into(),
            harness: "claude_code".into(),
            login: "a".into(),
            device: "d1".into(),
        };
        core.record(added_event(&added))?;
        let card = ProjectCard {
            number: 1,
            name: "p".into(),
            kind: ProjectKind::New,
            package: Version(1),
        };
        let package = Package {
            version: Version(1),
            elements: vec![],
            docs: vec![],
        };
        let who = Who {
            role: Role::Owner,
            session: None,
            env: None,
            model: None,
        };
        core.record(registration_event(&Registration { card, package }, who)?)?;
        let mut backend = Backend::new(NoLive);
        let list = Action::SetProjectConnections {
            project: "p".into(),
            connections: vec!["a".into()],
            primary: "a".into(),
        };
        backend.act(&mut core, &list).map_err(|e| format!("{e:?}"))?;
        super::choose(&mut core, "a", Some("opus"), Some("high")).map_err(|e| format!("{e:?}"))?;
        let settings = |core: &Core, backend: &mut Backend<NoLive>| {
            let page = backend.page_at(core, &Query::ProjectSettings { project: "p".into() }, 0);
            match page {
                Ok(Page::ProjectSettings(s)) => Ok(s.connections),
                other => Err(format!("{other:?}")),
            }
        };
        let want = ("opus".to_string(), "high".to_string());
        let unconnected = settings(&core, &mut backend)?;
        assert_eq!(
            (
                unconnected[0].connected,
                (unconnected[0].model.clone(), unconnected[0].effort.clone())
            ),
            (false, want.clone())
        );
        connect_environment(&mut core, "claude_code")?;
        let offered = crate::create::choices(core.events_after(0)).connections;
        let row = offered.iter().find(|r| r.name == "a").ok_or("no row")?;
        assert_eq!((row.model.clone(), row.effort.clone()), want);
        let shown = settings(&core, &mut backend)?;
        assert_eq!(
            (shown[0].connected, (shown[0].model.clone(), shown[0].effort.clone())),
            (true, want)
        );
        std::fs::remove_dir_all(&dir)?;
        Ok(())
    }
}
