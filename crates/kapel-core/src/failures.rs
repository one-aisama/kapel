//! Records of the core's own failures: start, clean stop, guard crash, stuck-unit analysis (R-116, R-117, R-119).
//!
//! The builders are pure: they return an event with `seq` 0. The caller sets `event.seq = core.next_seq()?`
//! just before `core.append(event)`, because a builder does not know the next seq.

use kapel_journal::{Event, KAPEL_WIDE, Who};
use kapel_model::Role;
use serde_json::{Value, json};
use std::path::Path;
use std::time::UNIX_EPOCH;

/// The event literal shared by all builders; unit, cause and the optional fields stay empty.
fn base(kind: &str, role: Role, data: Value) -> Event {
    Event {
        seq: 0,
        kind: kind.to_string(),
        project: KAPEL_WIDE.to_string(),
        who: Who {
            role,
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
        data: Some(data),
    }
}

/// R-116: the core started; `torn_tail` is true when a crash cut the last journal line.
pub fn core_started(torn_tail: bool) -> Event {
    base("core_started", Role::Program, json!({"torn_tail": torn_tail}))
}

/// The build of the program at `exe`: its modification time in seconds, or "" when it cannot be read.
pub fn build_stamp(exe: &Path) -> String {
    let modified = std::fs::metadata(exe).and_then(|m| m.modified());
    let secs = modified.ok().and_then(|t| t.duration_since(UNIX_EPOCH).ok());
    secs.map_or_else(String::new, |d| d.as_secs().to_string())
}

/// R-116: like [`core_started`]; `unclean` marks that the previous start never recorded a stop.
/// `build` names the running program build (see [`build_stamp`]).
pub fn core_started_after(torn_tail: bool, unclean: bool) -> Event {
    let exe = std::env::current_exe().unwrap_or_default();
    let mut data = json!({"torn_tail": torn_tail, "build": build_stamp(&exe)});
    if unclean {
        data["previous_ended"] = json!(false);
    }
    base("core_started", Role::Program, data)
}

/// R-116: the core stopped on purpose.
pub fn core_stopped_cleanly() -> Event {
    base("core_stopped", Role::Program, json!({}))
}

/// R-021, R-100: this system cannot tell an agent client of the socket from the owner; `None` when it can
/// (`checked`, see [`crate::peer::CHECKS_CLIENTS`]).
pub fn agent_check_unavailable(checked: bool) -> Option<Event> {
    let note = "this system has no agent-origin check, every socket client counts as the owner";
    let data = json!({"system": std::env::consts::OS, "note": note});
    (!checked).then(|| base("agent_check_unavailable", Role::Program, data))
}

/// R-117: a guard process crashed; only the record, supervision is another unit.
pub fn guard_crashed(guard: &str, exit: Option<i32>) -> Event {
    base("guard_crashed", Role::Program, json!({"guard": guard, "exit": exit}))
}

/// R-119: the center's analysis of a stuck unit; `cause_seq` is the seq of the event that caused it.
pub fn stuck_analysis(project: &str, unit: &str, cause: &str, cause_seq: Option<u64>) -> Event {
    let mut event = base("stuck_analysis", Role::Center, json!({"analysis": cause}));
    event.project = project.to_string();
    event.unit = Some(unit.to_string());
    event.cause = cause_seq;
    event
}

#[cfg(test)]
mod tests {
    use super::*;

    type R = Result<(), Box<dyn std::error::Error>>;

    #[test]
    fn started_after_adds_previous_ended_only_when_unclean() {
        let build = build_stamp(&std::env::current_exe().unwrap_or_default());
        assert_eq!(
            core_started_after(true, true).data,
            Some(json!({"torn_tail": true, "build": build, "previous_ended": false}))
        );
        let plain = json!({"torn_tail": false, "build": build});
        assert_eq!(core_started_after(false, false).data, Some(plain));
    }

    #[test]
    fn build_stamp_follows_the_file_and_is_empty_when_unreadable() -> R {
        let dir = kapel_model::testdir::TestDir::new("build-stamp")?;
        let path = dir.join("build");
        std::fs::write(&path, b"a")?;
        let first = build_stamp(&path);
        assert_eq!(first, build_stamp(&path));
        let later = std::fs::File::options().write(true).open(&path)?;
        later.set_modified(UNIX_EPOCH + std::time::Duration::from_secs(first.parse::<u64>()? + 100))?;
        let second = build_stamp(&path);
        std::fs::remove_file(&path)?;
        assert!(second.parse::<u64>()? > first.parse::<u64>()?);
        assert_eq!(build_stamp(&path), "");
        Ok(())
    }

    #[test]
    fn start_stop_and_crash_records_have_expected_shape() {
        let torn = core_started(true);
        assert_eq!((torn.seq, torn.cause), (0, None));
        let started = core_started(false);
        let stopped = core_stopped_cleanly();
        let crashed = guard_crashed("g1", Some(3));
        let no_exit = guard_crashed("g1", None);
        for (e, kind, data) in [
            (&torn, "core_started", json!({"torn_tail": true})),
            (&started, "core_started", json!({"torn_tail": false})),
            (&stopped, "core_stopped", json!({})),
            (&crashed, "guard_crashed", json!({"guard": "g1", "exit": 3})),
            (&no_exit, "guard_crashed", json!({"guard": "g1", "exit": null})),
        ] {
            assert_eq!(
                (e.kind.as_str(), e.who.role, e.unit.as_deref()),
                (kind, Role::Program, None)
            );
            assert_eq!(e.data, Some(data));
            assert_eq!(e.project, KAPEL_WIDE);
        }
    }

    #[test]
    fn only_a_system_without_the_client_check_gets_a_record() -> R {
        assert!(agent_check_unavailable(true).is_none());
        let e = agent_check_unavailable(false).ok_or("no record")?;
        assert_eq!(
            (e.kind.as_str(), e.who.role, e.project.as_str()),
            ("agent_check_unavailable", Role::Program, KAPEL_WIDE)
        );
        let note = "this system has no agent-origin check, every socket client counts as the owner";
        assert_eq!(e.data, Some(json!({"system": std::env::consts::OS, "note": note})));
        Ok(())
    }

    #[test]
    fn stuck_analysis_sets_center_unit_cause_and_analysis() {
        let with = stuck_analysis("web", "U-9", "waiting on dep", Some(7));
        let without = stuck_analysis("docs", "U-9", "x", None);
        assert_eq!((with.project.as_str(), without.project.as_str()), ("web", "docs"));
        assert_eq!(
            (with.kind.as_str(), with.who.role, with.unit.as_deref(), with.cause),
            ("stuck_analysis", Role::Center, Some("U-9"), Some(7))
        );
        assert_eq!(with.data, Some(json!({"analysis": "waiting on dep"})));
        assert_eq!((without.unit.as_deref(), without.cause), (Some("U-9"), None));
        assert_eq!(without.data, Some(json!({"analysis": "x"})));
    }

    #[test]
    fn stuck_analysis_keeps_cause_seq_through_the_journal() -> R {
        let dir = crate::core::TmpDir::new("failures", "cause")?;
        let path = dir.join("j.jsonl");
        let mut core = crate::core::Core::open_quiet(&path)?;
        let mut a = core_started(false);
        a.seq = core.next_seq()?;
        core.append(a)?;
        let mut e = stuck_analysis("web", "U-9", "waiting on dep", Some(1));
        e.seq = core.next_seq()?;
        core.append(e)?;
        let out = kapel_journal::read_all(&path)?;
        assert_eq!(out.events.len(), 2);
        let stuck = out.events[1].event();
        assert_eq!(stuck.seq, 2);
        assert_eq!(
            (stuck.kind.as_str(), stuck.cause, stuck.unit.as_deref()),
            ("stuck_analysis", Some(1), Some("U-9"))
        );
        assert_eq!(stuck.data, Some(json!({"analysis": "waiting on dep"})));
        Ok(())
    }
}
