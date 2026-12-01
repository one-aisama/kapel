//! The final text of a center session, parsed into its decision (R-043).

use serde::Deserialize;
use serde::de::DeserializeOwned;

/// What the center decided about a unit that waits for it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Decision {
    Rework { note: String },
    Withdraw { reason: String },
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Rework {
    note: String,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Withdraw {
    reason: String,
}

/// Reads a first line `DECISION: <variant>` followed by one JSON object with that variant's fields.
pub fn parse_decision(text: &str) -> Result<Decision, String> {
    let (first, rest) = text.split_once('\n').unwrap_or((text, ""));
    match first.trim_end() {
        "DECISION: rework" => {
            let Rework { note } = object(rest)?;
            Ok(Decision::Rework {
                note: filled("note", note)?,
            })
        }
        "DECISION: withdraw" => {
            let Withdraw { reason } = object(rest)?;
            Ok(Decision::Withdraw {
                reason: filled("reason", reason)?,
            })
        }
        other => Err(format!(
            "the first line must be `DECISION: rework` or `DECISION: withdraw`, got `{other}`"
        )),
    }
}

fn object<T: DeserializeOwned>(rest: &str) -> Result<T, String> {
    let body = rest.trim();
    // serde also reads a struct from an array, so the object form is checked here.
    if !body.starts_with('{') {
        return Err("the decision body must be one JSON object".to_string());
    }
    serde_json::from_str(body).map_err(|e| format!("bad decision JSON: {e}"))
}

fn filled(field: &str, value: String) -> Result<String, String> {
    if value.trim().is_empty() {
        return Err(format!("the {field} is blank"));
    }
    Ok(value)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn refused(cases: &[&str], why: &str) {
        for text in cases {
            let got = parse_decision(text);
            assert!(matches!(&got, Err(e) if e.contains(why)), "{text:?}: {got:?}");
        }
    }

    #[test]
    fn both_decisions_are_read() {
        let rework = Decision::Rework {
            note: "split it".to_string(),
        };
        let withdraw = Decision::Withdraw {
            reason: "not needed".to_string(),
        };
        let cases = [
            ("DECISION: rework\n{\"note\":\"split it\"}", &rework),
            ("DECISION: rework \t\r\n\n  {\n\"note\": \"split it\"\n}\n\n", &rework),
            ("DECISION: withdraw\n{\"reason\":\"not needed\"}", &withdraw),
        ];
        for (text, want) in cases {
            assert_eq!(parse_decision(text).as_ref(), Ok(want), "{text:?}");
        }
    }

    #[test]
    fn other_first_lines_are_refused() {
        refused(
            &[
                "",
                "DECISION: defer\n{\"reason\":\"x\"}",
                "decision: rework\n{\"note\":\"x\"}",
                " DECISION: rework\n{\"note\":\"x\"}",
                "\nDECISION: rework\n{\"note\":\"x\"}",
                "DECISION: rework {\"note\":\"x\"}",
                "Done.\nDECISION: rework\n{\"note\":\"x\"}",
            ],
            "first line",
        );
    }

    #[test]
    fn a_body_that_is_not_an_object_is_refused() {
        refused(
            &[
                "DECISION: rework",
                "DECISION: rework\n[\"x\"]",
                "DECISION: withdraw\n\"x\"",
            ],
            "one JSON object",
        );
    }

    #[test]
    fn bad_json_and_wrong_fields_are_refused() {
        refused(
            &[
                "DECISION: rework\n{\"note\":",
                "DECISION: rework\n{}",
                "DECISION: rework\n{\"note\":1}",
                "DECISION: rework\n{\"reason\":\"x\"}",
                "DECISION: withdraw\n{\"note\":\"x\"}",
                "DECISION: withdraw\n{\"reason\":\"x\",\"note\":\"y\"}",
                "DECISION: rework\n{\"note\":\"x\",\"note\":\"y\"}",
                "DECISION: rework\n{\"note\":\"x\"} {\"note\":\"y\"}",
                "DECISION: rework\n{\"note\":\"x\"}\nThanks.",
            ],
            "bad decision JSON",
        );
    }

    #[test]
    fn blank_texts_are_refused() {
        refused(&["DECISION: rework\n{\"note\":\"\"}"], "note is blank");
        refused(&["DECISION: withdraw\n{\"reason\":\" \\n\\t\"}"], "reason is blank");
    }
}
