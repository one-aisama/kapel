//! The environment package held on this device and the version check before work is given out.

use std::path::{Path, PathBuf};

use kapel_core::core::Core;
use kapel_env::class::{Class, ElementKind, Topic, create_element};
use kapel_env::devicecheck::{DeviceReport, EnvEvent, Gate, check_device, gate_event, tool_event};
use kapel_env::generalrules::general_code_rules;
use kapel_env::package::{InstallPlan, Package, Version, plan_install};
use kapel_journal::{Event, KAPEL_WIDE, Recorded, Who};
use kapel_model::Role;
use kapel_project::localproject::LocalProject;
use serde_json::{Value, json};

use crate::devcard::cards_from_events;
use crate::drive::EnvCheck;

const DEVICE: &str = "local";

fn file(units: &Path) -> PathBuf {
    units.join(".environment.json")
}

/// The package of a project: its `env_version` and one rule element per general code rule.
pub(crate) fn package(project: &LocalProject) -> Result<Package, String> {
    let version = project
        .env_version
        .parse::<u32>()
        .map_err(|e| format!("env_version: {e}"))?;
    let rules = general_code_rules().map_err(|e| format!("general code rules: {e:?}"))?;
    let elements = rules
        .rules()
        .iter()
        .map(|r| create_element(&r.id, ElementKind::Rule, Topic::Other, Some(Class::Quality), &r.text))
        .collect::<Result<_, _>>()
        .map_err(|e| format!("environment element: {e:?}"))?;
    Ok(Package {
        version: Version(version),
        elements,
        docs: Vec::new(),
    })
}

/// The installed package; a missing file is `None`, an unreadable or invalid one an error.
pub fn installed(units: &Path) -> Result<Option<Package>, String> {
    let path = file(units);
    if !path.exists() {
        return Ok(None);
    }
    let text = std::fs::read_to_string(&path).map_err(|e| format!("{}: {e}", path.display()))?;
    let package: Package = serde_json::from_str(&text).map_err(|e| format!("{}: {e}", path.display()))?;
    package.validate().map_err(|e| format!("{}: {e:?}", path.display()))?;
    Ok(Some(package))
}

/// Installs `target`; the file is written only when the plan changes something.
pub fn install(units: &Path, target: &Package) -> Result<InstallPlan, String> {
    let plan = plan_install(target, installed(units)?.as_ref()).map_err(|e| format!("install refused: {e:?}"))?;
    if plan.needs_owner_word() {
        return Err("install needs the owner's word".into());
    }
    if !plan.is_noop() {
        let text = serde_json::to_string_pretty(target).map_err(|e| e.to_string())?;
        std::fs::write(file(units), text).map_err(|e| e.to_string())?;
    }
    Ok(plan)
}

/// Whether the installed version is the expected one; a missing or broken install blocks.
pub fn check(units: &Path, expected: Version) -> Gate {
    let version = installed(units).ok().flatten().map(|p| p.version);
    let report = DeviceReport {
        device: DEVICE.into(),
        version,
    };
    check_device(expected, &report)
}

/// Installs the project's package when none is installed or the installed one is older, then checks.
pub fn ensure(units: &Path, project: &LocalProject) -> Result<Gate, String> {
    let target = package(project)?;
    match installed(units) {
        Ok(None) => {
            install(units, &target)?;
        }
        Ok(Some(old)) if old.version < target.version => {
            install(units, &target)?;
        }
        _ => {}
    }
    Ok(check(units, target.version))
}

/// The program event `unit_withheld` for a blocked gate.
pub fn blocked_event(gate: &Gate) -> Option<Event> {
    gate_event(gate, DEVICE).map(program_event)
}

/// The Kapel-wide program event of what the environment reports.
fn program_event(e: EnvEvent) -> Event {
    Event {
        seq: 0,
        kind: e.kind,
        project: KAPEL_WIDE.to_string(),
        who: Who {
            role: Role::Program,
            session: None,
            env: None,
            model: None,
        },
        unit: None,
        attempt: None,
        run: None,
        device: Some(e.device),
        commit: None,
        package_version: e.package_version,
        outcome: None,
        cause: None,
        data: Some(e.data),
    }
}

/// Adds `needs_owner` for an installed package that the drivers cannot repair: broken or newer (R-017).
pub(crate) fn mark_owner(event: &mut Event, broken: bool, found: Option<Version>, expected: Version) {
    let why = match found {
        _ if broken => "broken",
        Some(found) if found > expected => "newer",
        _ => return,
    };
    if let Some(data) = event.data.as_mut().and_then(|data| data.as_object_mut()) {
        data.insert("needs_owner".into(), why.into());
    }
}

/// Journals once the tools the project's `tool_missing` events name and this device's card lacks.
fn note_tools(core: &mut Core, project: &str, target: &Package) -> Result<(), String> {
    let Some(card) = cards_from_events(core.events_after(0), project)
        .into_iter()
        .find(|card| card.id.as_str() == DEVICE)
    else {
        return Ok(());
    };
    let events = core.events_after(0).iter().map(Recorded::event);
    let mut needed = Vec::new();
    for data in events
        .filter(|e| e.kind == "tool_missing" && e.project == project)
        .filter_map(|e| e.data.as_ref())
    {
        // A gate run records one `tool`, a device check a list of `tools`.
        let listed = data["tools"].as_array().into_iter().flatten();
        let tools = listed.chain(data.get("tool")).filter_map(Value::as_str);
        needed.extend(tools.map(str::to_owned));
    }
    let plan = plan_install(target, None).map_err(|e| format!("install refused: {e:?}"))?;
    let plan = plan.with_tools(&needed, &card.programs);
    let Some(found) = tool_event(DEVICE, &plan.tools) else {
        return Ok(());
    };
    let told = core.events_after(0).iter().map(Recorded::event).any(|e| {
        let same = e.data.as_ref().is_some_and(|data| data["tools"] == json!(plan.tools));
        e.kind == found.kind && e.project == project && e.device.as_deref() == Some(DEVICE) && same
    });
    if told {
        return Ok(());
    }
    let event = Event {
        project: project.to_string(),
        ..program_event(found)
    };
    core.record(event).map(|_| ()).map_err(|e| e.to_string())
}

/// The driver's check on this device: installs now, and again after a block so that a later turn passes.
pub(crate) fn driver_check(core: &mut Core, units: PathBuf, project: LocalProject) -> Result<EnvCheck, String> {
    ensure(&units, &project)?;
    let target = package(&project)?;
    // A missing tool never withholds work, so a failed note does not fail the check.
    if let Err(error) = note_tools(core, &project.name, &target) {
        eprintln!("kapel serve: the missing tools are not recorded: {error}");
    }
    let expected = target.version;
    Ok(Box::new(move || {
        let mut event = blocked_event(&check(&units, expected))?;
        let found = installed(&units);
        let broken = found.is_err();
        mark_owner(&mut event, broken, found.ok().flatten().map(|p| p.version), expected);
        if let Err(error) = ensure(&units, &project) {
            eprintln!("kapel serve: the environment package is not installed: {error}");
        }
        Some(event)
    }))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::wire_toolmiss::record_missing_tools;
    use kapel_device::DeviceId;
    use kapel_project::localproject::parse_project;
    use kapel_wire::device::device_event;

    fn project(version: u32) -> LocalProject {
        let text = format!(
            "name = \"p\"\nplan = \"a\"\nrequirements = \"b\"\nmain_branch = \"main\"\nunits_folder = \"u\"\n\
             required_systems = [\"linux\"]\nenv_version = \"{version}\"\n\
             [roles.executor]\nmodel = \"m\"\neffort = \"medium\"\n\
             [roles.reviewer]\nmodel = \"m\"\neffort = \"high\"\n"
        );
        parse_project(&text).unwrap_or_else(|e| unreachable!("{e:?}"))
    }

    fn dir(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("kapel-envcheck-{}-{name}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap_or_else(|e| unreachable!("{e}"));
        dir
    }

    fn core(units: &Path) -> Core {
        Core::open(&units.join("journal.jsonl")).unwrap_or_else(|e| unreachable!("{e}"))
    }

    #[test]
    fn the_driver_check_journals_the_lacking_tools_once() {
        let units = dir("tools");
        let mut core = core(&units);
        let id = DeviceId::new(DEVICE).unwrap_or_else(|e| unreachable!("{e:?}"));
        let card = json!({"os": "linux", "os_version": "1", "memory_mib": 1024, "cores": 2, "cpu_model": "c",
            "programs": {"git": "2"}, "env_version": "2", "projects": ["p"], "kind": "own"});
        let added = core.record(device_event("device_added", &id, card));
        assert!(added.is_ok());
        record_missing_tools(&mut core, "p", &["git".to_owned(), "zip".to_owned()]);
        record_missing_tools(&mut core, "other", &["curl".to_owned()]);
        for _ in 0..2 {
            let check = driver_check(&mut core, units.clone(), project(2));
            assert_eq!(check.map(|mut check| check()), Ok(None));
        }
        let events = core.events_after(0).iter().map(Recorded::event);
        let told: Vec<_> = events
            .filter(|e| e.kind == "tool_missing" && e.device.is_some())
            .map(|e| (e.project.as_str(), e.data.clone()))
            .collect();
        assert_eq!(told, [("p", Some(json!({"tools": ["zip"]})))]);
    }

    #[test]
    fn every_element_of_the_installed_package_is_a_rule() {
        let units = dir("rules");
        assert_eq!(ensure(&units, &project(2)), Ok(Gate::Allowed));
        let package = installed(&units).ok().flatten().unwrap_or_else(|| unreachable!());
        assert!(!package.elements.is_empty());
        assert!(package.elements.iter().all(|e| e.kind == ElementKind::Rule));
    }

    #[test]
    fn no_file_installs_and_passes() {
        let units = dir("none");
        assert_eq!(ensure(&units, &project(2)), Ok(Gate::Allowed));
        assert_eq!(installed(&units).map(|p| p.map(|p| p.version)), Ok(Some(Version(2))));
    }

    #[test]
    fn older_file_is_replaced_and_passes() {
        let units = dir("older");
        assert_eq!(ensure(&units, &project(1)), Ok(Gate::Allowed));
        assert_eq!(ensure(&units, &project(2)), Ok(Gate::Allowed));
        assert_eq!(installed(&units).map(|p| p.map(|p| p.version)), Ok(Some(Version(2))));
    }

    #[test]
    fn newer_installed_version_blocks_with_event_data() {
        let units = dir("newer");
        assert_eq!(ensure(&units, &project(3)), Ok(Gate::Allowed));
        let gate = ensure(&units, &project(2)).unwrap_or_else(|e| unreachable!("{e}"));
        let event = blocked_event(&gate).unwrap_or_else(|| unreachable!());
        assert_eq!(event.kind, "unit_withheld");
        assert_eq!(event.who.role, Role::Program);
        assert_eq!(event.device.as_deref(), Some("local"));
        assert_eq!(event.package_version.as_deref(), Some("3"));
        let data = event.data.unwrap_or_default();
        assert_eq!(data["reason"], "package version");
        assert_eq!(data["expected"], 2);
    }

    /// The `needs_owner` of the event the driver's check gives once `text` is the installed file.
    fn needs_owner(name: &str, text: &str) -> serde_json::Value {
        let units = dir(name);
        let mut check =
            driver_check(&mut core(&units), units.clone(), project(2)).unwrap_or_else(|e| unreachable!("{e}"));
        std::fs::write(file(&units), text).unwrap_or_else(|e| unreachable!("{e}"));
        let data = check().and_then(|e| e.data).unwrap_or_else(|| unreachable!());
        data["needs_owner"].clone()
    }

    #[test]
    fn only_a_newer_or_broken_install_needs_the_owner() {
        let text = |version| serde_json::to_string(&package(&project(version)).ok()).unwrap_or_default();
        assert_eq!(needs_owner("owner-newer", &text(3)), "newer");
        assert_eq!(needs_owner("owner-broken", "not json"), "broken");
        assert_eq!(needs_owner("owner-older", &text(1)), serde_json::Value::Null);
    }

    #[test]
    fn the_driver_check_withholds_once_for_an_older_version() {
        let units = dir("driver");
        let mut check =
            driver_check(&mut core(&units), units.clone(), project(2)).unwrap_or_else(|e| unreachable!("{e}"));
        assert_eq!(check(), None);
        let older = package(&project(1)).unwrap_or_else(|e| unreachable!("{e}"));
        let text = serde_json::to_string(&older).unwrap_or_default();
        std::fs::write(file(&units), text).unwrap_or_else(|e| unreachable!("{e}"));
        assert_eq!(check().map(|e| e.kind), Some("unit_withheld".to_string()));
        assert_eq!(check(), None);
    }

    #[test]
    fn broken_file_blocks() {
        let units = dir("broken");
        std::fs::write(file(&units), "not json").unwrap_or_else(|e| unreachable!("{e}"));
        assert!(installed(&units).is_err());
        let gate = ensure(&units, &project(2)).unwrap_or_else(|e| unreachable!("{e}"));
        assert_ne!(gate, Gate::Allowed);
        assert_eq!(blocked_event(&gate).and_then(|e| e.package_version), None);
    }

    #[test]
    fn same_version_is_a_noop_that_does_not_rewrite() {
        let units = dir("same");
        let target = package(&project(2)).unwrap_or_else(|e| unreachable!("{e}"));
        assert_eq!(install(&units, &target).map(|p| p.is_noop()), Ok(false));
        std::fs::write(file(&units), serde_json::to_string(&target).unwrap_or_default() + "\n")
            .unwrap_or_else(|e| unreachable!("{e}"));
        let before = std::fs::read(file(&units)).unwrap_or_default();
        assert_eq!(install(&units, &target).map(|p| p.is_noop()), Ok(true));
        assert_eq!(std::fs::read(file(&units)).unwrap_or_default(), before);
    }
}
