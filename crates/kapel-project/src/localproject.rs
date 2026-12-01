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

/// Why the text of a project file was not read; carries the toml message.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ProjectFileError(toml::de::Error);

impl std::fmt::Display for ProjectFileError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, ".kapel/project.toml: {}", self.0)
    }
}

impl std::error::Error for ProjectFileError {}

/// Parses the text of .kapel/project.toml; values are not checked here.
pub fn parse_project(text: &str) -> Result<LocalProject, ProjectFileError> {
    toml::from_str(text).map_err(ProjectFileError)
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
}
