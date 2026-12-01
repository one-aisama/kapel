//! Which set of code rules a rules core was built from, as the journal keeps it (R-095).

use kapel_env::coderules::CodeRules;
use serde::{Deserialize, Serialize};
use serde_json::Value;

/// A caller's own set of code rules under the stable name its owner gives it. The name, not the
/// content, identifies the set: a later re-check follows the current content (R-085).
#[derive(Debug, Clone, Copy)]
pub struct OwnRules<'a> {
    name: &'a str,
    rules: &'a CodeRules,
}

impl<'a> OwnRules<'a> {
    /// None for a name that is blank after trim; any other name is kept unchanged.
    pub fn new(name: &'a str, rules: &'a CodeRules) -> Option<OwnRules<'a>> {
        (!name.trim().is_empty()).then_some(OwnRules { name, rules })
    }

    /// The name given by the owner.
    pub fn name(&self) -> &'a str {
        self.name
    }

    /// The set itself.
    pub fn rules(&self) -> &'a CodeRules {
        self.rules
    }
}

/// The set a rules core was built from.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "set", rename_all = "snake_case")]
pub enum RulesSource {
    BuiltIn,
    Own { name: String },
}

impl RulesSource {
    /// The source of a core built with the caller's own set, or without one.
    pub fn of(own: Option<OwnRules>) -> RulesSource {
        match own {
            Some(set) => RulesSource::Own {
                name: set.name.to_owned(),
            },
            None => RulesSource::BuiltIn,
        }
    }

    /// The source a journal keeps. An absent value, from a journal written before the field, is
    /// the built-in set; a present value that cannot be read, or that holds a key its variant does
    /// not have, is None, never the built-in set.
    pub fn read(kept: Option<&Value>) -> Option<RulesSource> {
        let Some(value) = kept else {
            return Some(RulesSource::BuiltIn);
        };
        // serde would also take an array such as `["built_in"]` for a tagged enum.
        let object = value.as_object()?;
        // serde ignores extra keys. A value it takes holds every key of its variant, so the
        // count alone tells whether there is another one.
        match RulesSource::deserialize(value).ok()? {
            RulesSource::BuiltIn => (object.len() == 1).then_some(RulesSource::BuiltIn),
            RulesSource::Own { name } => {
                (object.len() == 2 && !name.trim().is_empty()).then_some(RulesSource::Own { name })
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn empty_set() -> CodeRules {
        CodeRules::new(Vec::new()).expect("an empty set is valid")
    }

    #[test]
    fn blank_names_are_refused() {
        let rules = empty_set();
        for blank in ["", " ", " \t\n"] {
            assert!(OwnRules::new(blank, &rules).is_none());
        }
        let own = OwnRules::new(" team ", &rules).expect("a name");
        assert_eq!(own.name(), " team ");
        assert!(std::ptr::eq(own.rules(), &rules));
    }

    #[test]
    fn both_written_forms() {
        let own = RulesSource::Own { name: "team".into() };
        let cases = [
            (RulesSource::BuiltIn, r#"{"set":"built_in"}"#),
            (own, r#"{"set":"own","name":"team"}"#),
        ];
        for (source, text) in cases {
            assert_eq!(serde_json::to_string(&source).expect("written"), text);
            let kept: Value = serde_json::from_str(text).expect("json");
            assert_eq!(RulesSource::read(Some(&kept)), Some(source));
        }
    }

    #[test]
    fn source_of_each_case() {
        let rules = empty_set();
        assert_eq!(RulesSource::of(None), RulesSource::BuiltIn);
        let own = RulesSource::of(OwnRules::new("team", &rules));
        assert_eq!(own, RulesSource::Own { name: "team".into() });
    }

    #[test]
    fn absent_value_is_built_in() {
        assert_eq!(RulesSource::read(None), Some(RulesSource::BuiltIn));
    }

    #[test]
    fn broken_values_are_not_read() {
        let broken = [
            json!(null),
            json!({}),
            json!({"set": "other"}),
            json!({"set": null}),
            json!({"set": 1}),
            json!({"set": "own"}),
            json!({"set": "own", "name": ""}),
            json!({"set": "own", "name": " \t\n"}),
            json!({"set": "own", "name": null}),
            json!({"set": "own", "name": 1}),
            json!("built_in"),
            json!(true),
            json!(1),
            json!(["built_in"]),
            json!({"set": "built_in", "name": "x"}),
            json!({"set": "built_in", "extra": 1}),
            json!({"set": "own", "name": "team", "extra": 1}),
        ];
        for kept in broken {
            assert_eq!(RulesSource::read(Some(&kept)), None, "{kept}");
        }
    }
}
