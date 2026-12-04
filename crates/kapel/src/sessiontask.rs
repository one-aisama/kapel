//! The start of one hosted session: what it is started with and what it shows (R-005, R-010).

use crate::transcript::Transcripts;
use kapel_claude::Incoming;
use kapel_claude::outgoing::HookSpec;
use kapel_claude::session::{Answer, Rule, Session, SessionError};
use kapel_link::{Ask, ConversationEntry, OpenAsk};
use kapel_sessions::{
    DeviceCaps, Note, Notes, OpenRequests, OwnerReply, QUESTION_TOOL, RejectReason, SessionRecord, StartCheck,
    answer_open, check_start,
};
use std::collections::{HashMap, HashSet};
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, PoisonError, mpsc};
use tokio::sync::mpsc::UnboundedReceiver;

/// Which session an event belongs to: its record and its unit.
#[derive(Debug, Clone)]
pub struct Tag {
    pub record: SessionRecord,
    pub unit: String,
}

/// What the init line of a session has to show (R-008).
#[derive(Debug, Clone)]
pub struct Pin {
    /// None pins no version: only the capabilities are checked.
    pub version: Option<String>,
    pub required: Vec<String>,
}

impl Pin {
    /// Why `line` rejects the session of `record`; only an init line can.
    fn rejects(&self, record: &SessionRecord, line: &Incoming) -> Option<RejectReason> {
        let Incoming::Init {
            version, capabilities, ..
        } = line
        else {
            return None;
        };
        let caps = DeviceCaps {
            device: record.device.clone(),
            pinned_version: self.version.as_ref().unwrap_or(version).clone(),
            required: self.required.clone(),
        };
        match check_start(&caps, version, capabilities) {
            StartCheck::Ok => None,
            StartCheck::Rejected { reason } => Some(reason),
        }
    }
}

/// Everything needed to start one session and give it its first prompt.
pub struct Launching {
    pub tag: Tag,
    pub program: String,
    pub args: Vec<String>,
    pub hooks: Vec<HookSpec>,
    pub rule: Rule,
    pub prompt: String,
    pub pin: Option<Pin>,
    /// What the rule wants journaled; the session task drains it.
    pub notes: Notes,
}

/// What a session showed: a stream line, or its end with the error text, if any.
pub enum Seen {
    Line(Incoming),
    /// A permission request was answered: by the session's rule the one just shown, or by the
    /// owner the oldest open one.
    Answered,
    /// The init line just shown fails the pin; the session ends.
    Rejected(RejectReason),
    /// The session's rule panicked; the request was denied (R-096, R-117).
    GuardCrashed(String),
    /// The session's rule denied the request of the line just shown, for this reason (R-105).
    Denied(String),
    /// The session's rule noted this for the journal (R-006, R-015).
    Note(Note),
    Closed(Option<String>),
}

/// One event of one session.
pub struct HostEvent {
    pub tag: Tag,
    pub seen: Seen,
}

/// Where the start of a session is answered.
pub type Reply = mpsc::Sender<Result<(), String>>;

/// A command to one session task.
pub enum Command {
    Send(String),
    /// The owner's reply to the oldest open request; the `Reply` gets the outcome.
    Answer(OwnerReply, Reply),
    Close,
}

/// Starts the process of a session and sends it the first prompt.
pub(crate) async fn start(l: Launching) -> Result<Session, String> {
    let started = Session::start(&l.program, &l.args, &l.hooks, &[], l.rule).await;
    let mut session = started.map_err(|e| e.to_string())?;
    session.send_user_message(&l.prompt).await.map_err(|e| e.to_string())?;
    Ok(session)
}

/// `rule`, with `answered` telling whether it answered the last request it was asked about.
/// A denial of the rule is reported on `reports`. A rule that panics denies the request and
/// reports its crash there instead.
fn watched(mut rule: Rule, answered: Arc<AtomicBool>, reports: mpsc::Sender<Seen>) -> Rule {
    Box::new(move |request| {
        let ruled = catch_unwind(AssertUnwindSafe(|| rule(request)));
        if let Ok(Some(Answer::Deny(reason) | Answer::HookDeny(reason))) = &ruled {
            drop(reports.send(Seen::Denied(reason.clone())));
        }
        let answer = ruled.unwrap_or_else(|panic| {
            let why = panic.downcast_ref::<&str>().map(|s| s.to_string());
            let why = why.or_else(|| panic.downcast_ref::<String>().cloned());
            let why = why.unwrap_or_else(|| "the guard panicked".into());
            drop(reports.send(Seen::GuardCrashed(why)));
            let reason = "the write guard crashed".to_string();
            Some(match request {
                Incoming::HookCallback { .. } => Answer::HookDeny(reason),
                _ => Answer::Deny(reason),
            })
        });
        answered.store(answer.is_some(), Ordering::Relaxed);
        answer
    })
}

/// What the host shows of its sessions, by session number; clones share it.
#[derive(Clone, Default)]
pub(crate) struct Asked {
    /// The questions of each live session's oldest open request (R-124, R-139). A session whose
    /// oldest open request is no question, or that has none, has no entry.
    pub(crate) questions: Arc<Mutex<HashMap<String, Vec<Ask>>>>,
    /// The conversations (R-125).
    pub(crate) transcripts: Transcripts,
    /// The started sessions that have no unit.
    pub(crate) unitless: Arc<Mutex<HashSet<String>>>,
}

/// The questions of `request`; none if it is not a question.
fn questions(request: Option<&Incoming>) -> Vec<Ask> {
    let Some(Incoming::CanUseTool { tool_name, input, .. }) = request else {
        return Vec::new();
    };
    if tool_name != QUESTION_TOOL {
        return Vec::new();
    }
    let all = input["questions"].as_array().into_iter().flatten();
    all.filter_map(|question| {
        let options = question["options"].as_array().into_iter().flatten();
        Some(Ask {
            question: question["question"].as_str()?.to_string(),
            options: options.filter_map(|o| o["label"].as_str().map(String::from)).collect(),
            multi: question["multiSelect"] == true,
        })
    })
    .collect()
}

/// What the conversation of session `number` shows of `request`, with its `questions`.
fn open_ask(number: &str, request: Option<&Incoming>, questions: Vec<Ask>) -> Option<OpenAsk> {
    let Some(Incoming::CanUseTool { tool_name, input, .. }) = request else {
        return None;
    };
    let keys = ["command", "file_path", "path", "pattern", "url", "description"];
    let mut texts = keys.iter().filter_map(|key| input[*key].as_str().map(str::trim));
    let text = texts.find(|text| !text.is_empty()).unwrap_or_default();
    let first = text.lines().next().unwrap_or_default();
    Some(OpenAsk {
        notification: format!("session/{number}"),
        tool: tool_name.clone(),
        line: first.chars().take(120).collect(),
        questions,
    })
}

/// Brings what `asked` shows of session `number` up to date with its open requests.
fn publish(asked: &Asked, number: &str, open: &OpenRequests) {
    let request = open.oldest(number);
    let now = questions(request);
    asked
        .transcripts
        .set_ask(number, open_ask(number, request, now.clone()));
    // The map stays usable whatever a panicking holder of the lock did.
    let mut asked = asked.questions.lock().unwrap_or_else(PoisonError::into_inner);
    if now.is_empty() {
        asked.remove(number);
    } else {
        asked.insert(number.to_string(), now);
    }
}

/// The life of one session: from its start to its Closed event.
pub(crate) async fn run(
    mut l: Launching,
    reply: Reply,
    mut commands: UnboundedReceiver<Command>,
    seen: mpsc::Sender<HostEvent>,
    asked: Asked,
) {
    let (tag, pin, notes) = (l.tag.clone(), l.pin.clone(), l.notes.clone());
    let answered = Arc::new(AtomicBool::new(false));
    let (reports, reported) = mpsc::channel();
    l.rule = watched(l.rule, answered.clone(), reports);
    let mut open = OpenRequests::default();
    let prompt = l.prompt.clone();
    let mut session = match start(l).await {
        Ok(session) => session,
        Err(e) => return drop(reply.send(Err(e))),
    };
    let number = tag.record.number.as_str();
    let talk = &asked.transcripts;
    {
        let mut unitless = asked.unitless.lock().unwrap_or_else(PoisonError::into_inner);
        if tag.unit.is_empty() {
            unitless.insert(number.to_string());
        } else {
            unitless.remove(number);
        }
    }
    talk.begin(number, tag.record.resumes.as_deref());
    let first = if tag.unit.is_empty() && number.starts_with("owner-") {
        ConversationEntry::Owner { text: prompt }
    } else {
        ConversationEntry::Note { text: prompt }
    };
    talk.push(number, first);
    talk.set_busy(number);
    // Before the reply: the conversation is there when the caller goes on.
    drop(reply.send(Ok(())));
    let emit = |what| {
        let tag = tag.clone();
        drop(seen.send(HostEvent { tag, seen: what }));
    };
    let drain = || notes.take().into_iter().for_each(|note| emit(Seen::Note(note)));
    let error = loop {
        // A command cancels `next()`. `Send` is only sent between turns (after a result line),
        // when `next()` is not in the middle of answering a request. `Answer` comes within a turn,
        // while the session waits for it: `next()` then waits for the next line in a channel
        // receive, and cancelling that loses no line. `next()` also suspends while it writes a
        // rule's answer to another request; that is one short line into a pipe the harness reads.
        tokio::select! {
            command = commands.recv() => match command {
                Some(Command::Send(text)) => {
                    if let Err(e) = session.send_user_message(&text).await {
                        break Some(e.to_string());
                    }
                    talk.push(number, ConversationEntry::Note { text });
                    talk.set_busy(number);
                }
                Some(Command::Answer(owner, reply)) => {
                    let outcome = answer_open(&mut open, &tag.record.number, &owner, &mut session).await;
                    if outcome.is_ok() {
                        // Before the reply: both are there when the caller goes on.
                        publish(&asked, &tag.record.number, &open);
                        emit(Seen::Answered);
                    }
                    drop(reply.send(outcome.map_err(|e| e.to_string())));
                }
                Some(Command::Close) | None => break None,
            },
            line = session.next() => match line {
                Some(Ok(line)) => {
                    let rejected = pin.as_ref().and_then(|pin| pin.rejects(&tag.record, &line));
                    // `next()` asks the rule about a permission request just before it returns it.
                    let asking = matches!(line, Incoming::CanUseTool { .. });
                    let ruled = asking && answered.load(Ordering::Relaxed);
                    if asking && !ruled {
                        open.hold(&tag.record.number, &line);
                        publish(&asked, &tag.record.number, &open);
                    }
                    // `next()` has run the rule: its notes go out before the line is acted on.
                    drain();
                    talk.line(number, &line);
                    emit(Seen::Line(line));
                    if ruled {
                        emit(Seen::Answered);
                    }
                    if let Some(reason) = rejected {
                        emit(Seen::Rejected(reason));
                        break None;
                    }
                }
                Some(Err(SessionError::Parse(_))) => {}
                Some(Err(e)) => break Some(e.to_string()),
                None => break None,
            },
        }
        for what in reported.try_iter() {
            emit(what);
        }
    };
    open.forget(&tag.record.number);
    publish(&asked, &tag.record.number, &open);
    // A rule may have run in a `next()` that gave no line.
    drain();
    // The process may have exited already; there is nothing to do about a failed kill.
    drop(session.close().await);
    talk.end(number);
    emit(Seen::Closed(error));
}

#[cfg(all(test, unix))]
pub(crate) mod tests {
    use super::*;
    use kapel_sessions::{Effort, NewSession, Permissions, SystemRef};
    use std::thread::JoinHandle;
    use std::time::Duration;
    use tokio::sync::mpsc::{UnboundedSender, unbounded_channel};

    /// The upper limit of a wait for a session event; generous for a loaded machine.
    const LIMIT: Duration = Duration::from_secs(120);

    const STAND_IN: &str = r#"while read -r line; do case "$line" in *'"type":"user"'*)
        echo '{"type":"system","subtype":"init","session_id":"s","model":"m","claude_code_version":"2.0","capabilities":["a"]}'
        echo '{"type":"result","subtype":"success","is_error":false,"session_id":"s","result":"done"}'
    ;; esac; done"#;

    pub(crate) fn launching(program: &str) -> Result<Launching, kapel_sessions::SessionError> {
        let new = NewSession {
            device: "device-a".into(),
            folder: "folder".into(),
            role: kapel_model::Role::Executor,
            model: "m".into(),
            effort: Effort::Low,
            permissions: Permissions::Default,
            started_by: None,
        };
        let system = SystemRef {
            name: "system".into(),
            package_version: "1".into(),
        };
        Ok(Launching {
            tag: Tag {
                record: SessionRecord::new(new, system, "7".into())?,
                unit: "U-001".into(),
            },
            program: program.into(),
            args: vec!["-c".into(), STAND_IN.into()],
            hooks: Vec::new(),
            rule: Box::new(|_| None),
            prompt: "go".into(),
            pin: None,
            notes: Notes::default(),
        })
    }

    fn runtime() -> std::io::Result<tokio::runtime::Runtime> {
        tokio::runtime::Builder::new_current_thread().enable_all().build()
    }

    #[test]
    fn a_started_session_gets_the_prompt_and_answers() -> Result<(), Box<dyn std::error::Error>> {
        let l = launching("sh")?;
        runtime()?.block_on(async {
            let mut session = start(l).await?;
            assert!(matches!(session.next().await, Some(Ok(Incoming::Init { .. }))));
            let result = session.next().await;
            assert!(matches!(result, Some(Ok(Incoming::Result { text, .. })) if text == "done"));
            session.close().await?;
            Ok(())
        })
    }

    #[test]
    fn a_missing_program_does_not_start() -> Result<(), Box<dyn std::error::Error>> {
        let l = launching("no-such-program")?;
        assert!(runtime()?.block_on(start(l)).is_err());
        Ok(())
    }

    struct Hosted {
        reply: mpsc::Receiver<Result<(), String>>,
        commands: UnboundedSender<Command>,
        events: mpsc::Receiver<HostEvent>,
        task: JoinHandle<()>,
    }

    /// Runs the session task on its own current-thread runtime, so the test may block.
    fn hosted(l: Launching) -> std::io::Result<Hosted> {
        let runtime = runtime()?;
        let (answer, reply) = mpsc::channel();
        let (commands, received) = unbounded_channel();
        let (seen, events) = mpsc::channel();
        let task = std::thread::spawn(move || runtime.block_on(run(l, answer, received, seen, Asked::default())));
        Ok(Hosted {
            reply,
            commands,
            events,
            task,
        })
    }

    fn next(session: &Hosted) -> Result<Seen, mpsc::RecvTimeoutError> {
        let event = session.events.recv_timeout(LIMIT)?;
        assert_eq!(event.tag.record.number, "7");
        Ok(event.seen)
    }

    fn done(seen: &Seen) -> bool {
        matches!(seen, Seen::Line(Incoming::Result { text, .. }) if text == "done")
    }

    #[test]
    fn a_session_task_starts_takes_commands_and_closes() -> Result<(), Box<dyn std::error::Error>> {
        let session = hosted(launching("sh")?)?;
        session.reply.recv_timeout(LIMIT)??;
        assert!(matches!(next(&session)?, Seen::Line(Incoming::Init { .. })));
        assert!(done(&next(&session)?));
        session.commands.send(Command::Send("again".into()))?;
        assert!(matches!(next(&session)?, Seen::Line(Incoming::Init { .. })));
        assert!(done(&next(&session)?));
        session.commands.send(Command::Close)?;
        assert!(matches!(next(&session)?, Seen::Closed(None)));
        assert!(session.task.join().is_ok());
        Ok(())
    }

    fn pin(version: Option<&str>, required: &str) -> Option<Pin> {
        Some(Pin {
            version: version.map(String::from),
            required: vec![required.into()],
        })
    }

    #[test]
    fn an_init_that_fails_the_pin_ends_the_session_and_a_matching_one_passes() -> Result<(), Box<dyn std::error::Error>>
    {
        let mismatch = RejectReason::VersionMismatch {
            pinned: "9.9".into(),
            seen: "2.0".into(),
            missing: Vec::new(),
        };
        let lacking = RejectReason::MissingCapabilities(vec!["b".into()]);
        for (pin, reason) in [(pin(Some("9.9"), "a"), mismatch), (pin(None, "b"), lacking)] {
            let mut l = launching("sh")?;
            l.pin = pin;
            let session = hosted(l)?;
            assert!(matches!(next(&session)?, Seen::Line(Incoming::Init { .. })));
            assert!(matches!(next(&session)?, Seen::Rejected(got) if got == reason));
            // The task ends with no command: a result line read before the kill is not shown.
            assert!(matches!(next(&session)?, Seen::Closed(None)));
            assert!(session.task.join().is_ok());
        }
        for pin in [pin(Some("2.0"), "a"), pin(None, "a")] {
            let mut l = launching("sh")?;
            l.pin = pin;
            let session = hosted(l)?;
            assert!(matches!(next(&session)?, Seen::Line(Incoming::Init { .. })));
            assert!(done(&next(&session)?));
        }
        Ok(())
    }

    #[test]
    fn a_panicking_rule_denies_the_request_and_reports_the_crash() {
        let (reports, reported) = mpsc::channel();
        let mut rule = watched(
            Box::new(|_| panic!("broken")),
            Arc::new(AtomicBool::new(false)),
            reports,
        );
        let hook = Incoming::HookCallback {
            request_id: "r".into(),
            callback_id: "c".into(),
            input: serde_json::Value::Null,
        };
        let tool = Incoming::CanUseTool {
            request_id: "r".into(),
            tool_name: "Write".into(),
            input: serde_json::Value::Null,
        };
        assert!(matches!(rule(&hook), Some(Answer::HookDeny(_))));
        assert!(matches!(rule(&tool), Some(Answer::Deny(_))));
        let seen: Vec<Seen> = reported.try_iter().collect();
        assert!(
            matches!(seen.as_slice(), [Seen::GuardCrashed(a), Seen::GuardCrashed(b)] if a == "broken" && b == "broken")
        );
    }

    #[test]
    fn a_missing_program_is_an_error_reply_and_no_event() -> Result<(), Box<dyn std::error::Error>> {
        let session = hosted(launching("no-such-program")?)?;
        assert!(session.reply.recv_timeout(LIMIT)?.is_err());
        let event = session.events.recv_timeout(LIMIT);
        assert!(matches!(event, Err(mpsc::RecvTimeoutError::Disconnected)));
        Ok(())
    }
}
