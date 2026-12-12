//! The creation session of a new project: its start, what is refused, and its launch (R-142).

use crate::centerlaunch::CenterParts;
use crate::centerlaunch::gifted_launch;
use crate::claudeargs::claude_flags;
use crate::connectionstart::apply_choice;
use crate::existingprompt::existing_prompt;
use crate::host::{Host, Launching, Tag};
use crate::localos::local_os;
use crate::ownersession::continuation;
use crate::pagessshfolders::on_device;
use crate::projectfiles::load_project;
use crate::sessionnumbers::next_name;
use crate::sessiontask::Pin;
use crate::stepnotes::step_note;
use crate::wire_register::register_at;
use kapel_core::core::Core;
use kapel_core::pages::Refusal;
use kapel_device::{SshDevice, linux_script, quote_sh};
use kapel_journal::{Recorded, Who};
use kapel_link::NewProject;
use kapel_model::Role;
use kapel_project::card::ProjectKind;
use kapel_project::folders::ensure_folder;
use kapel_project::localproject::parse_project;
use kapel_project::projectsystem::current_system;
use kapel_project::registry::registry;
use kapel_sessions::rolemodel::ModelRole;
use kapel_sessions::start::Started;
use kapel_sessions::workerinput::WorkerInput;
use kapel_sessions::{Effort, NewSession, Permissions, Registry, SessionRecord, StartItem, SystemRef, WorkerRequest};
use kapel_sessions::{author_rules, start_center};
use kapel_wire::connectionlife::set_project_connections;
use kapel_wire::projectlife::switch_project_system;
use kapel_wire::rolemodel::system_role_models;
use kapel_wire::session::record_created;
use kapel_wire::systemgift::started_version;
use std::path::{Path, PathBuf};
use std::sync::Arc;

/// What the start of a creation session works with.
#[derive(Clone)]
pub struct CreationParts {
    pub host: Arc<Host>,
    pub claude: String,
    pub model: String,
    pub effort: Effort,
    pub pin: Option<Pin>,
}

/// Registers the project the folder of `new` holds, on this device or on `far`, with its connection and system,
/// and names `new` after it; answers the seq of the registration. A refusal records nothing.
pub(crate) fn register_existing(
    core: &mut Core,
    far: Option<&SshDevice>,
    new: &mut NewProject,
) -> Result<u64, Refusal> {
    let no_project = |why: String| {
        let why = why.replace(&format!("{}/", new.folder), "");
        Refusal::Refused(format!("cannot add: {}", why.replace(&new.folder, "the folder")))
    };
    let (folder, name) = match far {
        None => {
            let files = load_project(Path::new(&new.folder)).map_err(no_project)?;
            (files.repo.display().to_string(), files.file.name)
        }
        Some(far) => {
            let folder = quote_sh(&new.folder);
            let file = quote_sh(&format!("{}/.kapel/project.toml", new.folder));
            // A folder without the file answers nothing, which is no project; exit 3 means no folder.
            let script = linux_script(&format!("[ -d {folder} ] || exit 3; [ ! -f {file} ] || cat {file}"));
            let text = String::from_utf8(on_device(far, &script)?).map_err(|e| no_project(e.to_string()))?;
            if text.is_empty() {
                return Err(Refusal::Refused(format!(
                    "an ordinary repository is added from this device; on {} add a folder that is a Kapel project",
                    far.id.as_str()
                )));
            }
            let file = parse_project(&text).map_err(|e| no_project(e.to_string()))?;
            (new.folder.clone(), file.name)
        }
    };
    (new.name, new.folder) = (name, folder);
    let who = Who {
        role: Role::Owner,
        session: None,
        env: None,
        model: None,
    };
    let seq = core.batch(|core| -> Result<u64, Box<dyn std::error::Error>> {
        register_at(core, &new.name, ProjectKind::Existing, &new.device, new.folder.clone())?;
        let listed = std::slice::from_ref(&new.connection);
        set_project_connections(core, &new.name, who.clone(), listed, &new.connection)
            .map_err(|e| format!("the connection {}: {e}", new.connection))?;
        if current_system(&new.name, core.events_after(0)).as_ref() != Some(&new.system) {
            switch_project_system(core, &new.name, who, &new.system)
                .map_err(|e| format!("the system {}: {e}", new.system))?;
        }
        let mut events = core.events_after(0).iter().rev().map(|r| r.event());
        let registered = events.find(|e| e.kind == "project_registered");
        Ok(registered.ok_or("the registration is not recorded")?.seq)
    });
    seq.map_err(|e| Refusal::Refused(e.to_string()))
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
    built(parts, &new.name, events, started, Vec::new())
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
    let launching = built(parts, project, events, started, resume)?;
    launch_recorded(parts, core, project, launching)
}

/// Continues the creation session `number` that a restart of the core lost, with the messages held for it.
pub(crate) fn continue_lost(
    desk: &CenterParts,
    core: &mut Core,
    number: &str,
    message: &str,
) -> Result<SessionRecord, String> {
    let registry = Registry::from_events(core.events_after(0));
    let entry = registry.get(number).ok_or("it has no session record")?;
    let closed = entry.record.clone();
    if !continues_creation(&closed) {
        return Err(format!("it ran on {}, not on this device", closed.device));
    }
    let parts = CreationParts {
        host: desk.host.clone(),
        claude: desk.claude.clone(),
        model: closed.model.clone(),
        effort: closed.effort,
        pin: desk.pin.clone(),
    };
    continue_creation(&parts, core, &desk.project.name, closed, message)
}

/// The launch of the creation session `started` on this device; `extra` ends the arguments of the harness.
fn built(
    parts: &CreationParts,
    project: &str,
    events: &[Recorded],
    started: Started,
    extra: Vec<String>,
) -> Result<Launching, String> {
    let here = Some(Path::new(&started.record.folder));
    let (mut launch, notes) = gifted_launch(
        &started,
        project,
        events,
        local_os(),
        author_rules(),
        String::new(),
        here,
    )?;
    launch.args.extend(extra);
    let record = started.record;
    Ok(Launching {
        folder: Some(PathBuf::from(&record.folder)),
        tag: Tag {
            record: record.clone(),
            unit: String::new(),
        },
        program: parts.claude.clone(),
        args: claude_flags(&record, launch.args),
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
    let mut registered = registry(events).into_iter();
    let existing = registered.any(|reg| reg.card.name == new.name && reg.card.kind == ProjectKind::Existing);
    let opening = if existing {
        existing_prompt(&new.name, &new.folder)
    } else {
        format!("Create the new project \"{}\" in the folder {}.", new.name, new.folder)
    };
    let idea = match new.idea.trim() {
        "" => String::new(),
        idea => format!("\nThe owner's idea: {idea}"),
    };
    format!(
        "{opening} It is built by the system \"{}\".\n\
         Additional connections: {}.\nAdditional devices: {}.{idea}{}",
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

#[cfg(test)]
mod tests {
    use super::*;
    use crate::pageslive::HostLive;
    use crate::serve::tests::sample;
    use crate::wire_register::register_event;
    use kapel_claude::Incoming;
    use kapel_claude::session::Answer;
    use kapel_core::pages::Pages;
    use kapel_env::change::Actor;
    use kapel_env::package::{Package, Version};
    use kapel_link::{Action, DeviceFolder};
    use kapel_pages::backend::Backend;
    use kapel_project::connections::project_connections;
    use kapel_project::description::Description;
    use kapel_project::steplog::step_event;
    use kapel_project::template::Step;
    use kapel_system::connection::{Connection, added_event};
    use kapel_system::shipped::DEFAULT_SYSTEM;
    use kapel_system::{record::Author, system::System};
    use kapel_wire::connectionchoice::set_connection_choice;
    use kapel_wire::rolemodel::set_system_role_model;
    use kapel_wire::systemword::{Asked, copy_system, create_system};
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
        let line_file = dir.0.join("claude.line");
        let script = format!(
            "note-args\nread-note\t\"type\":\"user\"\t{}\ndrain\n",
            line_file.display()
        );
        let claude = crate::standin::install(&dir.0, "claude", &script)?;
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
            idea: String::new(),
        };
        let record = launch_creation(&parts, &mut core, &new)?;
        let deadline = Instant::now() + Duration::from_secs(10);
        let mut line = String::new();
        while !line.ends_with('\n') && Instant::now() < deadline {
            std::thread::sleep(Duration::from_millis(10));
            line = std::fs::read_to_string(&line_file).unwrap_or_default();
        }
        assert!(line.contains("Create the new project"), "{line}");
        let mut seen_file = claude.into_os_string();
        seen_file.push(".seen");
        let seen = std::fs::read_to_string(seen_file)?;
        let cwd = seen.lines().next().ok_or("no working folder")?;
        assert_eq!(Path::new(cwd).canonicalize()?, folder.canonicalize()?);
        let mut events = core.events_after(0).iter().map(|r| r.event());
        let event = events
            .find(|e| e.kind == "session_created")
            .ok_or("no session record")?;
        assert_eq!(event.project, "demo");
        let data = event.data.as_ref().ok_or("no data")?;
        assert_eq!(data["number"], record.number.as_str());
        assert_eq!(data["connection"], "conn-a");
        assert!(!seen.contains("AskUserQuestion"), "{seen}");
        Ok(())
    }

    #[test]
    fn a_question_of_a_creation_session_is_an_owner_question_with_its_options() -> Result<(), Box<dyn std::error::Error>>
    {
        use crate::sessiontask::Seen;
        use kapel_link::{NotificationKind, Reply};
        let (dir, folder) = sample("creationasks")?;
        let mut core = Core::open(&dir.0.join("journal.jsonl"))?;
        let who: Who = serde_json::from_value(json!({"role": "owner"}))?;
        let registered = register_event(core.events_after(0), "demo", ProjectKind::New, who)?;
        core.record(registered.ok_or("already registered")?.1)?;
        let created = json!({"seq": 0, "kind": "project_created", "project": "demo", "who": {"role": "owner"}});
        core.record(serde_json::from_value(created)?)?;
        let init = r#"{"type":"system","subtype":"init","session_id":"s","model":"m","capabilities":[]}"#;
        let question = r#"{"type":"control_request","request_id":"q1","request":{"subtype":"can_use_tool","tool_name":"AskUserQuestion","input":{"questions":[{"question":"Which licence?","header":"Licence","multiSelect":false,"options":[{"label":"MIT","description":"short"},{"label":"Apache","description":"patents"}]}]}}}"#;
        let got = dir.0.join("got");
        let script = format!(
            "serve\non\t\"type\":\"user\"\tprint\t{init}\nthen\tprint\t{question}\non\t\"type\":\"control_response\"\tsave-line\t{}\n",
            got.display()
        );
        let parts = CreationParts {
            host: Arc::new(Host::new()?),
            claude: crate::standin::install(&dir.0, "claude", &script)?
                .to_string_lossy()
                .into_owned(),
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
            idea: String::new(),
        };
        let record = launch_creation(&parts, &mut core, &new)?;
        let id = format!("session/{}", record.number);
        let deadline = Instant::now() + Duration::from_secs(60);
        let item = loop {
            for event in parts.host.drain() {
                match event.seen {
                    Seen::Line(line) => {
                        for new in kapel_sessions::map_incoming(&event.tag.record, "demo", &line) {
                            core.record(new.into_event(0))?;
                        }
                    }
                    Seen::Note(note) => {
                        crate::sessionnotes::journal(&mut core, &parts.host, &event.tag, "demo", note);
                    }
                    _ => {}
                }
            }
            let items = kapel_pages::notices::notifications(core.events_after(0), 0);
            if let Some(item) = items.into_iter().find(|item| item.id == id) {
                break item;
            }
            assert!(Instant::now() < deadline, "the question was not listed");
            std::thread::sleep(Duration::from_millis(10));
        };
        assert_eq!(item.kind, NotificationKind::Question);
        let mut live = crate::pageslive::HostLive::new(parts.host.clone());
        let asks = kapel_pages::live::Live::asks(&mut live, &record.number);
        assert_eq!(asks.len(), 1);
        assert_eq!(asks[0].options, ["MIT", "Apache"]);
        let answers = [(asks[0].question.clone(), vec!["MIT".to_owned()])];
        let reply = Reply::Answers {
            answers: answers.into_iter().collect(),
        };
        kapel_pages::answer::answer(&mut core, &mut live, &id, &reply, 9).map_err(|e| format!("{e:?}"))?;
        while !std::fs::read_to_string(&got).is_ok_and(|said| said.contains("MIT")) {
            assert!(Instant::now() < deadline, "the answer did not arrive");
            std::thread::sleep(Duration::from_millis(10));
        }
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
            idea: String::new(),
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
            idea: String::new(),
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
            idea: String::new(),
        };
        let plain = creation_start(&parts, core.events_after(0), &new)?.record;
        assert_eq!((plain.model.as_str(), plain.effort), ("model-c", Effort::Low));
        set_connection_choice(&mut core, "claude_code", Some("model-x"), Some("max"))?;
        let chosen = creation_start(&parts, core.events_after(0), &new)?.record;
        assert_eq!((chosen.model.as_str(), chosen.effort), ("model-x", Effort::Max));
        Ok(())
    }

    #[test]
    fn adding_a_project_records_its_system_and_connection_and_refuses_another_folder()
    -> Result<(), Box<dyn std::error::Error>> {
        let (dir, folder) = sample("addproject")?;
        let mut core = Core::open(&dir.0.join("journal.jsonl"))?;
        crate::firststart::prepare(&mut core)?;
        core.record(added_event(&Connection {
            name: "conn-a".into(),
            harness: "claude_code".into(),
            login: "work".into(),
            device: "local".into(),
        }))?;
        let who: Who = serde_json::from_value(json!({"role": "center", "session": "s7"}))?;
        let author = Author::new(who).map_err(|e| format!("{e:?}"))?;
        let asked = Asked {
            project: "kapel",
            actor: &Actor::Center,
            author: &author,
        };
        copy_system(&mut core, asked, DEFAULT_SYSTEM, "web").map_err(|e| format!("{e:?}"))?;
        let mut pages = Backend::new(HostLive::new(Arc::new(Host::new()?)));
        let mut add = |core: &mut Core, folder: &Path| {
            let action = Action::AddProject {
                folder: folder.display().to_string(),
                device: "local".into(),
                connection: "conn-a".into(),
                system: "web".into(),
            };
            pages.act(core, &action)
        };
        let refused = add(&mut core, &dir.0);
        assert!(
            matches!(&refused, Err(Refusal::Refused(why)) if why == "the folder is not a git repository"),
            "{refused:?}"
        );
        add(&mut core, &folder).map_err(|e| format!("{e:?}"))?;
        let events = core.events_after(0);
        let mut registered = events.iter().filter(|r| r.event().kind == "project_registered");
        let name = &registered.next_back().ok_or("not registered")?.event().project;
        assert_eq!(current_system(name, events).as_deref(), Some("web"));
        let listed = project_connections(name, events).ok_or("no connections")?;
        assert_eq!(listed.order(), ["conn-a"]);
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
            idea: String::new(),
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

    #[test]
    fn the_prompt_of_an_existing_project_asks_to_recover_it_and_a_new_one_to_create_it()
    -> Result<(), Box<dyn std::error::Error>> {
        let (dir, folder) = sample("creationkind")?;
        let mut core = Core::open(&dir.0.join("journal.jsonl"))?;
        let who: Who = serde_json::from_value(json!({"role": "owner"}))?;
        for (name, kind) in [("fresh", ProjectKind::New), ("old", ProjectKind::Existing)] {
            let registered = register_event(core.events_after(0), name, kind, who.clone())?;
            core.record(registered.ok_or("already registered")?.1)?;
        }
        let mut new = NewProject {
            name: "old".into(),
            connection: "conn-a".into(),
            device: "local".into(),
            folder: folder.to_string_lossy().into_owned(),
            extra_connections: vec!["conn-b".into()],
            extra_devices: Vec::new(),
            system: "web".into(),
            idea: String::new(),
        };
        let old = prompt(core.events_after(0), &new);
        for part in [
            "change no code",
            "system \"web\"",
            "conn-b",
            "devices: none",
            "template step",
        ] {
            assert!(old.contains(part), "{part}: {old}");
        }
        assert!(!old.contains("Create the new project"), "{old}");
        assert!(!old.contains("owner's idea"), "{old}");
        new.name = "fresh".into();
        new.idea = "a shared shopping list".into();
        let fresh = prompt(core.events_after(0), &new);
        assert!(fresh.contains("\nThe owner's idea: a shared shopping list"), "{fresh}");
        let opening = format!(
            "Create the new project \"fresh\" in the folder {}. It is built",
            new.folder
        );
        assert!(fresh.starts_with(&opening), "{fresh}");
        assert!(!fresh.contains("recovered.toml"), "{fresh}");
        Ok(())
    }

    #[cfg(unix)]
    #[test]
    fn an_ordinary_folder_on_an_ssh_device_is_refused_in_plain_words() -> Result<(), Box<dyn std::error::Error>> {
        let (dir, folder) = sample("ordinaryssh")?;
        let mut core = Core::open(&dir.0.join("journal.jsonl"))?;
        let ssh = dir.0.join("ssh");
        // A child writes the script: no handle of this process can keep it busy when it is run.
        let stand = "#!/bin/sh\nfor last; do :; done\nexec sh -c \"$last\"\n";
        let write = r#"printf '%s' "$1" > "$2" && chmod +x "$2""#;
        let mut sh = std::process::Command::new("sh");
        assert!(sh.args(["-c", write, "sh", stand]).arg(&ssh).status()?.success());
        let config = format!(
            "[[ssh_device]]\nid = 'far'\nuser = 'someone'\naddress = 'host'\nkey = '/test-key'\n\
             root = '/work'\nprojects = []\nenv_version = '1'\nssh = '{}'\n",
            ssh.display()
        );
        let device = kapel_device::parse_ssh_devices(&config)?.remove(0);
        let ordinary = folder.join("ordinary");
        std::fs::create_dir(&ordinary)?;
        let mut new = NewProject {
            name: String::new(),
            connection: "conn-a".into(),
            device: "far".into(),
            folder: ordinary.to_string_lossy().into_owned(),
            extra_connections: Vec::new(),
            extra_devices: Vec::new(),
            system: "web".into(),
            idea: String::new(),
        };
        let before = core.events_after(0).len();
        let refused = register_existing(&mut core, Some(&device), &mut new);
        let why = "an ordinary repository is added from this device; on far add a folder that is a Kapel project";
        assert_eq!(refused, Err(Refusal::Refused(why.into())));
        assert_eq!(core.events_after(0).len(), before);
        Ok(())
    }
}
