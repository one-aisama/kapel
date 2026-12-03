//! The explicit environment of a Windows gate step: nothing is taken from the caller (R-077, R-133, R-053).

use std::collections::BTreeMap;
use std::path::Path;

use crate::sandbox::BuildDir;
use crate::winconfig::WindowsGate;

/// What the environment of one step is built from, besides the settings.
#[derive(Debug, Clone, Copy)]
pub struct StepEnv<'a> {
    /// The Windows folder, such as `C:/Windows`.
    pub system_root: &'a Path,
    /// Holds the folders `profile`, which is to be empty, and `temp` of the step.
    pub run_folder: &'a Path,
    pub cargo_home: &'a Path,
    pub build: Option<&'a BuildDir>,
    /// The variables the step declares.
    pub vars: &'a BTreeMap<String, String>,
    pub run_sid: &'a str,
}

/// The whole environment of a step. A later source replaces an earlier one, and names are
/// compared ignoring ASCII case, as Windows does. The SID of the run, the profile variables and
/// `CARGO_NET_OFFLINE` are set last, so nothing replaces them. A path that is not text is an error.
pub fn step_env(gate: &WindowsGate, step: &StepEnv<'_>) -> Result<BTreeMap<String, String>, String> {
    let root = text(step.system_root)?;
    let system32 = step.system_root.join("System32");
    let folders = gate.path.iter().chain([&system32]).map(|folder| text(folder));
    let path = folders.collect::<Result<Vec<_>, _>>()?.join(";");
    let temp = text(&step.run_folder.join("temp"))?;
    let profile = step.run_folder.join("profile");
    let app_data = profile.join("AppData");
    let mut env = BTreeMap::new();
    for (name, value) in [
        ("SystemRoot", root.clone()),
        ("windir", root),
        ("ComSpec", text(&system32.join("cmd.exe"))?),
        ("PATHEXT", ".COM;.EXE;.BAT;.CMD".to_string()),
        ("PATH", path),
        ("TEMP", temp.clone()),
        ("TMP", temp),
        ("CARGO_HOME", text(step.cargo_home)?),
    ] {
        set(&mut env, name, value);
    }
    for (name, value) in gate.env.iter().chain(step.vars) {
        set(&mut env, name, value.clone());
    }
    if let Some(build) = step.build {
        set(&mut env, &build.var, text(&build.path)?);
    }
    for (name, value) in [
        ("USERPROFILE", text(&profile)?),
        ("HOME", text(&profile)?),
        ("APPDATA", text(&app_data.join("Roaming"))?),
        ("LOCALAPPDATA", text(&app_data.join("Local"))?),
        ("CARGO_NET_OFFLINE", "true".to_string()),
        ("KAPEL_STEP_SID", step.run_sid.to_string()),
    ] {
        set(&mut env, name, value);
    }
    Ok(env)
}

fn set(env: &mut BTreeMap<String, String>, name: &str, value: String) {
    env.retain(|old, _| !old.eq_ignore_ascii_case(name));
    env.insert(name.to_string(), value);
}

fn text(path: &Path) -> Result<String, String> {
    let text = path.to_str().map(str::to_string);
    text.ok_or_else(|| format!("step environment: the path {} is not text", path.display()))
}

#[cfg(test)]
mod tests {
    use std::path::PathBuf;

    use super::*;

    fn map(pairs: &[(&str, &str)]) -> BTreeMap<String, String> {
        pairs.iter().map(|(n, v)| (n.to_string(), v.to_string())).collect()
    }

    fn env(
        configured: &[(&str, &str)],
        declared: &[(&str, &str)],
        build: Option<&BuildDir>,
    ) -> Result<BTreeMap<String, String>, String> {
        let gate = WindowsGate {
            user: "gate".into(),
            credential: "secret".into(),
            entropy: String::new(),
            work_root: "work".into(),
            path: vec!["tools".into(), "more".into()],
            env: map(configured),
        };
        let step = StepEnv {
            system_root: Path::new("win"),
            run_folder: Path::new("run"),
            cargo_home: Path::new("cargo"),
            build,
            vars: &map(declared),
            run_sid: "sid",
        };
        step_env(&gate, &step)
    }

    fn joined(parts: &[&str]) -> String {
        parts.iter().collect::<PathBuf>().to_string_lossy().into_owned()
    }

    #[test]
    fn the_whole_environment_is_built_and_nothing_more() -> Result<(), String> {
        let build = BuildDir {
            var: "OUT_DIR".into(),
            path: "out".into(),
        };
        let system32 = joined(&["win", "System32"]);
        let profile = joined(&["run", "profile"]);
        let temp = joined(&["run", "temp"]);
        let expected = map(&[
            ("SystemRoot", "win"),
            ("windir", "win"),
            ("ComSpec", &joined(&["win", "System32", "cmd.exe"])),
            ("PATHEXT", ".COM;.EXE;.BAT;.CMD"),
            ("PATH", &format!("tools;more;{system32}")),
            ("USERPROFILE", &profile),
            ("HOME", &profile),
            ("APPDATA", &joined(&["run", "profile", "AppData", "Roaming"])),
            ("LOCALAPPDATA", &joined(&["run", "profile", "AppData", "Local"])),
            ("TEMP", &temp),
            ("TMP", &temp),
            ("CARGO_HOME", "cargo"),
            ("CARGO_NET_OFFLINE", "true"),
            ("KAPEL_STEP_SID", "sid"),
            ("LIB", "libs"),
            ("MODE", "fast"),
            ("OUT_DIR", "out"),
        ]);
        assert_eq!(env(&[("LIB", "libs")], &[("MODE", "fast")], Some(&build))?, expected);
        Ok(())
    }

    #[test]
    fn protected_variables_cannot_be_overridden_in_any_case() -> Result<(), String> {
        let names = [
            "kapel_step_sid",
            "UserProfile",
            "home",
            "AppData",
            "LocalAppData",
            "cargo_net_offline",
        ];
        let other = names.map(|name| (name, "other"));
        let plain = env(&[], &[], None)?;
        assert_eq!(env(&other, &[], None)?, plain);
        assert_eq!(env(&[], &other, None)?, plain);
        Ok(())
    }

    #[test]
    fn a_later_source_replaces_a_name_in_another_case() -> Result<(), String> {
        let env = env(&[("Path", "configured"), ("lib", "a")], &[("LIB", "b")], None)?;
        assert_eq!(env.get("Path").map(String::as_str), Some("configured"));
        assert_eq!(env.get("LIB").map(String::as_str), Some("b"));
        assert!(!env.contains_key("PATH") && !env.contains_key("lib"));
        Ok(())
    }
}
