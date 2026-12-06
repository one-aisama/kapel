//! The rules core of a new project, built from its principles and the general code rules, and its limit (R-109).

use kapel_env::codeprompt::prompt_section;
use kapel_env::coderules::CodeRules;
use kapel_env::generalrules::{GeneralRulesError, general_code_rules};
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

    /// The core of a new project of the template: built with the caller's set of code rules, or
    /// without one with the built-in general rules, whose load error is returned (R-095).
    pub fn for_template(principles: &[String], own_rules: Option<&CodeRules>) -> Result<RulesCore, GeneralRulesError> {
        match own_rules {
            Some(set) => Ok(RulesCore::build(principles, set)),
            None => general_code_rules().map(|built_in| RulesCore::build(principles, &built_in)),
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
            kinds: vec![],
            min_unit_lines: 0,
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

    #[test]
    fn template_without_own_rules_takes_every_built_in_rule() {
        let given = principles(&["quality", "checks"]);
        let core = RulesCore::for_template(&given, None);
        let built_in = general_code_rules();
        let expected = built_in.clone().map(|set| RulesCore::build(&given, &set));
        assert_eq!(core, expected);
        let text = core.map(|core| core.text().to_string()).unwrap_or_default();
        let set = built_in.ok();
        let held = set.as_ref().map(CodeRules::rules).unwrap_or_default();
        assert!(!held.is_empty());
        for rule in held {
            assert!(text.contains(&rule.id), "{}", rule.id);
            assert!(text.contains(&rule.text), "{}", rule.id);
        }
    }

    #[test]
    fn sample_new_project_of_the_template_is_green() {
        let given = principles(&["quality", "small units", "checks first", "no secrets", "English"]);
        let core = RulesCore::for_template(&given, None);
        let check = core.map(|core| core.check(&Settings::default()));
        assert_eq!(check.as_ref().map(|check| check.limit), Ok(200));
        assert_eq!(check.map(|check| check.is_red()), Ok(false));
    }

    #[test]
    fn template_leaves_the_limit_minus_the_rules_section_to_principles() {
        let settings = Settings::default();
        let section = general_code_rules().ok().and_then(|set| prompt_section(&set));
        let section_lines = section.map_or(0, |section| section.lines().count());
        assert!(section_lines > 0);
        let limit = RulesCore::for_template(&[], None).map(|core| core.check(&settings).limit);
        let limit = limit.unwrap_or(0);
        // One blank line parts the principles from the section.
        let room = limit.saturating_sub(section_lines + 1);
        assert!(room > 0);
        for (count, red) in [(room, false), (room + 1, true)] {
            let core = RulesCore::for_template(&vec!["principle".to_string(); count], None);
            let check = core.map(|core| core.check(&settings));
            let lines = section_lines + 1 + count;
            assert_eq!(check, Ok(CoreCheck { lines, limit }));
            assert_eq!(check.map(|check| check.is_red()), Ok(red));
        }
    }

    #[test]
    fn template_with_own_rules_takes_no_built_in_rule() {
        let set = rules(&[("mine", General, "my rule"), ("own-b", ProjectOnly, "only here")]);
        let core = set.map(|set| RulesCore::for_template(&principles(&["quality"]), Some(&set)));
        let text = core.map(|core| core.map(|core| core.text().to_string()));
        let expected = "quality\n\n## Code rules of the project\n\n### mine\nmy rule";
        assert_eq!(text, Ok(Ok(expected.to_string())));
    }
}
