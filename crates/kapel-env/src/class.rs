//! Class of a guard or check and the mechanical security rule applied when one is created.

use serde::{Deserialize, Serialize};

/// Class of an element; unknown values fail to deserialize.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Class {
    Security,
    Quality,
}

/// Whether an element is a guard, a check, a rule, a setting or a norm.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ElementKind {
    Guard,
    Check,
    /// Text given to agents, never run.
    Rule,
    /// A declaration of a setting (R-144); its class is the class of the setting.
    Setting,
    /// A declaration of a norm that the system applies (R-143).
    Norm,
    /// A declaration of the signs of tests and types of one language, TOML text, never run, never given to agents.
    Signs,
    /// A TOML data element of the system that the engine reads, never run, never given to agents.
    Data,
}

impl ElementKind {
    /// Whether the element only declares data: it is not run and not a rule.
    pub fn is_declaration(self) -> bool {
        matches!(self, Self::Setting | Self::Norm | Self::Signs | Self::Data)
    }
}

/// Subject of the rule; the first four topics always make an element security-class.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Topic {
    Secrets,
    DataDeletion,
    OutboundNetwork,
    AccessRights,
    Other,
}

impl Topic {
    /// True when the topic forces the security class.
    pub fn forces_security(self) -> bool {
        !matches!(self, Topic::Other)
    }
}

/// A guard, check, rule, setting or norm with its class.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Element {
    pub id: String,
    pub kind: ElementKind,
    pub class: Class,
    pub topic: Topic,
    pub enabled: bool,
    /// The rule body.
    pub text: String,
}

/// Why an element was not created.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CreateError {
    MissingClass,
    SecurityTopicNotQuality,
    EmptyId,
    EmptyText,
}

/// True when an element text is empty or whitespace only, so it is refused.
pub fn is_blank_text(text: &str) -> bool {
    text.trim().is_empty()
}

/// Creates an enabled element; the class must be requested and a forcing topic cannot be quality.
pub fn create_element(
    id: &str,
    kind: ElementKind,
    topic: Topic,
    requested: Option<Class>,
    text: &str,
) -> Result<Element, CreateError> {
    if id.is_empty() {
        return Err(CreateError::EmptyId);
    }
    if is_blank_text(text) {
        return Err(CreateError::EmptyText);
    }
    let class = requested.ok_or(CreateError::MissingClass)?;
    if topic.forces_security() && class == Class::Quality {
        return Err(CreateError::SecurityTopicNotQuality);
    }
    Ok(Element {
        id: id.into(),
        kind,
        class,
        topic,
        enabled: true,
        text: text.into(),
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::package::{Package, Version};

    fn make(topic: Topic, class: Option<Class>) -> Result<Element, CreateError> {
        create_element("G-1", ElementKind::Guard, topic, class, "rule")
    }

    #[test]
    fn no_class_is_refused() {
        assert_eq!(make(Topic::Other, None), Err(CreateError::MissingClass));
    }

    #[test]
    fn other_accepts_both_classes() {
        for c in [Class::Quality, Class::Security] {
            let e = make(Topic::Other, Some(c)).unwrap_or_else(|_| unreachable!());
            assert_eq!(e.class, c);
            assert!(e.enabled);
        }
    }

    #[test]
    fn forcing_topics_are_security_only() {
        for t in [
            Topic::Secrets,
            Topic::DataDeletion,
            Topic::OutboundNetwork,
            Topic::AccessRights,
        ] {
            assert!(t.forces_security());
            assert_eq!(make(t, None), Err(CreateError::MissingClass));
            assert_eq!(make(t, Some(Class::Security)).map(|e| e.class), Ok(Class::Security));
            assert_eq!(make(t, Some(Class::Quality)), Err(CreateError::SecurityTopicNotQuality));
        }
    }

    #[test]
    fn empty_id_or_text_is_refused() {
        let k = ElementKind::Check;
        let q = Some(Class::Quality);
        assert_eq!(create_element("", k, Topic::Other, q, "t"), Err(CreateError::EmptyId));
        assert_eq!(
            create_element("C-1", k, Topic::Other, q, ""),
            Err(CreateError::EmptyText)
        );
    }

    #[test]
    fn blank_text_is_refused_at_creation() {
        for blank in ["", "   ", "\t\n \u{a0}"] {
            let r = create_element("G-1", ElementKind::Guard, Topic::Other, Some(Class::Quality), blank);
            assert_eq!(r, Err(CreateError::EmptyText));
        }
    }

    #[test]
    fn surrounding_whitespace_is_stored_unchanged_at_creation() {
        let text = "  rule\n";
        let r = create_element("G-1", ElementKind::Guard, Topic::Other, Some(Class::Quality), text);
        assert_eq!(r.map(|e| e.text), Ok(text.to_string()));
    }

    #[test]
    fn a_rule_kind_is_named_rule() {
        let s = serde_json::to_string(&ElementKind::Rule).unwrap_or_default();
        assert_eq!(s, "\"rule\"");
        assert_eq!(serde_json::from_str::<ElementKind>(&s).ok(), Some(ElementKind::Rule));
    }

    #[test]
    fn a_setting_kind_is_named_setting() {
        let s = serde_json::to_string(&ElementKind::Setting).unwrap_or_default();
        assert_eq!(s, "\"setting\"");
        assert_eq!(serde_json::from_str::<ElementKind>(&s).ok(), Some(ElementKind::Setting));
    }

    #[test]
    fn a_norm_kind_is_named_norm() {
        let s = serde_json::to_string(&ElementKind::Norm).unwrap_or_default();
        assert_eq!(s, "\"norm\"");
        assert_eq!(serde_json::from_str::<ElementKind>(&s).ok(), Some(ElementKind::Norm));
    }

    #[test]
    fn a_signs_kind_is_named_signs_and_is_a_declaration() {
        let s = serde_json::to_string(&ElementKind::Signs).unwrap_or_default();
        assert_eq!(s, "\"signs\"");
        assert_eq!(serde_json::from_str::<ElementKind>(&s).ok(), Some(ElementKind::Signs));
        assert!(ElementKind::Signs.is_declaration());
        assert!(!ElementKind::Rule.is_declaration());
    }

    #[test]
    fn a_data_kind_is_named_data_and_is_a_declaration() {
        let s = serde_json::to_string(&ElementKind::Data).unwrap_or_default();
        assert_eq!(s, "\"data\"");
        assert_eq!(serde_json::from_str::<ElementKind>(&s).ok(), Some(ElementKind::Data));
        assert!(ElementKind::Data.is_declaration());
    }

    #[test]
    fn a_package_with_a_data_element_validates() {
        let data = create_element(
            "topics",
            ElementKind::Data,
            Topic::Other,
            Some(Class::Quality),
            "list = [\"a\"]",
        );
        let package = Package {
            version: Version(1),
            elements: data.into_iter().collect(),
            docs: vec![],
        };
        assert_eq!(package.elements.len(), 1);
        assert_eq!(package.validate(), Ok(()));
    }

    #[test]
    fn json_round_trip_and_unknown_class() {
        let e = make(Topic::Secrets, Some(Class::Security)).unwrap_or_else(|_| unreachable!());
        let s = serde_json::to_string(&e).unwrap_or_default();
        assert!(s.contains("\"class\":\"security\""));
        assert_eq!(serde_json::from_str::<Element>(&s).ok(), Some(e));
        assert!(serde_json::from_str::<Class>("\"other\"").is_err());
    }
}
