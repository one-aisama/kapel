//! Working sessions that went silent past the threshold of their project, read from the journal (R-101).

use crate::base::draft_in;
use crate::settingslog::{SettingsLogError, settings_from_events};
use kapel_core::core::{Core, CoreError};
use kapel_journal::Recorded;
use kapel_model::Role;
use kapel_sessions::{Registry, SessionState};
use serde_json::json;

const BROKE_OFF: &str = "session_broke_off";
/// A sub-center ended its turn and waits for the next case.
const TURN: &str = "subcenter_turn";
/// A case or a keep-alive was sent to a sub-center.
const SENT: &str = "subcenter_sent";
/// The owner sent a message to the session; it moves a waiting sub-center like a send does.
const OWNER: &str = "owner_message";

/// A working session that has been silent longer than the threshold.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Silent {
    pub session: String,
    /// The unit the session was created for; a session of no unit has none.
    pub unit: Option<String>,
    pub silent_ms: u64,
    pub last_movement_ms: u64,
}

/// The journal time of the latest event of the unit; `None` for a unit with no event.
pub fn last_movement(events: &[Recorded], project: &str, unit: &str) -> Option<u64> {
    let mut latest = events.iter().rev().filter(|r| r.event().project == project);
    latest
        .find(|r| r.event().unit.as_deref() == Some(unit))
        .map(Recorded::at_ms)
}

/// The working sessions of the project whose latest event is older at `now_ms` than `session_silent_secs`
/// and that have not broken off yet, in list order; a threshold of 0 finds none. A sub-center that ended
/// its turn and was sent nothing since (by the desk or the owner) waits and is not silent.
pub fn silent(events: &[Recorded], project: &str, now_ms: u64) -> Result<Vec<Silent>, SettingsLogError> {
    let settings = settings_from_events(events, project)?;
    let secs = settings.get("session_silent_secs").unwrap_or(1800);
    if secs == 0 {
        return Ok(Vec::new());
    }
    let limit_ms = secs.saturating_mul(1000);
    let registry = Registry::from_events(events);
    let mut found = Vec::new();
    for entry in registry.list() {
        if entry.project != project || entry.state != Some(SessionState::Working) {
            continue;
        }
        let number = entry.record.number.as_str();
        let broke_off = events.iter().map(Recorded::event).any(|e| {
            let data = e.data.as_ref();
            e.kind == BROKE_OFF && data.is_some_and(|d| d["session"] == number)
        });
        let of_session = |r: &&Recorded| r.event().who.session.as_deref() == Some(number);
        let Some(last) = events.iter().rev().find(of_session) else {
            continue;
        };
        let silent_ms = now_ms.saturating_sub(last.at_ms());
        let mut kinds = events.iter().filter(of_session).map(|r| r.event().kind.as_str());
        let waiting = kinds.rfind(|kind| [TURN, SENT, OWNER].contains(kind)) == Some(TURN);
        if broke_off || waiting || silent_ms <= limit_ms {
            continue;
        }
        let created = events
            .iter()
            .filter(of_session)
            .find(|r| r.event().kind == "session_created");
        found.push(Silent {
            session: number.into(),
            unit: created.and_then(|r| r.event().unit.clone()),
            silent_ms,
            last_movement_ms: last.at_ms(),
        });
    }
    Ok(found)
}

/// Records that the silent session broke off; the program writes the event on the unit of the session.
pub fn record_broke_off(core: &mut Core, project: &str, entry: &Silent) -> Result<Recorded, CoreError> {
    let data = json!({
        "session": entry.session,
        "silent_secs": entry.silent_ms / 1000,
        "last_movement_ms": entry.last_movement_ms,
    });
    let new = draft_in(project, BROKE_OFF, Role::Program, entry.unit.as_deref(), data);
    core.record(new).cloned()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::session::{record_created, record_created_for};
    use crate::settingslog::change_setting;
    use crate::testdir::TestDir;
    use kapel_metrics::settings::Settings;
    use kapel_sessions::SessionRecord;
    use serde_json::from_value;

    type R<T = ()> = Result<T, Box<dyn std::error::Error>>;

    fn record(number: &str) -> serde_json::Result<SessionRecord> {
        from_value(json!({
            "number": number, "device": "dev-a", "folder": "f", "role": Role::Executor,
            "model": "m1", "effort": "low", "permissions": "default",
            "system": {"name": "sys", "package_version": "1"}, "variant": "executor",
        }))
    }

    /// An event of the session that, like the stream's, names no unit.
    fn event(core: &mut Core, number: &str, kind: &str) -> R {
        let mut new = draft_in("p", kind, Role::Executor, None, json!({"session": number}));
        new.who.session = Some(number.into());
        core.record(new)?;
        Ok(())
    }

    /// A journal where session "1" of unit "U-1" works.
    fn working(name: &str) -> R<(TestDir, Core)> {
        let dir = TestDir::new("silence", name)?;
        let mut core = Core::open(&dir.join("j.jsonl"))?;
        record_created_for(&mut core, &record("1")?, "p", "U-1")?;
        event(&mut core, "1", "session_init")?;
        Ok((dir, core))
    }

    fn last_at(core: &Core) -> u64 {
        core.events_after(0).last().map_or(0, Recorded::at_ms)
    }

    #[test]
    fn found_only_above_the_threshold_until_it_broke_off() -> R {
        let (_dir, mut core) = working("threshold")?;
        let at = last_at(&core);
        assert_eq!(silent(core.events_after(0), "p", at + 1_800_000)?, []);
        assert_eq!(silent(core.events_after(0), "q", at + 1_800_001)?, []);
        let want = Silent {
            session: "1".into(),
            unit: Some("U-1".into()),
            silent_ms: 1_800_001,
            last_movement_ms: at,
        };
        assert_eq!(silent(core.events_after(0), "p", at + 1_800_001)?, [want]);
        std::thread::sleep(std::time::Duration::from_millis(5));
        let data = json!({"session": "1"});
        core.record(draft_in("p", BROKE_OFF, Role::Program, Some("U-1"), data))?;
        let moved = last_movement(core.events_after(0), "p", "U-1");
        assert_eq!(moved, Some(last_at(&core)));
        assert!(moved > Some(at));
        assert_eq!(last_movement(core.events_after(0), "q", "U-1"), None);
        assert_eq!(last_movement(core.events_after(0), "p", "U-2"), None);
        assert_eq!(silent(core.events_after(0), "p", at + 9_000_000)?, []);
        Ok(())
    }

    #[test]
    fn a_recorded_break_off_is_listed_no_more_and_moves_the_unit() -> R {
        let (_dir, mut core) = working("record")?;
        let at = last_at(&core);
        let later = at + 1_800_001;
        let found = silent(core.events_after(0), "p", later)?;
        assert_eq!(found.len(), 1);
        std::thread::sleep(std::time::Duration::from_millis(5));
        let recorded = record_broke_off(&mut core, "p", &found[0])?;
        let event = recorded.event();
        assert_eq!((event.kind.as_str(), event.project.as_str()), (BROKE_OFF, "p"));
        assert_eq!((event.who.role, event.unit.as_deref()), (Role::Program, Some("U-1")));
        let want = json!({"session": "1", "silent_secs": 1800, "last_movement_ms": at});
        assert_eq!(event.data, Some(want));
        assert_eq!(silent(core.events_after(0), "p", later + 9_000_000)?, []);
        let moved = last_movement(core.events_after(0), "p", "U-1");
        assert!(moved >= Some(recorded.at_ms()) && moved > Some(at));
        Ok(())
    }

    #[test]
    fn a_waiting_or_ended_session_is_never_silent() -> R {
        let (_dir, mut core) = working("waiting")?;
        record_created(&mut core, &record("2")?, "p")?;
        event(&mut core, "1", "permission_request")?;
        let later = last_at(&core) + 9_000_000;
        assert_eq!(silent(core.events_after(0), "p", later)?, []);
        event(&mut core, "1", "permission_answered")?;
        assert_eq!(silent(core.events_after(0), "p", later + 9_000_000)?.len(), 1);
        event(&mut core, "1", "session_result")?;
        assert_eq!(silent(core.events_after(0), "p", later + 9_000_000)?, []);
        Ok(())
    }

    #[test]
    fn a_subcenter_after_its_turn_is_silent_only_after_a_later_send() -> R {
        let (_dir, mut core) = working("turn")?;
        event(&mut core, "1", TURN)?;
        event(&mut core, "1", "tokens_used")?;
        let later = last_at(&core) + 9_000_000;
        assert_eq!(silent(core.events_after(0), "p", later)?, []);
        std::thread::sleep(std::time::Duration::from_millis(5));
        event(&mut core, "1", SENT)?;
        let at = last_at(&core);
        assert_eq!(silent(core.events_after(0), "p", at + 1_800_000)?, []);
        let found = silent(core.events_after(0), "p", at + 1_800_001)?;
        assert_eq!(found.len(), 1);
        assert_eq!(found[0].last_movement_ms, at);
        event(&mut core, "1", TURN)?;
        assert_eq!(silent(core.events_after(0), "p", at + 9_000_000)?, []);
        Ok(())
    }

    #[test]
    fn an_owner_message_to_a_waiting_subcenter_ends_its_waiting() -> R {
        let (_dir, mut core) = working("owner")?;
        event(&mut core, "1", TURN)?;
        let later = last_at(&core) + 9_000_000;
        assert_eq!(silent(core.events_after(0), "p", later)?, []);
        std::thread::sleep(std::time::Duration::from_millis(5));
        event(&mut core, "1", OWNER)?;
        let at = last_at(&core);
        assert_eq!(silent(core.events_after(0), "p", at + 1_800_000)?, []);
        let found = silent(core.events_after(0), "p", at + 1_800_001)?;
        assert_eq!(found.len(), 1);
        assert_eq!(found[0].last_movement_ms, at);
        Ok(())
    }

    #[test]
    fn the_setting_of_the_project_moves_the_threshold_and_zero_switches_off() -> R {
        let (_dir, mut core) = working("setting")?;
        let later = last_at(&core) + 9_000_000;
        let mut settings = Settings::default();
        let name = "session_silent_secs";
        change_setting(&mut core, &mut settings, "p", name, 10_000, "center", "longer", 1)?;
        assert_eq!(silent(core.events_after(0), "p", later)?, []);
        change_setting(&mut core, &mut settings, "p", name, 0, "center", "off", 2)?;
        assert_eq!(silent(core.events_after(0), "p", later + 99_000_000)?, []);
        Ok(())
    }
}
