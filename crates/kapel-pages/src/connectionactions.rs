//! The owner's new connection record (R-140, R-099, R-125).

use crate::connect;
use kapel_core::core::Core;
use kapel_core::pages::Refusal;
use kapel_link::Done;
use kapel_system::connection::{ADDED, Connection};
use kapel_system::feed::Harness;
use kapel_wire::connectionlife::{ConnectionLifeError, add_connection};

/// Records the connection when its harness can be connected and its device is listed and not retired.
pub fn add(core: &mut Core, connection: &Connection) -> Result<Done, Refusal> {
    let harness = &connection.harness;
    if !Harness::CONNECTABLE.iter().any(|h| h.name() == harness) {
        return Err(Refusal::Refused(format!("the harness {harness} cannot be connected")));
    }
    let device = &connection.device;
    let mut listed = connect::devices(core.events_after(0)).into_iter();
    if !listed.any(|row| row.id == *device && row.state != "retired") {
        return Err(Refusal::Refused(format!("no device {device} in use")));
    }
    add_connection(core, connection).map_err(|e| match e {
        ConnectionLifeError::Core(e) => Refusal::Unavailable(e.to_string()),
        other => Refusal::Refused(other.to_string()),
    })?;
    let mut events = core.events_after(0).iter().map(|r| r.event());
    Ok(Done {
        seq: events.rfind(|e| e.kind == ADDED).map(|e| e.seq),
    })
}

#[cfg(test)]
mod tests {
    use crate::backend::Backend;
    use crate::live::NoLive;
    use kapel_core::core::Core;
    use kapel_core::pages::{Pages, Refusal};
    use kapel_device::DeviceId;
    use kapel_link::{Action, Done, Page, Query};
    use kapel_model::Role;
    use kapel_wire::device::device_event;
    use kapel_wire::envlife::connect_environment;
    use serde_json::json;

    #[test]
    fn an_added_connection_is_offered_and_a_refused_one_writes_nothing() -> Result<(), Box<dyn std::error::Error>> {
        let dir = std::env::temp_dir().join(format!("kapel-pages-connection-{}", std::process::id()));
        std::fs::create_dir_all(&dir)?;
        let mut core = Core::open(&dir.join("j.jsonl"))?;
        for (kind, id) in [
            ("device_added", "d1"),
            ("device_added", "old"),
            ("device_retired", "old"),
        ] {
            core.record(device_event(
                kind,
                &DeviceId::new(id).map_err(|e| e.to_string())?,
                json!({}),
            ))?;
        }
        let action = |name: &str, harness: &str, login: &str, device: &str| Action::AddConnection {
            name: name.into(),
            harness: harness.into(),
            login: login.into(),
            device: device.into(),
        };
        let mut backend = Backend::new(NoLive);
        let done = backend.act(&mut core, &action("main", "claude_code", "work", "d1"));
        let last = core.events_after(0).last().ok_or("empty journal")?.event();
        assert_eq!((last.kind.as_str(), last.who.role), ("connection_added", Role::Owner));
        assert_eq!(done, Ok(Done { seq: Some(last.seq) }));
        connect_environment(&mut core, "claude_code")?;
        let page = backend.page_at(&core, &Query::NewProjectChoices, 0);
        assert!(
            matches!(&page, Ok(Page::NewProjectChoices(c)) if c.connections.iter().any(|row| row.name == "main")),
            "{page:?}"
        );
        let before = core.events_after(0).len();
        for refused in [
            action("main", "claude_code", "home", "d1"),
            action("b", "other", "home", "d1"),
            action("b", "claude_code", "home", "none"),
            action("b", "claude_code", "home", "old"),
        ] {
            let got = backend.act(&mut core, &refused);
            assert!(matches!(got, Err(Refusal::Refused(_))), "{got:?}");
        }
        assert_eq!(core.events_after(0).len(), before);
        std::fs::remove_dir_all(&dir)?;
        Ok(())
    }
}
