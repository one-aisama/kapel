//! The fast checks and mutant commands a project declares in .kapel/project.toml (R-050, R-052, R-053, R-056).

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

/// The `[mutants]` table: the project's commands for mutants on changed lines (R-056).
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Mutants {
    /// Prints one `path:line` per covered line.
    pub coverage: String,
    /// Prints one `path:line:change` per proposed mutant.
    pub candidates: String,
    /// Judges the mutant given in `KAPEL_MUTANT_PATH`, `KAPEL_MUTANT_LINE` and
    /// `KAPEL_MUTANT_CHANGE`; a non-zero exit means killed.
    pub run: String,
    /// In seconds.
    pub timeout: u64,
}

/// Refuses a blank command and a zero timeout.
pub(crate) fn check_mutants(mutants: &Mutants) -> Result<(), ProjectFileError> {
    let refuse = |field, problem| {
        Err(ProjectFileError::Value {
            field,
            step: None,
            problem,
        })
    };
    let commands = [
        ("mutants.coverage", &mutants.coverage),
        ("mutants.candidates", &mutants.candidates),
        ("mutants.run", &mutants.run),
    ];
    if let Some((field, _)) = commands.iter().find(|(_, command)| command.trim().is_empty()) {
        return refuse(field, "is blank");
    }
    if mutants.timeout == 0 {
        return refuse("mutants.timeout", "is 0");
    }
    Ok(())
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

    const MUTANTS: &str = r#"
[mutants]
coverage = "run-coverage"
candidates = "run-candidates"
run = "run-mutant"
timeout = 60
"#;

    #[test]
    fn mutants_table_is_read_and_absent_means_none() -> Result<(), ProjectFileError> {
        assert_eq!(parse_project(BASE)?.mutants, None);
        let expected = Mutants {
            coverage: "run-coverage".into(),
            candidates: "run-candidates".into(),
            run: "run-mutant".into(),
            timeout: 60,
        };
        assert_eq!(parse_project(&format!("{BASE}{MUTANTS}"))?.mutants, Some(expected));
        Ok(())
    }

    #[test]
    fn bad_mutants_tables_are_refused() {
        for (from, to, message) in [
            ("\"run-coverage\"", "\" \"", ": mutants.coverage: is blank"),
            ("\"run-candidates\"", "\"\"", ": mutants.candidates: is blank"),
            ("\"run-mutant\"", "\" \"", ": mutants.run: is blank"),
            ("timeout = 60", "timeout = 0", ": mutants.timeout: is 0"),
            ("timeout = 60", "", "missing field `timeout`"),
            ("timeout = 60", "timeout = 60\nheavy = true", "unknown field `heavy`"),
        ] {
            let text = format!("{BASE}{}", MUTANTS.replacen(from, to, 1));
            let shown = parse_project(&text).map_err(|error| error.to_string());
            assert!(matches!(&shown, Err(text) if text.contains(message)), "{shown:?}");
        }
    }
}
