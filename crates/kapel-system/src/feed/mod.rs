//! The feeding layer: the only part of a system's handling that differs between harnesses (R-132).
//!
//! The rest of the crate stays harness-neutral and does not depend on this module.

pub mod claude_code;

use crate::system::{System, SystemError};

/// A harness that Kapel knows how to name.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Harness {
    ClaudeCode,
}

impl Harness {
    /// The first version connects only Claude Code (R-130).
    pub const CONNECTABLE: [Harness; 1] = [Harness::ClaudeCode];

    pub const fn name(self) -> &'static str {
        match self {
            Harness::ClaudeCode => "claude_code",
        }
    }
}

/// Why a system was not fed into a harness.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum FeedError {
    Invalid(SystemError),
}

/// The way of feeding the content of a system into one harness.
pub trait Feed {
    type Output;

    fn harness(&self) -> Harness;

    /// Turns the system into what the harness takes, leaving the system unchanged.
    fn feed(&self, system: &System) -> Result<Self::Output, FeedError>;
}

/// Validates a system before it is fed.
pub fn checked(system: &System) -> Result<(), FeedError> {
    system.validate().map_err(FeedError::Invalid)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::content::Part;
    use kapel_env::class::{Class, Element, ElementKind, Topic};
    use kapel_env::package::{Package, Version};

    struct StandIn;

    impl Feed for StandIn {
        type Output = Vec<String>;

        fn harness(&self) -> Harness {
            Harness::ClaudeCode
        }

        fn feed(&self, system: &System) -> Result<Self::Output, FeedError> {
            checked(system)?;
            Ok(system.rules.iter().map(|rule| rule.id.clone()).collect())
        }
    }

    fn system() -> System {
        System {
            name: "web".into(),
            logic: "build in steps".into(),
            steps: vec![],
            rules: vec![Part {
                id: "english".into(),
                description: "d".into(),
                location: "l".into(),
                body: "b".into(),
                roles: Vec::new(),
            }],
            utilities: vec![],
            hooks: vec![],
            watchers: vec![],
            counters: vec![],
            plan_template: "template".into(),
            package: Package {
                version: Version(1),
                elements: vec![Element {
                    id: "secrets".into(),
                    kind: ElementKind::Guard,
                    class: Class::Security,
                    topic: Topic::Secrets,
                    enabled: true,
                    text: "no secrets".into(),
                }],
                docs: vec![],
            },
        }
    }

    #[test]
    fn only_claude_code_is_connectable() {
        assert_eq!(Harness::CONNECTABLE, [Harness::ClaudeCode]);
        assert_eq!(Harness::ClaudeCode.name(), "claude_code");
    }

    #[test]
    fn valid_system_is_fed_unchanged() {
        let given = system();
        assert_eq!(StandIn.harness(), Harness::ClaudeCode);
        assert_eq!(StandIn.feed(&given), Ok(vec!["english".to_string()]));
        assert_eq!(given, system());
    }

    #[test]
    fn invalid_system_is_refused_unchanged() {
        let mut given = system();
        given.name = " ".into();
        let before = given.clone();
        assert_eq!(StandIn.feed(&given), Err(FeedError::Invalid(SystemError::BlankName)));
        assert_eq!(given, before);
    }
}
