//! Which connections are out of their limit now, read from the journal (R-141, R-039).

use kapel_claude::limit::rejection_in_force;
use kapel_journal::Recorded;
use kapel_system::connection::{Connection, Connections};
use std::collections::BTreeMap;

/// Connection name -> reset time in seconds (`None` unknown) of every connection out of its limit at `now_secs`.
/// The limit belongs to the login: connections with one (harness, login) share readings, also across devices.
pub fn limited_connections(events: &[Recorded], now_secs: u64) -> BTreeMap<String, Option<u64>> {
    let connections = Connections::from_events(events);
    let start = events.iter().rposition(|r| r.event().kind == "core_started");
    // The latest reading of each (harness, login, reading kind), with its place in the journal.
    let mut latest = BTreeMap::new();
    for (at, event) in events.iter().map(Recorded::event).enumerate() {
        let Some(data) = event.data.as_ref().filter(|_| event.kind == "rate_limit") else {
            continue;
        };
        if let Some(c) = data["connection"].as_str().and_then(|name| connections.get(name)) {
            let key = (&c.harness, &c.login, data["kind"].as_str());
            latest.insert(key, (at, data["status"].as_str(), data["resets_at"].as_u64()));
        }
    }
    let mut logins = BTreeMap::new();
    for ((harness, login, _), (at, status, resets_at)) in latest {
        // An unknown reset does not outlive a restart of the core; a known one holds until it comes.
        let stale = resets_at.is_none() && start.is_some_and(|start| at < start);
        if !stale && status.is_some_and(|status| rejection_in_force(status, resets_at, now_secs)) {
            logins
                .entry((harness, login))
                .and_modify(|reset: &mut Option<u64>| *reset = reset.zip(resets_at).map(|(a, b)| a.max(b)))
                .or_insert(resets_at);
        }
    }
    let limited = |c: &Connection| {
        let reset = logins.get(&(&c.harness, &c.login))?;
        Some((c.name.clone(), *reset))
    };
    connections.list().iter().filter_map(limited).collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::base::draft_in;
    use crate::testdir::TestDir;
    use kapel_core::failures::core_started;
    use kapel_journal::{Event, Journal};
    use kapel_model::Role;
    use kapel_system::connection::added_event;
    use serde_json::json;

    type R = Result<(), Box<dyn std::error::Error>>;
    /// The time of a call and the connections expected to be limited then, with their resets.
    type Row<'a> = (u64, &'a [(&'a str, Option<u64>)]);

    fn added(name: &str, harness: &str, login: &str, device: &str) -> Event {
        added_event(&Connection {
            name: name.into(),
            harness: harness.into(),
            login: login.into(),
            device: device.into(),
        })
    }

    fn reading(connection: &str, kind: &str, status: &str, resets_at: Option<u64>) -> Event {
        let data = json!({"connection": connection, "kind": kind, "status": status, "resets_at": resets_at});
        draft_in("kapel", "rate_limit", Role::Program, None, data)
    }

    /// Journals connections `a` and `b` (one login, two devices), `other` (its own) and then `events`.
    fn check(name: &str, events: Vec<Event>, table: &[Row]) -> R {
        let dir = TestDir::new("connlimit", name)?;
        let path = dir.join("journal.jsonl");
        let mut journal = Journal::open(&path)?;
        let connections = [
            added("a", "h", "work", "d1"),
            added("b", "h", "work", "d2"),
            added("other", "h2", "work", "d1"),
        ];
        for event in connections.into_iter().chain(events) {
            journal.append(event)?;
        }
        let read = kapel_journal::read_all(&path)?.events;
        for &(now, expected) in table {
            let expected = expected.iter().map(|&(n, reset)| (n.to_string(), reset)).collect();
            assert_eq!(limited_connections(&read, now), expected, "{name} at {now}");
        }
        Ok(())
    }

    #[test]
    fn a_login_on_two_devices_is_limited_until_the_reset() -> R {
        let events = vec![reading("b", "five_hour", "rejected", Some(100))];
        let both: &[_] = &[("a", Some(100)), ("b", Some(100))];
        check("reset", events, &[(99, both), (100, &[])])
    }

    #[test]
    fn only_a_later_reading_of_the_same_kind_clears() -> R {
        let events = vec![
            reading("a", "five_hour", "rejected", Some(300)),
            reading("a", "seven_day", "rejected", Some(200)),
            reading("b", "five_hour", "allowed", Some(300)),
        ];
        check("cleared", events, &[(99, &[("a", Some(200)), ("b", Some(200))])])
    }

    #[test]
    fn several_kinds_give_the_latest_reset_or_unknown() -> R {
        let mut events = vec![
            reading("a", "five_hour", "rejected", Some(300)),
            reading("b", "seven_day", "rejected", Some(200)),
        ];
        check("latest", events.clone(), &[(99, &[("a", Some(300)), ("b", Some(300))])])?;
        events.push(reading("a", "overage", "rejected", None));
        check("unknown", events, &[(99, &[("a", None), ("b", None)])])
    }

    #[test]
    fn only_a_known_reset_outlives_a_restart() -> R {
        let events = vec![
            reading("a", "five_hour", "rejected", Some(100)),
            reading("other", "five_hour", "rejected", None),
            core_started(false),
        ];
        let kept: &[_] = &[("a", Some(100)), ("b", Some(100))];
        check("restart", events.clone(), &[(99, kept)])?;
        let mut again = events;
        again.push(reading("other", "five_hour", "rejected", None));
        check("after", again, &[(100, &[("other", None)])])
    }

    #[test]
    fn a_reading_without_a_known_connection_is_ignored() -> R {
        let mut unnamed = reading("a", "five_hour", "rejected", None);
        unnamed.data = Some(json!({"kind": "five_hour", "status": "rejected"}));
        let events = vec![unnamed, reading("gone", "five_hour", "rejected", None)];
        check("ignored", events, &[(99, &[])])
    }
}
