//! The types of a project's run settings and the parsing of the text of .kapel/project.toml (R-013, R-106, R-133).

use crate::fastchecks::{FastChecks, Mutants, check_fast, check_mutants};
use kapel_merge::ownerno::NoOnStable;
use kapel_sessions::Effort;
use serde::Deserialize;

/// The names of a step list's name, command, list and timeout fields, as a refusal shows them.
macro_rules! step_fields {
    ($list:literal) => {
        [
            concat!($list, ".name"),
            concat!($list, ".run"),
            concat!($list, ".list"),
            concat!($list, ".timeout"),
        ]
    };
}
pub(crate) use step_fields;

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
    /// The files of the project's code rules; none when the key is absent.
    #[serde(default)]
    pub code_rules: Vec<String>,
    /// The kinds of the project, which pick the code rules that apply; none when the key is absent.
    #[serde(default)]
    pub kinds: Vec<String>,
    /// The longest rules core, in lines; the settings default applies when absent.
    #[serde(default)]
    pub rules_core_limit: Option<u64>,
    /// The `[[type_signs]]` of a weakened type; none when the key is absent (R-052).
    #[serde(default)]
    pub type_signs: Vec<DeclaredSign>,
    /// The `[[gate]]` steps; none when the key is absent.
    #[serde(default)]
    pub gate: Vec<GateStep>,
    /// The `[fast]` table; no fast checks when absent (R-053).
    pub fast: Option<FastChecks>,
    /// The `[mutants]` table; no mutant runs when absent (R-056).
    pub mutants: Option<Mutants>,
    /// The paths of authentication, cryptography and permissions; none when absent (R-154).
    #[serde(default)]
    pub sensitive_paths: Vec<String>,
    /// The languages of the stack that need test signs; none when absent (R-146).
    #[serde(default)]
    pub languages: Vec<String>,
    /// The project has a user interface, which switches on the checks that say `when: user_interface` (R-157).
    #[serde(default)]
    pub user_interface: bool,
    /// The command that checks the user interface after WCAG 2.2; none when the key is absent (R-157).
    #[serde(default)]
    pub accessibility_command: Option<String>,
    pub roles: Roles,
    /// What the owner's no on a stable version does; there is no default (R-106).
    pub on_stable_no: Option<String>,
}

impl LocalProject {
    /// The chosen effect of the owner's no on a stable version; `None` when not set (R-082).
    pub fn no_on_stable(&self) -> Option<NoOnStable> {
        self.on_stable_no.as_deref().and_then(NoOnStable::parse)
    }
}

/// One sign of a weakened type, declared by the project.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct DeclaredSign {
    pub extension: String,
    pub pattern: String,
}

/// One step of the gate.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct GateStep {
    pub name: String,
    pub run: String,
    /// A command that prints one test name per line; `run` then holds `{tests}` (R-071).
    pub list: Option<String>,
    #[serde(default)]
    pub heavy: bool,
    /// The step may run on a Windows device, which has no sandbox.
    #[serde(default)]
    pub windows: bool,
    /// In seconds.
    pub timeout: u64,
}

/// The settings of the roles.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Roles {
    pub executor: RoleSetting,
    pub reviewer: RoleSetting,
    /// Without it the program starts no center session.
    #[serde(default)]
    pub center: Option<RoleSetting>,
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
    /// A value of the named field is refused; `step` is set for a gate field.
    Value {
        field: &'static str,
        step: Option<StepRef>,
        problem: &'static str,
    },
}

/// Which gate step a refused value belongs to.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum StepRef {
    Name(String),
    /// In the list, starting at 1; for a step whose name is blank.
    Position(usize),
}

impl std::fmt::Display for StepRef {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Name(name) => write!(f, "step {name:?}"),
            Self::Position(position) => write!(f, "step {position}"),
        }
    }
}

impl std::fmt::Display for ProjectFileError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, ".kapel/project.toml: ")?;
        match self {
            Self::Toml(error) => write!(f, "{error}"),
            Self::Value { field, step, problem } => {
                write!(f, "{field}")?;
                if let Some(step) = step {
                    write!(f, " ({step})")?;
                }
                write!(f, ": {problem}")
            }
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

/// The first character of `text` that the Windows launcher cannot pass (R-064): a double quote,
/// a percent sign or a newline.
pub fn launcher_unfit(text: &str) -> Option<char> {
    text.chars().find(|c| matches!(c, '"' | '%' | '\n'))
}

fn check_values(project: &LocalProject) -> Result<(), ProjectFileError> {
    let refuse = |field, problem| {
        Err(ProjectFileError::Value {
            field,
            step: None,
            problem,
        })
    };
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
    let center = project.roles.center.as_ref();
    texts.extend(center.map(|role| ("roles.center.model", role.model.as_str())));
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
    check_code_rules(project)?;
    if crate::sensitive::check_paths(&project.sensitive_paths).is_err() {
        return refuse(
            "sensitive_paths",
            "holds a blank path or one that is not relative inside the project",
        );
    }
    let blank = |sign: &DeclaredSign| sign.extension.trim().is_empty() || sign.pattern.trim().is_empty();
    if project.type_signs.iter().any(blank) {
        return refuse("type_signs", "is blank");
    }
    if project.on_stable_no.is_some() && project.no_on_stable().is_none() {
        return refuse("on_stable_no", "is not correction_only or rollback");
    }
    if project.required_systems.is_empty() {
        return refuse("required_systems", "is empty");
    }
    if let Some(fast) = &project.fast {
        check_fast(fast)?;
    }
    if let Some(mutants) = &project.mutants {
        check_mutants(mutants)?;
    }
    check_steps(step_fields!("gate"), &project.gate)
}

fn check_code_rules(project: &LocalProject) -> Result<(), ProjectFileError> {
    let refuse = |problem| {
        Err(ProjectFileError::Value {
            field: "code_rules",
            step: None,
            problem,
        })
    };
    let mut seen = std::collections::HashSet::new();
    for path in &project.code_rules {
        if path.trim().is_empty() {
            return refuse("is blank");
        }
        if !is_inside_project(path) {
            return refuse("is not a relative path inside the project");
        }
        if !seen.insert(path) {
            return refuse("names the same path twice");
        }
    }
    if project.rules_core_limit == Some(0) {
        return Err(ProjectFileError::Value {
            field: "rules_core_limit",
            step: None,
            problem: "is 0",
        });
    }
    Ok(())
}

pub(crate) fn check_steps(
    [name, run, list, timeout]: [&'static str; 4],
    steps: &[GateStep],
) -> Result<(), ProjectFileError> {
    let refuse = |field, step, problem| {
        Err(ProjectFileError::Value {
            field,
            step: Some(step),
            problem,
        })
    };
    let mut names = std::collections::HashSet::new();
    for (index, step) in steps.iter().enumerate() {
        if step.name.trim().is_empty() {
            return refuse(name, StepRef::Position(index + 1), "is blank");
        }
        let named = || StepRef::Name(step.name.clone());
        if step.run.trim().is_empty() {
            return refuse(run, named(), "is blank");
        }
        if let Some(command) = &step.list {
            if command.trim().is_empty() {
                return refuse(list, named(), "is blank");
            }
            if list.starts_with("fast.") {
                return refuse(list, named(), "is on a fast-check step, whose run is never split");
            }
            if step.windows {
                return refuse(list, named(), "is on a step marked windows, whose run is never split");
            }
        }
        if step.windows {
            let problem = match launcher_unfit(&step.run) {
                Some('"') => Some("holds a double quote, which the Windows launcher cannot pass"),
                Some('%') => Some("holds a percent sign, which the Windows launcher cannot pass"),
                Some('\n') => Some("holds a newline, which the Windows launcher cannot pass"),
                Some(_) => Some("holds a character which the Windows launcher cannot pass"),
                None => None,
            };
            if let Some(problem) = problem {
                return refuse(run, named(), problem);
            }
        }
        match (&step.list, step.run.contains("{tests}")) {
            (Some(_), false) => return refuse(run, named(), "lacks {tests}, which a step with list needs"),
            (None, true) => return refuse(run, named(), "holds {tests}, which needs a step with list"),
            _ => {}
        }
        if !names.insert(&step.name) {
            return refuse(name, named(), "is used by two steps");
        }
        if step.timeout == 0 {
            return refuse(timeout, named(), "is 0");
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
            list: None,
            heavy,
            windows: false,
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
            code_rules: Vec::new(),
            kinds: Vec::new(),
            rules_core_limit: None,
            type_signs: Vec::new(),
            gate: vec![
                step("fmt", "cargo fmt --check", false, 60),
                step("test", "cargo test", true, 600),
            ],
            fast: None,
            mutants: None,
            sensitive_paths: Vec::new(),
            languages: Vec::new(),
            user_interface: false,
            accessibility_command: None,
            roles: Roles {
                executor: role("model-a", Effort::Medium),
                reviewer: role("model-b", Effort::High),
                center: None,
            },
            on_stable_no: None,
        };
        assert_eq!(parse_project(FULL)?, expected);
        Ok(())
    }

    #[test]
    fn absent_gate_and_code_map_are_empty_and_none() -> Result<(), ProjectFileError> {
        let (top, rest) = FULL.split_once("[[gate]]").unwrap_or_default();
        let roles = &rest[rest.find("[roles.executor]").unwrap_or_default()..];
        let top = top.replace("code_map = \"docs/code-map.md\"\n", "");
        let project = parse_project(&format!("{top}{roles}"))?;
        assert_eq!(project.gate, Vec::new());
        assert_eq!(project.code_map, None);
        Ok(())
    }

    #[test]
    fn sensitive_paths_are_read_default_to_none_and_bad_ones_are_refused() -> Result<(), ProjectFileError> {
        let with = |value: &str| {
            FULL.replacen(
                "env_version = \"3\"",
                &format!("env_version = \"3\"\nsensitive_paths = {value}"),
                1,
            )
        };
        assert_eq!(
            parse_project(&with("[\"src/auth/\", \"src/key.rs\"]"))?.sensitive_paths,
            ["src/auth/", "src/key.rs"]
        );
        assert!(parse_project(FULL)?.sensitive_paths.is_empty());
        for bad in ["[\"\"]", "[\"/etc\"]", "[\"a/../b\"]"] {
            assert!(matches!(
                parse_project(&with(bad)),
                Err(ProjectFileError::Value {
                    field: "sensitive_paths",
                    ..
                })
            ));
        }
        Ok(())
    }

    #[test]
    fn on_stable_no_has_two_values_and_no_default() -> Result<(), ProjectFileError> {
        assert_eq!(parse_project(FULL)?.no_on_stable(), None);
        for (value, expected) in [
            ("correction_only", NoOnStable::CorrectionOnly),
            ("rollback", NoOnStable::Rollback),
        ] {
            let text = format!("on_stable_no = \"{value}\"\n{FULL}");
            assert_eq!(parse_project(&text)?.no_on_stable(), Some(expected));
        }
        refused(
            "env_version",
            "on_stable_no = \"revert\"\nenv_version",
            ": on_stable_no: is not correction_only or rollback",
        );
        Ok(())
    }

    #[test]
    fn center_role_is_read_when_present() -> Result<(), ProjectFileError> {
        assert_eq!(parse_project(FULL)?.roles.center, None);
        let text = format!("{FULL}\n[roles.center]\nmodel = \"model-c\"\neffort = \"low\"\n");
        let expected = RoleSetting {
            model: "model-c".into(),
            effort: Effort::Low,
        };
        assert_eq!(parse_project(&text)?.roles.center, Some(expected));
        Ok(())
    }

    #[test]
    fn blank_center_model_is_refused() {
        refused(
            "[roles.executor]",
            "[roles.center]\nmodel = \"  \"\neffort = \"low\"\n[roles.executor]",
            ": roles.center.model: is blank",
        );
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
    fn windows_is_false_by_default_true_when_set_and_only_a_bool() -> Result<(), ProjectFileError> {
        let marks = |text: &str| -> Result<Vec<bool>, ProjectFileError> {
            Ok(parse_project(text)?.gate.iter().map(|step| step.windows).collect())
        };
        assert_eq!(marks(FULL)?, [false, false]);
        let set = FULL.replacen("heavy = true", "heavy = true\nwindows = true", 1);
        assert_eq!(marks(&set)?, [false, true]);
        refused("heavy = true", "windows = \"yes\"", "expected a boolean");
        Ok(())
    }

    #[test]
    fn list_is_read_when_the_run_holds_the_placeholder() -> Result<(), ProjectFileError> {
        let set = FULL.replacen(
            "run = \"cargo test\"",
            "run = \"cargo test {tests}\"\nlist = \"list-tests\"",
            1,
        );
        let lists: Vec<_> = parse_project(&set)?.gate.into_iter().map(|step| step.list).collect();
        assert_eq!(lists, [None, Some("list-tests".to_owned())]);
        Ok(())
    }

    #[test]
    fn list_and_placeholder_without_each_other_are_refused() {
        for (to, problem) in [
            (
                "run = \"cargo test\"\nlist = \"list-tests\"",
                "lacks {tests}, which a step with list needs",
            ),
            (
                "run = \"cargo test {tests}\"",
                "holds {tests}, which needs a step with list",
            ),
        ] {
            let message = format!(": gate.run (step \"test\"): {problem}");
            refused("run = \"cargo test\"", to, &message);
        }
    }

    #[test]
    fn windows_step_with_quote_percent_or_newline_is_refused_by_name() {
        for (run, problem) in [
            ("echo \\\"a\\\"", "holds a double quote"),
            ("echo %PATH%", "holds a percent sign"),
            ("echo a\\necho b", "holds a newline"),
        ] {
            let to = format!("run = \"{run}\"\nwindows = true");
            let message = format!(": gate.run (step \"fmt\"): {problem}, which the Windows launcher cannot pass");
            refused("run = \"cargo fmt --check\"", &to, &message);
        }
    }

    #[test]
    fn same_run_without_windows_is_accepted() {
        let to = "run = \"echo %PATH% \\\"a\\\"\\necho b\"";
        assert!(parse_project(&FULL.replacen("run = \"cargo fmt --check\"", to, 1)).is_ok());
    }

    #[test]
    fn blank_list_and_list_on_a_windows_step_are_refused() {
        for (keys, problem) in [
            ("list = \"  \"", "is blank"),
            (
                "list = \"list-tests\"\nwindows = true",
                "is on a step marked windows, whose run is never split",
            ),
        ] {
            let to = format!("run = \"cargo test {{tests}}\"\n{keys}");
            let message = format!(": gate.list (step \"test\"): {problem}");
            refused("run = \"cargo test\"", &to, &message);
        }
    }

    #[test]
    fn list_on_any_fast_step_is_refused_with_or_without_the_placeholder() {
        let after =
            "selected = { name = \"b\", run = \"b\", timeout = 1 }\nwider = { name = \"c\", run = \"c\", timeout = 1 }";
        for key in ["after_edit", "steps", "select", "selected", "wider"] {
            for run in ["a {tests}", "a"] {
                let step = format!("{{ name = \"a\", run = \"{run}\", list = \"list-tests\", timeout = 1 }}");
                let value = match key {
                    "after_edit" | "steps" => format!("[{step}]"),
                    _ => step,
                };
                let others = after.lines().filter(|line| !line.starts_with(&format!("{key} =")));
                let others = others.collect::<Vec<_>>().join("\n");
                let to = format!("[fast]\n{key} = {value}\n{others}\n[roles.executor]");
                let message =
                    format!(": fast.{key}.list (step \"a\"): is on a fast-check step, whose run is never split");
                refused("[roles.executor]", &to, &message);
            }
        }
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
            ("name = \"fmt\"", "gate.name (step 1)"),
            ("name = \"test\"", "gate.name (step 2)"),
            ("run = \"cargo test\"", "gate.run (step \"test\")"),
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
            (
                "name = \"test\"",
                "name = \"fmt\"",
                "gate.name (step \"fmt\")",
                "is used by two steps",
            ),
            ("timeout = 600", "timeout = 0", "gate.timeout (step \"test\")", "is 0"),
        ] {
            refused(from, to, &format!(": {field}: {problem}"));
        }
    }

    #[test]
    fn code_rules_and_core_limit_are_read_and_default_to_none() -> Result<(), ProjectFileError> {
        let project = parse_project(FULL)?;
        assert_eq!((project.code_rules, project.rules_core_limit), (Vec::new(), None));
        let set = FULL.replacen(
            "env_version = \"3\"",
            "env_version = \"3\"\ncode_rules = [\"rules/a.md\", \"rules/b.md\"]\nrules_core_limit = 150",
            1,
        );
        let project = parse_project(&set)?;
        assert_eq!(project.code_rules, ["rules/a.md", "rules/b.md"]);
        assert_eq!(project.rules_core_limit, Some(150));
        Ok(())
    }

    #[test]
    fn kinds_are_read_and_default_to_empty() -> Result<(), ProjectFileError> {
        assert!(parse_project(FULL)?.kinds.is_empty());
        let set = FULL.replacen(
            "env_version = \"3\"",
            "env_version = \"3\"\nkinds = [\"ui\", \"cli\"]",
            1,
        );
        assert_eq!(parse_project(&set)?.kinds, ["ui", "cli"]);
        Ok(())
    }

    #[test]
    fn a_project_file_with_an_accessibility_command_loads() -> Result<(), ProjectFileError> {
        assert_eq!(parse_project(FULL)?.accessibility_command, None);
        let set = FULL.replacen(
            "env_version = \"3\"",
            "env_version = \"3\"\nuser_interface = true\naccessibility_command = \"run-checks\"",
            1,
        );
        assert_eq!(
            parse_project(&set)?.accessibility_command.as_deref(),
            Some("run-checks")
        );
        Ok(())
    }

    #[test]
    fn bad_code_rules_and_core_limit_are_refused() {
        let outside = "is not a relative path inside the project";
        for (value, field, problem) in [
            ("code_rules = [\"a.md\", \"  \"]", "code_rules", "is blank"),
            ("code_rules = ['/a.md']", "code_rules", outside),
            ("code_rules = ['x/../../a.md']", "code_rules", outside),
            (
                "code_rules = [\"a.md\", \"a.md\"]",
                "code_rules",
                "names the same path twice",
            ),
            ("rules_core_limit = 0", "rules_core_limit", "is 0"),
        ] {
            let to = format!("{value}\nenv_version");
            refused("env_version", &to, &format!(": {field}: {problem}"));
        }
    }

    #[test]
    fn type_signs_are_read_in_order_and_default_to_none() -> Result<(), ProjectFileError> {
        assert_eq!(parse_project(FULL)?.type_signs, Vec::new());
        let set = format!(
            "{FULL}\n[[type_signs]]\nextension = \"ts\"\npattern = \": any\"\n\
             [[type_signs]]\nextension = \"py\"\npattern = \"Any\"\n"
        );
        let sign = |extension: &str, pattern: &str| DeclaredSign {
            extension: extension.into(),
            pattern: pattern.into(),
        };
        assert_eq!(
            parse_project(&set)?.type_signs,
            [sign("ts", ": any"), sign("py", "Any")]
        );
        Ok(())
    }

    #[test]
    fn blank_type_sign_values_are_refused() {
        for (extension, pattern) in [("ts", "  "), ("  ", "any")] {
            let to = format!("type_signs = [{{ extension = \"{extension}\", pattern = \"{pattern}\" }}]\nenv_version");
            refused("env_version", &to, ": type_signs: is blank");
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
