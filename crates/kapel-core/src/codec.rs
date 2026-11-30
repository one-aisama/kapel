//! Line codec of the client protocol: one JSON object per line.

use crate::protocol::Request;
use serde::Serialize;

/// Failure to encode or decode a protocol line.
#[derive(Debug, thiserror::Error)]
pub enum ProtocolError {
    #[error("empty line")]
    EmptyLine,
    #[error("invalid message: {0}")]
    Invalid(#[from] serde_json::Error),
}

/// Encode a message as one JSON line with exactly one trailing newline.
pub fn encode_line(message: &impl Serialize) -> Result<String, ProtocolError> {
    let mut line = serde_json::to_string(message)?;
    line.push('\n');
    Ok(line)
}

/// Decode one request line; the line end is trimmed.
pub fn decode_request(line: &str) -> Result<Request, ProtocolError> {
    let line = line.trim_end_matches(['\n', '\r']);
    if line.trim().is_empty() {
        return Err(ProtocolError::EmptyLine);
    }
    Ok(serde_json::from_str(line)?)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    type R = Result<(), Box<dyn std::error::Error>>;

    #[test]
    fn every_request_round_trips_with_one_newline() -> R {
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
            let line = encode_line(&r)?;
            assert!(line.ends_with('\n'));
            assert_eq!(line.matches('\n').count(), 1);
            assert_eq!(decode_request(&line)?, r);
        }
        Ok(())
    }

    #[test]
    fn wire_form_is_pinned() -> R {
        assert_eq!(decode_request("{\"type\":\"state\"}\n")?, Request::State {});
        assert_eq!(decode_request("{\"type\":\"state\"}\r\n")?, Request::State {});
        assert!(decode_request("{\"type\":\"state\",\"x\":1}").is_err());
        assert_eq!(encode_line(&Request::State {})?, "{\"type\":\"state\"}\n");
        Ok(())
    }

    #[test]
    fn bad_lines_are_errors() {
        assert!(matches!(decode_request(""), Err(ProtocolError::EmptyLine)));
        assert!(matches!(decode_request("\n"), Err(ProtocolError::EmptyLine)));
        assert!(decode_request("{\"type\":\"nope\"}").is_err());
        assert!(decode_request("{\"type\":\"hello\",\"version\":1").is_err());
        assert!(decode_request("not json").is_err());
    }
}
