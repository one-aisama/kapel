//! The used percent of a connection and of a project's connections, read from the journal (R-039, R-141).

use crate::connlimit::limited_connections;
use crate::gateresult::LOCAL_DEVICE;
use crate::usageaction::{AtThreshold, usage_action};
use kapel_claude::limit::rejection_in_force;
use kapel_journal::Recorded;
use kapel_project::connections::project_connections;
use kapel_system::connection::Connections;
use std::collections::BTreeMap;

/// The used percent of the connection's login at `now_secs`: 100 when out of its limit, else the largest
/// of the latest readings of each kind that still hold; `None` without one.
pub fn connection_percent(events: &[Recorded], connection: &str, now_secs: u64) -> Option<u32> {
    if limited_connections(events, now_secs).contains_key(connection) {
        return Some(100);
    }
    let connections = Connections::from_events(events);
    let own = connections.get(connection)?;
    let start = events.iter().rposition(|r| r.event().kind == "core_started");
    // The latest reading of each kind of the login, with its place in the journal.
    let mut latest = BTreeMap::new();
    for (at, event) in events.iter().map(Recorded::event).enumerate() {
        let Some(data) = event.data.as_ref().filter(|_| event.kind == "rate_limit") else {
            continue;
        };
        let read = data["connection"].as_str().and_then(|name| connections.get(name));
        if read.is_some_and(|c| (&c.harness, &c.login) == (&own.harness, &own.login)) {
            let reading = (at, data["resets_at"].as_u64(), data["percent"].as_u64());
            latest.insert(data["kind"].as_str(), reading);
        }
    }
    latest
        .into_values()
        .filter(|&(at, resets_at, _)| holds(at, resets_at, start, now_secs))
        .filter_map(|(_, _, percent)| u32::try_from(percent?).ok())
        .max()
}

/// Whether the reading at place `at` of the journal still holds: before its reset time, else only when it
/// came after the last core start.
fn holds(at: usize, resets_at: Option<u64>, start: Option<usize>, now_secs: u64) -> bool {
    match resets_at {
        Some(reset) => now_secs < reset,
        None => start.is_none_or(|start| at > start),
    }
}

/// The used percent of the default login of this device at `now_secs`, from the readings of any project
/// that name no connection and run on this device, or name one for which `runs_default` is true: the largest of the latest readings of
/// each kind that still hold, a rejection being 100; `None` without one.
pub fn default_login_percent(events: &[Recorded], runs_default: impl Fn(&str) -> bool, now_secs: u64) -> Option<u32> {
    let start = events.iter().rposition(|r| r.event().kind == "core_started");
    let mut latest = BTreeMap::new();
    for (at, event) in events.iter().map(Recorded::event).enumerate() {
        let Some(data) = event.data.as_ref().filter(|_| event.kind == "rate_limit") else {
            continue;
        };
        let counts = match data["connection"].as_str() {
            Some(connection) => runs_default(connection),
            None => event.device.as_deref().is_none_or(|device| device == LOCAL_DEVICE),
        };
        if counts {
            latest.insert(data["kind"].as_str(), (at, data));
        }
    }
    latest
        .into_values()
        .filter(|&(at, data)| holds(at, data["resets_at"].as_u64(), start, now_secs))
        .filter_map(|(_, data)| {
            let status = data["status"].as_str();
            if status.is_some_and(|status| rejection_in_force(status, data["resets_at"].as_u64(), now_secs)) {
                return Some(100);
            }
            u32::try_from(data["percent"].as_u64()?).ok()
        })
        .max()
}

/// The used percent that counts for the project: of its primary connection when its system stops at the
/// threshold, of the freest listed one when it hands over. A connection without a reading counts as
/// `assumed`, else 0; `None` when the project lists no connections.
pub fn project_percent(events: &[Recorded], project: &str, now_secs: u64, assumed: Option<u32>) -> Option<u32> {
    let listing = project_connections(project, events)?;
    let percent = |name: &String| {
        connection_percent(events, name, now_secs)
            .or(assumed)
            .unwrap_or_default()
    };
    match usage_action(events, project) {
        AtThreshold::Stop => Some(percent(&listing.primary)),
        AtThreshold::HandOver => listing.connections.iter().map(percent).min(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::base::draft_in;
    use crate::testdir::TestDir;
    use kapel_core::failures::core_started;
    use kapel_env::package::{Package, Version};
    use kapel_journal::{Event, Journal, KAPEL_WIDE};
    use kapel_model::Role;
    use kapel_project::card::{ProjectCard, ProjectKind, Registration};
    use kapel_project::connections::CONNECTIONS_SET;
    use kapel_project::projectsystem::SWITCHED;
    use kapel_project::registry::registration_event;
    use kapel_system::connection::{Connection, added_event};
    use serde_json::json;

    type R = Result<(), Box<dyn std::error::Error>>;

    fn reading(connection: &str, status: &str, resets_at: Option<u64>, percent: u32) -> Event {
        let data = json!({"connection": connection, "kind": "five_hour", "status": status,
            "resets_at": resets_at, "percent": percent});
        draft_in("kapel", "rate_limit", Role::Program, None, data)
    }

    fn hand_over() -> Event {
        let data = json!({"system": "web", "action": "hand_over"});
        draft_in(KAPEL_WIDE, "system_usage_action_set", Role::Owner, None, data)
    }

    /// A journal read back: connections `a` and `b` on two logins, the project "p" built by "web"
    /// that lists both with `a` primary, then `later`.
    fn journaled(name: &str, later: Vec<Event>) -> Result<Vec<Recorded>, Box<dyn std::error::Error>> {
        let dir = TestDir::new("usagemeter", name)?;
        let path = dir.join("journal.jsonl");
        let mut journal = Journal::open(&path)?;
        let package = Package {
            version: Version(1),
            elements: vec![],
            docs: vec![],
        };
        let card = ProjectCard {
            number: 1,
            name: "p".into(),
            kind: ProjectKind::New,
            package: Version(1),
        };
        let registration = Registration { card, package };
        let owner = draft_in("p", SWITCHED, Role::Owner, None, json!({"system": "web"}));
        let connections = ["a", "b"].map(|name| {
            added_event(&Connection {
                name: name.into(),
                harness: "h".into(),
                login: name.into(),
                device: "d1".into(),
            })
        });
        let listing = json!({"connections": ["a", "b"], "primary": "a"});
        let listed = draft_in("p", CONNECTIONS_SET, Role::Owner, None, listing);
        let registered = registration_event(&registration, owner.who.clone())?;
        let first = connections.into_iter().chain([registered, owner, listed]);
        for event in first.chain(later) {
            journal.append(event)?;
        }
        Ok(kapel_journal::read_all(&path)?.events)
    }

    #[test]
    fn a_rejection_counts_only_against_its_own_login() -> R {
        let later = vec![
            reading("a", "rejected", Some(100), 40),
            reading("b", "allowed", Some(100), 30),
        ];
        let events = journaled("rejection", later)?;
        assert_eq!(connection_percent(&events, "a", 99), Some(100));
        assert_eq!(connection_percent(&events, "b", 99), Some(30));
        Ok(())
    }

    #[test]
    fn stop_follows_the_primary_and_hand_over_the_freest() -> R {
        let mut later = vec![
            reading("a", "allowed", Some(100), 90),
            reading("b", "allowed", Some(100), 20),
        ];
        let stop = journaled("stop", later.clone())?;
        assert_eq!(project_percent(&stop, "p", 99, None), Some(90));
        assert_eq!(project_percent(&stop, "none", 99, None), None);
        later.push(hand_over());
        let freest = journaled("freest", later)?;
        assert_eq!(project_percent(&freest, "p", 99, None), Some(20));
        Ok(())
    }

    fn unnamed(percent: u32, device: Option<&str>) -> Event {
        let data = json!({"kind": "five_hour", "status": "allowed", "resets_at": 100, "percent": percent});
        let mut event = draft_in("kapel", "rate_limit", Role::Program, None, data);
        event.device = device.map(str::to_string);
        event
    }

    #[test]
    fn the_default_login_ignores_readings_of_other_devices() -> R {
        let remote = journaled("default-remote", vec![unnamed(99, Some("laptop"))])?;
        assert_eq!(default_login_percent(&remote, |_| false, 99), None);
        let both = journaled("default-both", vec![unnamed(34, None), unnamed(99, Some("laptop"))])?;
        assert_eq!(default_login_percent(&both, |_| false, 99), Some(34));
        let local = journaled("default-local", vec![unnamed(34, Some("local"))])?;
        assert_eq!(default_login_percent(&local, |_| false, 99), Some(34));
        Ok(())
    }

    #[test]
    fn an_expired_reading_is_ignored() -> R {
        let later = vec![
            reading("a", "allowed", Some(100), 90),
            reading("b", "allowed", None, 20),
            core_started(false),
        ];
        let events = journaled("expired", later)?;
        assert_eq!(connection_percent(&events, "a", 99), Some(90));
        assert_eq!(connection_percent(&events, "a", 100), None);
        assert_eq!(connection_percent(&events, "b", 99), None);
        assert_eq!(project_percent(&events, "p", 100, Some(50)), Some(50));
        assert_eq!(project_percent(&events, "p", 100, None), Some(0));
        Ok(())
    }
}
