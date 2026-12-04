//! Facts of a project, the domain of a declared setting and its values (R-144).

use serde::Deserialize;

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
}
