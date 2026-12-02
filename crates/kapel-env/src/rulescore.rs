//! Where a rule is put, and the rules core must not be longer than its limit, or the check is red (R-085).

/// Result of checking the length of the rules core against the limit of the setting (R-106).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct CoreCheck {
    pub lines: usize,
    pub limit: usize,
}

impl CoreCheck {
    /// Red exactly when the core is longer than the limit.
    pub fn is_red(&self) -> bool {
        self.lines > self.limit
    }
}

/// Physical lines of all parts of the rules core, blank lines included.
pub fn core_lines(parts: &[&str]) -> usize {
    parts.iter().map(|part| part.lines().count()).sum()
}

/// Checks the whole core, all parts together, against the limit.
pub fn check_core(parts: &[&str], limit: usize) -> CoreCheck {
    CoreCheck {
        lines: core_lines(parts),
        limit,
    }
}

/// The form a rule is put in (R-085).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RuleForm {
    Guard,
    Check,
    Core,
    Skill,
    PathRule,
}

impl RuleForm {
    /// True for the forms of a rule that needs judgment: the core, a skill, a path-based rule.
    pub fn is_text(self) -> bool {
        matches!(self, Self::Core | Self::Skill | Self::PathRule)
    }
}

/// A rule and the form it is put in.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PlacedRule {
    pub id: String,
    pub form: RuleForm,
    /// Marked by the caller, never guessed from the text of the rule.
    pub no_exceptions: bool,
}

/// Warning for a rule without exceptions that is still text.
pub const CONVERT_TO_GUARD: &str = "convert to a guard";

/// A warning about the placement of one rule.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PlacementWarning {
    pub rule: String,
    pub warning: &'static str,
}

/// One warning, in the given order, for each rule marked "no exceptions" that is in a text form.
pub fn placement_warnings(rules: &[PlacedRule]) -> Vec<PlacementWarning> {
    rules
        .iter()
        .filter(|rule| rule.no_exceptions && rule.form.is_text())
        .map(|rule| PlacementWarning {
            rule: rule.id.clone(),
            warning: CONVERT_TO_GUARD,
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn blank_lines_count() {
        assert_eq!(core_lines(&["a\n\n  \nb\n"]), 4);
    }

    #[test]
    fn crlf_counts_as_one_break() {
        assert_eq!(core_lines(&["a\r\n\r\nb\r\n"]), 3);
    }

    #[test]
    fn final_newline_adds_no_line() {
        assert_eq!(core_lines(&["a\nb"]), 2);
        assert_eq!(core_lines(&["a\nb\n"]), 2);
    }

    #[test]
    fn empty_part_and_no_parts_have_no_lines() {
        assert_eq!(core_lines(&[""]), 0);
        assert_eq!(core_lines(&[]), 0);
        assert_eq!(core_lines(&["a", "", "b"]), 2);
    }

    #[test]
    fn equal_to_limit_is_green_and_one_above_is_red() {
        let at = check_core(&["a\nb\nc"], 3);
        assert_eq!(at, CoreCheck { lines: 3, limit: 3 });
        assert!(!at.is_red());
        assert!(check_core(&["a\nb\nc\nd"], 3).is_red());
    }

    #[test]
    fn parts_are_limited_together() {
        let parts = ["a\nb\n", "c\nd\n"];
        for part in parts {
            assert!(!check_core(&[part], 3).is_red());
        }
        assert!(check_core(&parts, 3).is_red());
    }

    #[test]
    fn larger_limit_turns_the_same_core_green() {
        let parts = ["a\nb\nc"];
        assert!(check_core(&parts, 2).is_red());
        assert!(!check_core(&parts, 5).is_red());
    }

    #[test]
    fn marked_rule_in_each_text_form_warns() {
        for form in [RuleForm::Core, RuleForm::Skill, RuleForm::PathRule] {
            let rules = [PlacedRule {
                id: "a".to_string(),
                form,
                no_exceptions: true,
            }];
            let expected = PlacementWarning {
                rule: "a".to_string(),
                warning: "convert to a guard",
            };
            assert_eq!(placement_warnings(&rules), [expected]);
        }
    }

    #[test]
    fn marked_guard_and_check_give_no_warning() {
        for form in [RuleForm::Guard, RuleForm::Check] {
            let rules = [PlacedRule {
                id: "a".to_string(),
                form,
                no_exceptions: true,
            }];
            assert_eq!(placement_warnings(&rules), []);
        }
    }

    #[test]
    fn unmarked_rule_in_every_form_gives_no_warning() {
        for form in [
            RuleForm::Guard,
            RuleForm::Check,
            RuleForm::Core,
            RuleForm::Skill,
            RuleForm::PathRule,
        ] {
            let rules = [PlacedRule {
                id: "a".to_string(),
                form,
                no_exceptions: false,
            }];
            assert_eq!(placement_warnings(&rules), []);
        }
    }

    #[test]
    fn order_is_kept_and_empty_list_gives_no_warnings() {
        let rules = ["b", "skip", "a"].map(|id| PlacedRule {
            id: id.to_string(),
            form: RuleForm::Core,
            no_exceptions: id != "skip",
        });
        let named: Vec<String> = placement_warnings(&rules)
            .into_iter()
            .map(|warning| warning.rule)
            .collect();
        assert_eq!(named, ["b", "a"]);
        assert_eq!(placement_warnings(&[]), []);
    }
}
