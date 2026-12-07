//! A served core starts the creation session of a repository added from the command line (R-111).

use crate::pagescreation::{CreationParts, launch_creation};
use kapel_core::core::Core;
use kapel_journal::{Event, Recorded};
use kapel_link::NewProject;
use kapel_system::connection::Connections;
use serde_json::json;

/// Launches the creation session of `project` if a command added it and it never had one; a launch that fails
/// is journaled and printed.
pub(crate) fn start_command_creation(parts: &CreationParts, core: &mut Core, project: &str) {
    let Some(asked) = asked(core.events_after(0), project) else {
        return;
    };
    let Err(reason) = asked.and_then(|new| launch_creation(parts, core, &new)) else {
        return;
    };
    eprintln!("kapel serve: {project}: its creation session did not start: {reason}");
    let failed = json!({"seq": 0, "kind": "creation_session_failed", "project": project,
        "who": {"role": "program"}, "data": {"reason": reason}});
    match serde_json::from_value::<Event>(failed) {
        // A failed append sets the journal fault, which the core keeps.
        Ok(failed) => drop(core.record(failed)),
        Err(error) => eprintln!("kapel serve: {project}: {error}"),
    }
}

/// What the creation session still to be started is asked to create.
fn asked(events: &[Recorded], project: &str) -> Option<Result<NewProject, String>> {
    let of_project = || events.iter().map(Recorded::event).filter(|e| e.project == project);
    let mut data = of_project().rfind(|e| e.kind == "project_created")?.data.clone()?;
    let from = data.as_object_mut()?.remove("from")?;
    let had = of_project().filter(|e| e.kind == "session_created").any(|e| {
        let number = e.data.as_ref().and_then(|d| d["number"].as_str());
        number.is_some_and(|n| n.starts_with("creation-"))
    });
    if from != "command" || had {
        return None;
    }
    Some(
        serde_json::from_value::<NewProject>(data)
            .map_err(|e| format!("the creation record: {e}"))
            .map(|mut new| {
                let connections = Connections::from_events(events);
                if let Some(first) = connections.list().first().filter(|_| new.connection.is_empty()) {
                    new.connection.clone_from(&first.name);
                }
                new
            }),
    )
}

#[cfg(test)]
mod tests {
    use crate::serve::tests::sample;
    use crate::serve::{ServeOptions, build_driver};
    use crate::wire_register::register_event;
    use kapel_core::core::Core;
    use kapel_journal::Who;
    use kapel_project::card::ProjectKind;
    use kapel_system::connection::{Connection, added_event};
    use serde_json::json;

    #[test]
    fn only_a_command_project_gets_its_creation_session_and_only_once() -> Result<(), Box<dyn std::error::Error>> {
        for (case, from, launches) in [("command", Some("command"), 1), ("window", None, 0)] {
            let (dir, repo) = sample(&format!("commandcreation-{case}"))?;
            let mut core = Core::open(&dir.0.join("journal.jsonl"))?;
            let who: Who = serde_json::from_value(json!({"role": "owner"}))?;
            let registered = register_event(core.events_after(0), "demo", ProjectKind::New, who)?;
            core.record(registered.ok_or("already registered")?.1)?;
            core.record(added_event(&Connection {
                name: "conn-a".into(),
                harness: "claude".into(),
                login: "work".into(),
                device: "local".into(),
            }))?;
            let mut data = json!({"name": "demo", "connection": "", "device": "local", "folder": repo,
                "extra_connections": [], "extra_devices": [], "system": "web"});
            if let Some(from) = from {
                data["from"] = json!(from);
            }
            let created = json!({"seq": 0, "kind": "project_created", "project": "demo",
                "who": {"role": "owner"}, "data": data});
            core.record(serde_json::from_value(created)?)?;
            let claude = crate::standin::install(&dir.0, "claude", "drain\n")?;
            let options = ServeOptions {
                project: repo,
                config_text: String::new(),
                claude: claude.to_string_lossy().into_owned(),
            };
            // Two serve starts, each with its turns: the first turn does the restart recovery.
            for start in 1..=2 {
                let mut driver = build_driver(&mut core, options.clone())?;
                for outcome in (0..2).flat_map(|_| driver.turn(&mut core)) {
                    outcome.map_err(|e| format!("{e:?}"))?;
                }
                let mut events = core.events_after(0).iter().map(|r| r.event());
                // The second start rightly drops the session whose process ended with the first.
                assert!(start == 2 || !events.any(|e| e.kind == "session_dropped"), "{case}");
            }
            let events = core.events_after(0).iter().map(|r| r.event());
            let events = core.events_after(0).iter().map(|r| r.event());
            // The sample plan also has the build start sessions of its own.
            let sessions: Vec<_> = events
                .filter(|e| e.kind == "session_created")
                .filter(|e| {
                    e.data
                        .as_ref()
                        .is_some_and(|d| d["number"].as_str().is_some_and(|n| n.starts_with("creation-")))
                })
                .collect();
            assert_eq!(sessions.len(), launches, "{case}");
            for session in sessions {
                let data = session.data.as_ref().ok_or("no data")?;
                assert_eq!(data["connection"], "conn-a");
            }
        }
        Ok(())
    }
}
