//! The start of one hosted session: what it is started with and what it shows (R-005, R-010).

use kapel_claude::Incoming;
use kapel_claude::outgoing::HookSpec;
use kapel_claude::session::{Rule, Session, SessionError};
use kapel_sessions::SessionRecord;
use std::sync::mpsc;
use tokio::sync::mpsc::UnboundedReceiver;

/// Which session an event belongs to: its record and its unit.
#[derive(Debug, Clone)]
pub struct Tag {
    pub record: SessionRecord,
    pub unit: String,
}

/// Everything needed to start one session and give it its first prompt.
pub struct Launching {
    pub tag: Tag,
    pub program: String,
    pub args: Vec<String>,
    pub hooks: Vec<HookSpec>,
    pub rule: Rule,
    pub prompt: String,
}

/// What a session showed: a stream line, or its end with the error text, if any.
pub enum Seen {
    Line(Incoming),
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
    Close,
}

/// Starts the process of a session and sends it the first prompt.
pub(crate) async fn start(l: Launching) -> Result<Session, String> {
    let started = Session::start(&l.program, &l.args, &l.hooks, &[], l.rule).await;
    let mut session = started.map_err(|e| e.to_string())?;
    session.send_user_message(&l.prompt).await.map_err(|e| e.to_string())?;
    Ok(session)
}

/// The life of one session: from its start to its Closed event.
#[allow(dead_code, reason = "the host thread, a later unit, spawns it")]
pub(crate) async fn run(
    l: Launching,
    reply: Reply,
    mut commands: UnboundedReceiver<Command>,
    seen: mpsc::Sender<HostEvent>,
) {
    let tag = l.tag.clone();
    let mut session = match start(l).await {
        Ok(session) => session,
        Err(e) => return drop(reply.send(Err(e))),
    };
    drop(reply.send(Ok(())));
    let emit = |what| {
        let tag = tag.clone();
        drop(seen.send(HostEvent { tag, seen: what }));
    };
    let error = loop {
        // A command cancels `next()`, so it is only sent between turns (after a result line),
        // when `next()` is not in the middle of answering a request.
        tokio::select! {
            command = commands.recv() => match command {
                Some(Command::Send(text)) => {
                    if let Err(e) = session.send_user_message(&text).await {
                        break Some(e.to_string());
                    }
                }
                Some(Command::Close) | None => break None,
            },
            line = session.next() => match line {
                Some(Ok(line)) => emit(Seen::Line(line)),
                Some(Err(SessionError::Parse(_))) => {}
                Some(Err(e)) => break Some(e.to_string()),
                None => break None,
            },
        }
    };
    // The process may have exited already; there is nothing to do about a failed kill.
    drop(session.close().await);
    emit(Seen::Closed(error));
}

#[cfg(all(test, unix))]
pub(crate) mod tests {
    use super::*;
    use kapel_sessions::{Effort, NewSession, Permissions, SystemRef};
    use std::thread::JoinHandle;
    use std::time::Duration;
    use tokio::sync::mpsc::{UnboundedSender, unbounded_channel};

    const LIMIT: Duration = Duration::from_secs(10);

    const STAND_IN: &str = r#"while read -r line; do case "$line" in *'"type":"user"'*)
        echo '{"type":"system","subtype":"init","session_id":"s","model":"m","capabilities":[]}'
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
        let task = std::thread::spawn(move || runtime.block_on(run(l, answer, received, seen)));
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

    #[test]
    fn a_missing_program_is_an_error_reply_and_no_event() -> Result<(), Box<dyn std::error::Error>> {
        let session = hosted(launching("no-such-program")?)?;
        assert!(session.reply.recv_timeout(LIMIT)?.is_err());
        let event = session.events.recv_timeout(LIMIT);
        assert!(matches!(event, Err(mpsc::RecvTimeoutError::Disconnected)));
        Ok(())
    }
}
