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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn default_scope_is_a_gate_check_for_all_paths_without_a_setting() {
        let scope = CheckScope::default();
        assert_eq!(scope.step, Step::Gate);
        assert!(scope.paths.is_empty());
        assert_eq!(scope.setting, None);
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
