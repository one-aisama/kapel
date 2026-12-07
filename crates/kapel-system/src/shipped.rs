//! The journal record of the default system that ships with Kapel, written by the program (R-155).

use kapel_env::change::Actor;
use kapel_journal::Who;
use kapel_model::Role;
use serde_json::{Value, json};

use crate::record::SystemEvent;
use crate::store::{StoreError, SystemStore, check_counters};
use crate::system::System;

/// The name of the one system that ships with Kapel.
pub const DEFAULT_SYSTEM: &str = "default";

/// The data key that marks the record of a shipped system.
const SHIPPED: &str = "shipped";

/// Why a system cannot be recorded as shipped.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ShippedError {
    /// Only `DEFAULT_SYSTEM` ships with Kapel.
    Name(String),
    Store(StoreError),
}

/// The `system_created` record of a shipped system: written by the program, without a session.
pub fn created(system: System) -> Result<SystemEvent, ShippedError> {
    if system.name != DEFAULT_SYSTEM {
        return Err(ShippedError::Name(system.name));
    }
    let who = Who {
        role: Role::Program,
        session: None,
        env: None,
        model: None,
    };
    check_counters(&system).map_err(|e| ShippedError::Store(StoreError::Invalid(e)))?;
    // A scratch store applies every other rule of a new system.
    let saved = SystemStore::default().save_new(system, &Actor::Center, &who);
    let mut event = saved.map_err(ShippedError::Store)?;
    if let Some(data) = event.data.as_object_mut() {
        data.insert(SHIPPED.into(), json!(true));
    }
    Ok(event)
}

/// Whether a creation record is the one `created` writes, as far as its writer, name and key go.
pub(crate) fn is_shipped(name: &str, data: &Value, who: &Who) -> bool {
    let by_program = who.role == Role::Program && who.session.is_none();
    by_program && name == DEFAULT_SYSTEM && data.get(SHIPPED) == Some(&Value::Bool(true))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::edit::Edit;
    use crate::record::AuthorError;
    use crate::replay::{Fault, ReplayError, replay};
    use crate::store::tests::{author, system};
    use crate::system::SystemError;
    use kapel_journal::Event;

    fn shipped() -> Event {
        created(system(DEFAULT_SYSTEM)).unwrap().into_event(1, "demo")
    }

    #[test]
    fn the_shipped_record_replays_to_the_stored_system() {
        let event = shipped();
        assert_eq!(event.who.role, Role::Program);
        assert_eq!(event.who.session, None);
        assert_eq!(event.data.as_ref().unwrap()["shipped"], true);
        let store = replay([&event]).unwrap();
        assert_eq!(store.names(), [DEFAULT_SYSTEM]);
        assert_eq!(store.get(DEFAULT_SYSTEM).unwrap().system(), &system(DEFAULT_SYSTEM));
    }

    #[test]
    fn another_name_and_an_invalid_system_are_not_shipped() {
        assert_eq!(created(system("web")), Err(ShippedError::Name("web".into())));
        let mut invalid = system(DEFAULT_SYSTEM);
        invalid.steps.push(invalid.steps[0].clone());
        let error = SystemError::DuplicateId("plan".into());
        assert_eq!(created(invalid), Err(ShippedError::Store(StoreError::Invalid(error))));
    }

    #[test]
    fn a_system_with_an_incomplete_counter_is_not_shipped() {
        let mut incomplete = system(DEFAULT_SYSTEM);
        let mut counter = incomplete.rules[0].clone();
        counter.id = "fails".into();
        counter.body = "threshold = 3\nevent = \"gate\"\nwindow_days = 7".into();
        incomplete.counters = vec![counter];
        let error = SystemError::Counter {
            id: "fails".into(),
            reason: "counter has no action at its threshold".into(),
        };
        assert_eq!(
            created(incomplete),
            Err(ShippedError::Store(StoreError::Invalid(error)))
        );
    }

    #[test]
    fn a_program_record_under_another_name_or_without_the_key_is_a_fault() {
        let fault = Fault::Author(AuthorError::Role(Role::Program));
        let refused = Err(ReplayError { seq: 1, fault });
        let mut renamed = shipped();
        let data = renamed.data.as_mut().unwrap();
        data["system"] = json!("web");
        data["content"]["name"] = json!("web");
        assert_eq!(replay([&renamed]), refused);
        for key in [None, Some(json!(false))] {
            let mut unmarked = shipped();
            let data = unmarked.data.as_mut().unwrap().as_object_mut().unwrap();
            data.remove(SHIPPED);
            data.extend(key.map(|value| (SHIPPED.into(), value)));
            assert_eq!(replay([&unmarked]), refused);
        }
        let mut owner = shipped();
        owner.who.role = Role::Owner;
        let fault = Fault::Author(AuthorError::Role(Role::Owner));
        assert_eq!(replay([&owner]), Err(ReplayError { seq: 1, fault }));
    }

    #[test]
    fn a_session_can_still_change_the_shipped_system() {
        let mut events = vec![shipped()];
        let mut store = replay(&events).unwrap();
        let edit = Edit::SetLogic("test first".into());
        let change = store.change(DEFAULT_SYSTEM, &edit, &Actor::Center, "why", &author("s8"));
        events.push(change.unwrap().into_event(2, "demo"));
        let replayed = replay(&events).unwrap();
        assert_eq!(replayed.get(DEFAULT_SYSTEM).unwrap().system().logic, "test first");
        assert_eq!(replayed, store);
    }
}
