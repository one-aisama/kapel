//! Registration of a project in the common journal, with the default environment package (R-108).

use crate::adoptfolder::adopt_unregistered;
use crate::defaultsystem::elements;
use crate::gatenotice::raise;
use crate::knownredstart::{Started, record_ended, start};
use crate::localconfig::local_config_text;
use crate::localdevices::connect_device;
use crate::projectfiles::{load_project, load_project_or};
use kapel_core::channel::connect;
use kapel_core::core::Core;
use kapel_core::protocol::Response;
use kapel_core::server::request;
use kapel_env::class::{Class, Element, ElementKind, Topic};
use kapel_env::package::{Package, Version};
use kapel_journal::{Event, Recorded, Who};
use kapel_link::NewProject;
use kapel_model::Role;
use kapel_project::card::{ProjectKind, Registration};
use kapel_project::projectfolders::{DeviceFolder, ProjectFolders, folders_event};
use kapel_project::projectsystem::current_system;
use kapel_project::registry::{register_next, registration_event, registry};
use kapel_system::shipped::DEFAULT_SYSTEM;
use kapel_wire::planrebuild::from_journal;
use kapel_wire::projectlife::switch_project_system;
use kapel_wire::systemword::systems_from_journal;
use serde_json::{Value, json};
use std::path::Path;
use std::time::Duration;

/// The environment package of a project that has chosen no system: the general code rules, then the default system content, no docs.
pub fn default_package() -> Result<Package, String> {
    let rules = kapel_env::generalrules::general_code_rules().map_err(|e| format!("the general code rules: {e:?}"))?;
    let general = rules.rules().iter().map(|rule| Element {
        id: rule.id.clone(),
        kind: ElementKind::Rule,
        class: if rule.id.starts_with("sec-") {
            Class::Security
        } else {
            Class::Quality
        },
        topic: Topic::Other,
        enabled: true,
        text: rule.text.clone(),
    });
    Ok(Package {
        version: Version(2),
        elements: general.chain(elements()).collect(),
        docs: Vec::new(),
    })
}

/// The registration of `name` and its event, not yet recorded; `None` when `name` is already registered.
pub fn register_event(
    events: &[Recorded],
    name: &str,
    kind: ProjectKind,
    who: Who,
) -> Result<Option<(Registration, Event)>, String> {
    let existing = registry(events);
    if existing.iter().any(|old| old.card.name == name) {
        return Ok(None);
    }
    let registration = register_next(&existing, name, kind, &default_package()?)
        .map_err(|e| format!("the registration of {name}: {e}"))?;
    let event = registration_event(&registration, who).map_err(|e| format!("the registration event: {e}"))?;
    Ok(Some((registration, event)))
}

/// Gives the registered project `name` the default system (R-155) unless it already has a system;
/// a journal without the default system records nothing.
pub fn record_default_system(core: &mut Core, name: &str, who: Who) -> Result<(), String> {
    let events = core.events_after(0);
    if current_system(name, events).is_some() {
        return Ok(());
    }
    let store = systems_from_journal(events).map_err(|e| format!("the systems of the journal: {e}"))?;
    if store.get(DEFAULT_SYSTEM).is_none_or(|entry| entry.is_archived()) {
        return Ok(());
    }
    switch_project_system(core, name, who, DEFAULT_SYSTEM).map_err(|e| format!("the default system of {name}: {e}"))
}

/// Registers the project of `folder` on `core` as a new card with the default system and its local folder; a repeat
/// is an error. An existing project that is an ordinary repository gets its project files first (R-111).
pub fn register_in(core: &mut Core, folder: &Path, kind: ProjectKind) -> Result<String, String> {
    let adopted = kind == ProjectKind::Existing && adopt_unregistered(folder, core.events_after(0))?;
    let name = load_project(folder)?.file.name;
    let folder = std::fs::canonicalize(folder).map_err(|e| e.to_string())?;
    let folder = folder.display().to_string();
    let card = register_at(core, &name, kind, "local", folder.clone())?;
    if adopted {
        record_created_by_command(core, name, folder)?;
    }
    Ok(card)
}

/// Journals that the program added the repository on a command of the owner (R-111).
fn record_created_by_command(core: &mut Core, name: String, folder: String) -> Result<(), String> {
    let system = current_system(&name, core.events_after(0)).unwrap_or_default();
    let new = NewProject {
        name,
        connection: String::new(),
        device: "local".into(),
        folder,
        extra_connections: Vec::new(),
        extra_devices: Vec::new(),
        system,
        idea: String::new(),
    };
    let mut data = serde_json::to_value(&new).map_err(|e| e.to_string())?;
    data["from"] = json!("command");
    let created = json!({"seq": 0, "kind": "project_created", "project": new.name,
        "who": {"role": "owner"}, "data": data});
    let created = serde_json::from_value::<Event>(created).map_err(|e| e.to_string())?;
    core.record(created).map(drop).map_err(|e| e.to_string())
}

/// [`register_in`] of the project `name`, whose folder on `device` is `folder`.
pub(crate) fn register_at(
    core: &mut Core,
    name: &str,
    kind: ProjectKind,
    device: &str,
    folder: String,
) -> Result<String, String> {
    let who = || Who {
        role: Role::Owner,
        session: None,
        env: None,
        model: None,
    };
    let (registration, event) = register_event(core.events_after(0), name, kind, who())?
        .ok_or_else(|| format!("{name} is already registered"))?;
    core.record(event).map_err(|e| e.to_string())?;
    record_default_system(core, name, who())?;
    let primary = DeviceFolder {
        device: device.into(),
        folder,
    };
    let folders = ProjectFolders {
        primary,
        others: Vec::new(),
    };
    core.record(folders_event(name, who(), &folders).map_err(|e| e.to_string())?)
        .map_err(|e| e.to_string())?;
    let card = registration.card;
    Ok(format!(
        "project {} {}: {:?}, package version {}",
        card.number, card.name, card.kind, card.package.0
    ))
}

/// Connects the device `id` for the project of `folder` on `core`.
pub fn connect_in(core: &mut Core, config: &str, id: &str, folder: &Path) -> Result<String, String> {
    let files = load_project_or(folder, |name| from_journal(core.events_after(0), name))?;
    connect_device(core, config, id, &files.file.name)
}

/// Sends the owner command to a core that answers on `socket`; `None` when no core answers. The core records it
/// with its own journal handle and acts on it at its next tick (R-142).
pub fn ask_core(socket: &Path, command: &str, args: &Value) -> Option<Result<String, String>> {
    connect(socket).ok()?;
    let line = json!({"type": "command", "command": command, "args": args}).to_string();
    let answer = request(socket, &line, Duration::from_secs(10)).map_err(|e| e.to_string());
    Some(answer.and_then(|lines| {
        let found = lines.iter().find_map(|l| match serde_json::from_str(l) {
            Ok(Response::Ack { .. }) => Some(Ok("sent to the running core, which records it".to_string())),
            Ok(Response::Error { message, .. }) => Some(Err(message)),
            _ => None,
        });
        found.unwrap_or_else(|| Err("the running core gave no answer".to_string()))
    }))
}

/// Starts the first test run of the registered project of `folder` (R-112) with the limiter of the local config.
fn start_known_red(folder: &str, config: Option<&str>, running: &mut Vec<Started>) -> Result<(), String> {
    let text = config_text(config)?;
    let limiter = kapel_runs::local::parse_limiter(&text).map_err(|e| format!("no known red: {e}"))?;
    running.push(start(folder.into(), limiter));
    Ok(())
}

fn config_text(config: Option<&str>) -> Result<String, String> {
    config.map_or_else(
        || local_config_text(&|k| std::env::var(k).ok()),
        |text| Ok(text.to_owned()),
    )
}

/// Tells the owner that the register command `seq` was refused, with the folder named by its last name only.
fn tell_refused(core: &mut Core, seq: u64, folder: &str, error: &str) {
    let path = Path::new(folder);
    let name = path.file_name().map(|name| name.to_string_lossy().into_owned());
    let name = name.unwrap_or_else(|| "the folder".to_owned());
    // The reason may hold the path as given or as resolved.
    let resolved = std::fs::canonicalize(path).map(|own| own.display().to_string());
    let reason = [resolved.unwrap_or_default(), folder.to_owned()]
        .iter()
        .filter(|full| !full.is_empty())
        .fold(error.to_owned(), |reason, full| reason.replace(full, &name));
    let title = format!("cannot add {name}: {reason}");
    raise(core, &name, &format!("register/{seq}"), &title, &name);
}

/// Does the `register_project` and `connect_device` commands recorded after `handled`; a failure is printed,
/// and a refused registration is told to the owner.
/// Without `config` a connection reads the local config of this machine. The test run of an existing project
/// stays in `running` and is recorded by the first call after it ended: the caller holds the core.
pub(crate) fn apply_requests(core: &mut Core, handled: &mut u64, config: Option<&str>, running: &mut Vec<Started>) {
    record_ended(core, running);
    let asked: Vec<(u64, String, Value)> = core
        .events_after(*handled)
        .iter()
        .map(Recorded::event)
        .filter(|e| e.kind == "owner_command")
        .filter_map(|e| {
            let data = e.data.as_ref()?;
            Some((e.seq, data["command"].as_str()?.to_owned(), data["args"].clone()))
        })
        .collect();
    for (seq, command, args) in asked {
        *handled = seq;
        let folder = args["folder"].as_str().unwrap_or_default();
        let done = match command.as_str() {
            "register_project" => serde_json::from_value(args["kind"].clone())
                .map_err(|e| e.to_string())
                .and_then(|kind| {
                    let card = register_in(core, Path::new(folder), kind)?;
                    if kind == ProjectKind::Existing {
                        start_known_red(folder, config, running)?;
                    }
                    Ok(card)
                }),
            "connect_device" => config_text(config).and_then(|text| {
                let id = args["id"].as_str().unwrap_or_default();
                connect_in(core, &text, id, Path::new(folder))
            }),
            _ => continue,
        };
        if let Err(error) = done {
            eprintln!("kapel serve: {command} {folder}: {error}");
            if command == "register_project" {
                tell_refused(core, seq, folder, &error);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::remoteclone::core_git;
    use crate::seedfolder::AS_KAPEL;
    use crate::testdir::TestDir;
    use kapel_env::change::Actor;
    use kapel_model::Role;
    use kapel_system::record::Author;
    use kapel_wire::systemword::{Asked, create_system};

    #[test]
    fn the_default_package_is_valid() -> Result<(), String> {
        let package = default_package()?;
        assert_eq!(package.validate(), Ok(()));
        assert_eq!((package.version, package.docs.len()), (Version(2), 0));
        Ok(())
    }

    #[test]
    fn the_sec_rules_are_security_and_the_other_general_rules_quality() -> Result<(), String> {
        let general = kapel_env::generalrules::general_code_rules().map_err(|e| format!("{e:?}"))?;
        let elements = default_package()?.elements;
        let class_of = |id: &str| elements.iter().find(|e| e.id == id).map(|e| e.class);
        assert_eq!(class_of("sec-secrets"), Some(Class::Security));
        for rule in general.rules() {
            let want = if rule.id.starts_with("sec-") {
                Class::Security
            } else {
                Class::Quality
            };
            assert_eq!(class_of(&rule.id), Some(want), "{}", rule.id);
        }
        assert_eq!(default_package()?.validate(), Ok(()));
        Ok(())
    }

    #[test]
    fn the_rules_are_the_general_rules_and_the_others_settings_checks_and_norms() -> Result<(), String> {
        let general = kapel_env::generalrules::general_code_rules().map_err(|e| format!("{e:?}"))?;
        let elements = default_package()?.elements;
        let rules = elements.iter().filter(|e| e.kind == ElementKind::Rule);
        let own = crate::defaultsystem::elements()
            .iter()
            .filter(|e| e.kind == ElementKind::Rule)
            .count();
        assert_eq!(rules.count(), general.rules().len() + own);
        let mut others = elements.iter().filter(|e| e.kind != ElementKind::Rule);
        assert!(others.clone().count() > 0);
        assert!(others.all(|e| matches!(
            e.kind,
            ElementKind::Setting | ElementKind::Check | ElementKind::Norm | ElementKind::Data | ElementKind::Signs
        )));
        Ok(())
    }

    #[test]
    fn the_registered_project_card_holds_the_settings() -> Result<(), String> {
        let who: Who = serde_json::from_value(serde_json::json!({"role": "owner"})).map_err(|e| e.to_string())?;
        let registration = register_event(&[], "demo", ProjectKind::New, who)?
            .ok_or("registered twice")?
            .0;
        assert_eq!(registration.card.package, Version(2));
        assert!(
            registration
                .package
                .elements
                .iter()
                .any(|e| e.id == "req_characteristics")
        );
        Ok(())
    }

    #[test]
    fn a_blank_name_is_refused_in_words() {
        let refused = register_event(&[], " ", ProjectKind::New, owner()).map(|_| ());
        let words = "the registration of  : the name of the project is blank";
        assert_eq!(refused, Err(words.into()));
    }

    fn owner() -> Who {
        Who {
            role: Role::Owner,
            session: None,
            env: None,
            model: None,
        }
    }

    /// A journal with the default system and the registered project "demo".
    fn registered(dir: &TestDir) -> Result<Core, Box<dyn std::error::Error>> {
        let mut core = Core::open(&dir.join("j.jsonl"))?;
        crate::firststart::prepare(&mut core)?;
        let registered = register_event(core.events_after(0), "demo", ProjectKind::New, owner())?;
        core.record(registered.ok_or("registered twice")?.1)?;
        Ok(core)
    }

    #[test]
    fn a_project_without_a_system_gets_the_default_one_once() -> Result<(), Box<dyn std::error::Error>> {
        let dir = TestDir::new("kapel-wire-register", "default")?;
        let mut core = registered(&dir)?;
        assert_eq!(current_system("demo", core.events_after(0)), None);
        record_default_system(&mut core, "demo", owner())?;
        assert_eq!(
            current_system("demo", core.events_after(0)).as_deref(),
            Some(DEFAULT_SYSTEM)
        );
        let count = core.events_after(0).len();
        record_default_system(&mut core, "demo", owner())?;
        assert_eq!(core.events_after(0).len(), count);
        Ok(())
    }

    #[test]
    fn a_project_on_another_system_keeps_it() -> Result<(), Box<dyn std::error::Error>> {
        let dir = TestDir::new("kapel-wire-register", "other")?;
        let mut core = registered(&dir)?;
        let store = systems_from_journal(core.events_after(0)).map_err(|e| format!("{e:?}"))?;
        let mut system = store.get(DEFAULT_SYSTEM).ok_or("no default system")?.system().clone();
        system.name = "web".into();
        let author = Author::new(Who {
            role: Role::Center,
            session: Some("s1".into()),
            ..owner()
        })
        .map_err(|e| format!("{e:?}"))?;
        let asked = Asked {
            project: "demo",
            actor: &Actor::Center,
            author: &author,
        };
        create_system(&mut core, asked, system).map_err(|e| format!("{e:?}"))?;
        switch_project_system(&mut core, "demo", owner(), "web").map_err(|e| format!("{e:?}"))?;
        record_default_system(&mut core, "demo", owner())?;
        assert_eq!(current_system("demo", core.events_after(0)).as_deref(), Some("web"));
        Ok(())
    }

    fn kinds(core: &Core, kind: &str) -> usize {
        core.events_after(0).iter().filter(|r| r.event().kind == kind).count()
    }

    #[test]
    fn register_in_records_the_project_once_with_its_folder() -> Result<(), Box<dyn std::error::Error>> {
        let project = crate::wire_steps::tests::Dir::new("register-in")?;
        let dir = TestDir::new("kapel-wire-register", "in")?;
        let mut core = Core::open(&dir.join("j.jsonl"))?;
        crate::firststart::prepare(&mut core)?;
        register_in(&mut core, &project.0, ProjectKind::New)?;
        assert_eq!(kinds(&core, "project_registered"), 1);
        assert_eq!(kinds(&core, "project_created"), 0);
        let folders = crate::journaled::journaled_folders(core.events_after(0), &[], &dir.join("data"));
        assert_eq!(folders, [("demo".to_string(), project.0.canonicalize()?, None)]);
        assert_eq!(
            register_in(&mut core, &project.0, ProjectKind::New),
            Err("demo is already registered".into())
        );
        Ok(())
    }

    #[test]
    fn register_in_adopts_an_ordinary_repository() -> Result<(), Box<dyn std::error::Error>> {
        let project = TestDir::new("kapel-wire-register", "ordinary")?;
        core_git(&project, &["init", "-q", "-b", "main"])?;
        let commit = ["commit", "-q", "--allow-empty", "-m", "x"];
        core_git(&project, &[&AS_KAPEL[..], &commit].concat())?;
        let dir = TestDir::new("kapel-wire-register", "adopt")?;
        let mut core = Core::open(&dir.join("j.jsonl"))?;
        crate::firststart::prepare(&mut core)?;
        register_in(&mut core, &project, ProjectKind::Existing)?;
        assert_eq!(kinds(&core, "project_registered"), 1);
        assert!(project.join(".kapel/project.toml").is_file());
        let mut events = core.events_after(0).iter().map(Recorded::event);
        let created = events.find(|e| e.kind == "project_created").ok_or("not created")?;
        assert_eq!(created.who.role, Role::Owner);
        let folder = project.canonicalize()?;
        let name = folder.file_name().and_then(|n| n.to_str()).ok_or("no name")?;
        assert_eq!(created.project, name);
        let want = json!({"name": name, "connection": "", "device": "local", "folder": folder.display().to_string(),
            "extra_connections": [], "extra_devices": [], "system": DEFAULT_SYSTEM, "idea": "", "from": "command"});
        assert_eq!(created.data, Some(want));
        Ok(())
    }

    #[test]
    fn an_existing_kapel_project_records_no_creation() -> Result<(), Box<dyn std::error::Error>> {
        let project = crate::wire_steps::tests::Dir::new("register-existing")?;
        let dir = TestDir::new("kapel-wire-register", "existing")?;
        let mut core = Core::open(&dir.join("j.jsonl"))?;
        crate::firststart::prepare(&mut core)?;
        register_in(&mut core, &project.0, ProjectKind::Existing)?;
        assert_eq!(kinds(&core, "project_registered"), 1);
        assert_eq!(kinds(&core, "project_created"), 0);
        Ok(())
    }

    #[test]
    fn a_second_folder_of_a_registered_name_is_left_untouched() -> Result<(), Box<dyn std::error::Error>> {
        let dir = TestDir::new("kapel-wire-register", "same-name")?;
        let mut core = Core::open(&dir.join("j.jsonl"))?;
        crate::firststart::prepare(&mut core)?;
        let folders = [dir.join("a/same"), dir.join("b/same")];
        for folder in &folders {
            std::fs::create_dir_all(folder)?;
            core_git(folder, &["init", "-q", "-b", "main"])?;
            let commit = ["commit", "-q", "--allow-empty", "-m", "x"];
            core_git(folder, &[&AS_KAPEL[..], &commit].concat())?;
        }
        let [first, second] = folders;
        register_in(&mut core, &first, ProjectKind::Existing)?;
        let before = core_git(&second, &["rev-parse", "HEAD"])?;
        assert_eq!(
            register_in(&mut core, &second, ProjectKind::Existing),
            Err("a project of this name is already registered".into())
        );
        assert_eq!(core_git(&second, &["rev-parse", "HEAD"])?, before);
        assert!(!second.join(".kapel").exists());
        Ok(())
    }

    #[test]
    fn apply_requests_applies_a_queued_register_project_once() -> Result<(), Box<dyn std::error::Error>> {
        let project = crate::wire_steps::tests::Dir::new("apply-requests")?;
        let dir = TestDir::new("kapel-wire-register", "apply")?;
        let mut core = Core::open(&dir.join("j.jsonl"))?;
        crate::firststart::prepare(&mut core)?;
        let args = json!({"folder": project.0, "kind": ProjectKind::New});
        core.record_owner_command("register_project", &args)?;
        let mut handled = 0;
        let mut running = Vec::new();
        apply_requests(&mut core, &mut handled, None, &mut running);
        apply_requests(&mut core, &mut handled, None, &mut running);
        assert_eq!(kinds(&core, "project_registered"), 1);
        Ok(())
    }

    #[test]
    fn a_refused_register_command_leaves_one_open_item() -> Result<(), Box<dyn std::error::Error>> {
        let dir = TestDir::new("kapel-wire-register", "refused")?;
        let mut core = Core::open(&dir.join("j.jsonl"))?;
        let args = json!({"folder": dir.join("absent"), "kind": ProjectKind::New});
        let seq = core.record_owner_command("register_project", &args)?.event().seq;
        let mut running = Vec::new();
        for _ in 0..2 {
            apply_requests(&mut core, &mut 0, None, &mut running);
        }
        let waiting = kapel_wire::inbox::waiting_from_events(core.events_after(0));
        assert_eq!(waiting.len(), 1);
        assert_eq!(waiting[0].id, format!("register/{seq}"));
        assert_eq!(waiting[0].project, "absent");
        let title = &waiting[0].title;
        assert!(
            title.starts_with("cannot add absent: project folder absent: "),
            "{title}"
        );
        Ok(())
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn the_known_red_is_recorded_by_a_tick_after_the_test_run_ended() -> Result<(), Box<dyn std::error::Error>> {
        let project = crate::wire_steps::tests::Dir::new("apply-known-red")?;
        let tests = "sleep 3; echo 'test-outcome: a | fail'; exit 1";
        crate::wire_skeleton::tests::commit_skeleton(&project.0, ["true", "true", tests])?;
        let dir = TestDir::new("kapel-wire-register", "known-red")?;
        let mut core = Core::open(&dir.join("j.jsonl"))?;
        let args = json!({"folder": project.0, "kind": ProjectKind::Existing});
        core.record_owner_command("register_project", &args)?;
        let (mut handled, mut running) = (0, Vec::new());
        apply_requests(&mut core, &mut handled, Some(""), &mut running);
        assert_eq!((running.len(), kinds(&core, "known_red_recorded")), (1, 0));
        let deadline = std::time::Instant::now() + Duration::from_secs(60);
        while !running.is_empty() && std::time::Instant::now() < deadline {
            std::thread::sleep(Duration::from_millis(50));
            apply_requests(&mut core, &mut handled, Some(""), &mut running);
        }
        assert_eq!(kinds(&core, "known_red_recorded"), 1);
        assert_eq!(kinds(&core, "plan_change"), 1);
        Ok(())
    }
}
