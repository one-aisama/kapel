//! The owner's answer to a session permission notification (R-124, R-139).

use crate::live::Live;
use kapel_core::core::Core;
use kapel_core::pages::Refusal;
use kapel_link::{Done, Reply};
use kapel_sessions::openrequest::OwnerReply;
use kapel_sessions::{Group, Registry, sessions_by_state};

fn refused(text: impl Into<String>) -> Refusal {
    Refusal::Refused(text.into())
}

/// Answers the notification `session/<n>` as the owner; inbox items are refused for now.
pub fn answer(
    core: &mut Core,
    live: &mut dyn Live,
    notification: &str,
    reply: &Reply,
    now_ms: u64,
) -> Result<Done, Refusal> {
    match notification.split_once('/') {
        Some(("session", number)) => answer_session(core, live, number, reply, now_ms),
        _ => Err(refused(format!("no notification {notification}"))),
    }
}

fn answer_session(
    core: &mut Core,
    live: &mut dyn Live,
    number: &str,
    reply: &Reply,
    now_ms: u64,
) -> Result<Done, Refusal> {
    let events = core.events_after(0);
    let registry = Registry::from_events(events);
    let overview = sessions_by_state(&registry, events, &[], now_ms);
    let asking = overview.groups.iter().filter(|(group, _)| *group == Group::NeedsOwner);
    let entry = registry
        .get(number)
        .filter(|_| asking.flat_map(|(_, rows)| rows).any(|r| r.number == number));
    let entry = entry.ok_or_else(|| refused(format!("session {number} does not wait for the owner")))?;
    let (record, project) = (entry.record.clone(), entry.project.clone());
    let owner_reply = match reply {
        Reply::Allow => OwnerReply::Allow,
        Reply::Deny { reason } => OwnerReply::Deny(reason.clone()),
        Reply::Text { text } => OwnerReply::Text(text.clone()),
        Reply::Answers { answers } => OwnerReply::Answers(answers.clone()),
        _ => return Err(refused("this reply does not fit a session request")),
    };
    live.answer(number, &owner_reply)?;
    let recorded = kapel_wire::session::record_permission_answered(core, &record, &project)
        .map_err(|e| Refusal::Unavailable(e.to_string()))?;
    Ok(Done {
        seq: Some(recorded.event().seq),
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::notices::notifications;
    use serde_json::{Value, json};

    struct TestDir(std::path::PathBuf);

    impl Drop for TestDir {
        fn drop(&mut self) {
            drop(std::fs::remove_dir_all(&self.0));
        }
    }

    #[derive(Default)]
    struct Host {
        fail: bool,
        got: Vec<(String, OwnerReply)>,
    }

    impl Live for Host {
        fn answer(&mut self, session: &str, reply: &OwnerReply) -> Result<(), Refusal> {
            if self.fail {
                return Err(refused("gone"));
            }
            self.got.push((session.into(), reply.clone()));
            Ok(())
        }
    }

    type R = Result<(), Box<dyn std::error::Error>>;

    fn put(core: &mut Core, session: Option<&str>, kind: &str, extra: Value) -> R {
        let mut data = json!({
            "number": session, "device": "d", "folder": "f", "role": "executor", "model": "m",
            "effort": "low", "permissions": "default", "variant": "executor",
            "system": {"name": "web", "package_version": "1"}, "started_by": null,
        });
        if let (Some(data), Some(extra)) = (data.as_object_mut(), extra.as_object()) {
            data.extend(extra.clone());
        }
        let who = json!({"role": "executor", "session": session});
        let event = json!({"seq": 0, "kind": kind, "project": "p", "who": who, "data": data});
        Ok(core.record(serde_json::from_value(event)?).map(drop)?)
    }

    #[test]
    fn session_request_is_answered_and_inbox_refused() -> R {
        let dir = TestDir(std::env::temp_dir().join(format!("kapel-pages-answer-{}", std::process::id())));
        std::fs::create_dir_all(&dir.0)?;
        let mut core = Core::open(&dir.0.join("j.jsonl"))?;
        let mut host = Host::default();
        assert!(answer(&mut core, &mut host, "inbox/i1", &Reply::Allow, 5).is_err());
        let own = json!({"role": "executor"});
        put(&mut core, Some("1"), "session_created", own.clone())?;
        put(&mut core, Some("1"), "session_init", own)?;
        put(&mut core, Some("1"), "permission_request", json!({"tool": "Bash"}))?;
        let before = core.events_after(0).len();
        host.fail = true;
        assert!(answer(&mut core, &mut host, "session/1", &Reply::Allow, 7).is_err());
        assert_eq!(core.events_after(0).len(), before);
        host.fail = false;
        let done = answer(&mut core, &mut host, "session/1", &Reply::Allow, 7).map_err(|e| format!("{e:?}"))?;
        assert_eq!(host.got, [("1".to_string(), OwnerReply::Allow)]);
        assert_eq!(done.seq, core.events_after(0).last().map(|r| r.event().seq));
        assert_eq!(core.events_after(0).len(), before + 1);
        Ok(())
    }
}
