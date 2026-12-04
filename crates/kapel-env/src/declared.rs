//! The declaration of a setting read from TOML text, its domain, values and project facts (R-144).

use serde::Deserialize;

use crate::class::is_blank_text;

/// A recorded fact of a project that a default may depend on.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Fact {
    New,
    Existing,
    /// Serves a network or stores user data.
    Networked,
}

/// What values a setting may take.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Domain {
    /// A closed list of values.
    Values(Vec<String>),
    Number,
    Words,
}

/// A value of a setting.
#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(untagged)]
pub enum Value {
    Number(f64),
    Text(String),
    Words(Vec<String>),
}

impl Domain {
    /// True when the value is of this domain; a number is finite, a word has no whitespace.
    pub fn fits(&self, value: &Value) -> bool {
        match (self, value) {
            (Domain::Values(list), Value::Text(text)) => list.contains(text),
            (Domain::Number, Value::Number(number)) => number.is_finite(),
            (Domain::Words, Value::Words(words)) => {
                words.iter().all(|w| !w.is_empty() && !w.contains(char::is_whitespace))
            }
            _ => false,
        }
    }
}

/// A further default that holds for a project with this fact.
#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct FactDefault {
    pub fact: Fact,
    pub default: Value,
    /// Reason of this default.
    pub reason: String,
}

/// A declared setting.
#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Declaration {
    /// Lower case letters, digits and underscores.
    pub name: String,
    pub group: String,
    pub domain: Domain,
    pub default: Value,
    /// Reason of the default.
    pub reason: String,
    pub norm: Option<String>,
    pub clause: Option<String>,
    /// Further defaults by a fact of the project, in declaration order.
    #[serde(default)]
    pub fact_defaults: Vec<FactDefault>,
}

impl Declaration {
    /// The default and its reason for a project with these facts: the first matching further
    /// default in declaration order, else the plain default.
    pub fn default_for(&self, facts: &[Fact]) -> (&Value, &str) {
        let matching = self.fact_defaults.iter().find(|d| facts.contains(&d.fact));
        matching.map_or((&self.default, &self.reason), |d| (&d.default, &d.reason))
    }
}

/// Why a setting declaration is refused.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum DeclarationError {
    /// Not TOML of the declared shape, an unknown key included; carries the parser's message.
    Syntax(String),
    BadName(String),
    BlankGroup,
    BlankReason,
    EmptyDomain,
    DefaultOutsideDomain,
    /// Two further defaults name this fact.
    RepeatedFact(Fact),
}

/// Reads a declaration; refuses unknown keys, a bad name, a blank group or reason, a list domain
/// without values and a default outside the domain; further defaults are checked like the plain one,
/// and no two of them may name the same fact.
pub fn parse_declaration(text: &str) -> Result<Declaration, DeclarationError> {
    let declared: Declaration = toml::from_str(text).map_err(|e| DeclarationError::Syntax(e.to_string()))?;
    let allowed = |c: char| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '_';
    if declared.name.is_empty() || !declared.name.chars().all(allowed) {
        return Err(DeclarationError::BadName(declared.name));
    }
    if is_blank_text(&declared.group) {
        return Err(DeclarationError::BlankGroup);
    }
    let further = &declared.fact_defaults;
    if is_blank_text(&declared.reason) || further.iter().any(|d| is_blank_text(&d.reason)) {
        return Err(DeclarationError::BlankReason);
    }
    if matches!(&declared.domain, Domain::Values(list) if list.is_empty()) {
        return Err(DeclarationError::EmptyDomain);
    }
    let fits = |value| declared.domain.fits(value);
    if !fits(&declared.default) || !further.iter().all(|d| fits(&d.default)) {
        return Err(DeclarationError::DefaultOutsideDomain);
    }
    let mut earlier = Vec::new();
    for d in further {
        if earlier.contains(&d.fact) {
            return Err(DeclarationError::RepeatedFact(d.fact));
        }
        earlier.push(d.fact);
    }
    Ok(declared)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_value_fits_only_its_domain() {
        let text = |t: &str| Value::Text(t.into());
        let list = Domain::Values(vec!["off".into(), "on".into()]);
        assert!(list.fits(&text("on")));
        assert!(!list.fits(&text("strict")));
        assert!(!list.fits(&Value::Number(1.0)));
        assert!(Domain::Number.fits(&Value::Number(1.5)));
        assert!(!Domain::Number.fits(&Value::Number(f64::NAN)));
        assert!(!Domain::Number.fits(&Value::Number(f64::INFINITY)));
        assert!(!Domain::Number.fits(&text("1")));
        let words = |w: &str| Value::Words(vec!["a".into(), w.into()]);
        assert!(Domain::Words.fits(&words("one")));
        assert!(!Domain::Words.fits(&words("two words")));
        assert!(!Domain::Words.fits(&words("")));
        assert!(!Domain::Words.fits(&text("one")));
    }

    const SWITCH: &str = r#"
name = "tls_1"
group = "net"
domain = { values = ["off", "on"] }
default = "on"
reason = "safe"
"#;

    #[test]
    fn a_declaration_is_read() {
        let switch = Declaration {
            name: "tls_1".into(),
            group: "net".into(),
            domain: Domain::Values(vec!["off".into(), "on".into()]),
            default: Value::Text("on".into()),
            reason: "safe".into(),
            norm: None,
            clause: None,
            fact_defaults: Vec::new(),
        };
        assert_eq!(parse_declaration(SWITCH), Ok(switch));
        let number = SWITCH
            .replace("{ values = [\"off\", \"on\"] }", "\"number\"")
            .replace("\"on\"", "3");
        let text = format!("{number}norm = \"n\"\nclause = \"c1\"\n");
        assert!(parse_declaration(&text).is_ok_and(|d| d.default == Value::Number(3.0)
            && d.norm.as_deref() == Some("n")
            && d.clause.as_deref() == Some("c1")));
        let words = SWITCH
            .replace("{ values = [\"off\", \"on\"] }", "\"words\"")
            .replace("\"on\"", "[\"a\", \"b\"]");
        assert!(parse_declaration(&words).is_ok_and(|d| d.domain == Domain::Words));
    }

    #[test]
    fn a_bad_declaration_is_refused() {
        let refused = |from: &str, to: &str| parse_declaration(&SWITCH.replace(from, to));
        for key in ["extra", "levels"] {
            let result = parse_declaration(&format!("{SWITCH}{key} = 1\n"));
            assert!(matches!(result, Err(DeclarationError::Syntax(m)) if m.contains(key)));
        }
        for name in ["", "Tls", "a-b", "a b", "\u{e9}"] {
            let bad = DeclarationError::BadName(name.into());
            assert_eq!(refused("tls_1", name), Err(bad));
        }
        assert_eq!(refused("\"net\"", "\" \""), Err(DeclarationError::BlankGroup));
        assert_eq!(refused("\"safe\"", "\"\""), Err(DeclarationError::BlankReason));
        let empty = refused("[\"off\", \"on\"]", "[]");
        assert_eq!(empty, Err(DeclarationError::EmptyDomain));
        let outside = refused("default = \"on\"", "default = \"strict\"");
        assert_eq!(outside, Err(DeclarationError::DefaultOutsideDomain));
    }

    const FURTHER: &str = r#"
[[fact_defaults]]
fact = "networked"
default = "on"
reason = "exposed"
[[fact_defaults]]
fact = "new"
default = "off"
reason = "young"
"#;

    #[test]
    fn the_first_matching_fact_default_wins() {
        let plain = SWITCH.replace("default = \"on\"", "default = \"off\"");
        let parsed = parse_declaration(&format!("{plain}{FURTHER}"));
        assert!(parsed.is_ok(), "{parsed:?}");
        let Ok(declared) = parsed else { return };
        let (on, off) = (Value::Text("on".into()), Value::Text("off".into()));
        assert_eq!(declared.default_for(&[]), (&off, "safe"));
        assert_eq!(declared.default_for(&[Fact::Existing]), (&off, "safe"));
        assert_eq!(declared.default_for(&[Fact::New]), (&off, "young"));
        let both = [Fact::New, Fact::Networked];
        assert_eq!(declared.default_for(&both), (&on, "exposed"));
    }

    #[test]
    fn a_bad_fact_default_is_refused() {
        let refused = |from: &str, to: &str| parse_declaration(&format!("{SWITCH}{}", FURTHER.replace(from, to)));
        assert_eq!(refused("\"young\"", "\" \""), Err(DeclarationError::BlankReason));
        let outside = refused("\"off\"", "\"strict\"");
        assert_eq!(outside, Err(DeclarationError::DefaultOutsideDomain));
        for (from, to) in [("\"new\"", "\"old\""), ("reason = \"young\"", "")] {
            assert!(matches!(refused(from, to), Err(DeclarationError::Syntax(_))));
        }
        let twice = refused("\"new\"", "\"networked\"");
        assert_eq!(twice, Err(DeclarationError::RepeatedFact(Fact::Networked)));
    }
}
