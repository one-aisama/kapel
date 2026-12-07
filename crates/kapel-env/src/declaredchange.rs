//! Who may override a declared setting for a project, and what an accepted override records (R-144).

use crate::change::Actor;
use crate::class::{Class, is_blank_text};
use crate::declared::{Declaration, Value};
use std::fmt;

/// A declared setting as it stands in a project.
#[derive(Debug, Clone, PartialEq)]
pub struct Setting {
    pub declaration: Declaration,
    pub class: Class,
    /// The value in force for the project.
    pub current: Value,
}

/// An accepted override; the journal adds the time.
#[derive(Debug, Clone, PartialEq)]
pub struct Accepted {
    pub name: String,
    pub was: Value,
    pub became: Value,
    pub who: Actor,
    pub why: String,
}

/// Why an override is refused.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Refusal {
    Undeclared,
    OutsideDomain,
    SameValue,
    /// A security-class setting is changed only by the owner (R-088).
    OwnerWordRequired,
    /// The center changes a quality setting only with a reason.
    ReasonRequired,
}

impl fmt::Display for Refusal {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Refusal::Undeclared => "no such setting is declared",
            Refusal::OutsideDomain => "the value is not one the setting allows",
            Refusal::SameValue => "the setting already has this value",
            Refusal::OwnerWordRequired => "a security setting needs the owner's word",
            Refusal::ReasonRequired => "the change needs a reason",
        })
    }
}

/// Checks an override of the setting `name` to `value`; the reason is kept as given.
pub fn check_override(
    settings: &[Setting],
    name: &str,
    value: Value,
    actor: &Actor,
    reason: &str,
) -> Result<Accepted, Refusal> {
    let setting = settings.iter().find(|s| s.declaration.name == name);
    let setting = setting.ok_or(Refusal::Undeclared)?;
    if !setting.declaration.domain.fits(&value) {
        return Err(Refusal::OutsideDomain);
    }
    if setting.current == value {
        return Err(Refusal::SameValue);
    }
    if *actor == Actor::Center {
        if setting.class == Class::Security {
            return Err(Refusal::OwnerWordRequired);
        }
        if is_blank_text(reason) {
            return Err(Refusal::ReasonRequired);
        }
    }
    Ok(Accepted {
        name: name.into(),
        was: setting.current.clone(),
        became: value,
        who: actor.clone(),
        why: reason.into(),
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::declared::Domain;

    fn text(t: &str) -> Value {
        Value::Text(t.into())
    }

    fn settings(class: Class) -> Vec<Setting> {
        let declaration = Declaration {
            name: "tls".into(),
            group: "net".into(),
            domain: Domain::Values(vec!["off".into(), "on".into()]),
            default: text("on"),
            reason: "safe".into(),
            norm: None,
            clause: None,
            fact_defaults: Vec::new(),
        };
        vec![Setting {
            declaration,
            class,
            current: text("on"),
        }]
    }

    fn owner() -> Actor {
        Actor::owner_word("J-7").unwrap_or_else(|| unreachable!())
    }

    fn accepted(who: Actor, why: &str) -> Accepted {
        Accepted {
            name: "tls".into(),
            was: text("on"),
            became: text("off"),
            who,
            why: why.into(),
        }
    }

    #[test]
    fn a_bad_request_is_refused_for_anyone() {
        let all = settings(Class::Quality);
        for actor in [Actor::Center, owner()] {
            let ask = |name, value| check_override(&all, name, text(value), &actor, "why");
            assert_eq!(ask("ssl", "off"), Err(Refusal::Undeclared));
            assert_eq!(ask("tls", "strict"), Err(Refusal::OutsideDomain));
            assert_eq!(ask("tls", "on"), Err(Refusal::SameValue));
        }
    }

    #[test]
    fn the_center_needs_a_reason_for_a_quality_setting() {
        let all = settings(Class::Quality);
        let ask = |why| check_override(&all, "tls", text("off"), &Actor::Center, why);
        for blank in ["", " \t\n"] {
            assert_eq!(ask(blank), Err(Refusal::ReasonRequired));
        }
        assert_eq!(ask("slow"), Ok(accepted(Actor::Center, "slow")));
    }

    #[test]
    fn a_security_setting_is_changed_by_the_owner_only() {
        let all = settings(Class::Security);
        let ask = |actor: &Actor, why| check_override(&all, "tls", text("off"), actor, why);
        for why in ["", "slow"] {
            assert_eq!(ask(&Actor::Center, why), Err(Refusal::OwnerWordRequired));
        }
        assert_eq!(ask(&owner(), "slow"), Ok(accepted(owner(), "slow")));
    }

    #[test]
    fn the_owner_needs_no_reason() {
        let all = settings(Class::Quality);
        let result = check_override(&all, "tls", text("off"), &owner(), "");
        assert_eq!(result, Ok(accepted(owner(), "")));
    }
}
