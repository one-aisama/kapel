//! The systems a project requires its gate to be green on, a project setting (R-133, R-106).

use kapel_device::card::Os;
use serde::Deserialize;

/// A non-empty list of distinct systems in the project's order. The value comes from the caller:
/// there is no built-in default. The field is private so the checks cannot be bypassed.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(try_from = "Vec<Os>")]
pub struct RequiredSystems(Vec<Os>);

/// Why a list of required systems is refused.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RequiredError {
    /// A gate that requires nothing would be green with no result.
    Empty,
    /// The system is listed more than once.
    Duplicate(Os),
}

impl std::fmt::Display for RequiredError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Empty => f.write_str("the list of required systems is empty"),
            Self::Duplicate(os) => write!(f, "required system {} is listed twice", system_name(*os)),
        }
    }
}

impl std::error::Error for RequiredError {}

impl RequiredSystems {
    /// Check the list: not empty and without repeats; the order is kept.
    pub fn new(systems: Vec<Os>) -> Result<Self, RequiredError> {
        if systems.is_empty() {
            return Err(RequiredError::Empty);
        }
        for (index, os) in systems.iter().enumerate() {
            if systems[..index].contains(os) {
                return Err(RequiredError::Duplicate(*os));
            }
        }
        Ok(Self(systems))
    }

    /// The required systems in the project's order.
    pub fn systems(&self) -> &[Os] {
        &self.0
    }

    /// Whether the gate must be green on this system.
    pub fn contains(&self, os: Os) -> bool {
        self.0.contains(&os)
    }
}

impl TryFrom<Vec<Os>> for RequiredSystems {
    type Error = RequiredError;

    fn try_from(systems: Vec<Os>) -> Result<Self, RequiredError> {
        Self::new(systems)
    }
}

/// The word the config uses for a system.
pub fn system_name(os: Os) -> &'static str {
    match os {
        Os::Linux => "linux",
        Os::Windows => "windows",
        Os::Macos => "macos",
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn parse(json: &str) -> Result<RequiredSystems, serde_json::Error> {
        serde_json::from_str(json)
    }

    #[test]
    fn linux_and_windows_are_accepted_in_order() {
        let required = RequiredSystems::new(vec![Os::Linux, Os::Windows]).unwrap();
        assert_eq!(required.systems(), [Os::Linux, Os::Windows]);
        assert!(required.contains(Os::Linux) && required.contains(Os::Windows));
        assert!(!required.contains(Os::Macos));
        assert_eq!(parse(r#"["linux","windows"]"#).unwrap(), required);
        let reversed = parse(r#"["windows","linux"]"#).unwrap();
        assert_eq!(reversed.systems(), [Os::Windows, Os::Linux]);
    }

    #[test]
    fn empty_and_duplicate_lists_are_refused() {
        let duplicate = vec![Os::Linux, Os::Windows, Os::Linux];
        assert_eq!(RequiredSystems::new(vec![]), Err(RequiredError::Empty));
        assert_eq!(
            RequiredSystems::new(duplicate),
            Err(RequiredError::Duplicate(Os::Linux))
        );
        let empty = parse("[]").unwrap_err().to_string();
        assert!(empty.contains(&RequiredError::Empty.to_string()), "{empty}");
        let twice = parse(r#"["windows","windows"]"#).unwrap_err().to_string();
        assert!(
            twice.contains(&RequiredError::Duplicate(Os::Windows).to_string()),
            "{twice}"
        );
    }

    #[test]
    fn unknown_name_does_not_deserialize() {
        assert!(parse(r#"["linux","beos"]"#).is_err());
        assert!(parse(r#"["Linux"]"#).is_err());
    }

    #[test]
    fn system_name_matches_what_deserializes() {
        for os in [Os::Linux, Os::Windows, Os::Macos] {
            let json = format!("[\"{}\"]", system_name(os));
            assert_eq!(parse(&json).unwrap().systems(), [os]);
        }
    }
}
