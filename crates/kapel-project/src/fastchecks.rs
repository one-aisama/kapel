//! The fast checks a project declares in the [fast] table of .kapel/project.toml (R-050, R-052, R-053).

use crate::localproject::{GateStep, ProjectFileError, check_steps, step_fields};
use serde::Deserialize;

/// The `[fast]` table.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct FastChecks {
    /// Run right after an edit: linter and type check.
    #[serde(default)]
    pub after_edit: Vec<GateStep>,
    /// The build and the other fast checks.
    #[serde(default)]
    pub steps: Vec<GateStep>,
    /// Prints the tests chosen for the changed files.
    pub select: Option<GateStep>,
    /// Gets the chosen test names appended.
    pub selected: Option<GateStep>,
    /// Runs the wider set of tests.
    pub wider: Option<GateStep>,
}

/// Refuses bad steps, and a selection without the commands that follow it.
pub(crate) fn check_fast(fast: &FastChecks) -> Result<(), ProjectFileError> {
    for (fields, steps) in [
        (step_fields!("fast.after_edit"), fast.after_edit.as_slice()),
        (step_fields!("fast.steps"), fast.steps.as_slice()),
        (step_fields!("fast.select"), fast.select.as_slice()),
        (step_fields!("fast.selected"), fast.selected.as_slice()),
        (step_fields!("fast.wider"), fast.wider.as_slice()),
    ] {
        check_steps(fields, steps)?;
    }
    let followers = [("fast.selected", &fast.selected), ("fast.wider", &fast.wider)];
    let missing = followers.into_iter().find(|(_, step)| step.is_none());
    match missing.filter(|_| fast.select.is_some()) {
        Some((field, _)) => Err(ProjectFileError::Value {
            field,
            step: None,
            problem: "is required with fast.select",
        }),
        None => Ok(()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::localproject::parse_project;

    const BASE: &str = r#"
name = "demo"
plan = "plan.toml"
requirements = "req.md"
main_branch = "main"
units_folder = "units"
required_systems = ["linux"]
env_version = "1"

[roles.executor]
model = "model-a"
effort = "medium"

[roles.reviewer]
model = "model-b"
effort = "high"
"#;

    const FAST: &str = r#"
[fast]
after_edit = [{ name = "lint", run = "run-lint", timeout = 10 }]
steps = [{ name = "build", run = "run-build", heavy = true, timeout = 20 }]
select = { name = "select", run = "run-select", timeout = 30 }
selected = { name = "selected", run = "run-selected", timeout = 40 }
wider = { name = "wider", run = "run-wider", timeout = 50 }
"#;

    fn step(name: &str, heavy: bool, timeout: u64) -> GateStep {
        GateStep {
            name: name.into(),
            run: format!("run-{name}"),
            list: None,
            heavy,
            windows: false,
            timeout,
        }
    }

    #[test]
    fn fast_table_is_read_and_absent_means_none() -> Result<(), ProjectFileError> {
        assert_eq!(parse_project(BASE)?.fast, None);
        let expected = FastChecks {
            after_edit: vec![step("lint", false, 10)],
            steps: vec![step("build", true, 20)],
            select: Some(step("select", false, 30)),
            selected: Some(step("selected", false, 40)),
            wider: Some(step("wider", false, 50)),
        };
        assert_eq!(parse_project(&format!("{BASE}{FAST}"))?.fast, Some(expected));
        Ok(())
    }

    #[test]
    fn blank_commands_and_zero_timeouts_are_refused() {
        for (key, name, timeout) in [
            ("after_edit", "lint", 10),
            ("steps", "build", 20),
            ("select", "select", 30),
            ("selected", "selected", 40),
            ("wider", "wider", 50),
        ] {
            for (from, to, field, problem) in [
                (format!("\"run-{name}\""), "\" \"", "run", "is blank"),
                (format!("timeout = {timeout}"), "timeout = 0", "timeout", "is 0"),
            ] {
                let text = format!("{BASE}{}", FAST.replacen(&from, to, 1));
                let shown = parse_project(&text).map_err(|error| error.to_string());
                let message = format!(": fast.{key}.{field} (step \"{name}\"): {problem}");
                assert!(matches!(&shown, Err(text) if text.ends_with(&message)), "{shown:?}");
            }
        }
    }

    #[test]
    fn select_without_selected_or_wider_is_refused() {
        for key in ["selected", "wider"] {
            let kept = FAST.lines().filter(|line| !line.starts_with(&format!("{key} =")));
            let text = format!("{BASE}{}", kept.collect::<Vec<_>>().join("\n"));
            let shown = parse_project(&text).map_err(|error| error.to_string());
            let message = format!(": fast.{key}: is required with fast.select");
            assert!(matches!(&shown, Err(text) if text.ends_with(&message)), "{shown:?}");
        }
    }
}
