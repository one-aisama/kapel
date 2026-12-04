//! The connection a session start runs on: chosen among the project's connections on its device (R-140).

use crate::settingslog::settings_from_events;
use crate::usageaction::{AtThreshold, usage_action};
use crate::usagemeter::connection_percent;
use kapel_journal::Recorded;
use kapel_project::connections::project_connections;
use kapel_sessions::SessionRecord;
use kapel_system::connection::Connections;
use std::time::{SystemTime, UNIX_EPOCH};

/// The first of the project's connections on `device`: the primary, then the others as listed. When the
/// project's system hands over, the first of them that still has usage, if any does (R-039).
pub fn connection_for(events: &[Recorded], project: &str, device: &str) -> Option<String> {
    let listed = project_connections(project, events)?;
    let added = Connections::from_events(events);
    let on_device = |name: &&str| added.get(name).is_some_and(|c| c.device == device);
    let mut here = listed.order().into_iter().filter(on_device);
    let first = here.next()?;
    if usage_action(events, project) == AtThreshold::Stop {
        return Some(first.to_string());
    }
    let settings = settings_from_events(events, project).unwrap_or_default();
    let stop = settings.get("usage_stop_percent").unwrap_or(99);
    let now = SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |d| d.as_secs());
    let free = |name: &&str| connection_percent(events, name, now).is_none_or(|used| u64::from(used) < stop);
    let chosen = std::iter::once(first).chain(here).find(free).unwrap_or(first);
    Some(chosen.to_string())
}

/// Gives a record that names no connection the one for its device, if the project has one there.
pub fn on_connection(record: &mut SessionRecord, project: &str, events: &[Recorded]) {
    if record.connection.is_none() {
        record.connection = connection_for(events, project, &record.device);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::linestart::{Executor, start_line};
    use crate::sessionexec::SessionExecutor;
    use crate::sessionexec::tests::{PLAN, StandIn};
    use crate::status::record_move_in;
    use crate::testdir::TestDir;
    use kapel_core::core::Core;
    use kapel_env::coderules::CodeRules;
    use kapel_env::package::{Package, Version};
    use kapel_journal::{KAPEL_WIDE, Who};
    use kapel_model::{EnvValue, Role, UnitStatus};
    use kapel_plan::{MoveProof, parse_plan};
    use kapel_project::card::{ProjectCard, ProjectKind, Registration};
    use kapel_project::connections::set_connections;
    use kapel_project::projectsystem::SWITCHED;
    use kapel_project::registry::registration_event;
    use kapel_system::connection::{Connection, added_event};
    use serde_json::json;

    type R<T = ()> = Result<T, Box<dyn std::error::Error>>;

    /// A journal with the project "p", "a" and "c" on dev-a, "b" on dev-b, and the listing, if any.
    fn connected(dir: &TestDir, listing: Option<(&[&str], &str)>) -> R<Core> {
        let mut core = Core::open(&dir.join("j.jsonl"))?;
        let package = Package {
            version: Version(1),
            elements: Vec::new(),
            docs: Vec::new(),
        };
        let card = ProjectCard {
            number: 1,
            name: "p".into(),
            kind: ProjectKind::New,
            package: Version(1),
        };
        let owner = Who {
            role: Role::Owner,
            session: None,
            env: None,
            model: None,
        };
        core.record(registration_event(&Registration { card, package }, owner.clone())?)?;
        for (name, device) in [("a", "dev-a"), ("b", "dev-b"), ("c", "dev-a")] {
            core.record(added_event(&Connection {
                name: name.into(),
                harness: "claude_code".into(),
                login: name.into(),
                device: device.into(),
            }))?;
        }
        if let Some((names, primary)) = listing {
            let names: Vec<String> = names.iter().map(ToString::to_string).collect();
            let event = set_connections("p", core.events_after(0), owner, &names, primary)?;
            core.record(event)?;
        }
        Ok(core)
    }

    #[test]
    fn the_choice_is_the_primary_then_the_listed_order_on_the_device() -> R {
        type Case = (Option<(&'static [&'static str], &'static str)>, Option<&'static str>);
        let table: [Case; 4] = [
            (Some((&["a", "c"], "c")), Some("c")),
            (Some((&["b", "c", "a"], "b")), Some("c")),
            (Some((&["b"], "b")), None),
            (None, None),
        ];
        for (listing, expected) in table {
            let dir = TestDir::new("sessionconn", "choice")?;
            let core = connected(&dir, listing)?;
            let chosen = connection_for(core.events_after(0), "p", "dev-a");
            assert_eq!(chosen.as_deref(), expected, "{listing:?}");
            assert_eq!(connection_for(core.events_after(0), "q", "dev-a"), None);
        }
        Ok(())
    }

    #[test]
    fn hand_over_takes_a_connection_that_still_has_usage() -> R {
        // The primary's reading as (status, percent, reset), the action, the chosen connection.
        let table = [
            (("rejected", 40, u64::MAX), "hand_over", "c"),
            (("rejected", 40, u64::MAX), "stop", "a"),
            (("allowed", 99, u64::MAX), "hand_over", "c"),
            (("allowed", 98, u64::MAX), "hand_over", "a"),
            (("rejected", 99, 1), "hand_over", "a"),
        ];
        for ((status, percent, resets_at), action, expected) in table {
            let dir = TestDir::new("sessionconn", "usage")?;
            let mut core = connected(&dir, Some((&["a", "c"], "a")))?;
            let draft = |project, kind, data| crate::base::draft_in(project, kind, Role::Owner, None, data);
            core.record(draft("p", SWITCHED, json!({"system": "web"})))?;
            let set = json!({"system": "web", "action": action});
            core.record(draft(KAPEL_WIDE, "system_usage_action_set", set))?;
            let reading = json!({"connection": "a", "kind": "five_hour", "status": status,
                "resets_at": resets_at, "percent": percent});
            core.record(draft(KAPEL_WIDE, "rate_limit", reading))?;
            let chosen = connection_for(core.events_after(0), "p", "dev-a");
            assert_eq!(
                chosen.as_deref(),
                Some(expected),
                "{status} {percent} {resets_at} {action}"
            );
        }
        Ok(())
    }

    #[test]
    fn the_records_and_events_of_the_starts_name_the_connection() -> R {
        let dir = TestDir::new("sessionconn", "starts")?;
        let mut core = connected(&dir, Some((&["b", "c"], "b")))?;
        let proof = MoveProof {
            merged: false,
            full_run_green: false,
        };
        for to in [UnitStatus::InList, UnitStatus::Running] {
            record_move_in(&mut core, "p", "U-001", to, Role::Program, &proof).map_err(|e| format!("{e:?}"))?;
        }
        let harness = StandIn {
            folder: dir.to_string_lossy().into_owned(),
            number: "S-1".into(),
            launched: Vec::new(),
            write_roots: 0,
            gifts: Vec::new(),
        };
        let rules = CodeRules::new(Vec::new()).map_err(|e| format!("{e:?}"))?;
        let plan = parse_plan(PLAN).map_err(|e| format!("{e:?}"))?;
        let mut executor = SessionExecutor::new(harness, "p".into(), plan, rules, None);
        start_line(&mut core, "p", &mut executor, "U-001").map_err(|e| format!("{e:?}"))?;
        let mut events = core.events_after(0).iter().map(Recorded::event);
        let created = events
            .find(|e| e.kind == "session_created")
            .and_then(|e| e.data.as_ref());
        assert_eq!(created.ok_or("not created")?["connection"], "c");
        let draft = |kind, data| crate::base::draft_in("p", kind, Role::Program, Some("U-001"), data);
        core.record(draft("result_handed_in", json!({"commit": "c1"})))?;
        let reviewed = executor.review("U-001", core.events_after(0)).ok_or("no reviews")?;
        let reviewed = reviewed.map_err(|refused| refused.reason)?;
        assert_eq!(reviewed.connection.as_deref(), Some("c"));
        core.record(draft("unit_given_out", json!({"system": "old"})))?;
        let refused = executor.admit("U-001", core.events_after(0)).err().ok_or("admitted")?;
        let rejected = refused.event.ok_or("no event")?;
        assert_eq!(rejected.data["connection"], "c");
        // Every event of a session names the harness; the events of no session name none (R-100).
        let harness = Some(EnvValue::Value("claude-code".to_string()));
        assert_eq!(rejected.who.env, harness);
        let recorded = core.events_after(0).iter().map(Recorded::event);
        let (of_sessions, others): (Vec<_>, Vec<_>) = recorded.partition(|e| e.who.session.is_some());
        assert!(!of_sessions.is_empty() && of_sessions.iter().all(|e| e.who.env == harness));
        assert!(!others.is_empty() && others.iter().all(|e| e.who.env.is_none()));
        Ok(())
    }
}
