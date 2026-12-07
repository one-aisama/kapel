//! The telemetry skeleton of the default system (R-160): a check of the sample run and its two rules.

use kapel_env::class::{Class, Element, ElementKind, Topic};

const SCRIPT: &str = include_str!("../../../templates/default-system/checks/telemetry_skeleton.sh");

/// The quality check of the skeleton step and the quality rules of the telemetry.
pub fn elements() -> Vec<Element> {
    [
        ("telemetry-skeleton", ElementKind::Check, SCRIPT),
        (
            "telemetry-conventions",
            ElementKind::Rule,
            include_str!("../../../templates/default-system/rules/telemetry-conventions.txt"),
        ),
        (
            "telemetry-sample-run",
            ElementKind::Rule,
            include_str!("../../../templates/default-system/rules/telemetry-sample-run.txt"),
        ),
    ]
    .into_iter()
    .map(|(id, kind, text)| Element {
        id: id.to_string(),
        kind,
        class: Class::Quality,
        topic: Topic::Other,
        enabled: true,
        text: text.to_string(),
    })
    .collect()
}

#[cfg(test)]
mod tests {
    #[cfg(unix)]
    use super::*;
    use crate::testdir::TestDir;
    use crate::wire_register::register_event;
    use kapel_core::core::Core;
    use kapel_env::change::Actor;
    use kapel_env::declared::Value;
    use kapel_journal::Who;
    use kapel_model::Role;
    use kapel_project::card::ProjectKind;
    use kapel_system::shipped::DEFAULT_SYSTEM;
    use kapel_wire::declaredlog::override_setting;
    use kapel_wire::declaredvalue::effective_settings;
    use kapel_wire::projectlife::switch_project_system;
    use kapel_wire::skeletonchecks::skeleton_checks;
    use std::error::Error;

    #[test]
    fn the_check_is_in_the_skeleton_only_with_the_setting_on() -> Result<(), Box<dyn Error>> {
        let dir = TestDir::new("kapel-defaulttelemetry", "setting")?;
        let mut core = Core::open(&dir.join("j.jsonl"))?;
        crate::firststart::prepare(&mut core)?;
        let owner = Who {
            role: Role::Owner,
            session: None,
            env: None,
            model: None,
        };
        let (_, event) =
            register_event(core.events_after(0), "demo", ProjectKind::New, owner.clone())?.ok_or("registered twice")?;
        core.record(event)?;
        switch_project_system(&mut core, "demo", owner, DEFAULT_SYSTEM)?;
        let has = |core: &Core| -> Result<bool, Box<dyn Error>> {
            let checks = skeleton_checks("demo", core.events_after(0))?;
            Ok(checks.iter().any(|check| check.id == "telemetry-skeleton"))
        };
        assert!(!has(&core)?);

        let all = effective_settings(core.events_after(0), "demo")?;
        let settings: Vec<_> = all.into_iter().map(|e| e.setting).collect();
        let on = Value::Text("on".into());
        override_setting(
            &mut core,
            "demo",
            &settings,
            "telemetry_skeleton",
            on,
            &Actor::Center,
            "traced",
        )?;
        assert!(has(&core)?);
        Ok(())
    }

    #[cfg(unix)]
    #[test]
    fn the_script_is_red_without_output_and_green_with_it() -> Result<(), Box<dyn Error>> {
        let dir = TestDir::new("kapel-defaulttelemetry", "script")?;
        let run = || -> Result<(Option<i32>, String), Box<dyn Error>> {
            let out = std::process::Command::new("/bin/bash")
                .args(["-c", SCRIPT])
                .current_dir(dir.join("."))
                .output()?;
            Ok((out.status.code(), String::from_utf8(out.stdout)?))
        };
        let (code, out) = run()?;
        assert_eq!(code, Some(1));
        assert!(out.starts_with("finding: telemetry/sample-run.sh | "), "{out}");

        std::fs::create_dir_all(dir.join("telemetry"))?;
        let script = dir.join("telemetry/sample-run.sh");
        std::fs::write(&script, "true\n")?;
        let (code, out) = run()?;
        assert_eq!((code, out.lines().count()), (Some(1), 4), "{out}");

        let output = r#"{"resourceSpans":[{"resource":{"attributes":[{"key":"service.name"}]}}]}
{"resourceMetrics":[]}
{"resourceLogs":[]}"#;
        std::fs::write(&script, format!("echo '{output}'\n"))?;
        assert_eq!(run()?, (Some(0), String::new()));
        Ok(())
    }
}
