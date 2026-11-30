//! Small and obvious edit fork: decided by numbers, not by the mark alone (R-051).

/// Limits of the fork; the value comes from settings, the default lives only here.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SmallEditLimits {
    pub max_lines: u32,
}

impl Default for SmallEditLimits {
    fn default() -> Self {
        Self { max_lines: 30 }
    }
}

/// Facts about one edit, counted by the program.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct EditFacts {
    pub from_spec: bool,
    pub marked_small_obvious: bool,
    pub lines: u32,
    pub files_edited: u32,
    pub has_check: bool,
}

/// Where the edit goes.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ForkDecision {
    RunningAtOnce,
    ToProject { reason: String },
    NotApplicable,
}

/// Decide the fork; the first failed condition is named.
pub fn small_fork(facts: &EditFacts, limits: &SmallEditLimits) -> ForkDecision {
    if facts.from_spec {
        return ForkDecision::NotApplicable;
    }
    let reason = if !facts.marked_small_obvious {
        "not marked small and obvious"
    } else if facts.lines > limits.max_lines {
        "more lines than the limit"
    } else if facts.files_edited != 1 {
        "not exactly one file edited"
    } else if !facts.has_check {
        "no check for the edit"
    } else {
        return ForkDecision::RunningAtOnce;
    };
    ForkDecision::ToProject {
        reason: reason.to_string(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn small() -> EditFacts {
        EditFacts {
            from_spec: false,
            marked_small_obvious: true,
            lines: 30,
            files_edited: 1,
            has_check: true,
        }
    }

    fn reason(f: EditFacts) -> String {
        match small_fork(&f, &SmallEditLimits::default()) {
            ForkDecision::ToProject { reason } => reason,
            other => format!("unexpected {other:?}"),
        }
    }

    #[test]
    fn thirty_lines_one_file_with_check_runs_at_once() {
        assert_eq!(
            small_fork(&small(), &SmallEditLimits::default()),
            ForkDecision::RunningAtOnce
        );
    }

    #[test]
    fn each_failed_condition_goes_to_project_with_its_reason() {
        let lines = reason(EditFacts { lines: 31, ..small() });
        let files = reason(EditFacts {
            files_edited: 2,
            ..small()
        });
        let check = reason(EditFacts {
            has_check: false,
            ..small()
        });
        let mark = reason(EditFacts {
            marked_small_obvious: false,
            ..small()
        });
        let all = [&lines, &files, &check, &mark];
        for (i, a) in all.iter().enumerate() {
            assert!(a.as_str() != "" && !a.starts_with("unexpected"));
            assert!(all.iter().skip(i + 1).all(|b| a != b));
        }
    }

    #[test]
    fn first_failed_condition_is_named_and_limit_is_settable() {
        let both = EditFacts {
            lines: 31,
            files_edited: 2,
            ..small()
        };
        assert_eq!(reason(both), lines_reason());
        let wide = SmallEditLimits { max_lines: 40 };
        let f = EditFacts { lines: 31, ..small() };
        assert_eq!(small_fork(&f, &wide), ForkDecision::RunningAtOnce);
    }

    fn lines_reason() -> String {
        reason(EditFacts { lines: 31, ..small() })
    }

    #[test]
    fn spec_edit_is_not_applicable() {
        let f = EditFacts {
            from_spec: true,
            lines: 80,
            files_edited: 2,
            ..small()
        };
        assert_eq!(small_fork(&f, &SmallEditLimits::default()), ForkDecision::NotApplicable);
    }
}
