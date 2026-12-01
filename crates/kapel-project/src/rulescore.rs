//! The rules core of a new project, built from its principles and the general code rules, and its limit (R-109).

use kapel_env::codeprompt::prompt_section;
use kapel_env::coderules::CodeRules;
use kapel_env::rulescore::{CoreCheck, check_core};
use kapel_metrics::Settings;

/// The text of a new project's rules core.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RulesCore {
    text: String,
}

impl RulesCore {
    /// The non-blank principles in the given order, one per line break, then after a blank line the
    /// section of the general code rules. A project-only rule never enters (R-095).
    pub fn build(principles: &[String], code_rules: &CodeRules) -> RulesCore {
        let given: Vec<&str> = principles
            .iter()
            .map(String::as_str)
            .filter(|principle| !principle.trim().is_empty())
            .collect();
        let own = (!given.is_empty()).then(|| given.join("\n"));
        let general = prompt_section(&code_rules.for_new_project());
        let parts: Vec<String> = own.into_iter().chain(general).collect();
        RulesCore {
            text: parts.join("\n\n"),
        }
    }

    /// The whole core.
    pub fn text(&self) -> &str {
        &self.text
    }

    /// The whole core against the limit of the setting `rules_core_limit` (R-085).
    pub fn check(&self, settings: &Settings) -> CoreCheck {
        // A limit that cannot be read is 0, so that the check fails closed.
        let limit = settings.get("rules_core_limit");
        let limit = limit.and_then(|value| usize::try_from(value).ok());
        check_core(&[&self.text], limit.unwrap_or(0))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use RuleScope::{General, ProjectOnly};
    use kapel_env::coderules::{CodeRule, CodeRuleError, RuleScope};

    fn rules(given: &[(&str, RuleScope, &str)]) -> Result<CodeRules, CodeRuleError> {
        let rule = |&(id, scope, text): &(&str, RuleScope, &str)| CodeRule {
            id: id.into(),
            scope,
            text: text.into(),
        };
        CodeRules::new(given.iter().map(rule).collect())
    }

    fn principles(given: &[&str]) -> Vec<String> {
        given.iter().map(|text| text.to_string()).collect()
    }

    #[test]
    fn holds_principles_and_general_rules_only() {
        let set = rules(&[
            ("gen-a", General, "general one"),
            ("own-b", ProjectOnly, "only here"),
            ("gen-c", General, "general two"),
        ]);
        let core = set.map(|set| RulesCore::build(&principles(&["quality", "checks"]), &set));
        let text = core.map(|core| core.text().to_string()).unwrap_or_default();
        for held in ["quality", "checks", "gen-a", "general one", "gen-c", "general two"] {
            assert!(text.contains(held), "{held}");
        }
        for absent in ["own-b", "only here"] {
            assert!(!text.contains(absent), "{absent}");
        }
    }

    #[test]
    fn exact_text_of_a_small_sample() {
        let set = rules(&[("a", General, "  one\ntwo")]);
        let given = principles(&["second ", " \t", "", "  first"]);
        let core = set.map(|set| RulesCore::build(&given, &set));
        let expected = "second \n  first\n\n## Code rules of the project\n\n### a\n  one\ntwo";
        assert_eq!(core.as_ref().map(RulesCore::text), Ok(expected));
    }

    #[test]
    fn no_general_rules_gives_only_principles() {
        for given in [vec![], vec![("own", ProjectOnly, "only here")]] {
            let core = rules(&given).map(|set| RulesCore::build(&principles(&["a", "b"]), &set));
            assert_eq!(core.as_ref().map(RulesCore::text), Ok("a\nb"));
        }
    }

    #[test]
    fn no_principles_gives_only_the_rules_section() {
        let core = rules(&[("a", General, "one")]).map(|set| RulesCore::build(&principles(&[" "]), &set));
        let expected = "## Code rules of the project\n\n### a\none";
        assert_eq!(core.as_ref().map(RulesCore::text), Ok(expected));
    }

    #[test]
    fn at_the_limit_is_green_and_one_line_above_is_red() {
        let mut settings = Settings::default();
        assert_eq!(settings.change("rules_core_limit", 3, "center", "test", 1), Ok(()));
        for (given, lines, red) in [(["a\nb", "c"], 3, false), (["a\nb", "c\nd"], 4, true)] {
            let core = rules(&[]).map(|set| RulesCore::build(&principles(&given), &set));
            let check = core.map(|core| core.check(&settings));
            assert_eq!(check, Ok(CoreCheck { lines, limit: 3 }));
            assert_eq!(check.map(|check| check.is_red()), Ok(red));
        }
    }

    #[test]
    fn every_physical_line_of_multi_line_texts_counts() {
        // Two principle lines, a blank, the heading, a blank, the rule id and three lines of its text.
        let set = rules(&[("a", General, "one\n\nthree")]);
        let core = set.map(|set| RulesCore::build(&principles(&["p\nq"]), &set));
        let lines = core.map(|core| core.check(&Settings::default()).lines);
        assert_eq!(lines, Ok(9));
    }
}
