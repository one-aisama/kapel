//! Package manifest of environment elements and docs, with validation.

use std::collections::BTreeSet;

use serde::{Deserialize, Serialize};

use crate::class::{Class, Element};

/// Package version; a higher number is newer.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
pub struct Version(pub u32);

/// A doc shipped with the package; the path is relative.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DocEntry {
    pub id: String,
    pub path: String,
}

/// A versioned set of elements and docs.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Package {
    pub version: Version,
    pub elements: Vec<Element>,
    pub docs: Vec<DocEntry>,
}

/// Why a package is invalid.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PackageError {
    NoElements,
    DuplicateElement(String),
    DuplicateDoc(String),
    SecurityTopicNotQuality(String),
    BadDocPath(String),
}

/// Pure string rule, independent of the host OS: both `/` and `\\` separate,
/// no empty or `..` component, no `:` (drive prefix); `.` components are allowed.
fn is_relative(path: &str) -> bool {
    path.split(['/', '\\'])
        .all(|c| !c.is_empty() && c != ".." && !c.contains(':'))
}

impl Package {
    /// Checks unique ids, the class rule, relative doc paths and at least one element.
    pub fn validate(&self) -> Result<(), PackageError> {
        if self.elements.is_empty() {
            return Err(PackageError::NoElements);
        }
        let mut ids = BTreeSet::new();
        for e in &self.elements {
            if !ids.insert(&e.id) {
                return Err(PackageError::DuplicateElement(e.id.clone()));
            }
            if e.topic.forces_security() && e.class == Class::Quality {
                return Err(PackageError::SecurityTopicNotQuality(e.id.clone()));
            }
        }
        let mut doc_ids = BTreeSet::new();
        for d in &self.docs {
            if !doc_ids.insert(&d.id) {
                return Err(PackageError::DuplicateDoc(d.id.clone()));
            }
            if !is_relative(&d.path) {
                return Err(PackageError::BadDocPath(d.path.clone()));
            }
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::class::{ElementKind, Topic};

    fn el(id: &str, class: Class, text: &str) -> Element {
        let topic = if class == Class::Security {
            Topic::Secrets
        } else {
            Topic::Other
        };
        Element {
            id: id.into(),
            kind: ElementKind::Guard,
            class,
            topic,
            enabled: true,
            text: text.into(),
        }
    }

    fn doc(id: &str, path: &str) -> DocEntry {
        DocEntry {
            id: id.into(),
            path: path.into(),
        }
    }

    fn pkg(v: u32, elements: Vec<Element>) -> Package {
        Package {
            version: Version(v),
            elements,
            docs: vec![],
        }
    }

    #[test]
    fn duplicate_ids_fail() {
        let dup = pkg(1, vec![el("a", Class::Quality, "x"), el("a", Class::Quality, "y")]);
        assert_eq!(dup.validate(), Err(PackageError::DuplicateElement("a".into())));
        let mut p = pkg(1, vec![el("a", Class::Quality, "x")]);
        p.docs = vec![doc("d", "a.md"), doc("d", "b.md")];
        assert_eq!(p.validate(), Err(PackageError::DuplicateDoc("d".into())));
    }

    #[test]
    fn bad_paths_fail() {
        let mut p = pkg(1, vec![el("a", Class::Quality, "x")]);
        p.docs = vec![doc("d", "/etc/x")];
        assert_eq!(p.validate(), Err(PackageError::BadDocPath("/etc/x".into())));
        p.docs = vec![doc("d", "../x")];
        assert_eq!(p.validate(), Err(PackageError::BadDocPath("../x".into())));
        for bad in ["..\\x", "C:\\x", "C:/x", "\\\\srv\\x", "a/../b", "a\\..\\b", "", "a/"] {
            p.docs = vec![doc("d", bad)];
            assert_eq!(p.validate(), Err(PackageError::BadDocPath(bad.into())));
        }
        for ok in ["docs/x.md", "./x", "a/./b", "a\\b"] {
            p.docs = vec![doc("d", ok)];
            assert_eq!(p.validate(), Ok(()));
        }
    }

    #[test]
    fn class_rule_and_empty_fail() {
        let mut forced = el("f", Class::Quality, "x");
        forced.topic = Topic::Secrets;
        assert_eq!(
            pkg(1, vec![forced]).validate(),
            Err(PackageError::SecurityTopicNotQuality("f".into()))
        );
        assert_eq!(pkg(1, vec![]).validate(), Err(PackageError::NoElements));
    }

    #[test]
    fn versions_order() {
        assert!(Version(2) > Version(1));
    }

    #[test]
    fn json_round_trip() {
        let mut p = pkg(3, vec![el("a", Class::Security, "x")]);
        p.docs = vec![doc("d", "docs/x.md")];
        let back: Result<Package, _> = serde_json::from_str(&serde_json::to_string(&p).unwrap_or_default());
        assert_eq!(back.ok(), Some(p));
    }
}
