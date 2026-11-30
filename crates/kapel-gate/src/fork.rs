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

/// A non-blocking finding of a review is its own edit and is never appended to the task of
/// another unit; it never comes from the Spec, so the result is never `NotApplicable`.
pub fn finding_fork(
    lines: u32,
    files_edited: u32,
    has_check: bool,
    marked_small_obvious: bool,
    limits: &SmallEditLimits,
) -> ForkDecision {
    let facts = EditFacts {
        from_spec: false,
        marked_small_obvious,
        lines,
        files_edited,
        has_check,
    };
    small_fork(&facts, limits)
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

    #[test]
    fn marked_small_finding_with_check_runs_at_once() {
        let l = SmallEditLimits::default();
        assert_eq!(finding_fork(30, 1, true, true, &l), ForkDecision::RunningAtOnce);
    }

    #[test]
    fn failed_finding_goes_to_project_and_is_never_not_applicable() {
        let l = SmallEditLimits::default();
        for (lines, files, check, mark) in [
            (31, 1, true, true),
            (30, 2, true, true),
            (30, 1, false, true),
            (30, 1, true, false),
        ] {
            match finding_fork(lines, files, check, mark, &l) {
                ForkDecision::ToProject { reason } => assert!(!reason.is_empty()),
                other => panic!("unexpected {other:?}"),
            }
        }
        for lines in [0, 30, 500] {
            for files in [0, 1, 3] {
                let d = finding_fork(lines, files, true, true, &l);
                assert_ne!(d, ForkDecision::NotApplicable);
            }
        }
    }
}
