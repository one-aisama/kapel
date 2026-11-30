//! Fingerprint chain: each line stores the SHA-256 of the previous line (R-099).

use serde_json::Value;
use sha2::{Digest, Sha256};

/// Fingerprint stored by the first line of a journal.
pub const GENESIS: &str = "";

/// SHA-256 (lowercase hex) of a stored line, without its newline.
pub fn fingerprint(line: &[u8]) -> String {
    format!("{:x}", Sha256::digest(line))
}

/// Adds the previous line's fingerprint to a serialized event as the `prev` field.
pub fn attach(json: Value, prev: &str) -> Value {
    match json {
        Value::Object(mut map) => {
            map.insert("prev".into(), Value::String(prev.into()));
            Value::Object(map)
        }
        other => other,
    }
}

/// Splits a stored line into its `prev` fingerprint and the rest of the line.
pub fn detach(text: &str) -> Result<(String, String), String> {
    let mut json: Value = serde_json::from_str(text).map_err(|e| e.to_string())?;
    let prev = json
        .as_object_mut()
        .and_then(|m| m.remove("prev"))
        .and_then(|v| v.as_str().map(str::to_owned))
        .ok_or("missing prev fingerprint")?;
    Ok((prev, json.to_string()))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn attach_then_detach_gives_back_prev_and_body() {
        let v = attach(serde_json::json!({"a": 1}), "abc");
        let (prev, rest) = detach(&v.to_string()).unwrap_or_default();
        assert_eq!((prev.as_str(), rest.as_str()), ("abc", r#"{"a":1}"#));
        assert!(detach("{}").is_err());
    }

    #[test]
    fn fingerprint_is_sha256_hex() {
        assert_eq!(
            fingerprint(b"abc"),
            "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad"
        );
    }
}
