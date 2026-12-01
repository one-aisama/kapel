//! Stand-in for claude in tests: prints an init line, asks to use a tool, then echoes each input line.

// Argument 1: the name of the tool in the can_use_tool request (q1).

use std::io::{self, BufRead, Write};

/// Write the line and a newline, then flush: the parent waits for every line.
fn emit(line: &str) -> io::Result<()> {
    let mut out = io::stdout().lock();
    writeln!(out, "{line}")?;
    out.flush()
}

fn main() -> io::Result<()> {
    let tool = std::env::args().nth(1).unwrap_or_default();
    let ask = serde_json::json!({"type":"control_request","request_id":"q1",
        "request":{"subtype":"can_use_tool","tool_name":tool,"input":{"command":"ls"}}});
    let pid = std::process::id();
    emit(&format!(
        r#"{{"type":"system","subtype":"init","session_id":"{pid}","model":"fake","capabilities":[]}}"#
    ))?;
    emit(&ask.to_string())?;
    for line in io::stdin().lock().lines() {
        emit(&line?)?;
    }
    Ok(())
}
