//! Run outcome: green, red or no result (R-064), and whether it counts as an attempt.

use serde::{Deserialize, Serialize};

/// Run outcome; the closed list of R-064. Unknown JSON values are rejected.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum RunOutcome {
    Green,
    Red,
    NoResult,
}

impl RunOutcome {
    /// Short English label for display; translations live in `locales/`.
    pub fn label(self) -> &'static str {
        match self {
            Self::Green => "green",
            Self::Red => "red",
            Self::NoResult => "no result",
        }
    }

    /// Whether the run counts as an attempt of the unit; "no result" does not (R-064).
    pub fn counts_as_attempt(self) -> bool {
        !matches!(self, Self::NoResult)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    use RunOutcome as O;
    // (value, machine name, English label, counts as attempt)
    const ALL: [(O, &str, &str, bool); 3] = [
        (O::Green, "green", "green", true),
        (O::Red, "red", "red", true),
        (O::NoResult, "no_result", "no result", false),
    ];

    #[test]
    fn roundtrip_every_value() -> Result<(), serde_json::Error> {
        for (o, machine, _, _) in ALL {
            let json = serde_json::to_string(&o)?;
            assert_eq!(json, format!("\"{}\"", machine));
            assert_eq!(serde_json::from_str::<RunOutcome>(&json)?, o);
        }
        Ok(())
    }

    #[test]
    fn foreign_value_is_error() {
        for bad in ["\"unknown\"", "\"Green\"", "\"\"", "\"verde\"", "5", "null"] {
            assert!(serde_json::from_str::<RunOutcome>(bad).is_err(), "{bad}");
        }
    }

    #[test]
    fn labels_and_attempt_flag_match_r064() {
        for (o, _, label, attempt) in ALL {
            assert_eq!(o.label(), label);
            assert_eq!(o.counts_as_attempt(), attempt);
        }
    }

    #[test]
    fn every_value_has_a_russian_translation() -> Result<(), toml::de::Error> {
        let keys = crate::ru_keys("run_outcome")?;
        assert_eq!(keys.len(), ALL.len());
        for (_, machine, _, _) in ALL {
            assert!(keys.iter().any(|k| k == machine), "{machine}");
        }
        Ok(())
    }
}
