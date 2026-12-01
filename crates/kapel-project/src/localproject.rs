//! The types of a project's run settings and the parsing of the text of .kapel/project.toml (R-013, R-106, R-133).

use kapel_sessions::Effort;
use serde::Deserialize;

/// The run settings of a project, as written in .kapel/project.toml.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct LocalProject {
    pub name: String,
    pub plan: String,
    pub requirements: String,
    pub main_branch: String,
    pub units_folder: String,
    pub code_map: Option<String>,
    pub required_systems: Vec<String>,
    pub env_version: String,
    /// The `[[gate]]` steps; none when the key is absent.
    #[serde(default)]
    pub gate: Vec<GateStep>,
    pub roles: Roles,
}

/// One step of the gate.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct GateStep {
    pub name: String,
    pub run: String,
    #[serde(default)]
    pub heavy: bool,
    /// In seconds.
    pub timeout: u64,
}

/// The settings of the roles.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Roles {
    pub executor: RoleSetting,
    pub reviewer: RoleSetting,
}

/// The model and the effort of one role.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct RoleSetting {
    pub model: String,
    pub effort: Effort,
}

/// Why the text of a project file was not read.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ProjectFileError {
    /// Not a project file; carries the toml message.
    Toml(toml::de::Error),
    /// A value of the named field is refused.
    Value { field: &'static str, problem: &'static str },
}

impl std::fmt::Display for ProjectFileError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, ".kapel/project.toml: ")?;
        match self {
            Self::Toml(error) => write!(f, "{error}"),
            Self::Value { field, problem } => write!(f, "{field}: {problem}"),
        }
    }
}

impl std::error::Error for ProjectFileError {}

/// Parses the text of .kapel/project.toml and refuses bad values.
pub fn parse_project(text: &str) -> Result<LocalProject, ProjectFileError> {
    let project = toml::from_str(text).map_err(ProjectFileError::Toml)?;
    check_values(&project)?;
    Ok(project)
}

fn check_values(project: &LocalProject) -> Result<(), ProjectFileError> {
    let refuse = |field, problem| Err(ProjectFileError::Value { field, problem });
    let code_map = project.code_map.as_deref();
    let mut texts = vec![
        ("name", project.name.as_str()),
        ("plan", &project.plan),
        ("requirements", &project.requirements),
        ("main_branch", &project.main_branch),
        ("units_folder", &project.units_folder),
        ("env_version", &project.env_version),
        ("roles.executor.model", &project.roles.executor.model),
        ("roles.reviewer.model", &project.roles.reviewer.model),
    ];
    texts.extend(code_map.map(|path| ("code_map", path)));
    for step in &project.gate {
        texts.extend([("gate.name", step.name.as_str()), ("gate.run", &step.run)]);
    }
    if let Some((field, _)) = texts.iter().find(|(_, value)| value.trim().is_empty()) {
        return refuse(field, "is blank");
    }
    if project.main_branch.starts_with('-') {
        return refuse("main_branch", "starts with '-'");
    }
    let paths = [
        ("plan", Some(project.plan.as_str())),
        ("requirements", Some(&project.requirements)),
        ("code_map", code_map),
    ];
    for (field, path) in paths {
        if path.is_some_and(|path| !is_inside_project(path)) {
            return refuse(field, "is not a relative path inside the project");
        }
    }
    if project.required_systems.is_empty() {
        return refuse("required_systems", "is empty");
    }
    let mut names = std::collections::HashSet::new();
    for step in &project.gate {
        if !names.insert(&step.name) {
            return refuse("gate.name", "is used by two steps");
        }
        if step.timeout == 0 {
            return refuse("gate.timeout", "is 0");
        }
    }
    Ok(())
}

/// Reads both separators and drive prefixes, so every system gives the same answer.
fn is_inside_project(path: &str) -> bool {
    let drive = matches!(path.as_bytes(), [letter, b':', ..] if letter.is_ascii_alphabetic());
    !drive && !path.starts_with(['/', '\\']) && path.split(['/', '\\']).all(|part| part != "..")
}

#[cfg(test)]
mod tests {
    use super::*;

    const FULL: &str = r#"
name = "demo"
plan = "plan/plan.toml"
requirements = "docs/requirements.md"
main_branch = "main"
units_folder = ".bm/wt"
code_map = "docs/code-map.md"
required_systems = ["linux", "windows"]
env_version = "3"

[[gate]]
name = "fmt"
run = "cargo fmt --check"
timeout = 60

[[gate]]
name = "test"
run = "cargo test"
heavy = true
timeout = 600

[roles.executor]
model = "model-a"
effort = "medium"

[roles.reviewer]
model = "model-b"
effort = "high"
"#;

    #[test]
    fn full_example_is_read_field_by_field() -> Result<(), ProjectFileError> {
        let step = |name: &str, run: &str, heavy, timeout| GateStep {
            name: name.into(),
            run: run.into(),
            heavy,
            timeout,
        };
        let role = |model: &str, effort| RoleSetting {
            model: model.into(),
            effort,
        };
        let expected = LocalProject {
            name: "demo".into(),
            plan: "plan/plan.toml".into(),
            requirements: "docs/requirements.md".into(),
            main_branch: "main".into(),
            units_folder: ".bm/wt".into(),
            code_map: Some("docs/code-map.md".into()),
            required_systems: vec!["linux".into(), "windows".into()],
            env_version: "3".into(),
            gate: vec![
                step("fmt", "cargo fmt --check", false, 60),
                step("test", "cargo test", true, 600),
            ],
            roles: Roles {
                executor: role("model-a", Effort::Medium),
                reviewer: role("model-b", Effort::High),
            },
        };
        assert_eq!(parse_project(FULL)?, expected);
        Ok(())
    }

    fn refused(from: &str, to: &str, message: &str) {
        assert!(FULL.contains(from), "{from}");
        let result = parse_project(&FULL.replacen(from, to, 1));
        let shown = result.map_err(|error| error.to_string());
        assert!(matches!(&shown, Err(text) if text.contains(message)), "{shown:?}");
    }

    #[test]
    fn unknown_key_missing_role_and_unknown_effort_are_errors() {
        refused("env_version", "colour = 1\nenv_version", "unknown field `colour`");
        refused("heavy", "hevy", "unknown field `hevy`");
        refused(
            "[roles.executor]",
            "[roles]\nrunner = 1\n[roles.executor]",
            "unknown field `runner`",
        );
        refused("\"medium\"", "\"medium\"\nspeed = 1", "unknown field `speed`");
        refused(
            "[roles.reviewer]\nmodel = \"model-b\"\neffort = \"high\"",
            "",
            "missing field `reviewer`",
        );
        refused("\"high\"", "\"extreme\"", "unknown variant `extreme`");
    }

    #[test]
    fn blank_values_are_refused_by_field() {
        for (from, field) in [
            ("name = \"demo\"", "name"),
            ("plan = \"plan/plan.toml\"", "plan"),
            ("requirements = \"docs/requirements.md\"", "requirements"),
            ("main_branch = \"main\"", "main_branch"),
            ("units_folder = \".bm/wt\"", "units_folder"),
            ("code_map = \"docs/code-map.md\"", "code_map"),
            ("env_version = \"3\"", "env_version"),
            ("model = \"model-a\"", "roles.executor.model"),
            ("model = \"model-b\"", "roles.reviewer.model"),
            ("name = \"fmt\"", "gate.name"),
            ("run = \"cargo test\"", "gate.run"),
        ] {
            let key = from.split(' ').next().unwrap_or_default();
            let blank = if field == "name" { "" } else { "  " };
            let to = format!("{key} = \"{blank}\"");
            refused(from, &to, &format!(": {field}: is blank"));
        }
    }

    #[test]
    fn bad_values_are_refused_by_field() {
        let outside = "is not a relative path inside the project";
        for (from, to, field, problem) in [
            ("\"main\"", "\"-main\"", "main_branch", "starts with '-'"),
            ("\"plan/plan.toml\"", "'/plan.toml'", "plan", outside),
            ("\"plan/plan.toml\"", r"'\plan.toml'", "plan", outside),
            ("\"docs/requirements.md\"", "'C:req.md'", "requirements", outside),
            (
                "\"docs/requirements.md\"",
                "'docs/../../req.md'",
                "requirements",
                outside,
            ),
            ("\"docs/code-map.md\"", r"'docs\..\map.md'", "code_map", outside),
            ("[\"linux\", \"windows\"]", "[]", "required_systems", "is empty"),
            ("name = \"test\"", "name = \"fmt\"", "gate.name", "is used by two steps"),
            ("timeout = 600", "timeout = 0", "gate.timeout", "is 0"),
        ] {
            refused(from, to, &format!(": {field}: {problem}"));
        }
    }

    #[test]
    fn units_folder_may_leave_the_project() {
        for folder in ["/srv/units", "../units", r"C:\units"] {
            let text = FULL.replacen("\".bm/wt\"", &format!("'{folder}'"), 1);
            let read = parse_project(&text).map(|project| project.units_folder);
            assert_eq!(read.as_deref(), Ok(folder));
        }
    }
}
