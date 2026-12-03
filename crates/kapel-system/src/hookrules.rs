//! The class rules of a hook change, one check for live changes and replay (R-088).

use crate::content::Hook;
use crate::replayguard::{Breach, Rule};
use kapel_env::change::{Actor, Change, ChangeError, apply_change};
use kapel_env::class::{Class, Element, ElementKind, create_element};

/// Checks every hook of `was` against its namesake in `became`, every added hook as a live addition,
/// and then the order of `became`.
pub(crate) fn check_hooks(was: &[Hook], became: &[Hook], actor: &Actor) -> Result<(), Breach> {
    for old in was {
        let breach = |rule| Breach {
            element: old.part.id.clone(),
            rule,
        };
        let Some(new) = became.iter().find(|h| h.part.id == old.part.id) else {
            if old.class == Class::Security && *actor == Actor::Center {
                return Err(breach(Rule::Refused(ChangeError::OwnerWordRequired)));
            }
            continue;
        };
        if new.topic != old.topic {
            return Err(breach(Rule::Reshaped));
        }
        let element = Element {
            id: old.part.id.clone(),
            kind: ElementKind::Guard,
            class: old.class,
            topic: old.topic,
            enabled: old.enabled,
            text: old.part.body.clone(),
        };
        let edited = (&new.part, &new.moment, &new.action) != (&old.part, &old.moment, &old.action);
        let edit = Change::Edit {
            new_text: new.part.body.clone(),
        };
        let switch = if new.enabled {
            Change::SwitchOn
        } else {
            Change::SwitchOff
        };
        let changes = [
            edited.then_some(edit),
            (new.enabled != old.enabled).then_some(switch),
            (new.class != old.class).then_some(Change::SetClass(new.class)),
        ];
        for change in changes.into_iter().flatten() {
            apply_change(&element, change, actor).map_err(|e| breach(Rule::Refused(e)))?;
        }
    }
    let added = became
        .iter()
        .filter(|new| was.iter().all(|old| old.part.id != new.part.id));
    for new in added {
        let breach = |rule| Breach {
            element: new.part.id.clone(),
            rule,
        };
        let (id, body) = (&new.part.id, &new.part.body);
        create_element(id, ElementKind::Guard, new.topic, Some(new.class), body)
            .map_err(|e| breach(Rule::Create(e)))?;
        if !new.enabled {
            return Err(breach(Rule::AddedDisabled));
        }
    }
    check_order(was, became)
}

/// Live edits never reorder: `became` starts with the kept hooks in their old order.
fn check_order(was: &[Hook], became: &[Hook]) -> Result<(), Breach> {
    let kept = was
        .iter()
        .filter(|old| became.iter().any(|new| new.part.id == old.part.id));
    match became.iter().zip(kept).find(|(new, old)| new.part.id != old.part.id) {
        Some((new, _)) => Err(Breach {
            element: new.part.id.clone(),
            rule: Rule::Reordered,
        }),
        None => Ok(()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::content::{ActionKind, Moment, Part};
    use kapel_env::class::{CreateError, Topic};

    type Alter = fn(&mut Vec<Hook>);

    /// Every change that needs the owner's word on a security hook.
    const GUARDED: [Alter; 8] = [
        |all| all[0].part.body = "looser".into(),
        |all| all[0].part.description = "other".into(),
        |all| all[0].part.location = "hooks/other".into(),
        |all| all[0].moment = Moment::TurnEnd,
        |all| all[0].action = ActionKind::Any,
        |all| all[0].enabled = false,
        |all| all[0].class = Class::Quality,
        |all| all.clear(),
    ];

    fn hook(class: Class) -> Hook {
        Hook {
            part: Part {
                id: "scan".into(),
                description: "Scans changed files".into(),
                location: "hooks/scan".into(),
                body: "scan".into(),
                roles: Vec::new(),
            },
            moment: Moment::AfterAction,
            action: ActionKind::ChangeFile,
            enabled: true,
            class,
            topic: Topic::Other,
        }
    }

    fn owner() -> Actor {
        Actor::owner_word("J-7").unwrap()
    }

    fn judge(was: &Hook, alter: impl FnOnce(&mut Vec<Hook>), actor: &Actor) -> Result<(), Breach> {
        let mut became = vec![was.clone()];
        alter(&mut became);
        check_hooks(std::slice::from_ref(was), &became, actor)
    }

    fn breach(element: &str, rule: Rule) -> Result<(), Breach> {
        let element = element.into();
        Err(Breach { element, rule })
    }

    #[test]
    fn security_changes_need_the_word_and_quality_ones_do_not() {
        let no_word = Rule::Refused(ChangeError::OwnerWordRequired);
        for (row, alter) in GUARDED.into_iter().enumerate() {
            let security = hook(Class::Security);
            let center = judge(&security, alter, &Actor::Center);
            assert_eq!(center, breach("scan", no_word.clone()), "row {row}");
            assert_eq!(judge(&security, alter, &owner()), Ok(()), "row {row}");
            // Moving to quality changes nothing on a quality hook, so that row is trivially free.
            let quality = judge(&hook(Class::Quality), alter, &Actor::Center);
            assert_eq!(quality, Ok(()), "row {row}");
        }
    }

    #[test]
    fn center_may_switch_on_and_raise_to_security() {
        let mut off = hook(Class::Security);
        off.enabled = false;
        let on = judge(&off, |all| all[0].enabled = true, &Actor::Center);
        assert_eq!(on, Ok(()));
        let quality = hook(Class::Quality);
        let raised = judge(&quality, |all| all[0].class = Class::Security, &Actor::Center);
        assert_eq!(raised, Ok(()));
    }

    #[test]
    fn the_word_cannot_change_a_topic_or_lower_a_forcing_one() {
        let security = hook(Class::Security);
        let reshaped = judge(&security, |all| all[0].topic = Topic::Secrets, &owner());
        assert_eq!(reshaped, breach("scan", Rule::Reshaped));
        let mut forcing = security;
        forcing.topic = Topic::Secrets;
        let lowered = judge(&forcing, |all| all[0].class = Class::Quality, &owner());
        let rule = Rule::Refused(ChangeError::TopicForcesSecurity);
        assert_eq!(lowered, breach("scan", rule));
    }

    #[test]
    fn added_hook_must_be_creatable_and_switched_on() {
        let mut extra = hook(Class::Security);
        extra.part.id = "extra".into();
        for actor in [Actor::Center, owner()] {
            let mut new = extra.clone();
            assert_eq!(check_hooks(&[], &[new.clone()], &actor), Ok(()));
            new.enabled = false;
            let disabled = check_hooks(&[], &[new.clone()], &actor);
            assert_eq!(disabled, breach("extra", Rule::AddedDisabled));
            new.part.body = " ".into();
            let blank = check_hooks(&[], &[new], &actor);
            let rule = Rule::Create(CreateError::EmptyText);
            assert_eq!(blank, breach("extra", rule));
        }
    }
}
