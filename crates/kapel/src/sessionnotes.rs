//! A note of a session's rule is journaled as an event of that session (R-006, R-015, R-093).

use kapel_core::core::Core;
use kapel_sessions::{Note, OwnerReply, created_event};
use kapel_wire::inbox::{raise_question, record_withdrawal, waiting_from_events};
use kapel_word::reason::CallReason;
use kapel_word::{Inbox, Question, RuleClass};

use crate::host::Host;
use crate::sessiontask::Tag;

/// The start of the id of an inbox item for a held request; the session number and a sequence number follow.
const REQUEST_ITEM: &str = "owner-request/";

/// Answers the question the session waits on with a denial that says `why`. A session that has ended, or whose oldest
/// open request is no question, is left alone. The feed records `permission_answered` when the host reports it.
pub(crate) fn deny_question(host: &Host, session: &str, why: String) {
    if host.asks(session).is_empty() {
        return;
    }
    if let Err(error) = host.answer(session, OwnerReply::Deny(why)) {
        eprintln!("kapel: the question of session {session} is not answered: {error}");
    }
}

/// Raises the inbox item for a request held open for the owner (R-006).
fn appeal(core: &mut Core, tag: &Tag, project: &str, note: &Note) {
    let number = &tag.record.number;
    let security = note.data["class"] == "security";
    let text = if security {
        let tool = note.data["tool"].as_str().unwrap_or_default();
        format!("permission request of class \"security\": {tool}")
    } else {
        "center's question".into()
    };
    let question = Question {
        asker: tag.record.role,
        session: number.clone(),
        project: project.into(),
        text,
        class: security.then_some(RuleClass::Security),
        ask_rule: security,
        // The question names no occasion of R-018; the route only asks that there is one.
        call: (!security).then_some(CallReason::ProductView),
    };
    let raised = core.next_seq().map_err(|error| error.to_string()).and_then(|seq| {
        let id = format!("{REQUEST_ITEM}{number}/{seq}");
        raise_question(core, &mut Inbox::default(), &question, &id).map_err(|error| format!("{error:?}"))
    });
    if let Err(error) = raised {
        eprintln!("kapel: the request of session {number} is not in the inbox: {error}");
    }
}

/// Withdraws the items of the sessions that wait for no request any more: it is answered, or the session has ended.
pub(crate) fn withdraw_requests(core: &mut Core, host: &Host, project: &str) {
    let waits = |id: &str| {
        let session = id.strip_prefix(REQUEST_ITEM).and_then(|rest| rest.rsplit_once('/'));
        session.is_none_or(|(number, _)| host.talk(number).is_some_and(|talk| talk.ask.is_some()))
    };
    let mut over = waiting_from_events(core.events_after(0));
    over.retain(|item| item.project == project && !waits(&item.id));
    for item in over {
        if let Err(error) = record_withdrawal(core, project, &item.id, "the session waits for no request") {
            eprintln!("kapel: the inbox item {} is not withdrawn: {error}", item.id);
        }
    }
}

/// Records one note; a failed write is only printed, the fault stays set in the core.
pub(crate) fn journal(core: &mut Core, tag: &Tag, project: &str, note: Note) {
    if note.kind == "owner_request" {
        appeal(core, tag, project, &note);
    }
    let mut new = created_event(&tag.record, project);
    new.kind = note.kind;
    new.data = note.data;
    if let Some(data) = new.data.as_object_mut() {
        data.insert("session".into(), tag.record.number.clone().into());
    }
    let mut event = new.into_event(0);
    event.unit = (!tag.unit.is_empty()).then(|| tag.unit.clone());
    if let Err(error) = core.record(event) {
        eprintln!("kapel: an event is not recorded: {error}");
    }
}

#[cfg(all(test, unix))]
mod tests {
    use super::*;
    use crate::drive::Feed;
    use crate::feed::{FeedParts, LocalFeed};
    use crate::host::Host;
    use crate::testdir::TestDir;
    use kapel_model::Role;
    use kapel_sessions::{Asker, Class, Effect, PermRule, SessionExtras, session_rule_with};
    use serde_json::json;
    use std::sync::Arc;
    use std::time::{Duration, Instant};

    const ASKING: &str = r#"while read -r line; do case "$line" in *'"type":"user"'*)
        echo '{"type":"control_request","request_id":"r1","request":{"subtype":"can_use_tool","tool_name":"Unknown","input":{}}}'
        echo '{"type":"result","subtype":"success","is_error":false,"session_id":"s","result":"done"}'
    ;; esac; done"#;

    const PROJECT: &str = r#"
        name = "demo"
        plan = "plan.toml"
        requirements = "requirements.md"
        main_branch = "main"
        units_folder = "units"
        required_systems = ["linux"]
        env_version = "1"
        roles.executor = { model = "model-a", effort = "medium" }
        roles.reviewer = { model = "model-b", effort = "high" }
    "#;

    #[test]
    fn a_request_under_no_rule_reaches_the_journal() -> Result<(), Box<dyn std::error::Error>> {
        let dir = TestDir::new("sessionnotes", "norule")?;
        let host = Arc::new(Host::new()?);
        let mut feed = LocalFeed::new(FeedParts {
            repo: dir.to_path_buf(),
            units: dir.join("units"),
            project: kapel_project::localproject::parse_project(PROJECT)?,
            plan: kapel_plan::parse_plan("wave = 1").map_err(|error| format!("{error:?}"))?,
            host: host.clone(),
            limiter: toml::from_str("")?,
            assumed: None,
        });
        let mut core = Core::open(&dir.join("journal.jsonl"))?;
        // The first call recovers a restart: it comes before any session of this run exists.
        feed.signals(&mut core);
        let mut launching = crate::sessiontask::tests::launching("sh")?;
        launching.args = vec!["-c".into(), ASKING.into()];
        // A center with no desk: the end of its turn starts no second turn.
        launching.tag.record.role = Role::Center;
        let extras = SessionExtras::default();
        launching.notes = extras.notes.clone();
        launching.rule = session_rule_with(Vec::new(), Asker::Center, None, crate::localos::local_os(), extras);
        host.launch(launching)?;
        let ended = |core: &Core| core.events_after(0).iter().any(|r| r.event().kind == "session_result");
        let deadline = Instant::now() + Duration::from_secs(10);
        while !ended(&core) && Instant::now() < deadline {
            feed.signals(&mut core);
            std::thread::sleep(Duration::from_millis(10));
        }
        assert!(ended(&core));
        let events = core.events_after(0).iter().map(|recorded| recorded.event());
        let noted: Vec<_> = events.filter(|event| event.kind == "permission_no_rule").collect();
        assert_eq!(noted.len(), 1);
        assert_eq!(noted[0].who.role, Role::Center);
        assert_eq!(noted[0].who.session.as_deref(), Some("7"));
        assert_eq!(noted[0].unit.as_deref(), Some("U-001"));
        assert_eq!(noted[0].device.as_deref(), Some("device-a"));
        assert_eq!(noted[0].data, Some(json!({"tool": "Unknown", "session": "7"})));
        Ok(())
    }

    #[test]
    fn a_held_request_waits_for_the_owner_until_answered_or_ended() -> Result<(), Box<dyn std::error::Error>> {
        let dir = TestDir::new("sessionnotes", "owner")?;
        for (tool, kind) in [("Bash", "security_permission"), ("AskUserQuestion", "center_question")] {
            let host = Arc::new(Host::new()?);
            let mut feed = LocalFeed::new(FeedParts {
                repo: dir.to_path_buf(),
                units: dir.join("units"),
                project: kapel_project::localproject::parse_project(PROJECT)?,
                plan: kapel_plan::parse_plan("wave = 1").map_err(|error| format!("{error:?}"))?,
                host: host.clone(),
                limiter: toml::from_str("")?,
                assumed: None,
            });
            let mut core = Core::open(&dir.join(format!("{kind}.jsonl")))?;
            feed.signals(&mut core);
            let mut launching = crate::sessiontask::tests::launching("sh")?;
            launching.args = vec!["-c".into(), ASKING.replace("Unknown", tool)];
            // A center with no desk: the end of its turn starts no second turn.
            launching.tag.record.role = Role::Center;
            let security = PermRule {
                tool: "Bash".into(),
                effect: Effect::Ask,
                class: Some(Class::Security),
            };
            let extras = SessionExtras::default();
            launching.notes = extras.notes.clone();
            launching.rule = session_rule_with(vec![security], Asker::Center, None, crate::localos::local_os(), extras);
            host.launch(launching)?;
            let mut until = |core: &mut Core, count: usize| {
                let deadline = Instant::now() + Duration::from_secs(10);
                while waiting_from_events(core.events_after(0)).len() != count && Instant::now() < deadline {
                    feed.signals(core);
                    std::thread::sleep(Duration::from_millis(10));
                }
                feed.signals(core);
                waiting_from_events(core.events_after(0))
            };
            let waiting = until(&mut core, 1);
            assert_eq!(waiting.len(), 1);
            assert_eq!((waiting[0].kind.as_str(), waiting[0].project.as_str()), (kind, "demo"));
            assert!(waiting[0].id.starts_with("owner-request/7/"));
            let mut events = core.events_after(0).iter().map(|recorded| recorded.event());
            let appeal = events.find(|event| event.kind == "inbox_item_added");
            assert_eq!(appeal.map(|event| event.who.role), Some(Role::Program));
            if kind == "security_permission" {
                assert!(waiting[0].title.starts_with("permission request of class \"security\""));
                host.answer("7", OwnerReply::Allow)?;
            } else {
                assert_eq!(waiting[0].title, "center's question");
                host.close("7");
            }
            assert!(until(&mut core, 0).is_empty());
        }
        Ok(())
    }
}
