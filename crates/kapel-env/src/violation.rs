//! Record of a violated text rule: which rule, where, who (R-087).

use serde_json::json;
use std::fmt;

use crate::devicecheck::EnvEvent;

/// The event kind of a violation; kapel-metrics counts it.
pub const RULE_VIOLATED: &str = "rule_violated";

/// Who found the violation.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FoundBy {
    Review,
    CenterAnalysis,
    Owner,
}

impl FoundBy {
    /// The snake_case name written to the journal.
    pub fn name(self) -> &'static str {
        match self {
            FoundBy::Review => "review",
            FoundBy::CenterAnalysis => "center_analysis",
            FoundBy::Owner => "owner",
        }
    }
}

/// Which field of a violation was empty or blank.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ViolationError {
    BlankRule,
    BlankPlace,
    BlankWho,
}

impl fmt::Display for ViolationError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            ViolationError::BlankRule => "the rule is blank",
            ViolationError::BlankPlace => "the place is blank",
            ViolationError::BlankWho => "who broke the rule is blank",
        })
    }
}

/// A violation with all of rule, place and who filled in.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Violation {
    rule: String,
    place: String,
    who: String,
    found_by: FoundBy,
}

impl Violation {
    /// Refuses a rule, place or who that is blank after trim.
    pub fn new(rule: &str, place: &str, who: &str, found_by: FoundBy) -> Result<Violation, ViolationError> {
        let filled = |value: &str, error| {
            if value.trim().is_empty() {
                Err(error)
            } else {
                Ok(value.to_string())
            }
        };
        Ok(Violation {
            rule: filled(rule, ViolationError::BlankRule)?,
            place: filled(place, ViolationError::BlankPlace)?,
            who: filled(who, ViolationError::BlankWho)?,
            found_by,
        })
    }

    pub fn rule(&self) -> &str {
        &self.rule
    }

    pub fn place(&self) -> &str {
        &self.place
    }

    pub fn who(&self) -> &str {
        &self.who
    }

    pub fn found_by(&self) -> FoundBy {
        self.found_by
    }

    /// The journal event of this violation.
    pub fn event(&self) -> EnvEvent {
        EnvEvent {
            kind: RULE_VIOLATED.into(),
            device: String::new(),
            package_version: None,
            data: json!({
                "rule": self.rule,
                "place": self.place,
                "who": self.who,
                "found_by": self.found_by.name(),
            }),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn each_blank_field_is_refused() {
        for blank in ["", " \t\n"] {
            let new = |r, p, w| Violation::new(r, p, w, FoundBy::Review);
            assert_eq!(new(blank, "p", "w"), Err(ViolationError::BlankRule));
            assert_eq!(new("r", blank, "w"), Err(ViolationError::BlankPlace));
            assert_eq!(new("r", "p", blank), Err(ViolationError::BlankWho));
        }
    }

    #[test]
    fn a_refused_violation_is_told_in_words() {
        let told = [
            ViolationError::BlankRule,
            ViolationError::BlankPlace,
            ViolationError::BlankWho,
        ]
        .map(|e| e.to_string());
        assert_eq!(
            told,
            ["the rule is blank", "the place is blank", "who broke the rule is blank"]
        );
    }

    #[test]
    fn event_carries_exactly_the_four_keys_for_every_finder() {
        let finders = [
            (FoundBy::Review, "review"),
            (FoundBy::CenterAnalysis, "center_analysis"),
            (FoundBy::Owner, "owner"),
        ];
        for (found_by, name) in finders {
            let event = Violation::new("r", "p", "w", found_by).map(|v| v.event());
            let expected = EnvEvent {
                kind: "rule_violated".into(),
                device: String::new(),
                package_version: None,
                data: json!({ "rule": "r", "place": "p", "who": "w", "found_by": name }),
            };
            assert_eq!(event, Ok(expected));
        }
    }
}
