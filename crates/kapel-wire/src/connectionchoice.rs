//! The owner's model and effort of a connection, recorded and folded (R-013, R-140).

use std::collections::HashMap;

use kapel_core::core::{Core, CoreError};
use kapel_journal::{Event, Recorded, Who};
use kapel_model::Role;
use kapel_sessions::params::Effort;
use kapel_system::connection::Connections;
use kapel_system::feed::Harness;

/// Journal event kind: the owner chose the model or the effort of a connection.
pub const CHOICE_KIND: &str = "connection_choice_set";

/// Why a choice was not recorded.
#[derive(Debug, thiserror::Error)]
pub enum ChoiceError {
    #[error(transparent)]
    Core(#[from] CoreError),
    #[error("no connection named {0} is listed")]
    NotListed(String),
    #[error("neither a model nor an effort is given")]
    NoValue,
    #[error("a model is a word of at most 64 characters without spaces or control characters")]
    BadModel,
    #[error("an effort is one of low, medium, high, max")]
    BadEffort,
}

/// The owner's model and effort of a listed connection; a refusal records nothing (R-099).
pub fn set_connection_choice(
    core: &mut Core,
    connection: &str,
    model: Option<&str>,
    effort: Option<&str>,
) -> Result<(), ChoiceError> {
    let listed = Connections::from_events(core.events_after(0)).get(connection).is_some()
        || Harness::CONNECTABLE.iter().any(|h| h.name() == connection);
    if !listed {
        return Err(ChoiceError::NotListed(connection.to_string()));
    }
    if model.is_none() && effort.is_none() {
        return Err(ChoiceError::NoValue);
    }
    if model.is_some_and(|m| {
        m.is_empty() || m.chars().count() > 64 || m.chars().any(|c| c.is_whitespace() || c.is_control())
    }) {
        return Err(ChoiceError::BadModel);
    }
    if effort.is_some_and(|e| serde_json::from_value::<Effort>(e.into()).is_err()) {
        return Err(ChoiceError::BadEffort);
    }
    core.record(Event {
        seq: 0,
        kind: CHOICE_KIND.to_string(),
        project: "kapel".to_string(),
        who: Who {
            role: Role::Owner,
            session: None,
            env: None,
            model: None,
        },
        unit: None,
        attempt: None,
        run: None,
        device: None,
        commit: None,
        package_version: None,
        outcome: None,
        cause: None,
        data: Some(serde_json::json!({ "connection": connection, "model": model, "effort": effort })),
    })?;
    Ok(())
}

/// The model and the effort of each connection, folded from the owner's records in order.
pub fn connection_choices(events: &[Recorded]) -> HashMap<String, (Option<String>, Option<String>)> {
    let mut choices: HashMap<String, (Option<String>, Option<String>)> = HashMap::new();
    for event in events.iter().map(Recorded::event) {
        if event.kind != CHOICE_KIND || event.who.role != Role::Owner {
            continue;
        }
        let field = |name| event.data.as_ref()?.get(name)?.as_str().map(String::from);
        let Some(connection) = field("connection") else {
            continue;
        };
        let entry = choices.entry(connection).or_default();
        entry.0 = field("model").or(entry.0.take());
        entry.1 = field("effort").or(entry.1.take());
    }
    choices
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::connectionlife::add_connection;
    use crate::testdir::TestDir;
    use kapel_system::connection::Connection;

    #[test]
    fn a_choice_is_set_and_a_null_keeps_the_old_value_and_refusals_write_nothing()
    -> Result<(), Box<dyn std::error::Error>> {
        let dir = TestDir::new("connectionchoice", "journal")?;
        let path = dir.join("j.jsonl");
        let mut core = Core::open(&path)?;
        let c = Connection {
            name: "a".into(),
            harness: "claude_code".into(),
            login: "work".into(),
            device: "d1".into(),
        };
        add_connection(&mut core, &c)?;
        set_connection_choice(&mut core, "a", Some("opus"), Some("high"))?;
        let both = (Some("opus".to_string()), Some("high".to_string()));
        assert_eq!(connection_choices(core.events_after(0))["a"], both);
        set_connection_choice(&mut core, "a", None, Some("max"))?;
        let kept = (Some("opus".to_string()), Some("max".to_string()));
        assert_eq!(connection_choices(core.events_after(0))["a"], kept);

        let before = std::fs::read(&path)?;
        let long = "m".repeat(65);
        let refused = [
            ("zz", Some("opus"), None),
            ("a", Some(""), None),
            ("a", Some("two words"), None),
            ("a", Some(long.as_str()), None),
            ("a", None, Some("extreme")),
            ("a", None, None),
        ];
        for (name, model, effort) in refused {
            assert!(
                set_connection_choice(&mut core, name, model, effort).is_err(),
                "{name} {model:?} {effort:?}"
            );
        }
        assert_eq!(std::fs::read(&path)?, before);

        set_connection_choice(&mut core, "claude_code", Some("sonnet"), None)?;
        assert_eq!(
            connection_choices(core.events_after(0))["claude_code"].0.as_deref(),
            Some("sonnet")
        );
        Ok(())
    }
}
