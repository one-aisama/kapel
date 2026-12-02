//! Which code rules the rules keeper accepts: errors found twice and a mechanical check (R-094).

use std::collections::{BTreeMap, BTreeSet};
use std::fmt;

/// How many distinct times checks must find a class of error before a rule for it is accepted.
const MIN_FOUND: u32 = 2;

/// One time checks found an error of a class.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ErrorFound {
    pub class: String,
    /// Identifies that time, for example the check run and place.
    pub finding: String,
}

/// A proposed code rule against one class of error.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CodeRule {
    pub name: String,
    pub class: String,
    /// The mechanical check: a command or lint name. Blank counts as none.
    pub check: Option<String>,
}

/// A reason why a rule is refused: a failed condition of acceptance or a taken name.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Refusal {
    FoundTooRarely {
        found: u32,
    },
    NotMechanical,
    /// A different accepted rule already has this name.
    NameTaken,
}

impl fmt::Display for Refusal {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::FoundTooRarely { found } => write!(
                f,
                "checks found this class of error {found} time(s), at least {MIN_FOUND} are required"
            ),
            Self::NotMechanical => f.write_str("the rule has no mechanical check"),
            Self::NameTaken => f.write_str("a different accepted rule already has this name"),
        }
    }
}

/// Accepts a rule or names every condition it fails.
pub fn admit(rule: &CodeRule, found: &[ErrorFound]) -> Result<(), Vec<Refusal>> {
    let distinct: BTreeSet<&str> = found
        .iter()
        .filter(|error| error.class == rule.class)
        .map(|error| error.finding.as_str())
        .collect();
    let count = u32::try_from(distinct.len()).unwrap_or(u32::MAX);
    let mut refusals = Vec::new();
    if count < MIN_FOUND {
        refusals.push(Refusal::FoundTooRarely { found: count });
    }
    let check = rule.check.as_deref().unwrap_or_default();
    if check.trim().is_empty() {
        refusals.push(Refusal::NotMechanical);
    }
    if refusals.is_empty() { Ok(()) } else { Err(refusals) }
}

/// The accepted code rules, one per name.
#[derive(Debug, Default)]
pub struct RulesKeeper {
    rules: BTreeMap<String, CodeRule>,
}

impl RulesKeeper {
    /// Adds the rule only when admitted and its name is free. Offering an accepted rule again
    /// changes nothing; a different rule under its name is refused and the old one stays.
    /// A rule that is not admitted gets only the refusals of [`admit`].
    pub fn offer(&mut self, rule: CodeRule, found: &[ErrorFound]) -> Result<(), Vec<Refusal>> {
        admit(&rule, found)?;
        if self.rules.get(&rule.name).is_some_and(|kept| *kept != rule) {
            return Err(vec![Refusal::NameTaken]);
        }
        self.rules.insert(rule.name.clone(), rule);
        Ok(())
    }

    /// The accepted rules in name order.
    pub fn rules(&self) -> impl Iterator<Item = &CodeRule> {
        self.rules.values()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn found(class: &str, finding: &str) -> ErrorFound {
        ErrorFound {
            class: class.to_string(),
            finding: finding.to_string(),
        }
    }

    fn rule(check: Option<&str>) -> CodeRule {
        CodeRule {
            name: "r".to_string(),
            class: "a".to_string(),
            check: check.map(str::to_string),
        }
    }

    #[test]
    fn two_findings_and_a_check_are_accepted_once_per_name() {
        let two = [found("a", "1"), found("a", "2")];
        let accepted = rule(Some("lint"));
        assert_eq!(admit(&accepted, &two), Ok(()));
        let mut keeper = RulesKeeper::default();
        assert_eq!(keeper.offer(accepted.clone(), &two), Ok(()));
        assert_eq!(keeper.offer(accepted.clone(), &two), Ok(()));
        assert_eq!(keeper.rules().collect::<Vec<_>>(), [&accepted]);
    }

    #[test]
    fn a_different_rule_under_a_taken_name_is_refused_and_the_old_one_kept() {
        let errors = [found("a", "1"), found("a", "2"), found("b", "3"), found("b", "4")];
        let old = rule(Some("lint"));
        let mut keeper = RulesKeeper::default();
        assert_eq!(keeper.offer(old.clone(), &errors), Ok(()));
        let other_class = CodeRule {
            class: "b".to_string(),
            ..old.clone()
        };
        for different in [rule(Some("other")), other_class] {
            let refused = keeper.offer(different, &errors);
            assert_eq!(refused, Err(vec![Refusal::NameTaken]));
            assert_eq!(keeper.rules().collect::<Vec<_>>(), [&old]);
        }
        assert_eq!(
            Refusal::NameTaken.to_string(),
            "a different accepted rule already has this name"
        );
    }

    #[test]
    fn a_refused_rule_under_a_taken_name_gets_only_the_refusals_of_admit() {
        let two = [found("a", "1"), found("a", "2")];
        let old = rule(Some("lint"));
        let mut keeper = RulesKeeper::default();
        assert_eq!(keeper.offer(old.clone(), &two), Ok(()));
        let refused = keeper.offer(rule(None), &two);
        assert_eq!(refused, Err(vec![Refusal::NotMechanical]));
        assert_eq!(keeper.rules().collect::<Vec<_>>(), [&old]);
    }

    #[test]
    fn a_rule_without_a_check_is_offered_refused_and_not_kept() {
        let mut keeper = RulesKeeper::default();
        let refused = keeper.offer(rule(None), &[found("a", "1"), found("a", "2")]);
        assert_eq!(refused, Err(vec![Refusal::NotMechanical]));
        assert_eq!(keeper.rules().count(), 0);
    }

    #[test]
    fn one_finding_is_refused_with_the_reason_and_not_kept() {
        let mut keeper = RulesKeeper::default();
        let refused = keeper.offer(rule(Some("lint")), &[found("a", "1")]);
        assert_eq!(refused, Err(vec![Refusal::FoundTooRarely { found: 1 }]));
        assert_eq!(keeper.rules().count(), 0);
        assert_eq!(
            Refusal::FoundTooRarely { found: 1 }.to_string(),
            "checks found this class of error 1 time(s), at least 2 are required"
        );
    }

    #[test]
    fn a_missing_or_blank_check_is_refused_with_the_reason() {
        let two = [found("a", "1"), found("a", "2")];
        for check in [None, Some(""), Some("  ")] {
            let refused = admit(&rule(check), &two);
            assert_eq!(refused, Err(vec![Refusal::NotMechanical]));
        }
        assert_eq!(Refusal::NotMechanical.to_string(), "the rule has no mechanical check");
    }

    #[test]
    fn both_failures_give_both_reasons() {
        let both = vec![Refusal::FoundTooRarely { found: 0 }, Refusal::NotMechanical];
        assert_eq!(admit(&rule(None), &[]), Err(both));
    }

    #[test]
    fn a_repeated_finding_or_another_class_does_not_count() {
        let once = Err(vec![Refusal::FoundTooRarely { found: 1 }]);
        for second in [found("a", "1"), found("b", "2")] {
            let errors = [found("a", "1"), second];
            assert_eq!(admit(&rule(Some("lint")), &errors), once);
        }
    }
}
