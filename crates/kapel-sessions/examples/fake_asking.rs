//! Stand-in for claude in tests: prints an init line, asks to use a tool, then echoes each input line.

// Argument 1: the name of the tool in the can_use_tool request (q1).
// Argument 2, optional: "closed" makes it read the first input line (initialize), close its own input and only then
// send that request; it stays alive for 10 s at most, without echoing.

use filedescriptor::{FileDescriptor, Pipe, StdioDescriptor};
use std::io::{self, BufRead, Write};
use std::time::Duration;

/// Write the line and a newline, then flush: the parent waits for every line.
fn emit(line: &str) -> io::Result<()> {
    let mut out = io::stdout().lock();
    writeln!(out, "{line}")?;
    out.flush()
}

/// Close the read end of the input pipe, so that the parent's next write fails: another pipe takes the place of
/// stdin, and the returned original (the only handle of the input pipe here) is dropped.
fn close_input() -> io::Result<()> {
    let spare = Pipe::new().map_err(io::Error::other)?;
    let original = FileDescriptor::redirect_stdio(&spare.read, StdioDescriptor::Stdin).map_err(io::Error::other)?;
    drop(original);
    Ok(())
}

fn main() -> io::Result<()> {
    let tool = std::env::args().nth(1).unwrap_or_default();
    let closed = std::env::args().nth(2).is_some_and(|a| a == "closed");
    let input = if tool == "AskUserQuestion" {
        serde_json::json!({"questions":[{"question":"Which colour do you prefer?","header":"Colour",
            "options":[{"label":"Red","description":"Choose red"},{"label":"Blue","description":"Choose blue"},
                {"label":"Green","description":"Choose green"}],"multiSelect":false}]})
    } else {
        serde_json::json!({"command":"ls"})
    };
    let ask = serde_json::json!({"type":"control_request","request_id":"q1",
        "request":{"subtype":"can_use_tool","tool_name":tool,"input":input}});
    let pid = std::process::id();
    emit(&format!(
        r#"{{"type":"system","subtype":"init","session_id":"{pid}","model":"fake","capabilities":[]}}"#
    ))?;
    if closed {
        // Take the initialize line first: an earlier close could fail the parent's send of it.
        io::stdin().lock().read_line(&mut String::new())?;
        close_input()?;
        emit(&ask.to_string())?;
        std::thread::sleep(Duration::from_secs(10));
        return Ok(());
    }
    emit(&ask.to_string())?;
    for line in io::stdin().lock().lines() {
        emit(&line?)?;
    }
    Ok(())
}
