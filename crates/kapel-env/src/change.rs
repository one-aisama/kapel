//! Who may change a guard or check: the center, or the owner's word for security-class elements.

use std::fmt;

use crate::class::{Class, Element, is_blank_text};

/// Who asks for a change.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Actor {
    Center,
    /// The owner's word with its journal reference.
    OwnerWord(OwnerRef),
}

/// The checked journal reference of an owner's word; only [`Actor::owner_word`] makes one.
///
/// Code outside the crate cannot build it from a string:
///
/// ```compile_fail
/// use kapel_env::change::{Actor, OwnerRef};
/// let actor = Actor::OwnerWord(OwnerRef(String::new()));
/// ```
///
/// ```compile_fail
/// use kapel_env::change::OwnerRef;
/// let word = OwnerRef::from(String::new());
/// ```
///
/// ```compile_fail
/// use kapel_env::change::OwnerRef;
/// let word = OwnerRef::default();
/// ```
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OwnerRef(String);

impl OwnerRef {
    /// The journal reference, unchanged.
    pub fn reference(&self) -> &str {
        &self.0
    }
}

impl Actor {
    /// Builds the owner's word; a blank journal reference is refused.
    pub fn owner_word(reference: &str) -> Option<Actor> {
        (!is_blank_text(reference)).then(|| Actor::OwnerWord(OwnerRef(reference.into())))
    }
}

/// A requested change of an element.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Change {
    Weaken { new_text: String },
    SwitchOff,
    SwitchOn,
    SetClass(Class),
    Edit { new_text: String },
}

/// Why a change was refused.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ChangeError {
    /// Strength cannot be judged mechanically, so the owner's word is needed.
    OwnerWordRequired,
    /// The class is derived from the topic and cannot be lowered.
    TopicForcesSecurity,
    /// The new text of an element must not be empty or whitespace only.
    EmptyText,
}

impl fmt::Display for ChangeError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::OwnerWordRequired => "the owner's word is required",
            Self::TopicForcesSecurity => "the topic forces the security class",
            Self::EmptyText => "the new text is empty",
        })
    }
}

/// Returns the changed element without touching the input.
pub fn apply_change(element: &Element, change: Change, actor: &Actor) -> Result<Element, ChangeError> {
    if change == Change::SetClass(Class::Quality) && element.topic.forces_security() {
        return Err(ChangeError::TopicForcesSecurity);
    }
    let by_owner = matches!(actor, Actor::OwnerWord(_));
    let free = by_owner
        || element.class == Class::Quality
        || matches!(change, Change::SwitchOn | Change::SetClass(Class::Security));
    if !free {
        return Err(ChangeError::OwnerWordRequired);
    }
    if let Change::Weaken { new_text } | Change::Edit { new_text } = &change
        && is_blank_text(new_text)
    {
        return Err(ChangeError::EmptyText);
    }
    let mut next = element.clone();
    match change {
        Change::Weaken { new_text } | Change::Edit { new_text } => next.text = new_text,
        Change::SwitchOff => next.enabled = false,
        Change::SwitchOn => next.enabled = true,
        Change::SetClass(class) => next.class = class,
    }
    Ok(next)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::class::{ElementKind, Topic, create_element};

    fn el(topic: Topic, class: Class) -> Element {
        create_element("G-1", ElementKind::Guard, topic, Some(class), "rule").unwrap_or_else(|_| unreachable!())
    }

    fn owner() -> Actor {
        Actor::owner_word("J-7").unwrap_or_else(|| unreachable!())
    }

    fn weaken() -> Change {
        Change::Weaken {
            new_text: "looser".into(),
        }
    }

    #[test]
    fn refusals_read_as_plain_words() {
        let rows = [
            (ChangeError::OwnerWordRequired, "the owner's word is required"),
            (ChangeError::TopicForcesSecurity, "the topic forces the security class"),
            (ChangeError::EmptyText, "the new text is empty"),
        ];
        for (error, text) in rows {
            assert_eq!(error.to_string(), text);
        }
    }

    #[test]
    fn center_switches_off_quality() {
        let e = el(Topic::Other, Class::Quality);
        let r = apply_change(&e, Change::SwitchOff, &Actor::Center);
        assert_eq!(r.map(|x| x.enabled), Ok(false));
    }

    #[test]
    fn center_cannot_loosen_security() {
        let e = el(Topic::Other, Class::Security);
        for c in [Change::SwitchOff, weaken(), Change::SetClass(Class::Quality)] {
            assert_eq!(apply_change(&e, c, &Actor::Center), Err(ChangeError::OwnerWordRequired));
        }
    }

    #[test]
    fn center_may_raise_and_switch_on() {
        let q = el(Topic::Other, Class::Quality);
        let r = apply_change(&q, Change::SetClass(Class::Security), &Actor::Center);
        assert_eq!(r.map(|x| x.class), Ok(Class::Security));
        let mut s = el(Topic::Other, Class::Security);
        s.enabled = false;
        let r = apply_change(&s, Change::SwitchOn, &Actor::Center);
        assert_eq!(r.map(|x| x.enabled), Ok(true));
    }

    #[test]
    fn owner_switches_off_and_weakens() {
        let e = el(Topic::Other, Class::Security);
        let off = apply_change(&e, Change::SwitchOff, &owner());
        assert_eq!(off.map(|x| x.enabled), Ok(false));
        let w = apply_change(&e, weaken(), &owner());
        assert_eq!(w.map(|x| x.text), Ok("looser".to_string()));
    }

    #[test]
    fn owner_cannot_lower_forcing_topic() {
        let e = el(Topic::Secrets, Class::Security);
        let r = apply_change(&e, Change::SetClass(Class::Quality), &owner());
        assert_eq!(r, Err(ChangeError::TopicForcesSecurity));
    }

    #[test]
    fn empty_text_is_refused_and_input_unchanged() {
        for (class, actor, refusal) in [
            (Class::Quality, Actor::Center, ChangeError::EmptyText),
            (Class::Security, owner(), ChangeError::EmptyText),
            (Class::Security, Actor::Center, ChangeError::OwnerWordRequired),
        ] {
            let e = el(Topic::Other, class);
            let before = e.clone();
            for blank in ["", "   ", "\t\n \u{a0}"] {
                for c in [
                    Change::Edit { new_text: blank.into() },
                    Change::Weaken { new_text: blank.into() },
                ] {
                    assert_eq!(apply_change(&e, c, &actor), Err(refusal));
                }
            }
            assert_eq!(e, before);
        }
    }

    #[test]
    fn surrounding_whitespace_is_stored_unchanged_at_change() {
        let e = el(Topic::Other, Class::Quality);
        let text = "  looser\n";
        for c in [
            Change::Edit { new_text: text.into() },
            Change::Weaken { new_text: text.into() },
        ] {
            let r = apply_change(&e, c, &Actor::Center);
            assert_eq!(r.map(|x| x.text), Ok(text.to_string()));
        }
    }

    #[test]
    fn blank_reference_is_none() {
        for blank in ["", "   ", "\t\n", "\u{a0}"] {
            assert_eq!(Actor::owner_word(blank), None);
        }
    }

    #[test]
    fn surrounding_whitespace_in_reference_is_stored_unchanged() {
        let reference = " \tJ-7\u{a0}\n";
        let Some(Actor::OwnerWord(word)) = Actor::owner_word(reference) else {
            unreachable!()
        };
        assert_eq!(word.reference(), reference);
    }

    #[test]
    fn rejected_change_leaves_input_unchanged() {
        let e = el(Topic::Other, Class::Security);
        let before = e.clone();
        assert!(apply_change(&e, Change::SwitchOff, &Actor::Center).is_err());
        assert_eq!(e, before);
    }
}
