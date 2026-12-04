//! Request handler: turns one client request into responses, without any transport.

use crate::codec::{decode_request, encode_line};
use crate::core::{Core, CoreError};
use crate::pages::{ActLater, Finish, Later, NoPages, Pages, Refusal};
use crate::protocol::{ErrorCode, PROTOCOL_VERSION, Request, Response};
use kapel_journal::{Event, KAPEL_WIDE, Secrets, Who};
use kapel_model::Role;
use serde_json::{Value, json};
use std::sync::Arc;

/// Per-connection state.
#[derive(Debug, Default)]
pub struct Session {
    pub greeted: bool,
    /// Last seq already sent to this client by a subscription.
    pub cursor: Option<u64>,
    /// Set once the `stop` command of this connection was recorded: the server stops after its ack.
    pub stop_requested: bool,
    /// The client is an agent process: its commands and owner actions are refused (R-021).
    pub agent: bool,
}

fn error(code: ErrorCode, message: &str) -> Vec<Response> {
    vec![Response::Error {
        code,
        message: message.to_string(),
    }]
}

fn refusal(refusal: Refusal) -> Vec<Response> {
    match refusal {
        Refusal::Refused(message) => error(ErrorCode::Refused, &message),
        Refusal::Unavailable(message) => error(ErrorCode::Unavailable, &message),
    }
}

fn acted(result: Result<kapel_link::Done, Refusal>) -> Vec<Response> {
    result.map_or_else(refusal, |done| vec![Response::Done { seq: done.seq }])
}

fn paged(result: Result<kapel_link::Page, Refusal>) -> Vec<Response> {
    result.map_or_else(refusal, |page| vec![Response::Page { page: Box::new(page) }])
}

/// Refuses an owner action or command of an agent process and records only its kind (R-021).
fn refused_agent(core: &mut Core, kind: &str) -> Vec<Response> {
    let who = Who {
        role: Role::Program,
        session: None,
        env: None,
        model: None,
    };
    // A command name is the client's text: no more of it than a real name can hold is recorded.
    let kind: String = kind.chars().take(64).collect();
    let event = Event {
        seq: 0,
        kind: "owner_action_refused".to_string(),
        project: KAPEL_WIDE.to_string(),
        who,
        unit: None,
        attempt: None,
        run: None,
        device: None,
        commit: None,
        package_version: None,
        outcome: None,
        cause: None,
        data: Some(json!({"request": kind})),
    };
    // A failed write closes the gate signal, which `state` shows; the request is refused either way.
    drop(core.record(event));
    error(ErrorCode::Refused, "owner actions come only from the owner's interface")
}

/// Answers one request of a core that serves no pages.
pub fn handle(core: &mut Core, session: &mut Session, request: Request) -> Vec<Response> {
    handle_with(core, session, request, &mut NoPages)
}

/// Answers one request; `pages` answers pages and actions. The first request of a connection must be `hello`.
pub fn handle_with(core: &mut Core, session: &mut Session, request: Request, pages: &mut dyn Pages) -> Vec<Response> {
    match request {
        Request::Hello { version } if version == PROTOCOL_VERSION => {
            session.greeted = true;
            vec![Response::Hello {
                version: PROTOCOL_VERSION,
                core: env!("CARGO_PKG_VERSION").to_string(),
            }]
        }
        Request::Hello { .. } => {
            session.greeted = false;
            error(
                ErrorCode::UnsupportedVersion,
                &format!("this core speaks protocol version {PROTOCOL_VERSION}"),
            )
        }
        _ if !session.greeted => error(ErrorCode::NotReady, "send hello first"),
        Request::State {} => vec![core.handle_state()],
        Request::Subscribe { from_seq } => {
            let last = core.events_after(0).last().map_or(0, |r| r.event().seq);
            session.cursor = Some(from_seq.unwrap_or(last));
            pending_events(core, session)
        }
        Request::Command { command, .. } if session.agent => refused_agent(core, &command),
        Request::Act { action } if session.agent => {
            // The serde tag of an action is its name.
            let value = serde_json::to_value(&action).unwrap_or_default();
            refused_agent(core, value.get("action").and_then(Value::as_str).unwrap_or_default())
        }
        Request::Command { command, args } => match core.record_owner_command(&command, &args) {
            Ok(rec) => {
                session.stop_requested |= command == "stop";
                vec![Response::Ack { seq: rec.event().seq }]
            }
            Err(e @ CoreError::UnknownCommand) => error(ErrorCode::UnknownCommand, &e.to_string()),
            Err(e) => error(ErrorCode::JournalUnwritable, &e.to_string()),
        },
        Request::Page { query } => paged(pages.page(core, &query)),
        Request::Act { action } => acted(pages.act(core, &action)),
    }
}

/// Events the session has not been sent yet, in journal order; advances its cursor past them.
pub fn pending_events(core: &Core, session: &mut Session) -> Vec<Response> {
    let Some(cursor) = session.cursor else {
        return Vec::new();
    };
    let events = core.events_after(cursor);
    let out = events
        .iter()
        .map(|r| Response::Event {
            seq: r.event().seq,
            at_ms: r.at_ms(),
            kind: core.scrub_text(&r.event().kind),
            unit: r.event().unit.as_deref().map(|unit| core.scrub_text(unit)),
        })
        .collect();
    if let Some(last) = events.last() {
        session.cursor = Some(last.event().seq);
    }
    out
}

/// Decodes one line, handles it and encodes every response. A bad line gives one `bad_request`.
pub fn respond_line(core: &mut Core, session: &mut Session, line: &str) -> Vec<String> {
    respond_line_with(core, session, line, &mut NoPages)
}

/// Like `respond_line`, with `pages` answering pages and actions.
pub fn respond_line_with(core: &mut Core, session: &mut Session, line: &str, pages: &mut dyn Pages) -> Vec<String> {
    let responses = match decode_request(line) {
        Ok(request) => handle_with(core, session, request, pages),
        Err(e) => error(ErrorCode::BadRequest, &e.to_string()),
    };
    scrubbed(&responses, &core.secrets())
}

fn encoded(responses: &[Response]) -> Vec<String> {
    responses.iter().filter_map(|r| encode_line(r).ok()).collect()
}

/// Like `encoded`, with the secret values replaced in the JSON of each response (R-102).
fn scrubbed(responses: &[Response], secrets: &Secrets) -> Vec<String> {
    if secrets.is_empty() {
        return encoded(responses);
    }
    let json = responses.iter().filter_map(|r| serde_json::to_value(r).ok());
    json.filter_map(|mut value| {
        secrets.scrub(&mut value);
        encode_line(&value).ok()
    })
    .collect()
}

/// A slow page still to be run, with what its answer is scrubbed of.
pub struct PageLater {
    later: Later,
    secrets: Arc<Secrets>,
}

/// The answer to a line: its encoded responses, or a slow page or action that is still to be run.
pub enum Answer {
    Now(Vec<String>),
    Later(PageLater),
    ActLater(ActLater),
}

/// The slow answer to a line, if `pages` gives one for its request.
fn slow_answer(core: &mut Core, agent: bool, line: &str, pages: &mut dyn Pages) -> Option<Answer> {
    match decode_request(line).ok()? {
        Request::Page { query } => pages.page_later(core, &query).map(|later| {
            let secrets = core.secrets();
            Answer::Later(PageLater { later, secrets })
        }),
        Request::Act { action } if !agent => pages.act_later(core, &action).map(Answer::ActLater),
        _ => None,
    }
}

/// Like `respond_line_with`, but a greeted request for which `pages` gives a slow part is not run here.
pub fn answer_line(core: &mut Core, session: &mut Session, line: &str, pages: &mut dyn Pages) -> Answer {
    if session.greeted
        && let Some(slow) = slow_answer(core, session.agent, line, pages)
    {
        return slow;
    }
    Answer::Now(respond_line_with(core, session, line, pages))
}

/// Runs a slow page and encodes its response.
pub fn later_lines(page: PageLater) -> Vec<String> {
    scrubbed(&paged((page.later)()), &page.secrets)
}

/// Ends a slow action on the core and encodes its response.
pub fn finish_lines(core: &mut Core, finish: Finish) -> Vec<String> {
    let responses = acted(finish(core));
    scrubbed(&responses, &core.secrets())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::core::TmpDir;

    type R = Result<(), Box<dyn std::error::Error>>;

    fn core_with_units(name: &str) -> Result<(Core, TmpDir), Box<dyn std::error::Error>> {
        let dir = TmpDir::new("handler", name)?;
        let path = dir.join("j.jsonl");
        let mut core = Core::open_quiet(&path)?;
        for (seq, unit) in [(1, "U-1"), (2, "U-2")] {
            let v = json!({"seq": seq, "kind": "status", "project": "kapel", "who": {"role": "program"},
                "unit": unit, "data": {"status": "running"}});
            core.append(serde_json::from_value::<Event>(v)?)?;
        }
        Ok((core, dir))
    }

    #[derive(Debug)]
    struct FailingSink;

    impl crate::core::EventSink for FailingSink {
        fn append(&mut self, _event: Event) -> Result<kapel_journal::Recorded, kapel_journal::JournalError> {
            Err(std::io::Error::other("disk full").into())
        }

        fn reopen(&mut self, _path: &std::path::Path) -> Result<(), kapel_journal::JournalError> {
            Ok(())
        }
    }

    fn failing_core(name: &str) -> Result<(Core, TmpDir), Box<dyn std::error::Error>> {
        let dir = TmpDir::new("handler", name)?;
        let core = Core::open_with_sink(&dir.join("j.jsonl"), |_| Ok(Box::new(FailingSink)))?;
        Ok((core, dir))
    }

    fn code(lines: &[String]) -> Result<String, serde_json::Error> {
        let v: serde_json::Value = serde_json::from_str(lines.first().map_or("", String::as_str))?;
        Ok(v["code"].as_str().unwrap_or("").to_string())
    }

    const HELLO: &str = "{\"type\":\"hello\",\"version\":1}";
    const STATE: &str = "{\"type\":\"state\"}";
    const PAUSE: &str = "{\"type\":\"command\",\"command\":\"pause\",\"args\":{}}";

    #[test]
    fn hello_then_state_returns_units() -> R {
        let (mut core, _dir) = core_with_units("ok")?;
        let mut s = Session::default();
        let expected = vec![encode_line(&Response::Hello {
            version: PROTOCOL_VERSION,
            core: env!("CARGO_PKG_VERSION").to_string(),
        })?];
        assert_eq!(respond_line(&mut core, &mut s, HELLO), expected);
        assert!(s.greeted);
        let out = handle(&mut core, &mut s, Request::State {});
        assert_eq!(out, vec![core.handle_state()]);
        assert!(matches!(&out[0], Response::State { units, .. } if units.len() == 2));
        assert_eq!(respond_line(&mut core, &mut s, HELLO), expected);
        assert!(s.greeted);
        assert!(respond_line(&mut core, &mut s, STATE)[0].contains("\"type\":\"state\""));
        Ok(())
    }

    #[test]
    fn state_before_hello_is_not_ready() -> R {
        let (mut core, _dir) = core_with_units("early")?;
        let mut s = Session::default();
        assert_eq!(code(&respond_line(&mut core, &mut s, STATE))?, "not_ready");
        Ok(())
    }

    #[test]
    fn wrong_version_keeps_session_not_greeted() -> R {
        let (mut core, _dir) = core_with_units("version")?;
        let mut s = Session::default();
        let bad = respond_line(&mut core, &mut s, "{\"type\":\"hello\",\"version\":99}");
        assert_eq!(code(&bad)?, "unsupported_version");
        assert_eq!(code(&respond_line(&mut core, &mut s, STATE))?, "not_ready");
        Ok(())
    }

    #[test]
    fn garbage_line_does_not_end_the_session() -> R {
        let (mut core, _dir) = core_with_units("garbage")?;
        let mut s = Session::default();
        respond_line(&mut core, &mut s, HELLO);
        assert_eq!(code(&respond_line(&mut core, &mut s, "not json"))?, "bad_request");
        assert!(s.greeted);
        assert!(respond_line(&mut core, &mut s, STATE)[0].contains("\"type\":\"state\""));
        Ok(())
    }

    #[test]
    fn command_gets_ack_with_its_seq_and_bad_name_is_refused() -> R {
        let (mut core, _dir) = core_with_units("command")?;
        let mut s = Session::default();
        respond_line(&mut core, &mut s, HELLO);
        let cmd = |name: &str| format!("{{\"type\":\"command\",\"command\":\"{name}\",\"args\":{{}}}}");
        let ok = respond_line(&mut core, &mut s, &cmd("pause"));
        assert_eq!(ok, vec![encode_line(&Response::Ack { seq: 3 })?]);
        assert_eq!(code(&respond_line(&mut core, &mut s, &cmd("No")))?, "unknown_command");
        assert_eq!(core.next_seq()?, 4);
        Ok(())
    }

    #[test]
    fn stop_before_hello_does_not_request_a_stop() -> R {
        let (mut core, _dir) = core_with_units("earlystop")?;
        let mut s = Session::default();
        let stop = "{\"type\":\"command\",\"command\":\"stop\",\"args\":{}}";
        assert_eq!(code(&respond_line(&mut core, &mut s, stop))?, "not_ready");
        assert!(!s.stop_requested);
        Ok(())
    }

    #[test]
    fn not_ready_message_text_is_pinned() -> R {
        let (mut core, _dir) = core_with_units("msg")?;
        let out = respond_line(&mut core, &mut Session::default(), STATE);
        let v: serde_json::Value = serde_json::from_str(&out[0])?;
        assert_eq!(
            (v["code"].as_str(), v["message"].as_str()),
            (Some("not_ready"), Some("send hello first"))
        );
        Ok(())
    }

    #[test]
    fn garbage_line_gets_exactly_one_response() -> R {
        let (mut core, _dir) = core_with_units("onereply")?;
        let mut s = Session::default();
        respond_line(&mut core, &mut s, HELLO);
        let out = respond_line(&mut core, &mut s, "not json");
        assert_eq!(out.len(), 1);
        assert_eq!(code(&out)?, "bad_request");
        Ok(())
    }

    #[test]
    fn wrong_version_hello_on_greeted_session_ungreets_it() -> R {
        let (mut core, _dir) = core_with_units("ungreet")?;
        let mut s = Session::default();
        respond_line(&mut core, &mut s, HELLO);
        assert!(s.greeted);
        let bad = respond_line(&mut core, &mut s, "{\"type\":\"hello\",\"version\":99}");
        assert_eq!(code(&bad)?, "unsupported_version");
        assert!(!s.greeted);
        assert_eq!(code(&respond_line(&mut core, &mut s, STATE))?, "not_ready");
        Ok(())
    }

    #[test]
    fn command_whose_append_fails_answers_journal_unwritable() -> R {
        let (mut core, _dir) = failing_core("fail")?;
        let mut s = Session::default();
        respond_line(&mut core, &mut s, HELLO);
        let out = respond_line(&mut core, &mut s, PAUSE);
        assert_eq!(out.len(), 1);
        assert_eq!(code(&out)?, "journal_unwritable");
        assert!(!core.gate_open());
        Ok(())
    }

    #[test]
    fn command_during_journal_fault_answers_journal_unwritable() -> R {
        let (mut core, _dir) = failing_core("faulted")?;
        let mut s = Session::default();
        respond_line(&mut core, &mut s, HELLO);
        respond_line(&mut core, &mut s, PAUSE);
        let out = respond_line(&mut core, &mut s, PAUSE);
        assert_eq!(code(&out)?, "journal_unwritable");
        assert!(core.journal_fault().is_some());
        Ok(())
    }

    const STOP: &str = "{\"type\":\"command\",\"command\":\"stop\",\"args\":{}}";

    #[test]
    fn refused_stop_like_command_does_not_request_a_stop() -> R {
        let (mut core, _dir) = core_with_units("refusedstop")?;
        let mut s = Session::default();
        respond_line(&mut core, &mut s, HELLO);
        let wrong = "{\"type\":\"command\",\"command\":\"Stop\",\"args\":{}}";
        assert_eq!(code(&respond_line(&mut core, &mut s, wrong))?, "unknown_command");
        assert!(!s.stop_requested);
        Ok(())
    }

    #[test]
    fn unrecorded_stop_does_not_request_a_stop() -> R {
        let (mut core, _dir) = failing_core("failstop")?;
        let mut s = Session::default();
        respond_line(&mut core, &mut s, HELLO);
        assert_eq!(code(&respond_line(&mut core, &mut s, STOP))?, "journal_unwritable");
        assert!(!s.stop_requested);
        Ok(())
    }

    #[test]
    fn recorded_stop_requests_a_stop() -> R {
        let (mut core, _dir) = core_with_units("okstop")?;
        let mut s = Session::default();
        respond_line(&mut core, &mut s, HELLO);
        let out = respond_line(&mut core, &mut s, STOP);
        assert_eq!(out, vec![encode_line(&Response::Ack { seq: 3 })?]);
        assert!(s.stop_requested);
        Ok(())
    }

    /// Serves one project whose name holds a secret value, at once or as a slow page.
    struct Leaky {
        slow: bool,
    }

    fn leaky_page() -> Result<kapel_link::Page, Refusal> {
        Ok(kapel_link::Page::Projects(vec![kapel_link::ProjectRow {
            name: "dir-s3cr3t-value".to_string(),
            number: 1,
            system: None,
            archived: false,
            active_sessions: 0,
            needs_owner: 0,
            running_units: 0,
        }]))
    }

    fn leaky_refusal() -> Result<kapel_link::Done, Refusal> {
        Err(Refusal::Refused("dir-s3cr3t-value".to_string()))
    }

    impl Pages for Leaky {
        fn page(&mut self, _core: &mut Core, _query: &kapel_link::Query) -> Result<kapel_link::Page, Refusal> {
            leaky_page()
        }

        fn act(&mut self, _core: &mut Core, _action: &kapel_link::Action) -> Result<kapel_link::Done, Refusal> {
            leaky_refusal()
        }

        fn act_later(&mut self, _core: &mut Core, _action: &kapel_link::Action) -> Option<ActLater> {
            let slow: ActLater = Box::new(|| Box::new(|_: &mut Core| leaky_refusal()));
            self.slow.then_some(slow)
        }

        fn page_later(&mut self, _core: &mut Core, _query: &kapel_link::Query) -> Option<Later> {
            self.slow.then(|| Box::new(leaky_page) as Later)
        }
    }

    #[test]
    fn immediate_and_slow_page_answers_hold_no_secret_value() -> R {
        let dir = TmpDir::new("handler", "leaky")?;
        let pairs = vec![("api_key".into(), "s3cr3t-value".into())];
        let mut core = Core::open_with_secrets(&dir.join("j.jsonl"), pairs)?;
        let mut s = Session::default();
        respond_line(&mut core, &mut s, HELLO);
        let line = encode_line(&Request::Page {
            query: kapel_link::Query::Projects,
        })?;
        for slow in [false, true] {
            let out = match answer_line(&mut core, &mut s, &line, &mut Leaky { slow }) {
                Answer::Now(lines) if !slow => lines,
                Answer::Later(later) if slow => later_lines(later),
                _ => return Err(format!("wrong answer form, slow: {slow}").into()),
            };
            assert_eq!(out.len(), 1);
            assert!(out[0].contains("dir-secret:api_key"), "{out:?}");
            assert!(!out[0].contains("s3cr3t-value"), "{out:?}");
        }
        Ok(())
    }

    #[test]
    fn immediate_and_slow_action_refusals_hold_no_secret_value() -> R {
        let dir = TmpDir::new("handler", "leakyact")?;
        let pairs = vec![("api_key".into(), "s3cr3t-value".into())];
        let mut core = Core::open_with_secrets(&dir.join("j.jsonl"), pairs)?;
        let mut s = Session::default();
        respond_line(&mut core, &mut s, HELLO);
        let action = kapel_link::Action::ArchiveProject { project: "p".into() };
        let line = encode_line(&Request::Act { action })?;
        for slow in [false, true] {
            let out = match answer_line(&mut core, &mut s, &line, &mut Leaky { slow }) {
                Answer::Now(lines) if !slow => lines,
                Answer::ActLater(later) if slow => finish_lines(&mut core, later()),
                _ => return Err(format!("wrong answer form, slow: {slow}").into()),
            };
            assert_eq!(out.len(), 1);
            assert!(out[0].contains("dir-secret:api_key"), "{out:?}");
            assert!(!out[0].contains("s3cr3t-value"), "{out:?}");
        }
        Ok(())
    }

    #[test]
    fn pushed_events_and_state_hold_no_secret_value() -> R {
        let dir = TmpDir::new("handler", "leakyevent")?;
        let path = dir.join("j.jsonl");
        // Recorded while the value was not yet known as a secret, so the journal holds it.
        let v = json!({"seq": 1, "kind": "s3cr3t-value", "project": "kapel", "who": {"role": "program"},
            "unit": "U-s3cr3t-value"});
        Core::open_quiet(&path)?.append(serde_json::from_value::<Event>(v)?)?;
        let pairs = vec![("api_key".into(), "s3cr3t-value".into())];
        let mut core = Core::open_with_secrets(&path, pairs)?;
        let mut s = Session::default();
        respond_line(&mut core, &mut s, HELLO);
        let subscribe = Request::Subscribe { from_seq: Some(0) };
        let pushed = handle(&mut core, &mut s, subscribe);
        assert!(
            matches!(&pushed[0], Response::Event { kind, unit: Some(unit), .. }
                if kind == "secret:api_key" && unit == "U-secret:api_key"),
            "{pushed:?}"
        );
        let state = respond_line(&mut core, &mut s, STATE);
        assert!(state[0].contains("U-secret:api_key"), "{state:?}");
        assert!(!state[0].contains("s3cr3t-value"), "{state:?}");
        Ok(())
    }

    /// Does every action at once, or as a slow action; counts the calls of both.
    struct Acting {
        slow: bool,
        calls: u32,
    }

    impl Pages for Acting {
        fn page(&mut self, _core: &mut Core, _query: &kapel_link::Query) -> Result<kapel_link::Page, Refusal> {
            leaky_page()
        }

        fn act(&mut self, _core: &mut Core, _action: &kapel_link::Action) -> Result<kapel_link::Done, Refusal> {
            self.calls += 1;
            Ok(kapel_link::Done { seq: Some(7) })
        }

        fn act_later(&mut self, _core: &mut Core, _action: &kapel_link::Action) -> Option<ActLater> {
            if !self.slow {
                return None;
            }
            self.calls += 1;
            Some(Box::new(|| {
                Box::new(|_: &mut Core| Ok(kapel_link::Done { seq: Some(8) }))
            }))
        }
    }

    /// Sends a command, an action and a slow action; returns the reply lines and the calls of the hook.
    fn owner_requests(core: &mut Core, agent: bool) -> Result<(Vec<String>, u32), Box<dyn std::error::Error>> {
        let mut s = Session {
            greeted: true,
            agent,
            ..Session::default()
        };
        let action = kapel_link::Action::ArchiveProject { project: "p".into() };
        let act = encode_line(&Request::Act { action })?;
        let (mut out, mut calls) = (Vec::new(), 0);
        for (line, slow) in [(STOP, false), (act.as_str(), false), (act.as_str(), true)] {
            let mut pages = Acting { slow, calls: 0 };
            out.extend(match answer_line(core, &mut s, line, &mut pages) {
                Answer::Now(lines) => lines,
                Answer::ActLater(later) => finish_lines(core, later()),
                Answer::Later(_) => return Err("a page answer".into()),
            });
            calls += pages.calls;
        }
        assert_eq!(s.stop_requested, !agent);
        Ok((out, calls))
    }

    #[test]
    fn owner_requests_of_an_agent_are_refused_and_only_the_refusals_recorded() -> R {
        let (mut core, _dir) = core_with_units("agent")?;
        let (out, calls) = owner_requests(&mut core, true)?;
        let refused = encoded(&error(
            ErrorCode::Refused,
            "owner actions come only from the owner's interface",
        ));
        assert_eq!((out, calls), (std::iter::repeat_n(refused, 3).flatten().collect(), 0));
        let recorded: Vec<_> = core
            .events_after(2)
            .iter()
            .map(|r| (r.event().kind.clone(), r.event().who.role, r.event().data.clone()))
            .collect();
        let expected = ["stop", "archive_project", "archive_project"].map(|name| {
            let data = Some(json!({"request": name}));
            ("owner_action_refused".to_string(), Role::Program, data)
        });
        assert_eq!(recorded, expected);
        Ok(())
    }

    #[test]
    fn owner_requests_of_a_client_that_is_no_agent_are_carried_out() -> R {
        let (mut core, _dir) = core_with_units("noagent")?;
        let (out, calls) = owner_requests(&mut core, false)?;
        let expected = [
            Response::Ack { seq: 3 },
            Response::Done { seq: Some(7) },
            Response::Done { seq: Some(8) },
        ];
        assert_eq!((out, calls), (encoded(&expected), 2));
        let kinds: Vec<_> = core.events_after(2).iter().map(|r| r.event().kind.clone()).collect();
        assert_eq!(kinds, ["owner_command"]);
        Ok(())
    }

    fn seqs(out: &[Response]) -> Vec<u64> {
        out.iter()
            .filter_map(|r| {
                if let Response::Event { seq, .. } = r {
                    Some(*seq)
                } else {
                    None
                }
            })
            .collect()
    }

    #[test]
    fn subscribe_from_zero_returns_every_event_in_order() -> R {
        let (mut core, _dir) = core_with_units("sub0")?;
        let mut s = Session {
            greeted: true,
            cursor: None,
            ..Session::default()
        };
        let out = handle(&mut core, &mut s, Request::Subscribe { from_seq: Some(0) });
        assert_eq!(seqs(&out), vec![1, 2]);
        assert_eq!(
            out[0],
            Response::Event {
                seq: 1,
                at_ms: core.events_after(0)[0].at_ms(),
                kind: "status".into(),
                unit: Some("U-1".into()),
            }
        );
        let mut fresh = Session {
            greeted: true,
            cursor: None,
            ..Session::default()
        };
        let later = handle(&mut core, &mut fresh, Request::Subscribe { from_seq: Some(1) });
        assert_eq!(seqs(&later), vec![2]);
        Ok(())
    }

    #[test]
    fn subscribe_without_from_seq_gets_only_later_events_once() -> R {
        let (mut core, _dir) = core_with_units("subnew")?;
        let mut s = Session {
            greeted: true,
            cursor: None,
            ..Session::default()
        };
        let out = handle(&mut core, &mut s, Request::Subscribe { from_seq: None });
        assert!(out.is_empty());
        assert_eq!(s.cursor, Some(2));
        core.record_owner_command("pause", &json!({}))?;
        core.record_owner_command("pause", &json!({}))?;
        assert_eq!(seqs(&pending_events(&core, &mut s)), vec![3, 4]);
        assert!(pending_events(&core, &mut s).is_empty());
        core.record_owner_command("pause", &json!({}))?;
        assert_eq!(seqs(&pending_events(&core, &mut s)), vec![5]);
        Ok(())
    }

    #[test]
    fn pending_events_after_command_returns_the_command_event_and_nothing_without_subscribe() -> R {
        let (mut core, _dir) = core_with_units("pend")?;
        let mut a = Session {
            greeted: true,
            cursor: None,
            ..Session::default()
        };
        let mut b = Session {
            greeted: true,
            cursor: None,
            ..Session::default()
        };
        handle(&mut core, &mut a, Request::Subscribe { from_seq: None });
        let ack = handle(
            &mut core,
            &mut a,
            Request::Command {
                command: "pause".into(),
                args: json!({}),
            },
        );
        assert_eq!(ack, vec![Response::Ack { seq: 3 }]);
        assert_eq!(
            pending_events(&core, &mut a),
            vec![Response::Event {
                seq: 3,
                at_ms: core.events_after(2)[0].at_ms(),
                kind: "owner_command".into(),
                unit: None,
            }]
        );
        assert!(pending_events(&core, &mut b).is_empty());
        assert_eq!(b.cursor, None);
        Ok(())
    }
}
