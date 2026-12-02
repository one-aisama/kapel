//! The live hook of the pages over the session host: owner answers and closes reach the sessions (R-125, R-139).

use crate::host::Host;
use kapel_core::pages::Refusal;
use kapel_pages::live::Live;
use kapel_sessions::OwnerReply;
use std::sync::Arc;

/// The live facts the session host holds; all else keeps the defaults of [`Live`].
pub struct HostLive {
    host: Arc<Host>,
}

impl HostLive {
    pub fn new(host: Arc<Host>) -> HostLive {
        HostLive { host }
    }
}

impl Live for HostLive {
    fn answer(&mut self, session: &str, reply: &OwnerReply) -> Result<(), Refusal> {
        self.host.answer(session, reply.clone()).map_err(|why| {
            // The host tells a missing session apart only by this text.
            if why == format!("there is no live session {session}") {
                Refusal::Unavailable(why)
            } else {
                Refusal::Refused(why)
            }
        })
    }

    fn close_sessions(&mut self, numbers: &[String]) {
        for number in numbers {
            self.host.close(number);
        }
    }
}

#[cfg(all(test, unix))]
mod tests {
    use super::*;
    use crate::host::Seen;
    use crate::sessiontask::tests::launching;
    use kapel_claude::Incoming;
    use std::time::{Duration, Instant};

    /// A stand-in that asks a question on a user message and echoes each answer it gets.
    const ASKING: &str = r#"while read -r line; do case "$line" in
        *'"type":"user"'*) echo '{"type":"control_request","request_id":"q1","request":{"subtype":"can_use_tool","tool_name":"AskUserQuestion","input":{"questions":[{"question":"a?"}]}}}' ;;
        *'"type":"control_response"'*) printf '{"type":"echo","got":%s}\n' "$line" ;;
    esac; done"#;

    /// Polls the host until it has shown `count` events.
    fn polled(host: &Host, count: usize) -> Vec<Seen> {
        let deadline = Instant::now() + Duration::from_secs(10);
        let mut seen = Vec::new();
        while seen.len() < count && Instant::now() < deadline {
            seen.extend(host.drain().into_iter().map(|event| event.seen));
            std::thread::sleep(Duration::from_millis(10));
        }
        seen
    }

    #[test]
    fn answers_and_closes_reach_the_hosted_session() -> Result<(), Box<dyn std::error::Error>> {
        let host = Arc::new(Host::new()?);
        let mut l = launching("sh")?;
        l.args = vec!["-c".into(), ASKING.into()];
        host.launch(l)?;
        let asked = polled(&host, 1);
        assert!(matches!(asked.as_slice(), [Seen::Line(Incoming::CanUseTool { .. })]));
        let mut live = HostLive::new(host.clone());
        let unknown = live.answer("8", &OwnerReply::Allow);
        assert_eq!(unknown, Err(Refusal::Unavailable("there is no live session 8".into())));
        let refused = live.answer("7", &OwnerReply::Allow);
        assert_eq!(refused, Err(Refusal::Refused("a question needs a text answer".into())));
        assert_eq!(live.answer("7", &OwnerReply::Text("Blue".into())), Ok(()));
        let seen = polled(&host, 2);
        assert!(
            matches!(seen.as_slice(), [Seen::Answered, Seen::Line(Incoming::Other(echo))]
            if echo.to_string().contains("Blue"))
        );
        live.close_sessions(&["7".into()]);
        assert!(matches!(polled(&host, 1).as_slice(), [Seen::Closed(None)]));
        Ok(())
    }
}
