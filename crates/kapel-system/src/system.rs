//! A system: an environment package plus a plan template and the other parts, with validation (R-011, R-012, R-084).

use std::collections::BTreeSet;

use kapel_env::package::{Package, PackageError, Version};
use serde::{Deserialize, Serialize};

use crate::content::{Hook, Part, PartError};

/// One saved system. Its guards, checks, docs and version live in the package.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct System {
    pub name: String,
    pub logic: String,
    /// The order of the steps is their sequence.
    pub steps: Vec<Part>,
    pub rules: Vec<Part>,
    pub utilities: Vec<Part>,
    pub hooks: Vec<Hook>,
    pub watchers: Vec<Part>,
    pub counters: Vec<Part>,
    pub plan_template: String,
    pub package: Package,
}

/// Why a system is invalid.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SystemError {
    BlankName,
    Part(PartError),
    DuplicateId(String),
    Package(PackageError),
}

impl System {
    /// Checks the name, every part, ids unique across all sections and package elements, then the package.
    pub fn validate(&self) -> Result<(), SystemError> {
        if self.name.trim().is_empty() {
            return Err(SystemError::BlankName);
        }
        let sections = [
            &self.steps,
            &self.rules,
            &self.utilities,
            &self.watchers,
            &self.counters,
        ];
        let parts = sections
            .into_iter()
            .flatten()
            .chain(self.hooks.iter().map(|h| &h.part));
        let mut ids = BTreeSet::new();
        for part in parts {
            part.check().map_err(SystemError::Part)?;
            if !ids.insert(&part.id) {
                return Err(SystemError::DuplicateId(part.id.clone()));
            }
        }
        if let Some(element) = self.package.elements.iter().find(|e| !ids.insert(&e.id)) {
            return Err(SystemError::DuplicateId(element.id.clone()));
        }
        self.package.validate().map_err(SystemError::Package)
    }

    /// The version of the system is the version of its package.
    pub fn version(&self) -> Version {
        self.package.version
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::content::{ActionKind, Moment};
    use kapel_env::class::{Class, Element, ElementKind, Topic};

    fn part(id: &str) -> Part {
        Part {
            id: id.into(),
            description: "d".into(),
            location: "l".into(),
            body: "b".into(),
        }
    }

    fn system() -> System {
        System {
            name: "web".into(),
            logic: "build in steps".into(),
            steps: vec![part("plan"), part("build")],
            rules: vec![part("english")],
            utilities: vec![],
            hooks: vec![Hook {
                part: part("format"),
                moment: Moment::AfterAction,
                action: ActionKind::ChangeFile,
                enabled: true,
            }],
            watchers: vec![],
            counters: vec![],
            plan_template: "template".into(),
            package: Package {
                version: Version(3),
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
    fn valid_system_passes() {
        assert_eq!(system().validate(), Ok(()));
        assert_eq!(system().version(), Version(3));
    }

    #[test]
    fn blank_name_is_refused() {
        let mut s = system();
        s.name = "  ".into();
        assert_eq!(s.validate(), Err(SystemError::BlankName));
    }

    #[test]
    fn blank_hook_part_is_refused() {
        let mut s = system();
        s.hooks[0].part.location = " ".into();
        let error = PartError {
            field: "location".into(),
        };
        assert_eq!(s.validate(), Err(SystemError::Part(error)));
    }

    #[test]
    fn duplicate_ids_are_named() {
        let mut s = system();
        s.counters = vec![part("build")];
        assert_eq!(s.validate(), Err(SystemError::DuplicateId("build".into())));
        let mut s = system();
        s.watchers = vec![part("secrets")];
        assert_eq!(s.validate(), Err(SystemError::DuplicateId("secrets".into())));
    }

    #[test]
    fn invalid_package_is_carried() {
        let mut s = system();
        s.package.elements.clear();
        let error = SystemError::Package(PackageError::NoElements);
        assert_eq!(s.validate(), Err(error));
    }

    #[test]
    fn json_round_trip() {
        let back: Result<System, _> = serde_json::from_str(&serde_json::to_string(&system()).unwrap_or_default());
        assert_eq!(back.ok(), Some(system()));
    }
}
