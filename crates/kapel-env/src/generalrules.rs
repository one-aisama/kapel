//! The built-in general code rules of the new-project template (R-095).

use crate::coderules::{CodeRule, CodeRuleError, CodeRules, RuleScope};

const BUILT_IN: &str = include_str!("../../../templates/code-rules.json");

/// Why a text of general code rules is refused.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum GeneralRulesError {
    /// The text is not a list of code rules; holds the parser's message.
    BadJson(String),
    Rule(CodeRuleError),
    /// The id of a rule that is not marked general.
    NotGeneral(String),
}

/// The general code rules a new project starts with.
pub fn general_code_rules() -> Result<CodeRules, GeneralRulesError> {
    parse(BUILT_IN)
}

fn parse(text: &str) -> Result<CodeRules, GeneralRulesError> {
    let list: Vec<CodeRule> = serde_json::from_str(text).map_err(|e| GeneralRulesError::BadJson(e.to_string()))?;
    let rules = CodeRules::new(list).map_err(GeneralRulesError::Rule)?;
    match rules.rules().iter().find(|r| r.scope != RuleScope::General) {
        Some(other) => Err(GeneralRulesError::NotGeneral(other.id.clone())),
        None => Ok(rules),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn built_in_set_holds_only_general_rules() {
        let loaded = general_code_rules();
        let count = loaded.as_ref().map(|s| s.rules().len());
        assert_eq!(count, Ok(40));
        let all_general = |s: &CodeRules| s.rules().iter().all(|r| r.scope == RuleScope::General);
        assert!(loaded.as_ref().is_ok_and(all_general));
        assert!(loaded.is_ok_and(|s| s.for_new_project() == s));
    }

    #[test]
    fn bad_json_is_refused_with_the_parser_message() {
        let message = serde_json::from_str::<Vec<CodeRule>>("[{").map_err(|e| e.to_string());
        assert_eq!(parse("[{").err(), message.err().map(GeneralRulesError::BadJson));
    }

    #[test]
    fn invalid_rule_set_is_refused() {
        let blank = r#"[{"id":"a","scope":"general","text":" "}]"#;
        let expected = GeneralRulesError::Rule(CodeRuleError::BlankText("a".into()));
        assert_eq!(parse(blank), Err(expected));
    }

    #[test]
    fn rule_not_marked_general_is_refused() {
        let mixed = r#"[{"id":"a","scope":"general","text":"t"},
            {"id":"b","scope":"project_only","text":"t"}]"#;
        assert_eq!(parse(mixed), Err(GeneralRulesError::NotGeneral("b".into())));
    }

    #[test]
    fn marked_rules_carry_their_kinds() {
        let set = general_code_rules();
        let kinds_of = |id: &str| {
            set.as_ref()
                .ok()
                .and_then(|s| s.rules().iter().find(|r| r.id == id))
                .map(|r| r.kinds.join(","))
        };
        for (id, kind) in [
            ("ui-states", "ui"),
            ("ui-components", "ui"),
            ("db-types", "database"),
            ("api-auth", "api"),
            ("sec-web", "web"),
        ] {
            assert_eq!(kinds_of(id).as_deref(), Some(kind), "{id}");
        }
        assert_eq!(kinds_of("one-home").as_deref(), Some(""));
    }

    #[test]
    fn project_without_kinds_gets_none_of_the_marked_rules() {
        let set = general_code_rules();
        let picked: Vec<String> = set
            .iter()
            .flat_map(|s| s.applicable(&[], 1))
            .map(|r| r.id.clone())
            .collect();
        let has = |id: &str| picked.iter().any(|p| p == id);
        let marked = ["ui-", "db-", "api-", "sec-web"];
        assert!(!picked.iter().any(|p| marked.iter().any(|m| p.starts_with(m))));
        assert!(has("err-no-silent") && has("one-home") && has("names") && has("sec-secrets"));
        assert!(!picked.is_empty());
    }
}
