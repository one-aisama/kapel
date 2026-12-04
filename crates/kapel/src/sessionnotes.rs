//! A note of a session's rule is journaled as an event of that session (R-006, R-015, R-093).

use std::collections::VecDeque;

use kapel_core::core::Core;
use kapel_core::failures::core_started;
use kapel_journal::{Event, Recorded};
use kapel_sessions::{Note, created_event};
use kapel_wire::inbox::{raise_question, record_withdrawal, waiting_from_events};
use kapel_word::reason::CallReason;
use kapel_word::{Inbox, Question, RuleClass};
use serde_json::json;

use crate::host::Host;
use crate::sessiontask::Tag;

/// The start of the id of an inbox item for a held request; the session number and a sequence number follow.
const REQUEST_ITEM: &str = "owner-request/";

/// Answers the question `request` of the session with a denial that says `why`. The host keeps the answer until that
/// question is the oldest open request; `withdraw_requests` delivers it, or journals that it is dropped because the
/// question is gone. The feed records `permission_answered` when the host reports it.
pub(crate) fn deny_question(host: &Host, session: &str, request: &str, why: String) {
    host.keep_answer(session, request, why);
}

/// Delivers the kept answers to questions; a dropped one is journaled (R-006).
fn deliver_answers(core: &mut Core, host: &Host, project: &str) {
    for (session, request, reason) in host.deliver_kept() {
        let event = Event {
            kind: "answer_not_delivered".into(),
            project: project.into(),
            data: Some(json!({"session": session, "request": request, "reason": reason})),
            ..core_started(false)
        };
        if let Err(error) = core.record(event) {
            eprintln!("kapel: an event is not recorded: {error}");
        }
    }
}

/// Raises the inbox item for a request held open for the owner; a question's item shows it (R-006, R-124).
fn appeal(core: &mut Core, host: &Host, tag: &Tag, project: &str, note: &Note) {
    let number = &tag.record.number;
    let security = note.data["class"] == "security";
    let text = if security {
        let tool = note.data["tool"].as_str().unwrap_or_default();
        format!("permission request of class \"security\": {tool}")
    } else if let Some(ask) = host.asks(number).first() {
        let line = ask.question.lines().next().unwrap_or_default();
        format!("center's question: {line}").chars().take(200).collect()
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

/// The inbox items of session `number` whose own request is answered, read from the journal. A session's held
/// requests, those its rule noted, are answered oldest first; a `permission_answered` right after a request
/// without such a note is the rule's own answer.
fn answered_items(events: &[Recorded], number: &str) -> Vec<String> {
    let own = format!("{REQUEST_ITEM}{number}/");
    let target = format!("session/{number}");
    let (mut raised, mut noted, mut ruled) = (None, None, false);
    let (mut open, mut over) = (VecDeque::new(), Vec::new());
    // Whether the event before is the owner's word to this session.
    let mut worded = false;
    for event in events.iter().map(Recorded::event) {
        let word = event.data.as_ref().filter(|_| event.kind == "owner_word");
        let after_word = std::mem::replace(&mut worded, word.is_some_and(|w| w["subject"]["target"] == *target));
        if event.kind == "inbox_item_added" {
            let id = event.data.as_ref().and_then(|data| data["id"].as_str());
            raised = id.filter(|id| id.starts_with(&own)).map(String::from).or(raised);
        }
        if event.who.session.as_deref() != Some(number) {
            continue;
        }
        match event.kind.as_str() {
            "owner_request" => noted = Some(raised.take()),
            "executor_question" => noted = Some(None),
            "permission_request" => {
                let held = noted.take();
                ruled = held.is_none();
                open.extend(held);
            }
            // The pages record an owner's reply a second time, right after the word; the host's record counts.
            "permission_answered" if !after_word => {
                let by_rule = std::mem::take(&mut ruled);
                if !by_rule {
                    over.extend(open.pop_front().flatten());
                }
            }
            _ => {}
        }
    }
    over
}

/// Delivers the kept answers, then withdraws the items whose request is answered and those of the sessions that
/// wait for no request any more, an ended session among them.
pub(crate) fn withdraw_requests(core: &mut Core, host: &Host, project: &str) {
    deliver_answers(core, host, project);
    let events = core.events_after(0);
    let waits = |id: &str| {
        let session = id.strip_prefix(REQUEST_ITEM).and_then(|rest| rest.rsplit_once('/'));
        session.is_none_or(|(number, _)| {
            host.talk(number).is_some_and(|talk| talk.ask.is_some())
                && !answered_items(events, number).iter().any(|over| over == id)
        })
    };
    let mut over = waiting_from_events(events);
    over.retain(|item| item.project == project && !waits(&item.id));
    for item in over {
        if let Err(error) = record_withdrawal(core, project, &item.id, "the request waits no more") {
            eprintln!("kapel: the inbox item {} is not withdrawn: {error}", item.id);
        }
    }
}

/// Records one note; a failed write is only printed, the fault stays set in the core.
pub(crate) fn journal(core: &mut Core, host: &Host, tag: &Tag, project: &str, note: Note) {
    if note.kind == "owner_request" {
        appeal(core, host, tag, project, &note);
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
    use crate::sessiontask::Seen;
    use crate::testdir::TestDir;
    use kapel_claude::Incoming;
    use kapel_model::Role;
    use kapel_sessions::{Asker, Class, Effect, OwnerReply, PermRule, SessionExtras, session_rule_with};
    use kapel_wire::session::record_permission_answered;
    use kapel_wire::word::record_word;
    use kapel_word::{OwnerWord, Subject, Verdict, WordKind};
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
        // The escape is a line break inside the question.
        let asked = r#"{"questions":[{"question":"Which colour?\u000aMore"}]}"#;
        for (case, tool, input, kind) in [
            (0, "Bash", "{}", "security_permission"),
            (1, "AskUserQuestion", "{}", "center_question"),
            (2, "AskUserQuestion", asked, "center_question"),
        ] {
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
            let mut core = Core::open(&dir.join(format!("{case}.jsonl")))?;
            feed.signals(&mut core);
            let mut launching = crate::sessiontask::tests::launching("sh")?;
            let script = ASKING.replace("Unknown", tool);
            launching.args = vec![
                "-c".into(),
                script.replace(r#""input":{}"#, &format!(r#""input":{input}"#)),
            ];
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
                let title = ["center's question", "center's question: Which colour?"][case - 1];
                assert_eq!(waiting[0].title, title);
                host.close("7");
            }
            assert!(until(&mut core, 0).is_empty());
        }
        Ok(())
    }

    /// Asks to use a tool and then asks a question; echoes each answer it gets.
    const BEHIND: &str = r#"while read -r line; do case "$line" in
        *'"type":"user"'*)
            echo '{"type":"control_request","request_id":"t1","request":{"subtype":"can_use_tool","tool_name":"Bash","input":{}}}'
            echo '{"type":"control_request","request_id":"q2","request":{"subtype":"can_use_tool","tool_name":"AskUserQuestion","input":{"questions":[{"question":"a?"}]}}}' ;;
        *'"type":"control_response"'*) printf '{"type":"echo","got":%s}\n' "$line" ;;
    esac; done"#;

    /// Polls the host until `count` of its events pass `wanted`; their lines as text.
    fn lines(host: &Host, count: usize, wanted: fn(&Incoming) -> bool) -> Vec<String> {
        let deadline = Instant::now() + Duration::from_secs(10);
        let mut found = Vec::new();
        while found.len() < count && Instant::now() < deadline {
            for event in host.drain() {
                if let Seen::Line(line) = event.seen
                    && wanted(&line)
                {
                    found.push(format!("{line:?}"));
                }
            }
            std::thread::sleep(Duration::from_millis(10));
        }
        found
    }

    #[test]
    fn an_answer_waits_behind_an_older_request_and_a_lost_one_is_journaled() -> Result<(), Box<dyn std::error::Error>> {
        let dir = TestDir::new("sessionnotes", "behind")?;
        let mut core = Core::open(&dir.join("journal.jsonl"))?;
        let host = Host::new()?;
        let mut launching = crate::sessiontask::tests::launching("sh")?;
        launching.args = vec!["-c".into(), BEHIND.into()];
        host.launch(launching)?;
        let asked = lines(&host, 2, |line| matches!(line, Incoming::CanUseTool { .. }));
        assert_eq!(asked.len(), 2);
        let start = core.events_after(0).last().map_or(0, |recorded| recorded.event().seq);
        deny_question(&host, "7", "q2", "take blue".into());
        withdraw_requests(&mut core, &host, "demo");
        assert!(core.events_after(start).is_empty());
        host.answer("7", OwnerReply::Allow)?;
        withdraw_requests(&mut core, &host, "demo");
        let echoed = lines(&host, 2, |line| matches!(line, Incoming::Other(_)));
        assert_eq!(echoed.len(), 2);
        assert!(
            echoed[1].contains("q2") && echoed[1].contains("take blue"),
            "{echoed:?}"
        );
        assert!(core.events_after(start).is_empty());
        deny_question(&host, "7", "q2", "too late".into());
        withdraw_requests(&mut core, &host, "demo");
        withdraw_requests(&mut core, &host, "demo");
        let events: Vec<_> = core
            .events_after(start)
            .iter()
            .map(|recorded| recorded.event())
            .collect();
        assert_eq!(events.len(), 1);
        assert_eq!(events[0].kind, "answer_not_delivered");
        let want = json!({"session": "7", "request": "q2", "reason": "its question is no longer open"});
        assert_eq!(events[0].data, Some(want));
        Ok(())
    }

    /// Asks one question on each user message, each under its own request id.
    const AGAIN: &str = r#"n=0; while read -r line; do case "$line" in *'"type":"user"'*) n=$((n+1))
        echo '{"type":"control_request","request_id":"q'$n'","request":{"subtype":"can_use_tool","tool_name":"AskUserQuestion","input":{"questions":[{"question":"a?"}]}}}'
    ;; esac; done"#;

    #[test]
    fn an_answer_to_a_gone_question_is_journaled_and_never_reaches_a_later_one()
    -> Result<(), Box<dyn std::error::Error>> {
        let dir = TestDir::new("sessionnotes", "bound")?;
        let mut core = Core::open(&dir.join("journal.jsonl"))?;
        let host = Host::new()?;
        let mut launching = crate::sessiontask::tests::launching("sh")?;
        launching.args = vec!["-c".into(), AGAIN.into()];
        host.launch(launching)?;
        let asks = |line: &Incoming| matches!(line, Incoming::CanUseTool { .. });
        assert_eq!(lines(&host, 1, asks).len(), 1);
        let start = core.events_after(0).last().map_or(0, |recorded| recorded.event().seq);
        // The center's answer to the first question comes after the owner's one and a second question.
        host.answer("7", OwnerReply::Text("red".into()))?;
        host.send("7", "again");
        assert_eq!(lines(&host, 1, asks).len(), 1);
        deny_question(&host, "7", "q1", "late".into());
        withdraw_requests(&mut core, &host, "demo");
        assert_eq!(host.asks("7").len(), 1);
        assert_eq!(core.events_after(start).len(), 1);
        // The answer to the second one is kept, but the owner is first and a third question follows.
        deny_question(&host, "7", "q2", "kept".into());
        host.answer("7", OwnerReply::Text("red".into()))?;
        host.send("7", "again");
        assert_eq!(lines(&host, 1, asks).len(), 1);
        withdraw_requests(&mut core, &host, "demo");
        assert_eq!(host.asks("7").len(), 1);
        let events: Vec<_> = core
            .events_after(start)
            .iter()
            .map(|recorded| recorded.event())
            .collect();
        assert_eq!(events.len(), 2);
        for (event, request) in events.into_iter().zip(["q1", "q2"]) {
            let want = json!({"session": "7", "request": request, "reason": "its question is no longer open"});
            assert_eq!(
                (event.kind.as_str(), event.data.as_ref()),
                ("answer_not_delivered", Some(&want))
            );
        }
        Ok(())
    }

    #[test]
    fn an_answered_request_gives_up_its_item_while_another_stays_open() -> Result<(), Box<dyn std::error::Error>> {
        let dir = TestDir::new("sessionnotes", "two")?;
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
        feed.signals(&mut core);
        let mut launching = crate::sessiontask::tests::launching("sh")?;
        launching.args = vec!["-c".into(), BEHIND.into()];
        launching.tag.record.role = Role::Center;
        let record = launching.tag.record.clone();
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
        let both = until(&mut core, 2);
        assert_eq!(both.len(), 2);
        host.answer("7", OwnerReply::Allow)?;
        // What the pages record for the owner's reply, beside the host's own record.
        let word = OwnerWord {
            kind: WordKind::PermissionAnswer,
            text: "Bash: allow".into(),
            subject: Subject {
                project: "demo".into(),
                target: "session/7".into(),
            },
            at_ms: 1,
            verdict: Some(Verdict::Yes),
            reason: None,
            plan_change: None,
        };
        record_word(&mut core, &word)?;
        record_permission_answered(&mut core, &record, "demo")?;
        assert_eq!(until(&mut core, 1), both[1..]);
        assert!(host.talk("7").is_some_and(|talk| talk.ask.is_some()));
        host.close("7");
        assert!(until(&mut core, 0).is_empty());
        Ok(())
    }
}
