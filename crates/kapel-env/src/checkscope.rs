//! The scope of a check: its step, paths and setting, and where it applies (R-145).

use std::fmt;

/// The step a check runs at.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum Step {
    Skeleton,
    #[default]
    Gate,
    Release,
}

/// The scope of a check.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct CheckScope {
    pub step: Step,
    /// Files and folders without a final slash; empty means all paths.
    pub paths: Vec<String>,
    /// The name of the setting that switches the check.
    pub setting: Option<String>,
    /// The value the setting must have for the check to run; none means any value but off or none.
    pub setting_value: Option<String>,
    /// The boolean key of the project file that must be true for the check to run.
    pub when_key: Option<String>,
}

impl CheckScope {
    /// True if the check has no paths, or one of them is a touched path or a folder above it.
    pub fn applies_to(&self, touched: &[&str]) -> bool {
        self.paths.is_empty()
            || touched.iter().any(|path| {
                self.paths.iter().any(|entry| {
                    path.strip_prefix(entry.as_str())
                        .is_some_and(|rest| rest.is_empty() || rest.starts_with('/'))
                })
            })
    }
}

/// What is wrong with a scope line.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ScopeProblem {
    UnknownKey,
    UnknownStep,
    RepeatedKey,
    EmptyValue,
}

/// A bad scope line; `line` counts from 1.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ScopeError {
    pub line: usize,
    pub problem: ScopeProblem,
}

impl fmt::Display for ScopeError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let problem = match self.problem {
            ScopeProblem::UnknownKey => "unknown key",
            ScopeProblem::UnknownStep => "unknown step",
            ScopeProblem::RepeatedKey => "repeated key",
            ScopeProblem::EmptyValue => "empty value",
        };
        write!(f, "line {}: {problem}", self.line)
    }
}

impl std::error::Error for ScopeError {}

/// Reads the `#kapel <key>: <value>` lines of the leading block of comments and blank lines.
pub fn read_scope(script: &str) -> Result<CheckScope, ScopeError> {
    let mut scope = CheckScope::default();
    let mut seen = Vec::new();
    let header = script
        .lines()
        .take_while(|line| line.trim().is_empty() || line.trim_start().starts_with('#'));
    for (index, text) in header.enumerate() {
        let Some(rest) = text.strip_prefix("#kapel") else {
            continue;
        };
        if !(rest.is_empty() || rest.starts_with(char::is_whitespace)) {
            continue;
        }
        let fail = |problem| ScopeError {
            line: index + 1,
            problem,
        };
        let (key, value) = rest.split_once(':').unwrap_or((rest, ""));
        let (key, value) = (key.trim(), value.trim());
        if !["step", "paths", "setting", "when"].contains(&key) {
            return Err(fail(ScopeProblem::UnknownKey));
        }
        if seen.contains(&key) {
            return Err(fail(ScopeProblem::RepeatedKey));
        }
        seen.push(key);
        if value.is_empty() {
            return Err(fail(ScopeProblem::EmptyValue));
        }
        match key {
            "step" => {
                scope.step = match value {
                    "skeleton" => Step::Skeleton,
                    "gate" => Step::Gate,
                    "release" => Step::Release,
                    _ => return Err(fail(ScopeProblem::UnknownStep)),
                };
            }
            "paths" => {
                for entry in value.split(',') {
                    let entry = entry.trim().trim_end_matches('/');
                    if entry.is_empty() {
                        return Err(fail(ScopeProblem::EmptyValue));
                    }
                    scope.paths.push(entry.to_string());
                }
            }
            "when" => scope.when_key = Some(value.to_string()),
            _ => {
                let (name, wanted) = match value.split_once('=') {
                    Some((name, wanted)) => (name, Some(wanted)),
                    None => (value, None),
                };
                if name.is_empty() || wanted == Some("") {
                    return Err(fail(ScopeProblem::EmptyValue));
                }
                scope.setting = Some(name.to_string());
                scope.setting_value = wanted.map(str::to_string);
            }
        }
    }
    Ok(scope)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn default_scope_is_a_gate_check_for_all_paths_without_a_setting() {
        let scope = CheckScope::default();
        assert_eq!(scope.step, Step::Gate);
        assert!(scope.paths.is_empty());
        assert_eq!(scope.setting, None);
        assert_eq!(scope.setting_value, None);
    }

    #[test]
    fn a_setting_is_a_name_or_a_name_with_a_value() {
        let named = read_scope("#kapel setting: ui").map(|s| (s.setting, s.setting_value));
        assert_eq!(named, Ok((Some("ui".to_string()), None)));
        let valued = read_scope("#kapel setting: ui=check").map(|s| (s.setting, s.setting_value));
        assert_eq!(valued, Ok((Some("ui".to_string()), Some("check".to_string()))));
        for line in ["#kapel setting: =check", "#kapel setting: ui="] {
            let problem = ScopeError {
                line: 1,
                problem: ScopeProblem::EmptyValue,
            };
            assert_eq!(read_scope(line), Err(problem));
        }
    }

    #[test]
    fn error_text_names_the_line_and_the_problem() {
        for (problem, text) in [
            (ScopeProblem::UnknownKey, "line 3: unknown key"),
            (ScopeProblem::UnknownStep, "line 3: unknown step"),
            (ScopeProblem::RepeatedKey, "line 3: repeated key"),
            (ScopeProblem::EmptyValue, "line 3: empty value"),
        ] {
            assert_eq!(ScopeError { line: 3, problem }.to_string(), text);
        }
    }

    #[test]
    fn script_without_scope_lines_gets_the_defaults() {
        let scope = read_scope("#!/bin/sh\n#kapellmeister: no\nexit 0\n");
        assert_eq!(scope, Ok(CheckScope::default()));
    }

    #[test]
    fn all_keys_are_read_from_the_leading_block() {
        let script = "#!/bin/sh\r\n# about\r\n\r\n#kapel step: release\r\n\
                      #kapel paths: src/, a.toml\r\n#kapel setting: strict\r\n\
                      true\r\n#kapel step: skeleton\r\n";
        let expected = CheckScope {
            step: Step::Release,
            paths: vec!["src".to_string(), "a.toml".to_string()],
            setting: Some("strict".to_string()),
            setting_value: None,
            when_key: None,
        };
        assert_eq!(read_scope(script), Ok(expected));
    }

    #[test]
    fn a_when_line_names_the_key_of_the_project_file() {
        let scope = read_scope("#kapel when: user_interface\ntrue");
        assert_eq!(
            scope.map(|scope| scope.when_key),
            Ok(Some("user_interface".to_string()))
        );
    }

    #[test]
    fn each_step_is_known() {
        for (name, step) in [("skeleton", Step::Skeleton), ("gate", Step::Gate)] {
            let scope = read_scope(&format!("#kapel step: {name}"));
            assert_eq!(scope.map(|scope| scope.step), Ok(step));
        }
    }

    #[test]
    fn bad_lines_are_errors_that_name_the_line() {
        for (line, problem) in [
            ("#kapel mode: gate", ScopeProblem::UnknownKey),
            ("#kapel when:  ", ScopeProblem::EmptyValue),
            ("#kapel step: merge", ScopeProblem::UnknownStep),
            ("#kapel setting: b", ScopeProblem::RepeatedKey),
            ("#kapel step:  ", ScopeProblem::EmptyValue),
            ("#kapel paths", ScopeProblem::EmptyValue),
            ("#kapel paths: a,,b", ScopeProblem::EmptyValue),
            ("#kapel paths: /", ScopeProblem::EmptyValue),
        ] {
            let script = format!("#!/bin/sh\n#kapel setting: a\n{line}\n");
            assert_eq!(read_scope(&script), Err(ScopeError { line: 3, problem }));
        }
        let error = read_scope("#kapel x: y").map_err(|error| error.to_string());
        assert_eq!(error, Err("line 1: unknown key".to_string()));
    }

    #[test]
    fn check_without_paths_always_applies() {
        assert!(CheckScope::default().applies_to(&[]));
        assert!(CheckScope::default().applies_to(&["a.rs"]));
    }

    #[test]
    fn listed_paths_match_files_and_whole_folder_components() {
        let scope = CheckScope {
            paths: vec!["src/env".to_string(), "a.toml".to_string()],
            ..CheckScope::default()
        };
        assert!(scope.applies_to(&["b", "src/env/x.rs"]));
        assert!(scope.applies_to(&["a.toml"]));
        assert!(!scope.applies_to(&["src/envy/x.rs", "a.toml.bak", "src", "x/a.toml"]));
        assert!(!scope.applies_to(&[]));
    }
}
