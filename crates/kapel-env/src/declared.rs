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
}

/// Reads a declaration; refuses unknown keys, a bad name, a blank group or reason, a list domain
/// without values and a default outside the domain.
pub fn parse_declaration(text: &str) -> Result<Declaration, DeclarationError> {
    let declared: Declaration = toml::from_str(text).map_err(|e| DeclarationError::Syntax(e.to_string()))?;
    let allowed = |c: char| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '_';
    if declared.name.is_empty() || !declared.name.chars().all(allowed) {
        return Err(DeclarationError::BadName(declared.name));
    }
    if is_blank_text(&declared.group) {
        return Err(DeclarationError::BlankGroup);
    }
    if is_blank_text(&declared.reason) {
        return Err(DeclarationError::BlankReason);
    }
    if matches!(&declared.domain, Domain::Values(list) if list.is_empty()) {
        return Err(DeclarationError::EmptyDomain);
    }
    if !declared.domain.fits(&declared.default) {
        return Err(DeclarationError::DefaultOutsideDomain);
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
}
