//! The project's setting `mutants` decides which units get mutants at the gate (R-154).

use kapel_env::declared::Value;
use kapel_journal::Recorded;
use kapel_project::sensitive::touches_sensitive;
use kapel_wire::declaredvalue::effective_settings;

/// Whether the unit gets mutants: `none` never, `all` always, `sensitive_paths` when `changed` touches `sensitive`.
pub fn mutants_wanted(value: &str, changed: &[String], sensitive: &[String]) -> Result<bool, String> {
    match value {
        "none" => Ok(false),
        "all" => Ok(true),
        "sensitive_paths" => Ok(touches_sensitive(changed, sensitive)),
        other => Err(format!("unknown value {other:?} of the setting mutants")),
    }
}

/// The value in force of the setting `mutants` and the sensitive paths of the project.
#[derive(Debug, Clone)]
pub struct MutantPick {
    pub value: String,
    pub sensitive: Vec<String>,
    /// The project's system declares the setting.
    pub declared: bool,
}

impl Default for MutantPick {
    fn default() -> Self {
        Self {
            value: "all".to_owned(),
            sensitive: Vec::new(),
            declared: false,
        }
    }
}

impl MutantPick {
    /// The value in force for `project`; `all` when the system declares none, as before the setting.
    pub fn read(events: &[Recorded], project: &str, sensitive: &[String]) -> Self {
        let found = effective_settings(events, project).unwrap_or_default().into_iter();
        let value = found
            .map(|one| one.setting)
            .find(|set| set.declaration.name == "mutants");
        match value.map(|set| set.current) {
            Some(Value::Text(value)) => Self {
                value,
                sensitive: sensitive.to_vec(),
                declared: true,
            },
            _ => Self::default(),
        }
    }

    /// Why the unit gets no mutants step; `None` when it gets one. Paths nobody can tell keep it.
    pub fn skipped(&self, changed: Option<&[String]>) -> Option<String> {
        match mutants_wanted(&self.value, changed.unwrap_or(&[]), &self.sensitive) {
            Ok(false) if self.value == "none" => Some("mutants: none by setting".to_owned()),
            Ok(false) if changed.is_some() => Some("mutants: no sensitive path touched".to_owned()),
            Err(error) => Some(format!("mutants: {error}")),
            _ => None,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_three_values_decide_and_an_unknown_one_is_an_error() {
        let paths = |list: &[&str]| list.iter().map(|path| (*path).to_owned()).collect::<Vec<_>>();
        let (sensitive, touched, other) = (paths(&["src/auth/"]), paths(&["src/auth/a.rs"]), paths(&["src/b.rs"]));
        assert_eq!(mutants_wanted("none", &touched, &sensitive), Ok(false));
        assert_eq!(mutants_wanted("all", &other, &sensitive), Ok(true));
        assert_eq!(mutants_wanted("sensitive_paths", &touched, &sensitive), Ok(true));
        assert_eq!(mutants_wanted("sensitive_paths", &other, &sensitive), Ok(false));
        assert!(mutants_wanted("some", &touched, &sensitive).is_err());
    }
}
