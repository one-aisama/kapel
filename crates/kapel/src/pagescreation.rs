//! The creation session of a new project: what its start asks for and what is refused (R-142).

use crate::host::Host;
use crate::sessiontask::Pin;
use kapel_journal::Recorded;
use kapel_link::NewProject;
use kapel_model::Role;
use kapel_project::folders::ensure_folder;
use kapel_project::registry::registry;
use kapel_sessions::start::Started;
use kapel_sessions::workerinput::WorkerInput;
use kapel_sessions::{Effort, NewSession, Permissions, StartItem, SystemRef, WorkerRequest, start_center};
use std::path::Path;
use std::sync::Arc;

/// What the start of a creation session works with.
pub struct CreationParts {
    pub host: Arc<Host>,
    pub claude: String,
    pub model: String,
    pub effort: Effort,
    pub pin: Option<Pin>,
}

/// Builds the start of the center session that creates the project `new`, already recorded in `events`,
/// in its chosen folder. Nothing is launched.
pub fn creation_start(parts: &CreationParts, events: &[Recorded], new: &NewProject) -> Result<Started, String> {
    if new.device != "local" {
        let device = &new.device;
        return Err(format!(
            "a creation session starts only on this device, not on {device}"
        ));
    }
    ensure_folder(Path::new(&new.folder), false).map_err(|e| format!("{}: {e}", new.folder))?;
    let mut recorded = events.iter().map(|r| r.event());
    let created = recorded.rfind(|e| e.kind == "project_created" && e.project == new.name);
    let seq = created.ok_or("the project is not created in the journal")?.seq;
    let registration = registry(events).into_iter().find(|reg| reg.card.name == new.name);
    let registration = registration.ok_or("the project is not registered")?;
    let request = WorkerRequest {
        session: NewSession {
            device: new.device.clone(),
            folder: new.folder.clone(),
            role: Role::Center,
            model: parts.model.clone(),
            effort: parts.effort,
            permissions: Permissions::Default,
            started_by: None,
        },
        system: SystemRef {
            name: new.system.clone(),
            package_version: registration.package.version.0.to_string(),
        },
        number: format!("creation-{seq}"),
        inputs: vec![WorkerInput::Task],
        items: vec![StartItem::Rules],
    };
    let mut started = start_center(request, &new.name, "", prompt(new)).map_err(|refused| refused.error.to_string())?;
    started.record.connection = Some(new.connection.clone());
    Ok(started)
}

/// The first prompt of the creation session.
fn prompt(new: &NewProject) -> String {
    let devices = new.extra_devices.iter();
    let devices: Vec<String> = devices.map(|d| format!("{} ({})", d.device, d.folder)).collect();
    format!(
        "Create the new project \"{}\" in the folder {}. It is built by the system \"{}\".\n\
         Additional connections: {}.\nAdditional devices: {}.",
        new.name,
        new.folder,
        new.system,
        listed(&new.extra_connections),
        listed(&devices),
    )
}

fn listed(items: &[String]) -> String {
    if items.is_empty() {
        "none".into()
    } else {
        items.join(", ")
    }
}

#[cfg(all(test, unix))]
mod tests {
    use super::*;
    use crate::serve::tests::sample;
    use crate::wire_register::register_event;
    use kapel_core::core::Core;
    use kapel_journal::Who;
    use kapel_link::DeviceFolder;
    use kapel_project::card::ProjectKind;
    use serde_json::json;

    #[test]
    fn a_creation_start_is_built_for_the_chosen_folder_and_only_here() -> Result<(), Box<dyn std::error::Error>> {
        let (dir, folder) = sample("creation")?;
        let mut core = Core::open(&dir.0.join("journal.jsonl"))?;
        let who: Who = serde_json::from_value(json!({"role": "owner"}))?;
        let registered = register_event(core.events_after(0), "demo", ProjectKind::New, who)?;
        let (registration, event) = registered.ok_or("already registered")?;
        core.record(event)?;
        let created = json!({"seq": 0, "kind": "project_created", "project": "demo", "who": {"role": "owner"}});
        let seq = core.record(serde_json::from_value(created)?)?.event().seq;
        let parts = CreationParts {
            host: Arc::new(Host::new()?),
            claude: "claude".into(),
            model: "model-c".into(),
            effort: Effort::Low,
            pin: None,
        };
        let new = NewProject {
            name: "demo".into(),
            connection: "conn-a".into(),
            device: "local".into(),
            folder: folder.to_string_lossy().into_owned(),
            extra_connections: vec!["conn-b".into()],
            extra_devices: vec![DeviceFolder {
                device: "far".into(),
                folder: "/work/far".into(),
            }],
            system: "web".into(),
        };
        let missing = NewProject {
            folder: dir.0.join("none").to_string_lossy().into_owned(),
            ..new.clone()
        };
        let elsewhere = NewProject {
            device: "far".into(),
            ..new.clone()
        };
        for (refused, reason) in [(missing, "does not exist"), (elsewhere, "not on far")] {
            let error = creation_start(&parts, core.events_after(0), &refused).err();
            assert!(error.as_ref().is_some_and(|e| e.contains(reason)), "{error:?}");
        }
        assert!(!dir.0.join("none").exists());
        let started = creation_start(&parts, core.events_after(0), &new)?;
        let record = &started.record;
        assert_eq!(record.number, format!("creation-{seq}"));
        assert_eq!(
            (record.role, record.folder.as_str()),
            (Role::Center, new.folder.as_str())
        );
        assert_eq!(
            (record.model.as_str(), record.connection.as_deref()),
            ("model-c", Some("conn-a"))
        );
        let version = registration.package.version.0.to_string();
        assert_eq!(
            (record.system.name.as_str(), record.system.package_version.as_str()),
            ("web", version.as_str())
        );
        for part in ["demo", &new.folder, "web", "conn-b", "far (/work/far)"] {
            assert!(started.prompt.contains(part), "{part}: {}", started.prompt);
        }
        Ok(())
    }
}
