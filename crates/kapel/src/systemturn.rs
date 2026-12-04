//! The end of a turn of a system session: the written system is saved, or the session is nudged once (R-011, R-136, R-010).

use crate::host::{Host, Tag};
use crate::systemprompt::FILE;
use kapel_core::core::Core;
use kapel_journal::KAPEL_WIDE;
use kapel_wire::systemauthored::{apply_authored, request_of};
use kapel_wire::systemwaits::wait_for_word;
use serde_json::{Value, json};
use std::path::Path;

const AUTHORED: &str = "system_authored";
const NUDGED: &str = "system_session_nudged";
const FAILED: &str = "system_session_failed";

/// What the end of a turn leaves to do with a system session.
#[derive(Debug, PartialEq)]
pub enum Settled {
    /// The session is over.
    Closed,
    /// The session is to be sent this text.
    Nudge(String),
}

/// Records the saved system the session wrote; a first failure asks it to fix the file, a second one is final.
/// A change that only lacks the owner's word is left waiting for it and the session is closed (R-088).
/// None, with nothing recorded, for a session that is not a system session.
pub fn settle(core: &mut Core, tag: &Tag, is_error: bool) -> Option<Settled> {
    let number = &tag.record.number;
    let request = request_of(core.events_after(0), number)?;
    let written = if is_error {
        Err("the turn ended in an error".to_string())
    } else {
        let file = Path::new(&tag.record.folder).join(FILE);
        let text = std::fs::read_to_string(file).map_err(|e| format!("{FILE} is not read: {e}"));
        text.and_then(|text| {
            let name = request.system.as_deref();
            match (apply_authored(core, number, name, &text), name) {
                (Ok(system), _) => Ok(Some((AUTHORED, json!({"session": number, "system": system})))),
                (Err(refused), Some(system)) if refused.needs_word => {
                    let waits = wait_for_word(core, number, system, &text, &refused.reason);
                    Ok(waits.err().map(|error| {
                        eprintln!("kapel: a change is not left waiting: {error}");
                        (FAILED, json!({"session": number, "reason": refused.reason}))
                    }))
                }
                (Err(refused), _) => Err(refused.reason),
            }
        })
    };
    Some(match written {
        Ok(last) => {
            if let Some((kind, data)) = last {
                record(core, kind, data);
            }
            Settled::Closed
        }
        Err(reason) if !nudged(core, number) => {
            let text = format!("{reason}\nFix the file {FILE} in the session folder and end the turn.");
            record(core, NUDGED, json!({"session": number, "reason": reason}));
            Settled::Nudge(text)
        }
        Err(reason) => {
            record(core, FAILED, json!({"session": number, "reason": reason}));
            Settled::Closed
        }
    })
}

/// Settles the end of a turn and does to the hosted session what is left: sends it the nudge or closes it.
/// None, with nothing done, for a session that is not a system session.
pub fn turn_ended(core: &mut Core, host: &Host, tag: &Tag, is_error: bool) -> Option<Settled> {
    let settled = settle(core, tag, is_error)?;
    match &settled {
        Settled::Nudge(text) => host.send(&tag.record.number, text),
        Settled::Closed => host.close(&tag.record.number),
    }
    Some(settled)
}

/// Whether the journal says the system session of this number was already nudged.
fn nudged(core: &Core, number: &str) -> bool {
    core.events_after(0).iter().map(|r| r.event()).any(|e| {
        let session = e.data.as_ref().and_then(|data| data["session"].as_str());
        e.project == KAPEL_WIDE && e.kind == NUDGED && session == Some(number)
    })
}

/// Records an event of the program; a failed write is only printed, the fault stays set in the core.
fn record(core: &mut Core, kind: &str, data: Value) {
    let event = json!({"seq": 0, "kind": kind, "project": KAPEL_WIDE, "who": {"role": "program"}, "data": data});
    let written = serde_json::from_value(event).map_err(|e| e.to_string());
    let written = written.and_then(|event| core.record(event).map(drop).map_err(|e| e.to_string()));
    if let Err(error) = written {
        eprintln!("kapel: an event is not recorded: {error}");
    }
}

#[cfg(all(test, unix))]
mod tests {
    use super::*;
    use crate::host::Seen;
    use crate::sessiontask::tests::launching;
    use crate::systemprompt::system_prompt;
    use crate::testdir::TestDir;
    use kapel_claude::Incoming;
    use kapel_wire::inbox::waiting_from_events;
    use kapel_wire::systemauthored::{request_event, session_number};
    use kapel_wire::systemwaits::ITEM_PREFIX;
    use kapel_wire::systemword::systems_from_journal;
    use std::time::{Duration, Instant};

    type R = Result<(), Box<dyn std::error::Error>>;

    /// The tag of a system session that answers a recorded request, with its folder in `dir`.
    fn requested(core: &mut Core, dir: &Path) -> Result<Tag, Box<dyn std::error::Error>> {
        let seq = core.record(request_event(None, "a system for docs"))?.event().seq;
        let mut tag = launching("sh")?.tag;
        tag.unit = String::new();
        tag.record.number = session_number(seq);
        tag.record.folder = dir.to_string_lossy().into_owned();
        Ok(tag)
    }

    fn last(core: &Core) -> Result<(&str, Value), &'static str> {
        let event = core.events_after(0).last().ok_or("no event")?.event();
        Ok((event.kind.as_str(), event.data.clone().ok_or("no data")?))
    }

    #[test]
    fn a_written_system_is_saved_and_a_session_of_another_number_is_left_alone() -> R {
        let dir = TestDir::new("kapel-systemturn", "saved")?;
        let mut core = Core::open(&dir.join("journal.jsonl"))?;
        let tag = requested(&mut core, &dir)?;
        let prompt = system_prompt(false, "")?;
        let (_, example) = prompt.split_once("An example of the shape:\n").ok_or("no example")?;
        std::fs::write(dir.join(FILE), example)?;
        let mut other = tag.clone();
        other.record.number = "creation-1".into();
        let before = core.events_after(0).to_vec();
        assert_eq!(settle(&mut core, &other, false), None);
        assert_eq!(core.events_after(0), before);
        assert_eq!(settle(&mut core, &tag, false), Some(Settled::Closed));
        let expected = json!({"session": tag.record.number, "system": "example"});
        assert_eq!(last(&core)?, (AUTHORED, expected));
        let store = systems_from_journal(core.events_after(0)).map_err(|e| format!("{e:?}"))?;
        assert!(store.get("example").is_some());
        Ok(())
    }

    #[test]
    fn a_missing_file_nudges_once_and_then_fails() -> R {
        let dir = TestDir::new("kapel-systemturn", "nudged")?;
        let mut core = Core::open(&dir.join("journal.jsonl"))?;
        let tag = requested(&mut core, &dir)?;
        let Some(Settled::Nudge(text)) = settle(&mut core, &tag, false) else {
            return Err("not nudged".into());
        };
        let (kind, data) = last(&core)?;
        let reason = data["reason"].as_str().ok_or("no reason")?;
        assert_eq!(
            (kind, data["session"].as_str()),
            (NUDGED, Some(tag.record.number.as_str()))
        );
        assert!(reason.contains("system.json is not read"), "{reason}");
        assert!(
            text.contains(reason) && text.contains("Fix the file system.json"),
            "{text}"
        );
        assert!(text.contains("end the turn"), "{text}");
        assert_eq!(settle(&mut core, &tag, true), Some(Settled::Closed));
        let expected = json!({"session": tag.record.number, "reason": "the turn ended in an error"});
        assert_eq!(last(&core)?, (FAILED, expected));
        Ok(())
    }

    #[test]
    fn a_switched_off_security_element_closes_the_session_and_leaves_the_change_waiting() -> R {
        let dir = TestDir::new("kapel-systemturn", "waiting")?;
        let mut core = Core::open(&dir.join("journal.jsonl"))?;
        let mut file = json!({
            "name": "web", "logic": "build in steps", "plan_template": "template",
            "steps": [], "rules": [], "utilities": [], "hooks": [], "watchers": [], "counters": [],
            "package": {"version": 1, "docs": [], "elements": [{"id": "secrets", "kind": "guard",
                "class": "security", "topic": "secrets", "enabled": true, "text": "no secrets"}]},
        });
        apply_authored(&mut core, "system-1", None, &file.to_string())?;
        let mut tag = requested(&mut core, &dir)?;
        let seq = core.record(request_event(Some("web"), "no guard"))?.event().seq;
        tag.record.number = session_number(seq);
        file["package"]["elements"][0]["enabled"] = json!(false);
        std::fs::write(dir.join(FILE), file.to_string())?;
        assert_eq!(settle(&mut core, &tag, false), Some(Settled::Closed));
        assert!(!nudged(&core, &tag.record.number));
        let waiting = waiting_from_events(core.events_after(seq));
        let [item] = waiting.as_slice() else {
            return Err("not one waiting item".into());
        };
        assert_eq!(item.id, format!("{ITEM_PREFIX}{}", tag.record.number));
        let store = systems_from_journal(core.events_after(0)).map_err(|e| format!("{e:?}"))?;
        let web = store.get("web").ok_or("no web")?.system();
        assert!(web.package.elements[0].enabled);
        Ok(())
    }

    /// A stand-in claude that keeps each user message in the file `$0` and ends its turn.
    const STAND_IN: &str = r#"while read -r line; do case "$line" in *'"type":"user"'*)
        printf '%s\n' "$line" >> "$0"
        echo '{"type":"result","subtype":"success","is_error":false,"session_id":"s","result":"done"}'
    ;; esac; done"#;

    /// Waits until the host shows the end of a turn, or with `closed` the end of the session.
    fn shown(host: &Host, closed: bool) -> bool {
        let deadline = Instant::now() + Duration::from_secs(10);
        while Instant::now() < deadline {
            let wanted = |seen: &Seen| match seen {
                Seen::Line(Incoming::Result { .. }) => !closed,
                Seen::Closed(None) => closed,
                _ => false,
            };
            if host.drain().iter().any(|event| wanted(&event.seen)) {
                return true;
            }
            std::thread::sleep(Duration::from_millis(10));
        }
        false
    }

    #[test]
    fn a_missing_file_is_sent_back_to_the_session_and_the_second_turn_end_closes_it() -> R {
        let dir = TestDir::new("kapel-systemturn", "hosted")?;
        let mut core = Core::open(&dir.join("journal.jsonl"))?;
        let host = Host::new()?;
        let mut l = launching("sh")?;
        l.tag = requested(&mut core, &dir)?;
        let seen = dir.join("seen").to_string_lossy().into_owned();
        l.args = vec!["-c".into(), STAND_IN.into(), seen];
        let tag = l.tag.clone();
        host.launch(l)?;
        assert!(shown(&host, false));
        let first = turn_ended(&mut core, &host, &tag, false);
        assert!(matches!(first, Some(Settled::Nudge(_))), "{first:?}");
        assert!(shown(&host, false));
        let seen = std::fs::read_to_string(dir.join("seen"))?;
        assert!(seen.contains("Fix the file system.json"), "{seen}");
        assert_eq!(turn_ended(&mut core, &host, &tag, false), Some(Settled::Closed));
        assert!(shown(&host, true));
        Ok(())
    }
}
