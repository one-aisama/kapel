//! The code rules section of the executor's starting prompt (R-095).

use crate::coderules::CodeRules;

/// The first line of the section.
pub const HEADING: &str = "## Code rules of the project";

/// Every rule of the set, of either scope, in the set's order, with its text verbatim.
/// An empty set gives `None`, so that no bare heading reaches the prompt.
pub fn prompt_section(rules: &CodeRules) -> Option<String> {
    if rules.rules().is_empty() {
        return None;
    }
    let mut parts = vec![HEADING.to_string()];
    for rule in rules.rules() {
        parts.push(format!("### {}\n{}", rule.id, rule.text));
    }
    Some(parts.join("\n\n"))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::coderules::{CodeRule, RuleScope};
    use RuleScope::{General, ProjectOnly};

    fn rule(id: &str, scope: RuleScope, text: &str) -> CodeRule {
        CodeRule {
            id: id.into(),
            scope,
            text: text.into(),
            kinds: vec![],
            min_unit_lines: 0,
        }
    }

    fn mixed() -> Vec<CodeRule> {
        vec![
            rule("z-last-by-name", General, "First line.\n\n  Third, indented.\n"),
            rule("m-own", ProjectOnly, "Only here:\n- one\n- two"),
            rule("a-first-by-name", General, "Short."),
        ]
    }

    #[test]
    fn holds_the_full_text_of_every_rule_of_both_scopes() {
        let section = CodeRules::new(mixed()).map(|s| prompt_section(&s));
        assert!(section.is_ok_and(|s| s.is_some_and(|s| { mixed().iter().all(|r| s.contains(&r.text)) })));
    }

    #[test]
    fn order_is_the_order_of_the_set() {
        let section = CodeRules::new(mixed()).map(|s| prompt_section(&s));
        let ids = section.map(|s| {
            let lines = s.unwrap_or_default();
            let subs = lines.lines().filter_map(|l| l.strip_prefix("### "));
            subs.map(String::from).collect::<Vec<_>>()
        });
        let expected = ["z-last-by-name", "m-own", "a-first-by-name"];
        assert_eq!(ids, Ok(expected.map(String::from).to_vec()));
    }

    #[test]
    fn exact_output_for_two_rules() {
        let two = vec![rule("b", General, "one\ntwo"), rule("a", ProjectOnly, "three")];
        let section = CodeRules::new(two).map(|s| prompt_section(&s));
        let expected = "## Code rules of the project\n\n### b\none\ntwo\n\n### a\nthree";
        assert_eq!(section, Ok(Some(expected.to_string())));
    }

    #[test]
    fn empty_set_gives_none() {
        let section = CodeRules::new(vec![]).map(|s| prompt_section(&s));
        assert_eq!(section, Ok(None));
    }

    #[test]
    fn new_project_section_holds_no_project_only_text() {
        let section = CodeRules::new(mixed()).map(|s| prompt_section(&s.for_new_project()));
        let section = section.ok().flatten().unwrap_or_default();
        for r in mixed() {
            assert_eq!(section.contains(&r.text), r.scope == General);
            assert_eq!(section.contains(&r.id), r.scope == General);
        }
    }
}
