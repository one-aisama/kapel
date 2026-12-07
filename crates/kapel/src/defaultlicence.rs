//! The licence check of the default system (R-158): one script, run at the gate and at the release.

use kapel_env::class::{Class, Element, ElementKind, Topic};

const SCRIPT: &str = include_str!("../../../templates/default-system/checks/licence_check.sh");

/// The two quality checks of the licences.
pub fn elements() -> Vec<Element> {
    ["gate", "release"]
        .iter()
        .map(|step| Element {
            id: format!("licence-check-{step}"),
            kind: ElementKind::Check,
            class: Class::Quality,
            topic: Topic::Other,
            enabled: true,
            text: format!("#!/bin/bash\n#kapel step: {step}\n{SCRIPT}"),
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use kapel_env::checkscope::{Step, read_scope};

    #[test]
    fn the_licence_checks_are_in_the_system_with_their_steps_and_norm() -> Result<(), String> {
        let all = crate::defaultsystem::elements();
        for (id, step) in [
            ("licence-check-gate", Step::Gate),
            ("licence-check-release", Step::Release),
        ] {
            let e = all.iter().find(|e| e.id == id).ok_or("check is missing")?;
            assert_eq!((e.kind, e.class), (ElementKind::Check, Class::Quality));
            let scope = read_scope(&e.text).map_err(|x| x.to_string())?;
            assert_eq!((scope.step, scope.setting.as_deref()), (step, Some("licence_check")));
            let norm = all.iter().find(|e| e.id == "norm-spdx").ok_or("norm is missing")?;
            assert!(norm.text.contains(id));
        }
        Ok(())
    }

    /// Runs the check with a fake cargo; returns the exit code and the output followed by the tool report.
    #[cfg(unix)]
    fn run(name: &str, mode: &str, licences: &[&str], list: Option<&str>, exit: i32) -> Result<(i32, String), String> {
        let dir = std::env::temp_dir().join(format!("kapel-licence-{}-{name}", std::process::id()));
        std::fs::create_dir_all(dir.join("bin")).map_err(|x| x.to_string())?;
        std::fs::create_dir_all(dir.join(".kapel")).map_err(|x| x.to_string())?;
        std::fs::write(dir.join("Cargo.toml"), "").map_err(|x| x.to_string())?;
        if let Some(list) = list {
            std::fs::write(dir.join(".kapel/allowed-licences.txt"), list).map_err(|x| x.to_string())?;
        }
        let mut packages = vec![r#"{"name":"own","version":"0.1.0","id":"path+file:own","license":null}"#.to_string()];
        for (n, licence) in licences.iter().enumerate() {
            packages.push(format!(
                r#"{{"name":"p{n}","version":"1.0.0","id":"registry+x#p{n}","license":{licence},"dependencies":[{{"name":"d","source":null}}]}}"#
            ));
        }
        let json = format!(r#"{{"packages":[{}]}}"#, packages.join(","));
        let cargo = format!("#!/bin/sh\necho '{json}'\nexit {exit}\n");
        crate::testdir::write_exec(&dir.join("bin/cargo"), &cargo).map_err(|x| x.to_string())?;
        let out = std::process::Command::new("/bin/bash")
            .args(["-c", SCRIPT])
            .current_dir(&dir)
            .env("PATH", format!("{}:/usr/bin:/bin", dir.join("bin").display()))
            .env("KAPEL_SETTING_LICENCE_CHECK", mode)
            .env("KAPEL_TOOL_REPORT", dir.join("report"))
            .output()
            .map_err(|x| x.to_string())?;
        let report = std::fs::read_to_string(dir.join("report")).unwrap_or_default();
        let _ = std::fs::remove_dir_all(&dir);
        let text = String::from_utf8_lossy(&out.stdout).into_owned() + &report;
        Ok((out.status.code().unwrap_or(-1), text))
    }

    #[cfg(unix)]
    #[test]
    fn expressions_are_judged_against_the_built_in_list() -> Result<(), String> {
        let good = [
            r#""MIT""#,
            r#""GPL-3.0 OR MIT""#,
            r#""MIT/Apache-2.0""#,
            r#""(MIT OR GPL-3.0) AND Unicode-3.0""#,
            r#""Apache-2.0 WITH LLVM-exception""#,
        ];
        assert_eq!(run("good", "gate", &good, None, 0)?, (0, String::new()));
        let bad = [
            r#""GPL-3.0""#,
            r#""MIT AND GPL-3.0""#,
            r#""(MIT OR Apache-2.0) AND GPL-3.0""#,
            r#""(MIT""#,
            "null",
        ];
        let (code, out) = run("bad", "gate", &bad, None, 0)?;
        assert_eq!((code, out.lines().count()), (1, bad.len()), "{out}");
        assert!(
            out.contains("finding: Cargo.lock | p0 1.0.0 has the licence GPL-3.0"),
            "{out}"
        );
        assert!(out.contains("finding: Cargo.lock | p4 1.0.0 has no licence"), "{out}");
        Ok(())
    }

    #[cfg(unix)]
    #[test]
    fn the_project_list_replaces_the_built_in_one_and_report_only_notes() -> Result<(), String> {
        let licences = [r#""GPL-3.0""#, r#""MIT""#];
        let (code, out) = run("list", "report", &licences, Some("GPL-3.0\r\n"), 0)?;
        let note = "note: p1 1.0.0 has the licence MIT, which is not allowed\n";
        assert_eq!((code, out.as_str()), (0, note));
        Ok(())
    }

    #[cfg(unix)]
    #[test]
    fn a_failing_cargo_metadata_gives_no_result() -> Result<(), String> {
        let (code, out) = run("fail", "gate", &[], None, 101)?;
        assert_eq!(code, 69);
        assert!(
            out.contains("missing-tool: cargo-metadata\n") && !out.contains("finding"),
            "{out}"
        );
        let (code, out) = run("fail-report", "report", &[], None, 101)?;
        assert_eq!(code, 0);
        assert!(out.starts_with("note: ") && !out.contains("missing-tool"), "{out}");
        Ok(())
    }
}
