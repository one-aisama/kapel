//! The guard class rules checked again on a replayed system change (R-088).

use std::fmt;

use kapel_env::change::{Actor, Change, ChangeError, apply_change};
use kapel_env::class::{Class, CreateError, create_element};
use kapel_env::package::Package;

use crate::system::create_words;

/// The element whose replayed change breaks the class rules.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Breach {
    pub element: String,
    pub rule: Rule,
}

/// Which rule the change breaks.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Rule {
    Refused(ChangeError),
    /// The kind or topic differs, which no live change does.
    Reshaped,
    /// A new element that could not be created.
    Create(CreateError),
    /// A new element must be switched on.
    AddedDisabled,
    /// A hook stands where no live change puts it: kept ones keep their order, added ones follow them.
    Reordered,
}

impl fmt::Display for Breach {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}: {}", self.element, self.rule)
    }
}

impl fmt::Display for Rule {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Refused(error) => error.fmt(f),
            Self::Reshaped => f.write_str("the kind or topic differs"),
            Self::Create(error) => f.write_str(create_words(error)),
            Self::AddedDisabled => f.write_str("a new element is switched off"),
            Self::Reordered => f.write_str("the hook stands out of order"),
        }
    }
}

/// Checks every element of `was` against its namesake in `became`, and every added element as a live addition.
pub(crate) fn recheck(was: &Package, became: &Package, actor: &Actor) -> Result<(), Breach> {
    for old in &was.elements {
        let breach = |rule| Breach {
            element: old.id.clone(),
            rule,
        };
        let Some(new) = became.elements.iter().find(|e| e.id == old.id) else {
            // Removing is the strongest weakening, though live code offers no removal.
            if old.class == Class::Security && *actor == Actor::Center {
                return Err(breach(Rule::Refused(ChangeError::OwnerWordRequired)));
            }
            continue;
        };
        if (new.kind, new.topic) != (old.kind, old.topic) {
            return Err(breach(Rule::Reshaped));
        }
        let switch = if new.enabled {
            Change::SwitchOn
        } else {
            Change::SwitchOff
        };
        let edit = Change::Edit {
            new_text: new.text.clone(),
        };
        let changes = [
            (new.text != old.text).then_some(edit),
            (new.enabled != old.enabled).then_some(switch),
            (new.class != old.class).then_some(Change::SetClass(new.class)),
        ];
        for change in changes.into_iter().flatten() {
            apply_change(old, change, actor).map_err(|e| breach(Rule::Refused(e)))?;
        }
    }
    let added = became
        .elements
        .iter()
        .filter(|new| was.elements.iter().all(|old| old.id != new.id));
    for new in added {
        let breach = |rule| Breach {
            element: new.id.clone(),
            rule,
        };
        create_element(&new.id, new.kind, new.topic, Some(new.class), &new.text)
            .map_err(|e| breach(Rule::Create(e)))?;
        if !new.enabled {
            return Err(breach(Rule::AddedDisabled));
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::replay::{Fault, ReplayError, replay};
    use crate::store::SystemStore;
    use crate::store::tests::{author, system};
    use crate::system::{System, SystemError};
    use kapel_env::class::{Element, ElementKind, Topic};
    use kapel_env::package::PackageError;
    use kapel_journal::Event;
    use serde_json::json;

    /// A security and a quality element; each step switches one of them on or off.
    fn live(steps: &[(&str, Change, &Actor)]) -> (SystemStore, Vec<Event>) {
        let mut web = system("web");
        web.package.elements[0].topic = Topic::Other;
        web.package.elements.push(Element {
            id: "style".into(),
            kind: ElementKind::Check,
            class: Class::Quality,
            topic: Topic::Other,
            enabled: true,
            text: "keep style".into(),
        });
        let mut store = SystemStore::default();
        let mut drafts = vec![store.create(web, &author("s7")).unwrap()];
        for (id, change, actor) in steps {
            let draft = store.change_guard("web", id, change.clone(), actor, "why", &author("s9"));
            drafts.push(draft.unwrap());
        }
        let events = (1..).zip(drafts).map(|(seq, draft)| draft.into_event(seq, "demo"));
        let events = events.collect();
        (store, events)
    }

    fn owner() -> Actor {
        Actor::owner_word("J-7").unwrap()
    }

    /// The owner's switch-off with `became` rebuilt from `was` by `alter`, with or without the word.
    fn forged(word: bool, alter: impl FnOnce(&mut Vec<Element>)) -> Vec<Event> {
        let mut events = live(&[("secrets", Change::SwitchOff, &owner())]).1;
        let data = events[1].data.as_mut().unwrap();
        let mut became: System = serde_json::from_value(data["was"].clone()).unwrap();
        alter(&mut became.package.elements);
        became.package.version.0 += 1;
        data["became"] = serde_json::to_value(became).unwrap();
        if !word {
            data.as_object_mut().unwrap().remove("owner_word");
        }
        events
    }

    fn refused(events: &[Event], element: &str, rule: Rule) {
        let element = element.into();
        let fault = Fault::Guard(Breach { element, rule });
        assert_eq!(replay(events), Err(ReplayError { seq: 2, fault }));
    }

    const NO_WORD: Rule = Rule::Refused(ChangeError::OwnerWordRequired);

    #[test]
    fn breaches_read_as_plain_words() {
        let rows = [
            (NO_WORD, "x: the owner's word is required"),
            (Rule::Reshaped, "x: the kind or topic differs"),
            (Rule::Create(CreateError::EmptyId), "x: the id is empty"),
            (Rule::AddedDisabled, "x: a new element is switched off"),
            (Rule::Reordered, "x: the hook stands out of order"),
        ];
        for (rule, text) in rows {
            let element = "x".into();
            assert_eq!(Breach { element, rule }.to_string(), text);
        }
    }

    #[test]
    fn owner_word_must_be_present_and_filled() {
        let mut events = live(&[("secrets", Change::SwitchOff, &owner())]).1;
        let data = events[1].data.as_mut().unwrap();
        data.as_object_mut().unwrap().remove("owner_word");
        refused(&events, "secrets", NO_WORD);
        events[1].data.as_mut().unwrap()["owner_word"] = json!("");
        let fault = Fault::Data("owner_word");
        assert_eq!(replay(&events), Err(ReplayError { seq: 2, fault }));
    }

    #[test]
    fn security_removal_text_and_class_need_the_word() {
        let removed = |all: &mut Vec<Element>| drop(all.remove(0));
        let reworded = |all: &mut Vec<Element>| all[0].text = "looser".into();
        let lowered = |all: &mut Vec<Element>| all[0].class = Class::Quality;
        refused(&forged(false, removed), "secrets", NO_WORD);
        refused(&forged(false, reworded), "secrets", NO_WORD);
        refused(&forged(false, lowered), "secrets", NO_WORD);
        assert!(replay(&forged(true, removed)).is_ok());
    }

    #[test]
    fn topic_change_is_refused_even_with_the_word() {
        let events = forged(true, |all| all[0].topic = Topic::Secrets);
        refused(&events, "secrets", Rule::Reshaped);
    }

    fn added(enabled: bool, text: &str) -> Element {
        Element {
            id: "extra".into(),
            kind: ElementKind::Guard,
            class: Class::Security,
            topic: Topic::Secrets,
            enabled,
            text: text.into(),
        }
    }

    #[test]
    fn added_element_must_be_switched_on_and_have_text() {
        for word in [false, true] {
            let disabled = forged(word, |all| all.push(added(false, "rule")));
            refused(&disabled, "extra", Rule::AddedDisabled);
            let blank = forged(word, |all| all.push(added(true, "")));
            // Validation runs before the recheck, so it is the one that refuses a blank text.
            let error = PackageError::EmptyText("extra".into());
            let fault = Fault::Invalid(SystemError::Package(error));
            assert_eq!(replay(&blank), Err(ReplayError { seq: 2, fault }));
        }
    }

    #[test]
    fn element_appended_by_add_guard_replays() {
        let mut store = SystemStore::default();
        let create = store.create(system("web"), &author("s7")).unwrap();
        let add = store.add_guard("web", added(true, "rule"), "why", &author("s9"));
        let events = (1..).zip([create, add.unwrap()]);
        let events: Vec<Event> = events.map(|(seq, draft)| draft.into_event(seq, "demo")).collect();
        assert_eq!(replay(&events), Ok(store));
    }

    #[test]
    fn free_changes_replay_without_the_word() {
        assert!(replay(&forged(false, |all| drop(all.remove(1)))).is_ok());
        let (store, events) = live(&[("style", Change::SwitchOff, &Actor::Center)]);
        assert_eq!(replay(&events), Ok(store));
        let (store, events) = live(&[
            ("secrets", Change::SwitchOff, &owner()),
            ("secrets", Change::SwitchOn, &Actor::Center),
        ]);
        assert_eq!(replay(&events), Ok(store));
    }
}
