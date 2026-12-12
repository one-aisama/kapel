//! The launch of a center session on this device (R-014, R-091, R-005, R-016).

use crate::claudeargs::claude_flags;
use crate::connectionstart::apply_choice;
use crate::host::{Host, Launching, Tag};
use crate::localos::local_os;
use crate::sessionnumbers::next_name;
use crate::sessiontask::Pin;
use crate::unitdirs;
use kapel_device::Os;
use kapel_gate::reviewtask::ParentText;
use kapel_journal::Recorded;
use kapel_metrics::Settings;
use kapel_model::Role;
use kapel_plan::PlanFile;
use kapel_project::localproject::LocalProject;
use kapel_project::projectsystem::current_system;
use kapel_sessions::hardguard::{Launch, ReadGuard};
use kapel_sessions::rolemodel::ModelRole;
use kapel_sessions::start::Started;
use kapel_sessions::workerinput::WorkerInput;
use kapel_sessions::{CodeTools, NewSession, Notes, Permissions, SessionRecord, StartItem, SystemRef, WorkerRequest};
use kapel_sessions::{PermRule, PlanTools, SessionBrief, SessionExtras, brief_of, gift_args};
use kapel_sessions::{center_rules, guard_main, start_center};
use kapel_wire::centercase::{Case, CaseKind};
use kapel_wire::centerfacts::{NO_SHELL, case_prompt};
use kapel_wire::centerplan::with_cuts;
use kapel_wire::rolemodel::system_role_models;
use kapel_wire::systemgift::{started_version, system_gift};
use kapel_wire::unitclone::create_unit_folder;
use std::path::{Path, PathBuf};
use std::sync::Arc;

/// What the launch of a center works with; `repo` and `units` are absolute.
pub struct CenterParts {
    pub repo: PathBuf,
    pub units: PathBuf,
    pub project: LocalProject,
    pub plan: PlanFile,
    pub requirements: String,
    pub claude: String,
    pub host: Arc<Host>,
    pub pin: Option<Pin>,
}

/// Starts a fresh center session about `case` on `connection`, in the folder of its unit when there is one,
/// else (always for an uncomposed case) in its own; `extra` follows the prompt of the case.
pub fn launch_center(
    parts: &CenterParts,
    events: &[Recorded],
    case: &Case,
    connection: Option<String>,
    extra: Option<&str>,
) -> Result<SessionRecord, String> {
    let uncomposed = case.kind == CaseKind::Uncomposed;
    let prompt = |shown: &str| {
        let shown = if uncomposed {
            main_clone(parts, shown)
        } else {
            shown.to_string()
        };
        let parents = if uncomposed {
            item_parents(parts, events, &case.unit)
        } else {
            unitdirs::parent_texts(
                &parts.plan,
                &parts.requirements,
                &unitdirs::rule_texts(&parts.repo, &parts.project),
                &kapel_wire::viewchange::journal_parents(events, &parts.project.name),
                &case.unit,
            )
        };
        let mut prompt = case_prompt(events, &parts.project.name, &parts.plan, case, &parents, &shown);
        if let Some(extra) = extra {
            prompt = format!("{prompt}\n{extra}");
        }
        if let Some(line) = lacking_line(parts, &case.unit) {
            prompt = format!("{prompt}\n{line}");
        }
        if let Some(line) = gate_commands_line(&parts.project) {
            prompt = format!("{prompt}\n{line}");
        }
        prompt
    };
    launch_prompted(parts, events, (case.seq, &case.unit), uncomposed, connection, prompt)
}

/// The line that names the gate commands of the project, so a check the center composes uses only its tools; none
/// when the project has no gate steps.
fn gate_commands_line(project: &LocalProject) -> Option<String> {
    if project.gate.is_empty() {
        return None;
    }
    let steps: Vec<String> = project.gate.iter().map(|s| format!("{}: {}", s.name, s.run)).collect();
    Some(format!(
        "The project's own gate commands (a check you compose runs through the same test runner; use no tool the project does not have): {}",
        steps.join("; ")
    ))
}

/// The line that tells the center what the branch of `unit` holds that main lacks; none without own commits,
/// without a branch or when git fails.
fn lacking_line(parts: &CenterParts, unit: &str) -> Option<String> {
    let git = |args: &[&str]| {
        let output = std::process::Command::new("git")
            .arg("-C")
            .arg(&parts.repo)
            .args(args)
            .output();
        let output = output.ok().filter(|output| output.status.success())?;
        String::from_utf8(output.stdout).ok()
    };
    let branch = format!("unit/{unit}");
    let tip = unitdirs::main_tip(&parts.repo, &parts.project.main_branch)?;
    let count: u32 = git(&["rev-list", "--count", &format!("{tip}..{branch}")])?
        .trim()
        .parse()
        .ok()?;
    if count == 0 {
        return None;
    }
    let added = git(&["diff", "--name-only", "--diff-filter=A", &tip, &branch])?;
    let mut files: Vec<&str> = added.lines().collect();
    files.sort_unstable();
    let more = if files.len() > 20 { ", ..." } else { "" };
    files.truncate(20);
    let files = files.join(", ");
    Some(format!(
        "Unit {unit} has {count} commits not on main; main lacks: {files}{more}. A cut or a withdraw drops them."
    ))
}

/// Fills the own folder `shown` of the center of an uncomposed case with a clone of the tip of main; returns the
/// folder where the center reads the code: the clone, or the main folder when it cannot be made.
fn main_clone(parts: &CenterParts, shown: &str) -> String {
    let folder = Path::new(shown);
    let name = folder.file_name().map(|name| name.to_string_lossy().into_owned());
    let tip = unitdirs::main_tip(&parts.repo, &parts.project.main_branch);
    let made = name
        .zip(tip)
        .ok_or(())
        .and_then(|(name, tip)| create_unit_folder(&parts.repo, folder, &name, &tip).map_err(drop));
    let shown = if made.is_ok() { folder } else { &parts.repo };
    shown.to_string_lossy().into_owned()
}

/// Starts a fresh center session whose lines carry `unit` and whose number is built on `seq`, in the folder of
/// that unit unless `own_folder` or there is none; `prompt` gets the folder.
pub(crate) fn launch_prompted(
    parts: &CenterParts,
    events: &[Recorded],
    (seq, unit): (u64, &str),
    own_folder: bool,
    connection: Option<String>,
    prompt: impl FnOnce(&str) -> String,
) -> Result<SessionRecord, String> {
    let number = next_name(&format!("center-{seq}"), events);
    let own = own_folder || !parts.units.join(unit).is_dir();
    let name = if own { number.clone() } else { unit.to_string() };
    let shown = parts.units.join(&name).to_string_lossy().into_owned();
    let prompt = prompt(&shown);
    launch_session(parts, events, number, &name, unit, prompt, connection)
}

/// Starts a fresh center session `number` about `unit` with `prompt` on `connection`, in the folder `name`
/// of the units, which is made if absent.
pub(crate) fn launch_session(
    parts: &CenterParts,
    events: &[Recorded],
    number: String,
    name: &str,
    unit: &str,
    prompt: String,
    connection: Option<String>,
) -> Result<SessionRecord, String> {
    let folder = parts.units.join(name);
    std::fs::create_dir_all(&folder).map_err(|e| format!("cannot make {}: {e}", folder.display()))?;
    let request = center_request(parts, events, number, &folder)?;
    host_center(parts, events, request, unit, prompt, connection)
}

/// Starts the session `number` of a research under the center `main` in its own folder under the units, with
/// no unit (R-016).
pub fn launch_research(
    parts: &CenterParts,
    events: &[Recorded],
    number: String,
    main: String,
    prompt: String,
) -> Result<SessionRecord, String> {
    let folder = parts.units.join(&number);
    std::fs::create_dir_all(&folder).map_err(|e| format!("cannot make {}: {e}", folder.display()))?;
    let mut request = center_request(parts, events, number, &folder)?;
    request.session.started_by = Some(main);
    let prompt = format!("{prompt}\n\n{NO_SHELL}");
    host_center(parts, events, request, "", prompt, None)
}

/// What a center session `number` in `folder` asks for: the center role's model of its system, or the executor's.
fn center_request(
    parts: &CenterParts,
    events: &[Recorded],
    number: String,
    folder: &Path,
) -> Result<WorkerRequest, String> {
    let project = &parts.project;
    let setting = project.roles.center.as_ref().unwrap_or(&project.roles.executor);
    let system = current_system(&project.name, events).unwrap_or_else(|| project.name.clone());
    let models = system_role_models(events, &system);
    let version = started_version(events, &system)?.unwrap_or_else(|| project.env_version.clone());
    let model = models.get(ModelRole::Center).unwrap_or(&setting.model).to_string();
    Ok(WorkerRequest {
        session: NewSession {
            device: "local".into(),
            folder: folder.to_string_lossy().into_owned(),
            role: Role::Center,
            model,
            effort: setting.effort,
            permissions: Permissions::Default,
            started_by: None,
        },
        system: SystemRef {
            name: system,
            package_version: version,
        },
        number,
        inputs: vec![WorkerInput::Task],
        items: vec![StartItem::Rules],
    })
}

/// Starts the session of `request` on `unit` and launches it on the host.
fn host_center(
    parts: &CenterParts,
    events: &[Recorded],
    mut request: WorkerRequest,
    unit: &str,
    prompt: String,
    connection: Option<String>,
) -> Result<SessionRecord, String> {
    let project = &parts.project;
    apply_choice(events, connection.as_deref(), &mut request.session);
    let folder = PathBuf::from(&request.session.folder);
    let mut started =
        start_center(request, &project.name, unit, prompt).map_err(|refused| refused.error.to_string())?;
    started.record.connection = connection;
    let plan = brief_of(&parts.plan, None);
    let code = code_root(&folder, &parts.repo);
    let (launch, notes) = launch_gifted(
        &started,
        &project.name,
        events,
        local_os(),
        center_rules(),
        plan,
        Some((&folder, &code)),
    )?;
    let record = started.record;
    parts.host.launch(Launching {
        folder: Some(folder),
        tag: Tag {
            record: record.clone(),
            unit: unit.into(),
        },
        program: parts.claude.clone(),
        args: claude_flags(&record, launch.args),
        hooks: launch.hooks,
        rule: guard_main(project.main_branch.clone(), launch.rule),
        prompt: started.prompt,
        pin: parts.pin.clone(),
        notes,
    })?;
    Ok(record)
}

/// The launch of a center, creation or owner session on a device of `os` under `rules`: it gets the gift of its system for its role and the
/// plan tool over `plan`, and with a `folder` of this device the code tools and the read guard (R-005, R-093).
#[allow(clippy::too_many_arguments, reason = "the facts of one launch")]
pub(crate) fn gifted_launch(
    started: &Started,
    project: &str,
    events: &[Recorded],
    os: Os,
    rules: Vec<PermRule>,
    plan: String,
    folder: Option<&Path>,
) -> Result<(Launch, Notes), String> {
    let both = folder.map(|folder| (folder, folder));
    launch_gifted(started, project, events, os, rules, plan, both)
}

/// Where the code tools of a session in `folder` read: the folder of a unit worktree (it has a `.git` entry), else
/// the main checkout `repo`.
pub(crate) fn code_root(folder: &Path, repo: &Path) -> PathBuf {
    let root = if folder.join(".git").exists() { folder } else { repo };
    root.to_path_buf()
}

/// [`gifted_launch`] whose code tools read the second of `folders` and whose read guard keeps the first.
#[allow(clippy::too_many_arguments, reason = "the facts of one launch")]
fn launch_gifted(
    started: &Started,
    project: &str,
    events: &[Recorded],
    os: Os,
    rules: Vec<PermRule>,
    plan: String,
    folders: Option<(&Path, &Path)>,
) -> Result<(Launch, Notes), String> {
    let gift = system_gift(events, project, &started.record.system.name, started.record.role)?;
    let notes = Notes::default();
    let brief = SessionBrief {
        unit: None,
        plan: plan.clone(),
        task: String::new(),
        notes: notes.clone(),
    };
    let mut extras = SessionExtras {
        tools: vec![Box::new(PlanTools(brief))],
        notes: notes.clone(),
        read: None,
    };
    if let Some((folder, code)) = folders {
        let root = code.to_path_buf();
        extras.tools.push(Box::new(CodeTools { root }));
        extras.read = Settings::default_of("read_limit_lines").map(|lines| ReadGuard {
            limit_lines: usize::try_from(lines).unwrap_or(usize::MAX),
            folder: folder.to_path_buf(),
            counter: None,
        });
    }
    let launch = started.launch_with(os, rules, extras);
    let mut launch = launch.map_err(|e| e.to_string())?;
    launch.args = gift_args(&gift, &plan, launch.args).map_err(|e| e.to_string())?;
    Ok((launch, notes))
}

/// The texts of the parents of an item without units, resolved like those of a composed unit; a gap item is only in
/// the journal.
fn item_parents(parts: &CenterParts, events: &[Recorded], item: &str) -> Vec<ParentText> {
    let view = with_cuts(&parts.plan, events, &parts.project.name);
    let rules = unitdirs::rule_texts(&parts.repo, &parts.project);
    let journal = kapel_wire::viewchange::journal_parents(events, &parts.project.name);
    let others: Vec<(String, String)> = view
        .items
        .iter()
        .filter(|other| other.id != item)
        .map(|other| (other.id.clone(), other.title.clone()))
        .collect();
    let found = view.items.iter().filter(|entry| entry.id == item);
    let ids = found.flat_map(|entry| &entry.parent);
    ids.map(|id| unitdirs::parent_text(id, &others, &parts.requirements, &rules, &journal))
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::standin::install;
    use kapel_env::package::{Package, Version};
    use kapel_project::card::{ProjectCard, ProjectKind, Registration};
    use kapel_project::projectsystem::SWITCHED;
    use kapel_project::registry::registration_event;
    use kapel_sessions::Effort;
    use kapel_system::record::Author;
    use kapel_system::store::SystemStore;
    use std::time::{Duration, Instant};

    const PROJECT: &str = r#"
name = "demo"
plan = "plan.toml"
requirements = "requirements.md"
main_branch = "main"
units_folder = "units"
required_systems = ["linux"]
env_version = "3"
roles.executor = { model = "model-a", effort = "medium" }
roles.reviewer = { model = "model-b", effort = "high" }
"#;

    /// The upper limit of a wait for a stand-in; generous for a loaded machine.
    const LIMIT: Duration = Duration::from_secs(120);

    /// A temp folder that is removed when dropped, also when an assert fails.
    struct Dir(PathBuf);

    impl Drop for Dir {
        fn drop(&mut self) {
            drop(std::fs::remove_dir_all(&self.0));
        }
    }

    #[test]
    fn a_center_starts_in_the_unit_folder_with_its_role_or_the_executors() -> Result<(), Box<dyn std::error::Error>> {
        let dir = Dir(std::env::temp_dir().join(format!("kapel-centerlaunch-{}", std::process::id())));
        // A killed earlier run with the same process id may have left its answer files: they would end the waits at once.
        drop(std::fs::remove_dir_all(&dir.0));
        let folder = dir.0.join("units").join("U-1");
        std::fs::create_dir_all(&folder)?;
        let claude = install(&dir.0, "claude", "note-args\ndrain\n")?;
        let mut parts = CenterParts {
            repo: dir.0.join("repo"),
            units: dir.0.join("units"),
            project: kapel_project::localproject::parse_project(PROJECT)?,
            plan: kapel_plan::parse_plan("wave = 1").map_err(|e| format!("{e:?}"))?,
            requirements: String::new(),
            claude: claude.to_string_lossy().into_owned(),
            host: Arc::new(Host::new()?),
            pin: None,
        };
        let case = Case {
            unit: "U-1".into(),
            kind: CaseKind::Stuck,
            seq: 4,
        };
        let record = launch_center(&parts, &[], &case, None, None)?;
        assert_eq!((record.model.as_str(), record.role), ("model-a", Role::Center));
        let seen_file = PathBuf::from(format!("{}.seen", claude.display()));
        let deadline = Instant::now() + LIMIT;
        while !seen_file.exists() && Instant::now() < deadline {
            std::thread::sleep(Duration::from_millis(10));
        }
        std::fs::remove_file(&seen_file)?;
        let center = "model = \"model-c\"\neffort = \"low\"";
        let text = format!("{PROJECT}[roles.center]\n{center}\n");
        parts.project = kapel_project::localproject::parse_project(&text)?;
        let mut core = kapel_core::core::Core::open(&dir.0.join("journal.jsonl"))?;
        let rule = serde_json::json!({"id": "english", "description": "language", "location": "rules",
            "body": "write English", "roles": []});
        let system = serde_json::from_value(serde_json::json!({"name": "demo", "logic": "", "steps": [],
            "rules": [rule], "utilities": [], "hooks": [], "watchers": [], "counters": [],
            "plan_template": "template", "package": {"version": 1, "elements": [], "docs": []}}))?;
        let who = serde_json::from_value(serde_json::json!({"role": "center", "session": "s1"}))?;
        let author = Author::new(who).map_err(|e| format!("{e:?}"))?;
        let made = SystemStore::default().create(system, &author);
        let event = made.map_err(|e| format!("{e:?}"))?;
        let seq = core.next_seq()?;
        core.append(event.into_event(seq, "kapel"))?;
        let record = launch_center(&parts, core.events_after(0), &case, None, None)?;
        assert!(record.number.starts_with("center-4"), "{}", record.number);
        assert_eq!(record.role, Role::Center);
        let deadline = Instant::now() + LIMIT;
        while !seen_file.exists() && Instant::now() < deadline {
            std::thread::sleep(Duration::from_millis(10));
        }
        let seen = std::fs::read_to_string(&seen_file)?;
        let lines: Vec<&str> = seen.lines().collect();
        assert_eq!(lines.first().map(PathBuf::from), Some(folder));
        assert!(lines.windows(2).any(|pair| pair == ["--model", "model-c"]), "{seen}");
        let appended = seen.split_once("--append-system-prompt\n").ok_or("no system prompt")?.1;
        let (appended, _) = appended.split_once("\n--mcp-config\n").ok_or("no tool server")?;
        assert!(appended.contains("### english: language\nwrite English"), "{seen}");
        Ok(())
    }

    #[test]
    fn a_center_of_a_connection_gets_its_chosen_model_and_effort() -> Result<(), Box<dyn std::error::Error>> {
        let dir = Dir(std::env::temp_dir().join(format!("kapel-centerchoice-{}", std::process::id())));
        drop(std::fs::remove_dir_all(&dir.0));
        std::fs::create_dir_all(&dir.0)?;
        let claude = install(&dir.0, "claude", "drain\n")?;
        let parts = CenterParts {
            repo: dir.0.join("repo"),
            units: dir.0.join("units"),
            project: kapel_project::localproject::parse_project(PROJECT)?,
            plan: kapel_plan::parse_plan("wave = 1").map_err(|e| format!("{e:?}"))?,
            requirements: String::new(),
            claude: claude.to_string_lossy().into_owned(),
            host: Arc::new(Host::new()?),
            pin: None,
        };
        let case = Case {
            unit: "U-1".into(),
            kind: CaseKind::Stuck,
            seq: 4,
        };
        let mut core = kapel_core::core::Core::open(&dir.0.join("journal.jsonl"))?;
        kapel_wire::connectionchoice::set_connection_choice(&mut core, "claude_code", Some("model-x"), Some("max"))?;
        let events = core.events_after(0);
        let chosen = launch_center(&parts, events, &case, Some("claude_code".into()), None)?;
        assert_eq!((chosen.model.as_str(), chosen.effort), ("model-x", Effort::Max));
        let other = launch_center(&parts, events, &case, None, None)?;
        assert_eq!((other.model.as_str(), other.effort), ("model-a", Effort::Medium));
        Ok(())
    }

    #[test]
    fn a_center_starts_under_the_switched_system_and_its_center_model() -> Result<(), Box<dyn std::error::Error>> {
        let dir = Dir(std::env::temp_dir().join(format!("kapel-centersystem-{}", std::process::id())));
        // A killed earlier run with the same process id may have left its answer file: it would end the wait at once.
        drop(std::fs::remove_dir_all(&dir.0));
        std::fs::create_dir_all(&dir.0)?;
        let answer_file = dir.0.join("claude.answer");
        // After both lines of the start, `initialize` and the first prompt, it asks to write and keeps the answer.
        // No other test launches on seq 9041, so the session is `center-9041` and the path lies in its own folder.
        let target = dir.0.join("units").join("center-9041").join("a.rs");
        let write = serde_json::json!({"type": "control_request", "request_id": "w", "request": {
            "subtype": "can_use_tool", "tool_name": "Write",
            "input": {"file_path": target}}});
        let script = format!(
            "read\nread\nprint\t{write}\nread-note\tbehavior\t{}\n",
            answer_file.display()
        );
        let claude = install(&dir.0, "claude", &script)?;
        let parts = CenterParts {
            repo: dir.0.join("repo"),
            units: dir.0.join("units"),
            project: kapel_project::localproject::parse_project(PROJECT)?,
            plan: kapel_plan::parse_plan("wave = 1").map_err(|e| format!("{e:?}"))?,
            requirements: String::new(),
            claude: claude.to_string_lossy().into_owned(),
            host: Arc::new(Host::new()?),
            pin: None,
        };
        let case = Case {
            unit: "U-1".into(),
            kind: CaseKind::Stuck,
            seq: 9041,
        };
        let record = launch_center(&parts, &[], &case, None, None)?;
        assert_eq!(record.number, "center-9041");
        assert_eq!(
            (record.system.name.as_str(), record.model.as_str()),
            ("demo", "model-a")
        );
        assert_eq!(record.system.package_version, "3");
        let deadline = Instant::now() + LIMIT;
        // The answer is whole once its line end is written.
        while !std::fs::read_to_string(&answer_file).is_ok_and(|text| text.ends_with('\n')) && Instant::now() < deadline
        {
            std::thread::sleep(Duration::from_millis(10));
        }
        let answer = std::fs::read_to_string(&answer_file)?;
        assert!(answer.contains(r#""behavior":"deny""#), "{answer}");
        // The refusal is about the center, not about the syntax of the path.
        assert!(!answer.contains("not absolute"), "{answer}");
        let card = ProjectCard {
            number: 1,
            name: "demo".into(),
            kind: ProjectKind::New,
            package: Version(1),
        };
        let package = Package {
            version: Version(1),
            elements: vec![],
            docs: vec![],
        };
        let owner = serde_json::from_value(serde_json::json!({"role": "owner"}))?;
        let registered = registration_event(&Registration { card, package }, owner)?;
        let mut core = kapel_core::core::Core::open(&dir.0.join("journal.jsonl"))?;
        core.record(registered.clone())?;
        let change = serde_json::json!({"system": "web", "role": "center", "became": "model-w",
            "who": "owner", "why": "w", "at_ms": 1});
        for (kind, data) in [
            (SWITCHED, serde_json::json!({"system": "web"})),
            ("role_model_changed", change),
        ] {
            let mut event = registered.clone();
            event.kind = kind.into();
            event.data = Some(data);
            core.record(event)?;
        }
        let system = serde_json::from_value(serde_json::json!({"name": "web", "logic": "", "steps": [],
            "rules": [], "utilities": [], "hooks": [], "watchers": [], "counters": [],
            "plan_template": "template", "package": {"version": 7, "elements": [], "docs": []}}))?;
        let who = serde_json::from_value(serde_json::json!({"role": "center", "session": "s1"}))?;
        let author = Author::new(who).map_err(|e| format!("{e:?}"))?;
        let made = SystemStore::default().create(system, &author);
        let event = made.map_err(|e| format!("{e:?}"))?;
        let seq = core.next_seq()?;
        core.append(event.into_event(seq, "kapel"))?;
        let record = launch_center(&parts, core.events_after(0), &case, None, None)?;
        assert_eq!((record.system.name.as_str(), record.model.as_str()), ("web", "model-w"));
        assert_eq!(record.system.package_version, "7");
        Ok(())
    }

    #[test]
    fn a_center_in_an_own_folder_reads_the_main_checkout_with_the_code_tools() -> Result<(), Box<dyn std::error::Error>>
    {
        let dir = Dir(std::env::temp_dir().join(format!("kapel-centercode-{}", std::process::id())));
        drop(std::fs::remove_dir_all(&dir.0));
        let (repo, folder) = (dir.0.join("repo"), dir.0.join("units").join("center-1"));
        std::fs::create_dir_all(repo.join("src"))?;
        std::fs::write(repo.join("src").join("a.py"), "print(1)\n")?;
        std::fs::create_dir_all(&folder)?;
        assert_eq!(code_root(&folder, &repo), repo);
        std::fs::write(folder.join(".git"), "gitdir: elsewhere\n")?;
        assert_eq!(code_root(&folder, &repo), folder);
        std::fs::remove_file(folder.join(".git"))?;
        std::fs::remove_dir_all(&folder)?;
        let answer_file = dir.0.join("claude.answer");
        let call = serde_json::json!({"type": "control_request", "request_id": "q", "request": {
            "subtype": "mcp_message", "server_name": kapel_sessions::TOOL_SERVER,
            "message": {"jsonrpc": "2.0", "id": 1, "method": "tools/call",
                "params": {"name": "code_map", "arguments": {}}}}});
        let script = format!("read\nread\nprint\t{call}\nread-note\tsrc\t{}\n", answer_file.display());
        let claude = install(&dir.0, "claude", &script)?;
        let parts = CenterParts {
            repo: repo.clone(),
            units: dir.0.join("units"),
            project: kapel_project::localproject::parse_project(PROJECT)?,
            plan: kapel_plan::parse_plan("wave = 1").map_err(|e| format!("{e:?}"))?,
            requirements: String::new(),
            claude: claude.to_string_lossy().into_owned(),
            host: Arc::new(Host::new()?),
            pin: None,
        };
        launch_session(&parts, &[], "center-1".into(), "center-1", "", String::new(), None)?;
        let deadline = Instant::now() + LIMIT;
        while !std::fs::read_to_string(&answer_file).is_ok_and(|text| text.ends_with('\n')) && Instant::now() < deadline
        {
            std::thread::sleep(Duration::from_millis(10));
        }
        let answer = std::fs::read_to_string(&answer_file)?;
        assert!(answer.contains("src/a.py"), "{answer}");
        Ok(())
    }

    #[test]
    fn a_research_starts_in_its_own_folder_under_its_main_with_no_unit() -> Result<(), Box<dyn std::error::Error>> {
        let dir = Dir(std::env::temp_dir().join(format!("kapel-centerresearch-{}", std::process::id())));
        std::fs::create_dir_all(&dir.0)?;
        let claude = install(&dir.0, "claude", "drain\n")?;
        let parts = CenterParts {
            repo: dir.0.join("repo"),
            units: dir.0.join("units"),
            project: kapel_project::localproject::parse_project(PROJECT)?,
            plan: kapel_plan::parse_plan("wave = 1").map_err(|e| format!("{e:?}"))?,
            requirements: String::new(),
            claude: claude.to_string_lossy().into_owned(),
            host: Arc::new(Host::new()?),
            pin: None,
        };
        let record = launch_research(&parts, &[], "research-1".into(), "center-1".into(), "look".into())?;
        assert_eq!(record.started_by.as_deref(), Some("center-1"));
        assert_eq!(record.role, Role::Center);
        assert!(parts.units.join("research-1").is_dir());
        Ok(())
    }

    #[test]
    fn a_research_prompt_says_it_has_no_shell() -> Result<(), Box<dyn std::error::Error>> {
        let dir = Dir(std::env::temp_dir().join(format!("kapel-researchshell-{}", std::process::id())));
        drop(std::fs::remove_dir_all(&dir.0));
        std::fs::create_dir_all(&dir.0)?;
        let seen_file = dir.0.join("prompt.seen");
        let script = format!("read\nread-note\tYou have no shell\t{}\n", seen_file.display());
        let claude = install(&dir.0, "claude", &script)?;
        let parts = CenterParts {
            repo: dir.0.join("repo"),
            units: dir.0.join("units"),
            project: kapel_project::localproject::parse_project(PROJECT)?,
            plan: kapel_plan::parse_plan("wave = 1").map_err(|e| format!("{e:?}"))?,
            requirements: String::new(),
            claude: claude.to_string_lossy().into_owned(),
            host: Arc::new(Host::new()?),
            pin: None,
        };
        launch_research(&parts, &[], "research-2".into(), "center-1".into(), "look".into())?;
        let deadline = Instant::now() + LIMIT;
        while !std::fs::read_to_string(&seen_file).is_ok_and(|text| text.ends_with('\n')) && Instant::now() < deadline {
            std::thread::sleep(Duration::from_millis(10));
        }
        let seen = std::fs::read_to_string(&seen_file)?;
        assert!(seen.contains(NO_SHELL), "{seen}");
        assert!(seen.find("look") < seen.find(NO_SHELL), "{seen}");
        Ok(())
    }

    #[test]
    fn the_folder_of_an_uncomposed_case_holds_the_tracked_files_of_main() -> Result<(), Box<dyn std::error::Error>> {
        let dir = Dir(std::env::temp_dir().join(format!("kapel-centerclone-{}", std::process::id())));
        drop(std::fs::remove_dir_all(&dir.0));
        let repo = dir.0.join("repo");
        std::fs::create_dir_all(&repo)?;
        std::fs::write(repo.join("a.txt"), "tracked\n")?;
        let git = |args: &[&str]| -> Result<(), Box<dyn std::error::Error>> {
            let mut git = std::process::Command::new("git");
            git.args(["-c", "user.name=t", "-c", "user.email=t@localhost"]);
            let out = git.arg("-C").arg(&repo).args(args).output()?;
            assert!(
                out.status.success(),
                "git {args:?}: {}",
                String::from_utf8_lossy(&out.stderr)
            );
            Ok(())
        };
        git(&["init", "-q", "-b", "main"])?;
        git(&["add", "."])?;
        git(&["commit", "-q", "--no-gpg-sign", "-m", "start"])?;
        let claude = install(&dir.0, "claude", "drain\n")?;
        let parts = CenterParts {
            repo,
            units: dir.0.join("units"),
            project: kapel_project::localproject::parse_project(PROJECT)?,
            plan: kapel_plan::parse_plan("wave = 1").map_err(|e| format!("{e:?}"))?,
            requirements: String::new(),
            claude: claude.to_string_lossy().into_owned(),
            host: Arc::new(Host::new()?),
            pin: None,
        };
        let case = Case {
            unit: String::new(),
            kind: CaseKind::Uncomposed,
            seq: 7,
        };
        // The folder name may carry a copy number: other tests in the process use the number 7 too.
        let record = launch_center(&parts, &[], &case, None, None)?;
        assert_eq!(
            std::fs::read_to_string(Path::new(&record.folder).join("a.txt"))?,
            "tracked\n"
        );
        Ok(())
    }

    #[test]
    fn the_center_of_a_unit_case_is_told_what_its_branch_holds_that_main_lacks()
    -> Result<(), Box<dyn std::error::Error>> {
        let dir = Dir(std::env::temp_dir().join(format!("kapel-centerlacks-{}", std::process::id())));
        drop(std::fs::remove_dir_all(&dir.0));
        let repo = dir.0.join("repo");
        std::fs::create_dir_all(&repo)?;
        std::fs::write(repo.join("a.txt"), "tracked\n")?;
        let git = |args: &[&str]| -> Result<(), Box<dyn std::error::Error>> {
            let mut git = std::process::Command::new("git");
            git.args(["-c", "user.name=t", "-c", "user.email=t@localhost"]);
            let out = git.arg("-C").arg(&repo).args(args).output()?;
            assert!(
                out.status.success(),
                "git {args:?}: {}",
                String::from_utf8_lossy(&out.stderr)
            );
            Ok(())
        };
        git(&["init", "-q", "-b", "main"])?;
        git(&["add", "."])?;
        git(&["commit", "-q", "--no-gpg-sign", "-m", "start"])?;
        git(&["branch", "unit/U-2"])?;
        git(&["checkout", "-q", "-b", "unit/U-1"])?;
        std::fs::write(repo.join("words.py"), "print(1)\n")?;
        git(&["add", "."])?;
        git(&["commit", "-q", "--no-gpg-sign", "-m", "words"])?;
        let seen_file = dir.0.join("line.seen");
        let script = format!("read\nread-note\tmain lacks\t{}\n", seen_file.display());
        let claude = install(&dir.0, "claude", &script)?;
        let parts = CenterParts {
            repo,
            units: dir.0.join("units"),
            project: kapel_project::localproject::parse_project(PROJECT)?,
            plan: kapel_plan::parse_plan("wave = 1").map_err(|e| format!("{e:?}"))?,
            requirements: String::new(),
            claude: claude.to_string_lossy().into_owned(),
            host: Arc::new(Host::new()?),
            pin: None,
        };
        let case = Case {
            unit: "U-1".into(),
            kind: CaseKind::Stuck,
            seq: 5,
        };
        launch_center(&parts, &[], &case, None, None)?;
        let deadline = Instant::now() + LIMIT;
        while !std::fs::read_to_string(&seen_file).is_ok_and(|text| text.ends_with('\n')) && Instant::now() < deadline {
            std::thread::sleep(Duration::from_millis(10));
        }
        let seen = std::fs::read_to_string(&seen_file)?;
        assert!(
            seen.contains("Unit U-1 has 1 commits not on main; main lacks: words.py."),
            "{seen}"
        );
        assert_eq!(lacking_line(&parts, "U-2"), None);
        Ok(())
    }

    #[test]
    fn the_case_prompt_names_the_gate_commands_of_the_project() -> Result<(), Box<dyn std::error::Error>> {
        let gated = format!(
            "{PROJECT}\n[[gate]]\nname = \"test\"\nrun = \"./run_tests.sh\"\ntimeout = 60\n\n[[gate]]\nname = \"lint\"\nrun = \"./lint.sh\"\ntimeout = 60\n"
        );
        let line = gate_commands_line(&kapel_project::localproject::parse_project(&gated)?);
        assert!(line.is_some_and(|l| l.contains("test: ./run_tests.sh; lint: ./lint.sh")));
        assert_eq!(
            gate_commands_line(&kapel_project::localproject::parse_project(PROJECT)?),
            None
        );
        Ok(())
    }

    #[test]
    fn an_uncomposed_item_shows_the_texts_of_own_requirement_and_rule_parents() -> Result<(), Box<dyn std::error::Error>>
    {
        let plan = "wave = 1\n[[item]]\nid = 'P-1'\ntitle = 't'\nparent = ['kapel:R-114', 'err-no-silent']\nwave = 1\n";
        let parts = CenterParts {
            repo: std::env::temp_dir(),
            units: std::env::temp_dir(),
            project: kapel_project::localproject::parse_project(PROJECT)?,
            plan: kapel_plan::parse_plan(plan).map_err(|e| format!("{e:?}"))?,
            requirements: String::new(),
            claude: String::new(),
            host: Arc::new(Host::new()?),
            pin: None,
        };
        let parents = item_parents(&parts, &[], "P-1");
        let ids: Vec<&str> = parents.iter().map(|parent| parent.id.as_str()).collect();
        assert_eq!(ids, ["kapel:R-114", "err-no-silent"]);
        let case = Case {
            unit: "P-1".into(),
            kind: CaseKind::Uncomposed,
            seq: 1,
        };
        let prompt = case_prompt(&[], "demo", &parts.plan, &case, &parents, "folder");
        assert!(parents.iter().all(|parent| prompt.contains(&parent.text)));
        Ok(())
    }
}
