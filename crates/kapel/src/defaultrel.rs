//! Default system content of the release group that is not a setting or a norm (R-159).

use kapel_env::class::{Class, Element, ElementKind, Topic};

/// Rules: id, text.
const RULES: &[(&str, &str)] = &[
    (
        "changelog-lines",
        include_str!("../../../templates/default-system/rules/changelog-lines.txt"),
    ),
    (
        "locked-build",
        include_str!("../../../templates/default-system/rules/locked-build.txt"),
    ),
];

/// The check of the locked build, a script with its own scope lines.
const LOCKED_BUILD: &str = include_str!("../../../templates/default-system/checks/locked-build.sh");

/// Checks of the release step: id, text.
const CHECKS: &[(&str, &str)] = &[(
    "release-sbom",
    include_str!("../../../templates/default-system/checks/release-sbom.sh"),
)];

/// The elements of the release group beyond its settings and norms.
pub fn elements() -> Vec<Element> {
    let check = Element {
        id: "locked-build-gate".to_string(),
        kind: ElementKind::Check,
        class: Class::Quality,
        topic: Topic::Other,
        enabled: true,
        text: LOCKED_BUILD.to_string(),
    };
    let rules = RULES.iter().map(|(id, text)| (id, ElementKind::Rule, text));
    let checks = CHECKS.iter().map(|(id, text)| (id, ElementKind::Check, text));
    rules
        .chain(checks)
        .map(|(id, kind, text)| Element {
            id: id.to_string(),
            kind,
            class: Class::Quality,
            topic: Topic::Other,
            enabled: true,
            text: text.to_string(),
        })
        .chain(std::iter::once(check))
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::defaultsystem;
    use kapel_env::checkscope::{Step, read_scope};
    use kapel_env::declared::{Value, parse_declaration};

    #[test]
    fn the_changelog_rule_is_present_with_class_quality() -> Result<(), String> {
        let all = defaultsystem::elements();
        let rule = all.iter().find(|e| e.id == "changelog-lines");
        let rule = rule.ok_or("changelog-lines is missing")?;
        assert_eq!((rule.kind, rule.class), (ElementKind::Rule, Class::Quality));
        assert!(rule.text.contains("change line"));
        Ok(())
    }

    #[test]
    fn the_locked_build_rule_and_check_have_their_kinds_and_scope() -> Result<(), String> {
        let all = defaultsystem::elements();
        let rule = all.iter().find(|e| e.id == "locked-build").ok_or("rule is missing")?;
        assert_eq!((rule.kind, rule.class), (ElementKind::Rule, Class::Quality));
        let check = all
            .iter()
            .find(|e| e.id == "locked-build-gate")
            .ok_or("check is missing")?;
        assert_eq!((check.kind, check.class), (ElementKind::Check, Class::Quality));
        let scope = read_scope(&check.text).map_err(|x| x.to_string())?;
        assert_eq!(scope.step, Step::Gate);
        assert_eq!(scope.setting.as_deref(), Some("locked_build"));
        Ok(())
    }

    #[test]
    fn the_sbom_element_is_a_release_check_switched_by_release_files() -> Result<(), String> {
        let all = defaultsystem::elements();
        let e = all.iter().find(|e| e.id == "release-sbom");
        let e = e.ok_or("release-sbom is missing")?;
        assert_eq!(e.kind, ElementKind::Check);
        let scope = read_scope(&e.text).map_err(|x| x.to_string())?;
        assert_eq!(scope.step, Step::Release);
        assert_eq!(scope.setting.as_deref(), Some("release_files"));
        Ok(())
    }

    #[cfg(unix)]
    #[test]
    fn the_sbom_script_lists_the_locked_packages_and_refuses_a_folder_without_lock() -> Result<(), String> {
        use std::process::Command;
        let dir = std::env::temp_dir().join(format!("kapel-sbom-{}", std::process::id()));
        std::fs::create_dir_all(&dir).map_err(|x| x.to_string())?;
        let run = || {
            Command::new("bash")
                .arg("-c")
                .arg(CHECKS[0].1)
                .current_dir(&dir)
                .output()
        };
        let missing = run().map_err(|x| x.to_string())?;
        assert_eq!(missing.status.code(), Some(1));
        assert!(String::from_utf8_lossy(&missing.stdout).contains("no lock file"));
        let lock = "[[package]]\nname = \"app\"\nversion = \"0.1.0\"\n\n[[package]]\nname = \"serde\"\nversion = \"1.0.200\"\n";
        std::fs::write(dir.join("Cargo.lock"), lock).map_err(|x| x.to_string())?;
        let out = run().map_err(|x| x.to_string())?;
        assert_eq!(String::from_utf8_lossy(&out.stdout).trim(), "file: sbom.json");
        let bom = std::fs::read_to_string(dir.join("sbom.json")).map_err(|x| x.to_string())?;
        let _ = std::fs::remove_dir_all(&dir);
        assert!(bom.contains("\"bomFormat\": \"CycloneDX\"") && bom.contains("\"specVersion\": \"1.5\""));
        assert!(bom.contains("\"name\": \"serde\", \"version\": \"1.0.200\""), "{bom}");
        assert!(bom.contains("\"name\": \"app\""), "{bom}");
        Ok(())
    }

    #[cfg(unix)]
    #[test]
    fn the_sbom_script_reads_uv_lock_without_the_project_itself() -> Result<(), String> {
        let dir = std::env::temp_dir().join(format!("kapel-sbom-uv-{}", std::process::id()));
        std::fs::create_dir_all(&dir).map_err(|x| x.to_string())?;
        let lock = r#"version = 1

[[package]]
name = "app"
version = "0.1.0"
source = { editable = "." }
dependencies = [
    { name = "anyio" },
]

[package.metadata]
requires-dist = [{ name = "anyio" }]

[[package]]
name = "workspace-root"
version = "0.2.0"
source = { virtual = "." }

[[package]]
name = "anyio"
version = "4.4.0"
source = { registry = "https://pypi.org/simple" }
"#;
        std::fs::write(dir.join("uv.lock"), lock).map_err(|x| x.to_string())?;
        std::fs::write(dir.join("requirements.txt"), "other==1.0\n").map_err(|x| x.to_string())?;
        let out = std::process::Command::new("bash")
            .arg("-c")
            .arg(CHECKS[0].1)
            .current_dir(&dir)
            .output()
            .map_err(|x| x.to_string())?;
        assert_eq!(String::from_utf8_lossy(&out.stdout).trim(), "file: sbom.json");
        let bom = std::fs::read_to_string(dir.join("sbom.json")).map_err(|x| x.to_string())?;
        let _ = std::fs::remove_dir_all(&dir);
        assert!(bom.contains("\"name\": \"anyio\", \"version\": \"4.4.0\""), "{bom}");
        assert_eq!(bom.matches("\"type\": \"library\"").count(), 1, "{bom}");
        Ok(())
    }

    #[cfg(unix)]
    #[test]
    fn only_a_committed_lock_file_is_checked() -> Result<(), String> {
        let dir = std::env::temp_dir().join(format!("kapel-locked-{}", std::process::id()));
        std::fs::create_dir_all(&dir).map_err(|x| x.to_string())?;
        let write = |name: &str, text: &str| std::fs::write(dir.join(name), text).map_err(|x| x.to_string());
        let run = |program: &str, args: &[&str]| {
            let out = std::process::Command::new(program)
                .args(args)
                .current_dir(&dir)
                .output()
                .map_err(|x| x.to_string())?;
            Ok::<_, String>((out.status.code(), String::from_utf8_lossy(&out.stdout).into_owned()))
        };
        let check = || run("bash", &["-c", LOCKED_BUILD]);
        write("Cargo.toml", "[package]\n")?;
        write("pyproject.toml", "[project]\n")?;
        assert_eq!(check()?, (Some(0), String::new()));
        assert_eq!(run("git", &["init", "-q"])?.0, Some(0));
        write("Cargo.lock", "not a lock\n")?;
        assert_eq!(check()?, (Some(0), String::new()));
        assert_eq!(run("git", &["add", "Cargo.lock"])?.0, Some(0));
        let (code, out) = check()?;
        assert_eq!(code, Some(1));
        assert!(out.contains("refuses the lock file"), "{out}");
        std::fs::remove_file(dir.join("Cargo.lock")).map_err(|x| x.to_string())?;
        let (code, out) = check()?;
        let _ = std::fs::remove_dir_all(&dir);
        assert_eq!(code, Some(1));
        assert!(out.contains("Cargo.lock is missing"), "{out}");
        Ok(())
    }

    #[test]
    fn the_five_release_settings_keep_the_defaults_of_r159() -> Result<(), String> {
        let all = defaultsystem::elements();
        let expected = [
            ("version_rule", "semver"),
            ("changelog", "on"),
            ("commit_trailers", "on"),
            ("release_files", "stable"),
            ("locked_build", "on"),
        ];
        for (name, default) in expected {
            let e = all.iter().find(|e| e.id == name).ok_or(format!("{name} is missing"))?;
            let d = parse_declaration(&e.text).map_err(|x| format!("{name}: {x:?}"))?;
            assert_eq!(d.default, Value::Text(default.into()));
            assert_eq!(e.class, Class::Quality);
        }
        Ok(())
    }
}
