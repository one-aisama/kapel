//! Request handler: turns one client request into responses, without any transport.

use crate::codec::{decode_request, encode_line};
use crate::core::{Core, CoreError};
use crate::protocol::{ErrorCode, PROTOCOL_VERSION, Request, Response};

/// Per-connection state.
#[derive(Debug, Default)]
pub struct Session {
    pub greeted: bool,
    /// Last seq already sent to this client by a subscription.
    pub cursor: Option<u64>,
}

fn error(code: ErrorCode, message: &str) -> Vec<Response> {
    vec![Response::Error {
        code,
        message: message.to_string(),
    }]
}

/// Answers one request. The first request of a connection must be `hello`.
pub fn handle(core: &mut Core, session: &mut Session, request: Request) -> Vec<Response> {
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
        Request::Subscribe { .. } => error(ErrorCode::BadRequest, "not available yet"),
        Request::Command { command, args } => match core.record_owner_command(&command, &args) {
            Ok(rec) => vec![Response::Ack { seq: rec.event().seq }],
            Err(e @ CoreError::UnknownCommand) => error(ErrorCode::UnknownCommand, &e.to_string()),
            Err(e) => error(ErrorCode::JournalUnwritable, &e.to_string()),
        },
    }
}

/// Decodes one line, handles it and encodes every response. A bad line gives one `bad_request`.
pub fn respond_line(core: &mut Core, session: &mut Session, line: &str) -> Vec<String> {
    let responses = match decode_request(line) {
        Ok(request) => handle(core, session, request),
        Err(e) => error(ErrorCode::BadRequest, &e.to_string()),
    };
    responses.iter().filter_map(|r| encode_line(r).ok()).collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use kapel_journal::Event;
    use serde_json::json;

    type R = Result<(), Box<dyn std::error::Error>>;

    fn core_with_units(name: &str) -> Result<Core, Box<dyn std::error::Error>> {
        let dir = std::env::temp_dir().join(format!("kapel-handler-{}-{name}", std::process::id()));
        std::fs::create_dir_all(&dir)?;
        let path = dir.join("j.jsonl");
        drop(std::fs::remove_file(&path));
        let mut core = Core::open(&path)?;
        for (seq, unit) in [(1, "U-1"), (2, "U-2")] {
            let v = json!({"seq": seq, "kind": "status", "project": "kapel", "who": {"role": "program"},
                "unit": unit, "data": {"status": "running"}});
            core.append(serde_json::from_value::<Event>(v)?)?;
        }
        Ok(core)
    }

    fn code(lines: &[String]) -> Result<String, serde_json::Error> {
        let v: serde_json::Value = serde_json::from_str(lines.first().map_or("", String::as_str))?;
        Ok(v["code"].as_str().unwrap_or("").to_string())
    }

    const HELLO: &str = "{\"type\":\"hello\",\"version\":1}";
    const STATE: &str = "{\"type\":\"state\"}";

    #[test]
    fn hello_then_state_returns_units() -> R {
        let mut core = core_with_units("ok")?;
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
        let mut core = core_with_units("early")?;
        let mut s = Session::default();
        assert_eq!(code(&respond_line(&mut core, &mut s, STATE))?, "not_ready");
        Ok(())
    }

    #[test]
    fn wrong_version_keeps_session_not_greeted() -> R {
        let mut core = core_with_units("version")?;
        let mut s = Session::default();
        let bad = respond_line(&mut core, &mut s, "{\"type\":\"hello\",\"version\":99}");
        assert_eq!(code(&bad)?, "unsupported_version");
        assert_eq!(code(&respond_line(&mut core, &mut s, STATE))?, "not_ready");
        Ok(())
    }

    #[test]
    fn garbage_line_does_not_end_the_session() -> R {
        let mut core = core_with_units("garbage")?;
        let mut s = Session::default();
        respond_line(&mut core, &mut s, HELLO);
        assert_eq!(code(&respond_line(&mut core, &mut s, "not json"))?, "bad_request");
        assert!(s.greeted);
        assert!(respond_line(&mut core, &mut s, STATE)[0].contains("\"type\":\"state\""));
        Ok(())
    }

    #[test]
    fn command_gets_ack_with_its_seq_and_bad_name_is_refused() -> R {
        let mut core = core_with_units("command")?;
        let mut s = Session::default();
        respond_line(&mut core, &mut s, HELLO);
        let cmd = |name: &str| format!("{{\"type\":\"command\",\"command\":\"{name}\",\"args\":{{}}}}");
        let ok = respond_line(&mut core, &mut s, &cmd("pause"));
        assert_eq!(ok, vec![encode_line(&Response::Ack { seq: 3 })?]);
        assert_eq!(code(&respond_line(&mut core, &mut s, &cmd("No")))?, "unknown_command");
        assert_eq!(core.next_seq()?, 4);
        Ok(())
    }
}
