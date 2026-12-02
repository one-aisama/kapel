//! Stand-in for claude in tests: prints an init line, echoes each input line, and after the first one asks a hook.

// Argument 1: the JSON of the hook input sent in the hook_callback request (q2).
// Argument 2, optional: `--report-args`; a line after init then lists every argument after it.

use std::io::{self, BufRead, Write};

/// Write the line and a newline, then flush: the parent waits for every line.
fn emit(line: &str) -> io::Result<()> {
    let mut out = io::stdout().lock();
    writeln!(out, "{line}")?;
    out.flush()
}

fn main() -> io::Result<()> {
    let hook_input = std::env::args().nth(1).unwrap_or_default();
    let hook_input: serde_json::Value = serde_json::from_str(&hook_input)?;
    let ask = serde_json::json!({"type":"control_request","request_id":"q2",
        "request":{"subtype":"hook_callback","callback_id":"write_guard","input":hook_input}});
    let pid = std::process::id();
    emit(&format!(
        r#"{{"type":"system","subtype":"init","session_id":"{pid}","model":"fake","capabilities":[]}}"#
    ))?;
    let mut rest = std::env::args().skip(2);
    if rest.next().as_deref() == Some("--report-args") {
        let args: Vec<String> = rest.collect();
        emit(&serde_json::json!({"type":"fake_args","args":args}).to_string())?;
    }
    for (number, line) in io::stdin().lock().lines().enumerate() {
        emit(&line?)?;
        if number == 0 {
            emit(&ask.to_string())?;
        }
    }
    Ok(())
}
