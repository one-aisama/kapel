//! Local runner: the run limiter read from the text of the local machine config (R-053).

use std::collections::BTreeMap;

use serde::Deserialize;

/// Exit code by which the limiter says it is busy, unless the config names another.
const DEFAULT_BUSY_CODE: i32 = 78;

/// The run limiter of this machine.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(default)]
pub struct Limiter {
    /// Command prefix; empty means that runs start directly.
    #[serde(rename = "limiter")]
    pub prefix: Vec<String>,
    /// Environment variables for the limiter.
    #[serde(rename = "limiter_env")]
    pub env: BTreeMap<String, String>,
    /// Exit code that means the limiter is busy.
    #[serde(rename = "limiter_busy_code")]
    pub busy_code: i32,
}

impl Default for Limiter {
    fn default() -> Self {
        Self {
            prefix: Vec::new(),
            env: BTreeMap::new(),
            busy_code: DEFAULT_BUSY_CODE,
        }
    }
}

/// Parses the limiter from the config text; other keys are ignored.
pub fn parse_limiter(config_text: &str) -> Result<Limiter, toml::de::Error> {
    toml::from_str(config_text)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn empty_text_gives_defaults() {
        let expected = Limiter {
            prefix: Vec::new(),
            env: BTreeMap::new(),
            busy_code: 78,
        };
        assert_eq!(parse_limiter(""), Ok(expected));
    }

    #[test]
    fn reads_all_keys_and_ignores_others() {
        let text = r#"
            limiter = ["sample-limit", "--"]
            limiter_busy_code = 42
            unrelated = true

            [limiter_env]
            SAMPLE_SLOTS = "3"
        "#;
        let expected = Limiter {
            prefix: vec!["sample-limit".to_owned(), "--".to_owned()],
            env: BTreeMap::from([("SAMPLE_SLOTS".to_owned(), "3".to_owned())]),
            busy_code: 42,
        };
        assert_eq!(parse_limiter(text), Ok(expected));
    }

    #[test]
    fn wrong_type_is_an_error() {
        for text in [
            r#"limiter = "sample-limit""#,
            "limiter_env = { SAMPLE_SLOTS = 3 }",
            r#"limiter_busy_code = "42""#,
        ] {
            assert!(parse_limiter(text).is_err(), "accepted: {text}");
        }
    }
}
