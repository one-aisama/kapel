//! The creation session of a new project: its start, what is refused, and its launch (R-142).

use crate::centerlaunch::gifted_launch;
use crate::claudeargs::claude_args;
use crate::connectionstart::apply_choice;
use crate::host::{Host, Launching, Tag};
use crate::localos::local_os;
use crate::ownersession::continuation;
use crate::sessionnumbers::next_name;
use crate::sessiontask::Pin;
use crate::stepnotes::step_note;
use kapel_core::core::Core;
use kapel_journal::Recorded;
use kapel_link::NewProject;
use kapel_model::Role;
use kapel_project::folders::ensure_folder;
use kapel_project::registry::registry;
use kapel_sessions::rolemodel::ModelRole;
use kapel_sessions::start::Started;
use kapel_sessions::workerinput::WorkerInput;
use kapel_sessions::{Effort, NewSession, Permissions, SessionRecord, StartItem, SystemRef, WorkerRequest};
use kapel_sessions::{author_rules, start_center};
use kapel_wire::rolemodel::system_role_models;
use kapel_wire::session::record_created;
use kapel_wire::systemgift::started_version;
use std::path::{Path, PathBuf};
use std::sync::Arc;

/// What the start of a creation session works with.
pub struct CreationParts {
    pub host: Arc<Host>,
    pub claude: String,
    pub model: String,
    pub effort: Effort,
    pub pin: Option<Pin>,
}

/// Builds, without launching it, the start of the creation session of `new` on this device.
pub fn creation_start(parts: &CreationParts, events: &[Recorded], new: &NewProject) -> Result<Started, String> {
    if new.device != "local" {
        return Err(format!("a creation session starts only here, not on {}", new.device));
    }
    ensure_folder(Path::new(&new.folder), false).map_err(|e| format!("{}: {e}", new.folder))?;
    center_start(parts, events, new)
}

/// The start of the center session that creates the recorded project `new`, on whatever device it names.
pub(crate) fn center_start(parts: &CreationParts, events: &[Recorded], new: &NewProject) -> Result<Started, String> {
    let mut recorded = events.iter().map(|r| r.event());
    let created = recorded.rfind(|e| e.kind == "project_created" && e.project == new.name);
    let seq = created.ok_or("the project is not created in the journal")?.seq;
    let registration = registry(events).into_iter().find(|reg| reg.card.name == new.name);
    let registration = registration.ok_or("the project is not registered")?;
    let models = system_role_models(events, &new.system);
    let model = models.get(ModelRole::Center).unwrap_or(&parts.model).to_string();
    let version = started_version(events, &new.system)?;
    let version = version.unwrap_or_else(|| registration.package.version.0.to_string());
    let mut request = WorkerRequest {
        session: NewSession {
            device: new.device.clone(),
            folder: new.folder.clone(),
            role: Role::Center,
            model,
            effort: parts.effort,
            permissions: Permissions::Default,
            started_by: None,
        },
        system: SystemRef {
            name: new.system.clone(),
            package_version: version,
        },
        number: next_name(&format!("creation-{seq}"), events),
        inputs: vec![WorkerInput::Task],
        items: vec![StartItem::Rules],
    };
    apply_choice(events, Some(&new.connection), &mut request.session);
    let mut started =
        start_center(request, &new.name, "", prompt(events, new)).map_err(|refused| refused.error.to_string())?;
    started.record.connection = Some(new.connection.clone());
    // The session writes the new project, so its folder is its only write root (R-023).
    started.write_roots = vec![PathBuf::from(&new.folder)];
    Ok(started)
}

/// Launches the creation session of `new` on this device and records it; a session that cannot be recorded is closed.
pub fn launch_creation(parts: &CreationParts, core: &mut Core, new: &NewProject) -> Result<SessionRecord, String> {
    let launching = creation_launching(parts, core.events_after(0), new)?;
    launch_recorded(parts, core, &new.name, launching)
}

/// Builds, without launching it, the launch of the creation session of `new` on this device.
fn creation_launching(parts: &CreationParts, events: &[Recorded], new: &NewProject) -> Result<Launching, String> {
    let started = creation_start(parts, events, new)?;
    built(parts, events, started, Vec::new())
}

/// Whether `closed` is a creation session of this device: its continuation is a creation session again.
pub(crate) fn continues_creation(closed: &SessionRecord) -> bool {
    closed.device == "local" && closed.number.starts_with("creation-")
}

/// Continues the `closed` creation session of `project` with `message` (R-004, R-142): a new creation session
/// that resumes its history in the harness, and records it.
pub(crate) fn continue_creation(
    parts: &CreationParts,
    core: &mut Core,
    project: &str,
    closed: SessionRecord,
    message: &str,
) -> Result<SessionRecord, String> {
    let events = core.events_after(0);
    let (_, (closed, harness)) = continuation(events, closed)?;
    ensure_folder(Path::new(&closed.folder), false).map_err(|e| format!("{}: {e}", closed.folder))?;
    let seq = events.last().map_or(0, |r| r.event().seq);
    let seq = seq.checked_add(1).ok_or("the journal has no free sequence number")?;
    let record = SessionRecord::resume(&closed, next_name(&format!("creation-{seq}"), events));
    let started = Started {
        prompt: format!("{message}{}", step_note(project, events)),
        write_roots: vec![PathBuf::from(&record.folder)],
        record,
    };
    let resume = vec!["--resume".to_string(), harness];
    let launching = built(parts, events, started, resume)?;
    launch_recorded(parts, core, project, launching)
}

/// The launch of the creation session `started` on this device; `extra` ends the arguments of the harness.
fn built(
    parts: &CreationParts,
    events: &[Recorded],
    started: Started,
    extra: Vec<String>,
) -> Result<Launching, String> {
    let here = Some(Path::new(&started.record.folder));
    let (mut launch, notes) = gifted_launch(&started, events, local_os(), author_rules(), String::new(), here)?;
    launch.args.extend(extra);
    let record = started.record;
    let folder = Path::new(&record.folder);
    Ok(Launching {
        folder: None,
        tag: Tag {
            record: record.clone(),
            unit: String::new(),
        },
        program: "sh".into(),
        args: claude_args(&record, &parts.claude, folder, launch.args),
        hooks: launch.hooks,
        rule: launch.rule,
        prompt: started.prompt,
        pin: parts.pin.clone(),
        notes,
    })
}

/// Launches the session of `project` on the host and records it; one that cannot be recorded is closed.
pub(crate) fn launch_recorded(
    parts: &CreationParts,
    core: &mut Core,
    project: &str,
    launching: Launching,
) -> Result<SessionRecord, String> {
    let record = launching.tag.record.clone();
    parts.host.launch(launching)?;
    if let Err(error) = record_created(core, &record, project) {
        parts.host.close(&record.number);
        return Err(format!(
            "the creation session is closed, it cannot be recorded: {error}"
        ));
    }
    Ok(record)
}

/// The first prompt of the creation session.
fn prompt(events: &[Recorded], new: &NewProject) -> String {
    let devices = new.extra_devices.iter();
    let devices: Vec<String> = devices.map(|d| format!("{} ({})", d.device, d.folder)).collect();
    format!(
        "Create the new project \"{}\" in the folder {}. It is built by the system \"{}\".\n\
         Additional connections: {}.\nAdditional devices: {}.{}",
        new.name,
        new.folder,
        new.system,
        listed(&new.extra_connections),
        listed(&devices),
        step_note(&new.name, events),
    )
}

fn listed(items: &[String]) -> String {
    if items.is_empty() {
        return "none".into();
    }
    items.join(", ")
}

#[cfg(all(test, unix))]
mod tests {
    use super::*;
    use crate::serve::tests::sample;
    use crate::wire_register::register_event;
    use kapel_claude::Incoming;
    use kapel_claude::session::Answer;
    use kapel_env::change::Actor;
    use kapel_env::package::{Package, Version};
    use kapel_journal::Who;
    use kapel_link::DeviceFolder;
    use kapel_project::card::ProjectKind;
    use kapel_project::description::Description;
    use kapel_project::steplog::step_event;
    use kapel_project::template::Step;
    use kapel_system::{record::Author, system::System};
    use kapel_wire::connectionchoice::set_connection_choice;
    use kapel_wire::rolemodel::set_system_role_model;
    use kapel_wire::systemword::{Asked, create_system};
    use serde_json::json;
    use std::time::{Duration, Instant};

    #[test]
    fn a_creation_session_runs_in_the_chosen_folder_and_is_recorded() -> Result<(), Box<dyn std::error::Error>> {
        let (dir, folder) = sample("creationlaunch")?;
        let mut core = Core::open(&dir.0.join("journal.jsonl"))?;
        let who: Who = serde_json::from_value(json!({"role": "owner"}))?;
        let registered = register_event(core.events_after(0), "demo", ProjectKind::New, who)?;
        core.record(registered.ok_or("already registered")?.1)?;
        let created = json!({"seq": 0, "kind": "project_created", "project": "demo", "who": {"role": "owner"}});
        core.record(serde_json::from_value(created)?)?;
        let claude = dir.0.join("claude");
        let script = r#"#!/bin/sh
{ pwd -P; while read -r line; do printf '%s\n' "$line"; case "$line" in *'"type":"user"'*) break ;; esac; done
} > "$0.part" && mv "$0.part" "$0.seen"
cat > /dev/null
"#;
        // A child writes the script: no handle of this process can keep it busy when it is run.
        let write = r#"printf '%s' "$1" > "$2" && chmod +x "$2""#;
        let mut sh = std::process::Command::new("sh");
        sh.args(["-c", write, "sh", script]).arg(&claude);
        assert!(sh.status()?.success());
        let parts = CreationParts {
            host: Arc::new(Host::new()?),
            claude: claude.to_string_lossy().into_owned(),
            model: "model-c".into(),
            effort: Effort::Low,
            pin: None,
        };
        let new = NewProject {
            name: "demo".into(),
            connection: "conn-a".into(),
            device: "local".into(),
            folder: folder.to_string_lossy().into_owned(),
            extra_connections: Vec::new(),
            extra_devices: Vec::new(),
            system: "web".into(),
        };
        let record = launch_creation(&parts, &mut core, &new)?;
        let seen_file = dir.0.join("claude.seen");
        let deadline = Instant::now() + Duration::from_secs(10);
        while !seen_file.exists() && Instant::now() < deadline {
            std::thread::sleep(Duration::from_millis(10));
        }
        let seen = std::fs::read_to_string(&seen_file)?;
        assert_eq!(
            seen.lines().next().map(Path::new),
            Some(folder.canonicalize()?.as_path())
        );
        assert!(seen.contains("Create the new project"), "{seen}");
        let mut events = core.events_after(0).iter().map(|r| r.event());
        let event = events
            .find(|e| e.kind == "session_created")
            .ok_or("no session record")?;
        assert_eq!(event.project, "demo");
        let data = event.data.as_ref().ok_or("no data")?;
        assert_eq!(data["number"], record.number.as_str());
        assert_eq!(data["connection"], "conn-a");
        Ok(())
    }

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
        assert!(record.number.starts_with(&format!("creation-{seq}")));
        let again = creation_start(&parts, core.events_after(0), &new)?;
        assert_ne!(again.record.number, record.number);
        assert_eq!(record.role, Role::Center);
        assert_eq!(record.folder, new.folder);
        assert_eq!(record.model, "model-c");
        assert_eq!(record.connection.as_deref(), Some("conn-a"));
        assert_eq!(record.system.name, "web");
        let version = registration.package.version.0.to_string();
        assert_eq!(record.system.package_version, version);
        for part in ["demo", &new.folder, "web", "conn-b", "far (/work/far)"] {
            assert!(started.prompt.contains(part), "{part}: {}", started.prompt);
        }
        assert_eq!(started.write_roots, std::slice::from_ref(&folder));
        let mut launching = creation_launching(&parts, core.events_after(0), &new)?;
        for (tool, input, allowed) in [
            ("Write", json!({ "file_path": folder.join("a.md") }), true),
            ("Write", json!({ "file_path": dir.0.join("a.md") }), false),
            ("Bash", json!({ "command": "ls" }), false),
        ] {
            let answer = (launching.rule)(&Incoming::CanUseTool {
                request_id: "q".into(),
                tool_name: tool.into(),
                input,
            });
            assert_eq!(matches!(answer, Some(Answer::Allow)), allowed, "{tool}: {answer:?}");
            assert_eq!(matches!(answer, Some(Answer::Deny(_))), !allowed, "{tool}: {answer:?}");
        }
        Ok(())
    }

    #[test]
    fn a_creation_start_asks_for_the_center_model_of_the_chosen_system() -> Result<(), Box<dyn std::error::Error>> {
        let (dir, folder) = sample("creationmodel")?;
        let mut core = Core::open(&dir.0.join("journal.jsonl"))?;
        let who: Who = serde_json::from_value(json!({"role": "owner"}))?;
        let registered = register_event(core.events_after(0), "demo", ProjectKind::New, who)?;
        core.record(registered.ok_or("already registered")?.1)?;
        let created = json!({"seq": 0, "kind": "project_created", "project": "demo", "who": {"role": "owner"}});
        core.record(serde_json::from_value(created)?)?;
        let who: Who = serde_json::from_value(json!({"role": "center", "session": "s7"}))?;
        let author = Author::new(who).map_err(|e| format!("{e:?}"))?;
        let asked = Asked {
            project: "kapel",
            actor: &Actor::Center,
            author: &author,
        };
        for (name, version) in [("web", 7), ("cli", 9)] {
            let system = System {
                name: name.into(),
                logic: "build in steps".into(),
                steps: vec![],
                rules: vec![],
                utilities: vec![],
                hooks: vec![],
                watchers: vec![],
                counters: vec![],
                plan_template: "template".into(),
                package: Package {
                    version: Version(version),
                    elements: vec![],
                    docs: vec![],
                },
            };
            create_system(&mut core, asked, system).map_err(|e| format!("{e:?}"))?;
        }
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
            extra_connections: Vec::new(),
            extra_devices: Vec::new(),
            system: "web".into(),
        };
        for (system, model, asked_for) in [("cli", "model-o", "model-c"), ("web", "model-w", "model-w")] {
            set_system_role_model(&mut core, system, ModelRole::Center, model, "owner", "why", 1)?;
            let record = creation_start(&parts, core.events_after(0), &new)?.record;
            assert_eq!((record.model.as_str(), record.effort), (asked_for, Effort::Low));
            assert_eq!(record.system.package_version, "7");
        }
        Ok(())
    }

    #[test]
    fn a_creation_start_takes_the_model_and_effort_chosen_for_its_connection() -> Result<(), Box<dyn std::error::Error>>
    {
        let (dir, folder) = sample("creationchoice")?;
        let mut core = Core::open(&dir.0.join("journal.jsonl"))?;
        let who: Who = serde_json::from_value(json!({"role": "owner"}))?;
        let registered = register_event(core.events_after(0), "demo", ProjectKind::New, who)?;
        core.record(registered.ok_or("already registered")?.1)?;
        let created = json!({"seq": 0, "kind": "project_created", "project": "demo", "who": {"role": "owner"}});
        core.record(serde_json::from_value(created)?)?;
        let parts = CreationParts {
            host: Arc::new(Host::new()?),
            claude: "claude".into(),
            model: "model-c".into(),
            effort: Effort::Low,
            pin: None,
        };
        let new = NewProject {
            name: "demo".into(),
            connection: "claude_code".into(),
            device: "local".into(),
            folder: folder.to_string_lossy().into_owned(),
            extra_connections: Vec::new(),
            extra_devices: Vec::new(),
            system: "web".into(),
        };
        let plain = creation_start(&parts, core.events_after(0), &new)?.record;
        assert_eq!((plain.model.as_str(), plain.effort), ("model-c", Effort::Low));
        set_connection_choice(&mut core, "claude_code", Some("model-x"), Some("max"))?;
        let chosen = creation_start(&parts, core.events_after(0), &new)?.record;
        assert_eq!((chosen.model.as_str(), chosen.effort), ("model-x", Effort::Max));
        Ok(())
    }

    #[test]
    fn the_prompt_names_the_current_template_step_and_its_file() -> Result<(), Box<dyn std::error::Error>> {
        let (dir, folder) = sample("creationstep")?;
        let mut core = Core::open(&dir.0.join("journal.jsonl"))?;
        let who: Who = serde_json::from_value(json!({"role": "owner"}))?;
        let registered = register_event(core.events_after(0), "demo", ProjectKind::New, who.clone())?;
        core.record(registered.ok_or("already registered")?.1)?;
        let new = NewProject {
            name: "demo".into(),
            connection: "conn-a".into(),
            device: "local".into(),
            folder: folder.to_string_lossy().into_owned(),
            extra_connections: Vec::new(),
            extra_devices: Vec::new(),
            system: "web".into(),
        };
        let fresh = prompt(core.events_after(0), &new);
        for part in [
            "\"Description\"",
            Step::Description.check_text(),
            ".kapel/template/description.toml",
            "never guess",
            "you record neither",
        ] {
            assert!(fresh.contains(part), "{part}: {fresh}");
        }
        assert!(!fresh.contains("retelling.toml"), "{fresh}");
        let example = fresh
            .split("```toml\n")
            .nth(1)
            .and_then(|rest| rest.split("```").next());
        let example: Description = toml::from_str(example.ok_or("no example")?)?;
        assert_eq!(example.problems(), []);
        for step in Step::all() {
            if step == Step::ViewConfirmation {
                let told = prompt(core.events_after(0), &new);
                for part in [
                    "\"View confirmation\"",
                    ".kapel/template/retelling.toml",
                    "number",
                    "text",
                ] {
                    assert!(told.contains(part), "{part}: {told}");
                }
                assert!(!told.contains("description.toml"), "{told}");
            }
            core.record(step_event("demo", step, who.clone()))?;
        }
        let done = prompt(core.events_after(0), &new);
        assert!(!done.contains("template step"), "{done}");
        assert!(!done.contains(".kapel/template"), "{done}");
        Ok(())
    }
}
