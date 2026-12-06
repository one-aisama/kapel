//! Package manifest of environment elements and docs, with validation.

use std::collections::{BTreeMap, BTreeSet};

use serde::{Deserialize, Serialize};

use crate::class::{Class, Element, ElementKind, is_blank_text};
use crate::declared::{DeclarationError, parse_declaration};
use crate::norms::{NormError, parse_norm};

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
    /// Carries the id of the element whose text is blank.
    EmptyText(String),
    /// The text of this setting element is not a declaration.
    BadSetting(String, DeclarationError),
    /// Carries the id of the setting element that differs from its declared name.
    SettingNameDiffers(String),
    /// The text of this norm element is not a norm declaration.
    BadNorm(String, NormError),
    /// A clause of this norm element names an element id (second) the package does not have.
    UnknownNormElement(String, String),
}

/// A setting element holds a declaration of the name that is its id.
fn check_setting(e: &Element) -> Result<(), PackageError> {
    let declared = parse_declaration(&e.text).map_err(|error| PackageError::BadSetting(e.id.clone(), error))?;
    if declared.name != e.id {
        return Err(PackageError::SettingNameDiffers(e.id.clone()));
    }
    Ok(())
}

/// A norm element holds a norm whose clauses name only ids of the package.
fn check_norm(e: &Element, elements: &[Element]) -> Result<(), PackageError> {
    let norm = parse_norm(&e.text).map_err(|error| PackageError::BadNorm(e.id.clone(), error))?;
    let mut named = norm.clauses.iter().flat_map(|c| &c.elements);
    match named.find(|id| !elements.iter().any(|known| &known.id == *id)) {
        Some(id) => Err(PackageError::UnknownNormElement(e.id.clone(), id.clone())),
        None => Ok(()),
    }
}

/// Pure string rule, independent of the host OS: both `/` and `\\` separate,
/// no empty or `..` component, no `:` (drive prefix); `.` components are allowed.
fn is_relative(path: &str) -> bool {
    path.split(['/', '\\'])
        .all(|c| !c.is_empty() && c != ".." && !c.contains(':'))
}

impl Package {
    /// Checks unique ids, the class rule, non-blank element texts, setting and norm declarations, relative doc paths and at least one element.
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
            if is_blank_text(&e.text) {
                return Err(PackageError::EmptyText(e.id.clone()));
            }
            match e.kind {
                ElementKind::Setting => check_setting(e)?,
                ElementKind::Norm => check_norm(e, &self.elements)?,
                ElementKind::Guard
                | ElementKind::Check
                | ElementKind::Rule
                | ElementKind::Signs
                | ElementKind::Data => {}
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

/// What an install changes; each list is sorted by element id.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct InstallPlan {
    pub add: Vec<String>,
    /// Same id, different content.
    pub replace: Vec<String>,
    pub remove: Vec<String>,
    pub from: Option<Version>,
    pub to: Version,
    /// Set only by a restore; a normal install never goes down.
    pub allow_downgrade: bool,
    /// Tools the project needs that are not on the machine; never blocks the plan.
    pub tools: Vec<String>,
    needs_word: bool,
}

impl InstallPlan {
    /// Names the tools to install; a missing tool does not make the plan an error.
    pub fn with_tools(mut self, needed: &[String], programs: &BTreeMap<String, String>) -> Self {
        self.tools = crate::toolneed::tools_to_install(needed, programs);
        self
    }

    /// True when the same version is installed with identical content.
    pub fn is_noop(&self) -> bool {
        self.from == Some(self.to) && self.add.is_empty() && self.replace.is_empty() && self.remove.is_empty()
    }

    /// True when a Security element is removed or changed in any way but being switched on; the caller needs the owner's word. Switching one on does not.
    pub fn needs_owner_word(&self) -> bool {
        self.needs_word
    }
}

/// Why an install cannot be planned.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum InstallError {
    Downgrade,
    Invalid(PackageError),
}

/// Plans an install of `target` over `installed`; an invalid package or a lower version is refused.
pub fn plan_install(target: &Package, installed: Option<&Package>) -> Result<InstallPlan, InstallError> {
    plan(target, installed, false)
}

/// Validates the target first, so a duplicate id cannot hide a changed element.
pub(crate) fn plan(
    target: &Package,
    installed: Option<&Package>,
    allow_downgrade: bool,
) -> Result<InstallPlan, InstallError> {
    target.validate().map_err(InstallError::Invalid)?;
    if !allow_downgrade && installed.is_some_and(|i| i.version > target.version) {
        return Err(InstallError::Downgrade);
    }
    let old: BTreeMap<&String, &Element> = installed
        .into_iter()
        .flat_map(|i| &i.elements)
        .map(|e| (&e.id, e))
        .collect();
    let new: BTreeMap<&String, &Element> = target.elements.iter().map(|e| (&e.id, e)).collect();
    let ids = |f: &dyn Fn(&String) -> bool| -> Vec<String> {
        let all: BTreeSet<&String> = new.keys().chain(old.keys()).copied().collect();
        all.into_iter().filter(|k| f(k)).cloned().collect()
    };
    let remove = ids(&|k| !new.contains_key(k));
    let weakened = |k: &&String| match (old.get(*k), new.get(*k)) {
        (Some(a), Some(b)) => {
            a.class == Class::Security
                && a != b
                && **b
                    != Element {
                        enabled: true,
                        ..(*a).clone()
                    }
        }
        _ => false,
    };
    Ok(InstallPlan {
        needs_word: remove.iter().any(|k| old[k].class == Class::Security) || new.keys().any(weakened),
        add: ids(&|k| !old.contains_key(k)),
        replace: ids(&|k| matches!((old.get(k), new.get(k)), (Some(a), Some(b)) if a != b)),
        remove,
        from: installed.map(|i| i.version),
        to: target.version,
        allow_downgrade,
        tools: Vec::new(),
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::class::{CreateError, ElementKind, Topic, create_element};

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

    #[test]
    fn fresh_install_adds_all() {
        let p = plan_install(
            &pkg(1, vec![el("b", Class::Quality, "x"), el("a", Class::Quality, "x")]),
            None,
        )
        .ok();
        assert_eq!(
            p.as_ref().map(|p| p.add.clone()),
            Some(vec!["a".to_string(), "b".to_string()])
        );
        assert_eq!(p.map(|p| (p.from, p.to)), Some((None, Version(1))));
    }

    #[test]
    fn changed_removed_and_noop() {
        let old = pkg(1, vec![el("a", Class::Quality, "x"), el("b", Class::Quality, "x")]);
        let new = pkg(2, vec![el("a", Class::Quality, "y")]);
        let p = plan_install(&new, Some(&old)).ok();
        assert_eq!(p.as_ref().map(|p| p.replace.clone()), Some(vec!["a".to_string()]));
        assert_eq!(p.as_ref().map(|p| p.remove.clone()), Some(vec!["b".to_string()]));
        assert!(p.is_some_and(|p| p.add.is_empty() && !p.is_noop()));
        assert!(plan_install(&old, Some(&old)).is_ok_and(|p| p.is_noop()));
    }

    #[test]
    fn downgrade_refused() {
        let (old, new) = (
            pkg(2, vec![el("a", Class::Quality, "x")]),
            pkg(1, vec![el("a", Class::Quality, "x")]),
        );
        assert_eq!(plan_install(&new, Some(&old)), Err(InstallError::Downgrade));
    }

    fn needs_word(old: Element, new: Element) -> bool {
        let plan = plan_install(&pkg(2, vec![new]), Some(&pkg(1, vec![old])));
        plan.is_ok_and(|p| p.needs_owner_word())
    }

    #[test]
    fn replaced_security_needs_word_except_switch_on() {
        let sec = el("s", Class::Security, "x");
        let mut off = sec.clone();
        off.enabled = false;
        let mut lowered = sec.clone();
        lowered.class = Class::Quality;
        lowered.topic = Topic::Other;
        assert!(needs_word(sec.clone(), off.clone()));
        assert!(needs_word(sec.clone(), el("s", Class::Security, "y")));
        assert!(needs_word(sec.clone(), lowered));
        assert!(!needs_word(off.clone(), sec.clone()));
        assert!(!needs_word(off.clone(), off));
        let mut kind = sec.clone();
        kind.kind = ElementKind::Check;
        assert!(needs_word(sec.clone(), kind));
        let mut topic = sec.clone();
        topic.topic = Topic::Other;
        assert!(needs_word(sec.clone(), topic));
        assert!(!needs_word(el("q", Class::Quality, "x"), el("q", Class::Quality, "y")));
    }

    #[test]
    fn duplicate_in_target_is_refused_and_switch_on_with_text_change_needs_word() {
        let old = pkg(1, vec![el("s", Class::Security, "x")]);
        let dup = pkg(2, vec![el("s", Class::Security, "x"), el("s", Class::Security, "y")]);
        let err = InstallError::Invalid(PackageError::DuplicateElement("s".into()));
        assert_eq!(plan_install(&dup, Some(&old)), Err(err));
        let mut off = el("s", Class::Security, "x");
        off.enabled = false;
        assert!(needs_word(off, el("s", Class::Security, "y")));
    }

    #[test]
    fn version_bump_with_same_elements_is_not_noop() {
        let (old, new) = (
            pkg(1, vec![el("a", Class::Quality, "x")]),
            pkg(2, vec![el("a", Class::Quality, "x")]),
        );
        assert!(plan_install(&new, Some(&old)).is_ok_and(|p| !p.is_noop()));
    }

    #[test]
    fn removes_security_only_for_security() {
        let sec = pkg(1, vec![el("s", Class::Security, "x"), el("q", Class::Quality, "x")]);
        let drop_q = pkg(2, vec![el("s", Class::Security, "x")]);
        let drop_s = pkg(2, vec![el("q", Class::Quality, "x")]);
        assert!(plan_install(&drop_q, Some(&sec)).is_ok_and(|p| !p.needs_owner_word()));
        assert!(plan_install(&drop_s, Some(&sec)).is_ok_and(|p| p.needs_owner_word()));
    }

    #[test]
    fn security_on_forcing_topic_is_valid() {
        let mut s = el("s", Class::Security, "x");
        s.topic = Topic::Secrets;
        assert!(s.topic.forces_security());
        assert_eq!(pkg(1, vec![s]).validate(), Ok(()));
    }

    #[test]
    fn blank_element_text_fails() {
        for blank in ["", " \t\n "] {
            let first = pkg(1, vec![el("a", Class::Quality, blank)]);
            assert_eq!(first.validate(), Err(PackageError::EmptyText("a".into())));
            let later = pkg(1, vec![el("a", Class::Quality, "x"), el("b", Class::Quality, blank)]);
            assert_eq!(later.validate(), Err(PackageError::EmptyText("b".into())));
            let err = InstallError::Invalid(PackageError::EmptyText("b".into()));
            assert_eq!(plan_install(&later, None), Err(err));
        }
    }

    #[test]
    fn a_setting_element_holds_the_declaration_of_its_id() {
        let text = "name = \"tls\"\ngroup = \"net\"\ndomain = \"number\"\ndefault = 1\nreason = \"safe\"\n";
        let setting = |id: &str, class, text: &str| Element {
            kind: ElementKind::Setting,
            ..el(id, class, text)
        };
        for class in [Class::Quality, Class::Security] {
            assert_eq!(pkg(1, vec![setting("tls", class, text)]).validate(), Ok(()));
        }
        let other = pkg(1, vec![setting("ssl", Class::Quality, text)]);
        assert_eq!(other.validate(), Err(PackageError::SettingNameDiffers("ssl".into())));
        let broken = pkg(1, vec![setting("tls", Class::Quality, "run tls")]);
        assert!(matches!(
            broken.validate(),
            Err(PackageError::BadSetting(id, DeclarationError::Syntax(_))) if id == "tls"
        ));
    }

    #[test]
    fn a_signs_element_needs_text_only() {
        let signs = |text: &str| Element {
            kind: ElementKind::Signs,
            ..el("signs-rust", Class::Quality, text)
        };
        assert_eq!(
            pkg(1, vec![signs("[tests]\nskip = [\"#[ignore]\"]")]).validate(),
            Ok(())
        );
        let blank = pkg(1, vec![signs(" ")]);
        assert_eq!(blank.validate(), Err(PackageError::EmptyText("signs-rust".into())));
    }

    #[test]
    fn a_norm_element_parses_and_names_only_elements_of_the_package() {
        let text = "name = \"n\"\nversion = \"1\"\n[[clauses]]\nid = \"c\"\ntitle = \"t\"\nelements = [\"a\", \"b\"]\n";
        let norm = |text: &str| Element {
            kind: ElementKind::Norm,
            ..el("n", Class::Quality, text)
        };
        let (a, b) = (el("a", Class::Quality, "x"), el("b", Class::Quality, "x"));
        let whole = pkg(1, vec![norm(text), a.clone(), b]);
        assert_eq!(whole.validate(), Ok(()));
        let missing = PackageError::UnknownNormElement("n".into(), "b".into());
        assert_eq!(pkg(1, vec![norm(text), a]).validate(), Err(missing));
        assert!(matches!(
            pkg(1, vec![norm("run n")]).validate(),
            Err(PackageError::BadNorm(id, NormError::Syntax(_))) if id == "n"
        ));
    }

    #[test]
    fn validate_agrees_with_create_element_on_text() {
        let create = |text| create_element("a", ElementKind::Guard, Topic::Other, Some(Class::Quality), text);
        let refused = "\u{a0}\t";
        assert_eq!(create(refused), Err(CreateError::EmptyText));
        assert_eq!(
            pkg(1, vec![el("a", Class::Quality, refused)]).validate(),
            Err(PackageError::EmptyText("a".into()))
        );
        let accepted = create("  rule\n").map(|e| pkg(1, vec![e]).validate());
        assert_eq!(accepted, Ok(Ok(())));
    }

    #[test]
    fn missing_tool_is_listed_and_plan_stays_ok() {
        let p = pkg(1, vec![el("a", Class::Quality, "x")]);
        let needed = vec!["git".to_string(), "rg".to_string()];
        let mut programs = BTreeMap::from([("git".to_string(), "/usr/bin/git".to_string())]);
        let plan = plan_install(&p, None).unwrap();
        assert!(plan.tools.is_empty());
        let with = plan.with_tools(&needed, &programs);
        assert_eq!(with.tools, vec!["rg".to_string()]);
        programs.insert("rg".to_string(), "/usr/bin/rg".to_string());
        assert!(with.with_tools(&needed, &programs).tools.is_empty());
    }
}
