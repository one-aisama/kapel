//! The files a new project needs so that the core can serve its folder (R-142, R-023, R-013).

/// The plan of a new project: the first wave, without items or units.
const PLAN: &str = "wave = 1\n";

const REQUIREMENTS: &str = "# Requirements\n\nThe requirements are written with the owner in the creation session.\n";

const GITIGNORE: &str = ".kapel/units/\n";

const DECISION_RECORD: &str = include_str!("../../../templates/default-system/project/decision-record.md");

const PERFORMANCE_SAMPLE: &str = include_str!("../../../templates/default-system/project/performance-requirement.md");

/// The files of a new project as (relative path, text); `system` is the required system of this machine.
pub fn seed_files(name: &str, main_branch: &str, system: &str) -> Vec<(&'static str, String)> {
    vec![
        (".kapel/project.toml", project_text(name, main_branch, system)),
        ("plan/plan.toml", PLAN.to_owned()),
        ("docs/requirements.md", REQUIREMENTS.to_owned()),
        (".gitignore", GITIGNORE.to_owned()),
        ("docs/decisions/0000-template.md", DECISION_RECORD.to_owned()),
        ("docs/samples/performance-requirement.md", PERFORMANCE_SAMPLE.to_owned()),
    ]
}

fn project_text(name: &str, main_branch: &str, system: &str) -> String {
    let quoted = |text: &str| toml::Value::String(text.to_owned()).to_string();
    let (name, main_branch, system) = (quoted(name), quoted(main_branch), quoted(system));
    format!(
        r#"name = {name}
plan = "plan/plan.toml"
requirements = "docs/requirements.md"
main_branch = {main_branch}
units_folder = ".kapel/units"
required_systems = [{system}]
env_version = "1"

[roles.center]
model = "opus"
effort = "high"

[roles.executor]
model = "sonnet"
effort = "medium"

[roles.reviewer]
model = "opus"
effort = "high"
"#
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::localproject::{LocalProject, ProjectFileError, RoleSetting, Roles, parse_project};
    use kapel_sessions::Effort;

    fn text_of(files: &[(&str, String)], path: &str) -> String {
        let found = files.iter().find(|(at, _)| *at == path);
        found.map(|(_, text)| text.clone()).unwrap_or_default()
    }

    #[test]
    fn project_file_is_read_back_with_the_seeded_values() -> Result<(), ProjectFileError> {
        let role = |model: &str, effort| RoleSetting {
            model: model.into(),
            effort,
        };
        for (name, branch) in [("demo", "main"), (r#"the "best" \ one"#, r#"dev"\x"#)] {
            let files = seed_files(name, branch, "linux");
            let expected = LocalProject {
                name: name.into(),
                plan: "plan/plan.toml".into(),
                requirements: "docs/requirements.md".into(),
                main_branch: branch.into(),
                units_folder: ".kapel/units".into(),
                code_map: None,
                required_systems: vec!["linux".into()],
                env_version: "1".into(),
                code_rules: Vec::new(),
                kinds: Vec::new(),
                rules_core_limit: None,
                type_signs: Vec::new(),
                gate: Vec::new(),
                fast: None,
                mutants: None,
                sensitive_paths: Vec::new(),
                languages: Vec::new(),
                user_interface: false,
                accessibility_command: None,
                roles: Roles {
                    executor: role("sonnet", Effort::Medium),
                    reviewer: role("opus", Effort::High),
                    center: Some(role("opus", Effort::High)),
                },
                on_stable_no: None,
            };
            assert_eq!(parse_project(&text_of(&files, ".kapel/project.toml"))?, expected);
        }
        Ok(())
    }

    #[test]
    fn plan_requirements_and_gitignore_are_seeded() -> Result<(), toml::de::Error> {
        let files = seed_files("demo", "main", "linux");
        let paths: Vec<_> = files.iter().map(|(path, _)| *path).collect();
        let all = [
            ".kapel/project.toml",
            "plan/plan.toml",
            "docs/requirements.md",
            ".gitignore",
            "docs/decisions/0000-template.md",
            "docs/samples/performance-requirement.md",
        ];
        assert_eq!(paths, all);
        let plan: toml::Table = toml::from_str(&text_of(&files, "plan/plan.toml"))?;
        assert_eq!(
            plan,
            toml::Table::from_iter([("wave".to_owned(), toml::Value::Integer(1))])
        );
        let requirements = text_of(&files, "docs/requirements.md");
        let lines: Vec<_> = requirements.lines().filter(|line| !line.is_empty()).collect();
        assert_eq!(
            lines,
            [
                "# Requirements",
                "The requirements are written with the owner in the creation session."
            ]
        );
        assert_eq!(text_of(&files, ".gitignore"), ".kapel/units/\n");
        let record = text_of(&files, "docs/decisions/0000-template.md");
        let headings: Vec<_> = record.lines().filter(|line| line.starts_with('#')).collect();
        assert_eq!(
            headings,
            ["# Title", "## Date", "## Context", "## Decision", "## Consequences"]
        );
        let sample = text_of(&files, "docs/samples/performance-requirement.md");
        assert!(sample.contains("within 300 ms for 95 percent of 1000 calls"));
        assert!(sample.contains("Test: a timed loop of 1000 calls"));
        assert!(!requirements.contains("300 ms"));
        Ok(())
    }
}
