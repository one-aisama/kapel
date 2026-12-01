//! The start of one hosted session: what it is started with and what it shows (R-005, R-010).

use kapel_claude::Incoming;
use kapel_claude::outgoing::HookSpec;
use kapel_claude::session::{Rule, Session};
use kapel_sessions::SessionRecord;
use std::sync::mpsc;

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

/// Starts the process of a session and sends it the first prompt.
#[allow(dead_code, reason = "the session task, the next unit, calls it")]
pub(crate) async fn start(l: Launching) -> Result<Session, String> {
    let started = Session::start(&l.program, &l.args, &l.hooks, &[], l.rule).await;
    let mut session = started.map_err(|e| e.to_string())?;
    session.send_user_message(&l.prompt).await.map_err(|e| e.to_string())?;
    Ok(session)
}

#[cfg(all(test, unix))]
pub(crate) mod tests {
    use super::*;
    use kapel_sessions::{Effort, NewSession, Permissions, SystemRef};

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
}
