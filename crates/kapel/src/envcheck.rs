//! The environment package held on this device and the version check before work is given out.

use std::path::{Path, PathBuf};

use kapel_env::class::{Class, ElementKind, Topic, create_element};
use kapel_env::devicecheck::{DeviceReport, Gate, check_device, gate_event};
use kapel_env::generalrules::general_code_rules;
use kapel_env::package::{InstallPlan, Package, Version, plan_install};
use kapel_journal::{Event, KAPEL_WIDE, Who};
use kapel_model::Role;
use kapel_project::localproject::LocalProject;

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
    let e = gate_event(gate, DEVICE)?;
    Some(Event {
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
    })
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

/// The driver's check on this device: installs now, and again after a block so that a later turn passes.
pub(crate) fn driver_check(units: PathBuf, project: LocalProject) -> Result<EnvCheck, String> {
    ensure(&units, &project)?;
    let expected = package(&project)?.version;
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
    use kapel_project::localproject::parse_project;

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
        let mut check = driver_check(units.clone(), project(2)).unwrap_or_else(|e| unreachable!("{e}"));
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
        let mut check = driver_check(units.clone(), project(2)).unwrap_or_else(|e| unreachable!("{e}"));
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
