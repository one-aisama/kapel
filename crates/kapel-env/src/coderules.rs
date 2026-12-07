//! Code rules with a scope mark, and the general ones that form a new project's template (R-095).

use std::collections::BTreeSet;

use serde::{Deserialize, Serialize};

/// Where a code rule applies. There is no default: every rule is marked explicitly.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum RuleScope {
    General,
    /// Belongs to one existing project only; never carried into the template.
    ProjectOnly,
}

/// One code rule; a missing or unknown scope fails to deserialize.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CodeRule {
    pub id: String,
    pub scope: RuleScope,
    pub text: String,
    /// Project kind words (ui, database, api, web) the rule is limited to; empty means every project.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub kinds: Vec<String>,
    /// The smallest unit size, in lines, the rule applies to.
    #[serde(default, skip_serializing_if = "is_zero")]
    pub min_unit_lines: u32,
}

fn is_zero(n: &u32) -> bool {
    *n == 0
}

/// Why a set of code rules is refused.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum CodeRuleError {
    BlankId,
    /// An id with a control character; it would break the id's sub-heading line in a prompt.
    ControlInId(String),
    BlankText(String),
    DuplicateId(String),
}

/// A validated set of code rules in the given order; it may be empty.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CodeRules {
    rules: Vec<CodeRule>,
    kinds: Vec<String>,
}

impl CodeRules {
    /// Refuses an id or a text that is blank after trim, an id with a control character
    /// (line breaks included), and a duplicate id.
    pub fn new(rules: Vec<CodeRule>) -> Result<CodeRules, CodeRuleError> {
        let mut ids = BTreeSet::new();
        for rule in &rules {
            if rule.id.trim().is_empty() {
                return Err(CodeRuleError::BlankId);
            }
            if rule.id.chars().any(char::is_control) {
                return Err(CodeRuleError::ControlInId(rule.id.clone()));
            }
            if rule.text.trim().is_empty() {
                return Err(CodeRuleError::BlankText(rule.id.clone()));
            }
            if !ids.insert(rule.id.as_str()) {
                return Err(CodeRuleError::DuplicateId(rule.id.clone()));
            }
        }
        Ok(CodeRules { rules, kinds: vec![] })
    }

    /// The rules, in the given order.
    pub fn rules(&self) -> &[CodeRule] {
        &self.rules
    }

    /// The rules that apply to a unit of `unit_lines` lines in a project of the given kinds.
    pub fn applicable(&self, project_kinds: &[&str], unit_lines: u32) -> Vec<&CodeRule> {
        let kind_fits =
            |r: &CodeRule| r.kinds.is_empty() || r.kinds.iter().any(|k| project_kinds.contains(&k.as_str()));
        let applies = |r: &&CodeRule| kind_fits(r) && unit_lines >= r.min_unit_lines;
        self.rules.iter().filter(applies).collect()
    }

    /// The same set, for a project of the given kinds.
    pub fn with_kinds(mut self, kinds: Vec<String>) -> CodeRules {
        self.kinds = kinds;
        self
    }

    /// The rules picked for a unit of `unit_lines` lines in the project of this set's kinds.
    pub fn picked(&self, unit_lines: u32) -> Vec<&CodeRule> {
        let kinds: Vec<&str> = self.kinds.iter().map(String::as_str).collect();
        self.applicable(&kinds, unit_lines)
    }

    /// The rules a new project starts with: exactly the general ones, unchanged.
    pub fn for_new_project(&self) -> CodeRules {
        let general = self.rules.iter().filter(|r| r.scope == RuleScope::General);
        CodeRules {
            rules: general.cloned().collect(),
            kinds: vec![],
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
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

    fn limited(id: &str, kinds: &[&str], min_unit_lines: u32) -> CodeRule {
        let kinds = kinds.iter().map(|k| k.to_string()).collect();
        CodeRule {
            kinds,
            min_unit_lines,
            ..rule(id, General, "t")
        }
    }

    fn ids(rules: Vec<&CodeRule>) -> Vec<&str> {
        rules.iter().map(|r| r.id.as_str()).collect()
    }

    #[test]
    fn kinds_alone_limit_a_rule_to_matching_projects() {
        let set = CodeRules::new(vec![limited("ui", &["ui", "web"], 0), limited("any", &[], 0)]);
        let pick = |kinds: &[&str]| set.as_ref().map(|s| ids(s.applicable(kinds, 1)).join(","));
        assert_eq!(pick(&["api", "web"]), Ok("ui,any".to_string()));
        assert_eq!(pick(&["api"]), Ok("any".to_string()));
        assert_eq!(pick(&[]), Ok("any".to_string()));
    }

    #[test]
    fn min_unit_lines_alone_limits_a_rule_to_big_units() {
        let set = CodeRules::new(vec![limited("big", &[], 100), limited("all", &[], 0)]);
        let pick = |lines| set.as_ref().map(|s| ids(s.applicable(&[], lines)).join(","));
        assert_eq!(pick(99), Ok("all".to_string()));
        assert_eq!(pick(100), Ok("big,all".to_string()));
    }

    #[test]
    fn kinds_and_size_must_both_fit() {
        let set = CodeRules::new(vec![limited("ui-text", &["ui"], 50)]);
        let pick = |kinds: &[&str], lines| set.as_ref().map(|s| s.applicable(kinds, lines).len());
        assert_eq!(pick(&["ui"], 50), Ok(1));
        assert_eq!(pick(&["ui"], 40), Ok(0));
        assert_eq!(pick(&["api"], 500), Ok(0));
    }

    #[test]
    fn old_json_without_the_new_fields_still_loads() {
        let parse = |json| serde_json::from_str::<CodeRule>(json);
        let old = parse(r#"{"id":"a","scope":"general","text":"t"}"#);
        assert_eq!(old.ok(), Some(rule("a", General, "t")));
        let new = parse(r#"{"id":"a","scope":"general","text":"t","kinds":["ui"],"min_unit_lines":7}"#);
        assert_eq!(new.ok(), Some(limited("a", &["ui"], 7)));
        assert!(parse(r#"{"id":"a","scope":"general","text":"t","min_unit_lines":-1}"#).is_err());
        assert!(parse(r#"{"id":"a","scope":"general","text":"t","kinds":"ui"}"#).is_err());
    }

    #[test]
    fn each_refusal() {
        for blank in ["", " \t\n"] {
            let no_id = CodeRules::new(vec![rule(blank, General, "t")]);
            assert_eq!(no_id, Err(CodeRuleError::BlankId));
            let no_text = CodeRules::new(vec![rule("a", General, blank)]);
            assert_eq!(no_text, Err(CodeRuleError::BlankText("a".into())));
        }
        let twice = vec![rule("a", General, "x"), rule("a", ProjectOnly, "y")];
        assert_eq!(CodeRules::new(twice), Err(CodeRuleError::DuplicateId("a".into())));
    }

    #[test]
    fn control_character_in_id_is_refused() {
        for id in ["a\nb", "a\rb", "a\tb"] {
            let refused = CodeRules::new(vec![rule(id, General, "t")]);
            assert_eq!(refused, Err(CodeRuleError::ControlInId(id.into())));
        }
        assert!(CodeRules::new(vec![rule("a", General, "one\r\n\ttwo")]).is_ok());
    }

    #[test]
    fn order_and_text_are_kept() {
        let given = vec![rule("b", General, "  second\n"), rule("a", ProjectOnly, "first")];
        let set = CodeRules::new(given.clone());
        assert_eq!(set.map(|s| s.rules().to_vec()), Ok(given));
        assert!(CodeRules::new(vec![]).is_ok_and(|s| s.rules().is_empty()));
    }

    #[test]
    fn new_project_gets_only_the_general_rules() {
        let (first, last) = (rule("c", General, " keep \n"), rule("a", General, "z"));
        let mixed = vec![first.clone(), rule("b", ProjectOnly, "y"), last.clone()];
        let template = CodeRules::new(mixed).map(|s| s.for_new_project());
        assert_eq!(template, CodeRules::new(vec![first, last]));
        let own = CodeRules::new(vec![rule("a", ProjectOnly, "x")]);
        assert_eq!(own.map(|s| s.for_new_project()), CodeRules::new(vec![]));
    }

    #[test]
    fn missing_or_unknown_scope_fails_to_deserialize() {
        let parse = |json| serde_json::from_str::<CodeRule>(json);
        let marked = parse(r#"{"id":"a","scope":"project_only","text":"t"}"#);
        assert_eq!(marked.ok(), Some(rule("a", ProjectOnly, "t")));
        assert!(parse(r#"{"id":"a","text":"t"}"#).is_err());
        assert!(parse(r#"{"id":"a","scope":"shared","text":"t"}"#).is_err());
        assert!(parse(r#"{"id":"a","scope":null,"text":"t"}"#).is_err());
    }

    #[test]
    fn each_scope_is_written_by_name_and_read_back() {
        for (scope, name) in [(General, "general"), (ProjectOnly, "project_only")] {
            let given = rule("a", scope, "t");
            let json = serde_json::to_string(&given);
            let expected = format!(r#"{{"id":"a","scope":"{name}","text":"t"}}"#);
            assert!(json.as_ref().is_ok_and(|j| *j == expected), "{json:?}");
            let back = json.and_then(|j| serde_json::from_str::<CodeRule>(&j));
            assert_eq!(back.ok(), Some(given));
        }
    }
}
