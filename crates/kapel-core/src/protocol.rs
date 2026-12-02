//! Client protocol of the core: request and response messages.
//!
//! Framing: one JSON object per line (UTF-8, terminated by `\n`, no embedded newlines).
//! One connection serves one client. Every message has a `type` tag in snake_case.
//!
//! Requests (client to core):
//! - `hello {version}`: first message; the core answers `hello` or `error unsupported_version`.
//! - `state {}`: query units and their statuses; answered by `state`.
//! - `subscribe {from_seq}`: stream journal events after `from_seq` (only new ones when absent)
//!   as `event` messages.
//! - `command {command, args}`: command envelope, recorded as an owner action; answered by
//!   `ack {seq}` or by `error`. The command `stop` ends the core after its ack.
//! - `page {query}`: one page of the client link; answered by `page` or by `error`.
//! - `act {action}`: one owner action of the client link; answered by `done` or by `error`.
//!
//! Responses (core to client): `hello {version, core}`, `state {units, journal_fault?}`,
//! `event {seq, at_ms, kind, unit}`, `ack {seq}`, `page {page}`, `done {seq?}`, `error {code, message}`.
//! Error codes: `bad_request`, `unsupported_version`, `not_ready`, `journal_unwritable`,
//! `unknown_command`, `refused`, `unavailable`. Unknown message types and unknown fields are rejected.

use kapel_model::UnitStatus;
use serde::{Deserialize, Serialize};

/// Version of this protocol, sent in `hello`.
pub const PROTOCOL_VERSION: u32 = 1;

/// A message from a client to the core.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case", deny_unknown_fields)]
pub enum Request {
    Hello { version: u32 },
    State {},
    Subscribe { from_seq: Option<u64> },
    Command { command: String, args: serde_json::Value },
    Page { query: kapel_link::Query },
    Act { action: kapel_link::Action },
}

/// Closed list of error codes.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ErrorCode {
    BadRequest,
    UnsupportedVersion,
    NotReady,
    JournalUnwritable,
    UnknownCommand,
    Refused,
    Unavailable,
}

/// One unit as shown to clients.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct UnitView {
    pub project: String,
    pub id: String,
    pub status: Option<UnitStatus>,
    pub last_move_ms: u64,
}

/// A message from the core to a client.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case", deny_unknown_fields)]
pub enum Response {
    Hello {
        version: u32,
        core: String,
    },
    State {
        units: Vec<UnitView>,
        /// Message of the journal write error while the gate signal is closed (R-118).
        #[serde(default, skip_serializing_if = "Option::is_none")]
        journal_fault: Option<String>,
    },
    Event {
        seq: u64,
        at_ms: u64,
        kind: String,
        unit: Option<String>,
    },
    Ack {
        seq: u64,
    },
    Page {
        page: Box<kapel_link::Page>,
    },
    Done {
        seq: Option<u64>,
    },
    Error {
        code: ErrorCode,
        message: String,
    },
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    type R = Result<(), Box<dyn std::error::Error>>;

    #[test]
    fn requests_round_trip() -> R {
        let all = [
            Request::Hello { version: 1 },
            Request::State {},
            Request::Subscribe { from_seq: Some(7) },
            Request::Subscribe { from_seq: None },
            Request::Command {
                command: "pause".into(),
                args: json!({"unit": "U-1"}),
            },
        ];
        for r in all {
            let line = serde_json::to_string(&r)?;
            assert!(!line.contains('\n'));
            assert_eq!(serde_json::from_str::<Request>(&line)?, r);
        }
        Ok(())
    }

    #[test]
    fn responses_round_trip() -> R {
        let all = [
            Response::Hello {
                version: 1,
                core: "kapel".into(),
            },
            Response::State {
                units: vec![UnitView {
                    project: "kapel".into(),
                    id: "U-1".into(),
                    status: Some(UnitStatus::Running),
                    last_move_ms: 5,
                }],
                journal_fault: None,
            },
            Response::State {
                units: vec![],
                journal_fault: Some("disk full".into()),
            },
            Response::Event {
                seq: 3,
                at_ms: 9,
                kind: "unit_moved".into(),
                unit: None,
            },
            Response::Ack { seq: 4 },
            Response::Error {
                code: ErrorCode::NotReady,
                message: "wait".into(),
            },
        ];
        for r in all {
            let line = serde_json::to_string(&r)?;
            assert_eq!(serde_json::from_str::<Response>(&line)?, r);
        }
        let quiet = Response::State {
            units: vec![],
            journal_fault: None,
        };
        assert_eq!(serde_json::to_string(&quiet)?, r#"{"type":"state","units":[]}"#);
        Ok(())
    }

    #[test]
    fn unknown_type_and_field_are_rejected() {
        assert!(serde_json::from_str::<Request>(r#"{"type":"nope"}"#).is_err());
        assert!(serde_json::from_str::<Request>(r#"{"type":"state","x":1}"#).is_err());
    }

    #[test]
    fn error_code_is_snake_case_and_version_is_one() -> R {
        assert_eq!(
            serde_json::to_string(&ErrorCode::JournalUnwritable)?,
            "\"journal_unwritable\""
        );
        assert_eq!(PROTOCOL_VERSION, 1);
        Ok(())
    }
}
